//! Pure state machine, guarded supervisor, and lease handle for `llama-server`.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use tokio::sync::{Notify, watch};
use tokio::task::JoinHandle;

use super::catalog::{HardwareProfile, ModelId, context_tokens};
use crate::AiError;

const DEFAULT_IDLE_DURATION: Duration = Duration::from_secs(5 * 60);
const DEFAULT_START_TIMEOUT: Duration = Duration::from_secs(120);
const DEFAULT_CONTEXT_TOKENS: u32 = 16_384;
const MAX_BIND_ATTEMPTS: usize = 3;
const STDERR_RING_CAPACITY: usize = 64 * 1024;
const OOM_STDERR_SETTLE_WAIT: Duration = Duration::from_millis(50);

/// Constant 5-line POSIX parent-death guard (Section 3.2).
///
/// The write end of stdin stays open inside Locus. When Locus stops it (or dies for any reason,
/// including `SIGKILL`), EOF on fd 3 causes the guard to send `SIGTERM`, wait 3 seconds, then
/// send `SIGKILL` to `llama-server`.
#[cfg(unix)]
pub(crate) const GUARD_SCRIPT: &str = r#"exec 3<&0
"$@" </dev/null >&2 3<&- & s=$!
echo $s
( read -r _ <&3; kill -TERM $s; sleep 3; kill -KILL $s ) >/dev/null 2>&1 & w=$!
exec 3<&-; wait $s; c=$?; kill $w; exit $c"#;

/// Process-wide shared built-in engine used when an `Orchestrator` is constructed without an
/// explicit `builtin_engine`.
static SHARED_BUILTIN_ENGINE: OnceLock<Arc<BuiltInEngine>> = OnceLock::new();

pub fn shared_builtin_engine() -> Arc<BuiltInEngine> {
    SHARED_BUILTIN_ENGINE
        .get_or_init(|| Arc::new(BuiltInEngine::new()))
        .clone()
}

#[derive(Clone, PartialEq, Eq)]
pub struct RedactedKey(String);

impl RedactedKey {
    pub fn new(key: String) -> Self {
        Self(key)
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for RedactedKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

/// Generate a fresh 256-bit random hex key for `LLAMA_API_KEY`.
fn generate_api_key() -> RedactedKey {
    let mut bytes = [0u8; 32];
    let filled = fill_random_bytes(&mut bytes);
    if !filled {
        let a = uuid::Uuid::new_v4();
        let b = uuid::Uuid::new_v4();
        bytes[..16].copy_from_slice(a.as_bytes());
        bytes[16..].copy_from_slice(b.as_bytes());
    }
    let mut hex = String::with_capacity(64);
    for byte in bytes {
        use fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    RedactedKey::new(hex)
}

#[cfg(unix)]
fn fill_random_bytes(out: &mut [u8]) -> bool {
    use std::io::Read as _;
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(out))
        .is_ok()
}

#[cfg(not(unix))]
fn fill_random_bytes(_out: &mut [u8]) -> bool {
    false
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum EngineFailure {
    OutOfMemory,
    Crashed,
    StartTimeout,
    EngineMissing,
    ModelMissing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineState {
    Unloaded,
    Starting {
        model: ModelId,
    },
    Ready {
        model: ModelId,
        leases: u32,
        idle_since: Option<Instant>,
    },
    Stopping {
        model: ModelId,
        then: Option<ModelId>,
    },
    Failed {
        model: ModelId,
        why: EngineFailure,
    },
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ExitInfo {
    pub code: Option<i32>,
    pub oom: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineEvent {
    Acquire(ModelId),
    Release,
    Listening,
    Exited(ExitInfo),
    ComputeError { oom: bool },
    IdleElapsed,
    UnloadRequested,
    MemoryPressure,
    Shutdown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    Spawn(ModelId),
    Stop,
    ArmIdleTimer,
    CancelIdleTimer,
    NotifyWaiters,
    FailWaiters(EngineFailure),
}

/// Pure state machine reducer for the built-in `llama-server` supervisor.
pub fn step(state: EngineState, event: EngineEvent, now: Instant) -> (EngineState, Vec<Effect>) {
    match state {
        EngineState::Unloaded => match event {
            EngineEvent::Acquire(model) => {
                (EngineState::Starting { model }, vec![Effect::Spawn(model)])
            }
            EngineEvent::Release
            | EngineEvent::Listening
            | EngineEvent::Exited(_)
            | EngineEvent::ComputeError { .. }
            | EngineEvent::IdleElapsed
            | EngineEvent::UnloadRequested
            | EngineEvent::MemoryPressure
            | EngineEvent::Shutdown => (EngineState::Unloaded, Vec::new()),
        },

        EngineState::Starting { model } => match event {
            EngineEvent::Listening => (
                EngineState::Ready {
                    model,
                    leases: 0,
                    idle_since: Some(now),
                },
                vec![Effect::NotifyWaiters, Effect::ArmIdleTimer],
            ),
            EngineEvent::ComputeError { oom: true } => (
                EngineState::Failed {
                    model,
                    why: EngineFailure::OutOfMemory,
                },
                vec![Effect::Stop, Effect::FailWaiters(EngineFailure::OutOfMemory)],
            ),
            EngineEvent::ComputeError { oom: false } => (
                EngineState::Failed {
                    model,
                    why: EngineFailure::Crashed,
                },
                vec![Effect::Stop, Effect::FailWaiters(EngineFailure::Crashed)],
            ),
            EngineEvent::Exited(info) => {
                let why = if info.oom {
                    EngineFailure::OutOfMemory
                } else {
                    EngineFailure::Crashed
                };
                (
                    EngineState::Failed { model, why },
                    vec![Effect::FailWaiters(why)],
                )
            }
            EngineEvent::UnloadRequested | EngineEvent::Shutdown => (
                EngineState::Stopping { model, then: None },
                vec![Effect::Stop, Effect::FailWaiters(EngineFailure::Crashed)],
            ),
            EngineEvent::Acquire(_)
            | EngineEvent::Release
            | EngineEvent::IdleElapsed
            | EngineEvent::MemoryPressure => (EngineState::Starting { model }, Vec::new()),
        },

        EngineState::Ready {
            model,
            leases,
            idle_since,
        } => match event {
            EngineEvent::Acquire(requested) => {
                if requested == model {
                    let next_leases = leases.saturating_add(1);
                    let effects = if idle_since.is_some() {
                        vec![Effect::CancelIdleTimer]
                    } else {
                        Vec::new()
                    };
                    (
                        EngineState::Ready {
                            model,
                            leases: next_leases,
                            idle_since: None,
                        },
                        effects,
                    )
                } else if leases == 0 {
                    (
                        EngineState::Stopping {
                            model,
                            then: Some(requested),
                        },
                        vec![Effect::CancelIdleTimer, Effect::Stop],
                    )
                } else {
                    (
                        EngineState::Ready {
                            model,
                            leases,
                            idle_since,
                        },
                        Vec::new(),
                    )
                }
            }
            EngineEvent::Release => {
                if leases > 1 {
                    (
                        EngineState::Ready {
                            model,
                            leases: leases - 1,
                            idle_since: None,
                        },
                        Vec::new(),
                    )
                } else if leases == 1 {
                    (
                        EngineState::Ready {
                            model,
                            leases: 0,
                            idle_since: Some(now),
                        },
                        vec![Effect::ArmIdleTimer],
                    )
                } else {
                    (
                        EngineState::Ready {
                            model,
                            leases: 0,
                            idle_since,
                        },
                        Vec::new(),
                    )
                }
            }
            EngineEvent::IdleElapsed | EngineEvent::UnloadRequested | EngineEvent::MemoryPressure => {
                if leases == 0 {
                    (
                        EngineState::Stopping { model, then: None },
                        vec![Effect::CancelIdleTimer, Effect::Stop],
                    )
                } else {
                    (
                        EngineState::Ready {
                            model,
                            leases,
                            idle_since,
                        },
                        Vec::new(),
                    )
                }
            }
            EngineEvent::Shutdown => (
                EngineState::Stopping { model, then: None },
                vec![Effect::CancelIdleTimer, Effect::Stop],
            ),
            EngineEvent::ComputeError { oom: true } => (
                EngineState::Failed {
                    model,
                    why: EngineFailure::OutOfMemory,
                },
                vec![
                    Effect::CancelIdleTimer,
                    Effect::Stop,
                    Effect::FailWaiters(EngineFailure::OutOfMemory),
                ],
            ),
            EngineEvent::ComputeError { oom: false } => (
                EngineState::Failed {
                    model,
                    why: EngineFailure::Crashed,
                },
                vec![
                    Effect::CancelIdleTimer,
                    Effect::Stop,
                    Effect::FailWaiters(EngineFailure::Crashed),
                ],
            ),
            EngineEvent::Exited(info) => {
                let why = if info.oom {
                    EngineFailure::OutOfMemory
                } else {
                    EngineFailure::Crashed
                };
                (
                    EngineState::Failed { model, why },
                    vec![Effect::CancelIdleTimer, Effect::FailWaiters(why)],
                )
            }
            EngineEvent::Listening => (
                EngineState::Ready {
                    model,
                    leases,
                    idle_since,
                },
                Vec::new(),
            ),
        },

        EngineState::Stopping { model, then } => match event {
            EngineEvent::Exited(_) => {
                if let Some(next) = then {
                    (EngineState::Starting { model: next }, vec![Effect::Spawn(next)])
                } else {
                    (EngineState::Unloaded, vec![Effect::NotifyWaiters])
                }
            }
            EngineEvent::Acquire(requested) => (
                EngineState::Stopping {
                    model,
                    then: Some(requested),
                },
                Vec::new(),
            ),
            EngineEvent::UnloadRequested | EngineEvent::Shutdown => {
                (EngineState::Stopping { model, then: None }, Vec::new())
            }
            EngineEvent::ComputeError { oom: true } => (
                EngineState::Failed {
                    model,
                    why: EngineFailure::OutOfMemory,
                },
                vec![Effect::FailWaiters(EngineFailure::OutOfMemory)],
            ),
            EngineEvent::Release
            | EngineEvent::Listening
            | EngineEvent::ComputeError { oom: false }
            | EngineEvent::IdleElapsed
            | EngineEvent::MemoryPressure => (EngineState::Stopping { model, then }, Vec::new()),
        },

        EngineState::Failed { model, why } => match event {
            EngineEvent::Acquire(next) => (
                EngineState::Starting { model: next },
                vec![Effect::Spawn(next)],
            ),
            EngineEvent::UnloadRequested | EngineEvent::Shutdown => {
                (EngineState::Unloaded, Vec::new())
            }
            EngineEvent::Release
            | EngineEvent::Listening
            | EngineEvent::Exited(_)
            | EngineEvent::ComputeError { .. }
            | EngineEvent::IdleElapsed
            | EngineEvent::MemoryPressure => (EngineState::Failed { model, why }, Vec::new()),
        },
    }
}

/// Map an `EngineFailure` into a user-facing `AiError`.
pub(crate) fn engine_failure_to_ai_error(model_name: &str, failure: EngineFailure) -> AiError {
    match failure {
        EngineFailure::OutOfMemory => AiError::LocalOutOfMemory {
            model: model_name.to_string(),
        },
        EngineFailure::Crashed => AiError::Process(format!(
            "The built-in engine crashed while running {model_name}."
        )),
        EngineFailure::StartTimeout => {
            AiError::LocalServerUnavailable("The built-in engine timed out while starting.".into())
        }
        EngineFailure::EngineMissing => AiError::LocalServerUnavailable(
            "The built-in engine is missing. Reinstall Locus.".into(),
        ),
        EngineFailure::ModelMissing => AiError::LocalServerUnavailable(format!(
            "Built-in model '{model_name}' is not installed."
        )),
    }
}

fn bundled_helper_for_exe(exe: &Path) -> Option<PathBuf> {
    Some(exe.parent()?.parent()?.join("Helpers").join("llama-server"))
}

#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable_file(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|meta| meta.is_file())
}

/// Locate the bundled (or, in debug builds only, dev/override) `llama-server` executable.
///
/// Lookup order (Section 6):
/// 1. `<current_exe>/../../Helpers/llama-server`
/// 2. Debug builds only: `LOCUS_LLAMA_SERVER`
/// 3. Debug builds only: `<cwd>/build/llama/llama-server` or `<manifest>/../../build/llama/llama-server`
/// 4. `None` (`EngineFailure::EngineMissing`)
pub fn find_llama_server_binary() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe()
        && let Some(candidate) = bundled_helper_for_exe(&exe)
        && is_executable_file(&candidate)
    {
        return Some(candidate);
    }

    #[cfg(debug_assertions)]
    if let Some(raw) = std::env::var_os("LOCUS_LLAMA_SERVER")
        && !raw.is_empty()
    {
        let path = PathBuf::from(raw);
        if is_executable_file(&path) {
            return Some(path);
        }
    }

    #[cfg(debug_assertions)]
    {
        if let Ok(cwd) = std::env::current_dir() {
            let candidate = cwd.join("build").join("llama").join("llama-server");
            if is_executable_file(&candidate) {
                return Some(candidate);
            }
        }
        let manifest_candidate = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("build")
            .join("llama")
            .join("llama-server");
        if is_executable_file(&manifest_candidate) {
            return Some(manifest_candidate);
        }
    }

    None
}

/// Exact `llama-server` launch arguments (Section 3.1).
/// Never passes `--api-key` in argv; the key is supplied via `LLAMA_API_KEY`.
pub fn build_llama_server_args(
    model_path: &Path,
    model_id: ModelId,
    port: u16,
    ctx_tokens: u32,
) -> Vec<OsString> {
    vec![
        OsString::from("-m"),
        model_path.as_os_str().to_os_string(),
        OsString::from("--alias"),
        OsString::from(model_id),
        OsString::from("--host"),
        OsString::from("127.0.0.1"),
        OsString::from("--port"),
        OsString::from(port.to_string()),
        OsString::from("--ctx-size"),
        OsString::from(ctx_tokens.to_string()),
        OsString::from("-np"),
        OsString::from("1"),
        OsString::from("-fa"),
        OsString::from("on"),
        OsString::from("-ctk"),
        OsString::from("q8_0"),
        OsString::from("-ctv"),
        OsString::from("q8_0"),
        OsString::from("-b"),
        OsString::from("512"),
        OsString::from("-ub"),
        OsString::from("512"),
        OsString::from("-ngl"),
        OsString::from("all"),
        OsString::from("--fit"),
        OsString::from("off"),
        OsString::from("--cache-ram"),
        OsString::from("0"),
        OsString::from("--ctx-checkpoints"),
        OsString::from("0"),
        OsString::from("--reasoning"),
        OsString::from("off"),
        OsString::from("--reasoning-budget"),
        OsString::from("0"),
        OsString::from("--offline"),
        OsString::from("--no-ui"),
        OsString::from("--no-slots"),
    ]
}

fn push_ring_bytes(ring: &mut VecDeque<u8>, bytes: &[u8]) {
    if bytes.len() >= STDERR_RING_CAPACITY {
        ring.clear();
        let start = bytes.len() - STDERR_RING_CAPACITY;
        ring.extend(&bytes[start..]);
        return;
    }
    let overflow = (ring.len() + bytes.len()).saturating_sub(STDERR_RING_CAPACITY);
    for _ in 0..overflow {
        ring.pop_front();
    }
    ring.extend(bytes);
}

fn ring_to_string(ring: &VecDeque<u8>) -> String {
    let bytes: Vec<u8> = ring.iter().copied().collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

pub(crate) fn stderr_contains_oom(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("insufficient memory")
        || lower.contains("outofmemory")
        || lower.contains("failed to allocate")
}

fn stderr_contains_bind_error(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("address already in use")
        || lower.contains("failed to bind")
        || lower.contains("could not bind")
        || lower.contains("bind failed")
        || lower.contains("unable to bind")
}

fn stderr_line_is_listening(line: &str, port: u16) -> bool {
    let lower = line.to_ascii_lowercase();
    let Some(pos) = lower.find("listening on") else {
        return false;
    };
    let rest = &lower[pos..];
    let needle = format!(":{port}");
    rest.match_indices(&needle).any(|(idx, _)| {
        let after = &rest[idx + needle.len()..];
        after.chars().next().is_none_or(|c| !c.is_ascii_digit())
    })
}

fn exit_is_oom(code: Option<i32>, stderr: &str, started: bool) -> bool {
    let oom_text = stderr_contains_oom(stderr);
    if !oom_text {
        return false;
    }
    if !started {
        return true;
    }
    matches!(code, Some(134) | Some(137))
}

#[cfg(unix)]
fn exit_status_code(status: std::process::ExitStatus) -> Option<i32> {
    use std::os::unix::process::ExitStatusExt;
    status.code().or_else(|| status.signal().map(|s| 128 + s))
}

#[cfg(not(unix))]
fn exit_status_code(status: std::process::ExitStatus) -> Option<i32> {
    status.code()
}

fn allocate_ephemeral_port() -> io::Result<u16> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    drop(listener);
    Ok(port)
}

#[cfg(target_os = "macos")]
fn read_resident_bytes(pid: u32) -> Option<u64> {
    #[repr(C)]
    struct RUsageInfoV0 {
        ri_uuid: [u8; 16],
        ri_user_time: u64,
        ri_system_time: u64,
        ri_pkg_idle_wkups: u64,
        ri_interrupt_wkups: u64,
        ri_pageins: u64,
        ri_wired_size: u64,
        ri_resident_size: u64,
        ri_phys_footprint: u64,
        ri_proc_start_abstime: u64,
        ri_proc_exit_abstime: u64,
    }

    const RUSAGE_INFO_V0: i32 = 0;

    unsafe extern "C" {
        fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut RUsageInfoV0) -> i32;
    }

    let pid_i32 = i32::try_from(pid).ok()?;
    let mut info = std::mem::MaybeUninit::<RUsageInfoV0>::zeroed();
    // SAFETY: `info` points to a valid zeroed `rusage_info_v0` matching the macOS SDK ABI.
    let rc = unsafe { proc_pid_rusage(pid_i32, RUSAGE_INFO_V0, info.as_mut_ptr()) };
    if rc != 0 {
        return None;
    }
    // SAFETY: `proc_pid_rusage` returned 0, indicating `info` is initialized.
    let info = unsafe { info.assume_init() };
    Some(info.ri_resident_size)
}

#[cfg(not(target_os = "macos"))]
fn read_resident_bytes(_pid: u32) -> Option<u64> {
    None
}

fn truncate_for_error(body: &str, max_chars: usize) -> String {
    body.chars().take(max_chars).collect()
}

/// Lease guaranteeing the engine stays loaded while a request is in flight.
pub struct EngineLease {
    pub model: ModelId,
    pub base_url: String,
    pub api_key: RedactedKey,
    pub context_tokens: u32,
    on_drop: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl Drop for EngineLease {
    fn drop(&mut self) {
        if let Some(cb) = self
            .on_drop
            .get_mut()
            .ok()
            .and_then(Option::take)
            .or_else(|| self.on_drop.lock().ok().and_then(|mut g| g.take()))
        {
            cb();
        }
    }
}

impl EngineLease {
    pub fn new(
        model: ModelId,
        base_url: String,
        api_key: RedactedKey,
        context_tokens: u32,
        on_drop: Option<Box<dyn FnOnce() + Send>>,
    ) -> Self {
        Self {
            model,
            base_url,
            api_key,
            context_tokens,
            on_drop: Mutex::new(on_drop),
        }
    }
}

struct SpawnRequest {
    model: ModelId,
    model_path: PathBuf,
    context_tokens: u32,
}

struct RunningEndpoint {
    base_url: String,
    api_key: RedactedKey,
    context_tokens: u32,
}

struct EngineInner {
    state: EngineState,
    state_tx: watch::Sender<u64>,
    state_rx: watch::Receiver<u64>,
    version: u64,
    spawn_gen: u64,
    proc_gen: u64,
    timer_gen: u64,
    idle_duration: Duration,
    start_timeout: Duration,
    idle_task: Option<JoinHandle<()>>,
    /// Dropping `active_stdin` closes the guard's stdin pipe and cleanly stops `llama-server`.
    /// Never call `child.kill()` or `kill_on_drop(true)`.
    active_stdin: Option<tokio::process::ChildStdin>,
    server_pid: Option<u32>,
    running: Option<RunningEndpoint>,
    pending_spawn: Option<SpawnRequest>,
    stderr_ring: VecDeque<u8>,
    stderr_notify: Arc<Notify>,
    hardware_ctx_tokens: Option<u32>,
    binary_override: Option<PathBuf>,
    models_dir_override: Option<PathBuf>,
}

impl EngineInner {
    fn new() -> Self {
        let (state_tx, state_rx) = watch::channel(0u64);
        Self {
            state: EngineState::Unloaded,
            state_tx,
            state_rx,
            version: 0,
            spawn_gen: 0,
            proc_gen: 0,
            timer_gen: 0,
            idle_duration: DEFAULT_IDLE_DURATION,
            start_timeout: DEFAULT_START_TIMEOUT,
            idle_task: None,
            active_stdin: None,
            server_pid: None,
            running: None,
            pending_spawn: None,
            stderr_ring: VecDeque::with_capacity(STDERR_RING_CAPACITY),
            stderr_notify: Arc::new(Notify::new()),
            hardware_ctx_tokens: None,
            binary_override: None,
            models_dir_override: None,
        }
    }

    fn bump(&mut self) {
        self.version = self.version.wrapping_add(1);
        let _ = self.state_tx.send(self.version);
    }

    fn current_model(&self) -> Option<ModelId> {
        match self.state {
            EngineState::Starting { model }
            | EngineState::Ready { model, .. }
            | EngineState::Stopping { model, .. }
            | EngineState::Failed { model, .. } => Some(model),
            EngineState::Unloaded => None,
        }
    }
}

/// Handle to the supervised built-in `llama-server` process.
#[derive(Clone)]
pub struct BuiltInEngine {
    inner: Arc<Mutex<EngineInner>>,
}

impl fmt::Debug for BuiltInEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        f.debug_struct("BuiltInEngine")
            .field("state", &g.state)
            .field("server_pid", &g.server_pid)
            .finish()
    }
}

impl Default for BuiltInEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl BuiltInEngine {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(EngineInner::new())),
        }
    }

    pub fn state(&self) -> EngineState {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .state
            .clone()
    }

    pub fn server_pid(&self) -> Option<u32> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .server_pid
    }

    pub fn resident_bytes(&self) -> Option<u64> {
        let pid = self.server_pid()?;
        read_resident_bytes(pid)
    }

    /// Configure idle unload timeout in minutes (default 5 min).
    pub fn set_idle_minutes(&self, minutes: u16) {
        let clamped = minutes.max(1);
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.idle_duration = Duration::from_secs(u64::from(clamped) * 60);
    }

    /// Configure hardware profile so the orchestrator passes the matching `--ctx-size`.
    pub fn set_hardware(&self, hw: HardwareProfile) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.hardware_ctx_tokens = Some(context_tokens(&hw));
    }

    pub(crate) fn context_tokens_for_launch(&self) -> u32 {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .hardware_ctx_tokens
            .unwrap_or(DEFAULT_CONTEXT_TOKENS)
    }

    pub(crate) fn models_dir_override(&self) -> Option<PathBuf> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .models_dir_override
            .clone()
    }

    #[cfg(test)]
    pub(crate) fn set_binary_override(&self, path: PathBuf) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.binary_override = Some(path);
    }

    #[cfg(test)]
    pub(crate) fn set_models_dir_override(&self, dir: PathBuf) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.models_dir_override = Some(dir);
    }

    #[cfg(test)]
    pub(crate) fn set_idle_duration(&self, duration: Duration) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.idle_duration = duration;
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub(crate) fn set_start_timeout(&self, duration: Duration) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.start_timeout = duration;
    }

    /// Acquire a lease for `model`, starting (or switching) the supervised `llama-server`
    /// process if necessary.
    pub async fn acquire(
        &self,
        model: ModelId,
        model_path: PathBuf,
        ctx_tokens: u32,
    ) -> Result<EngineLease, EngineFailure> {
        let mut joined_spawn_gen: Option<u64> = None;

        loop {
            let mut rx = {
                let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                let now = Instant::now();
                match g.state.clone() {
                    EngineState::Ready { model: cur, .. } if cur == model => {
                        if let Some(ep) = g.running.as_ref() {
                            let base_url = ep.base_url.clone();
                            let api_key = ep.api_key.clone();
                            let context_tokens = ep.context_tokens;
                            let (next, effects) =
                                step(g.state.clone(), EngineEvent::Acquire(model), now);
                            g.state = next;
                            self.apply_effects(&mut g, effects);
                            g.bump();

                            let engine_clone = self.clone();
                            return Ok(EngineLease::new(
                                model,
                                base_url,
                                api_key,
                                context_tokens,
                                Some(Box::new(move || engine_clone.release_lease())),
                            ));
                        }
                        g.state_rx.clone()
                    }
                    EngineState::Ready { leases: 0, .. } => {
                        g.pending_spawn = Some(SpawnRequest {
                            model,
                            model_path: model_path.clone(),
                            context_tokens: ctx_tokens,
                        });
                        let (next, effects) =
                            step(g.state.clone(), EngineEvent::Acquire(model), now);
                        g.state = next;
                        self.apply_effects(&mut g, effects);
                        g.bump();
                        joined_spawn_gen = None;
                        g.state_rx.clone()
                    }
                    EngineState::Ready { .. } => {
                        // Active lease on a different model; wait until released.
                        g.state_rx.clone()
                    }
                    EngineState::Unloaded => {
                        g.pending_spawn = Some(SpawnRequest {
                            model,
                            model_path: model_path.clone(),
                            context_tokens: ctx_tokens,
                        });
                        let (next, effects) =
                            step(g.state.clone(), EngineEvent::Acquire(model), now);
                        g.state = next;
                        self.apply_effects(&mut g, effects);
                        joined_spawn_gen = Some(g.spawn_gen);
                        g.bump();
                        g.state_rx.clone()
                    }
                    EngineState::Starting { model: starting_model } => {
                        if starting_model == model && joined_spawn_gen.is_none() {
                            joined_spawn_gen = Some(g.spawn_gen);
                        }
                        g.state_rx.clone()
                    }
                    EngineState::Stopping { .. } => {
                        g.pending_spawn = Some(SpawnRequest {
                            model,
                            model_path: model_path.clone(),
                            context_tokens: ctx_tokens,
                        });
                        let (next, effects) =
                            step(g.state.clone(), EngineEvent::Acquire(model), now);
                        g.state = next;
                        self.apply_effects(&mut g, effects);
                        joined_spawn_gen = None;
                        g.bump();
                        g.state_rx.clone()
                    }
                    EngineState::Failed { why, .. } => {
                        if joined_spawn_gen == Some(g.spawn_gen) {
                            return Err(why);
                        }
                        g.pending_spawn = Some(SpawnRequest {
                            model,
                            model_path: model_path.clone(),
                            context_tokens: ctx_tokens,
                        });
                        let (next, effects) =
                            step(g.state.clone(), EngineEvent::Acquire(model), now);
                        g.state = next;
                        self.apply_effects(&mut g, effects);
                        joined_spawn_gen = Some(g.spawn_gen);
                        g.bump();
                        g.state_rx.clone()
                    }
                }
            };

            let seen = *rx.borrow_and_update();
            if rx.wait_for(|v| *v != seen).await.is_err() {
                return Err(EngineFailure::Crashed);
            }
        }
    }

    /// Inspect the stderr ring buffer and HTTP status after a server error.
    ///
    /// On HTTP 500 with OOM patterns (`Insufficient Memory`, `OutOfMemory`, `failed to allocate`),
    /// immediately stops the engine (even if still alive), enters
    /// `EngineState::Failed { why: EngineFailure::OutOfMemory }`, and returns
    /// `AiError::LocalOutOfMemory { model }`.
    pub fn report_compute_error(&self, http_status: u16, body: &str) -> AiError {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let model_id = g.current_model();
        let model_label = model_id
            .and_then(super::catalog::find_model)
            .map(|m| m.name.to_string())
            .or_else(|| model_id.map(str::to_string))
            .unwrap_or_else(|| "built-in model".to_string());

        if http_status == 500 {
            let stderr = ring_to_string(&g.stderr_ring);
            if stderr_contains_oom(&stderr) {
                let (next, effects) = step(
                    g.state.clone(),
                    EngineEvent::ComputeError { oom: true },
                    Instant::now(),
                );
                g.state = next;
                self.apply_effects(&mut g, effects);
                g.bump();
                return AiError::LocalOutOfMemory { model: model_label };
            }
            if body.to_ascii_lowercase().contains("compute error")
                || stderr.to_ascii_lowercase().contains("compute error")
            {
                let (next, effects) = step(
                    g.state.clone(),
                    EngineEvent::ComputeError { oom: false },
                    Instant::now(),
                );
                g.state = next;
                self.apply_effects(&mut g, effects);
                g.bump();
                return AiError::Process(format!(
                    "The built-in engine crashed (HTTP {http_status}): {}",
                    truncate_for_error(body, 300)
                ));
            }
        }

        AiError::Http(format!(
            "Local /v1/chat/completions returned HTTP {http_status}: {}",
            truncate_for_error(body, 300)
        ))
    }

    /// Brief async settle before `report_compute_error` so stderr written right before an HTTP 500
    /// has a chance to land in the 64 KiB ring buffer.
    pub(crate) async fn report_compute_error_settled(&self, http_status: u16, body: &str) -> AiError {
        if http_status == 500 {
            let notify = {
                let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                let already_oom = stderr_contains_oom(&ring_to_string(&g.stderr_ring));
                let alive = g.active_stdin.is_some();
                if !already_oom && alive {
                    Some(g.stderr_notify.clone())
                } else {
                    None
                }
            };
            if let Some(notify) = notify {
                let deadline = tokio::time::Instant::now() + OOM_STDERR_SETTLE_WAIT;
                loop {
                    let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                    if remaining.is_zero() {
                        break;
                    }
                    let notified = notify.notified();
                    {
                        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                        if stderr_contains_oom(&ring_to_string(&g.stderr_ring))
                            || g.active_stdin.is_none()
                        {
                            break;
                        }
                    }
                    let _ = tokio::time::timeout(remaining, notified).await;
                }
            }
        }
        self.report_compute_error(http_status, body)
    }

    /// Request unloading the model when idle (`leases == 0`). Ignored while leased.
    pub fn unload(&self) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let (next, effects) = step(g.state.clone(), EngineEvent::UnloadRequested, Instant::now());
        if next != g.state || !effects.is_empty() {
            g.state = next;
            self.apply_effects(&mut g, effects);
            g.bump();
        }
    }

    /// Notify the supervisor of critical system memory pressure. Ignored while leased.
    pub fn memory_pressure(&self) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let (next, effects) = step(g.state.clone(), EngineEvent::MemoryPressure, Instant::now());
        if next != g.state || !effects.is_empty() {
            g.state = next;
            self.apply_effects(&mut g, effects);
            g.bump();
        }
    }

    /// Shut the engine down cleanly by closing the guard's stdin pipe.
    pub fn shutdown(&self) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let (next, effects) = step(g.state.clone(), EngineEvent::Shutdown, Instant::now());
        g.state = next;
        self.apply_effects(&mut g, effects);
        g.bump();
    }

    fn release_lease(&self) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let (next, effects) = step(g.state.clone(), EngineEvent::Release, Instant::now());
        g.state = next;
        self.apply_effects(&mut g, effects);
        g.bump();
    }

    fn apply_effects(&self, g: &mut EngineInner, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::CancelIdleTimer => {
                    g.timer_gen = g.timer_gen.wrapping_add(1);
                    if let Some(handle) = g.idle_task.take() {
                        handle.abort();
                    }
                }
                Effect::ArmIdleTimer => {
                    g.timer_gen = g.timer_gen.wrapping_add(1);
                    if let Some(handle) = g.idle_task.take() {
                        handle.abort();
                    }
                    let my_gen = g.timer_gen;
                    let delay = g.idle_duration;
                    let engine = self.clone();
                    if let Ok(rt) = tokio::runtime::Handle::try_current() {
                        g.idle_task = Some(rt.spawn(async move {
                            tokio::time::sleep(delay).await;
                            let mut g = engine.inner.lock().unwrap_or_else(|e| e.into_inner());
                            if g.timer_gen != my_gen {
                                return;
                            }
                            g.idle_task = None;
                            let (next, effects) = step(
                                g.state.clone(),
                                EngineEvent::IdleElapsed,
                                Instant::now(),
                            );
                            if next != g.state || !effects.is_empty() {
                                g.state = next;
                                engine.apply_effects(&mut g, effects);
                                g.bump();
                            }
                        }));
                    }
                }
                Effect::Stop => {
                    // Close the write end of the guard's stdin pipe; NEVER call child.kill().
                    let _ = g.active_stdin.take();
                    g.running = None;
                    g.server_pid = None;
                }
                Effect::Spawn(model) => {
                    g.spawn_gen = g.spawn_gen.wrapping_add(1);
                    g.proc_gen = g.proc_gen.wrapping_add(1);
                    let proc_gen = g.proc_gen;
                    let req = g.pending_spawn.take();
                    let binary_override = g.binary_override.clone();
                    let start_timeout = g.start_timeout;
                    g.running = None;
                    g.server_pid = None;
                    g.stderr_ring.clear();

                    let Some(req) = req.filter(|r| r.model == model) else {
                        g.state = EngineState::Failed {
                            model,
                            why: EngineFailure::ModelMissing,
                        };
                        continue;
                    };

                    if let Ok(rt) = tokio::runtime::Handle::try_current() {
                        let engine = self.clone();
                        rt.spawn(async move {
                            engine
                                .supervise_spawn(proc_gen, req, binary_override, start_timeout)
                                .await;
                        });
                    } else {
                        g.state = EngineState::Failed {
                            model,
                            why: EngineFailure::Crashed,
                        };
                    }
                }
                Effect::NotifyWaiters | Effect::FailWaiters(_) => {
                    // Waiters observe state transitions via `state_tx.send(...)` in `g.bump()`.
                }
            }
        }
    }

    fn fail_if_current(&self, proc_gen: u64, model: ModelId, why: EngineFailure) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.proc_gen != proc_gen {
            return;
        }
        let _ = g.active_stdin.take();
        g.running = None;
        g.server_pid = None;
        g.state = EngineState::Failed { model, why };
        self.apply_effects(&mut g, vec![Effect::CancelIdleTimer]);
        g.bump();
    }

    fn record_exit_if_current(&self, proc_gen: u64, info: ExitInfo) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.proc_gen != proc_gen {
            return;
        }
        let _ = g.active_stdin.take();
        g.running = None;
        g.server_pid = None;
        let (next, effects) = step(g.state.clone(), EngineEvent::Exited(info), Instant::now());
        g.state = next;
        self.apply_effects(&mut g, effects);
        g.bump();
    }

    #[cfg(unix)]
    async fn supervise_spawn(
        self,
        proc_gen: u64,
        req: SpawnRequest,
        binary_override: Option<PathBuf>,
        start_timeout: Duration,
    ) {
        use std::process::Stdio;
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
        use tokio::sync::oneshot;

        let binary = match binary_override {
            Some(path) if is_executable_file(&path) => path,
            Some(_) => {
                self.fail_if_current(proc_gen, req.model, EngineFailure::EngineMissing);
                return;
            }
            None => match find_llama_server_binary() {
                Some(path) => path,
                None => {
                    self.fail_if_current(proc_gen, req.model, EngineFailure::EngineMissing);
                    return;
                }
            },
        };

        if !req.model_path.is_file() {
            self.fail_if_current(proc_gen, req.model, EngineFailure::ModelMissing);
            return;
        }

        let start_deadline = tokio::time::Instant::now() + start_timeout;

        for attempt in 0..MAX_BIND_ATTEMPTS {
            {
                let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                if g.proc_gen != proc_gen || !matches!(g.state, EngineState::Starting { .. }) {
                    return;
                }
            }

            let port = match allocate_ephemeral_port() {
                Ok(p) => p,
                Err(_) => {
                    if attempt + 1 < MAX_BIND_ATTEMPTS {
                        continue;
                    }
                    self.fail_if_current(proc_gen, req.model, EngineFailure::Crashed);
                    return;
                }
            };

            let api_key = generate_api_key();
            let args =
                build_llama_server_args(&req.model_path, req.model, port, req.context_tokens);

            {
                let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                if g.proc_gen != proc_gen || !matches!(g.state, EngineState::Starting { .. }) {
                    return;
                }
                g.stderr_ring.clear();
            }

            let mut cmd = tokio::process::Command::new("/bin/sh");
            cmd.arg("-c")
                .arg(GUARD_SCRIPT)
                .arg("locus-llm")
                .arg(&binary)
                .args(&args)
                .env("LLAMA_API_KEY", api_key.expose())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            // NEVER call cmd.kill_on_drop(true)!

            let mut child = match cmd.spawn() {
                Ok(c) => c,
                Err(_) => {
                    self.fail_if_current(proc_gen, req.model, EngineFailure::Crashed);
                    return;
                }
            };

            let stdin = child.stdin.take();
            let stdout = child.stdout.take();
            let stderr = child.stderr.take();

            let still_active = {
                let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                if g.proc_gen == proc_gen && matches!(g.state, EngineState::Starting { .. }) {
                    g.active_stdin = stdin;
                    true
                } else {
                    drop(stdin);
                    false
                }
            };
            if !still_active {
                let _ = child.wait().await;
                return;
            }

            // Read first stdout line as server PID.
            let engine_for_pid = self.clone();
            let pid_task = tokio::spawn(async move {
                if let Some(stdout) = stdout {
                    let mut reader = BufReader::new(stdout);
                    let mut line = String::new();
                    if reader.read_line(&mut line).await.is_ok()
                        && let Ok(pid) = line.trim().parse::<u32>()
                    {
                        let mut g = engine_for_pid.inner.lock().unwrap_or_else(|e| e.into_inner());
                        if g.proc_gen == proc_gen {
                            g.server_pid = Some(pid);
                            g.bump();
                        }
                    }
                    // Drain any remaining stdout so the child never blocks on a full pipe.
                    let mut sink = [0u8; 256];
                    while let Ok(n) = reader.read(&mut sink).await {
                        if n == 0 {
                            break;
                        }
                    }
                }
            });

            // Stream stderr into the 64 KiB ring buffer and watch for our child's listening line.
            let (listening_tx, mut listening_rx) = oneshot::channel::<()>();
            let engine_for_err = self.clone();
            let stderr_task = tokio::spawn(async move {
                let mut listening_tx = Some(listening_tx);
                let mut line_buf = String::new();
                if let Some(mut stderr) = stderr {
                    let mut buf = [0u8; 4096];
                    while let Ok(n) = stderr.read(&mut buf).await {
                        if n == 0 {
                            break;
                        }
                        let chunk = &buf[..n];
                        {
                            let mut g =
                                engine_for_err.inner.lock().unwrap_or_else(|e| e.into_inner());
                            if g.proc_gen == proc_gen {
                                push_ring_bytes(&mut g.stderr_ring, chunk);
                                g.stderr_notify.notify_waiters();
                            }
                        }
                        if listening_tx.is_some() {
                            let text = String::from_utf8_lossy(chunk);
                            for ch in text.chars() {
                                if ch == '\n' || ch == '\r' {
                                    if stderr_line_is_listening(&line_buf, port)
                                        && let Some(tx) = listening_tx.take()
                                    {
                                        let _ = tx.send(());
                                    }
                                    line_buf.clear();
                                } else if line_buf.len() < 4096 {
                                    line_buf.push(ch);
                                }
                            }
                            if !line_buf.is_empty()
                                && stderr_line_is_listening(&line_buf, port)
                                && let Some(tx) = listening_tx.take()
                            {
                                let _ = tx.send(());
                            }
                        }
                    }
                }
            });

            let wait_result = tokio::select! {
                res = &mut listening_rx => {
                    if res.is_ok() {
                        Ok(true)
                    } else {
                        Ok(false)
                    }
                }
                status = child.wait() => {
                    Err(status)
                }
                _ = tokio::time::sleep_until(start_deadline) => {
                    // Timed out starting: close stdin pipe cleanly, then wait for guard to exit.
                    {
                        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                        if g.proc_gen == proc_gen {
                            let _ = g.active_stdin.take();
                        }
                    }
                    let _ = child.wait().await;
                    let _ = stderr_task.await;
                    let _ = pid_task.await;
                    let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                    if g.proc_gen == proc_gen && matches!(g.state, EngineState::Starting { .. }) {
                        g.running = None;
                        g.server_pid = None;
                        g.state = EngineState::Failed {
                            model: req.model,
                            why: EngineFailure::StartTimeout,
                        };
                        self.apply_effects(&mut g, vec![Effect::CancelIdleTimer]);
                        g.bump();
                    }
                    return;
                }
            };

            match wait_result {
                Ok(true) => {
                    let base_url = format!("http://127.0.0.1:{port}");
                    {
                        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                        if g.proc_gen != proc_gen || !matches!(g.state, EngineState::Starting { .. })
                        {
                            // Cancelled/unloaded right as it started listening; make sure stdin is closed.
                            let _ = g.active_stdin.take();
                        } else {
                            g.running = Some(RunningEndpoint {
                                base_url,
                                api_key,
                                context_tokens: req.context_tokens,
                            });
                            let (next, effects) =
                                step(g.state.clone(), EngineEvent::Listening, Instant::now());
                            g.state = next;
                            self.apply_effects(&mut g, effects);
                            g.bump();
                        }
                    }

                    // Monitor the running server until exit.
                    let status = child.wait().await;
                    let _ = stderr_task.await;
                    let _ = pid_task.await;
                    let code = status.ok().and_then(exit_status_code);
                    let stderr_text = {
                        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                        ring_to_string(&g.stderr_ring)
                    };
                    let oom = exit_is_oom(code, &stderr_text, true);
                    self.record_exit_if_current(proc_gen, ExitInfo { code, oom });
                    return;
                }
                Ok(false) => {
                    // stderr closed without printing listening line; await child exit.
                    let status = child.wait().await;
                    let _ = stderr_task.await;
                    let _ = pid_task.await;
                    let code = status.ok().and_then(exit_status_code);
                    let stderr_text = {
                        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                        ring_to_string(&g.stderr_ring)
                    };
                    if stderr_contains_bind_error(&stderr_text) && attempt + 1 < MAX_BIND_ATTEMPTS {
                        continue;
                    }
                    let oom = exit_is_oom(code, &stderr_text, false);
                    self.record_exit_if_current(proc_gen, ExitInfo { code, oom });
                    return;
                }
                Err(status) => {
                    let _ = stderr_task.await;
                    let _ = pid_task.await;
                    let code = status.ok().and_then(exit_status_code);
                    let stderr_text = {
                        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                        ring_to_string(&g.stderr_ring)
                    };
                    if stderr_contains_bind_error(&stderr_text) && attempt + 1 < MAX_BIND_ATTEMPTS {
                        continue;
                    }
                    let oom = exit_is_oom(code, &stderr_text, false);
                    self.record_exit_if_current(proc_gen, ExitInfo { code, oom });
                    return;
                }
            }
        }
    }

    #[cfg(not(unix))]
    async fn supervise_spawn(
        self,
        proc_gen: u64,
        req: SpawnRequest,
        _binary_override: Option<PathBuf>,
        _start_timeout: Duration,
    ) {
        self.fail_if_current(proc_gen, req.model, EngineFailure::EngineMissing);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacted_key_hides_value_in_debug() {
        let key = RedactedKey::new("super-secret-hex-value".into());
        assert_eq!(format!("{key:?}"), "<redacted>");
        assert_eq!(key.expose(), "super-secret-hex-value");
    }

    #[test]
    fn reducer_table_transitions() {
        let now = Instant::now();
        let m1: ModelId = "qwen3.5-4b";
        let m2: ModelId = "qwen3.5-9b";

        // Unloaded -> Acquire -> Starting + Spawn
        let (s, fx) = step(EngineState::Unloaded, EngineEvent::Acquire(m1), now);
        assert_eq!(s, EngineState::Starting { model: m1 });
        assert_eq!(fx, vec![Effect::Spawn(m1)]);

        // Unloaded ignores other events
        for ev in [
            EngineEvent::Release,
            EngineEvent::Listening,
            EngineEvent::Exited(ExitInfo {
                code: Some(0),
                oom: false,
            }),
            EngineEvent::ComputeError { oom: false },
            EngineEvent::IdleElapsed,
            EngineEvent::UnloadRequested,
            EngineEvent::MemoryPressure,
            EngineEvent::Shutdown,
        ] {
            let (s, fx) = step(EngineState::Unloaded, ev, now);
            assert_eq!(s, EngineState::Unloaded);
            assert!(fx.is_empty());
        }

        // Starting -> Listening -> Ready (leases: 0, idle_since: Some(now))
        let (s, fx) = step(
            EngineState::Starting { model: m1 },
            EngineEvent::Listening,
            now,
        );
        assert_eq!(
            s,
            EngineState::Ready {
                model: m1,
                leases: 0,
                idle_since: Some(now),
            }
        );
        assert_eq!(fx, vec![Effect::NotifyWaiters, Effect::ArmIdleTimer]);

        // Ready (idle) -> Acquire same model -> cancels idle timer, leases = 1
        let (s, fx) = step(s, EngineEvent::Acquire(m1), now);
        assert_eq!(
            s,
            EngineState::Ready {
                model: m1,
                leases: 1,
                idle_since: None,
            }
        );
        assert_eq!(fx, vec![Effect::CancelIdleTimer]);

        // Ready (leased) -> UnloadRequested and MemoryPressure are IGNORED
        for ev in [
            EngineEvent::UnloadRequested,
            EngineEvent::MemoryPressure,
            EngineEvent::IdleElapsed,
        ] {
            let (next, fx) = step(s.clone(), ev, now);
            assert_eq!(next, s);
            assert!(fx.is_empty());
        }

        // Ready (leased) -> Acquire second lease -> leases = 2
        let (s, fx) = step(s, EngineEvent::Acquire(m1), now);
        assert_eq!(
            s,
            EngineState::Ready {
                model: m1,
                leases: 2,
                idle_since: None,
            }
        );
        assert!(fx.is_empty());

        // Release -> leases = 1 (still no idle timer)
        let (s, fx) = step(s, EngineEvent::Release, now);
        assert_eq!(
            s,
            EngineState::Ready {
                model: m1,
                leases: 1,
                idle_since: None,
            }
        );
        assert!(fx.is_empty());

        // Release -> leases = 0, arms idle timer
        let (s, fx) = step(s, EngineEvent::Release, now);
        assert_eq!(
            s,
            EngineState::Ready {
                model: m1,
                leases: 0,
                idle_since: Some(now),
            }
        );
        assert_eq!(fx, vec![Effect::ArmIdleTimer]);

        // Acquire different model while idle -> Stopping { then: Some(m2) }
        let (s, fx) = step(s, EngineEvent::Acquire(m2), now);
        assert_eq!(
            s,
            EngineState::Stopping {
                model: m1,
                then: Some(m2),
            }
        );
        assert_eq!(fx, vec![Effect::CancelIdleTimer, Effect::Stop]);

        // Stopping { then: Some(m2) } -> Exited -> Starting { m2 } + Spawn(m2)
        let (s, fx) = step(
            s,
            EngineEvent::Exited(ExitInfo {
                code: Some(0),
                oom: false,
            }),
            now,
        );
        assert_eq!(s, EngineState::Starting { model: m2 });
        assert_eq!(fx, vec![Effect::Spawn(m2)]);

        // IdleElapsed while Ready(leases: 0) -> Stopping { then: None }
        let (s, fx) = step(
            EngineState::Ready {
                model: m1,
                leases: 0,
                idle_since: Some(now),
            },
            EngineEvent::IdleElapsed,
            now,
        );
        assert_eq!(
            s,
            EngineState::Stopping {
                model: m1,
                then: None,
            }
        );
        assert_eq!(fx, vec![Effect::CancelIdleTimer, Effect::Stop]);

        // Stopping { then: None } -> Exited -> Unloaded
        let (s, fx) = step(
            s,
            EngineEvent::Exited(ExitInfo {
                code: Some(0),
                oom: false,
            }),
            now,
        );
        assert_eq!(s, EngineState::Unloaded);
        assert_eq!(fx, vec![Effect::NotifyWaiters]);

        // ComputeError { oom: true } while leased -> immediately stops & enters Failed(OutOfMemory)
        let (s, fx) = step(
            EngineState::Ready {
                model: m1,
                leases: 1,
                idle_since: None,
            },
            EngineEvent::ComputeError { oom: true },
            now,
        );
        assert_eq!(
            s,
            EngineState::Failed {
                model: m1,
                why: EngineFailure::OutOfMemory,
            }
        );
        assert_eq!(
            fx,
            vec![
                Effect::CancelIdleTimer,
                Effect::Stop,
                Effect::FailWaiters(EngineFailure::OutOfMemory),
            ]
        );

        // Resulting Exited does not overwrite Failed(OutOfMemory)
        let (s2, fx) = step(
            s.clone(),
            EngineEvent::Exited(ExitInfo {
                code: Some(143),
                oom: false,
            }),
            now,
        );
        assert_eq!(s2, s);
        assert!(fx.is_empty());

        // Shutdown while leased still stops cleanly
        let (s, fx) = step(
            EngineState::Ready {
                model: m1,
                leases: 1,
                idle_since: None,
            },
            EngineEvent::Shutdown,
            now,
        );
        assert_eq!(
            s,
            EngineState::Stopping {
                model: m1,
                then: None,
            }
        );
        assert_eq!(fx, vec![Effect::CancelIdleTimer, Effect::Stop]);

        // Non-OOM exit -> Failed(Crashed)
        let (s, fx) = step(
            EngineState::Ready {
                model: m1,
                leases: 1,
                idle_since: None,
            },
            EngineEvent::Exited(ExitInfo {
                code: Some(134),
                oom: false,
            }),
            now,
        );
        assert_eq!(
            s,
            EngineState::Failed {
                model: m1,
                why: EngineFailure::Crashed,
            }
        );
        assert_eq!(
            fx,
            vec![
                Effect::CancelIdleTimer,
                Effect::FailWaiters(EngineFailure::Crashed),
            ]
        );
    }

    #[test]
    fn launch_args_match_section_3_1_and_omit_api_key() {
        let args = build_llama_server_args(
            Path::new("/models/qwen.gguf"),
            "qwen3.5-4b",
            12345,
            32_768,
        );
        let strs: Vec<&str> = args.iter().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(
            strs,
            vec![
                "-m",
                "/models/qwen.gguf",
                "--alias",
                "qwen3.5-4b",
                "--host",
                "127.0.0.1",
                "--port",
                "12345",
                "--ctx-size",
                "32768",
                "-np",
                "1",
                "-fa",
                "on",
                "-ctk",
                "q8_0",
                "-ctv",
                "q8_0",
                "-b",
                "512",
                "-ub",
                "512",
                "-ngl",
                "all",
                "--fit",
                "off",
                "--cache-ram",
                "0",
                "--ctx-checkpoints",
                "0",
                "--reasoning",
                "off",
                "--reasoning-budget",
                "0",
                "--offline",
                "--no-ui",
                "--no-slots",
            ]
        );
        assert!(!strs.iter().any(|a| a.contains("api-key")));
    }

    #[test]
    fn listening_and_oom_matchers_work() {
        assert!(stderr_line_is_listening(
            "main: server is listening on http://127.0.0.1:8080 - starting the main loop",
            8080
        ));
        assert!(stderr_line_is_listening(
            "LISTENING ON http://127.0.0.1:9123",
            9123
        ));
        assert!(!stderr_line_is_listening(
            "listening on http://127.0.0.1:8080",
            808
        ));
        assert!(!stderr_line_is_listening("starting server on :8080", 8080));

        assert!(stderr_contains_oom("ggml_metal_buffer: failed to allocate 16384 bytes"));
        assert!(stderr_contains_oom("MTLCommandBuffer: Insufficient Memory"));
        assert!(stderr_contains_oom("OutOfMemory while allocating KV cache"));
        assert!(!stderr_contains_oom("Compute error."));

        assert!(exit_is_oom(Some(134), "Insufficient Memory", true));
        assert!(exit_is_oom(Some(137), "failed to allocate", true));
        assert!(exit_is_oom(Some(1), "OutOfMemory", false));
        assert!(!exit_is_oom(Some(134), "Compute error.", true));
        assert!(!exit_is_oom(Some(0), "Insufficient Memory", true));
    }

    #[cfg(unix)]
    fn write_executable(dir: &Path, name: &str, script: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        std::fs::write(&path, script).unwrap();
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&path, perms).unwrap();
        path
    }

    #[cfg(unix)]
    fn process_alive(pid: u32) -> bool {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    #[cfg(unix)]
    async fn wait_until<F>(timeout: Duration, mut pred: F) -> bool
    where
        F: FnMut() -> bool,
    {
        let deadline = tokio::time::Instant::now() + timeout;
        while tokio::time::Instant::now() < deadline {
            if pred() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        pred()
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn fake_server_env_key_idle_unload_and_no_api_key_in_argv() {
        let dir = tempfile::tempdir().unwrap();
        let model_path = dir.path().join("fake.gguf");
        std::fs::write(&model_path, b"gguf").unwrap();
        let argv_file = dir.path().join("argv.txt");
        let key_file = dir.path().join("key.txt");

        let fake_server = write_executable(
            dir.path(),
            "llama-server",
            &format!(
                r#"#!/bin/sh
printf '%s\n' "$@" > '{}'
printf '%s' "$LLAMA_API_KEY" > '{}'
port=""
prev=""
for a in "$@"; do
  if [ "$prev" = "--port" ]; then port="$a"; fi
  prev="$a"
done
echo "server is listening on http://127.0.0.1:$port" >&2
exec sleep 30
"#,
                argv_file.display(),
                key_file.display(),
            ),
        );

        let engine = BuiltInEngine::new();
        engine.set_binary_override(fake_server);
        engine.set_idle_duration(Duration::from_millis(120));

        let lease = engine
            .acquire("qwen3.5-4b", model_path, 16_384)
            .await
            .expect("acquire fake server");
        let pid = engine.server_pid().expect("server pid recorded");
        assert!(process_alive(pid));
        assert!(lease.base_url.starts_with("http://127.0.0.1:"));

        let argv = std::fs::read_to_string(&argv_file).unwrap();
        let env_key = std::fs::read_to_string(&key_file).unwrap();
        assert_eq!(env_key.len(), 64, "256-bit hex key expected");
        assert_eq!(env_key, lease.api_key.expose());
        assert!(!argv.contains(&env_key), "API key must never appear in argv");
        assert!(!argv.contains("api-key"), "--api-key flag must never appear in argv");

        // Drop lease and verify idle timer unloads cleanly.
        drop(lease);
        assert!(
            wait_until(Duration::from_secs(5), || {
                matches!(engine.state(), EngineState::Unloaded) && !process_alive(pid)
            })
            .await,
            "expected engine to unload on idle and stop child process"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn fake_server_oom_by_http_500_stops_alive_process() {
        let dir = tempfile::tempdir().unwrap();
        let model_path = dir.path().join("fake.gguf");
        std::fs::write(&model_path, b"gguf").unwrap();

        let fake_server = write_executable(
            dir.path(),
            "llama-server",
            r#"#!/bin/sh
port=""
prev=""
for a in "$@"; do
  if [ "$prev" = "--port" ]; then port="$a"; fi
  prev="$a"
done
echo "ggml_metal: Insufficient Memory while encoding graph" >&2
echo "server is listening on http://127.0.0.1:$port" >&2
exec sleep 30
"#,
        );

        let engine = BuiltInEngine::new();
        engine.set_binary_override(fake_server);
        let lease = engine
            .acquire("qwen3.5-4b", model_path, 16_384)
            .await
            .expect("acquire");
        let pid = engine.server_pid().unwrap();
        assert!(process_alive(pid));

        let err = engine
            .report_compute_error_settled(500, r#"{"error":"Compute error."}"#)
            .await;
        assert!(
            matches!(err, AiError::LocalOutOfMemory { ref model } if model == "Qwen3.5 4B"),
            "expected LocalOutOfMemory, got {err:?}"
        );
        assert!(matches!(
            engine.state(),
            EngineState::Failed {
                why: EngineFailure::OutOfMemory,
                ..
            }
        ));
        assert!(
            wait_until(Duration::from_secs(5), || !process_alive(pid)).await,
            "OOM must immediately stop even an alive server"
        );
        drop(lease);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn fake_server_oom_by_exit_134_is_classified_as_oom() {
        let dir = tempfile::tempdir().unwrap();
        let model_path = dir.path().join("fake.gguf");
        std::fs::write(&model_path, b"gguf").unwrap();

        let fake_server = write_executable(
            dir.path(),
            "llama-server",
            r#"#!/bin/sh
port=""
prev=""
for a in "$@"; do
  if [ "$prev" = "--port" ]; then port="$a"; fi
  prev="$a"
done
echo "server is listening on http://127.0.0.1:$port" >&2
sleep 0.15
echo "failed to allocate Metal buffer" >&2
exit 134
"#,
        );

        let engine = BuiltInEngine::new();
        engine.set_binary_override(fake_server);
        let _lease = engine
            .acquire("qwen3.5-4b", model_path, 16_384)
            .await
            .expect("acquire");

        assert!(
            wait_until(Duration::from_secs(5), || {
                matches!(
                    engine.state(),
                    EngineState::Failed {
                        why: EngineFailure::OutOfMemory,
                        ..
                    }
                )
            })
            .await,
            "exit 134 with OOM stderr must be classified as OutOfMemory, got {:?}",
            engine.state()
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn parent_sigkill_leaves_zero_orphan_server() {
        let dir = tempfile::tempdir().unwrap();
        let server_pid_file = dir.path().join("server.pid");
        let ready_file = dir.path().join("ready");
        let fifo_path = dir.path().join("guard.fifo");

        let mkfifo_ok = std::process::Command::new("mkfifo")
            .arg(&fifo_path)
            .status()
            .expect("mkfifo")
            .success();
        assert!(mkfifo_ok, "mkfifo failed");

        let fake_server = write_executable(
            dir.path(),
            "llama-server",
            &format!(
                r#"#!/bin/sh
echo "$$" > '{}'
exec sleep 60
"#,
                server_pid_file.display()
            ),
        );

        // Parent holds fd 3 open to the guard FIFO; `sleep` closes fd 3 so killing ONLY the
        // parent with SIGKILL immediately closes the FIFO write end and triggers guard EOF.
        let parent_script = write_executable(
            dir.path(),
            "parent.sh",
            &format!(
                r#"#!/bin/sh
/bin/sh -c "$1" locus-llm "$2" <"$3" >/dev/null 2>&1 &
exec 3>"$3"
touch '{}'
sleep 60 3>&-
"#,
                ready_file.display()
            ),
        );

        let mut parent = std::process::Command::new(&parent_script)
            .arg(GUARD_SCRIPT)
            .arg(&fake_server)
            .arg(&fifo_path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn parent");

        assert!(
            wait_until(Duration::from_secs(5), || {
                ready_file.exists() && server_pid_file.exists()
            })
            .await,
            "fake server never started"
        );
        let server_pid: u32 = std::fs::read_to_string(&server_pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(process_alive(server_pid));

        // Kill the parent process directly with SIGKILL (no graceful shutdown!).
        let _ = std::process::Command::new("kill")
            .args(["-9", &parent.id().to_string()])
            .status();
        let _ = parent.wait();

        // The guard sees EOF on stdin and terminates the child server cleanly.
        assert!(
            wait_until(Duration::from_secs(5), || !process_alive(server_pid)).await,
            "orphan server pid {server_pid} survived parent SIGKILL"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn fake_server_model_switch_while_idle_stops_old_before_starting_new() {
        let dir = tempfile::tempdir().unwrap();
        let model_path = dir.path().join("fake.gguf");
        std::fs::write(&model_path, b"gguf").unwrap();
        let log_file = dir.path().join("lifecycle.log");

        let fake_server = write_executable(
            dir.path(),
            "llama-server",
            &format!(
                r#"#!/bin/sh
port=""
alias=""
prev=""
for a in "$@"; do
  if [ "$prev" = "--port" ]; then port="$a"; fi
  if [ "$prev" = "--alias" ]; then alias="$a"; fi
  prev="$a"
done
echo "start:$alias" >> '{}'
trap 'echo "stop:$alias" >> '\''{}'\''; exit 0' TERM
echo "server is listening on http://127.0.0.1:$port" >&2
while true; do sleep 1; done
"#,
                log_file.display(),
                log_file.display()
            ),
        );

        let engine = BuiltInEngine::new();
        engine.set_binary_override(fake_server);

        let lease1 = engine
            .acquire("qwen3.5-4b", model_path.clone(), 16_384)
            .await
            .unwrap();
        let pid1 = engine.server_pid().unwrap();
        drop(lease1);

        let lease2 = engine
            .acquire("qwen3.5-9b", model_path, 32_768)
            .await
            .unwrap();
        assert_eq!(lease2.model, "qwen3.5-9b");
        assert!(
            wait_until(Duration::from_secs(5), || !process_alive(pid1)).await,
            "old server should be stopped when switching models"
        );
        drop(lease2);
        engine.shutdown();

        let log = std::fs::read_to_string(&log_file).unwrap();
        let lines: Vec<&str> = log.lines().collect();
        let pos_start_1 = lines.iter().position(|l| *l == "start:qwen3.5-4b").unwrap();
        let pos_stop_1 = lines.iter().position(|l| *l == "stop:qwen3.5-4b").unwrap();
        let pos_start_2 = lines.iter().position(|l| *l == "start:qwen3.5-9b").unwrap();
        assert!(pos_start_1 < pos_stop_1 && pos_stop_1 < pos_start_2, "unexpected order: {lines:?}");
    }
}
