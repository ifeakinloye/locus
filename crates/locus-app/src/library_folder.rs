//! The folders on disk that projects keep their PDFs in. Nothing here deletes user files.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use locus_core::transfer::{FlagSet, SharedCriterion, SharedFlag};
use locus_core::{FlagPolarity, LocusStore};
use serde::{Deserialize, Serialize};

const NAME_LIMIT: usize = 80;
pub const PROJECT_CONFIG_FILE: &str = "locus-project.json";

/// Portable per-project configuration kept inside each project folder as `locus-project.json`.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectFolderConfig {
    #[serde(default = "default_config_version")]
    pub version: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub covidence_url: Option<String>,
    #[serde(default)]
    pub protocol: String,
    #[serde(default)]
    pub criteria: Vec<SharedCriterion>,
    #[serde(default)]
    pub flags: FlagSet,
}

fn default_config_version() -> u32 {
    1
}

/// Write `<folder>/locus-project.json` atomically from the current project row, criteria and flags.
pub fn write_project_config(
    store: &LocusStore,
    project_id: &str,
    folder: &Path,
) -> std::io::Result<()> {
    let Ok(Some(project)) = store.get_project(project_id) else {
        return Ok(());
    };
    let criteria = store
        .list_criteria(project_id)
        .unwrap_or_default()
        .iter()
        .map(SharedCriterion::from)
        .collect();
    let flags = FlagSet::from_flags(&store.list_flags(project_id).unwrap_or_default());
    let config = ProjectFolderConfig {
        version: 1,
        name: project.name,
        symbol: project.symbol,
        covidence_url: project.covidence_url,
        protocol: project.protocol_text,
        criteria,
        flags,
    };
    let json = serde_json::to_string_pretty(&config)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    std::fs::create_dir_all(folder)?;
    let dest = folder.join(PROJECT_CONFIG_FILE);
    let partial = folder.join(format!(".locus-project.{}.part", uuid::Uuid::new_v4()));
    let written = std::fs::write(&partial, format!("{json}\n"))
        .and_then(|()| std::fs::rename(&partial, &dest));
    if written.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    written
}

/// Read `<folder>/locus-project.json` if present and valid.
pub fn read_project_config(folder: &Path) -> Option<ProjectFolderConfig> {
    let raw = std::fs::read_to_string(folder.join(PROJECT_CONFIG_FILE)).ok()?;
    serde_json::from_str(&raw).ok()
}

pub fn has_project_config(folder: &Path) -> bool {
    folder.join(PROJECT_CONFIG_FILE).is_file()
}

/// Restore symbol, Covidence link, protocol, criteria, and flags from a folder config onto a
/// newly created project.
pub fn apply_project_config_to_store(
    store: &LocusStore,
    project_id: &str,
    config: &ProjectFolderConfig,
) -> locus_core::Result<()> {
    if config.symbol.is_some() {
        store.set_project_symbol(project_id, config.symbol.as_deref())?;
    }
    if config.covidence_url.is_some() {
        store.set_project_covidence_url(project_id, config.covidence_url.as_deref())?;
    }
    if !config.criteria.is_empty() {
        let items: Vec<_> = config
            .criteria
            .iter()
            .map(|c| {
                (
                    c.title.clone(),
                    c.description.clone(),
                    c.kind,
                    c.options.clone(),
                    c.approved,
                )
            })
            .collect();
        store.replace_criteria_with_options(project_id, &items)?;
    }
    for (polarity, list) in [
        (FlagPolarity::Positive, &config.flags.include),
        (FlagPolarity::Negative, &config.flags.exclude),
        (FlagPolarity::Neutral, &config.flags.neutral),
    ] {
        for flag in list {
            match flag {
                SharedFlag::Keyword(term) => {
                    let trimmed = term.trim();
                    if !trimmed.is_empty() {
                        store.add_flag(
                            project_id,
                            trimmed,
                            polarity,
                            &[trimmed.to_string()],
                            true,
                        )?;
                    }
                }
                SharedFlag::Group {
                    name,
                    terms,
                    enabled,
                } => {
                    let trimmed = name.trim();
                    if !trimmed.is_empty() {
                        let terms = if terms.is_empty() {
                            vec![trimmed.to_string()]
                        } else {
                            terms.clone()
                        };
                        store.add_flag(project_id, trimmed, polarity, &terms, *enabled)?;
                    }
                }
            }
        }
    }
    Ok(())
}

/// What the folders hold that the library does not.
#[derive(Debug, Default)]
pub struct LibraryScanResult {
    /// (project ID, PDFs) for projects whose folder gained files.
    pub new_pdfs_by_project: Vec<(String, Vec<PathBuf>)>,
    /// (name, folder, PDFs) for folders in the library that are no project yet.
    pub new_project_folders: Vec<(String, PathBuf, Vec<PathBuf>)>,
}

/// The hidden placeholder iCloud Drive leaves beside an evicted file (`foo.pdf` -> `.foo.pdf.icloud`).
pub fn icloud_placeholder_path(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_string_lossy();
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    Some(parent.join(format!(".{name}.icloud")))
}

/// True when the PDF itself is present, or when iCloud Drive has left a placeholder for it.
pub fn pdf_exists_or_icloud(path: &Path) -> bool {
    path.exists() || icloud_placeholder_path(path).is_some_and(|p| p.exists())
}

/// True when `path` is a direct child of `root` (and not `root` itself).
pub fn is_direct_child_of(path: &Path, root: &Path) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    let root_norm = normalize_path(root);
    normalize_path(parent) == root_norm && normalize_path(path) != root_norm
}

/// Project IDs whose managed folder directly inside a reachable `library_root` no longer exists.
/// Never triggers when `library_root` itself is missing or unreachable (e.g. unmounted drive).
pub fn detect_vanished_project_folders(
    library_root: Option<&Path>,
    projects: &[(String, Option<PathBuf>)],
) -> Vec<String> {
    let Some(root) = library_root.filter(|r| r.is_dir()) else {
        return Vec::new();
    };
    projects
        .iter()
        .filter_map(|(id, folder)| {
            let folder = folder.as_deref()?;
            if is_direct_child_of(folder, root) && !folder.exists() {
                Some(id.clone())
            } else {
                None
            }
        })
        .collect()
}

/// Check linked papers inside reachable project folders for Finder deletion or restoration.
/// Papers whose project folder is unreachable (e.g. disconnected drive) are left untouched.
#[allow(dead_code)]
pub fn detect_missing_and_restored(
    projects: &[(String, Option<PathBuf>)],
    papers: &[(String, String, String)],
    currently_missing: &HashSet<String>,
) -> (Vec<String>, Vec<String>) {
    detect_missing_and_restored_in_library(None, projects, papers, currently_missing)
}

/// Like `detect_missing_and_restored`, and also marks papers missing when their managed project
/// folder directly inside a reachable `library_root` was deleted in Finder.
pub fn detect_missing_and_restored_in_library(
    library_root: Option<&Path>,
    projects: &[(String, Option<PathBuf>)],
    papers: &[(String, String, String)],
    currently_missing: &HashSet<String>,
) -> (Vec<String>, Vec<String>) {
    let root_reachable = library_root.filter(|r| r.is_dir());
    let reachable: HashSet<&str> = projects
        .iter()
        .filter(|(_, folder)| {
            folder.as_ref().is_some_and(|f| {
                f.is_dir()
                    || root_reachable.is_some_and(|root| is_direct_child_of(f, root))
            })
        })
        .map(|(id, _)| id.as_str())
        .collect();
    let mut missing = Vec::new();
    let mut restored = Vec::new();
    for (project_id, paper_id, file_path) in papers {
        if file_path.is_empty() || !reachable.contains(project_id.as_str()) {
            continue;
        }
        let path = Path::new(file_path);
        if pdf_exists_or_icloud(path) {
            if currently_missing.contains(paper_id) {
                restored.push(paper_id.clone());
            }
        } else {
            missing.push(paper_id.clone());
        }
    }
    (missing, restored)
}

pub fn default_library_folder() -> PathBuf {
    match std::env::home_dir() {
        Some(home) => home.join("Documents").join("Locus"),
        None => LocusStore::default_db_path()
            .parent()
            .unwrap_or(Path::new("."))
            .join("Projects"),
    }
}

/// The path with the home folder shortened to `~`.
pub fn display_folder_path(path: &Path) -> String {
    let home = std::env::home_dir().filter(|h| !h.as_os_str().is_empty());
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => Path::new("~").join(rest).display().to_string(),
        None => path.display().to_string(),
    }
}

/// A project name made safe to use as a folder name.
pub fn safe_folder_name(name: &str) -> String {
    let edge = |c: char| c == '.' || c.is_whitespace();
    let spaced: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let joined = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    let capped: String = joined.trim_matches(edge).chars().take(NAME_LIMIT).collect();
    let trimmed = capped.trim_matches(edge);
    if trimmed.is_empty() {
        "Untitled project".into()
    } else {
        trimmed.into()
    }
}

/// The canonical form of a path, or the path itself when it does not exist.
pub fn normalize_path(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn is_hidden(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with('.'))
}

/// An existing folder can be taken over only while it holds nothing the user would miss.
fn is_empty_folder(path: &Path) -> bool {
    std::fs::read_dir(path)
        .is_ok_and(|mut entries| entries.all(|e| e.is_ok_and(|e| is_hidden(&e.path()))))
}

/// Create a folder for a project, numbering the name when another one has it.
pub fn ensure_project_folder(
    library_root: &Path,
    project_name: &str,
    used_folders: &[PathBuf],
) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(library_root)?;
    let name = safe_folder_name(project_name);
    // Compared without case, as macOS and Windows file systems do.
    let key = |p: &Path| normalize_path(p).to_string_lossy().to_lowercase();
    let used: HashSet<String> = used_folders.iter().map(|p| key(p)).collect();
    let mut n = 1;
    loop {
        let folder = match n {
            1 => library_root.join(&name),
            _ => library_root.join(format!("{name} {n}")),
        };
        if !used.contains(&key(&folder)) && (!folder.exists() || is_empty_folder(&folder)) {
            std::fs::create_dir_all(&folder)?;
            return Ok(folder);
        }
        n += 1;
    }
}

fn same_contents(a: &Path, b: &Path) -> std::io::Result<bool> {
    Ok(std::fs::metadata(a)?.len() == std::fs::metadata(b)?.len()
        && std::fs::read(a)? == std::fs::read(b)?)
}

/// Put a copy of a PDF in the project's folder and return where it is. A file already there,
/// or an identical one of the same name, is used as it is.
pub fn copy_pdf_into_project_folder(
    source: &Path,
    project_folder: &Path,
) -> std::io::Result<PathBuf> {
    let inside = source
        .parent()
        .is_some_and(|p| normalize_path(p).starts_with(normalize_path(project_folder)));
    if inside || source.starts_with(project_folder) {
        return Ok(source.to_path_buf());
    }
    std::fs::create_dir_all(project_folder)?;
    let Some(name) = source.file_name() else {
        return Err(std::io::ErrorKind::InvalidInput.into());
    };
    let stem = source.file_stem().unwrap_or(name).to_string_lossy();
    let extension = source
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let mut dest = project_folder.join(name);
    let mut n = 2;
    while dest.exists() {
        if same_contents(source, &dest)? {
            return Ok(dest);
        }
        dest = project_folder.join(format!("{stem} ({n}){extension}"));
        n += 1;
    }
    // Copied under a hidden name first, so a scan never sees half a file.
    let partial = project_folder.join(format!(".{}.part", uuid::Uuid::new_v4()));
    let copied = std::fs::copy(source, &partial).and_then(|_| std::fs::rename(&partial, &dest));
    if copied.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    copied.map(|()| dest)
}

/// The visible PDFs directly inside a folder, in path order.
fn pdfs_in(folder: &Path) -> Vec<PathBuf> {
    let mut pdfs: Vec<PathBuf> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            !is_hidden(p)
                && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
                && p.is_file()
        })
        .collect();
    pdfs.sort();
    pdfs
}

/// The visible folders directly inside a folder, in path order.
fn subfolders(root: &Path) -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| !is_hidden(p) && p.is_dir())
        .collect();
    folders.sort();
    folders
}

pub fn count_subfolders_with_pdfs(root: &Path) -> usize {
    subfolders(root)
        .iter()
        .filter(|f| !pdfs_in(f).is_empty() || has_project_config(f))
        .count()
}

/// Find PDFs in project folders, and folders of PDFs in the library, that are not in Locus.
/// The paths passed in are expected to be normalized.
pub fn scan_library_changes(
    library_root: Option<&Path>,
    projects: &[(String, Option<PathBuf>)],
    known_paper_paths: &HashMap<String, HashSet<PathBuf>>,
    ignored_paths: &HashSet<PathBuf>,
    ignored_folders: &HashSet<PathBuf>,
) -> LibraryScanResult {
    let mut result = LibraryScanResult::default();
    let mut claimed = HashSet::new();
    for (id, folder) in projects {
        let Some(folder) = folder else {
            continue;
        };
        claimed.insert(normalize_path(folder));
        let known = known_paper_paths.get(id);
        let new: Vec<PathBuf> = pdfs_in(folder)
            .into_iter()
            .filter(|p| {
                let p = normalize_path(p);
                !ignored_paths.contains(&p) && !known.is_some_and(|k| k.contains(&p))
            })
            .collect();
        if !new.is_empty() {
            result.new_pdfs_by_project.push((id.clone(), new));
        }
    }
    for folder in library_root.map(subfolders).unwrap_or_default() {
        let Some(name) = folder.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        let unnamed = ["untitled folder", "new folder"]
            .iter()
            .any(|n| name.eq_ignore_ascii_case(n));
        let normal = normalize_path(&folder);
        if unnamed || claimed.contains(&normal) || ignored_folders.contains(&normal) {
            continue;
        }
        let pdfs: Vec<PathBuf> = pdfs_in(&folder)
            .into_iter()
            .filter(|p| {
                let p = normalize_path(p);
                !ignored_paths.contains(&p) && !known_paper_paths.values().any(|k| k.contains(&p))
            })
            .collect();
        if !pdfs.is_empty() || has_project_config(&folder) {
            result.new_project_folders.push((name, folder, pdfs));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, contents: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    #[test]
    fn folder_names_are_made_safe() {
        assert_eq!(safe_folder_name("  Sleep: CBT / kids?  "), "Sleep CBT kids");
        assert_eq!(safe_folder_name("..hidden.."), "hidden");
        assert_eq!(safe_folder_name(" /:*. "), "Untitled project");
        assert_eq!(safe_folder_name(&"a".repeat(200)).len(), NAME_LIMIT);
    }

    #[test]
    fn a_taken_name_is_numbered_and_an_empty_folder_is_reused() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Locus");
        let first = ensure_project_folder(&root, "Review", &[]).unwrap();
        assert_eq!(first, root.join("Review"));
        assert_eq!(ensure_project_folder(&root, "Review", &[]).unwrap(), first);
        let second = ensure_project_folder(&root, "review", std::slice::from_ref(&first)).unwrap();
        assert_eq!(second, root.join("review 2"));
        write(&first.join("a.pdf"), "a");
        let third = ensure_project_folder(&root, "Review", &[second]).unwrap();
        assert_eq!(third, root.join("Review 3"));
    }

    #[test]
    fn copies_keep_their_name_and_never_replace_a_different_file() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("project");
        let one = dir.path().join("one/study.pdf");
        let two = dir.path().join("two/study.pdf");
        write(&one, "one");
        write(&two, "two");

        let kept = copy_pdf_into_project_folder(&one, &folder).unwrap();
        assert_eq!(kept, folder.join("study.pdf"));
        assert_eq!(copy_pdf_into_project_folder(&one, &folder).unwrap(), kept);
        assert_eq!(copy_pdf_into_project_folder(&kept, &folder).unwrap(), kept);
        let other = copy_pdf_into_project_folder(&two, &folder).unwrap();
        assert_eq!(other, folder.join("study (2).pdf"));
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), "one");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);
    }

    #[test]
    fn a_scan_finds_new_papers_and_new_project_folders() {
        let dir = tempfile::tempdir().unwrap();
        let root = normalize_path(dir.path());
        for file in [
            "Mine/known.pdf",
            "Mine/new.PDF",
            "Mine/removed.pdf",
            "Mine/.hidden.pdf",
            "Mine/notes.txt",
            "Fresh/b.pdf",
            "Fresh/a.pdf",
            "Deleted/a.pdf",
            "untitled folder/a.pdf",
            ".trash/a.pdf",
            "Empty/notes.txt",
        ] {
            write(&root.join(file), "x");
        }
        let projects = [("p".to_string(), Some(root.join("Mine")))];
        let known = HashMap::from([("p".into(), HashSet::from([root.join("Mine/known.pdf")]))]);
        let found = scan_library_changes(
            Some(&root),
            &projects,
            &known,
            &HashSet::from([root.join("Mine/removed.pdf")]),
            &HashSet::from([root.join("Deleted")]),
        );
        assert_eq!(
            found.new_pdfs_by_project,
            [("p".to_string(), vec![root.join("Mine/new.PDF")])]
        );
        assert_eq!(
            found.new_project_folders,
            [(
                "Fresh".to_string(),
                root.join("Fresh"),
                vec![root.join("Fresh/a.pdf"), root.join("Fresh/b.pdf")]
            )]
        );
        assert_eq!(count_subfolders_with_pdfs(&root), 4);
    }

    #[test]
    fn project_config_round_trips_protocol_symbol_criteria_and_flags() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Cardio");
        let source_store = LocusStore::open_in_memory().unwrap();
        let project = source_store
            .create_project("Cardio Review", "Include RCTs in adults.")
            .unwrap();
        source_store
            .set_project_symbol(&project.id, Some("❤️"))
            .unwrap();
        source_store
            .set_project_covidence_url(&project.id, Some("https://app.covidence.org/reviews/42"))
            .unwrap();
        source_store
            .add_criterion_with_options(
                &project.id,
                "Study design",
                "Randomized or cohort",
                locus_core::CriterionKind::OneOf,
                &["RCT".into(), "Cohort".into()],
                true,
            )
            .unwrap();
        source_store
            .add_flag(
                &project.id,
                "randomized",
                FlagPolarity::Positive,
                &["randomized".into()],
                true,
            )
            .unwrap();
        source_store
            .add_flag(
                &project.id,
                "Pediatric",
                FlagPolarity::Negative,
                &["child".into(), "infant".into()],
                false,
            )
            .unwrap();

        write_project_config(&source_store, &project.id, &folder).unwrap();
        assert!(has_project_config(&folder));

        let loaded = read_project_config(&folder).expect("config parses cleanly");
        assert_eq!(loaded.name, "Cardio Review");
        assert_eq!(loaded.symbol.as_deref(), Some("❤️"));
        assert_eq!(
            loaded.covidence_url.as_deref(),
            Some("https://app.covidence.org/reviews/42")
        );
        assert_eq!(loaded.protocol, "Include RCTs in adults.");
        assert_eq!(loaded.criteria.len(), 1);
        assert_eq!(loaded.criteria[0].options, vec!["RCT", "Cohort"]);

        let dest_store = LocusStore::open_in_memory().unwrap();
        let restored = dest_store
            .create_project(&loaded.name, &loaded.protocol)
            .unwrap();
        apply_project_config_to_store(&dest_store, &restored.id, &loaded).unwrap();
        let reloaded = dest_store.get_project(&restored.id).unwrap().unwrap();
        assert_eq!(reloaded.symbol.as_deref(), Some("❤️"));
        assert_eq!(
            reloaded.covidence_url.as_deref(),
            Some("https://app.covidence.org/reviews/42")
        );
        let criteria = dest_store.list_criteria(&restored.id).unwrap();
        assert_eq!(criteria.len(), 1);
        assert_eq!(criteria[0].options, vec!["RCT", "Cohort"]);
        let flags = dest_store.list_flags(&restored.id).unwrap();
        assert_eq!(flags.len(), 2);
        assert!(
            flags
                .iter()
                .any(|f| f.name == "Pediatric" && !f.enabled && f.terms.len() == 2)
        );
    }
}
