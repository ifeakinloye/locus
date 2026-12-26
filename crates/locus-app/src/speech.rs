//! Voice dictation with the speech recognition built into macOS. No model ships with Locus: a
//! small Swift helper is compiled on first use, as `locus-pdf` does for OCR.

use std::io::{BufRead, BufReader, Read};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::str::Chars;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;
use std::time::Duration;

use gpui::{Context, EntityInputHandler as _, Subscription, Window};
use tokio::sync::mpsc::unbounded_channel;

use crate::app::LocusApp;
use crate::cli::RightTab;
use crate::modals::ActiveModal;

/// How long a stopped helper may take to send its final transcript before it is killed.
const STOP_GRACE: Duration = Duration::from_secs(4);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DictationEvent {
    /// The microphone is live.
    Ready,
    /// The whole transcript of this session so far. It replaces the previous one.
    Partial(String),
    /// The whole transcript, once, at the end.
    Final(String),
    Error(String),
    /// The helper has exited and the microphone is released. Always the last event.
    Stopped,
}

/// Whether [`DictationSession::start`] can work on this machine.
pub fn is_dictation_supported() -> bool {
    // Asked on every frame, and finding out starts a process.
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    *SUPPORTED.get_or_init(helper::is_supported)
}

/// Phase of the voice dictation lifecycle in the chat composer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DictationPhase {
    #[default]
    Idle,
    Starting,
    Listening,
    Stopping,
}

/// UI-owned state for an active or starting voice dictation session in the chat composer.
#[derive(Default)]
pub struct DictationUi {
    /// Kept after a stop until the helper has sent its last words.
    pub session: Option<DictationSession>,
    pub phase: DictationPhase,
    /// What was in the composer when listening began. The transcript follows it.
    pub prefix: String,
    /// Which capture the composer is listening to. Events from any other are dropped.
    pub serial: u64,
    /// The composer's text as dictation last left it, to tell when the reviewer edits it.
    written: String,
    /// The paper being dictated about.
    paper_id: String,
    /// Stops the microphone when the composer goes out of view.
    watch: Option<Subscription>,
}

/// The transcript after what was already typed, one space apart.
fn joined(prefix: &str, heard: &str) -> String {
    let heard = heard.trim().replace(['\r', '\n'], " ");
    let apart = prefix.is_empty() || heard.is_empty() || prefix.ends_with(char::is_whitespace);
    let space = if apart { "" } else { " " };
    format!("{prefix}{space}{heard}")
}

impl LocusApp {
    /// The microphone button: start listening, or stop and keep what was heard.
    pub fn toggle_dictation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(
            self.dictation.phase,
            DictationPhase::Starting | DictationPhase::Listening
        ) {
            self.stop_dictation(cx);
            return;
        }
        let Some(paper_id) = self.current().map(|e| e.paper.id.clone()) else {
            return;
        };
        let typed = self.chat_input.read(cx).value().to_string();
        let watch = cx.observe_self(|this, cx| this.stop_unseen_dictation(cx));
        let dictation = &mut self.dictation;
        dictation.serial += 1;
        let serial = dictation.serial;
        // An earlier capture may still be finishing. Its words are already in the composer.
        dictation.session = None;
        dictation.phase = DictationPhase::Starting;
        dictation.written.clone_from(&typed);
        dictation.prefix = typed;
        dictation.paper_id = paper_id;
        dictation.watch = Some(watch);
        cx.notify();

        // The first start compiles the helper, which takes seconds.
        let start = cx
            .background_executor()
            .spawn(async { DictationSession::start() });
        cx.spawn_in(window, async move |this, cx| {
            let (session, receiver) = match start.await {
                Ok(started) => started,
                Err(message) => {
                    let _ = this.update_in(cx, |this, window, cx| {
                        let failed = DictationEvent::Error(message);
                        this.on_dictation_event(serial, failed, window, cx);
                    });
                    return;
                }
            };
            // The receiver blocks, so a thread of its own hands the events over.
            let (send, mut events) = unbounded_channel();
            thread::spawn(move || {
                for event in receiver {
                    if send.send(event).is_err() {
                        break;
                    }
                }
            });
            // A capture given up while it was starting is dropped here, which ends it.
            let kept = this.update(cx, |this, _| {
                if this.dictation.serial == serial {
                    this.dictation.session = Some(session);
                }
            });
            if kept.is_err() {
                return;
            }
            while let Some(event) = events.recv().await {
                let heard = this.update_in(cx, |this, window, cx| {
                    this.on_dictation_event(serial, event, window, cx);
                });
                if heard.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Stop listening. The final transcript still reaches the composer while `Stopping`
    /// remains active until [`DictationEvent::Stopped`] arrives.
    fn stop_dictation(&mut self, cx: &mut Context<Self>) {
        let dictation = &mut self.dictation;
        match &mut dictation.session {
            Some(session) => {
                session.stop();
                dictation.phase = DictationPhase::Stopping;
            }
            // Still starting before the helper process exists, so no `Stopped` event will arrive.
            None => {
                dictation.serial += 1;
                dictation.phase = DictationPhase::Idle;
            }
        }
        dictation.watch = None;
        cx.notify();
    }

    /// Stop listening and leave the composer alone from now on, as after sending.
    pub fn discard_dictation(&mut self, cx: &mut Context<Self>) {
        self.stop_dictation(cx);
        self.dictation.serial += 1;
        self.dictation.session = None;
        self.dictation.phase = DictationPhase::Idle;
        cx.notify();
    }

    /// The microphone never stays on where its button can't be seen.
    fn stop_unseen_dictation(&mut self, cx: &mut Context<Self>) {
        let on_screen = self.right_tab == RightTab::Chat
            && !self.right_sidebar_hidden
            && matches!(self.modal, ActiveModal::None)
            && self
                .current()
                .is_some_and(|e| e.paper.id == self.dictation.paper_id);
        if !on_screen
            && matches!(
                self.dictation.phase,
                DictationPhase::Starting | DictationPhase::Listening
            )
        {
            self.stop_dictation(cx);
        }
    }

    fn on_dictation_event(
        &mut self,
        serial: u64,
        event: DictationEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if serial != self.dictation.serial {
            return;
        }
        match event {
            DictationEvent::Ready => {
                if self.dictation.phase != DictationPhase::Starting {
                    return;
                }
                self.dictation.phase = DictationPhase::Listening;
                // More may have been typed while it was starting.
                let typed = self.chat_input.read(cx).value().to_string();
                self.dictation.written.clone_from(&typed);
                self.dictation.prefix = typed;
                self.chat_input
                    .update(cx, |input, cx| input.focus(window, cx));
            }
            DictationEvent::Partial(heard) | DictationEvent::Final(heard) => {
                // The reviewer's own edit wins over the transcript.
                if self.chat_input.read(cx).value() != self.dictation.written {
                    self.discard_dictation(cx);
                    return;
                }
                let next = joined(&self.dictation.prefix, &heard);
                if next != self.dictation.written {
                    self.dictation.written = self.chat_input.update(cx, |input, cx| {
                        // The input handler's replace leaves the view following the caret to the
                        // newest word. `set_value` and selecting first both hold it at the start.
                        let all = 0..input.value().encode_utf16().count();
                        input.replace_text_in_range(Some(all), &next, window, cx);
                        input.value().to_string()
                    });
                }
            }
            DictationEvent::Error(message) => {
                self.discard_dictation(cx);
                self.notice(message, cx);
            }
            DictationEvent::Stopped => {
                let dictation = &mut self.dictation;
                dictation.session = None;
                dictation.phase = DictationPhase::Idle;
                dictation.watch = None;
            }
        }
        cx.notify();
    }
}

/// A running microphone capture. Dropping it ends the capture at once.
pub struct DictationSession {
    child: Arc<Mutex<Child>>,
    /// Closing this asks the helper to stop.
    stdin: Option<ChildStdin>,
    stop_requested: Arc<AtomicBool>,
}

impl DictationSession {
    /// Starts listening. The first call compiles the helper, which takes several seconds, so
    /// call this off the UI thread. Permission problems arrive as [`DictationEvent::Error`].
    pub fn start() -> Result<(Self, Receiver<DictationEvent>), String> {
        Self::launch(Command::new(helper::ensure_binary()?))
    }

    fn launch(mut command: Command) -> Result<(Self, Receiver<DictationEvent>), String> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("failed to start dictation: {e}"))?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().expect("stdout is piped");
        let mut stderr = child.stderr.take().expect("stderr is piped");

        let (events, receiver) = mpsc::channel();
        let child = Arc::new(Mutex::new(child));
        let stop_requested = Arc::new(AtomicBool::new(false));
        let session = Self {
            child: Arc::clone(&child),
            stdin,
            stop_requested: Arc::clone(&stop_requested),
        };

        thread::spawn(move || {
            let log = thread::spawn(move || {
                let mut bytes = Vec::new();
                let _ = stderr.read_to_end(&mut bytes);
                String::from_utf8_lossy(&bytes).into_owned()
            });
            let mut reported_error = false;
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Some(event) = parse_dictation_line(&line) {
                    reported_error |= matches!(event, DictationEvent::Error(_));
                    let _ = events.send(event);
                }
            }
            let status = wait(&child);
            let log = log.join().unwrap_or_default();
            if let Some(status) = status.filter(|s| !s.success())
                && !reported_error
                && !stop_requested.load(Ordering::SeqCst)
            {
                let detail = log.trim().lines().last().unwrap_or("");
                let _ = events.send(DictationEvent::Error(format!(
                    "Dictation stopped unexpectedly ({status}). Check Microphone and Speech \
                     Recognition access in System Settings. {detail}"
                )));
            }
            let _ = events.send(DictationEvent::Stopped);
        });

        Ok((session, receiver))
    }

    /// Stops listening without blocking. [`DictationEvent::Final`] and then
    /// [`DictationEvent::Stopped`] follow on the receiver.
    pub fn stop(&mut self) {
        let Some(stdin) = self.stdin.take() else {
            return;
        };
        self.stop_requested.store(true, Ordering::SeqCst);
        drop(stdin);
        let child = Arc::clone(&self.child);
        thread::spawn(move || {
            thread::sleep(STOP_GRACE);
            // Does nothing if the helper has already exited.
            let _ = lock(&child).kill();
        });
    }
}

impl Drop for DictationSession {
    fn drop(&mut self) {
        // After `stop`, leave the helper to send its final transcript.
        if self.stdin.is_some() {
            self.stop_requested.store(true, Ordering::SeqCst);
            let _ = lock(&self.child).kill();
        }
    }
}

fn lock(child: &Mutex<Child>) -> MutexGuard<'_, Child> {
    child.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Polls, so that the lock stays free for a kill in the meantime.
fn wait(child: &Mutex<Child>) -> Option<ExitStatus> {
    loop {
        let status = lock(child).try_wait();
        match status {
            Ok(Some(status)) => return Some(status),
            Ok(None) => thread::sleep(Duration::from_millis(20)),
            Err(_) => return None,
        }
    }
}

/// One line of helper output. `None` for anything else.
fn parse_dictation_line(line: &str) -> Option<DictationEvent> {
    let fields = string_fields(line)?;
    let field = |name: &str| {
        fields
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
    };
    match field("type")?.as_str() {
        "ready" => Some(DictationEvent::Ready),
        "partial" => field("text").map(DictationEvent::Partial),
        "final" => field("text").map(DictationEvent::Final),
        "error" => field("message").map(DictationEvent::Error),
        _ => None,
    }
}

/// A flat JSON object whose values are all strings, which is all the helper writes.
fn string_fields(line: &str) -> Option<Vec<(String, String)>> {
    let mut chars = line.trim().strip_prefix('{')?.chars();
    let mut fields = Vec::new();
    loop {
        expect(&mut chars, '"')?;
        let key = string_body(&mut chars)?;
        expect(&mut chars, ':')?;
        expect(&mut chars, '"')?;
        fields.push((key, string_body(&mut chars)?));
        match next_token(&mut chars)? {
            ',' => {}
            '}' => return chars.next().is_none().then_some(fields),
            _ => return None,
        }
    }
}

fn next_token(chars: &mut Chars) -> Option<char> {
    chars.find(|c| !c.is_ascii_whitespace())
}

fn expect(chars: &mut Chars, wanted: char) -> Option<()> {
    (next_token(chars)? == wanted).then_some(())
}

/// The rest of a JSON string after its opening quote. Collects UTF-16 so that escaped
/// surrogate pairs join up.
fn string_body(chars: &mut Chars) -> Option<String> {
    let mut units = Vec::new();
    loop {
        let c = match chars.next()? {
            '"' => return String::from_utf16(&units).ok(),
            '\\' => match chars.next()? {
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                'b' => '\u{8}',
                'f' => '\u{c}',
                c @ ('"' | '\\' | '/') => c,
                'u' => {
                    let hex: String = chars.by_ref().take(4).collect();
                    if hex.len() != 4 {
                        return None;
                    }
                    units.push(u16::from_str_radix(&hex, 16).ok()?);
                    continue;
                }
                _ => return None,
            },
            c => c,
        };
        units.extend_from_slice(c.encode_utf16(&mut [0; 2]));
    }
}

#[cfg(not(target_os = "macos"))]
mod helper {
    use std::path::PathBuf;

    pub(super) fn is_supported() -> bool {
        false
    }

    pub(super) fn ensure_binary() -> Result<PathBuf, String> {
        Err("Dictation is only available on macOS".into())
    }
}

#[cfg(target_os = "macos")]
mod helper {
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::sync::{Mutex, PoisonError};

    static COMPILE_LOCK: Mutex<()> = Mutex::new(());

    /// Bump the version whenever the Swift source or the plist changes, or the old binary is
    /// reused.
    const BINARY_NAME: &str = "locus-speech-dictation-v1";
    const BUNDLED_HELPER_NAME: &str = "locus-speech";

    /// Embedded in the binary. macOS shows these when it asks for access.
    const INFO_PLIST: &str = include_str!("../../../scripts/helpers/locus-speech-Info.plist");

    const SWIFT_SOURCE: &str = include_str!("../../../scripts/helpers/locus-speech.swift");

    pub(super) fn bundled_helper_for_exe(exe: &Path, name: &str) -> Option<PathBuf> {
        use std::os::unix::fs::PermissionsExt;

        let candidate = exe.parent()?.parent()?.join("Helpers").join(name);
        let metadata = std::fs::metadata(&candidate).ok()?;
        (metadata.is_file() && metadata.permissions().mode() & 0o111 != 0).then_some(candidate)
    }

    fn bundled_helper_path() -> Option<PathBuf> {
        let exe = std::env::current_exe().ok()?;
        bundled_helper_for_exe(&exe, BUNDLED_HELPER_NAME)
    }

    fn binary_path() -> PathBuf {
        std::env::temp_dir().join(BINARY_NAME)
    }

    fn succeeds(program: &str, arg: &str) -> bool {
        Command::new(program)
            .arg(arg)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    pub(super) fn is_supported() -> bool {
        // Without the developer tools, running `swiftc` asks to install them, so look first.
        bundled_helper_path().is_some()
            || binary_path().is_file()
            || (succeeds("xcode-select", "-p") && succeeds("swiftc", "--version"))
    }

    pub(super) fn ensure_binary() -> Result<PathBuf, String> {
        if let Some(bundled) = bundled_helper_path() {
            return Ok(bundled);
        }

        let bin = binary_path();
        let _guard = COMPILE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        if bin.is_file() {
            return Ok(bin);
        }

        let stem = std::env::temp_dir().join(format!("{BINARY_NAME}-{}", std::process::id()));
        let source = stem.with_extension("swift");
        let plist = stem.with_extension("plist");
        let partial = stem.with_extension("tmp");
        let built = compile(&source, &plist, &partial).and_then(|()| {
            // Rename atomically so other processes never see a partly written binary.
            std::fs::rename(&partial, &bin)
                .map_err(|e| format!("failed to install the dictation helper: {e}"))
        });
        for leftover in [&source, &plist, &partial] {
            let _ = std::fs::remove_file(leftover);
        }
        built.map(|()| bin)
    }

    fn compile(source: &PathBuf, plist: &PathBuf, output: &PathBuf) -> Result<(), String> {
        std::fs::write(source, SWIFT_SOURCE)
            .and_then(|()| std::fs::write(plist, INFO_PLIST))
            .map_err(|e| format!("failed to write the dictation helper: {e}"))?;

        let mut swiftc = Command::new("swiftc");
        swiftc.arg("-O").arg(source).arg("-o").arg(output);
        for flag in ["-sectcreate", "__TEXT", "__info_plist"] {
            swiftc.args(["-Xlinker", flag]);
        }
        let result = swiftc
            .arg("-Xlinker")
            .arg(plist)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("failed to invoke swiftc: {e}"))?;
        if !result.status.success() {
            return Err(format!(
                "swiftc failed compiling the dictation helper: {}",
                String::from_utf8_lossy(&result.stderr).trim()
            ));
        }

        // Re-signing seals the plist into the signature. The linker's own signature does not.
        let _ = Command::new("codesign")
            .args([
                "--force",
                "--sign",
                "-",
                "--identifier",
                "io.github.ifeakinloye.locus.dictation",
            ])
            .arg(output)
            .stdin(Stdio::null())
            .output();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_event_with_escapes() {
        assert_eq!(
            parse_dictation_line(r#"{"type":"ready"}"#),
            Some(DictationEvent::Ready)
        );
        assert_eq!(
            parse_dictation_line(r#"{"text":"a \"b\"\n\u00e9 \ud83d\ude00 é","type":"partial"}"#),
            Some(DictationEvent::Partial("a \"b\"\né 😀 é".into()))
        );
        assert_eq!(
            parse_dictation_line("  { \"type\" : \"final\" , \"text\" : \"\" }\r\n"),
            Some(DictationEvent::Final(String::new()))
        );
        assert_eq!(
            parse_dictation_line(r#"{"type":"error","message":"Microphone permission denied"}"#),
            Some(DictationEvent::Error("Microphone permission denied".into()))
        );
    }

    #[test]
    fn a_transcript_follows_what_was_typed() {
        assert_eq!(joined("", " Adults only. "), "Adults only.");
        assert_eq!(joined("Why", "was it excluded"), "Why was it excluded");
        assert_eq!(joined("Why ", "not"), "Why not");
        assert_eq!(joined("Why", ""), "Why");
        assert_eq!(joined("", "one\ntwo"), "one two");
    }

    #[test]
    fn ignores_lines_that_are_not_events() {
        for line in [
            "",
            "2026-01-01 some framework log",
            "{}",
            r#"{"type":"partial"}"#,
            r#"{"type":"volume","text":"x"}"#,
            r#"{"type":"final","text":"cut"#,
            r#"{"type":"final","text":"\ud83d"}"#,
            r#"{"type":"ready"} extra"#,
        ] {
            assert_eq!(parse_dictation_line(line), None, "{line:?}");
        }
    }

    /// A shell stands in for the helper, so these need no microphone.
    #[cfg(unix)]
    fn fake(script: &str) -> (DictationSession, Receiver<DictationEvent>) {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        DictationSession::launch(command).unwrap()
    }

    #[cfg(unix)]
    fn next(events: &Receiver<DictationEvent>) -> DictationEvent {
        events.recv_timeout(Duration::from_secs(3)).unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn stopping_delivers_the_final_transcript_even_if_the_session_is_dropped() {
        let (mut session, events) = fake(
            r#"echo '{"type":"ready"}'; cat >/dev/null; echo '{"type":"final","text":"done"}'"#,
        );
        assert_eq!(next(&events), DictationEvent::Ready);
        session.stop();
        session.stop();
        drop(session);
        assert_eq!(next(&events), DictationEvent::Final("done".into()));
        assert_eq!(next(&events), DictationEvent::Stopped);
    }

    #[cfg(unix)]
    #[test]
    fn dropping_a_live_session_kills_the_helper() {
        let (session, events) = fake(r#"echo '{"type":"ready"}'; exec sleep 30"#);
        assert_eq!(next(&events), DictationEvent::Ready);
        drop(session);
        assert_eq!(next(&events), DictationEvent::Stopped);
    }

    #[cfg(unix)]
    #[test]
    fn a_crash_is_reported_as_an_error() {
        let (_session, events) = fake("echo boom >&2; exit 3");
        let DictationEvent::Error(message) = next(&events) else {
            panic!("expected an error");
        };
        assert!(message.contains("boom"), "{message}");
        assert_eq!(next(&events), DictationEvent::Stopped);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn bundled_helper_requires_existing_executable_file() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let contents = dir.path().join("Locus.app").join("Contents");
        let exe = contents.join("MacOS").join("Locus");
        let helpers = contents.join("Helpers");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::create_dir_all(&helpers).unwrap();

        let helper = helpers.join("locus-speech");
        assert_eq!(
            helper::bundled_helper_for_exe(&exe, "locus-speech"),
            None,
            "missing helper returns None"
        );

        std::fs::write(&helper, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            helper::bundled_helper_for_exe(&exe, "locus-speech"),
            None,
            "non-executable helper returns None"
        );

        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            helper::bundled_helper_for_exe(&exe, "locus-speech"),
            Some(helper),
            "executable helper returns Some(path)"
        );
    }
}
