//! Cross-platform binary lookup for `claude`, `codex` and Antigravity (`agy`).
//! Salvaged from the earlier Locus prototype.

use std::env;
use std::path::{Path, PathBuf};

fn candidate_filenames(name: &str) -> Vec<String> {
    if cfg!(windows) {
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".exe") || lower.ends_with(".cmd") || lower.ends_with(".bat") {
            vec![name.to_string()]
        } else {
            vec![
                format!("{name}.exe"),
                format!("{name}.cmd"),
                format!("{name}.bat"),
                name.to_string(),
            ]
        }
    } else {
        vec![name.to_string()]
    }
}

fn search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(path_var) = env::var_os("PATH") {
        dirs.extend(env::split_paths(&path_var));
    }

    #[cfg(unix)]
    {
        if let Some(home) = env::var_os("HOME") {
            let local_bin = PathBuf::from(home).join(".local").join("bin");
            if !dirs.contains(&local_bin) {
                dirs.push(local_bin);
            }
        }
        for extra in ["/opt/homebrew/bin", "/usr/local/bin"] {
            let p = PathBuf::from(extra);
            if !dirs.contains(&p) {
                dirs.push(p);
            }
        }
    }

    dirs
}

fn is_executable_file(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .map(|m| m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }

    #[cfg(not(unix))]
    {
        true
    }
}

pub fn find_binary(name: &str) -> Option<PathBuf> {
    find_in_dirs(name, &search_dirs())
}

fn find_in_dirs(name: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    let filenames = candidate_filenames(name);
    for dir in dirs {
        for filename in &filenames {
            let candidate = dir.join(filename);
            if is_executable_file(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

fn ignore_clis() -> bool {
    env::var("LOCUS_IGNORE_CLIS")
        .map(|v| matches!(v.trim(), "1" | "true" | "TRUE" | "yes"))
        .unwrap_or(false)
}

pub fn find_claude_binary() -> Option<PathBuf> {
    if ignore_clis() {
        return None;
    }
    find_binary("claude")
}

pub fn find_codex_binary() -> Option<PathBuf> {
    if ignore_clis() {
        return None;
    }
    find_binary("codex")
}

/// `agy` or `antigravity` on `PATH` and in the usual install folders, then the CLI that
/// T3 Code bundles on macOS.
pub fn find_antigravity_binary() -> Option<PathBuf> {
    if ignore_clis() {
        return None;
    }
    let home = env::var_os("HOME")
        .filter(|s| !s.is_empty())
        .or_else(|| {
            #[cfg(windows)]
            {
                env::var_os("USERPROFILE").filter(|s| !s.is_empty())
            }
            #[cfg(not(windows))]
            {
                None
            }
        })
        .map(PathBuf::from);
    let mut dirs = search_dirs();
    if let Some(home) = &home {
        dirs.push(home.join(".antigravity-cli").join("bin"));
    }
    ["agy", "antigravity"]
        .into_iter()
        .find_map(|name| find_in_dirs(name, &dirs))
        .or_else(|| t3_antigravity_binary(home.as_deref()?, t3_platform()?))
}

fn t3_platform() -> Option<&'static str> {
    if !cfg!(target_os = "macos") {
        None
    } else if cfg!(target_arch = "aarch64") {
        Some("darwin-arm64")
    } else if cfg!(target_arch = "x86_64") {
        Some("darwin-x64")
    } else {
        None
    }
}

/// The release that `active.json` under T3 Code's tools folder points at.
fn t3_antigravity_binary(home: &Path, platform: &str) -> Option<PathBuf> {
    let root = home.join(".t3/tools/antigravity-acp").join(platform);
    let active = std::fs::read_to_string(root.join("active.json")).ok()?;
    let active: serde_json::Value = serde_json::from_str(&active).ok()?;
    let release = active["releaseId"].as_str()?;
    // One plain folder name, so the file cannot point outside `versions`.
    if release.is_empty() || release == ".." || release.contains(['/', '\\']) {
        return None;
    }
    let binary = root.join("versions").join(release).join("antigravity");
    is_executable_file(&binary).then_some(binary)
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn t3_bundled_antigravity_follows_active_json_only_to_an_executable() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".t3/tools/antigravity-acp/darwin-arm64");
        let binary = root.join("versions/abc123/antigravity");
        std::fs::create_dir_all(binary.parent().unwrap()).unwrap();
        let find = || t3_antigravity_binary(home.path(), "darwin-arm64");
        assert_eq!(find(), None);

        std::fs::write(root.join("active.json"), r#"{"releaseId":"abc123"}"#).unwrap();
        std::fs::write(&binary, "#!/bin/sh\n").unwrap();
        assert_eq!(find(), None, "not executable yet");

        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o555)).unwrap();
        assert_eq!(find(), Some(binary));

        std::fs::write(
            root.join("active.json"),
            r#"{"releaseId":"../versions/abc123"}"#,
        )
        .unwrap();
        assert_eq!(find(), None);
    }
}
