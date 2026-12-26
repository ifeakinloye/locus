//! Resumable, hash-verified downloads for built-in local models.

use std::error::Error as StdError;
use std::fmt;
use std::io::{self, Read, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use reqwest::header::{ACCEPT_ENCODING, CONTENT_RANGE, RANGE, USER_AGENT};
use reqwest::{Client, StatusCode, Url};
use sha2::{Digest, Sha256};
use thiserror::Error;
use tokio::io::{AsyncSeekExt, AsyncWriteExt};
use tokio::sync::{oneshot, watch};

use super::catalog::{CatalogFile, CatalogModel, ModelId};
use super::store::{is_installed, is_regular_file_with_len, model_dir, part_path, regular_file_len};

/// Extra free space required above the remaining download bytes.
pub const DISK_MARGIN_BYTES: u64 = 2 * 1024 * 1024 * 1024;

const DEFAULT_BASE_URL: &str = "https://huggingface.co";
const DOWNLOAD_USER_AGENT: &str = "Locus/0.1";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const READ_TIMEOUT: Duration = Duration::from_secs(60);
const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);
const HASH_BUFFER_SIZE: usize = 4 * 1024 * 1024;
const MAX_REDIRECTS: usize = 10;

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum DownloadError {
    Damaged,
    Offline,
    Blocked(u16),
    DiskFull,
    Io,
}

/// Install state for a model. Absence from the map means not installed.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum InstallState {
    Downloading {
        done: u64,
        total: u64,
        bytes_per_sec: u64,
    },
    Paused {
        done: u64,
        total: u64,
    },
    Verifying,
    Installed,
    Failed(DownloadError),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadProgress {
    pub model: ModelId,
    pub state: InstallState,
}

#[derive(Debug, Error)]
pub enum StartDownloadError {
    #[error("download failed: {0:?}")]
    Failed(DownloadError),
    #[error("downloads are not yet implemented")]
    Unimplemented,
}

pub struct DownloadHandle {
    pub model: ModelId,
    pub progress: watch::Receiver<DownloadProgress>,
    cancel_tx: Option<oneshot::Sender<()>>,
}

impl DownloadHandle {
    pub fn cancel(mut self) {
        if let Some(tx) = self.cancel_tx.take() {
            let _ = tx.send(());
        }
    }
}

#[derive(Debug)]
struct BlockedRedirectError {
    host: String,
}

impl fmt::Display for BlockedRedirectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "blocked redirect to disallowed host: {}", self.host)
    }
}

impl StdError for BlockedRedirectError {}

/// Starts a resumable, SHA-256-verified HTTPS download for `model` from Hugging Face.
///
/// Time Machine backup exclusion (`NSURLIsExcludedFromBackupKey`) is handled by the macOS
/// app layer (`locus-app/src/mac.rs`) so `locus-ai` remains cross-platform with no OS bindings.
pub fn start_download(
    base_dir: PathBuf,
    model: &'static CatalogModel,
    free_disk_bytes: Option<u64>,
) -> Result<DownloadHandle, StartDownloadError> {
    start_download_inner(
        base_dir,
        model,
        free_disk_bytes,
        DEFAULT_BASE_URL.to_owned(),
        false,
    )
}

#[cfg(test)]
pub(crate) fn start_download_from_base_url(
    base_dir: PathBuf,
    model: &'static CatalogModel,
    free_disk_bytes: Option<u64>,
    base_url: String,
    allow_loopback_http: bool,
) -> Result<DownloadHandle, StartDownloadError> {
    start_download_inner(base_dir, model, free_disk_bytes, base_url, allow_loopback_http)
}

fn start_download_inner(
    base_dir: PathBuf,
    model: &'static CatalogModel,
    free_disk_bytes: Option<u64>,
    base_url: String,
    allow_loopback_http: bool,
) -> Result<DownloadHandle, StartDownloadError> {
    if model.files.is_empty() {
        return Err(StartDownloadError::Failed(DownloadError::Damaged));
    }

    // Already completely installed: report Installed without hitting the network.
    if is_installed(&base_dir, model) {
        let (progress_tx, progress_rx) = watch::channel(DownloadProgress {
            model: model.id,
            state: InstallState::Installed,
        });
        let (cancel_tx, _cancel_rx) = oneshot::channel();
        drop(progress_tx);
        return Ok(DownloadHandle {
            model: model.id,
            progress: progress_rx,
            cancel_tx: Some(cancel_tx),
        });
    }

    let initial_done = already_downloaded_bytes(&base_dir, model);
    let total = model.total_bytes();
    let remaining = total.saturating_sub(initial_done);
    check_disk_space(remaining, free_disk_bytes).map_err(StartDownloadError::Failed)?;

    let client = build_download_client(allow_loopback_http).map_err(StartDownloadError::Failed)?;

    let (progress_tx, progress_rx) = watch::channel(DownloadProgress {
        model: model.id,
        state: InstallState::Downloading {
            done: initial_done,
            total,
            bytes_per_sec: 0,
        },
    });
    let (cancel_tx, cancel_rx) = oneshot::channel();

    tokio::spawn(async move {
        let outcome = run_model_download(
            &client,
            &base_url,
            allow_loopback_http,
            &base_dir,
            model,
            free_disk_bytes,
            &progress_tx,
            cancel_rx,
        )
        .await;

        match outcome {
            Ok(DownloadOutcome::Installed) => {
                let _ = progress_tx.send(DownloadProgress {
                    model: model.id,
                    state: InstallState::Installed,
                });
            }
            Ok(DownloadOutcome::Paused { done }) => {
                let _ = progress_tx.send(DownloadProgress {
                    model: model.id,
                    state: InstallState::Paused { done, total },
                });
            }
            Err(err) => {
                let _ = progress_tx.send(DownloadProgress {
                    model: model.id,
                    state: InstallState::Failed(err),
                });
            }
        }
    });

    Ok(DownloadHandle {
        model: model.id,
        progress: progress_rx,
        cancel_tx: Some(cancel_tx),
    })
}

enum DownloadOutcome {
    Installed,
    Paused { done: u64 },
}

fn check_disk_space(remaining: u64, free_disk_bytes: Option<u64>) -> Result<(), DownloadError> {
    if let Some(free) = free_disk_bytes {
        let need = remaining.saturating_add(DISK_MARGIN_BYTES);
        if free < need {
            return Err(DownloadError::DiskFull);
        }
    }
    Ok(())
}

fn already_downloaded_bytes(base_dir: &Path, model: &CatalogModel) -> u64 {
    let dir = model_dir(base_dir, model);
    let mut done = 0u64;
    for file in model.files {
        if is_regular_file_with_len(&dir.join(file.name), file.bytes) {
            done = done.saturating_add(file.bytes);
            continue;
        }
        if let Some(len) = regular_file_len(&part_path(&dir, file.name)) {
            done = done.saturating_add(len.min(file.bytes));
        }
    }
    done
}

fn is_allowed_hf_host(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    host == "huggingface.co"
        || host.ends_with(".huggingface.co")
        || host.ends_with(".hf.co")
}

fn is_allowed_download_url(url: &Url, allow_loopback_http: bool) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    match url.scheme() {
        "https" => is_allowed_hf_host(host) || (allow_loopback_http && host == "127.0.0.1"),
        "http" => allow_loopback_http && host == "127.0.0.1",
        _ => false,
    }
}

fn build_download_client(allow_loopback_http: bool) -> Result<Client, DownloadError> {
    let redirect_policy = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= MAX_REDIRECTS {
            let host = attempt.url().host_str().unwrap_or_default().to_owned();
            return attempt.error(BlockedRedirectError { host });
        }
        if !is_allowed_download_url(attempt.url(), allow_loopback_http) {
            let host = attempt.url().host_str().unwrap_or_default().to_owned();
            return attempt.error(BlockedRedirectError { host });
        }
        attempt.follow()
    });

    // Deliberately do NOT call `.no_proxy()`: hospital networks often use system proxies.
    // Deliberately do NOT set a total `.timeout()`: multi-GB models take minutes.
    let mut builder = Client::builder()
        .redirect(redirect_policy)
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT)
        .user_agent(DOWNLOAD_USER_AGENT);

    if !allow_loopback_http {
        builder = builder.https_only(true);
    }

    builder.build().map_err(|_| DownloadError::Io)
}

fn build_file_url(base_url: &str, model: &CatalogModel, file: &CatalogFile) -> String {
    format!(
        "{}/{}/resolve/{}/{}",
        base_url.trim_end_matches('/'),
        model.repo,
        model.revision,
        file.name
    )
}

/// Parses an RFC 9110 `Content-Range` header and verifies it matches our `bytes={offset}-` request.
fn validate_content_range(header_value: &str, expected_offset: u64, expected_total: u64) -> bool {
    let Some(rest) = header_value.trim().get(6..) else {
        return false;
    };
    let Some(unit) = header_value.trim().get(..6) else {
        return false;
    };
    if !unit.eq_ignore_ascii_case("bytes ") {
        return false;
    }

    let Some((range_part, total_part)) = rest.split_once('/') else {
        return false;
    };
    let Some((start_str, end_str)) = range_part.split_once('-') else {
        return false;
    };

    let Ok(start) = start_str.parse::<u64>() else {
        return false;
    };
    let Ok(end) = end_str.parse::<u64>() else {
        return false;
    };

    if start != expected_offset || end < start {
        return false;
    }
    if expected_total > 0 && end >= expected_total {
        return false;
    }
    if total_part != "*" {
        let Ok(total) = total_part.parse::<u64>() else {
            return false;
        };
        if total != expected_total {
            return false;
        }
    }
    true
}

fn map_reqwest_error(err: &reqwest::Error) -> DownloadError {
    let mut source = err.source();
    while let Some(cur) = source {
        if cur.downcast_ref::<BlockedRedirectError>().is_some() {
            return DownloadError::Blocked(0);
        }
        source = cur.source();
    }
    if err.is_redirect() {
        return DownloadError::Blocked(0);
    }
    DownloadError::Offline
}

fn is_disk_full(err: &io::Error) -> bool {
    if err.kind() == io::ErrorKind::StorageFull {
        return true;
    }
    match err.raw_os_error() {
        #[cfg(unix)]
        Some(28) => true, // ENOSPC
        #[cfg(windows)]
        Some(112) => true, // ERROR_DISK_FULL
        _ => false,
    }
}

fn map_io_error(err: &io::Error) -> DownloadError {
    if is_disk_full(err) {
        DownloadError::DiskFull
    } else {
        DownloadError::Io
    }
}

fn map_http_status(status: StatusCode) -> DownloadError {
    match status.as_u16() {
        401 | 403 | 407 | 451 => DownloadError::Blocked(status.as_u16()),
        416 => DownloadError::Damaged,
        408 | 429 | 500..=599 => DownloadError::Offline,
        _ => DownloadError::Io,
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_model_download(
    client: &Client,
    base_url: &str,
    allow_loopback_http: bool,
    base_dir: &Path,
    model: &'static CatalogModel,
    free_disk_bytes: Option<u64>,
    progress_tx: &watch::Sender<DownloadProgress>,
    mut cancel_rx: oneshot::Receiver<()>,
) -> Result<DownloadOutcome, DownloadError> {
    let dir = model_dir(base_dir, model);
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| map_io_error(&e))?;

    let total = model.total_bytes();
    let mut completed_files_bytes = 0u64;
    let mut cancel_active = true;

    for file in model.files {
        let final_path = dir.join(file.name);
        if is_regular_file_with_len(&final_path, file.bytes) {
            completed_files_bytes = completed_files_bytes.saturating_add(file.bytes);
            continue;
        }

        let part = part_path(&dir, file.name);
        let url_str = build_file_url(base_url, model, file);
        let url = Url::parse(&url_str).map_err(|_| DownloadError::Blocked(0))?;
        if !is_allowed_download_url(&url, allow_loopback_http) {
            return Err(DownloadError::Blocked(0));
        }

        let mut offset = regular_file_len(&part).unwrap_or(0);
        if offset > file.bytes {
            let f = tokio::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&part)
                .await
                .map_err(|e| map_io_error(&e))?;
            drop(f);
            offset = 0;
        }

        if offset < file.bytes {
            match download_single_file(
                client,
                url,
                &part,
                file,
                offset,
                completed_files_bytes,
                total,
                free_disk_bytes,
                progress_tx,
                &mut cancel_rx,
                &mut cancel_active,
            )
            .await?
            {
                FileTransferOutcome::Completed => {}
                FileTransferOutcome::Paused { done } => return Ok(DownloadOutcome::Paused { done }),
            }
        }

        // Verify SHA-256 on a blocking thread with a 4 MiB buffer, sync, and atomically rename.
        let _ = progress_tx.send(DownloadProgress {
            model: model.id,
            state: InstallState::Verifying,
        });

        let expected_sha = file.sha256.to_ascii_lowercase();
        let part_for_verify = part.clone();
        let final_for_verify = final_path.clone();
        let expected_bytes = file.bytes;
        let verify_result = tokio::task::spawn_blocking(move || {
            verify_sync_and_rename(&part_for_verify, &final_for_verify, expected_bytes, &expected_sha)
        })
        .await
        .map_err(|_| DownloadError::Io)?;

        match verify_result {
            Ok(()) => {
                completed_files_bytes = completed_files_bytes.saturating_add(file.bytes);
            }
            Err(err) => {
                if err == DownloadError::Damaged {
                    let _ = tokio::fs::remove_file(&part).await;
                }
                return Err(err);
            }
        }
    }

    Ok(DownloadOutcome::Installed)
}

enum FileTransferOutcome {
    Completed,
    Paused { done: u64 },
}

#[allow(clippy::too_many_arguments)]
async fn download_single_file(
    client: &Client,
    url: Url,
    part: &Path,
    file: &CatalogFile,
    mut offset: u64,
    completed_files_bytes: u64,
    total_bytes: u64,
    free_disk_bytes: Option<u64>,
    progress_tx: &watch::Sender<DownloadProgress>,
    cancel_rx: &mut oneshot::Receiver<()>,
    cancel_active: &mut bool,
) -> Result<FileTransferOutcome, DownloadError> {
    // Never send user/project data; keep Accept-Encoding identity so byte offsets match raw GGUF.
    let mut request = client
        .get(url)
        .header(USER_AGENT, DOWNLOAD_USER_AGENT)
        .header(ACCEPT_ENCODING, "identity");

    if offset > 0 {
        request = request.header(RANGE, format!("bytes={offset}-"));
    }

    let send_fut = request.send();
    tokio::pin!(send_fut);
    let mut response = if *cancel_active {
        tokio::select! {
            biased;
            res = &mut *cancel_rx => {
                if res.is_ok() {
                    return Ok(FileTransferOutcome::Paused {
                        done: completed_files_bytes.saturating_add(offset),
                    });
                }
                *cancel_active = false;
                (&mut send_fut).await.map_err(|e| map_reqwest_error(&e))?
            }
            resp = &mut send_fut => resp.map_err(|e| map_reqwest_error(&e))?,
        }
    } else {
        send_fut.await.map_err(|e| map_reqwest_error(&e))?
    };

    let status = response.status();
    let mut open_opts = tokio::fs::OpenOptions::new();
    open_opts.create(true).write(true);

    if offset > 0 {
        match status {
            StatusCode::PARTIAL_CONTENT => {
                let header_val = response
                    .headers()
                    .get(CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                    .ok_or(DownloadError::Damaged)?;
                if !validate_content_range(header_val, offset, file.bytes) {
                    return Err(DownloadError::Damaged);
                }
            }
            StatusCode::OK => {
                // Server ignored Range and restarted from byte 0.
                offset = 0;
                let remaining = total_bytes.saturating_sub(completed_files_bytes);
                check_disk_space(remaining, free_disk_bytes)?;
                open_opts.truncate(true);
            }
            other => return Err(map_http_status(other)),
        }
    } else {
        match status {
            StatusCode::OK => {
                open_opts.truncate(true);
            }
            StatusCode::PARTIAL_CONTENT => {
                let header_val = response
                    .headers()
                    .get(CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                    .ok_or(DownloadError::Damaged)?;
                if !validate_content_range(header_val, 0, file.bytes) {
                    return Err(DownloadError::Damaged);
                }
                open_opts.truncate(true);
            }
            other => return Err(map_http_status(other)),
        }
    }

    let mut out = open_opts.open(part).await.map_err(|e| map_io_error(&e))?;
    if offset > 0 {
        out.seek(SeekFrom::Start(offset))
            .await
            .map_err(|e| map_io_error(&e))?;
    }

    let mut file_done = offset;
    let mut last_emit = Instant::now();
    let mut last_sample_done = completed_files_bytes.saturating_add(file_done);
    let mut ema_bps = 0.0_f64;

    loop {
        let maybe_chunk = if *cancel_active {
            tokio::select! {
                biased;
                res = &mut *cancel_rx => {
                    if res.is_ok() {
                        let _ = out.flush().await;
                        let _ = out.sync_data().await;
                        return Ok(FileTransferOutcome::Paused {
                            done: completed_files_bytes.saturating_add(file_done),
                        });
                    }
                    *cancel_active = false;
                    response.chunk().await
                }
                chunk = response.chunk() => chunk,
            }
        } else {
            response.chunk().await
        };

        let chunk = match maybe_chunk {
            Ok(Some(bytes)) => bytes,
            Ok(None) => break,
            Err(err) => {
                let _ = out.flush().await;
                return Err(map_reqwest_error(&err));
            }
        };

        let next_file_done = file_done.saturating_add(chunk.len() as u64);
        if next_file_done > file.bytes {
            drop(out);
            let _ = tokio::fs::remove_file(part).await;
            return Err(DownloadError::Damaged);
        }

        if let Err(err) = out.write_all(&chunk).await {
            return Err(map_io_error(&err));
        }
        file_done = next_file_done;

        let total_done = completed_files_bytes.saturating_add(file_done);
        let elapsed = last_emit.elapsed();
        if elapsed >= PROGRESS_INTERVAL {
            let delta = total_done.saturating_sub(last_sample_done) as f64;
            let inst = delta / elapsed.as_secs_f64();
            ema_bps = if ema_bps == 0.0 {
                inst
            } else {
                0.3 * inst + 0.7 * ema_bps
            };
            let model_id = progress_tx.borrow().model;
            let _ = progress_tx.send(DownloadProgress {
                model: model_id,
                state: InstallState::Downloading {
                    done: total_done,
                    total: total_bytes,
                    bytes_per_sec: ema_bps.round() as u64,
                },
            });
            last_emit = Instant::now();
            last_sample_done = total_done;
        }
    }

    out.flush().await.map_err(|e| map_io_error(&e))?;
    drop(out);

    let total_done = completed_files_bytes.saturating_add(file_done);
    let final_bps = {
        let elapsed = last_emit.elapsed().as_secs_f64();
        if elapsed > 0.0 && total_done > last_sample_done {
            let inst = (total_done - last_sample_done) as f64 / elapsed;
            if ema_bps == 0.0 {
                inst
            } else {
                0.3 * inst + 0.7 * ema_bps
            }
        } else {
            ema_bps
        }
    };
    let model_id = progress_tx.borrow().model;
    let _ = progress_tx.send(DownloadProgress {
        model: model_id,
        state: InstallState::Downloading {
            done: total_done,
            total: total_bytes,
            bytes_per_sec: final_bps.round() as u64,
        },
    });

    if file_done < file.bytes {
        // Premature EOF: preserve `.part` so the next attempt can resume.
        return Err(DownloadError::Offline);
    }

    Ok(FileTransferOutcome::Completed)
}

fn verify_sync_and_rename(
    part: &Path,
    final_path: &Path,
    expected_bytes: u64,
    expected_sha256_lower: &str,
) -> Result<(), DownloadError> {
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(part)
        .map_err(|e| map_io_error(&e))?;

    let meta = file.metadata().map_err(|e| map_io_error(&e))?;
    if meta.len() != expected_bytes {
        return Err(DownloadError::Damaged);
    }

    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; HASH_BUFFER_SIZE];
    loop {
        let read = file.read(&mut buf).map_err(|e| map_io_error(&e))?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    let digest = hasher.finalize();
    let actual_hex = encode_lower_hex(&digest);

    if actual_hex != expected_sha256_lower {
        return Err(DownloadError::Damaged);
    }

    file.sync_all().map_err(|e| map_io_error(&e))?;
    drop(file);

    // On Windows, `rename` fails if the destination already exists.
    if cfg!(windows) && final_path.exists() {
        let _ = std::fs::remove_file(final_path);
    }
    std::fs::rename(part, final_path).map_err(|e| map_io_error(&e))?;
    Ok(())
}

fn encode_lower_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use axum::Router;
    use axum::body::Body;
    use axum::extract::State;
    use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
    use axum::response::{IntoResponse, Response};
    use axum::routing::get;
    use tokio::net::TcpListener;

    use super::*;
    use crate::builtin::catalog::ModelRole;
    use crate::builtin::store::scan_installed_models;

    fn sha256_hex(data: &[u8]) -> String {
        encode_lower_hex(&Sha256::digest(data))
    }

    fn leak_model(id: &'static str, files: Vec<CatalogFile>) -> &'static CatalogModel {
        let files: &'static [CatalogFile] = Box::leak(files.into_boxed_slice());
        Box::leak(Box::new(CatalogModel {
            id,
            name: "Test Model",
            role: ModelRole::Light,
            repo: "org/repo",
            revision: "1111111111111111111111111111111111111111",
            files,
            resident_bytes: None,
            fit_bytes: 1024,
            terms: None,
        }))
    }

    fn leak_str(s: String) -> &'static str {
        Box::leak(s.into_boxed_str())
    }

    async fn spawn_server(app: Router) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local_addr");
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        format!("http://127.0.0.1:{}", addr.port())
    }

    async fn wait_terminal(rx: &mut watch::Receiver<DownloadProgress>) -> InstallState {
        loop {
            let state = rx.borrow_and_update().state;
            if matches!(
                state,
                InstallState::Installed | InstallState::Paused { .. } | InstallState::Failed(_)
            ) {
                return state;
            }
            rx.changed().await.expect("progress channel closed");
        }
    }

    fn parse_range_start(headers: &HeaderMap) -> Option<usize> {
        let raw = headers.get(header::RANGE)?.to_str().ok()?;
        let rest = raw.strip_prefix("bytes=")?;
        let start = rest.strip_suffix('-')?;
        start.parse::<usize>().ok()
    }

    #[test]
    fn allowed_host_rules_are_strict() {
        assert!(is_allowed_hf_host("huggingface.co"));
        assert!(is_allowed_hf_host("HUGGINGFACE.CO."));
        assert!(is_allowed_hf_host("cdn-lfs.huggingface.co"));
        assert!(is_allowed_hf_host("us.aws.cdn.hf.co"));
        assert!(!is_allowed_hf_host("hf.co"));
        assert!(!is_allowed_hf_host("evilhuggingface.co"));
        assert!(!is_allowed_hf_host("evil-hf.co"));
        assert!(!is_allowed_hf_host("example.com"));

        let http_hf = Url::parse("http://huggingface.co/file").expect("url");
        assert!(!is_allowed_download_url(&http_hf, false));
        assert!(!is_allowed_download_url(&http_hf, true));

        let http_loop = Url::parse("http://127.0.0.1:8080/file").expect("url");
        assert!(!is_allowed_download_url(&http_loop, false));
        assert!(is_allowed_download_url(&http_loop, true));
    }

    #[tokio::test]
    async fn clean_download_and_resume_with_206_content_range() {
        let payload = b"hello built-in local models with resume!".to_vec();
        let sha = leak_str(sha256_hex(&payload));
        let model = leak_model(
            "clean-resume",
            vec![CatalogFile {
                name: "model.gguf",
                bytes: payload.len() as u64,
                sha256: sha,
            }],
        );

        let seen_range = Arc::new(AtomicUsize::new(usize::MAX));
        let app = Router::new()
            .route(
                "/org/repo/resolve/{rev}/{name}",
                get({
                    let payload = payload.clone();
                    let seen_range = Arc::clone(&seen_range);
                    move |headers: HeaderMap| {
                        let payload = payload.clone();
                        let seen_range = Arc::clone(&seen_range);
                        async move {
                            if let Some(start) = parse_range_start(&headers) {
                                seen_range.store(start, Ordering::SeqCst);
                                let slice = payload[start..].to_vec();
                                let mut resp = Response::new(Body::from(slice));
                                *resp.status_mut() = StatusCode::PARTIAL_CONTENT;
                                let cr = format!(
                                    "bytes {}-{}/{}",
                                    start,
                                    payload.len() - 1,
                                    payload.len()
                                );
                                resp.headers_mut().insert(
                                    header::CONTENT_RANGE,
                                    HeaderValue::from_str(&cr).expect("cr"),
                                );
                                resp
                            } else {
                                (StatusCode::OK, payload).into_response()
                            }
                        }
                    }
                }),
            );
        let base_url = spawn_server(app).await;

        // Clean full download.
        let tmp_clean = tempfile::tempdir().expect("tempdir");
        let mut handle = start_download_from_base_url(
            tmp_clean.path().to_path_buf(),
            model,
            Some(10 * 1024 * 1024 * 1024),
            base_url.clone(),
            true,
        )
        .expect("start clean");
        assert_eq!(wait_terminal(&mut handle.progress).await, InstallState::Installed);
        assert!(is_installed(tmp_clean.path(), model));
        assert_eq!(
            std::fs::read(model_dir(tmp_clean.path(), model).join("model.gguf")).expect("read"),
            payload
        );

        // Resume from existing .part file.
        let tmp_resume = tempfile::tempdir().expect("tempdir");
        let dir = model_dir(tmp_resume.path(), model);
        std::fs::create_dir_all(&dir).expect("mkdir");
        std::fs::write(part_path(&dir, "model.gguf"), &payload[..12]).expect("write part");

        let mut handle = start_download_from_base_url(
            tmp_resume.path().to_path_buf(),
            model,
            Some(10 * 1024 * 1024 * 1024),
            base_url,
            true,
        )
        .expect("start resume");
        assert_eq!(wait_terminal(&mut handle.progress).await, InstallState::Installed);
        assert_eq!(seen_range.load(Ordering::SeqCst), 12);
        assert!(is_installed(tmp_resume.path(), model));
        assert!(!part_path(&dir, "model.gguf").exists());
        assert_eq!(std::fs::read(dir.join("model.gguf")).expect("read"), payload);
    }

    #[tokio::test]
    async fn server_returning_200_on_range_restarts_from_zero() {
        let payload = b"full restarted body bytes!".to_vec();
        let sha = leak_str(sha256_hex(&payload));
        let model = leak_model(
            "restart-200",
            vec![CatalogFile {
                name: "model.gguf",
                bytes: payload.len() as u64,
                sha256: sha,
            }],
        );

        let saw_range = Arc::new(AtomicUsize::new(0));
        let app = Router::new().route(
            "/org/repo/resolve/{rev}/{name}",
            get({
                let payload = payload.clone();
                let saw_range = Arc::clone(&saw_range);
                move |headers: HeaderMap| {
                    let payload = payload.clone();
                    let saw_range = Arc::clone(&saw_range);
                    async move {
                        if headers.contains_key(header::RANGE) {
                            saw_range.fetch_add(1, Ordering::SeqCst);
                        }
                        // Ignore Range and return 200 OK with full payload.
                        (StatusCode::OK, payload).into_response()
                    }
                }
            }),
        );
        let base_url = spawn_server(app).await;

        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = model_dir(tmp.path(), model);
        std::fs::create_dir_all(&dir).expect("mkdir");
        // Deliberately write garbage prefix in .part so restart-from-0 is proven by SHA-256.
        std::fs::write(part_path(&dir, "model.gguf"), b"WRONG!").expect("write part");

        let mut handle = start_download_from_base_url(
            tmp.path().to_path_buf(),
            model,
            Some(10 * 1024 * 1024 * 1024),
            base_url,
            true,
        )
        .expect("start");
        assert_eq!(wait_terminal(&mut handle.progress).await, InstallState::Installed);
        assert_eq!(saw_range.load(Ordering::SeqCst), 1);
        assert_eq!(std::fs::read(dir.join("model.gguf")).expect("read"), payload);
    }

    #[tokio::test]
    async fn wrong_content_range_returns_damaged() {
        let payload = b"0123456789abcdef".to_vec();
        let sha = leak_str(sha256_hex(&payload));
        let model = leak_model(
            "bad-range",
            vec![CatalogFile {
                name: "model.gguf",
                bytes: payload.len() as u64,
                sha256: sha,
            }],
        );

        let app = Router::new().route(
            "/org/repo/resolve/{rev}/{name}",
            get(move || {
                let payload = payload.clone();
                async move {
                    let mut resp = Response::new(Body::from(payload[4..].to_vec()));
                    *resp.status_mut() = StatusCode::PARTIAL_CONTENT;
                    // Client requested bytes=4-, server responds starting at 2.
                    resp.headers_mut().insert(
                        header::CONTENT_RANGE,
                        HeaderValue::from_static("bytes 2-15/16"),
                    );
                    resp
                }
            }),
        );
        let base_url = spawn_server(app).await;

        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = model_dir(tmp.path(), model);
        std::fs::create_dir_all(&dir).expect("mkdir");
        std::fs::write(part_path(&dir, "model.gguf"), b"0123").expect("write part");

        let mut handle = start_download_from_base_url(
            tmp.path().to_path_buf(),
            model,
            Some(10 * 1024 * 1024 * 1024),
            base_url,
            true,
        )
        .expect("start");
        assert_eq!(
            wait_terminal(&mut handle.progress).await,
            InstallState::Failed(DownloadError::Damaged)
        );
    }

    #[tokio::test]
    async fn bad_sha256_deletes_part_and_returns_damaged() {
        let payload = b"corrupted payload".to_vec();
        let model = leak_model(
            "bad-sha",
            vec![CatalogFile {
                name: "model.gguf",
                bytes: payload.len() as u64,
                sha256: "deadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeef",
            }],
        );

        let app = Router::new().route(
            "/org/repo/resolve/{rev}/{name}",
            get(move || {
                let payload = payload.clone();
                async move { (StatusCode::OK, payload).into_response() }
            }),
        );
        let base_url = spawn_server(app).await;

        let tmp = tempfile::tempdir().expect("tempdir");
        let mut handle = start_download_from_base_url(
            tmp.path().to_path_buf(),
            model,
            Some(10 * 1024 * 1024 * 1024),
            base_url,
            true,
        )
        .expect("start");
        assert_eq!(
            wait_terminal(&mut handle.progress).await,
            InstallState::Failed(DownloadError::Damaged)
        );
        let dir = model_dir(tmp.path(), model);
        assert!(!part_path(&dir, "model.gguf").exists());
        assert!(!dir.join("model.gguf").exists());
    }

    #[test]
    fn insufficient_free_disk_fails_with_disk_full() {
        let model = leak_model(
            "disk-full",
            vec![CatalogFile {
                name: "model.gguf",
                bytes: 1_000,
                sha256: "0000000000000000000000000000000000000000000000000000000000000000",
            }],
        );

        let tmp = tempfile::tempdir().expect("tempdir");
        let err = match start_download(tmp.path().to_path_buf(), model, Some(DISK_MARGIN_BYTES + 999))
        {
            Ok(_) => panic!("expected DiskFull error"),
            Err(err) => err,
        };
        assert!(matches!(err, StartDownloadError::Failed(DownloadError::DiskFull)));
    }

    #[tokio::test]
    async fn redirect_to_disallowed_host_fails_with_blocked() {
        let model = leak_model(
            "blocked-redirect",
            vec![CatalogFile {
                name: "model.gguf",
                bytes: 10,
                sha256: "0000000000000000000000000000000000000000000000000000000000000000",
            }],
        );

        let app = Router::new().route(
            "/org/repo/resolve/{rev}/{name}",
            get(|| async {
                (
                    StatusCode::FOUND,
                    [(header::LOCATION, "https://evil.example.com/model.gguf")],
                )
                    .into_response()
            }),
        );
        let base_url = spawn_server(app).await;

        let tmp = tempfile::tempdir().expect("tempdir");
        let mut handle = start_download_from_base_url(
            tmp.path().to_path_buf(),
            model,
            Some(10 * 1024 * 1024 * 1024),
            base_url,
            true,
        )
        .expect("start");
        assert_eq!(
            wait_terminal(&mut handle.progress).await,
            InstallState::Failed(DownloadError::Blocked(0))
        );
    }

    #[tokio::test]
    async fn blocked_http_status_maps_to_blocked_with_code() {
        let model = leak_model(
            "blocked-403",
            vec![CatalogFile {
                name: "model.gguf",
                bytes: 10,
                sha256: "0000000000000000000000000000000000000000000000000000000000000000",
            }],
        );

        let app = Router::new().route(
            "/org/repo/resolve/{rev}/{name}",
            get(|| async { StatusCode::FORBIDDEN }),
        );
        let base_url = spawn_server(app).await;

        let tmp = tempfile::tempdir().expect("tempdir");
        let mut handle = start_download_from_base_url(
            tmp.path().to_path_buf(),
            model,
            Some(10 * 1024 * 1024 * 1024),
            base_url,
            true,
        )
        .expect("start");
        assert_eq!(
            wait_terminal(&mut handle.progress).await,
            InstallState::Failed(DownloadError::Blocked(403))
        );
    }

    #[tokio::test]
    async fn multi_shard_download_and_mid_shard_resume() {
        let shard1 = b"first shard contents".to_vec();
        let shard2 = b"second shard contents with more bytes".to_vec();
        let sha1 = leak_str(sha256_hex(&shard1));
        let sha2 = leak_str(sha256_hex(&shard2));
        let model = leak_model(
            "multi-shard",
            vec![
                CatalogFile {
                    name: "m-00001-of-00002.gguf",
                    bytes: shard1.len() as u64,
                    sha256: sha1,
                },
                CatalogFile {
                    name: "m-00002-of-00002.gguf",
                    bytes: shard2.len() as u64,
                    sha256: sha2,
                },
            ],
        );

        #[derive(Clone)]
        struct ShardState {
            shard1: Vec<u8>,
            shard2: Vec<u8>,
            shard1_hits: Arc<AtomicUsize>,
            shard2_hits: Arc<AtomicUsize>,
        }

        let state = ShardState {
            shard1: shard1.clone(),
            shard2: shard2.clone(),
            shard1_hits: Arc::new(AtomicUsize::new(0)),
            shard2_hits: Arc::new(AtomicUsize::new(0)),
        };

        let app = Router::new()
            .route(
                "/org/repo/resolve/{rev}/{name}",
                get(
                    |State(st): State<ShardState>,
                     axum::extract::Path((_rev, name)): axum::extract::Path<(String, String)>,
                     headers: HeaderMap| async move {
                        let (bytes, hits) = if name == "m-00001-of-00002.gguf" {
                            (&st.shard1, &st.shard1_hits)
                        } else {
                            (&st.shard2, &st.shard2_hits)
                        };
                        hits.fetch_add(1, Ordering::SeqCst);

                        if let Some(start) = parse_range_start(&headers) {
                            let mut resp = Response::new(Body::from(bytes[start..].to_vec()));
                            *resp.status_mut() = StatusCode::PARTIAL_CONTENT;
                            let cr = format!("bytes {}-{}/{}", start, bytes.len() - 1, bytes.len());
                            resp.headers_mut().insert(
                                header::CONTENT_RANGE,
                                HeaderValue::from_str(&cr).expect("cr"),
                            );
                            resp
                        } else {
                            (StatusCode::OK, bytes.clone()).into_response()
                        }
                    },
                ),
            )
            .with_state(state.clone());
        let base_url = spawn_server(app).await;

        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = model_dir(tmp.path(), model);
        std::fs::create_dir_all(&dir).expect("mkdir");
        // Shard 1 already complete; shard 2 partially written.
        std::fs::write(dir.join("m-00001-of-00002.gguf"), &shard1).expect("write shard1");
        std::fs::write(part_path(&dir, "m-00002-of-00002.gguf"), &shard2[..10])
            .expect("write shard2 part");

        // Before resume: NOT installed, scan reports Paused.
        assert!(!is_installed(tmp.path(), model));
        let scanned = scan_installed_models(tmp.path(), std::slice::from_ref(model));
        assert_eq!(
            scanned.get("multi-shard"),
            Some(&InstallState::Paused {
                done: shard1.len() as u64 + 10,
                total: (shard1.len() + shard2.len()) as u64,
            })
        );

        let mut handle = start_download_from_base_url(
            tmp.path().to_path_buf(),
            model,
            Some(10 * 1024 * 1024 * 1024),
            base_url,
            true,
        )
        .expect("start resume");
        assert_eq!(wait_terminal(&mut handle.progress).await, InstallState::Installed);
        assert!(is_installed(tmp.path(), model));
        // Shard 1 was skipped without hitting the server again.
        assert_eq!(state.shard1_hits.load(Ordering::SeqCst), 0);
        assert_eq!(state.shard2_hits.load(Ordering::SeqCst), 1);
        assert_eq!(std::fs::read(dir.join("m-00002-of-00002.gguf")).expect("read"), shard2);
    }

    #[tokio::test]
    async fn cancel_preserves_part_file_and_emits_paused() {
        let payload = vec![b'x'; 256 * 1024];
        let sha = leak_str(sha256_hex(&payload));
        let model = leak_model(
            "cancel-pause",
            vec![CatalogFile {
                name: "model.gguf",
                bytes: payload.len() as u64,
                sha256: sha,
            }],
        );

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local_addr");
        let first_chunk = payload[..32 * 1024].to_vec();
        let content_len = payload.len();
        tokio::spawn(async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut req_buf = [0u8; 1024];
            let _ = sock.read(&mut req_buf).await;
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {content_len}\r\nConnection: close\r\n\r\n"
            );
            let _ = sock.write_all(header.as_bytes()).await;
            let _ = sock.write_all(&first_chunk).await;
            let _ = sock.flush().await;
            // Hold connection open until cancelled.
            tokio::time::sleep(Duration::from_secs(10)).await;
        });
        let base_url = format!("http://127.0.0.1:{}", addr.port());

        let tmp = tempfile::tempdir().expect("tempdir");
        let handle = start_download_from_base_url(
            tmp.path().to_path_buf(),
            model,
            Some(10 * 1024 * 1024 * 1024),
            base_url,
            true,
        )
        .expect("start");
        let mut rx = handle.progress.clone();

        // Wait until at least one chunk has been written to .part.
        let part = part_path(&model_dir(tmp.path(), model), "model.gguf");
        for _ in 0..50 {
            if regular_file_len(&part).unwrap_or(0) >= 32 * 1024 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(regular_file_len(&part).unwrap_or(0) >= 32 * 1024);

        handle.cancel();
        let terminal = wait_terminal(&mut rx).await;
        assert!(matches!(terminal, InstallState::Paused { done, .. } if done >= 32 * 1024));
        assert!(part.exists());
    }

    #[tokio::test]
    async fn oversized_part_file_truncates_and_redownloads_cleanly() {
        let payload = b"clean exact payload".to_vec();
        let sha = leak_str(sha256_hex(&payload));
        let model = leak_model(
            "oversized-part",
            vec![CatalogFile {
                name: "model.gguf",
                bytes: payload.len() as u64,
                sha256: sha,
            }],
        );

        let app = Router::new().route(
            "/org/repo/resolve/{rev}/{name}",
            get(move |headers: HeaderMap| {
                let payload = payload.clone();
                async move {
                    // Must NOT send a Range header after truncating oversized .part.
                    assert!(!headers.contains_key(header::RANGE));
                    (StatusCode::OK, payload).into_response()
                }
            }),
        );
        let base_url = spawn_server(app).await;

        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = model_dir(tmp.path(), model);
        std::fs::create_dir_all(&dir).expect("mkdir");
        std::fs::write(part_path(&dir, "model.gguf"), vec![b'z'; 512]).expect("write part");

        let mut handle = start_download_from_base_url(
            tmp.path().to_path_buf(),
            model,
            Some(10 * 1024 * 1024 * 1024),
            base_url,
            true,
        )
        .expect("start");
        assert_eq!(wait_terminal(&mut handle.progress).await, InstallState::Installed);
        assert!(is_installed(tmp.path(), model));
    }

    #[test]
    fn content_range_validation_checks_bounds_and_total() {
        assert!(validate_content_range("bytes 4-15/16", 4, 16));
        assert!(validate_content_range("Bytes 0-9/10", 0, 10));
        assert!(validate_content_range("bytes 4-15/*", 4, 16));
        assert!(!validate_content_range("bytes 2-15/16", 4, 16));
        assert!(!validate_content_range("bytes 4-15/20", 4, 16));
        assert!(!validate_content_range("bytes 4-16/16", 4, 16));
        assert!(!validate_content_range("items 4-15/16", 4, 16));
        assert!(!validate_content_range("malformed", 4, 16));
    }
}
