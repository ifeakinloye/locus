//! Headless driver for Locus. `verify-locus` compiles this next to the app's own modules.
//!
//! The app runs in an offscreen GPUI window with the Metal renderer. A flow file sends real
//! keystrokes and mouse events, finds controls by the text on screen (macOS Vision OCR) and
//! writes PNGs. Nothing appears on the display and the user's focus is never taken.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyWindowHandle, AppContext, Entity, ExternalPaths, FileDropEvent, HeadlessAppContext,
    Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    PlatformInput, Point, ScrollDelta, ScrollEvent, TouchPhase, point, px, size,
};
use gpui_component::Root;

use crate::app::LocusApp;
use crate::cli::{CliConfig, WorkspaceSource};
use crate::session::Session;
use crate::ui::AppAssets;

type Result<T> = std::result::Result<T, String>;

struct Driver {
    cx: HeadlessAppContext,
    window: AnyWindowHandle,
    _app: Entity<LocusApp>,
    width: f32,
    out: PathBuf,
    ocr: PathBuf,
}

/// One OCR hit, in logical window points.
struct Hit {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    rank: u8,
    line: String,
}

impl Hit {
    fn center(&self) -> Point<Pixels> {
        point(px(self.x + self.w / 2.0), px(self.y + self.h / 2.0))
    }
}

impl Driver {
    fn open(config: CliConfig, (w, h): (f32, f32), out: PathBuf, ocr: PathBuf) -> Result<Self> {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(gpui_platform_apple::AppleTextSystem::new()),
            Arc::new(AppAssets),
            gpui_platform::current_headless_renderer,
        );
        cx.allow_parking();
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::app::bind_keys(cx);
        });
        let session = Session::open(&config.source);
        if let Some(problem) = &session.problem {
            return Err(format!("the app could not open its library: {problem}"));
        }
        // What main() does: a saved library also asks the providers who is signed in.
        let uses_accounts =
            matches!(config.source, WorkspaceSource::Database(_)) && !config.bench;
        let mut app = None;
        let window = cx
            .open_window(size(px(w), px(h)), |window, cx| {
                let view = cx.new(|cx| LocusApp::new(config, session, Instant::now(), window, cx));
                if uses_accounts {
                    view.update(cx, |app, cx| app.refresh_provider_auth(cx));
                }
                app = Some(view.clone());
                cx.new(|cx| Root::new(view, window, cx))
            })
            .map_err(|e| format!("open window: {e}"))?;
        let mut driver = Self {
            cx,
            window: window.into(),
            _app: app.ok_or("the app view was not built")?,
            width: w,
            out,
            ocr,
        };
        driver.settle();
        Ok(driver)
    }

    fn frame(&mut self) {
        let _ = self.cx.update_window(self.window, |_, window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });
        self.cx.run_until_parked();
    }

    /// Springs and entrance animations follow real time, one step for each frame drawn.
    fn frames(&mut self, count: usize) {
        for _ in 0..count {
            std::thread::sleep(Duration::from_millis(16));
            self.cx.advance_clock(Duration::from_millis(16));
            self.frame();
        }
    }

    fn settle(&mut self) {
        self.cx.run_until_parked();
        self.cx.advance_clock(Duration::from_millis(400));
        self.cx.run_until_parked();
        self.frames(45);
    }

    fn dispatch(&mut self, input: PlatformInput) -> Result<()> {
        self.cx
            .update_window(self.window, |_, window, cx| {
                window.dispatch_event(input, cx);
            })
            .map_err(|e| e.to_string())?;
        self.cx.run_until_parked();
        self.frame();
        Ok(())
    }

    fn keystroke(&mut self, key: Keystroke) -> Result<()> {
        self.cx
            .update_window(self.window, |_, window, cx| {
                window.dispatch_keystroke(key, cx);
            })
            .map_err(|e| e.to_string())?;
        self.cx.run_until_parked();
        self.frame();
        Ok(())
    }

    fn move_mouse(&mut self, at: Point<Pixels>, pressed: Option<MouseButton>, mods: Modifiers) -> Result<()> {
        self.dispatch(PlatformInput::MouseMove(MouseMoveEvent {
            position: at,
            pressed_button: pressed,
            modifiers: mods,
        }))
    }

    fn mouse_down(&mut self, at: Point<Pixels>, button: MouseButton, count: usize, mods: Modifiers) -> Result<()> {
        self.dispatch(PlatformInput::MouseDown(MouseDownEvent {
            button,
            position: at,
            click_count: count,
            modifiers: mods,
            ..Default::default()
        }))
    }

    fn mouse_up(&mut self, at: Point<Pixels>, button: MouseButton, count: usize, mods: Modifiers) -> Result<()> {
        self.dispatch(PlatformInput::MouseUp(MouseUpEvent {
            button,
            position: at,
            click_count: count,
            modifiers: mods,
            ..Default::default()
        }))
    }

    fn click(&mut self, at: Point<Pixels>, button: MouseButton, count: usize, mods: Modifiers) -> Result<()> {
        self.move_mouse(at, None, mods)?;
        for n in 1..=count {
            self.mouse_down(at, button, n, mods)?;
            self.mouse_up(at, button, n, mods)?;
        }
        self.settle();
        Ok(())
    }

    fn drag(&mut self, from: Point<Pixels>, to: Point<Pixels>) -> Result<()> {
        let none = Modifiers::default();
        self.move_mouse(from, None, none)?;
        self.mouse_down(from, MouseButton::Left, 1, none)?;
        for step in 1..=8 {
            let t = step as f32 / 8.0;
            let at = point(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
            self.move_mouse(at, Some(MouseButton::Left), none)?;
        }
        self.frames(20);
        self.mouse_up(to, MouseButton::Left, 1, none)?;
        self.settle();
        Ok(())
    }

    fn capture(&mut self) -> Result<image::RgbaImage> {
        self.frame();
        self.cx
            .capture_screenshot(self.window)
            .map_err(|e| format!("capture: {e}"))
    }

    /// Save a PNG and refuse one that is blank.
    fn shot(&mut self, name: &str) -> Result<()> {
        let picture = self.capture()?;
        let path = self.out.join(format!("{name}.png"));
        picture.save(&path).map_err(|e| format!("save {}: {e}", path.display()))?;
        let mut colors = std::collections::HashSet::new();
        for pixel in picture.pixels() {
            colors.insert(pixel.0);
            if colors.len() >= 1000 {
                break;
            }
        }
        println!(
            "  shot {} {}x{}px colors={}",
            path.display(),
            picture.width(),
            picture.height(),
            if colors.len() >= 1000 { "1000+".into() } else { colors.len().to_string() },
        );
        if colors.len() < 8 {
            return Err(format!("{name}.png looks blank ({} colors)", colors.len()));
        }
        Ok(())
    }

    /// Run OCR on the current frame. With no query, every line of text.
    fn find(&mut self, query: Option<&str>) -> Result<Vec<Hit>> {
        let picture = self.capture()?;
        let scale = picture.width() as f32 / self.width;
        let frame = std::env::temp_dir().join("verify-locus-ocr.png");
        picture
            .save(&frame)
            .map_err(|e| format!("save OCR frame: {e}"))?;
        let mut command = Command::new(&self.ocr);
        command.arg(&frame);
        if let Some(query) = query {
            command.arg(query);
        }
        let output = command.output().map_err(|e| format!("run OCR: {e}"))?;
        if !output.status.success() {
            return Err(format!("OCR failed: {}", String::from_utf8_lossy(&output.stderr)));
        }
        let mut hits: Vec<Hit> = String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|row| {
                let mut f = row.splitn(6, '\t');
                let mut number = || f.next()?.parse::<f32>().ok().map(|v| v / scale);
                let (x, y, w, h) = (number()?, number()?, number()?, number()?);
                let rank = f.next()?.parse().ok()?;
                Some(Hit { x, y, w, h, rank, line: f.next()?.to_string() })
            })
            .collect();
        // Reading order, so an index means the same thing on every run.
        hits.sort_by(|a, b| {
            ((a.y / 8.0).round(), a.x)
                .partial_cmp(&((b.y / 8.0).round(), b.x))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        Ok(hits)
    }

    /// The one place a label is on screen. A whole line beats the same letter case inside a
    /// sentence, which beats any case.
    fn locate(&mut self, label: &str, index: Option<usize>) -> Result<Point<Pixels>> {
        let mut hits = self.find(Some(label))?;
        if hits.is_empty() {
            self.settle();
            hits = self.find(Some(label))?;
        }
        let best = hits.iter().map(|h| h.rank).max().unwrap_or(0);
        hits.retain(|h| h.rank == best);
        let listing = || {
            hits.iter()
                .enumerate()
                .map(|(i, h)| format!("    {} at {:.0},{:.0} in {:?}", i + 1, h.x + h.w / 2.0, h.y + h.h / 2.0, h.line))
                .collect::<Vec<_>>()
                .join("\n")
        };
        match (hits.len(), index) {
            (0, _) => Err(format!("{label:?} is not on screen")),
            (_, Some(n)) => hits
                .get(n.wrapping_sub(1))
                .map(Hit::center)
                .ok_or_else(|| format!("{label:?} has no match {n}:\n{}", listing())),
            (1, None) => Ok(hits[0].center()),
            _ => Err(format!("{label:?} is ambiguous, add an index:\n{}", listing())),
        }
    }

    fn run_step(&mut self, words: &[Word]) -> Result<()> {
        let verb = words[0].text.as_str();
        let args = &words[1..];
        let arg = |i: usize| -> Result<&str> {
            args.get(i)
                .map(|w| w.text.as_str())
                .ok_or_else(|| format!("{verb} is missing an argument"))
        };
        let num = |i: usize| -> Result<f32> {
            arg(i)?.parse().map_err(|_| format!("{verb}: {:?} is not a number", args[i].text))
        };
        // Trailing +cmd / +shift apply to mouse steps.
        let mut mods = Modifiers::default();
        for word in args.iter().filter(|w| !w.quoted) {
            match word.text.as_str() {
                "+cmd" => mods.platform = true,
                "+shift" => mods.shift = true,
                "+alt" => mods.alt = true,
                "+ctrl" => mods.control = true,
                _ => {}
            }
        }
        let plain: Vec<&Word> = args.iter().filter(|w| w.quoted || !w.text.starts_with("+")).collect();

        match verb {
            "click" | "double-click" | "right-click" | "hover" => {
                let first = plain.first().ok_or_else(|| format!("{verb} needs a target"))?;
                let at = if first.quoted {
                    // `x=N` keeps the label's height and takes another x: the control on its row.
                    let (mut index, mut x) = (None, None);
                    for word in &plain[1..] {
                        let bad = || format!("bad index or x=N: {:?}", word.text);
                        match word.text.strip_prefix("x=") {
                            Some(v) => x = Some(v.parse::<f32>().map_err(|_| bad())?),
                            None => index = Some(word.text.parse().map_err(|_| bad())?),
                        }
                    }
                    let mut at = self.locate(&first.text, index)?;
                    if let Some(x) = x {
                        at.x = px(x);
                    }
                    at
                } else {
                    point(px(num(0)?), px(num(1)?))
                };
                println!("  at {:.0},{:.0}", f32::from(at.x), f32::from(at.y));
                match verb {
                    "click" => self.click(at, MouseButton::Left, 1, mods)?,
                    "double-click" => self.click(at, MouseButton::Left, 2, mods)?,
                    "right-click" => self.click(at, MouseButton::Right, 1, mods)?,
                    _ => {
                        // Entering a row reveals its controls, which only then can be hovered.
                        self.move_mouse(point(at.x - px(1.), at.y), None, mods)?;
                        self.move_mouse(at, None, mods)?;
                        self.cx.advance_clock(Duration::from_millis(600));
                        self.settle();
                    }
                }
            }
            "capture-click" => {
                let at = self.locate(arg(0)?, None)?;
                let prefix = arg(1)?;
                let count = arg(2)?.parse::<usize>().map_err(|_| "expected frame count")?;
                self.move_mouse(at, None, mods)?;
                self.mouse_down(at, MouseButton::Left, 1, mods)?;
                self.mouse_up(at, MouseButton::Left, 1, mods)?;
                for i in 0..count {
                    let picture = self.capture()?;
                    picture.save(self.out.join(format!("{prefix}-{i:03}.png")))
                        .map_err(|e| format!("capture frame: {e}"))?;
                    self.cx.advance_clock(Duration::from_millis(16));
                }
                self.settle();
            }
            "drag" => {
                let from = point(px(num(0)?), px(num(1)?));
                let to = point(px(num(2)?), px(num(3)?));
                self.drag(from, to)?;
            }
            "scroll" => {
                let at = point(px(num(0)?), px(num(1)?));
                let delta = point(px(num(2)?), px(num(3)?));
                for (delta, phase) in [
                    (point(px(0.), px(0.)), TouchPhase::Started),
                    (delta, TouchPhase::Moved),
                    (point(px(0.), px(0.)), TouchPhase::Ended),
                ] {
                    self.dispatch(PlatformInput::Scroll(ScrollEvent {
                        position: at,
                        delta: ScrollDelta::Pixels(delta),
                        touch_phase: phase,
                        ..Default::default()
                    }))?;
                }
                self.settle();
            }
            "drop" => {
                let at = point(px(num(0)?), px(num(1)?));
                let paths: Vec<PathBuf> = args[2..].iter().map(|w| PathBuf::from(&w.text)).collect();
                if let Some(missing) = paths.iter().find(|p| !p.exists()) {
                    return Err(format!("drop: {} does not exist", missing.display()));
                }
                self.dispatch(PlatformInput::FileDrop(FileDropEvent::Entered {
                    position: at,
                    paths: ExternalPaths(paths.into_iter().collect()),
                }))?;
                self.dispatch(PlatformInput::FileDrop(FileDropEvent::Submit { position: at }))?;
                self.settle();
            }
            "key" => {
                for word in args {
                    // The test parser wants 'static; a flow has a handful of keys.
                    let key = Keystroke::parse(Box::leak(word.text.clone().into_boxed_str()))
                        .map_err(|e| format!("bad keystroke {:?}: {e}", word.text))?;
                    self.keystroke(key)?;
                }
                self.settle();
            }
            "type" => {
                for c in arg(0)?.chars() {
                    self.keystroke(Keystroke {
                        key: c.to_string(),
                        key_char: Some(c.to_string()),
                        ..Default::default()
                    })?;
                }
                self.settle();
            }
            "shot" => self.shot(arg(0)?)?,
            "expect" => {
                let label = arg(0)?;
                if self.find(Some(label))?.is_empty() {
                    self.settle();
                    if self.find(Some(label))?.is_empty() {
                        return Err(format!("expected {label:?} on screen"));
                    }
                }
            }
            "expect-not" => {
                let label = arg(0)?;
                if let Some(hit) = self.find(Some(label))?.first() {
                    return Err(format!("{label:?} should be gone, found it in {:?}", hit.line));
                }
            }
            "wait-for" => {
                let label = arg(0)?.to_string();
                let secs = if args.len() > 1 { num(1)? } else { 20.0 };
                let started = Instant::now();
                while self.find(Some(&label))?.is_empty() {
                    if started.elapsed().as_secs_f32() > secs {
                        return Err(format!("{label:?} did not appear within {secs}s"));
                    }
                    self.frames(15);
                }
            }
            "text" => {
                for hit in self.find(None)? {
                    println!("  {:>5.0},{:<5.0} {}", hit.x + hit.w / 2.0, hit.y + hit.h / 2.0, hit.line);
                }
            }
            "resize" => {
                let (w, h) = (num(0)?, num(1)?);
                self.cx
                    .update_window(self.window, |_, window, _| window.resize(size(px(w), px(h))))
                    .map_err(|e| e.to_string())?;
                // The test window only tells the app about new bounds along with a scale change.
                self.cx.simulate_window_scale_factor_change(self.window, 2.0);
                self.width = w;
                self.settle();
            }
            "sleep" => {
                let until = Instant::now() + Duration::from_millis(num(0)? as u64);
                while Instant::now() < until {
                    self.frames(1);
                }
            }
            "frames" => self.frames(num(0)? as usize),
            other => return Err(format!("unknown step {other:?}")),
        }
        Ok(())
    }
}

struct Word {
    text: String,
    quoted: bool,
}

/// Split a flow line on spaces, keeping "quoted text" whole. `#` starts a comment.
fn words(line: &str) -> Vec<Word> {
    let mut out = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c == '#' {
            break;
        } else if c == '"' {
            chars.next();
            let text = chars.by_ref().take_while(|&c| c != '"').collect();
            out.push(Word { text, quoted: true });
        } else {
            let mut text = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_whitespace() {
                    break;
                }
                text.push(c);
                chars.next();
            }
            out.push(Word { text, quoted: false });
        }
    }
    out
}

fn run(flow: &Path, out: &Path, ocr: PathBuf, size: (f32, f32), app_args: Vec<String>) -> Result<()> {
    let script = std::fs::read_to_string(flow).map_err(|e| format!("{}: {e}", flow.display()))?;
    let (config, problems) = CliConfig::parse(app_args);
    if !problems.is_empty() {
        return Err(format!("bad app options: {}", problems.join("; ")));
    }
    println!("app {:?} window {}x{}", config.source, size.0, size.1);
    let mut driver = Driver::open(config, size, out.to_path_buf(), ocr)?;
    for (number, line) in script.lines().enumerate() {
        let parsed = words(line);
        if parsed.is_empty() {
            continue;
        }
        println!("step {}: {}", number + 1, line.trim());
        if let Err(e) = driver.run_step(&parsed) {
            let _ = driver.shot("failure");
            return Err(format!("step {} ({}): {e}", number + 1, line.trim()));
        }
    }
    Ok(())
}

/// `driver FLOW OUT_DIR OCR_BIN WIDTHxHEIGHT [app options...]`
pub fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(flow), Some(out), Some(ocr), Some(window)) =
        (args.next(), args.next(), args.next(), args.next())
    else {
        eprintln!("usage: driver FLOW OUT_DIR OCR_BIN WIDTHxHEIGHT [app options...]");
        std::process::exit(2);
    };
    let Some((w, h)) = window
        .split_once('x')
        .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
    else {
        eprintln!("window size must look like 1440x900, got {window:?}");
        std::process::exit(2);
    };
    let started = Instant::now();
    let result = run(Path::new(&flow), Path::new(&out), PathBuf::from(ocr), (w, h), args.collect());
    match result {
        Ok(()) => println!("PASS in {:.1}s", started.elapsed().as_secs_f32()),
        Err(e) => {
            println!("FAIL {e}");
            std::process::exit(1);
        }
    }
}
