//! On-disk layout, scan, and deletion for built-in local models.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use super::catalog::{CatalogModel, ModelId, catalog};
use super::download::InstallState;

/// Root directory where built-in models are stored (`<db_dir>/models`).
pub fn models_dir(base_dir: &Path) -> PathBuf {
    base_dir.join("models")
}

/// Directory containing a specific model's pinned revision files.
pub fn model_dir(base_dir: &Path, model: &CatalogModel) -> PathBuf {
    models_dir(base_dir).join(model.id).join(model.revision)
}

/// Path for a partial download file (`<file>.part`).
pub fn part_path(dir: &Path, file_name: &str) -> PathBuf {
    dir.join(format!("{file_name}.part"))
}

/// Returns `true` when `path` is a regular file (not a symlink or directory) with exact length.
pub(crate) fn is_regular_file_with_len(path: &Path, expected_len: u64) -> bool {
    std::fs::symlink_metadata(path)
        .map(|meta| meta.is_file() && meta.len() == expected_len)
        .unwrap_or(false)
}

/// Returns the byte length of `path` if it exists as a regular file.
pub(crate) fn regular_file_len(path: &Path) -> Option<u64> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    meta.is_file().then_some(meta.len())
}

/// Returns `true` only when every file in `model.files` exists as a regular file
/// at its exact expected byte length.
pub fn is_installed(base_dir: &Path, model: &CatalogModel) -> bool {
    if model.files.is_empty() {
        return false;
    }
    let dir = model_dir(base_dir, model);
    model
        .files
        .iter()
        .all(|file| is_regular_file_with_len(&dir.join(file.name), file.bytes))
}

/// Returns the path to `model.files[0]` when the model is fully installed.
/// `llama-server` loads the first shard and auto-discovers remaining shards in the same directory.
pub fn first_model_file(base_dir: &Path, model: &CatalogModel) -> Option<PathBuf> {
    if !is_installed(base_dir, model) {
        return None;
    }
    let first = model.files.first()?;
    Some(model_dir(base_dir, model).join(first.name))
}

/// Scans every catalog model under `base_dir` into its on-disk [`InstallState`].
///
/// - All files present at exact sizes -> [`InstallState::Installed`]
/// - Any completed file or `.part` file present -> [`InstallState::Paused`]
///   (so quitting mid-download never auto-resumes on next launch)
/// - No files present -> omitted from the returned map
pub fn scan_installed(base_dir: &Path) -> BTreeMap<ModelId, InstallState> {
    scan_installed_models(base_dir, catalog())
}

pub(crate) fn scan_installed_models(
    base_dir: &Path,
    models: &[CatalogModel],
) -> BTreeMap<ModelId, InstallState> {
    let mut states = BTreeMap::new();
    for model in models {
        if let Some(state) = scan_single_model(base_dir, model) {
            states.insert(model.id, state);
        }
    }
    states
}

fn scan_single_model(base_dir: &Path, model: &CatalogModel) -> Option<InstallState> {
    if model.files.is_empty() {
        return None;
    }
    if is_installed(base_dir, model) {
        return Some(InstallState::Installed);
    }

    let dir = model_dir(base_dir, model);
    let mut any_present = false;
    let mut done = 0u64;

    for file in model.files {
        let final_len = regular_file_len(&dir.join(file.name));
        let part_len = regular_file_len(&part_path(&dir, file.name));

        if final_len == Some(file.bytes) {
            any_present = true;
            done = done.saturating_add(file.bytes);
        } else if let Some(len) = part_len {
            any_present = true;
            done = done.saturating_add(len.min(file.bytes));
        } else if let Some(len) = final_len {
            any_present = true;
            done = done.saturating_add(len.min(file.bytes));
        }
    }

    any_present.then_some(InstallState::Paused {
        done,
        total: model.total_bytes(),
    })
}

/// Removes `<base_dir>/models/<model.id>/<model.revision>` and cleans up
/// `<base_dir>/models/<model.id>` if it is now empty.
pub fn delete_model_files(base_dir: &Path, model: &CatalogModel) -> io::Result<()> {
    let rev_dir = model_dir(base_dir, model);
    match std::fs::remove_dir_all(&rev_dir) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }

    remove_dir_if_empty(&models_dir(base_dir).join(model.id));
    Ok(())
}

/// Removes `.part` files for `model` and cleans up the revision and model directories
/// if they become empty.
pub fn discard_partial_files(base_dir: &Path, model: &CatalogModel) -> io::Result<()> {
    let rev_dir = model_dir(base_dir, model);
    for file in model.files {
        let part = part_path(&rev_dir, file.name);
        match std::fs::remove_file(&part) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
    }

    remove_dir_if_empty(&rev_dir);
    remove_dir_if_empty(&models_dir(base_dir).join(model.id));
    Ok(())
}

fn remove_dir_if_empty(dir: &Path) {
    let is_empty = std::fs::read_dir(dir)
        .map(|mut entries| entries.next().is_none())
        .unwrap_or(false);
    if is_empty {
        let _ = std::fs::remove_dir(dir);
    }
}

/// Sums the byte size of all regular files under `<base_dir>/models/`.
pub fn total_storage_bytes(base_dir: &Path) -> u64 {
    sum_regular_files(&models_dir(base_dir))
}

fn sum_regular_files(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };

    let mut total = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_file() {
            total = total.saturating_add(meta.len());
        } else if meta.is_dir() {
            total = total.saturating_add(sum_regular_files(&path));
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builtin::catalog::{CatalogFile, ModelRole};

    const SINGLE_FILES: &[CatalogFile] = &[CatalogFile {
        name: "model.gguf",
        bytes: 10,
        sha256: "0000000000000000000000000000000000000000000000000000000000000000",
    }];

    const SINGLE_MODEL: CatalogModel = CatalogModel {
        id: "test-single",
        name: "Test Single",
        role: ModelRole::Light,
        repo: "org/test-single",
        revision: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        files: SINGLE_FILES,
        resident_bytes: None,
        fit_bytes: 10,
        terms: None,
    };

    const SHARD_FILES: &[CatalogFile] = &[
        CatalogFile {
            name: "model-00001-of-00002.gguf",
            bytes: 6,
            sha256: "0000000000000000000000000000000000000000000000000000000000000000",
        },
        CatalogFile {
            name: "model-00002-of-00002.gguf",
            bytes: 8,
            sha256: "0000000000000000000000000000000000000000000000000000000000000000",
        },
    ];

    const SHARD_MODEL: CatalogModel = CatalogModel {
        id: "test-sharded",
        name: "Test Sharded",
        role: ModelRole::General,
        repo: "org/test-sharded",
        revision: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        files: SHARD_FILES,
        resident_bytes: None,
        fit_bytes: 14,
        terms: None,
    };

    #[test]
    fn scan_reports_paused_for_partial_and_installed_for_complete() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let models = [SINGLE_MODEL, SHARD_MODEL];

        assert!(scan_installed_models(tmp.path(), &models).is_empty());
        assert!(!is_installed(tmp.path(), &SINGLE_MODEL));
        assert_eq!(first_model_file(tmp.path(), &SINGLE_MODEL), None);

        // Complete single model.
        let single_dir = model_dir(tmp.path(), &SINGLE_MODEL);
        std::fs::create_dir_all(&single_dir).expect("mkdir");
        std::fs::write(single_dir.join("model.gguf"), b"0123456789").expect("write");

        // Sharded model: shard 1 complete, shard 2 partial (over-sized part clamped to file.bytes).
        let shard_dir = model_dir(tmp.path(), &SHARD_MODEL);
        std::fs::create_dir_all(&shard_dir).expect("mkdir");
        std::fs::write(shard_dir.join("model-00001-of-00002.gguf"), b"123456").expect("write");
        std::fs::write(part_path(&shard_dir, "model-00002-of-00002.gguf"), b"abcd").expect("write");

        let scanned = scan_installed_models(tmp.path(), &models);
        assert_eq!(scanned.get("test-single"), Some(&InstallState::Installed));
        assert_eq!(
            scanned.get("test-sharded"),
            Some(&InstallState::Paused { done: 10, total: 14 })
        );
        assert!(is_installed(tmp.path(), &SINGLE_MODEL));
        assert!(!is_installed(tmp.path(), &SHARD_MODEL));
        assert_eq!(
            first_model_file(tmp.path(), &SINGLE_MODEL),
            Some(single_dir.join("model.gguf"))
        );
        assert_eq!(first_model_file(tmp.path(), &SHARD_MODEL), None);
        assert_eq!(total_storage_bytes(tmp.path()), 20);

        // Oversized .part clamps to file.bytes in scan_installed.
        std::fs::write(
            part_path(&shard_dir, "model-00002-of-00002.gguf"),
            b"0123456789extra",
        )
        .expect("write");
        let scanned = scan_installed_models(tmp.path(), &models);
        assert_eq!(
            scanned.get("test-sharded"),
            Some(&InstallState::Paused { done: 14, total: 14 })
        );
        assert!(!is_installed(tmp.path(), &SHARD_MODEL));

        // Finishing shard 2 transitions to Installed and exposes shard 1 as first_model_file.
        std::fs::rename(
            part_path(&shard_dir, "model-00002-of-00002.gguf"),
            shard_dir.join("model-00002-of-00002.gguf"),
        )
        .expect("rename");
        // Wrong size still not installed.
        assert!(!is_installed(tmp.path(), &SHARD_MODEL));

        std::fs::write(shard_dir.join("model-00002-of-00002.gguf"), b"12345678").expect("write");
        let scanned = scan_installed_models(tmp.path(), &models);
        assert_eq!(scanned.get("test-sharded"), Some(&InstallState::Installed));
        assert_eq!(
            first_model_file(tmp.path(), &SHARD_MODEL),
            Some(shard_dir.join("model-00001-of-00002.gguf"))
        );
    }

    #[test]
    fn delete_and_discard_clean_up_directories() {
        let tmp = tempfile::tempdir().expect("tempdir");

        // Discard removes .part and leaves completed shard in place.
        let shard_dir = model_dir(tmp.path(), &SHARD_MODEL);
        std::fs::create_dir_all(&shard_dir).expect("mkdir");
        std::fs::write(shard_dir.join("model-00001-of-00002.gguf"), b"123456").expect("write");
        let shard2_part = part_path(&shard_dir, "model-00002-of-00002.gguf");
        std::fs::write(&shard2_part, b"12").expect("write");

        discard_partial_files(tmp.path(), &SHARD_MODEL).expect("discard");
        assert!(!shard2_part.exists());
        assert!(shard_dir.join("model-00001-of-00002.gguf").exists());

        // Delete removes revision dir and empty parent model dir.
        delete_model_files(tmp.path(), &SHARD_MODEL).expect("delete");
        assert!(!shard_dir.exists());
        assert!(!models_dir(tmp.path()).join(SHARD_MODEL.id).exists());

        // Deleting a non-existent model is Ok.
        delete_model_files(tmp.path(), &SHARD_MODEL).expect("delete missing");

        // Discard on a model with only .part files cleans up empty revision and model dirs.
        let single_dir = model_dir(tmp.path(), &SINGLE_MODEL);
        std::fs::create_dir_all(&single_dir).expect("mkdir");
        std::fs::write(part_path(&single_dir, "model.gguf"), b"123").expect("write");
        discard_partial_files(tmp.path(), &SINGLE_MODEL).expect("discard single");
        assert!(!single_dir.exists());
        assert!(!models_dir(tmp.path()).join(SINGLE_MODEL.id).exists());
    }
}
