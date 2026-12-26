//! GitHub Releases update checker (static `locus-update.json` manifest) and macOS in-app atomic updater.

use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;
#[cfg(target_os = "macos")]
use std::time::Instant;

use semver::Version;
#[cfg(target_os = "macos")]
use sha2::{Digest, Sha256};
#[cfg(target_os = "macos")]
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc::UnboundedSender;

pub const GITHUB_REPO: &str = "ifeakinloye/locus";
pub const BUNDLE_ID: &str = "io.github.ifeakinloye.locus";
pub const FINISH_UPDATE_ARG: &str = "--finish-update";
pub const MAX_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;
pub const UPDATE_MANIFEST_URL: &str =
    "https://github.com/ifeakinloye/locus/releases/latest/download/locus-update.json";

#[cfg(any(target_os = "macos", test))]
const EXPECTED_TEAM_ID: &str = "A35B6H92FY";
const ALLOWED_DOWNLOAD_PREFIX: &str = "https://github.com/ifeakinloye/locus/releases/download/";
const ALLOWED_RELEASE_PAGE_PREFIX: &str = "https://github.com/ifeakinloye/locus/releases/";
const INLINE_SHA256_PREFIX: &str = "sha256:";
const STAGING_PREFIX: &str = "locus-update-";
const MAX_RELEASE_NOTES: usize = 3;
#[cfg(target_os = "macos")]
const PROGRESS_BYTE_STEP: u64 = 64 * 1024;
#[cfg(target_os = "macos")]
const PROGRESS_TIME_STEP: Duration = Duration::from_millis(100);
#[cfg(target_os = "macos")]
const WAIT_FOR_EXIT_TIMEOUT: Duration = Duration::from_secs(15);

#[cfg(any(target_os = "macos", test))]
fn expected_team_id() -> &'static str {
    match option_env!("LOCUS_APPLE_TEAM_ID") {
        Some(id) if !id.is_empty() => id,
        _ => EXPECTED_TEAM_ID,
    }
}

fn is_allowed_download_url(url: &str) -> bool {
    url.starts_with(ALLOWED_DOWNLOAD_PREFIX)
        && !url.chars().any(|c| c.is_control() || c.is_whitespace())
}

fn is_allowed_release_url(url: &str) -> bool {
    url.starts_with(ALLOWED_RELEASE_PAGE_PREFIX)
        && !url.chars().any(|c| {
            c.is_control()
                || matches!(c, ' ' | '"' | '\'' | '&' | '|' | '^' | '<' | '>' | '%' | '`')
        })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseAsset {
    pub name: String,
    pub url: String,
    pub bytes: Option<u64>,
    pub sha256_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    pub tag: String,
    pub notes: Vec<String>,
    pub release_url: String,
    pub zip: Option<ReleaseAsset>,
    pub dmg: Option<ReleaseAsset>,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AssetKind {
    Zip,
    Dmg,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateError {
    Network(String),
    InvalidRelease(String),
    Integrity(String),
    Signature(String),
    Permission(String),
    Install(String),
    Relaunch(String),
}

impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Network(msg)
            | Self::InvalidRelease(msg)
            | Self::Integrity(msg)
            | Self::Signature(msg)
            | Self::Permission(msg)
            | Self::Install(msg)
            | Self::Relaunch(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for UpdateError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateState {
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    Downloading {
        release: Release,
        received: u64,
        total: Option<u64>,
        asset: AssetKind,
    },
    Verifying {
        release: Release,
        asset: AssetKind,
    },
    ReadyToRelaunch {
        release: Release,
        staged: PathBuf,
    },
    Manual {
        release: Release,
        dmg: PathBuf,
    },
    Installing(Release),
    Failed {
        release: Option<Release>,
        error: UpdateError,
    },
}

impl UpdateState {
    /// Whether a new check would lose nothing: no release is known and none is being looked for.
    pub fn can_check(&self) -> bool {
        matches!(
            self,
            Self::Idle | Self::UpToDate | Self::Failed { release: None, .. }
        )
    }

    pub fn release(&self) -> Option<&Release> {
        match self {
            Self::Idle | Self::Checking | Self::UpToDate => None,
            Self::Available(r)
            | Self::Downloading { release: r, .. }
            | Self::Verifying { release: r, .. }
            | Self::ReadyToRelaunch { release: r, .. }
            | Self::Manual { release: r, .. }
            | Self::Installing(r) => Some(r),
            Self::Failed { release, .. } => release.as_ref(),
        }
    }

    pub fn download_fraction(&self) -> Option<f32> {
        match self {
            Self::Downloading {
                received,
                total: Some(total),
                ..
            } if *total > 0 => Some((*received as f32 / *total as f32).clamp(0.0, 1.0)),
            _ => None,
        }
    }
}

pub fn current_version() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).expect("CARGO_PKG_VERSION is valid semver")
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    let b = bytes as f64;
    if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[allow(dead_code)]
pub fn current_arch() -> &'static str {
    normalize_arch(std::env::consts::ARCH)
}

pub fn current_platform_key() -> Option<&'static str> {
    platform_key_for(std::env::consts::OS, std::env::consts::ARCH)
}

fn platform_key_for(os: &str, arch: &str) -> Option<&'static str> {
    match (os, normalize_arch(arch)) {
        ("macos", "arm64") => Some("macos-arm64"),
        ("windows", "x86_64") => Some("windows-x86_64"),
        ("linux", "x86_64") => Some("linux-x86_64"),
        _ => None,
    }
}

fn normalize_arch(arch: &str) -> &'static str {
    match arch.trim().to_ascii_lowercase().as_str() {
        "arm64" | "aarch64" => "arm64",
        "x86_64" | "amd64" => "x86_64",
        "universal" => "universal",
        _ => "unknown",
    }
}

fn clean_note_line(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with('#') || trimmed.starts_with("<!--") || trimmed.starts_with("```") {
        return None;
    }
    if trimmed.to_ascii_lowercase().starts_with("full changelog") {
        return None;
    }
    let without_bullet = if let Some(rest) = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))
    {
        rest
    } else if let Some((prefix, rest)) = trimmed.split_once(". ")
        && !prefix.is_empty()
        && prefix.bytes().all(|b| b.is_ascii_digit())
    {
        rest
    } else {
        trimmed
    };
    let mut cleaned = strip_inline_markdown(without_bullet);
    cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.len() < 4 {
        return None;
    }
    if cleaned.chars().count() > 140 {
        let truncated: String = cleaned.chars().take(137).collect();
        cleaned = format!("{truncated}...");
    }
    Some(cleaned)
}

fn strip_inline_markdown(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '['
            && let Some(close_bracket) = chars[i + 1..].iter().position(|&c| c == ']')
        {
            let mid = i + 1 + close_bracket;
            if mid + 1 < chars.len()
                && chars[mid + 1] == '('
                && let Some(close_paren) = chars[mid + 2..].iter().position(|&c| c == ')')
            {
                for &c in &chars[i + 1..mid] {
                    out.push(c);
                }
                i = mid + 2 + close_paren + 1;
                continue;
            }
        }
        if matches!(chars[i], '`' | '*') {
            i += 1;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn extract_release_notes(body: Option<&str>) -> Vec<String> {
    let Some(body) = body else {
        return Vec::new();
    };
    body.lines()
        .filter_map(clean_note_line)
        .take(MAX_RELEASE_NOTES)
        .collect()
}

fn find_asset(
    assets: &[serde_json::Value],
    expected_name: &str,
) -> Result<Option<ReleaseAsset>, UpdateError> {
    let Some(entry) = assets
        .iter()
        .find(|item| item.get("name").and_then(|v| v.as_str()) == Some(expected_name))
    else {
        return Ok(None);
    };
    let url = entry
        .get("browser_download_url")
        .and_then(|v| v.as_str())
        .ok_or_else(|| {
            UpdateError::InvalidRelease(format!("Release asset {expected_name} is missing a URL."))
        })?;
    if !is_allowed_download_url(url) {
        return Err(UpdateError::InvalidRelease(format!(
            "Release asset {expected_name} does not use an allowed HTTPS GitHub Releases URL."
        )));
    }
    let bytes = entry.get("size").and_then(|v| v.as_u64());
    let sha_name = format!("{expected_name}.sha256");
    let sha256_url = assets
        .iter()
        .find(|item| item.get("name").and_then(|v| v.as_str()) == Some(sha_name.as_str()))
        .and_then(|item| item.get("browser_download_url").and_then(|v| v.as_str()))
        .filter(|u| is_allowed_download_url(u))
        .map(str::to_string);
    Ok(Some(ReleaseAsset {
        name: expected_name.to_string(),
        url: url.to_string(),
        bytes,
        sha256_url,
    }))
}

fn find_arch_asset(
    assets: &[serde_json::Value],
    version: &Version,
    arch: &str,
    ext: &str,
) -> Result<Option<ReleaseAsset>, UpdateError> {
    let norm = normalize_arch(arch);
    if norm != "unknown" {
        let exact = format!("Locus-{version}-macOS-{norm}.{ext}");
        if let Some(asset) = find_asset(assets, &exact)? {
            return Ok(Some(asset));
        }
    }
    let universal = format!("Locus-{version}-macOS-universal.{ext}");
    find_asset(assets, &universal)
}

pub fn parse_github_release(
    json: &serde_json::Value,
    current: &Version,
    arch: &str,
) -> Result<Option<Release>, UpdateError> {
    if json.get("draft").and_then(|v| v.as_bool()).unwrap_or(false)
        || json
            .get("prerelease")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    {
        return Ok(None);
    }

    let tag = json
        .get("tag_name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| UpdateError::InvalidRelease("Release is missing a version tag.".into()))?;

    let raw_version = tag.strip_prefix('v').unwrap_or(tag);
    let version = Version::parse(raw_version).map_err(|err| {
        UpdateError::InvalidRelease(format!("Release tag {tag:?} is not valid semver: {err}."))
    })?;

    if !version.pre.is_empty() || version <= *current {
        return Ok(None);
    }

    let release_url = json
        .get("html_url")
        .and_then(|v| v.as_str())
        .filter(|u| is_allowed_release_url(u))
        .map(str::to_string)
        .unwrap_or_else(|| format!("https://github.com/{GITHUB_REPO}/releases/tag/{tag}"));

    let notes = extract_release_notes(json.get("body").and_then(|v| v.as_str()));
    let assets = json
        .get("assets")
        .and_then(|v| v.as_array())
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let zip = find_arch_asset(assets, &version, arch, "zip")?;
    let dmg = find_arch_asset(assets, &version, arch, "dmg")?;
    if zip.is_none() && dmg.is_none() {
        return Err(UpdateError::InvalidRelease(format!(
            "Release {version} has no compatible macOS download for {arch}."
        )));
    }

    Ok(Some(Release {
        version,
        tag: tag.to_string(),
        notes,
        release_url,
        zip,
        dmg,
    }))
}

fn parse_manifest_asset(
    entry: &serde_json::Value,
    label: &str,
) -> Result<ReleaseAsset, UpdateError> {
    let url = entry
        .get("url")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            UpdateError::InvalidRelease(format!("Update manifest asset {label} is missing a URL."))
        })?;
    if !is_allowed_download_url(url) {
        return Err(UpdateError::InvalidRelease(format!(
            "Update manifest asset {label} does not use an allowed HTTPS GitHub Releases URL."
        )));
    }
    let name = entry
        .get("name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            url.split('?')
                .next()
                .and_then(|p| p.rsplit('/').next())
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(|| label.to_string());
    let bytes = entry
        .get("bytes")
        .or_else(|| entry.get("size"))
        .and_then(|v| v.as_u64());

    let sha256_url = if let Some(raw_sha_url) = entry.get("sha256_url").and_then(|v| v.as_str()) {
        if !is_allowed_download_url(raw_sha_url) {
            return Err(UpdateError::Integrity(format!(
                "Update manifest asset {label} has an untrusted checksum URL."
            )));
        }
        raw_sha_url.to_string()
    } else if let Some(raw_sha) = entry.get("sha256").and_then(|v| v.as_str()) {
        let digest = parse_sha256_text(raw_sha).ok_or_else(|| {
            UpdateError::Integrity(format!(
                "Update manifest asset {label} has an invalid SHA-256 checksum."
            ))
        })?;
        format!("{INLINE_SHA256_PREFIX}{digest}")
    } else {
        return Err(UpdateError::Integrity(format!(
            "Update manifest asset {label} is missing a SHA-256 checksum."
        )));
    };

    Ok(ReleaseAsset {
        name,
        url: url.to_string(),
        bytes,
        sha256_url: Some(sha256_url),
    })
}

pub fn parse_update_manifest(
    json: &serde_json::Value,
    current: &Version,
    platform_key: Option<&str>,
) -> Result<Option<Release>, UpdateError> {
    if let Some(schema) = json.get("schema").and_then(|v| v.as_u64())
        && schema != 1
    {
        return Err(UpdateError::InvalidRelease(format!(
            "Unsupported update manifest schema version {schema}."
        )));
    }

    let raw_version = json
        .get("version")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| UpdateError::InvalidRelease("Update manifest is missing a version.".into()))?;
    let clean_version = raw_version.strip_prefix('v').unwrap_or(raw_version);
    let version = Version::parse(clean_version).map_err(|err| {
        UpdateError::InvalidRelease(format!(
            "Update manifest version {raw_version:?} is not valid semver: {err}."
        ))
    })?;

    if !version.pre.is_empty() || version <= *current {
        return Ok(None);
    }

    let Some(platform_key) = platform_key else {
        return Ok(None);
    };
    let Some(platform) = json.get("platforms").and_then(|p| p.get(platform_key)) else {
        // Missing platform entry means no update is published for this OS/arch.
        return Ok(None);
    };

    let tag = format!("v{version}");
    let release_url = json
        .get("release_url")
        .and_then(|v| v.as_str())
        .filter(|u| is_allowed_release_url(u))
        .map(str::to_string)
        .unwrap_or_else(|| format!("https://github.com/{GITHUB_REPO}/releases/tag/{tag}"));

    let notes = match json.get("notes") {
        Some(serde_json::Value::Array(items)) => items
            .iter()
            .filter_map(|v| v.as_str())
            .filter_map(clean_note_line)
            .take(MAX_RELEASE_NOTES)
            .collect(),
        Some(serde_json::Value::String(body)) => extract_release_notes(Some(body)),
        _ => Vec::new(),
    };

    let assets = platform.get("assets");
    let zip = match assets.and_then(|a| a.get("zip")) {
        Some(entry) if !entry.is_null() => Some(parse_manifest_asset(entry, "zip")?),
        _ => None,
    };
    let dmg = match assets.and_then(|a| a.get("dmg")) {
        Some(entry) if !entry.is_null() => Some(parse_manifest_asset(entry, "dmg")?),
        _ => None,
    };

    Ok(Some(Release {
        version,
        tag,
        notes,
        release_url,
        zip,
        dmg,
    }))
}

pub async fn check_latest_release() -> Result<Option<Release>, UpdateError> {
    check_latest_release_manifest(
        UPDATE_MANIFEST_URL,
        &current_version(),
        current_platform_key(),
    )
    .await
}

pub async fn check_latest_release_manifest(
    url: &str,
    current: &Version,
    platform_key: Option<&str>,
) -> Result<Option<Release>, UpdateError> {
    if platform_key.is_none() {
        return Ok(None);
    }

    let client = reqwest::Client::builder()
        .https_only(true)
        .user_agent(format!("Locus/{current}"))
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|err| UpdateError::Network(format!("Could not prepare update check: {err}.")))?;

    let resp = client
        .get(url)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(|err| {
            if err.is_timeout() {
                UpdateError::Network("Update check timed out.".into())
            } else {
                UpdateError::Network(
                    "Couldn\u{2019}t reach the update server. Check your connection.".into(),
                )
            }
        })?;

    // A missing manifest says nothing about whether this version is the latest.
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(UpdateError::Network(
            "Update information is not available right now.".into(),
        ));
    }
    if !resp.status().is_success() {
        return Err(UpdateError::Network(format!(
            "GitHub Releases returned HTTP {}.",
            resp.status().as_u16()
        )));
    }

    let json: serde_json::Value = resp.json().await.map_err(|err| {
        UpdateError::InvalidRelease(format!("Could not read update manifest: {err}."))
    })?;

    parse_update_manifest(&json, current, platform_key)
}

#[allow(dead_code)]
pub async fn check_latest_release_from(
    url: &str,
    current: &Version,
    arch: &str,
) -> Result<Option<Release>, UpdateError> {
    let client = reqwest::Client::builder()
        .https_only(true)
        .user_agent(format!("Locus/{current}"))
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|err| UpdateError::Network(format!("Could not prepare update check: {err}.")))?;

    let resp = client
        .get(url)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(|err| {
            if err.is_timeout() {
                UpdateError::Network("Update check timed out.".into())
            } else {
                UpdateError::Network(format!("Could not reach GitHub Releases: {err}."))
            }
        })?;

    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !resp.status().is_success() {
        return Err(UpdateError::Network(format!(
            "GitHub Releases returned HTTP {}.",
            resp.status().as_u16()
        )));
    }

    let json: serde_json::Value = resp.json().await.map_err(|err| {
        UpdateError::InvalidRelease(format!("Could not read release response: {err}."))
    })?;

    parse_github_release(&json, current, arch)
}

#[cfg(debug_assertions)]
pub fn simulated_update_state() -> Option<UpdateState> {
    let value = std::env::var("LOCUS_SIMULATE_UPDATE").ok()?;
    simulated_update_state_from(&value)
}

#[cfg(not(debug_assertions))]
pub fn simulated_update_state() -> Option<UpdateState> {
    None
}

#[cfg(any(debug_assertions, test))]
fn simulated_update_state_from(raw: &str) -> Option<UpdateState> {
    let version = Version::new(1, 1, 0);
    let release = Release {
        version: version.clone(),
        tag: format!("v{version}"),
        notes: vec![
            "Faster screening queues with clearer progress.".into(),
            "In-app macOS updates with automatic rollback.".into(),
        ],
        release_url: format!("https://github.com/{GITHUB_REPO}/releases/tag/v{version}"),
        zip: Some(ReleaseAsset {
            name: format!("Locus-{version}-macOS-arm64.zip"),
            url: format!(
                "https://github.com/{GITHUB_REPO}/releases/download/v{version}/Locus-{version}-macOS-arm64.zip"
            ),
            bytes: Some(42_000_000),
            sha256_url: None,
        }),
        dmg: Some(ReleaseAsset {
            name: format!("Locus-{version}-macOS-arm64.dmg"),
            url: format!(
                "https://github.com/{GITHUB_REPO}/releases/download/v{version}/Locus-{version}-macOS-arm64.dmg"
            ),
            bytes: Some(44_000_000),
            sha256_url: None,
        }),
    };

    match raw.trim().to_ascii_lowercase().as_str() {
        "idle" => Some(UpdateState::Idle),
        "uptodate" => Some(UpdateState::UpToDate),
        "checking" => Some(UpdateState::Checking),
        "available" => Some(UpdateState::Available(release)),
        "downloading" => Some(UpdateState::Downloading {
            release,
            received: 18_500_000,
            total: Some(42_000_000),
            asset: AssetKind::Zip,
        }),
        "verifying" => Some(UpdateState::Verifying {
            release,
            asset: AssetKind::Zip,
        }),
        "ready" => Some(UpdateState::ReadyToRelaunch {
            release,
            staged: PathBuf::from("/tmp/locus-update-simulated/Locus.app"),
        }),
        "manual" => Some(UpdateState::Manual {
            dmg: PathBuf::from(format!(
                "/tmp/locus-update-simulated/Locus-{version}-macOS-arm64.dmg"
            )),
            release,
        }),
        "installing" => Some(UpdateState::Installing(release)),
        "error" => Some(UpdateState::Failed {
            release: Some(release),
            error: UpdateError::Network(
                "Couldn\u{2019}t reach the update server. Check your connection.".into(),
            ),
        }),
        "check_error" => Some(UpdateState::Failed {
            release: None,
            error: UpdateError::Network(
                "Couldn\u{2019}t reach the update server. Check your connection.".into(),
            ),
        }),
        "signature_error" => Some(UpdateState::Failed {
            release: Some(release),
            error: UpdateError::Signature(
                "The downloaded update failed code signature verification and was deleted.".into(),
            ),
        }),
        _ => None,
    }
}

pub fn app_bundle_from_exe(exe_path: &Path) -> Option<PathBuf> {
    let macos_dir = exe_path.parent()?;
    if macos_dir.file_name()?.to_str()? != "MacOS" {
        return None;
    }
    let contents_dir = macos_dir.parent()?;
    if contents_dir.file_name()?.to_str()? != "Contents" {
        return None;
    }
    let bundle_dir = contents_dir.parent()?;
    if bundle_dir.extension()?.to_str()? != "app" {
        return None;
    }
    Some(bundle_dir.to_path_buf())
}

pub fn current_app_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    app_bundle_from_exe(&exe)
}

pub fn bundle_is_replaceable(bundle: &Path) -> bool {
    let path_str = bundle.to_string_lossy();
    if path_str.contains("AppTranslocation") {
        return false;
    }
    if path_str.starts_with("/Volumes/") {
        return false;
    }
    if !bundle.is_dir() {
        return false;
    }
    let Some(parent) = bundle.parent() else {
        return false;
    };
    is_dir_writable(parent)
}

pub fn replaceable_app_bundle() -> Option<PathBuf> {
    current_app_bundle().filter(|bundle| bundle_is_replaceable(bundle))
}

#[cfg(target_os = "macos")]
fn is_dir_writable(dir: &Path) -> bool {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let Ok(c_path) = CString::new(dir.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `c_path` is a valid NUL-terminated path passed to POSIX `access`.
    unsafe { libc::access(c_path.as_ptr(), libc::W_OK | libc::X_OK) == 0 }
}

#[cfg(not(target_os = "macos"))]
fn is_dir_writable(dir: &Path) -> bool {
    dir.metadata()
        .map(|m| m.is_dir() && !m.permissions().readonly())
        .unwrap_or(false)
}

pub fn preferred_asset(
    release: &Release,
    can_replace_bundle: bool,
) -> Option<(AssetKind, &ReleaseAsset)> {
    if can_replace_bundle {
        if let Some(zip) = release.zip.as_ref() {
            return Some((AssetKind::Zip, zip));
        }
        return release.dmg.as_ref().map(|dmg| (AssetKind::Dmg, dmg));
    }
    release.dmg.as_ref().map(|dmg| (AssetKind::Dmg, dmg))
}

#[cfg(target_os = "macos")]
fn create_staging_dir(target_bundle: Option<&Path>) -> Result<PathBuf, UpdateError> {
    let name = format!("{STAGING_PREFIX}{}", uuid::Uuid::new_v4());
    let temp_root = std::env::temp_dir();

    // `renameatx_np` requires source and destination to share a filesystem.
    // Prefer the temp directory when it is on the same device so `/Applications` stays clean.
    let base = match target_bundle.and_then(Path::parent) {
        Some(target_parent) if !same_device(&temp_root, target_parent) => target_parent,
        _ => temp_root.as_path(),
    };
    let dir = base.join(name);
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .map_err(|err| {
                UpdateError::Permission(format!("Could not create update staging folder: {err}."))
            })?;
    }
    Ok(dir)
}

#[cfg(target_os = "macos")]
fn same_device(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(ma), Ok(mb)) => ma.dev() == mb.dev(),
        _ => false,
    }
}

/// Removes the `locus-update-*` staging directory containing `path`.
/// Refuses to remove anything that does not live under a staging directory prefix.
pub fn cleanup_staged_artifact(path: &Path) {
    let Some(staging_dir) = find_staging_root(path) else {
        return;
    };
    let _ = std::fs::remove_dir_all(staging_dir);
}

fn find_staging_root(path: &Path) -> Option<PathBuf> {
    let mut current = PathBuf::new();
    for component in path.components() {
        current.push(component);
        if let Component::Normal(os_name) = component
            && let Some(name) = os_name.to_str()
            && name.starts_with(STAGING_PREFIX)
        {
            return Some(current);
        }
    }
    None
}

fn parse_sha256_text(text: &str) -> Option<String> {
    let token = text.split_whitespace().next()?.trim();
    if token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(token.to_ascii_lowercase())
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn extract_codesign_field<'a>(output: &'a str, key: &str) -> Option<&'a str> {
    let prefix = format!("{key}=");
    output
        .lines()
        .find_map(|line| line.trim().strip_prefix(&prefix))
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

#[cfg(not(target_os = "macos"))]
pub async fn download_and_stage_update(
    release: Release,
    progress_tx: UnboundedSender<UpdateState>,
) -> UpdateState {
    let _ = progress_tx;
    UpdateState::Failed {
        release: Some(release),
        error: UpdateError::Install(
            "In-app installation is not yet available on this platform. Download the release from GitHub Releases.".into(),
        ),
    }
}

#[cfg(target_os = "macos")]
pub async fn download_and_stage_update(
    release: Release,
    progress_tx: UnboundedSender<UpdateState>,
) -> UpdateState {
    let current_bundle = current_app_bundle();
    let target_bundle = current_bundle
        .as_deref()
        .filter(|b| bundle_is_replaceable(b))
        .map(Path::to_path_buf);

    let Some((asset_kind, asset)) = preferred_asset(&release, target_bundle.is_some()) else {
        return UpdateState::Failed {
            release: Some(release),
            error: UpdateError::InvalidRelease(
                "No compatible download asset was found for this macOS installation.".into(),
            ),
        };
    };
    let asset = asset.clone();

    if asset_kind == AssetKind::Zip
        && let Err(error) = running_app_supports_self_update(current_bundle.as_deref())
    {
        return UpdateState::Failed {
            release: Some(release),
            error,
        };
    }

    if !is_allowed_download_url(&asset.url) {
        return UpdateState::Failed {
            release: Some(release),
            error: UpdateError::InvalidRelease(
                "The update download URL is not an allowed HTTPS GitHub Releases link.".into(),
            ),
        };
    }

    let Some(sha_spec) = asset.sha256_url.clone() else {
        return UpdateState::Failed {
            release: Some(release),
            error: UpdateError::Integrity(
                "The release is missing a SHA-256 checksum and was rejected.".into(),
            ),
        };
    };

    if let Some(declared) = asset.bytes
        && declared > MAX_DOWNLOAD_BYTES
    {
        return UpdateState::Failed {
            release: Some(release),
            error: UpdateError::InvalidRelease(
                "The update archive exceeds the 512 MB safety limit.".into(),
            ),
        };
    }

    let staging_dir = match create_staging_dir(target_bundle.as_deref()) {
        Ok(dir) => dir,
        Err(error) => {
            return UpdateState::Failed {
                release: Some(release),
                error,
            };
        }
    };

    let archive_name = match asset_kind {
        AssetKind::Zip => "update.zip",
        AssetKind::Dmg => "update.dmg",
    };
    let archive_path = staging_dir.join(archive_name);
    let client = match reqwest::Client::builder()
        .https_only(true)
        .user_agent(format!("Locus/{}", current_version()))
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(600))
        .build()
    {
        Ok(c) => c,
        Err(err) => {
            cleanup_staged_artifact(&staging_dir);
            return UpdateState::Failed {
                release: Some(release),
                error: UpdateError::Network(format!("Could not prepare download: {err}.")),
            };
        }
    };

    let computed_sha = match stream_download_to_file(
        &client,
        &release,
        asset_kind,
        &asset,
        &archive_path,
        &progress_tx,
    )
    .await
    {
        Ok(Some(sha)) => sha,
        Ok(None) => {
            // Receiver dropped means the caller cancelled the download.
            cleanup_staged_artifact(&staging_dir);
            return UpdateState::Available(release);
        }
        Err(error) => {
            cleanup_staged_artifact(&staging_dir);
            return UpdateState::Failed {
                release: Some(release),
                error,
            };
        }
    };

    let _ = progress_tx.send(UpdateState::Verifying {
        release: release.clone(),
        asset: asset_kind,
    });

    if let Err(error) = verify_sha256(&client, &sha_spec, &computed_sha).await {
        cleanup_staged_artifact(&staging_dir);
        return UpdateState::Failed {
            release: Some(release),
            error,
        };
    }

    match asset_kind {
        AssetKind::Dmg => {
            let dmg_to_verify = archive_path.clone();
            let cleanup_dir = staging_dir.clone();
            let dmg_res = tokio::task::spawn_blocking(move || verify_dmg(&dmg_to_verify)).await;
            match dmg_res {
                Ok(Ok(())) => UpdateState::Manual {
                    release,
                    dmg: archive_path,
                },
                Ok(Err(error)) => {
                    cleanup_staged_artifact(&cleanup_dir);
                    UpdateState::Failed {
                        release: Some(release),
                        error,
                    }
                }
                Err(err) => {
                    cleanup_staged_artifact(&cleanup_dir);
                    UpdateState::Failed {
                        release: Some(release),
                        error: UpdateError::Install(format!(
                            "Installer verification task failed unexpectedly: {err}."
                        )),
                    }
                }
            }
        }
        AssetKind::Zip => {
            let expected_version = release.version.clone();
            let cleanup_dir = staging_dir.clone();
            let staged_res = tokio::task::spawn_blocking(move || {
                extract_and_verify_zip(
                    &archive_path,
                    &staging_dir,
                    &expected_version,
                    current_bundle.as_deref(),
                )
            })
            .await;

            match staged_res {
                Ok(Ok(staged_app)) => UpdateState::ReadyToRelaunch {
                    release,
                    staged: staged_app,
                },
                Ok(Err(error)) => {
                    cleanup_staged_artifact(&cleanup_dir);
                    UpdateState::Failed {
                        release: Some(release),
                        error,
                    }
                }
                Err(err) => {
                    cleanup_staged_artifact(&cleanup_dir);
                    UpdateState::Failed {
                        release: Some(release),
                        error: UpdateError::Install(format!(
                            "Update verification task failed unexpectedly: {err}."
                        )),
                    }
                }
            }
        }
    }
}

#[cfg(target_os = "macos")]
async fn verify_sha256(
    client: &reqwest::Client,
    sha_spec: &str,
    computed_hex: &str,
) -> Result<(), UpdateError> {
    if let Some(inline) = sha_spec.strip_prefix(INLINE_SHA256_PREFIX) {
        let expected = parse_sha256_text(inline).ok_or_else(|| {
            UpdateError::Integrity("Manifest checksum is not a valid SHA-256 digest.".into())
        })?;
        if expected != computed_hex {
            return Err(UpdateError::Integrity(
                "The downloaded update checksum did not match and the file was deleted.".into(),
            ));
        }
        return Ok(());
    }
    verify_sha256_sidecar(client, sha_spec, computed_hex).await
}

#[cfg(target_os = "macos")]
async fn stream_download_to_file(
    client: &reqwest::Client,
    release: &Release,
    asset_kind: AssetKind,
    asset: &ReleaseAsset,
    dest: &Path,
    progress_tx: &UnboundedSender<UpdateState>,
) -> Result<Option<String>, UpdateError> {
    let mut resp = client
        .get(&asset.url)
        .send()
        .await
        .map_err(|err| UpdateError::Network(format!("Download failed: {err}.")))?;

    if !resp.status().is_success() {
        return Err(UpdateError::Network(format!(
            "Download returned HTTP {}.",
            resp.status().as_u16()
        )));
    }

    let total = resp.content_length().or(asset.bytes);
    if let Some(len) = total
        && len > MAX_DOWNLOAD_BYTES
    {
        return Err(UpdateError::InvalidRelease(
            "The update archive exceeds the 512 MB safety limit.".into(),
        ));
    }

    if progress_tx
        .send(UpdateState::Downloading {
            release: release.clone(),
            received: 0,
            total,
            asset: asset_kind,
        })
        .is_err()
    {
        return Ok(None);
    }

    let mut file = tokio::fs::File::create(dest)
        .await
        .map_err(|err| UpdateError::Install(format!("Could not create download file: {err}.")))?;
    let mut hasher = Sha256::new();
    let mut received: u64 = 0;
    let mut last_sent_bytes: u64 = 0;
    let mut last_sent_at = Instant::now();

    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|err| UpdateError::Network(format!("Download interrupted: {err}.")))?
    {
        if progress_tx.is_closed() {
            return Ok(None);
        }
        received = received.saturating_add(chunk.len() as u64);
        if received > MAX_DOWNLOAD_BYTES {
            return Err(UpdateError::InvalidRelease(
                "The update archive exceeded the 512 MB safety limit.".into(),
            ));
        }
        hasher.update(&chunk);
        file.write_all(&chunk).await.map_err(|err| {
            UpdateError::Install(format!("Could not write update to disk: {err}."))
        })?;

        if received.saturating_sub(last_sent_bytes) >= PROGRESS_BYTE_STEP
            || last_sent_at.elapsed() >= PROGRESS_TIME_STEP
        {
            if progress_tx
                .send(UpdateState::Downloading {
                    release: release.clone(),
                    received,
                    total,
                    asset: asset_kind,
                })
                .is_err()
            {
                return Ok(None);
            }
            last_sent_bytes = received;
            last_sent_at = Instant::now();
        }
    }

    file.flush()
        .await
        .map_err(|err| UpdateError::Install(format!("Could not finalize download file: {err}.")))?;
    drop(file);

    let _ = progress_tx.send(UpdateState::Downloading {
        release: release.clone(),
        received,
        total: total.or(Some(received)),
        asset: asset_kind,
    });

    Ok(Some(hex_encode(&hasher.finalize())))
}

#[cfg(target_os = "macos")]
async fn verify_sha256_sidecar(
    client: &reqwest::Client,
    sha_url: &str,
    computed_hex: &str,
) -> Result<(), UpdateError> {
    if !is_allowed_download_url(sha_url) {
        return Err(UpdateError::Integrity(
            "Checksum URL is not an allowed HTTPS GitHub Releases link.".into(),
        ));
    }
    let resp = client
        .get(sha_url)
        .send()
        .await
        .map_err(|err| UpdateError::Network(format!("Could not fetch checksum file: {err}.")))?;
    if !resp.status().is_success() {
        return Err(UpdateError::Integrity(format!(
            "Checksum file returned HTTP {}.",
            resp.status().as_u16()
        )));
    }
    let body = resp
        .text()
        .await
        .map_err(|err| UpdateError::Integrity(format!("Could not read checksum file: {err}.")))?;
    let expected = parse_sha256_text(&body).ok_or_else(|| {
        UpdateError::Integrity("Checksum file does not contain a valid SHA-256 digest.".into())
    })?;
    if expected != computed_hex {
        return Err(UpdateError::Integrity(
            "The downloaded update checksum did not match and the file was deleted.".into(),
        ));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn extract_and_verify_zip(
    archive_path: &Path,
    staging_dir: &Path,
    expected_version: &Version,
    current_bundle: Option<&Path>,
) -> Result<PathBuf, UpdateError> {
    let extract_dir = staging_dir.join("extracted");
    std::fs::create_dir(&extract_dir)
        .map_err(|err| UpdateError::Install(format!("Could not prepare extraction dir: {err}.")))?;

    let status = std::process::Command::new("/usr/bin/ditto")
        .arg("-xk")
        .arg(archive_path)
        .arg(&extract_dir)
        .status()
        .map_err(|err| UpdateError::Install(format!("Could not run ditto: {err}.")))?;
    if !status.success() {
        let _ = std::fs::remove_dir_all(staging_dir);
        return Err(UpdateError::Install(
            "Could not extract the downloaded update archive.".into(),
        ));
    }
    let _ = std::fs::remove_file(archive_path);

    let staged_app = locate_app_bundle(&extract_dir).ok_or_else(|| {
        let _ = std::fs::remove_dir_all(staging_dir);
        UpdateError::InvalidRelease(
            "The downloaded update archive does not contain Locus.app.".into(),
        )
    })?;

    if let Err(err) = verify_app_bundle(&staged_app, expected_version, current_bundle) {
        let _ = std::fs::remove_dir_all(staging_dir);
        return Err(err);
    }

    Ok(staged_app)
}

#[cfg(target_os = "macos")]
fn locate_app_bundle(extract_dir: &Path) -> Option<PathBuf> {
    let direct = extract_dir.join("Locus.app");
    if direct.is_dir() {
        return Some(direct);
    }
    let entries = std::fs::read_dir(extract_dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let nested = path.join("Locus.app");
            if nested.is_dir() {
                return Some(nested);
            }
        }
    }
    None
}

#[cfg(any(target_os = "macos", test))]
fn app_designated_requirement() -> String {
    let team = expected_team_id();
    format!(
        "anchor apple generic and identifier \"{BUNDLE_ID}\" and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = \"{team}\""
    )
}

#[cfg(any(target_os = "macos", test))]
fn dmg_designated_requirement() -> String {
    let team = expected_team_id();
    format!(
        "anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = \"{team}\""
    )
}

#[cfg(target_os = "macos")]
fn verify_codesign_strict(app_path: &Path) -> Result<(), UpdateError> {
    let requirement = format!("-R={}", app_designated_requirement());
    let output = std::process::Command::new("/usr/bin/codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(&requirement)
        .arg(app_path)
        .output()
        .map_err(|err| UpdateError::Signature(format!("Could not run codesign: {err}.")))?;
    if !output.status.success() {
        return Err(UpdateError::Signature(
            "The downloaded update failed code signature verification and was deleted.".into(),
        ));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn verify_spctl_execute(app_path: &Path) -> Result<(), UpdateError> {
    let output = std::process::Command::new("/usr/sbin/spctl")
        .args(["--assess", "--type", "execute"])
        .arg(app_path)
        .output()
        .map_err(|err| {
            UpdateError::Signature(format!("Could not run Gatekeeper verification: {err}."))
        })?;
    if !output.status.success() {
        return Err(UpdateError::Signature(
            "The downloaded update failed macOS notarization verification and was deleted.".into(),
        ));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn verify_dmg(dmg_path: &Path) -> Result<(), UpdateError> {
    let requirement = format!("-R={}", dmg_designated_requirement());
    let codesign_out = std::process::Command::new("/usr/bin/codesign")
        .arg("--verify")
        .arg(&requirement)
        .arg(dmg_path)
        .output()
        .map_err(|err| UpdateError::Signature(format!("Could not run codesign: {err}.")))?;
    if !codesign_out.status.success() {
        return Err(UpdateError::Signature(
            "The downloaded installer image failed code signature verification.".into(),
        ));
    }

    let spctl_out = std::process::Command::new("/usr/sbin/spctl")
        .args(["--assess", "--type", "open", "--context", "context:primary-signature"])
        .arg(dmg_path)
        .output()
        .map_err(|err| {
            UpdateError::Signature(format!("Could not run Gatekeeper verification: {err}."))
        })?;
    if !spctl_out.status.success() {
        return Err(UpdateError::Signature(
            "The downloaded installer image failed macOS notarization verification.".into(),
        ));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn running_app_supports_self_update(current_bundle: Option<&Path>) -> Result<(), UpdateError> {
    let Some(current) = current_bundle else {
        return Err(UpdateError::Signature(
            "In-app updates require running Locus from an installed .app bundle. Download the release manually instead."
                .into(),
        ));
    };
    let current_info = inspect_codesign_metadata(current).map_err(|_| {
        UpdateError::Signature(
            "This copy of Locus is unsigned or cannot be verified. Download the release manually instead."
                .into(),
        )
    })?;
    match extract_codesign_field(&current_info, "TeamIdentifier") {
        Some(team) if team != "not set" && team == expected_team_id() => Ok(()),
        Some("not set") | None => Err(UpdateError::Signature(
            "This copy of Locus is ad-hoc signed and cannot self-update. Download the release manually instead."
                .into(),
        )),
        Some(_) => Err(UpdateError::Signature(
            "This copy of Locus is signed by a different developer team and cannot self-update. Download the release manually instead."
                .into(),
        )),
    }
}

#[cfg(target_os = "macos")]
fn inspect_codesign_metadata(app_path: &Path) -> Result<String, UpdateError> {
    let output = std::process::Command::new("/usr/bin/codesign")
        .args(["-dvv"])
        .arg(app_path)
        .output()
        .map_err(|err| UpdateError::Signature(format!("Could not inspect signature: {err}.")))?;
    if !output.status.success() {
        return Err(UpdateError::Signature(
            "Could not read the update code signature.".into(),
        ));
    }
    // `codesign -dvv` writes signing metadata to stderr.
    Ok(String::from_utf8_lossy(&output.stderr).into_owned())
}

#[cfg(target_os = "macos")]
fn read_bundle_short_version(app_path: &Path) -> Result<Version, UpdateError> {
    let plist = app_path.join("Contents/Info.plist");
    let output = std::process::Command::new("/usr/bin/plutil")
        .args(["-extract", "CFBundleShortVersionString", "raw", "-o", "-"])
        .arg(&plist)
        .output()
        .map_err(|err| {
            UpdateError::InvalidRelease(format!("Could not read update Info.plist: {err}."))
        })?;
    if !output.status.success() {
        return Err(UpdateError::InvalidRelease(
            "The update bundle is missing CFBundleShortVersionString.".into(),
        ));
    }
    let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
    Version::parse(&raw).map_err(|err| {
        UpdateError::InvalidRelease(format!(
            "The update bundle version {raw:?} is invalid: {err}."
        ))
    })
}

#[cfg(target_os = "macos")]
fn verify_app_bundle(
    staged_app: &Path,
    expected_version: &Version,
    current_bundle: Option<&Path>,
) -> Result<(), UpdateError> {
    running_app_supports_self_update(current_bundle)?;
    verify_codesign_strict(staged_app)?;
    verify_spctl_execute(staged_app)?;

    let bundle_version = read_bundle_short_version(staged_app)?;
    if bundle_version != *expected_version {
        return Err(UpdateError::InvalidRelease(format!(
            "Update bundle version {bundle_version} does not match release {expected_version}."
        )));
    }

    Ok(())
}

#[cfg(target_os = "macos")]
pub fn open_installer_dmg(dmg: &Path) -> Result<(), UpdateError> {
    verify_dmg(dmg)?;
    let status = std::process::Command::new("/usr/bin/open")
        .arg(dmg)
        .status()
        .map_err(|err| UpdateError::Relaunch(format!("Could not open installer: {err}.")))?;
    if !status.success() {
        return Err(UpdateError::Relaunch(
            "macOS could not open the downloaded installer image.".into(),
        ));
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub fn open_installer_dmg(_dmg: &Path) -> Result<(), UpdateError> {
    Err(UpdateError::Relaunch(
        "DMG installers can only be opened on macOS.".into(),
    ))
}

#[allow(dead_code)]
pub fn open_release_url(url: &str) -> Result<(), UpdateError> {
    if !is_allowed_release_url(url) {
        return Err(UpdateError::InvalidRelease(
            "Refusing to open a release link outside github.com/ifeakinloye/locus/releases/."
                .into(),
        ));
    }
    #[cfg(target_os = "macos")]
    let status = std::process::Command::new("/usr/bin/open")
        .arg(url)
        .status();
    #[cfg(target_os = "windows")]
    let status = std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .status();
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let status = std::process::Command::new("xdg-open").arg(url).status();

    let status = status.map_err(|err| {
        UpdateError::Relaunch(format!("Could not open the release page in a browser: {err}."))
    })?;
    if !status.success() {
        return Err(UpdateError::Relaunch(
            "Could not open the GitHub release page in your default browser.".into(),
        ));
    }
    Ok(())
}

/// Atomically exchanges `staged` and `target` on the same volume.
/// On success, the previous bundle resides at `staged`, which is returned for rollback.
#[cfg(target_os = "macos")]
pub fn swap_bundles_atomic(staged: &Path, target: &Path) -> Result<PathBuf, UpdateError> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    if !staged.exists() {
        return Err(UpdateError::Install(
            "The staged update bundle is no longer present.".into(),
        ));
    }
    if !target.exists() {
        return Err(UpdateError::Install(
            "The current application bundle could not be found.".into(),
        ));
    }

    let staged_c = CString::new(staged.as_os_str().as_bytes())
        .map_err(|_| UpdateError::Install("Staged update path contains a NUL byte.".into()))?;
    let target_c = CString::new(target.as_os_str().as_bytes())
        .map_err(|_| UpdateError::Install("Target application path contains a NUL byte.".into()))?;

    // SAFETY: both pointers refer to live NUL-terminated C strings passed to macOS `renameatx_np`.
    let rc = unsafe {
        libc::renameatx_np(
            libc::AT_FDCWD,
            staged_c.as_ptr(),
            libc::AT_FDCWD,
            target_c.as_ptr(),
            libc::RENAME_SWAP,
        )
    };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        return match err.raw_os_error() {
            Some(libc::EACCES | libc::EPERM | libc::EROFS) => Err(UpdateError::Permission(
                "Permission was denied while replacing Locus.app. Use the DMG installer instead."
                    .into(),
            )),
            _ => Err(UpdateError::Install(format!(
                "Could not atomically replace Locus.app: {err}."
            ))),
        };
    }

    Ok(staged.to_path_buf())
}

#[cfg(not(target_os = "macos"))]
pub fn swap_bundles_atomic(_staged: &Path, _target: &Path) -> Result<PathBuf, UpdateError> {
    Err(UpdateError::Install(
        "Atomic bundle replacement is only supported on macOS.".into(),
    ))
}

pub fn spawn_finish_update_helper(staged_app: &Path, target_app: &Path) -> Result<(), UpdateError> {
    let exe = std::env::current_exe().map_err(|err| {
        UpdateError::Relaunch(format!("Could not locate the running binary: {err}."))
    })?;
    let pid = std::process::id().to_string();
    std::process::Command::new(exe)
        .arg(FINISH_UPDATE_ARG)
        .arg(pid)
        .arg(staged_app)
        .arg(target_app)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|err| {
            UpdateError::Relaunch(format!("Could not start the update installer helper: {err}."))
        })?;
    Ok(())
}

pub fn perform_atomic_swap_and_relaunch(
    staged_app: &Path,
    target_app: &Path,
) -> Result<(), UpdateError> {
    spawn_finish_update_helper(staged_app, target_app)
}

#[cfg(target_os = "macos")]
fn wait_for_process_exit(pid: u32, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        // SAFETY: signal 0 checks process existence without delivering a signal.
        let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
        if rc != 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::ESRCH) {
                return true;
            }
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(target_os = "macos")]
pub fn run_finish_update_helper(
    parent_pid: u32,
    staged_app: &Path,
    target_app: &Path,
) -> Result<(), UpdateError> {
    if !wait_for_process_exit(parent_pid, WAIT_FOR_EXIT_TIMEOUT) {
        return Err(UpdateError::Install(
            "Timed out waiting for Locus to quit before installing the update.".into(),
        ));
    }

    running_app_supports_self_update(Some(target_app))?;
    verify_codesign_strict(staged_app)?;
    verify_spctl_execute(staged_app)?;

    let staged_version = read_bundle_short_version(staged_app)?;
    let target_version =
        read_bundle_short_version(target_app).unwrap_or_else(|_| current_version());
    if !staged_version.pre.is_empty() || staged_version <= target_version {
        return Err(UpdateError::InvalidRelease(format!(
            "Update bundle version {staged_version} is not newer than installed version {target_version}."
        )));
    }

    let backup = swap_bundles_atomic(staged_app, target_app)?;
    let launched = std::process::Command::new("/usr/bin/open")
        .arg("-n")
        .arg(target_app)
        .status();

    match launched {
        Ok(status) if status.success() => {
            cleanup_staged_artifact(&backup);
            Ok(())
        }
        Ok(_) => {
            let _ = swap_bundles_atomic(&backup, target_app);
            Err(UpdateError::Relaunch(
                "The updated app failed to launch and the previous version was restored.".into(),
            ))
        }
        Err(err) => {
            let _ = swap_bundles_atomic(&backup, target_app);
            Err(UpdateError::Relaunch(format!(
                "Could not relaunch Locus ({err}); the previous version was restored."
            )))
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub fn run_finish_update_helper(
    _parent_pid: u32,
    _staged_app: &Path,
    _target_app: &Path,
) -> Result<(), UpdateError> {
    Err(UpdateError::Install(
        "In-app updates are only supported on macOS.".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_release_json() -> serde_json::Value {
        json!({
            "tag_name": "v0.2.0",
            "draft": false,
            "prerelease": false,
            "html_url": "https://github.com/ifeakinloye/locus/releases/tag/v0.2.0",
            "body": "## What's Changed\n- Faster **screening** queue with clearer progress\n* Added [in-app updates](https://example.com) with rollback\n+ Third improvement note\n- Fourth note ignored\n",
            "assets": [
                {
                    "name": "Locus-0.2.0-macOS-arm64.zip",
                    "browser_download_url": "https://github.com/ifeakinloye/locus/releases/download/v0.2.0/Locus-0.2.0-macOS-arm64.zip",
                    "size": 42000000
                },
                {
                    "name": "Locus-0.2.0-macOS-arm64.zip.sha256",
                    "browser_download_url": "https://github.com/ifeakinloye/locus/releases/download/v0.2.0/Locus-0.2.0-macOS-arm64.zip.sha256",
                    "size": 96
                },
                {
                    "name": "Locus-0.2.0-macOS-arm64.dmg",
                    "browser_download_url": "https://github.com/ifeakinloye/locus/releases/download/v0.2.0/Locus-0.2.0-macOS-arm64.dmg",
                    "size": 44000000
                }
            ]
        })
    }

    #[test]
    fn parses_valid_release_with_sidecar_and_notes() {
        let current = Version::new(0, 1, 0);
        let release = parse_github_release(&sample_release_json(), &current, "aarch64")
            .unwrap()
            .expect("newer release");

        assert_eq!(release.version, Version::new(0, 2, 0));
        assert_eq!(release.tag, "v0.2.0");
        assert_eq!(
            release.notes,
            vec![
                "Faster screening queue with clearer progress",
                "Added in-app updates with rollback",
                "Third improvement note",
            ]
        );
        let zip = release.zip.expect("arm64 zip");
        assert_eq!(zip.name, "Locus-0.2.0-macOS-arm64.zip");
        assert_eq!(zip.bytes, Some(42_000_000));
        assert!(zip.sha256_url.as_deref().unwrap().ends_with(".zip.sha256"));
        assert!(release.dmg.is_some());
    }

    #[test]
    fn falls_back_to_universal_asset() {
        let current = Version::new(0, 1, 0);
        let json = json!({
            "tag_name": "v0.3.0",
            "draft": false,
            "prerelease": false,
            "assets": [
                {
                    "name": "Locus-0.3.0-macOS-universal.dmg",
                    "browser_download_url": "https://github.com/ifeakinloye/locus/releases/download/v0.3.0/Locus-0.3.0-macOS-universal.dmg",
                    "size": 50000000
                }
            ]
        });
        let release = parse_github_release(&json, &current, "x86_64")
            .unwrap()
            .expect("universal release");
        assert!(release.zip.is_none());
        assert_eq!(release.dmg.unwrap().name, "Locus-0.3.0-macOS-universal.dmg");
    }

    #[test]
    fn rejects_drafts_prereleases_same_version_and_downgrades() {
        let current = Version::new(0, 2, 0);

        let mut draft = sample_release_json();
        draft["draft"] = json!(true);
        assert_eq!(parse_github_release(&draft, &Version::new(0, 1, 0), "arm64"), Ok(None));

        let mut pre = sample_release_json();
        pre["prerelease"] = json!(true);
        assert_eq!(parse_github_release(&pre, &Version::new(0, 1, 0), "arm64"), Ok(None));

        let mut pre_tag = sample_release_json();
        pre_tag["tag_name"] = json!("v0.3.0-beta.1");
        assert_eq!(parse_github_release(&pre_tag, &Version::new(0, 1, 0), "arm64"), Ok(None));

        assert_eq!(parse_github_release(&sample_release_json(), &current, "arm64"), Ok(None));
        assert_eq!(
            parse_github_release(&sample_release_json(), &Version::new(0, 9, 0), "arm64"),
            Ok(None)
        );
    }

    #[test]
    fn rejects_missing_arch_assets_and_insecure_urls() {
        let current = Version::new(0, 1, 0);
        let err = parse_github_release(&sample_release_json(), &current, "x86_64").unwrap_err();
        assert!(matches!(err, UpdateError::InvalidRelease(_)));

        let mut http = sample_release_json();
        http["assets"][0]["browser_download_url"] =
            json!("http://github.com/ifeakinloye/locus/releases/download/v0.2.0/Locus-0.2.0-macOS-arm64.zip");
        let err = parse_github_release(&http, &current, "arm64").unwrap_err();
        assert!(matches!(err, UpdateError::InvalidRelease(_)));

        let mut foreign = sample_release_json();
        foreign["assets"][0]["browser_download_url"] =
            json!("https://evil.example/Locus-0.2.0-macOS-arm64.zip");
        let err = parse_github_release(&foreign, &current, "arm64").unwrap_err();
        assert!(matches!(err, UpdateError::InvalidRelease(_)));
    }

    #[test]
    fn parses_cross_platform_update_manifest() {
        let current = Version::new(0, 1, 0);
        let digest = "b".repeat(64);
        let manifest = json!({
            "schema": 1,
            "version": "0.2.0",
            "release_url": "https://github.com/ifeakinloye/locus/releases/tag/v0.2.0",
            "notes": ["- Faster screening.", "Added Windows support."],
            "platforms": {
                "macos-arm64": {
                    "channel": "stable",
                    "install": "self_update",
                    "min_os": "13.0",
                    "assets": {
                        "zip": {
                            "url": "https://github.com/ifeakinloye/locus/releases/download/v0.2.0/Locus-0.2.0-macOS-arm64.zip",
                            "bytes": 42000000,
                            "sha256_url": "https://github.com/ifeakinloye/locus/releases/download/v0.2.0/Locus-0.2.0-macOS-arm64.zip.sha256"
                        },
                        "dmg": {
                            "url": "https://github.com/ifeakinloye/locus/releases/download/v0.2.0/Locus-0.2.0-macOS-arm64.dmg",
                            "bytes": 44000000,
                            "sha256": digest
                        }
                    }
                },
                "windows-x86_64": {
                    "channel": "stable",
                    "install": "open_release",
                    "assets": {
                        "zip": {
                            "url": "https://github.com/ifeakinloye/locus/releases/download/v0.2.0/Locus-0.2.0-windows-x86_64.zip",
                            "bytes": 40000000,
                            "sha256": digest
                        }
                    }
                }
            }
        });

        let mac = parse_update_manifest(&manifest, &current, Some("macos-arm64"))
            .unwrap()
            .expect("macos update");
        assert_eq!(mac.version, Version::new(0, 2, 0));
        assert_eq!(
            mac.notes,
            vec!["Faster screening.", "Added Windows support."]
        );
        assert!(mac.zip.as_ref().unwrap().sha256_url.as_deref().unwrap().ends_with(".sha256"));
        assert_eq!(
            mac.dmg.as_ref().unwrap().sha256_url.as_deref(),
            Some(format!("sha256:{digest}").as_str())
        );

        let win = parse_update_manifest(&manifest, &current, Some("windows-x86_64"))
            .unwrap()
            .expect("windows update");
        assert_eq!(win.zip.as_ref().unwrap().name, "Locus-0.2.0-windows-x86_64.zip");
        assert!(win.dmg.is_none());

        // Missing platform key or unsupported arch resolves cleanly as UpToDate.
        assert_eq!(
            parse_update_manifest(&manifest, &current, Some("linux-x86_64")),
            Ok(None)
        );
        assert_eq!(parse_update_manifest(&manifest, &current, None), Ok(None));

        // Same version or downgrade resolves as UpToDate.
        assert_eq!(
            parse_update_manifest(&manifest, &Version::new(0, 2, 0), Some("macos-arm64")),
            Ok(None)
        );

        // Missing checksum fails closed.
        let mut no_hash = manifest.clone();
        no_hash["platforms"]["windows-x86_64"]["assets"]["zip"]
            .as_object_mut()
            .unwrap()
            .remove("sha256");
        let err = parse_update_manifest(&no_hash, &current, Some("windows-x86_64")).unwrap_err();
        assert!(matches!(err, UpdateError::Integrity(_)));

        // Foreign host URL rejected.
        let mut bad_host = manifest.clone();
        bad_host["platforms"]["windows-x86_64"]["assets"]["zip"]["url"] =
            json!("https://evil.example/Locus.zip");
        let err = parse_update_manifest(&bad_host, &current, Some("windows-x86_64")).unwrap_err();
        assert!(matches!(err, UpdateError::InvalidRelease(_)));
    }

    #[test]
    fn parses_release_workflow_manifest_exact_shape() {
        let current = Version::new(0, 9, 0);
        let mac_zip_sha = "1".repeat(64);
        let mac_dmg_sha = "2".repeat(64);
        let win_zip_sha = "3".repeat(64);
        // Exact JSON structure emitted by `.github/workflows/release.yml` (publish job).
        let manifest = json!({
            "schema": 1,
            "version": "1.0.0",
            "release_url": "https://github.com/ifeakinloye/locus/releases/tag/v1.0.0",
            "platforms": {
                "macos-arm64": {
                    "channel": "stable",
                    "install": "self_replace",
                    "min_os": "14.0",
                    "assets": {
                        "zip": {
                            "name": "Locus-1.0.0-macOS-arm64.zip",
                            "url": "https://github.com/ifeakinloye/locus/releases/download/v1.0.0/Locus-1.0.0-macOS-arm64.zip",
                            "size": 45_678_901,
                            "sha256": mac_zip_sha,
                        },
                        "dmg": {
                            "name": "Locus-1.0.0-macOS-arm64.dmg",
                            "url": "https://github.com/ifeakinloye/locus/releases/download/v1.0.0/Locus-1.0.0-macOS-arm64.dmg",
                            "size": 47_890_123,
                            "sha256": mac_dmg_sha,
                        },
                    },
                },
                "windows-x86_64": {
                    "channel": "stable",
                    "install": "open_release",
                    "assets": {
                        "zip": {
                            "name": "Locus-1.0.0-Windows-x86_64.zip",
                            "url": "https://github.com/ifeakinloye/locus/releases/download/v1.0.0/Locus-1.0.0-Windows-x86_64.zip",
                            "size": 41_234_567,
                            "sha256": win_zip_sha,
                        },
                    },
                },
            },
        });

        let mac = parse_update_manifest(&manifest, &current, Some("macos-arm64"))
            .unwrap()
            .expect("macos update");
        assert_eq!(mac.version, Version::new(1, 0, 0));
        assert_eq!(mac.tag, "v1.0.0");
        assert_eq!(
            mac.release_url,
            "https://github.com/ifeakinloye/locus/releases/tag/v1.0.0"
        );
        let mac_zip = mac.zip.as_ref().expect("macOS zip asset");
        assert_eq!(mac_zip.name, "Locus-1.0.0-macOS-arm64.zip");
        assert_eq!(mac_zip.bytes, Some(45_678_901));
        assert_eq!(
            mac_zip.sha256_url.as_deref(),
            Some(format!("sha256:{mac_zip_sha}").as_str())
        );
        let mac_dmg = mac.dmg.as_ref().expect("macOS dmg asset");
        assert_eq!(mac_dmg.name, "Locus-1.0.0-macOS-arm64.dmg");
        assert_eq!(mac_dmg.bytes, Some(47_890_123));
        assert_eq!(
            mac_dmg.sha256_url.as_deref(),
            Some(format!("sha256:{mac_dmg_sha}").as_str())
        );

        let win = parse_update_manifest(&manifest, &current, Some("windows-x86_64"))
            .unwrap()
            .expect("windows update");
        assert_eq!(win.version, Version::new(1, 0, 0));
        let win_zip = win.zip.as_ref().expect("windows zip asset");
        assert_eq!(win_zip.name, "Locus-1.0.0-Windows-x86_64.zip");
        assert_eq!(win_zip.bytes, Some(41_234_567));
        assert_eq!(
            win_zip.sha256_url.as_deref(),
            Some(format!("sha256:{win_zip_sha}").as_str())
        );
        assert!(win.dmg.is_none());
    }

    #[test]
    fn platform_keys_and_apple_designated_requirements() {
        assert_eq!(platform_key_for("macos", "aarch64"), Some("macos-arm64"));
        assert_eq!(platform_key_for("macos", "x86_64"), None);
        assert_eq!(platform_key_for("windows", "x86_64"), Some("windows-x86_64"));
        assert_eq!(platform_key_for("linux", "x86_64"), Some("linux-x86_64"));

        assert_eq!(BUNDLE_ID, "io.github.ifeakinloye.locus");
        let app_req = app_designated_requirement();
        assert!(app_req.contains("anchor apple generic"));
        assert!(app_req.contains("identifier \"io.github.ifeakinloye.locus\""));
        assert!(app_req.contains("certificate 1[field.1.2.840.113635.100.6.2.6] exists"));
        assert!(app_req.contains("certificate leaf[field.1.2.840.113635.100.6.1.13] exists"));
        assert!(app_req.contains(&format!("certificate leaf[subject.OU] = \"{}\"", expected_team_id())));

        let dmg_req = dmg_designated_requirement();
        assert!(dmg_req.contains("anchor apple generic"));
        assert!(dmg_req.contains(&format!("certificate leaf[subject.OU] = \"{}\"", expected_team_id())));
        assert!(!dmg_req.contains("identifier "));

        assert!(is_allowed_release_url(
            "https://github.com/ifeakinloye/locus/releases/tag/v0.2.0"
        ));
        assert!(!is_allowed_release_url("https://evil.example/releases/tag/v0.2.0"));
        assert!(!is_allowed_release_url(
            "https://github.com/ifeakinloye/locus/releases/tag/v0.2.0&calc"
        ));
        assert!(matches!(
            open_release_url("https://evil.example/"),
            Err(UpdateError::InvalidRelease(_))
        ));
    }

    #[test]
    fn can_check_only_without_a_known_release_and_download_fraction() {
        let release = parse_github_release(&sample_release_json(), &Version::new(0, 1, 0), "arm64")
            .unwrap()
            .unwrap();

        assert!(UpdateState::Idle.can_check());
        assert!(UpdateState::UpToDate.can_check());
        assert!(!UpdateState::Checking.can_check());
        assert!(
            UpdateState::Failed {
                release: None,
                error: UpdateError::Network("offline".into()),
            }
            .can_check()
        );

        let available = UpdateState::Available(release.clone());
        assert!(!available.can_check());
        assert_eq!(available.release(), Some(&release));
        assert_eq!(available.download_fraction(), None);

        let dl = UpdateState::Downloading {
            release: release.clone(),
            received: 25,
            total: Some(100),
            asset: AssetKind::Zip,
        };
        assert!(!dl.can_check());
        assert_eq!(dl.download_fraction(), Some(0.25));

        assert!(
            !UpdateState::Failed {
                release: Some(release),
                error: UpdateError::Signature("bad sig".into()),
            }
            .can_check()
        );
    }

    #[test]
    fn simulated_update_states_cover_all_hooks() {
        assert_eq!(simulated_update_state_from("idle"), Some(UpdateState::Idle));
        assert_eq!(
            simulated_update_state_from("uptodate"),
            Some(UpdateState::UpToDate)
        );
        assert_eq!(
            simulated_update_state_from("checking"),
            Some(UpdateState::Checking)
        );
        assert!(matches!(
            simulated_update_state_from("installing"),
            Some(UpdateState::Installing(release)) if release.version > current_version()
        ));
        assert!(matches!(
            simulated_update_state_from("check_error"),
            Some(UpdateState::Failed {
                release: None,
                error: UpdateError::Network(_),
            })
        ));
        assert!(matches!(
            simulated_update_state_from("available"),
            Some(UpdateState::Available(_))
        ));
        assert!(matches!(
            simulated_update_state_from("downloading"),
            Some(UpdateState::Downloading { .. })
        ));
        assert!(matches!(
            simulated_update_state_from("verifying"),
            Some(UpdateState::Verifying { .. })
        ));
        assert!(matches!(
            simulated_update_state_from("ready"),
            Some(UpdateState::ReadyToRelaunch { .. })
        ));
        assert!(matches!(
            simulated_update_state_from("manual"),
            Some(UpdateState::Manual { .. })
        ));
        assert!(matches!(
            simulated_update_state_from("error"),
            Some(UpdateState::Failed {
                release: Some(_),
                error: UpdateError::Network(_),
            })
        ));
        assert!(matches!(
            simulated_update_state_from("signature_error"),
            Some(UpdateState::Failed {
                release: Some(_),
                error: UpdateError::Signature(_),
            })
        ));
        assert!(simulated_update_state_from("unknown").is_none());
    }

    #[test]
    fn parses_codesign_fields_and_sha256_sidecars() {
        let output = "Executable=/Applications/Locus.app/Contents/MacOS/Locus\nIdentifier=io.github.ifeakinloye.locus\nTeamIdentifier=M5W62J845V\n";
        assert_eq!(
            extract_codesign_field(output, "Identifier"),
            Some("io.github.ifeakinloye.locus")
        );
        assert_eq!(
            extract_codesign_field(output, "TeamIdentifier"),
            Some("M5W62J845V")
        );
        assert_eq!(extract_codesign_field(output, "Missing"), None);

        let digest = "a".repeat(64);
        assert_eq!(
            parse_sha256_text(&format!("{}  Locus.zip\n", digest.to_ascii_uppercase())),
            Some(digest)
        );
        assert_eq!(parse_sha256_text("not-a-hash"), None);
    }

    #[test]
    fn bundle_detection_and_replaceability() {
        assert_eq!(
            app_bundle_from_exe(Path::new("/Applications/Locus.app/Contents/MacOS/Locus")),
            Some(PathBuf::from("/Applications/Locus.app"))
        );
        assert_eq!(
            app_bundle_from_exe(Path::new("/Users/me/target/debug/locus-app")),
            None
        );
        assert!(!bundle_is_replaceable(Path::new(
            "/private/var/folders/x/AppTranslocation/ABC/d/Locus.app"
        )));
        assert!(!bundle_is_replaceable(Path::new("/Volumes/Locus/Locus.app")));

        let tmp = tempfile::tempdir().unwrap();
        let app = tmp.path().join("Locus.app");
        std::fs::create_dir(&app).unwrap();
        assert!(bundle_is_replaceable(&app));
    }

    #[test]
    fn preferred_asset_selects_zip_when_replaceable_and_dmg_otherwise() {
        let release = parse_github_release(&sample_release_json(), &Version::new(0, 1, 0), "arm64")
            .unwrap()
            .unwrap();
        assert_eq!(preferred_asset(&release, true).unwrap().0, AssetKind::Zip);
        assert_eq!(preferred_asset(&release, false).unwrap().0, AssetKind::Dmg);
    }

    #[test]
    fn cleanup_refuses_non_staging_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let safe_dir = tmp.path().join("keep-me");
        std::fs::create_dir(&safe_dir).unwrap();
        cleanup_staged_artifact(&safe_dir);
        assert!(safe_dir.exists());

        let staging = tmp.path().join("locus-update-test-123");
        let nested = staging.join("extracted/Locus.app");
        std::fs::create_dir_all(&nested).unwrap();
        cleanup_staged_artifact(&nested);
        assert!(!staging.exists());
    }

    #[test]
    fn formats_download_sizes_readably() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2 KB");
        assert_eq!(format_bytes(18_500_000), "17.6 MB");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn swap_bundles_atomic_exchanges_and_rolls_back() {
        let tmp = tempfile::tempdir().unwrap();
        let staged = tmp.path().join("staged.app");
        let target = tmp.path().join("target.app");
        std::fs::create_dir(&staged).unwrap();
        std::fs::create_dir(&target).unwrap();
        std::fs::write(staged.join("version"), "0.2.0").unwrap();
        std::fs::write(target.join("version"), "0.1.0").unwrap();

        let backup = swap_bundles_atomic(&staged, &target).unwrap();
        assert_eq!(std::fs::read_to_string(target.join("version")).unwrap(), "0.2.0");
        assert_eq!(std::fs::read_to_string(backup.join("version")).unwrap(), "0.1.0");

        swap_bundles_atomic(&backup, &target).unwrap();
        assert_eq!(std::fs::read_to_string(target.join("version")).unwrap(), "0.1.0");
        assert_eq!(std::fs::read_to_string(staged.join("version")).unwrap(), "0.2.0");
    }
}
