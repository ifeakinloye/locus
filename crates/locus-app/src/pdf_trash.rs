//! Journaled PDF parking inside `<project>/.locus-trash/` and handoff to the system Trash.
//! Files outside a managed project folder, symlinks, and files referenced by more than one paper
//! are never touched. Never permanently deletes a user PDF.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use locus_core::LocusStore;
use serde::{Deserialize, Serialize};

use crate::library_folder::normalize_path;

pub const PDF_TRASH_JOURNAL_PREF: &str = "pdf_trash_journal_v1";
pub const TRASH_DIR_NAME: &str = ".locus-trash";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrashJournalEntry {
    pub id: String,
    pub paper_id: String,
    pub original_path: PathBuf,
    pub parked_path: PathBuf,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct SweepReport {
    /// Files restored because their paper row still existed in the database at sweep time.
    pub restored: Vec<(String, PathBuf)>,
    /// Files handed off to the system Trash.
    pub trashed: Vec<PathBuf>,
    /// Entries kept in the journal because moving them to Trash failed or could not be checked.
    pub deferred: usize,
}

/// True only when `file_path` is a regular (non-symlink) file directly inside `project_folder`
/// and no other paper row references the same path (`path_ref_count <= 1`).
pub fn is_managed_removable_pdf(
    file_path: &Path,
    project_folder: Option<&Path>,
    path_ref_count: usize,
) -> bool {
    if path_ref_count > 1 || file_path.as_os_str().is_empty() {
        return false;
    }
    let Some(folder) = project_folder else {
        return false;
    };
    if !folder.is_dir() {
        return false;
    }
    let Some(parent) = file_path.parent() else {
        return false;
    };
    if normalize_path(parent) != normalize_path(folder) {
        return false;
    }
    std::fs::symlink_metadata(file_path).is_ok_and(|meta| meta.file_type().is_file())
}

/// True only when `folder` is a real (non-symlink) directory directly inside `library_root`
/// and no other project shares the same folder (`shared_count <= 1`).
pub fn is_managed_project_folder(
    folder: &Path,
    library_root: Option<&Path>,
    shared_count: usize,
) -> bool {
    if shared_count > 1 || folder.as_os_str().is_empty() {
        return false;
    }
    let Some(root) = library_root else {
        return false;
    };
    if !root.is_dir() {
        return false;
    }
    let Some(parent) = folder.parent() else {
        return false;
    };
    if normalize_path(parent) != normalize_path(root) || normalize_path(folder) == normalize_path(root) {
        return false;
    }
    std::fs::symlink_metadata(folder).is_ok_and(|meta| meta.file_type().is_dir())
}

/// Move a managed project folder to Trash via `trash_fn`. Returns `Ok(true)` when trashed,
/// `Ok(false)` when the folder is unmanaged or shared and must be left untouched on disk.
pub fn trash_managed_project_folder(
    folder: &Path,
    library_root: Option<&Path>,
    shared_count: usize,
    trash_fn: impl Fn(&Path) -> std::io::Result<()>,
) -> std::io::Result<bool> {
    if !is_managed_project_folder(folder, library_root, shared_count) {
        return Ok(false);
    }
    trash_fn(folder)?;
    Ok(true)
}

pub fn load_journal(store: &LocusStore) -> Vec<TrashJournalEntry> {
    store
        .get_pref(PDF_TRASH_JOURNAL_PREF)
        .ok()
        .flatten()
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default()
}

pub fn save_journal(
    store: &LocusStore,
    entries: &[TrashJournalEntry],
) -> locus_core::Result<()> {
    let json = serde_json::to_string(entries)
        .map_err(|e| locus_core::LocusError::Invalid(format!("trash journal serialize: {e}")))?;
    store.set_pref(PDF_TRASH_JOURNAL_PREF, &json)
}

/// Record a journal entry and rename `original_path` into `<project_folder>/.locus-trash/<uuid>-<name>`.
/// If renaming fails, the journal entry is removed again.
pub fn park_pdf(
    store: &LocusStore,
    paper_id: &str,
    original_path: &Path,
    project_folder: &Path,
) -> std::io::Result<TrashJournalEntry> {
    let file_name = original_path
        .file_name()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "missing file name"))?
        .to_string_lossy();
    let id = uuid::Uuid::new_v4().to_string();
    let trash_dir = project_folder.join(TRASH_DIR_NAME);
    std::fs::create_dir_all(&trash_dir)?;
    let parked_path = trash_dir.join(format!("{id}-{file_name}"));
    let entry = TrashJournalEntry {
        id: id.clone(),
        paper_id: paper_id.to_string(),
        original_path: original_path.to_path_buf(),
        parked_path: parked_path.clone(),
    };

    let mut journal = load_journal(store);
    journal.push(entry.clone());
    save_journal(store, &journal).map_err(|e| std::io::Error::other(e.to_string()))?;

    if let Err(err) = std::fs::rename(original_path, &parked_path) {
        let mut rollback = load_journal(store);
        rollback.retain(|e| e.id != id);
        let _ = save_journal(store, &rollback);
        return Err(err);
    }
    Ok(entry)
}

/// Undo a `park_pdf` call after a failed DB delete.
pub fn rollback_park(store: &LocusStore, entry: &TrashJournalEntry) -> std::io::Result<()> {
    if entry.parked_path.exists() && !entry.original_path.exists() {
        std::fs::rename(&entry.parked_path, &entry.original_path)?;
        cleanup_empty_trash_dir(&entry.parked_path);
    }
    remove_journal_entry(store, &entry.id);
    Ok(())
}

/// Move a parked PDF back to its original path, adding ` (2)`, ` (3)`, etc. only if another file
/// has taken that name. Removes the journal entry once restored (or if the parked file is gone).
pub fn restore_parked_pdf(
    store: &LocusStore,
    entry: &TrashJournalEntry,
) -> std::io::Result<Option<PathBuf>> {
    if !entry.parked_path.exists() {
        remove_journal_entry(store, &entry.id);
        return Ok(None);
    }
    let dest = disambiguated_restore_path(&entry.original_path);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::rename(&entry.parked_path, &dest)?;
    cleanup_empty_trash_dir(&entry.parked_path);
    remove_journal_entry(store, &entry.id);
    Ok(Some(dest))
}

/// Compute `original_path` when free, otherwise `<stem> (2).<ext>`, `<stem> (3).<ext>`, etc.
pub fn disambiguated_restore_path(original_path: &Path) -> PathBuf {
    if !original_path.exists() {
        return original_path.to_path_buf();
    }
    let parent = original_path.parent().unwrap_or_else(|| Path::new("."));
    let stem = original_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "paper".into());
    let ext = original_path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let mut n = 2usize;
    loop {
        let candidate = parent.join(format!("{stem} ({n}){ext}"));
        if !candidate.exists() {
            return candidate;
        }
        n += 1;
    }
}

/// Find the journal entry belonging to `paper_id`, if any.
pub fn find_entry_for_paper(store: &LocusStore, paper_id: &str) -> Option<TrashJournalEntry> {
    load_journal(store)
        .into_iter()
        .rev()
        .find(|e| e.paper_id == paper_id)
}

/// Flush a single superseded Undo entry (or all entries if `only_id` is `None`).
/// Crash-safety invariant: if the entry's `paper_id` still exists in the DB, restore the parked
/// file back to `original_path` instead of trashing it.
pub fn sweep_journal(
    store: &LocusStore,
    only_id: Option<&str>,
    trash_fn: impl Fn(&Path) -> std::io::Result<()>,
) -> SweepReport {
    let entries = load_journal(store);
    let mut report = SweepReport::default();
    let mut remaining = Vec::with_capacity(entries.len());

    for entry in entries {
        if only_id.is_some_and(|id| id != entry.id) {
            remaining.push(entry);
            continue;
        }
        match store.get_paper(&entry.paper_id) {
            Ok(Some(_)) => {
                // The DB row is still present (crash between park and delete), so put the PDF back.
                if !entry.parked_path.exists() {
                    continue;
                }
                let dest = disambiguated_restore_path(&entry.original_path);
                let restored = dest
                    .parent()
                    .map(std::fs::create_dir_all)
                    .transpose()
                    .and_then(|_| std::fs::rename(&entry.parked_path, &dest));
                match restored {
                    Ok(()) => {
                        if dest != entry.original_path {
                            let _ = store.update_paper_file_path(
                                &entry.paper_id,
                                &dest.display().to_string(),
                            );
                        }
                        cleanup_empty_trash_dir(&entry.parked_path);
                        report.restored.push((entry.paper_id, dest));
                    }
                    Err(_) => {
                        report.deferred += 1;
                        remaining.push(entry);
                    }
                }
            }
            Ok(None) => {
                if !entry.parked_path.exists() {
                    continue;
                }
                match trash_fn(&entry.parked_path) {
                    Ok(()) => {
                        cleanup_empty_trash_dir(&entry.parked_path);
                        report.trashed.push(entry.parked_path);
                    }
                    Err(_) => {
                        // Never fall back to permanent deletion; keep the journal entry safely.
                        report.deferred += 1;
                        remaining.push(entry);
                    }
                }
            }
            Err(_) => {
                report.deferred += 1;
                remaining.push(entry);
            }
        }
    }

    let _ = save_journal(store, &remaining);
    report
}

/// Remove entries from `ignored_paths` whose parent directory is reachable and whose file no
/// longer exists on disk, so those filenames can be reused later.
pub fn prune_missing_ignored_paths(ignored_paths: &mut HashSet<PathBuf>) -> bool {
    let before = ignored_paths.len();
    ignored_paths.retain(|path| {
        let parent_reachable = path.parent().is_some_and(Path::is_dir);
        !parent_reachable || path.exists()
    });
    ignored_paths.len() != before
}

/// True on platforms where `move_to_system_trash` hands files off to the OS Trash/Recycle Bin.
pub const fn system_trash_supported() -> bool {
    true
}

/// Move a file to the real macOS Trash via `NSFileManager`. Never falls back to permanent removal.
#[cfg(target_os = "macos")]
pub fn move_to_system_trash(path: &Path) -> std::io::Result<()> {
    use objc2_foundation::{NSFileManager, NSString, NSURL};

    let path_str = path
        .to_str()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "non-UTF-8 path"))?;
    let ns_path = NSString::from_str(path_str);
    let url = NSURL::fileURLWithPath(&ns_path);
    let manager = NSFileManager::defaultManager();
    manager
        .trashItemAtURL_resultingItemURL_error(&url, None)
        .map_err(|err| std::io::Error::other(err.localizedDescription().to_string()))
}

/// Move a file to the OS Trash / Recycle Bin via `trash`. Never falls back to permanent removal;
/// on failure the caller leaves the file parked in `.locus-trash/` and increments `deferred`.
#[cfg(not(target_os = "macos"))]
pub fn move_to_system_trash(path: &Path) -> std::io::Result<()> {
    trash::delete(path).map_err(|err| std::io::Error::other(format!("system Trash failed: {err}")))
}

fn remove_journal_entry(store: &LocusStore, entry_id: &str) {
    let mut entries = load_journal(store);
    let before = entries.len();
    entries.retain(|e| e.id != entry_id);
    if entries.len() != before {
        let _ = save_journal(store, &entries);
    }
}

fn cleanup_empty_trash_dir(parked_path: &Path) {
    if let Some(dir) = parked_path.parent()
        && dir.file_name().is_some_and(|n| n == TRASH_DIR_NAME)
    {
        let _ = std::fs::remove_dir(dir);
    }
}
