//! The app's state, its keyboard, and the actions that are not about AI, PDFs or projects.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnimationExt, AnyElement, App, AppContext, ClipboardItem, Context, CursorStyle, Entity,
    ExternalPaths, FocusHandle, Focusable, FontWeight, InteractiveElement, IntoElement, KeyBinding,
    KeyDownEvent, ListAlignment, ListState, Menu, MenuItem, ModifiersChangedEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, OsAction, ParentElement, Pixels, Point, Render,
    ScrollHandle, SpringAnimation, SpringConfig, StatefulInteractiveElement, Styled, Subscription,
    SystemMenuType, Task, Window, actions, div, point, px,
};
use gpui_component::input::{self, InputEvent, InputState};
use locus_core::{
    AppSettings, Criterion, Decision, DualViewLens, LocusStore, Project, RemovedPaperBackup,
    ReviewerDecision, ScreenerSlot, ThemePreference, UsageTotals, VerifiedCitation,
    is_criterion_stale,
};
use locus_pdf::{NormPoint, NormRect, SearchHit, Selection};

use crate::ai_bridge::{Accounts, LiveReply, OnboardingProviderView, Screening};
use crate::cli::{CliConfig, RightTab};
use crate::drag::{PaperDrag, RowGlide};
use crate::export::{covidence_note, project_csv};
use crate::modals::{ActiveModal, ModalKind, SettingsPage, SettingsResetUndo};
use crate::note::NoteEditor;
use crate::onboarding::{ONBOARDING_DONE_PREF, OnboardingState};
use crate::page_cache::PageCache;
use crate::project_drag::ProjectDrag;
use crate::provider_limits::now_epoch_secs;
use crate::session::{DbRecoveryInfo, Session, now_ms};
use crate::sidebar::{ListMenu, ListRow, PaperMenu, PinMotion, SETTLED_PAGE};
use crate::swipe::{AdjacentProjectPeek, SwipeGesture};
use crate::theme::{
    DEFAULT_FONT_FAMILY, Palette, ThemeMode, grain_texture, load_saved_custom_fonts,
};
use crate::updater::{self, UpdateError, UpdateState};
use crate::workspace::{
    HistoryEntry, HistoryStep, ListFilter, ListSort, PaperEntry, PaperJob, SettledFilter,
    ThinkingStep, Workspace, changed_part,
};

actions!(
    locus,
    [
        SwitchTab,
        Undo,
        Redo,
        OpenSettings,
        CheckForUpdates,
        Hide,
        HideOthers,
        ShowAll,
        Quit,
        NewProject,
        ImportPdfs,
        CloseWindow,
        FindInPaper,
        ToggleSidebar,
        ToggleRightSidebar,
        ZoomIn,
        ZoomOut,
        ZoomReset,
        IncreaseTextSize,
        DecreaseTextSize,
        ResetTextSize,
        ToggleTheme,
        MinimizeWindow,
        ZoomWindow,
        OpenHotkeys,
        ReplayOnboarding,
        CopyDiagnosticReport,
        ShowBackups
    ]
);

/// Where the reading shortcuts work. Absent while a dialog is open.
const KEY_CONTEXT: &str = "Locus";

/// Tab needs a real key binding, because the component library binds it to moving the focus.
/// Uses `cmd-*` on macOS and `ctrl-*` on Windows and Linux (GPUI's `KeyBinding::new` does not
/// accept `secondary-*` without an explicit target platform).
pub fn bind_keys(cx: &mut App) {
    const READING: Option<&str> = Some("Locus && !Input");
    #[cfg(target_os = "macos")]
    macro_rules! primary {
        ($k:literal) => {
            concat!("cmd-", $k)
        };
    }
    #[cfg(not(target_os = "macos"))]
    macro_rules! primary {
        ($k:literal) => {
            concat!("ctrl-", $k)
        };
    }
    cx.bind_keys([
        KeyBinding::new("tab", SwitchTab, READING),
        KeyBinding::new("cmd-z", Undo, READING),
        KeyBinding::new("ctrl-z", Undo, READING),
        KeyBinding::new("cmd-shift-z", Redo, READING),
        KeyBinding::new("ctrl-shift-z", Redo, READING),
        KeyBinding::new(primary!(","), OpenSettings, None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-h", Hide, None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-alt-h", HideOthers, None),
        KeyBinding::new(primary!("q"), Quit, None),
        KeyBinding::new(primary!("w"), CloseWindow, None),
        KeyBinding::new(primary!("m"), MinimizeWindow, None),
        KeyBinding::new(primary!("n"), NewProject, Some(KEY_CONTEXT)),
        KeyBinding::new(primary!("o"), ImportPdfs, Some(KEY_CONTEXT)),
        KeyBinding::new(primary!("f"), FindInPaper, None),
        KeyBinding::new(primary!("\\"), ToggleSidebar, Some(KEY_CONTEXT)),
        KeyBinding::new(primary!("shift-\\"), ToggleRightSidebar, Some(KEY_CONTEXT)),
        KeyBinding::new(primary!("="), IncreaseTextSize, None),
        KeyBinding::new(primary!("+"), IncreaseTextSize, None),
        KeyBinding::new(primary!("shift-="), IncreaseTextSize, None),
        KeyBinding::new(primary!("-"), DecreaseTextSize, None),
        KeyBinding::new(primary!("_"), DecreaseTextSize, None),
        KeyBinding::new(primary!("shift--"), DecreaseTextSize, None),
        KeyBinding::new(primary!("0"), ResetTextSize, None),
        KeyBinding::new(primary!("/"), OpenHotkeys, Some(KEY_CONTEXT)),
    ]);

    #[cfg(target_os = "macos")]
    {
        cx.on_action(|_: &Hide, cx| cx.hide());
        cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
        cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    }
    cx.on_action(|_: &Quit, cx| cx.quit());
}

/// Register the native app menu bar (Locus, File, Edit, View, Window, Help).
pub fn set_app_menus(cx: &mut App) {
    let mut app_items = vec![
        MenuItem::action("Settings…", OpenSettings),
        MenuItem::action("Check for Updates…", CheckForUpdates),
    ];
    #[cfg(target_os = "macos")]
    app_items.extend([
        MenuItem::separator(),
        MenuItem::os_submenu("Services", SystemMenuType::Services),
        MenuItem::separator(),
        MenuItem::action("Hide Locus", Hide),
        MenuItem::action("Hide Others", HideOthers),
        MenuItem::action("Show All", ShowAll),
    ]);
    app_items.extend([MenuItem::separator(), MenuItem::action("Quit Locus", Quit)]);

    cx.set_menus(vec![
        Menu::new("Locus").items(app_items),
        Menu::new("File").items(vec![
            MenuItem::action("New Project…", NewProject),
            MenuItem::action("Import PDFs…", ImportPdfs),
            MenuItem::separator(),
            MenuItem::action("Close Window", CloseWindow),
        ]),
        Menu::new("Edit").items(vec![
            MenuItem::os_action("Undo", Undo, OsAction::Undo),
            MenuItem::os_action("Redo", Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", input::Cut, OsAction::Cut),
            MenuItem::os_action("Copy", input::Copy, OsAction::Copy),
            MenuItem::os_action("Paste", input::Paste, OsAction::Paste),
            MenuItem::os_action("Select All", input::SelectAll, OsAction::SelectAll),
            MenuItem::separator(),
            MenuItem::action("Find in Paper", FindInPaper),
        ]),
        Menu::new("View").items(vec![
            MenuItem::action("Toggle Left Sidebar", ToggleSidebar),
            MenuItem::action("Toggle Right Panel", ToggleRightSidebar),
            MenuItem::separator(),
            MenuItem::action("Increase Text Size", IncreaseTextSize),
            MenuItem::action("Decrease Text Size", DecreaseTextSize),
            MenuItem::action("Reset Text Size", ResetTextSize),
            MenuItem::separator(),
            MenuItem::action("Zoom PDF In", ZoomIn),
            MenuItem::action("Zoom PDF Out", ZoomOut),
            MenuItem::action("Actual PDF Size", ZoomReset),
            MenuItem::separator(),
            MenuItem::action("Toggle Light / Dark", ToggleTheme),
        ]),
        Menu::new("Window").items(vec![
            MenuItem::action("Minimize", MinimizeWindow),
            MenuItem::action("Zoom", ZoomWindow),
        ]),
        Menu::new("Help").items(vec![
            MenuItem::action("Keyboard Shortcuts", OpenHotkeys),
            MenuItem::action("Replay Onboarding", ReplayOnboarding),
            MenuItem::separator(),
            MenuItem::action("Copy Diagnostic Report", CopyDiagnosticReport),
            MenuItem::action("Show Backups", ShowBackups),
        ]),
    ]);
}

const SIDEBAR_RANGE: (f32, f32) = (210.0, 380.0);
const TRAY_RANGE: (f32, f32) = (300.0, 520.0);
pub const MAX_DENSITY: u8 = 3;
/// The drag, up or down, that packs or unpacks the paper rows by one step.
const DENSITY_STEP: f32 = 28.0;
/// The side panels give way before the page gets narrower than this.
const MIN_STAGE_W: f32 = 440.0;
/// The zoom a jump to a citation raises a normal reading size to.
const CITATION_ZOOM: u32 = 170;
const SCROLL_FRAMES: u32 = 14;
/// Set once the reviewer picks a right tab, so the saved tab counts over the default one.
const TAB_CHOSEN: &str = "right_tab_chosen";
/// Set once the reviewer explicitly chooses a primary provider (or loads an existing settings row).
const PROVIDER_CHOSEN: &str = "primary_provider_chosen";
/// Space on each side of the page.
pub const STAGE_PAD: f32 = 24.0;
const BASE_PAGE_W: f32 = 640.0;
const MIN_ZOOM_PCT: u32 = 60;
const MAX_ZOOM_PCT: u32 = 200;
pub const ZOOM_STEP: i32 = 15;
const SIDEBAR_HIDDEN: &str = "sidebar_hidden";
const UPDATE_CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// The least time a check the reviewer asked for shows as running.
const MANUAL_CHECK_MIN: Duration = Duration::from_millis(500);
/// How long a decided row shows what was recorded, then how long it takes to leave.
const FLASH_FILL: Duration = Duration::from_millis(380);
const FLASH_EXIT: Duration = Duration::from_millis(240);
/// How long a hand-settled row says so before it drops into Settled.
const SETTLE_FILL: Duration = Duration::from_millis(260);
/// How long a reopened row takes to rise back into the list.
const REOPEN_RISE: Duration = Duration::from_millis(500);

/// A history record for several papers starts with this and parts their IDs with it, so that
/// undo and redo take the whole batch in one step. No paper ID holds it.
const BATCH_SEP: char = '\u{1f}';

fn batch_key(ids: &[String]) -> String {
    ids.iter()
        .flat_map(|id| [BATCH_SEP.to_string(), id.clone()])
        .collect()
}

fn batch_ids(key: &str) -> Option<Vec<String>> {
    let ids = key.strip_prefix(BATCH_SEP)?;
    Some(ids.split(BATCH_SEP).map(str::to_string).collect())
}

fn papers_word(count: usize) -> String {
    format!("{count} {}", if count == 1 { "paper" } else { "papers" })
}

/// Which surface currently owns the open model picker popover.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuHost {
    Composer,
    Unscreened,
}

/// How a dual-view lens change happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LensMove {
    Click,
    Swipe,
}

/// What the next chat question is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChatContext {
    Criterion { id: String, title: String },
    Quote { page: u32, quote: String },
}

impl ChatContext {
    /// What the composer shows above the question.
    pub fn label(&self) -> String {
        match self {
            Self::Criterion { title, .. } => format!("Asking about: {title}"),
            Self::Quote { page, quote } => {
                format!("Asking about p. {page}: \u{201c}{quote}\u{201d}")
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlashPhase {
    /// The row fills with the decision's color and names it.
    Filling,
    /// The row leaves for Settled, or fades back to normal if it stays.
    Exiting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettleMotion {
    /// Says it is settled, then drops toward Settled.
    Settling,
    /// Rises back into the active list.
    Reopening,
}

/// What a row is confirming.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlashKind {
    Decided(Decision),
    Settle(SettleMotion),
}

/// The row of a paper just decided, settled or reopened, while it shows what happened. The
/// change is already saved.
pub struct RowFlash {
    pub paper_id: String,
    pub kind: FlashKind,
    /// The change moved the paper from the active list to Settled.
    pub settles: bool,
    pub phase: FlashPhase,
    /// Where the row stays in the active list meanwhile, whatever the sort or filter now says.
    pub slot: Option<usize>,
    /// Select the next paper when the row leaves. Cleared once the reviewer stays with this one.
    advance: bool,
    /// Tells this flash from an earlier one of the same paper.
    pub serial: u64,
}

/// The passage being read on the PDF.
#[derive(Clone, Debug, PartialEq)]
pub struct ActiveHighlight {
    pub source: HighlightSource,
    pub page: u32,
    pub rects: Vec<NormRect>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HighlightSource {
    Citation(String),
    Flag(String),
}

impl HighlightSource {
    /// Citation numbers restart on every chat turn. Identify the actual passage.
    pub fn citation(c: &VerifiedCitation) -> Self {
        Self::Citation(format!("{}:{}:{}", c.page, c.chunk_id, c.quote))
    }
}

/// Search in the open paper.
#[derive(Default)]
pub struct Find {
    pub query: String,
    pub hits: Vec<SearchHit>,
    pub active: usize,
    /// The search under way. Replacing it drops the older one's results.
    pub searching: Option<Task<()>>,
}

/// A press on the page that may become a drag.
#[derive(Clone, Copy, Debug)]
pub struct TextDrag {
    pub page: usize,
    pub from: NormPoint,
    pub to: NormPoint,
}

pub struct Notice {
    pub id: u64,
    pub text: String,
    pub action: Option<NoticeAction>,
    /// Total auto-dismiss duration (`None` = persistent until dismissed or replaced).
    pub duration: Option<Duration>,
    /// Remaining duration when the current countdown slice started, or while paused.
    pub remaining: Option<Duration>,
    /// When the current unpaused countdown slice started.
    pub started_at: Option<Instant>,
    /// True while the pointer hovers the notice pill and freezes its countdown.
    pub paused: bool,
    /// Incremented each time a paused countdown resumes so the drain animation restarts cleanly.
    pub drain_gen: u64,
}

/// Guards a settlement Undo action so a stale notice never undoes a newer change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettleUndoGuard {
    pub project_id: String,
    pub history_pos: usize,
    pub expected_paper_id: String,
    pub expected_settled_before: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeAction {
    OpenSettings,
    EditProtocol,
    UndoRemove,
    UndoSettle { history_pos: usize },
    UndoSettingsReset,
}

impl NoticeAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::OpenSettings => "Open Settings",
            Self::EditProtocol => "Edit protocol",
            Self::UndoRemove | Self::UndoSettle { .. } | Self::UndoSettingsReset => "Undo",
        }
    }
}

/// What is being resized by a drag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeTarget {
    LeftSidebar,
    RightSidebar,
    RowDensity,
}

#[derive(Clone, Copy, Debug)]
pub struct ResizeDrag {
    pub target: ResizeTarget,
    pub start: Point<Pixels>,
    pub start_value: f32,
}

/// The right rail body's entrance, which plays again each time the generation changes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RailEnter {
    pub generation: u64,
    /// How far to the side it starts.
    pub from: f32,
    pub stiffness: f32,
    /// How much less opaque it starts.
    pub fade: f32,
}

/// What the rail last saw of the open paper's analysis, so finishing it can be shown.
#[derive(Default)]
pub struct AnalysisWatch {
    paper_id: String,
    /// The steps under way, kept to fade out once the analysis ends.
    steps: Option<Vec<ThinkingStep>>,
    /// Analysis and answer steps already there when the paper came into view. They don't
    /// animate in.
    pub seen_steps: usize,
    pub seen_reply_steps: usize,
    /// The analysis that ended while its paper was on screen.
    pub reveal: Option<Reveal>,
    serial: u64,
}

pub struct Reveal {
    /// Tells this reveal from the ones before it.
    pub serial: u64,
    pub started: Instant,
    /// The steps as they last stood.
    pub steps: Vec<ThinkingStep>,
}

/// How long a reveal keeps drawing frames.
pub const REVEAL: Duration = Duration::from_millis(200);

pub struct Bench {
    pub enabled: bool,
    pub process_start: Instant,
    pub window_up_ms: u128,
    pub first_page_ms: Option<u128>,
    /// The paper switched to, and when.
    pub switch: Option<(String, Instant)>,
}

/// One queued paper waiting to be formatted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FormatItem {
    pub paper_id: String,
    pub project_id: String,
    pub file_path: String,
    pub file_name_hint: Option<String>,
    pub folder: Option<String>,
}

/// Progress and outcome counters for a manual or automatic metadata-formatting run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FormatProgress {
    pub done: usize,
    pub total: usize,
    pub active_paper_ids: BTreeSet<String>,
    pub updated: usize,
    pub failed: usize,
    pub lookups_missed: usize,
    pub generation: u64,
    pub online: bool,
    pub automatic: bool,
    pub(crate) queue: VecDeque<FormatItem>,
}

pub struct LocusApp {
    // The saved library and the open project
    pub store: Arc<LocusStore>,
    pub settings: AppSettings,
    pub projects: Vec<Project>,
    pub workspace: Option<Workspace>,
    pub db_recovery: Option<DbRecoveryInfo>,
    pub revealed_ai_papers: HashSet<String>,
    pub reviewlens_file: Option<std::path::PathBuf>,
    pub tutorial_dir: Option<std::path::PathBuf>,
    pub tutorial: Option<crate::tutorial::Tutorial>,
    pub tutorial_targets: crate::tutorial::TutorialTargets,
    pub tutorial_opening: bool,
    pub scripted_chat: bool,
    pub session_start_ms: i64,

    // Project folders
    /// Files and folders the user took out of Locus, which the folders must not bring back.
    pub(crate) ignored_folder_pdfs: HashSet<PathBuf>,
    pub(crate) ignored_project_folders: HashSet<PathBuf>,
    pub(crate) folder_sync_in_flight: bool,
    /// Held while files are copied and recorded, so a scan never adds one twice.
    pub(crate) folder_lock: Arc<Mutex<()>>,
    pub(crate) _folder_watcher: Option<Task<()>>,

    // AI
    pub runtime: Arc<tokio::runtime::Runtime>,
    pub accounts: Accounts,
    pub provider_chosen: bool,
    pub(crate) builtin: crate::builtin_local::BuiltInLocal,
    pub screening: Screening,
    /// Answers being written, by paper.
    pub replies: HashMap<String, LiveReply>,
    pub dual_lens: DualViewLens,
    pub chat_slot: ScreenerSlot,
    pub pending_batch: Option<crate::batch_cost::BatchCostEstimate>,
    pub failed_screens: Vec<crate::ai_bridge::FailedScreen>,

    // View
    pub onboarding: Option<OnboardingState>,
    /// Onboarding that has just been finished, while it dissolves over the app.
    pub finished_onboarding: Option<OnboardingState>,
    pub last_settings_page: SettingsPage,
    pub settings_provider_view: OnboardingProviderView,
    pub settings_undo_backup: Option<SettingsResetUndo>,
    pub(crate) theme_override: Option<ThemePreference>,
    pub theme_mode: ThemeMode,
    pub palette: Palette,
    pub grain_image: Arc<gpui::RenderImage>,
    last_window_material: Option<gpui::WindowBackgroundAppearance>,
    pub right_tab: RightTab,
    pub sidebar_hidden: bool,
    pub project_menu_open: bool,
    pub project_switcher_hovered: bool,
    pub project_drag: Option<ProjectDrag>,
    pub project_drag_serial: u64,
    pub project_list_scroll: ScrollHandle,
    pub reason_menu_open: bool,
    pub share_menu_open: bool,
    pub model_menu: Option<MenuHost>,
    pub menu_slot: ScreenerSlot,
    pub last_secondary: Option<(locus_ai::ProviderKind, Option<String>)>,
    pub update_state: UpdateState,
    pub update_popover_open: bool,
    /// Epoch seconds of the last check that got an answer.
    pub update_checked_ok_at: Option<i64>,
    pub limits_popover_open: bool,
    /// Today's usage as of the last time the Limits popover opened or refreshed.
    pub limits_used_today: UsageTotals,
    update_check_generation: u64,
    update_download_task: Option<Task<()>>,
    update_checked_at: Option<Instant>,
    pub dictation: crate::speech::DictationUi,
    pub note_editor: Option<NoteEditor>,
    pub flags_visible: bool,
    pub modal: ActiveModal,
    pub closing_modal: ActiveModal,
    pub backdrop: crate::theme::DialogBackdrop,
    pub island_hovered: bool,
    pub island_pinned: bool,
    pub note_copied: bool,
    /// Criteria are being drafted from the protocol.
    pub drafting: bool,
    pub drafting_flags: Option<String>,
    pub notice: Option<Notice>,
    notice_id: u64,
    notice_timer: Option<Task<()>>,
    /// Guard backing the currently displayed `NoticeAction::UndoSettle`.
    pub settle_undo_guard: Option<SettleUndoGuard>,
    /// Monotonic counter bumped on every history mutation in the open project.
    pub history_pos: usize,

    // The paper list
    pub list_filter: ListFilter,
    pub list_sort: ListSort,
    pub format_progress: Option<FormatProgress>,
    pub(crate) format_generation: u64,
    /// What is typed in the list's search box.
    pub title_filter: String,
    pub list_menu: Option<ListMenu>,
    pub paper_menu: Option<PaperMenu>,
    pub hovered_paper: Option<String>,
    /// Papers picked to act on together, apart from the one that is open.
    pub selected_papers: HashSet<String>,
    /// The paper a Shift-click reaches from.
    pub selection_anchor: Option<String>,
    /// macOS takes Ctrl off a Ctrl-click and sends a right click, so the key is watched.
    pub control_held: bool,
    /// Whether the menu under a button was open when the button was pressed.
    pub menu_was_open: bool,
    pub settled_open: bool,
    pub settled_filter: SettledFilter,
    pub settled_limit: usize,
    /// A row pressed or being dragged.
    pub paper_drag: Option<PaperDrag>,
    pub pin_motion: Option<PinMotion>,
    pub pin_serial: u64,
    /// Rows gliding to their places after a drag.
    pub glide: RowGlide,
    pub list_state: ListState,
    pub list_rows: Vec<ListRow>,
    measured_density: u8,
    /// The last paper removed, and where it was in the list, for undo.
    pub removed_paper: Option<(RemovedPaperBackup, usize)>,

    // Layout, saved when a drag ends
    pub left_sidebar_w: f32,
    pub right_sidebar_w: f32,
    /// 0 is two-line rows, 1 one line, 2 tight.
    pub row_density: u8,
    pub right_sidebar_hidden: bool,
    pub resize_drag: Option<ResizeDrag>,

    // The right rail
    /// Criteria opened in the right rail, by ID.
    pub expanded_criteria: HashSet<String>,
    pub chat_context: Option<ChatContext>,
    /// Changed by a new tab or project, but never by a swipe, which brings the rail with it.
    pub rail_enter: RailEnter,
    /// Separate generation counter for lens-click body transitions inside the rail.
    pub lens_enter: RailEnter,
    pub analysis: AnalysisWatch,
    /// Read by the integrated right rail.
    #[allow(dead_code)]
    pub show_unmatched_flags: bool,
    pub criterion_updated_times: HashMap<String, i64>,
    /// A right-clicked citation link: where, its quote and its page.
    pub citation_context_menu: Option<(Point<Pixels>, String, u32)>,

    // Switching projects
    pub swipe: Option<SwipeGesture>,
    pub lens_swipe: Option<crate::lens_swipe::LensSwipe>,
    /// -1 or 1: the side the panels of the project just opened slide in from.
    pub project_switch_dir: i8,
    pub project_switch_gen: u64,
    /// A swipe opened this project, so it is already in view and nothing slides in.
    pub swiped_in: bool,
    /// The paper last open in each project left since the app started.
    pub last_papers: HashMap<String, String>,
    /// The neighboring projects, read ahead of a swipe.
    pub peeks: Vec<Arc<AdjacentProjectPeek>>,

    // Deciding, settling and reopening
    pub row_flash: Option<RowFlash>,
    flash_serial: u64,

    // Reading position
    /// (paper ID, page index, scroll offset, zoom) to go back to after a citation jump.
    pub reading_return: Option<(String, usize, Point<Pixels>, u32)>,
    /// Counts citation jumps, so each one pulses its highlight.
    pub pulse: u64,
    pub scrolling: Option<Task<()>>,

    // Inputs
    pub focus_handle: FocusHandle,
    pub chat_input: Entity<InputState>,
    pub title_input: Entity<InputState>,
    pub find_input: Entity<InputState>,
    _subscriptions: Vec<Subscription>,

    // Scroll positions
    pub pdf_scroll: ScrollHandle,
    pub criteria_scrolls: [ScrollHandle; 3],
    pub chat_scroll: ScrollHandle,
    pub flags_scroll: ScrollHandle,

    // PDF
    pub pages: PageCache,
    pub zoom_pct: u32,
    /// Trails `zoom_pct` while the user is still zooming, so in-between sizes are not drawn.
    pub drawn_zoom_pct: u32,
    zoom_id: u64,
    /// The part of a pinch too small to have moved the zoom yet.
    zoom_carry: f32,
    /// How wide a page can be without scrolling sideways.
    pub stage_w: f32,
    /// The side panels as drawn, which can be narrower than asked in a small window.
    pub drawn_sidebar_w: f32,
    pub tray_w: f32,
    pub scale_factor: f32,
    pub active_highlight: Option<ActiveHighlight>,
    pub flag_cursor: HashMap<String, usize>,
    pub flag_scan: u64,
    pub drag: Option<TextDrag>,
    pub text_sel: Option<(usize, Selection)>,
    pub over_text: bool,
    pub find: Option<Find>,

    pub bench: Bench,
}

impl LocusApp {
    pub fn new(
        config: CliConfig,
        session: Session,
        process_start: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(4)
                .thread_name("locus-ai")
                .enable_all()
                .build()
                .expect("the system can start worker threads"),
        );
        let settings = session.settings;
        let screening = {
            let _in_runtime = runtime.enter();
            Screening::new(settings.max_concurrency.max(1) as usize, cx)
        };
        load_saved_custom_fonts(settings.appearance.custom_font_path.as_deref(), cx);
        let theme_mode = ThemeMode::resolve(
            config.theme.unwrap_or(settings.theme_mode),
            window.appearance(),
        );
        let initial_palette = Palette::build(theme_mode, &settings.appearance);
        let initial_material = if initial_palette.glass_active {
            gpui::WindowBackgroundAppearance::Blurred
        } else {
            gpui::WindowBackgroundAppearance::Opaque
        };
        window.set_background_appearance(initial_material);
        let initial_text_scale =
            f32::from(locus_core::sanitize_text_scale_pct(settings.appearance.text_scale_pct))
                / 100.0;
        let initial_font: gpui::SharedString = settings
            .appearance
            .font_family
            .clone()
            .unwrap_or_else(|| DEFAULT_FONT_FAMILY.to_string())
            .into();
        sync_component_theme(
            theme_mode,
            initial_palette,
            initial_font,
            initial_text_scale,
            window,
            cx,
        );
        cx.set_reduce_motion(settings.disable_animations);
        cx.set_global(crate::ui::UiPrefs {
            show_tooltips: settings.show_tooltips,
        });

        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        let mut input =
            |hint: &'static str| cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let chat_input = input("Ask about this paper");
        let title_input = input("Search");
        let find_input = input("Find in paper");

        let subscriptions = vec![
            cx.subscribe_in(&chat_input, window, |this, _, event, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.submit_chat(window, cx);
                }
            }),
            cx.subscribe_in(&title_input, window, |this, input, event, _, cx| {
                if let InputEvent::Change = event {
                    this.title_filter = input.read(cx).value().to_string();
                    cx.notify();
                }
            }),
            cx.subscribe_in(
                &find_input,
                window,
                |this, input, event, window, cx| match event {
                    // Clicking into the box is enough to start a search.
                    InputEvent::Focus => this.open_find(window, cx),
                    InputEvent::Change => {
                        let query = input.read(cx).value().to_string();
                        if !query.is_empty() {
                            this.find.get_or_insert_default();
                        }
                        this.set_find_query(query, cx);
                    }
                    InputEvent::PressEnter { shift, .. } => {
                        this.step_find(if *shift { -1 } else { 1 }, cx);
                    }
                    _ => {}
                },
            ),
            cx.observe_window_appearance(window, |this, window, cx| {
                this.apply_theme(window, cx);
            }),
            // A key let go in another app is never reported here.
            cx.observe_window_activation(window, |this, window, cx| {
                this.control_held = false;
                if window.is_window_active() {
                    this.sync_library_folders_now(cx);
                    let on_providers = this
                        .onboarding
                        .as_ref()
                        .is_some_and(|ob| ob.step == crate::onboarding::OnboardingStep::Providers)
                        || matches!(
                            &this.modal,
                            ActiveModal::Settings(form) if form.page == SettingsPage::Providers
                        );
                    if on_providers
                        && !this.accounts.checking
                        && this.accounts.installing.is_none()
                        && this.accounts.signing_in.is_none()
                    {
                        this.refresh_provider_auth(cx);
                        this.refresh_local_server(cx);
                    }
                    this.refresh_limits_usage();
                    let check_due = this
                        .update_checked_at
                        .is_none_or(|t| t.elapsed() >= UPDATE_CHECK_INTERVAL);
                    if this.settings.auto_check_updates
                        && !this.scripted_chat
                        && !this.bench.enabled
                        && updater::simulated_update_state().is_none()
                        && check_due
                        && this.update_state.can_check()
                    {
                        this.check_for_updates(false, cx);
                    }
                }
            }),
            cx.on_app_quit(|this, cx| {
                this.commit_note(cx);
                this.shutdown_builtin_engine();
                async {}
            }),
        ];

        let sidebar_hidden =
            matches!(session.store.get_pref(SIDEBAR_HIDDEN), Ok(Some(v)) if v == "yes");
        let tab_chosen = matches!(session.store.get_pref(TAB_CHOSEN), Ok(Some(_)));
        let provider_chosen = session.settings_existed
            || matches!(session.store.get_pref(PROVIDER_CHOSEN), Ok(Some(_)));
        let right_tab = config
            .tab
            .or_else(|| {
                RightTab::parse(&settings.last_tab)
                    .filter(|_| settings.remember_right_tab && tab_chosen)
            })
            .or_else(|| RightTab::parse(&settings.default_right_tab))
            .unwrap_or(RightTab::Chat);
        let mut app = Self {
            right_tab,
            left_sidebar_w: within(settings.left_sidebar_width, SIDEBAR_RANGE),
            right_sidebar_w: within(settings.right_sidebar_width, TRAY_RANGE),
            row_density: settings.row_density.min(MAX_DENSITY),
            right_sidebar_hidden: settings.right_sidebar_collapsed,
            measured_density: settings.row_density.min(MAX_DENSITY),
            store: session.store,
            settings,
            projects: session.projects,
            workspace: session.workspace,
            db_recovery: session.db_open_error,
            revealed_ai_papers: HashSet::new(),
            reviewlens_file: session.reviewlens_file,
            tutorial_dir: session.tutorial_dir,
            tutorial: session.tutorial.map(crate::tutorial::Tutorial::new),
            tutorial_targets: crate::tutorial::TutorialTargets::default(),
            tutorial_opening: false,
            scripted_chat: session.scripted_chat,
            session_start_ms: now_ms(),

            ignored_folder_pdfs: HashSet::new(),
            ignored_project_folders: HashSet::new(),
            folder_sync_in_flight: false,
            folder_lock: Arc::default(),
            _folder_watcher: None,

            runtime,
            accounts: Accounts::default(),
            provider_chosen,
            builtin: crate::builtin_local::BuiltInLocal::new(),
            screening,
            replies: HashMap::new(),
            dual_lens: DualViewLens::Both,
            chat_slot: ScreenerSlot::Primary,
            pending_batch: None,
            failed_screens: Vec::new(),

            onboarding: None,
            finished_onboarding: None,
            last_settings_page: SettingsPage::General,
            settings_provider_view: OnboardingProviderView::List,
            settings_undo_backup: None,
            theme_override: config.theme,
            theme_mode,
            palette: initial_palette,
            grain_image: grain_texture(),
            last_window_material: Some(initial_material),
            sidebar_hidden,
            project_menu_open: false,
            project_switcher_hovered: false,
            project_drag: None,
            project_drag_serial: 0,
            project_list_scroll: ScrollHandle::new(),
            reason_menu_open: false,
            share_menu_open: false,
            model_menu: None,
            menu_slot: ScreenerSlot::Primary,
            last_secondary: None,
            update_state: UpdateState::Idle,
            update_popover_open: false,
            update_checked_ok_at: None,
            limits_popover_open: false,
            limits_used_today: UsageTotals::default(),
            update_check_generation: 0,
            update_download_task: None,
            update_checked_at: None,
            dictation: crate::speech::DictationUi::default(),
            note_editor: None,
            flags_visible: true,

            list_filter: ListFilter::All,
            list_sort: ListSort::Default,
            format_progress: None,
            format_generation: 0,
            title_filter: String::new(),
            list_menu: None,
            paper_menu: None,
            hovered_paper: None,
            selected_papers: HashSet::new(),
            selection_anchor: None,
            control_held: false,
            menu_was_open: false,
            settled_open: false,
            settled_filter: SettledFilter::All,
            settled_limit: SETTLED_PAGE,
            paper_drag: None,
            pin_motion: None,
            pin_serial: 0,
            glide: RowGlide::default(),
            list_state: ListState::new(0, ListAlignment::Top, px(240.)),
            list_rows: Vec::new(),
            removed_paper: None,
            resize_drag: None,

            expanded_criteria: HashSet::new(),
            chat_context: None,
            rail_enter: RailEnter {
                generation: 0,
                from: 0.0,
                stiffness: 460.0,
                fade: 0.0,
            },
            lens_enter: RailEnter {
                generation: 0,
                from: 0.0,
                stiffness: 460.0,
                fade: 0.0,
            },
            analysis: AnalysisWatch::default(),
            show_unmatched_flags: false,
            criterion_updated_times: HashMap::new(),
            citation_context_menu: None,

            swipe: None,
            lens_swipe: None,
            project_switch_dir: 1,
            project_switch_gen: 0,
            swiped_in: false,
            last_papers: HashMap::new(),
            peeks: Vec::new(),

            row_flash: None,
            flash_serial: 0,

            reading_return: None,
            pulse: 0,
            scrolling: None,

            modal: ActiveModal::None,
            closing_modal: ActiveModal::None,
            backdrop: Default::default(),
            island_hovered: false,
            island_pinned: config.expanded,
            note_copied: false,
            drafting: false,
            drafting_flags: None,
            notice: None,
            notice_id: 0,
            notice_timer: None,
            settle_undo_guard: None,
            history_pos: 0,

            focus_handle,
            chat_input,
            title_input,
            find_input,
            _subscriptions: subscriptions,

            pdf_scroll: ScrollHandle::new(),
            criteria_scrolls: [
                ScrollHandle::new(),
                ScrollHandle::new(),
                ScrollHandle::new(),
            ],
            chat_scroll: ScrollHandle::new(),
            flags_scroll: ScrollHandle::new(),

            pages: PageCache::default(),
            zoom_pct: 100,
            drawn_zoom_pct: 100,
            zoom_id: 0,
            zoom_carry: 0.0,
            stage_w: BASE_PAGE_W,
            drawn_sidebar_w: SIDEBAR_RANGE.0,
            tray_w: TRAY_RANGE.0,
            scale_factor: window.scale_factor(),
            active_highlight: None,
            flag_cursor: HashMap::new(),
            flag_scan: 0,
            drag: None,
            text_sel: None,
            over_text: false,
            find: None,

            bench: Bench {
                enabled: config.bench,
                process_start,
                window_up_ms: process_start.elapsed().as_millis(),
                first_page_ms: None,
                switch: None,
            },
        };

        let list_scroll_app = cx.entity().downgrade();
        app.list_state.set_scroll_handler(move |_ev, _window, cx| {
            let _ = list_scroll_app.update(cx, |_, cx| cx.notify());
        });

        app.load_ignored_folder_items();
        app.load_failed_screens();
        app.refresh_builtin_models(cx);
        app.hydrate_claude_quota();
        app.refresh_limits_usage();
        app.sweep_pdf_trash_on_launch();
        if let crate::cli::WorkspaceSource::Database(ref db_path) = config.source
            && !config.bench
            && !app.scripted_chat
            && db_path != std::path::Path::new(":memory:")
        {
            let backup_db_path = db_path.clone();
            std::thread::Builder::new()
                .name("locus-backup".into())
                .spawn(move || {
                    if let Ok(store) = LocusStore::open(&backup_db_path) {
                        let _ = store.create_rolling_backup(locus_core::DEFAULT_MAX_BACKUPS);
                    }
                })
                .ok();
        }
        app.start_folder_watcher(cx);
        app.refresh_criterion_times();
        app.show_opening_citation();
        app.load_papers(cx);
        if !app.bench.enabled {
            app.warm_neighbors(cx);
        }
        if app.bench.enabled && app.current().is_none() {
            app.finish_bench(None, cx);
        }
        if app.db_recovery.is_none()
            && let Some(problem) = session.problem
        {
            app.show_notice(problem, None, None, cx);
        }
        if let Some(kind) = config.modal {
            app.open_modal(kind, window, cx);
        } else {
            let onboarding_done = matches!(app.store.get_pref(ONBOARDING_DONE_PREF), Ok(Some(_)));
            let first_run_db = matches!(config.source, crate::cli::WorkspaceSource::Database(_))
                && app.projects.is_empty()
                && !session.settings_existed
                && !onboarding_done
                && !config.bench;
            let show_onboarding = match config.onboarding {
                Some(forced) => forced,
                None => first_run_db,
            };
            if show_onboarding {
                app.open_onboarding(false, window, cx);
            }
        }
        if let Some(sim) = updater::simulated_update_state() {
            if sim == UpdateState::UpToDate {
                app.update_checked_ok_at = Some(now_epoch_secs() - 180);
            }
            app.update_state = sim;
        } else if app.settings.auto_check_updates && !app.scripted_chat && !app.bench.enabled {
            app.check_for_updates(false, cx);
        }
        #[cfg(debug_assertions)]
        crate::provider_limits::apply_simulated_limits(
            &mut app.accounts,
            &mut app.settings,
            &mut app.limits_used_today,
        );
        app
    }

    /// Slide in what a project switch brought, unless a swipe already had it in view.
    pub fn arrive<E: Styled + IntoElement + 'static>(
        &self,
        element: E,
        id: &'static str,
        distance: f32,
        stiffness: f32,
    ) -> AnyElement {
        let generation = self.project_switch_gen;
        if self.swiped_in {
            enter_from(element, (id, generation), 0.0, stiffness, 0.0).into_any_element()
        } else {
            let from = (generation, self.project_switch_dir);
            slide_in(element, id, from, distance, stiffness).into_any_element()
        }
    }

    // --- Lookups ----------------------------------------------------------------------------

    pub fn current(&self) -> Option<&PaperEntry> {
        self.workspace.as_ref()?.current()
    }

    pub fn current_mut(&mut self) -> Option<&mut PaperEntry> {
        let ws = self.workspace.as_mut()?;
        ws.papers.get_mut(ws.selected)
    }

    /// A paper of the open project. Results for other projects are saved but not shown.
    pub fn paper_mut(&mut self, id: &str) -> Option<&mut PaperEntry> {
        self.workspace.as_mut()?.paper_mut(id)
    }

    pub fn is_current(&self, paper_id: &str) -> bool {
        self.current().is_some_and(|e| e.paper.id == paper_id)
    }

    pub fn criteria(&self) -> &[Criterion] {
        self.workspace
            .as_ref()
            .map_or(&[], |ws| ws.criteria.as_slice())
    }

    // --- Saving and notices -----------------------------------------------------------------

    /// Unwrap a store result, telling the user when something was not saved. Callers save first
    /// and change what is on screen only when this returns a value.
    pub fn saved<T>(&mut self, result: locus_core::Result<T>, cx: &mut Context<Self>) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(e) => {
                self.show_notice(format!("Couldn't save. {e}"), None, None, cx);
                None
            }
        }
    }

    /// Persist the current `self.settings` unconditionally (used on slider/drag release after
    /// live-previewing changes directly on `self.settings`).
    pub fn persist_settings(&mut self, cx: &mut Context<Self>) {
        let result = self.store.save_settings(&self.settings);
        self.saved(result, cx);
    }

    pub fn update_settings(
        &mut self,
        change: impl FnOnce(&mut AppSettings),
        cx: &mut Context<Self>,
    ) {
        let mut next = self.settings.clone();
        change(&mut next);
        if next == self.settings {
            return;
        }
        let result = self.store.save_settings(&next);
        if self.saved(result, cx).is_some() {
            let tooltips_changed = next.show_tooltips != self.settings.show_tooltips;
            let motion_changed = next.disable_animations != self.settings.disable_animations;
            self.settings = next;
            if tooltips_changed {
                cx.set_global(crate::ui::UiPrefs {
                    show_tooltips: self.settings.show_tooltips,
                });
            }
            if motion_changed {
                cx.set_reduce_motion(self.settings.disable_animations);
            }
        }
        cx.notify();
    }

    /// Record that the user has explicitly chosen their primary provider so automatic
    /// first-run provider adoption never overrides it later.
    pub(crate) fn mark_provider_chosen(&mut self) {
        if !self.provider_chosen {
            self.provider_chosen = true;
            let _ = self.store.set_pref(PROVIDER_CHOSEN, "1");
        }
    }

    /// On a fresh library where no primary provider has been explicitly chosen yet, adopt the
    /// first connected non-API provider so the app does not claim the default provider is
    /// "signed out" while another account (for example Gemini/Antigravity or Local) is ready.
    pub(crate) fn maybe_auto_adopt_provider(&mut self, cx: &mut Context<Self>) {
        if self.provider_chosen {
            return;
        }
        let current = crate::ai_bridge::parse_provider(&self.settings.primary_provider)
            .unwrap_or(locus_ai::ProviderKind::Claude);
        if self.accounts.is_connected(current) {
            return;
        }
        const AUTO_ORDER: [locus_ai::ProviderKind; 4] = [
            locus_ai::ProviderKind::Claude,
            locus_ai::ProviderKind::Codex,
            locus_ai::ProviderKind::Antigravity,
            locus_ai::ProviderKind::Local,
        ];
        let Some(chosen) = AUTO_ORDER.into_iter().find(|&kind| {
            let conn = self.accounts.connection(kind);
            conn.is_connected() && conn.billing() != locus_ai::ProviderBilling::Api
        }) else {
            return;
        };
        let id = crate::ai_bridge::provider_id(chosen);
        if self.settings.primary_provider != id {
            self.update_settings(
                |s| {
                    s.primary_provider = id.to_string();
                    s.primary_model = None;
                },
                cx,
            );
        }
    }

    pub fn notice(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.show_notice(text, None, Some(Duration::from_millis(2_600)), cx);
    }

    pub fn notice_with(
        &mut self,
        text: impl Into<String>,
        action: NoticeAction,
        cx: &mut Context<Self>,
    ) {
        self.show_notice(text, Some(action), Some(Duration::from_secs(5)), cx);
    }

    /// Show a 5-second notice whose Undo action is bound to the current project and history slot.
    pub fn notice_settle_undo(
        &mut self,
        text: impl Into<String>,
        expected_paper_id: String,
        expected_settled_before: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(project_id) = self.workspace.as_ref().map(|ws| ws.project.id.clone()) else {
            self.notice(text, cx);
            return;
        };
        let history_pos = self.history_pos;
        self.show_notice(
            text,
            Some(NoticeAction::UndoSettle { history_pos }),
            Some(Duration::from_secs(5)),
            cx,
        );
        self.settle_undo_guard = Some(SettleUndoGuard {
            project_id,
            history_pos,
            expected_paper_id,
            expected_settled_before,
        });
    }

    /// `hide_after: None` leaves the notice up until it is dismissed or replaced.
    fn show_notice(
        &mut self,
        text: impl Into<String>,
        action: Option<NoticeAction>,
        hide_after: Option<Duration>,
        cx: &mut Context<Self>,
    ) {
        self.notice_id += 1;
        let id = self.notice_id;
        self.settle_undo_guard = None;
        self.notice_timer = None;
        let now = cx.background_executor().now();
        let in_island = self.current().is_some() && matches!(self.modal, ActiveModal::None);
        let paused = hide_after.is_some() && in_island && self.island_hovered;
        self.notice = Some(Notice {
            id,
            text: text.into(),
            action,
            duration: hide_after,
            remaining: hide_after,
            started_at: (hide_after.is_some() && !paused).then_some(now),
            paused,
            drain_gen: 0,
        });
        if let Some(delay) = hide_after
            && !paused
        {
            self.schedule_notice_dismiss(id, delay, cx);
        }
        cx.notify();
    }

    fn schedule_notice_dismiss(&mut self, id: u64, delay: Duration, cx: &mut Context<Self>) {
        self.notice_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |this, cx| {
                if this.notice_id == id && this.notice.as_ref().is_some_and(|n| !n.paused) {
                    this.notice = None;
                    this.notice_timer = None;
                    this.settle_undo_guard = None;
                    cx.notify();
                }
            });
        }));
    }

    /// Freeze or resume the active notice's countdown and draining fill on hover.
    pub fn set_notice_paused(&mut self, paused: bool, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let Some(notice) = self.notice.as_mut() else {
            return;
        };
        if notice.duration.is_none() || notice.paused == paused {
            return;
        }
        let id = notice.id;
        if paused {
            if let Some(started) = notice.started_at.take()
                && let Some(rem) = notice.remaining
            {
                notice.remaining = Some(rem.saturating_sub(now.saturating_duration_since(started)));
            }
            notice.paused = true;
            self.notice_timer = None;
        } else {
            let rem = notice.remaining.unwrap_or(Duration::ZERO);
            if rem.is_zero() {
                self.notice = None;
                self.notice_timer = None;
                self.settle_undo_guard = None;
                cx.notify();
                return;
            }
            notice.paused = false;
            notice.started_at = Some(now);
            notice.drain_gen += 1;
            self.schedule_notice_dismiss(id, rem, cx);
        }
        cx.notify();
    }

    pub fn dismiss_notice(&mut self, cx: &mut Context<Self>) {
        self.notice = None;
        self.notice_timer = None;
        self.settle_undo_guard = None;
        cx.notify();
    }

    /// Close the visible notice pill without clearing `settle_undo_guard` before its action runs.
    pub(crate) fn clear_notice_for_action(&mut self, cx: &mut Context<Self>) {
        self.notice = None;
        self.notice_timer = None;
        cx.notify();
    }

    // --- Selection --------------------------------------------------------------------------

    /// The papers on screen in list order: active ones, then settled ones if they are showing.
    pub fn visible_papers(&self) -> Vec<usize> {
        self.list_rows()
            .into_iter()
            .filter_map(|row| match row {
                ListRow::Paper(idx) => Some(idx),
                _ => None,
            })
            .collect()
    }

    pub fn select_paper(&mut self, idx: usize, cx: &mut Context<Self>) {
        let Some(ws) = &mut self.workspace else {
            return;
        };
        if idx >= ws.papers.len() {
            return;
        }
        ws.selected = idx;
        let id = ws.papers[idx].paper.id.clone();
        // With nothing picked, a Shift-click reaches from whatever is open.
        if self.selected_papers.is_empty() {
            self.selection_anchor = None;
        }
        if self.is_flashing(&id) {
            self.stay_on_decided_paper();
        }
        self.update_settings(|s| s.last_paper_id = Some(id), cx);
        self.reset_paper_view(cx);
    }

    /// Start the selected paper from the top, with nothing carried over from the last one.
    pub fn reset_paper_view(&mut self, cx: &mut Context<Self>) {
        self.commit_note(cx);
        self.reason_menu_open = false;
        self.share_menu_open = false;
        self.paper_menu = None;
        self.citation_context_menu = None;
        self.chat_context = None;
        self.reading_return = None;
        self.scrolling = None;
        self.pulse = 0;
        self.refresh_criterion_times();
        self.expanded_criteria.clear();
        self.clear_lens_swipe();
        self.drop_lens_entrance();
        self.model_menu = None;
        if self.tutorial_step() == Some(crate::tutorial::TourStep::Compare) {
            let on_mendez = self
                .current()
                .zip(self.tutorial.as_ref())
                .is_some_and(|(e, t)| e.paper.id == t.record.paper_ids[2]);
            if !on_mendez {
                self.hide_tutorial_notes(cx);
            }
        }
        self.dual_lens = DualViewLens::Both;
        self.chat_slot = ScreenerSlot::Primary;
        self.drag = None;
        self.text_sel = None;
        self.over_text = false;
        self.flag_cursor.clear();
        for scroll in [
            &self.pdf_scroll,
            &self.criteria_scrolls[0],
            &self.criteria_scrolls[1],
            &self.criteria_scrolls[2],
            &self.flags_scroll,
        ] {
            scroll.set_offset(point(px(0.), px(0.)));
        }
        // A new handle starts at the top, where the summary is, from the first frame.
        self.chat_scroll = ScrollHandle::new();
        self.show_opening_citation();
        self.load_papers(cx);
        self.refresh_find(cx);
        self.draw_visible_pages(cx);
        cx.notify();
    }

    pub fn step_paper(&mut self, delta: isize, cx: &mut Context<Self>) {
        let shown = self.visible_papers();
        let Some(ws) = &self.workspace else {
            return;
        };
        let selected = ws.selected;
        let next = match shown.iter().position(|&i| i == selected) {
            Some(at) => shown.get(at.saturating_add_signed(delta)).copied(),
            // The selected paper is hidden, for example just settled. Go on from its place.
            None => {
                let order = ws.ordered(self.list_sort);
                let at = order.iter().position(|&i| i == selected).unwrap_or(0);
                let visible = |i: &&usize| shown.contains(i);
                if delta > 0 {
                    order.iter().skip(at + 1).find(visible).or(shown.last())
                } else {
                    order[..at].iter().rev().find(visible).or(shown.first())
                }
                .copied()
            }
        };
        if let Some(next) = next
            && next != selected
        {
            self.select_paper(next, cx);
            self.scroll_list_to(next);
        }
    }

    fn scroll_list_to(&self, idx: usize) {
        let rows = self.list_rows();
        let Some(row) = rows.iter().position(|r| *r == ListRow::Paper(idx)) else {
            return;
        };
        let top_pad = px(crate::sidebar::TOP_FADE_H);
        let bottom_pad = px(crate::sidebar::FADE_H);
        let vp = self.list_state.viewport_bounds();
        if vp.size.height > px(0.)
            && let Some(item) = self.list_state.bounds_for_item(row)
        {
            if item.top() < vp.top() + top_pad {
                self.list_state.scroll_by(item.top() - (vp.top() + top_pad));
            } else if item.bottom() > vp.bottom() - bottom_pad {
                self.list_state
                    .scroll_by(item.bottom() - (vp.bottom() - bottom_pad));
            }
            return;
        }
        let before_top = self.list_state.logical_scroll_top().item_ix;
        self.list_state.scroll_to_reveal_item(row);
        if row <= before_top && row > 0 {
            self.list_state.scroll_by(-top_pad);
        } else if row > before_top {
            self.list_state.scroll_by(bottom_pad);
        }
    }

    /// Bring the list's cached row heights up to date with what is about to be drawn.
    pub fn sync_list(&mut self) {
        self.prune_selection();
        let rows = self.list_rows();
        if rows != self.list_rows {
            let same = |(a, b): &(&ListRow, &ListRow)| a == b;
            let head = self.list_rows.iter().zip(&rows).take_while(same).count();
            let tail = self.list_rows[head..]
                .iter()
                .rev()
                .zip(rows[head..].iter().rev())
                .take_while(same)
                .count();
            self.list_state
                .splice(head..self.list_rows.len() - tail, rows.len() - head - tail);
            self.list_rows = rows;
        }
        if self.measured_density != self.row_density {
            self.measured_density = self.row_density;
            self.list_state.remeasure();
        }
    }

    // --- Acting on several papers -----------------------------------------------------------

    /// Let go of papers that were removed, moved, or left behind with their project.
    fn prune_selection(&mut self) {
        let ws = &self.workspace;
        let held = |id: &String| ws.as_ref().is_some_and(|ws| ws.paper(id).is_some());
        self.selected_papers.retain(held);
        if !self.selection_anchor.as_ref().is_some_and(held) {
            self.selection_anchor = None;
        }
    }

    pub fn clear_multi_select(&mut self, cx: &mut Context<Self>) {
        self.selected_papers.clear();
        self.selection_anchor = None;
        cx.notify();
    }

    /// The picked papers in list order, with any the list is hiding after the rest.
    pub fn selected_in_order(&self) -> Vec<String> {
        let Some(ws) = &self.workspace else {
            return Vec::new();
        };
        let mut order = self.visible_papers();
        let hidden: Vec<usize> = (0..ws.papers.len())
            .filter(|i| !order.contains(i))
            .collect();
        order.extend(hidden);
        order
            .into_iter()
            .map(|i| &ws.papers[i].paper.id)
            .filter(|id| self.selected_papers.contains(*id))
            .cloned()
            .collect()
    }

    /// Whether every picked paper passes `test`.
    pub fn all_selected(&self, test: impl Fn(&PaperEntry) -> bool) -> bool {
        self.workspace.as_ref().is_some_and(|ws| {
            ws.papers
                .iter()
                .filter(|e| self.selected_papers.contains(&e.paper.id))
                .all(test)
        })
    }

    /// Pin every picked paper, or unpin them all if they already are.
    pub fn bulk_pin_selected(&mut self, cx: &mut Context<Self>) {
        let ids = self.selected_in_order();
        if ids.is_empty() {
            return;
        }
        let pinned = !self.all_selected(|e| e.paper.pinned);
        self.hovered_paper = None;
        self.pin_motion = None;
        let mut count = 0;
        for id in ids {
            if self.paper_mut(&id).is_none_or(|e| e.paper.pinned == pinned) {
                continue;
            }
            let result = self.store.set_paper_pinned(&id, pinned);
            if self.saved(result, cx).is_none() {
                return;
            }
            if let Some(entry) = self.paper_mut(&id) {
                entry.paper.pinned = pinned;
                count += 1;
            }
        }
        let done = if pinned { "Pinned" } else { "Unpinned" };
        self.notice(format!("{done} {}", papers_word(count)), cx);
        self.clear_multi_select(cx);
    }

    /// Settle every picked paper, or reopen them all if they are all settled.
    pub fn bulk_settle_selected(&mut self, cx: &mut Context<Self>) {
        let ids = self.selected_in_order();
        if ids.is_empty() {
            return;
        }
        let settled = !self.all_selected(|e| e.paper.settled);
        let (changed, complete) = self.set_settled_batch(&ids, settled, cx);
        if !changed.is_empty()
            && let Some(ws) = &mut self.workspace
        {
            ws.history.record(HistoryEntry {
                paper_id: batch_key(&changed),
                decision: ReviewerDecision::default(),
                settled: !settled,
            });
            self.history_pos = self.history_pos.wrapping_add(1);
        }
        // A failed save has said so, and the papers stay picked to try again.
        if complete {
            let done = if settled { "Settled" } else { "Reopened" };
            let text = format!("{done} {}", papers_word(changed.len()));
            if settled && !changed.is_empty() {
                self.notice_settle_undo(text, batch_key(&changed), false, cx);
            } else {
                self.notice(text, cx);
            }
            self.clear_multi_select(cx);
        }
    }

    /// Queue the given linked papers for re-analysis without altering any human decisions.
    pub fn analyze_papers(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let ids: Vec<String> = ids
            .into_iter()
            .filter(|id| {
                self.workspace
                    .as_ref()
                    .and_then(|ws| ws.paper(id))
                    .is_some_and(|e| !e.paper.file_path.is_empty() && e.job.is_none())
            })
            .collect();
        if ids.is_empty() {
            self.notice("No linked PDFs ready to analyze", cx);
            return;
        }
        if !self
            .workspace
            .as_ref()
            .is_some_and(|ws| ws.has_approved_criteria())
        {
            self.notice_with(
                "Approve at least one criterion first.",
                NoticeAction::EditProtocol,
                cx,
            );
            return;
        }
        let prev_selected = self.workspace.as_ref().map(|ws| ws.selected);
        let mut queued = 0;
        for (idx, id) in ids.into_iter().enumerate() {
            self.analyze_paper(&id, cx);
            let started = self
                .workspace
                .as_ref()
                .and_then(|ws| ws.paper(&id))
                .is_some_and(|e| e.job.is_some());
            if !started {
                if idx == 0 {
                    if let Some(prev) = prev_selected {
                        self.select_paper(prev, cx);
                    }
                    return;
                }
                continue;
            }
            queued += 1;
        }
        if let Some(prev) = prev_selected {
            self.select_paper(prev, cx);
        }
        if queued > 0 {
            self.notice(format!("Queued {} for analysis", papers_word(queued)), cx);
        }
    }

    pub fn bulk_analyze_selected(&mut self, cx: &mut Context<Self>) {
        let ids = self.selected_in_order();
        if ids.is_empty() {
            return;
        }
        self.clear_multi_select(cx);
        self.analyze_papers(ids, cx);
    }

    /// Exclude every picked paper with no specific exclusion criterion (undoable).
    pub fn bulk_exclude_selected(&mut self, cx: &mut Context<Self>) {
        let ids = self.selected_in_order();
        if ids.is_empty() {
            return;
        }
        let mut count = 0;
        for id in ids {
            let Some(entry) = self.workspace.as_ref().and_then(|ws| ws.paper(&id)) else {
                continue;
            };
            if entry.paper.user_decision == Some(Decision::Exclude)
                && entry.paper.user_exclusion_criterion_id.is_none()
                && entry.paper.exclusion_reason_cleared
            {
                continue;
            }
            let mut new = entry.reviewer_decision();
            new.decision = Some(Decision::Exclude);
            new.exclusion_criterion_id = None;
            if !self.write_decision(&id, new, cx) {
                return;
            }
            count += 1;
        }
        if count > 0 {
            self.notice(format!("Excluded {}", papers_word(count)), cx);
        }
        self.clear_multi_select(cx);
    }

    /// Returns the papers that changed, and whether every save worked.
    fn set_settled_batch(
        &mut self,
        ids: &[String],
        settled: bool,
        cx: &mut Context<Self>,
    ) -> (Vec<String>, bool) {
        // As for one paper: a row still confirming a decision would now say the wrong thing.
        if ids.iter().any(|id| self.is_flashing(id)) {
            self.row_flash = None;
        } else {
            self.finish_row_flash(cx);
        }
        let mut changed = Vec::new();
        for id in ids {
            if self
                .paper_mut(id)
                .is_none_or(|e| e.paper.settled == settled)
            {
                continue;
            }
            if !self.set_settled(id, settled, cx) {
                return (changed, false);
            }
            changed.push(id.clone());
        }
        (changed, true)
    }

    fn step_batch(
        &mut self,
        step: HistoryStep,
        record: HistoryEntry,
        ids: &[String],
        cx: &mut Context<Self>,
    ) {
        let (changed, complete) = self.set_settled_batch(ids, record.settled, cx);
        if !complete {
            return;
        }
        let what = if (step == HistoryStep::Undo) != record.settled {
            "Settle"
        } else {
            "Reopen"
        };
        let done = match step {
            HistoryStep::Undo => "undone",
            HistoryStep::Redo => "redone",
        };
        if let Some(ws) = &mut self.workspace {
            let settled = !record.settled;
            ws.history.commit(step, HistoryEntry { settled, ..record });
            self.history_pos = self.history_pos.wrapping_add(1);
        }
        let count = papers_word(changed.len());
        self.notice(format!("{what} of {count} {done}"), cx);
    }

    // --- Decisions --------------------------------------------------------------------------

    pub fn decide(&mut self, decision: Decision, cx: &mut Context<Self>) {
        // A screener typing ahead of the animation is already on the next paper.
        self.finish_row_flash(cx);
        let Some(entry) = self.current() else {
            return;
        };
        let mut new = entry.reviewer_decision();
        if new.decision == Some(decision) {
            return;
        }
        new.decision = Some(decision);
        // Never silently stamp the AI's exclusion criterion as the reviewer's own reason.
        // Changing away from a prior decision always starts with `None`; picking a reason is explicit.
        new.exclusion_criterion_id = None;
        let id = entry.paper.id.clone();
        let was_settled = entry.paper.settled;
        let slot = self.active_slot(&id);
        if self.write_decision(&id, new, cx) {
            self.tutorial_saw_decision();
            self.flash_decision(id, decision, was_settled, slot, cx);
        }
    }

    pub fn is_flashing(&self, paper_id: &str) -> bool {
        self.row_flash
            .as_ref()
            .is_some_and(|flash| flash.paper_id == paper_id)
    }

    /// Where a paper stands among the active rows.
    pub fn active_slot(&self, paper_id: &str) -> Option<usize> {
        let ws = self.workspace.as_ref()?;
        self.active_rows()
            .into_iter()
            .position(|i| ws.papers[i].paper.id == paper_id)
    }

    fn flash_decision(
        &mut self,
        paper_id: String,
        decision: Decision,
        was_settled: bool,
        slot: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let settles = !was_settled
            && self
                .workspace
                .as_ref()
                .and_then(|ws| ws.paper(&paper_id))
                .is_some_and(|e| e.paper.settled);
        let kind = FlashKind::Decided(decision);
        self.start_flash(paper_id, kind, settles, slot, settles, cx);
    }

    fn start_flash(
        &mut self,
        paper_id: String,
        kind: FlashKind,
        settles: bool,
        slot: Option<usize>,
        advance: bool,
        cx: &mut Context<Self>,
    ) {
        let (hold, exit) = match kind {
            FlashKind::Decided(_) => (FLASH_FILL, Some(FLASH_EXIT)),
            FlashKind::Settle(SettleMotion::Settling) => (SETTLE_FILL, Some(FLASH_EXIT)),
            FlashKind::Settle(SettleMotion::Reopening) => (REOPEN_RISE, None),
        };
        self.flash_serial += 1;
        let serial = self.flash_serial;
        self.row_flash = Some(RowFlash {
            paper_id,
            kind,
            settles,
            phase: FlashPhase::Filling,
            slot,
            advance,
            serial,
        });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(hold).await;
            if let Some(exit) = exit {
                let _ = this.update(cx, |this, cx| {
                    if let Some(flash) = &mut this.row_flash
                        && flash.serial == serial
                    {
                        flash.phase = FlashPhase::Exiting;
                        cx.notify();
                    }
                });
                cx.background_executor().timer(exit).await;
            }
            let _ = this.update(cx, |this, cx| {
                if this.row_flash.as_ref().is_some_and(|f| f.serial == serial) {
                    this.finish_row_flash(cx);
                }
            });
        })
        .detach();
    }

    /// Let the flashing row go now. A decided paper that settled hands the selection to the
    /// next one, unless the reviewer is still working on it.
    pub fn finish_row_flash(&mut self, cx: &mut Context<Self>) {
        let Some(flash) = &self.row_flash else {
            return;
        };
        let busy = self.note_editor.is_some()
            || self.reason_menu_open
            || self.drag.is_some()
            || !matches!(self.modal, ActiveModal::None);
        let next = (flash.advance && !busy && self.is_current(&flash.paper_id))
            .then(|| self.paper_after_flash())
            .flatten();
        self.row_flash = None;
        cx.notify();
        if let Some(next) = next {
            self.select_paper(next, cx);
            self.scroll_list_to(next);
        }
    }

    /// The active paper below the decided one, or else above it.
    fn paper_after_flash(&self) -> Option<usize> {
        let selected = self.workspace.as_ref()?.selected;
        let active: Vec<usize> = self
            .list_rows()
            .into_iter()
            .map_while(|row| match row {
                ListRow::Paper(idx) => Some(idx),
                _ => None,
            })
            .collect();
        let at = active.iter().position(|&i| i == selected)?;
        active.get(at + 1).or(active[..at].last()).copied()
    }

    pub fn stay_on_decided_paper(&mut self) {
        if let Some(flash) = &mut self.row_flash {
            flash.advance = false;
        }
    }

    /// Kept as a no-op for external callers; the Dynamic Island itself morphs to the decision.
    pub fn notice_decision(&mut self, _decision: Decision, _cx: &mut Context<Self>) {}

    /// Record why the current paper is excluded. `None` is an exclusion on no criterion.
    pub fn set_exclusion_reason(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.reason_menu_open = false;
        self.stay_on_decided_paper();
        cx.notify();
        let Some(entry) = self
            .current()
            .filter(|e| e.paper.user_decision == Some(Decision::Exclude))
        else {
            return;
        };
        let mut new = entry.reviewer_decision();
        if new.exclusion_criterion_id == id {
            return;
        }
        new.exclusion_criterion_id = id;
        let paper_id = entry.paper.id.clone();
        self.write_decision(&paper_id, new, cx);
    }

    pub fn clear_decision(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.current() else {
            return;
        };
        let new = ReviewerDecision {
            note: entry.paper.user_note.clone(),
            ..Default::default()
        };
        let id = entry.paper.id.clone();
        if self.write_decision(&id, new, cx) {
            self.notice("Decision cleared", cx);
        }
    }

    /// Settle or reopen a paper by hand, remembered for undo. Returns whether it changed.
    pub fn change_settled(
        &mut self,
        paper_id: &str,
        settled: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        // A row still confirming this paper's decision would now be saying the wrong thing.
        if self.is_flashing(paper_id) {
            self.row_flash = None;
        } else {
            self.finish_row_flash(cx);
        }
        let Some(entry) = self.workspace.as_ref().and_then(|ws| ws.paper(paper_id)) else {
            return false;
        };
        if entry.paper.settled == settled {
            return false;
        }
        let replaced = HistoryEntry {
            paper_id: paper_id.to_string(),
            decision: entry.reviewer_decision(),
            settled: !settled,
        };
        let slot = self.active_slot(paper_id);
        if !self.set_settled(paper_id, settled, cx) {
            return false;
        }
        if let Some(ws) = &mut self.workspace {
            ws.history.record(replaced);
            self.history_pos = self.history_pos.wrapping_add(1);
        }
        self.play_settle(paper_id, settled, slot, cx);
        true
    }

    /// `slot` is where the row stood among the active ones before it changed.
    fn play_settle(
        &mut self,
        paper_id: &str,
        settled: bool,
        slot: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let motion = if settled {
            // A row that was not on screen among the active ones has nowhere to drop from.
            if slot.is_none() {
                return;
            }
            SettleMotion::Settling
        } else {
            SettleMotion::Reopening
        };
        let id = paper_id.to_string();
        let kind = FlashKind::Settle(motion);
        self.start_flash(id, kind, settled, slot.filter(|_| settled), false, cx);
    }

    /// Undo or redo the last change to a decision, a note or what is settled.
    pub fn step_history(&mut self, step: HistoryStep, cx: &mut Context<Self>) {
        let record = loop {
            let Some(ws) = &mut self.workspace else {
                return;
            };
            let Some(record) = ws.history.peek(step).cloned() else {
                let nothing = match step {
                    HistoryStep::Undo => "Nothing to undo",
                    HistoryStep::Redo => "Nothing to redo",
                };
                self.notice(nothing, cx);
                return;
            };
            let known = match batch_ids(&record.paper_id) {
                Some(ids) => ids.iter().any(|id| ws.paper(id).is_some()),
                None => ws.paper(&record.paper_id).is_some(),
            };
            if known {
                break record;
            }
            ws.history.forget(&record.paper_id);
            self.history_pos = self.history_pos.wrapping_add(1);
        };
        if let Some(ids) = batch_ids(&record.paper_id) {
            self.step_batch(step, record, &ids, cx);
            return;
        }
        let id = record.paper_id.clone();
        let Some(entry) = self.paper_mut(&id) else {
            return;
        };
        let current = HistoryEntry {
            paper_id: id.clone(),
            decision: entry.reviewer_decision(),
            settled: entry.paper.settled,
        };
        let decided = current.decision != record.decision;
        let what = if decided {
            changed_part(&current.decision, &record.decision)
        } else if (step == HistoryStep::Undo) != record.settled {
            "Settle"
        } else {
            "Reopen"
        };
        if decided {
            let result = self.store.update_paper_user_decision(&id, &record.decision);
            if self.saved(result, cx).is_none() {
                return;
            }
            if self.is_flashing(&id) {
                self.row_flash = None;
            }
            if let Some(entry) = self.paper_mut(&id) {
                entry.apply_reviewer_decision(record.decision);
            }
        }
        if current.settled != record.settled {
            let slot = self.active_slot(&id);
            if !self.set_settled(&id, record.settled, cx) {
                return;
            }
            self.play_settle(&id, record.settled, slot, cx);
        }
        if let Some(ws) = &mut self.workspace {
            ws.history.commit(step, current);
            self.history_pos = self.history_pos.wrapping_add(1);
        }
        // Show the paper whose decision just changed.
        if decided && !self.is_current(&id) {
            let at = self
                .workspace
                .as_ref()
                .and_then(|ws| ws.papers.iter().position(|e| e.paper.id == id));
            if let Some(at) = at {
                self.select_paper(at, cx);
                self.scroll_list_to(at);
            }
        }
        let done = match step {
            HistoryStep::Undo => "undone",
            HistoryStep::Redo => "redone",
        };
        self.notice(format!("{what} {done}"), cx);
        cx.notify();
    }

    /// Save a decision, then show it.
    ///
    /// Including or excluding settles the paper. Unsure leaves it in the active list to be
    /// revisited.
    pub fn write_decision(
        &mut self,
        paper_id: &str,
        new: ReviewerDecision,
        cx: &mut Context<Self>,
    ) -> bool {
        let result = self.store.update_paper_user_decision(paper_id, &new);
        let Some(replaced) = self.saved(result, cx) else {
            return false;
        };
        cx.notify();
        let decided = replaced.decision != new.decision;
        // A row still confirming an earlier decision would now be saying the wrong thing.
        if decided && self.is_flashing(paper_id) {
            self.row_flash = None;
        }
        let changed = replaced != new;
        let Some(entry) = self.paper_mut(paper_id) else {
            return true;
        };
        let was_settled = entry.paper.settled;
        let settled = if decided {
            matches!(new.decision, Some(Decision::Include | Decision::Exclude))
        } else {
            was_settled
        };
        entry.apply_reviewer_decision(new);
        if (changed || settled != was_settled)
            && let Some(ws) = &mut self.workspace
        {
            ws.history.record(HistoryEntry {
                paper_id: paper_id.to_string(),
                decision: replaced,
                settled: was_settled,
            });
            self.history_pos = self.history_pos.wrapping_add(1);
        }
        if settled != was_settled {
            self.set_settled(paper_id, settled, cx);
        }
        true
    }

    // --- Export -----------------------------------------------------------------------------

    #[cfg(test)]
    pub fn copy_covidence_note(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.current().map(|e| e.paper.id.clone()) else {
            return;
        };
        self.copy_covidence_note_of(&id, cx);
    }

    pub fn copy_covidence_note_of(&mut self, paper_id: &str, cx: &mut Context<Self>) {
        let Some(ws) = &self.workspace else {
            return;
        };
        let Some(entry) = ws.paper(paper_id) else {
            return;
        };
        let note = covidence_note(ws, entry);
        cx.write_to_clipboard(ClipboardItem::new_string(note));
        self.note_copied = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1_600))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.note_copied = false;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn copy_diagnostic_report(&mut self, cx: &mut Context<Self>) {
        match locus_core::build_redacted_diagnostic_report(env!("CARGO_PKG_VERSION"), &self.store) {
            Ok(report) => {
                cx.write_to_clipboard(ClipboardItem::new_string(report));
                self.notice("Diagnostic report copied (redacted)", cx);
            }
            Err(e) => self.notice(format!("Couldn't build diagnostic report. {e}"), cx),
        }
    }

    pub fn show_backups(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = self.store.backup_dir() else {
            self.notice("Backups aren't available for demo or in-memory sessions", cx);
            return;
        };
        if self.store.list_backups().map_or(true, |b| b.is_empty()) {
            let _ = self
                .store
                .create_rolling_backup(locus_core::DEFAULT_MAX_BACKUPS);
        }
        self.open_folder_in_file_manager(&dir, cx);
    }

    /// Whether AI verdicts, quotes, suggestions, and chat answers are hidden for this paper.
    pub fn ai_hidden_for(&self, paper_id: &str) -> bool {
        let Some(ws) = &self.workspace else {
            return false;
        };
        ws.paper(paper_id)
            .is_some_and(|entry| ws.is_blinded(entry, &self.revealed_ai_papers))
    }

    fn install_reopened_session(&mut self, reopened: Session, cx: &mut Context<Self>) {
        self.store = reopened.store;
        self.settings = reopened.settings;
        self.projects = reopened.projects;
        self.workspace = reopened.workspace;
        self.reviewlens_file = reopened.reviewlens_file;
        self.tutorial_dir = reopened.tutorial_dir;
        self.db_recovery = None;
        self.revealed_ai_papers.clear();
        self.selected_papers.clear();
        self.paper_menu = None;
        self.list_menu = None;
        self.refresh_criterion_times();
        self.show_opening_citation();
        self.load_papers(cx);
    }

    pub fn retry_open_library(&mut self, cx: &mut Context<Self>) {
        let Some(info) = self.db_recovery.clone() else {
            return;
        };
        let reopened = Session::open(&crate::cli::WorkspaceSource::Database(info.db_path));
        if let Some(err) = reopened.db_open_error {
            self.db_recovery = Some(err);
            self.notice("Still couldn't open library.", cx);
            cx.notify();
            return;
        }
        self.install_reopened_session(reopened, cx);
        self.notice("Library opened", cx);
        cx.notify();
    }

    pub fn restore_latest_backup_and_reopen(&mut self, cx: &mut Context<Self>) {
        let Some(info) = self.db_recovery.clone() else {
            return;
        };
        if let Err(e) = info.restore_latest_backup() {
            self.notice(format!("Couldn't restore backup. {e}"), cx);
            return;
        }
        let reopened = Session::open(&crate::cli::WorkspaceSource::Database(info.db_path));
        if let Some(err) = reopened.db_open_error {
            self.db_recovery = Some(err);
            self.notice("Restored backup, but couldn't open library.", cx);
            cx.notify();
            return;
        }
        self.install_reopened_session(reopened, cx);
        self.notice("Library restored from backup", cx);
        cx.notify();
    }

    pub fn show_recovery_backups_folder(&mut self, cx: &mut Context<Self>) {
        let Some(info) = self.db_recovery.as_ref() else {
            return;
        };
        let parent = info
            .db_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."));
        let backups_dir = parent.join("backups");
        let target = if backups_dir.is_dir() {
            backups_dir
        } else {
            parent.to_path_buf()
        };
        self.open_folder_in_file_manager(&target, cx);
    }

    pub fn dismiss_db_recovery(&mut self, cx: &mut Context<Self>) {
        self.db_recovery = None;
        cx.notify();
    }

    fn render_db_recovery(&self, info: &DbRecoveryInfo, t: Palette, cx: &mut Context<Self>) -> AnyElement {
        let has_backup = info.latest_backup().is_some();
        let mut primary_or_backups: Vec<AnyElement> = Vec::new();
        if info.is_corrupt && has_backup {
            primary_or_backups.push(
                crate::ui::button(
                    "db-restore-backup",
                    "Restore latest backup",
                    crate::ui::ButtonKind::Primary,
                    t,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.restore_latest_backup_and_reopen(cx);
                }))
                .into_any_element(),
            );
            primary_or_backups.push(
                crate::ui::button(
                    "db-retry-open",
                    "Retry",
                    crate::ui::ButtonKind::Secondary,
                    t,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.retry_open_library(cx);
                }))
                .into_any_element(),
            );
        } else {
            primary_or_backups.push(
                crate::ui::button(
                    "db-retry-open",
                    "Retry",
                    crate::ui::ButtonKind::Primary,
                    t,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.retry_open_library(cx);
                }))
                .into_any_element(),
            );
        }
        primary_or_backups.push(
            crate::ui::button(
                "db-show-backups",
                "Show backups folder",
                crate::ui::ButtonKind::Secondary,
                t,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.show_recovery_backups_folder(cx);
            }))
            .into_any_element(),
        );
        div()
            .id("db-recovery-overlay")
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(t.window_solid)
            .p(px(24.))
            .child(
                div()
                    .w(px(460.))
                    .max_w_full()
                    .rounded(px(12.))
                    .bg(t.card_bg)
                    .border(px(0.5))
                    .border_color(t.island_ring)
                    .p(px(24.))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(
                        div()
                            .text_size(crate::ui::ui_px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.text)
                            .child("Couldn't open your library"),
                    )
                    .child(
                        div()
                            .text_size(crate::ui::ui_px(13.))
                            .line_height(crate::ui::ui_px(19.))
                            .text_color(t.text_secondary)
                            .child(info.error.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .pt(px(4.))
                            .children(primary_or_backups)
                            .child(
                                crate::ui::button(
                                    "db-continue-temp",
                                    "Continue in temporary mode",
                                    crate::ui::ButtonKind::Quiet,
                                    t,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.dismiss_db_recovery(cx);
                                })),
                            ),
                    ),
            )
            .into_any_element()
    }

    pub fn export_csv(&mut self, cx: &mut Context<Self>) {
        let Some(ws) = &self.workspace else {
            return;
        };
        let csv = match project_csv(ws) {
            Ok(csv) => csv,
            Err(e) => {
                self.notice(format!("Couldn't export. {e}"), cx);
                return;
            }
        };
        let folder = std::env::home_dir()
            .map(|home| home.join("Documents"))
            .filter(|dir| dir.is_dir())
            .unwrap_or_else(std::env::temp_dir);
        let name = format!("{}.csv", ws.project.name.replace(['/', ':', '\\'], "-"));
        let chosen = cx.prompt_for_new_path(&folder, Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            let written = cx
                .background_executor()
                .spawn(async move { std::fs::write(path, csv) })
                .await;
            let _ = this.update(cx, |this, cx| match written {
                Ok(()) => this.notice("Exported CSV", cx),
                Err(e) => this.notice(format!("Couldn't export. {e}"), cx),
            });
        })
        .detach();
    }

    // --- Appearance -------------------------------------------------------------------------

    pub fn set_theme(
        &mut self,
        preference: ThemePreference,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.theme_override = None;
        self.update_settings(|s| s.theme_mode = preference, cx);
        self.apply_theme(window, cx);
    }

    pub fn toggle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = if self.theme_mode.is_dark() {
            ThemePreference::Light
        } else {
            ThemePreference::Dark
        };
        self.set_theme(next, window, cx);
    }

    pub fn effective_appearance(&self) -> &locus_core::AppearanceSettings {
        &self.settings.appearance
    }

    pub fn active_font_family(&self) -> gpui::SharedString {
        self.effective_appearance()
            .font_family
            .clone()
            .unwrap_or_else(|| DEFAULT_FONT_FAMILY.to_string())
            .into()
    }

    pub fn apply_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let preference = self.theme_override.unwrap_or(self.settings.theme_mode);
        self.theme_mode = ThemeMode::resolve(preference, window.appearance());
        let appearance = self.effective_appearance().clone();
        self.palette = Palette::build(self.theme_mode, &appearance);
        let material = if self.palette.glass_active {
            gpui::WindowBackgroundAppearance::Blurred
        } else {
            gpui::WindowBackgroundAppearance::Opaque
        };
        if self.last_window_material != Some(material) {
            window.set_background_appearance(material);
            self.last_window_material = Some(material);
        }
        let text_scale =
            f32::from(locus_core::sanitize_text_scale_pct(appearance.text_scale_pct)) / 100.0;
        let font = self.active_font_family();
        sync_component_theme(self.theme_mode, self.palette, font, text_scale, window, cx);
        cx.set_reduce_motion(self.settings.disable_animations);
        self.list_state.remeasure();
        cx.notify();
    }

    /// Current UI text scale factor (1.0 at 100%, clamped 0.8..=1.5).
    pub fn ui_text_scale(&self) -> f32 {
        f32::from(locus_core::sanitize_text_scale_pct(
            self.settings.appearance.text_scale_pct,
        )) / 100.0
    }

    pub fn set_text_size(&mut self, pct: i32, window: &mut Window, cx: &mut Context<Self>) {
        let clamped = pct.clamp(
            i32::from(locus_core::MIN_TEXT_SCALE_PCT),
            i32::from(locus_core::MAX_TEXT_SCALE_PCT),
        ) as u16;
        if clamped == self.settings.appearance.text_scale_pct {
            return;
        }
        self.update_settings(|s| s.appearance.text_scale_pct = clamped, cx);
        let rem = px(16.0 * f32::from(clamped) / 100.0);
        gpui_component::Theme::update(cx, |theme| {
            theme.font_size = rem;
        });
        window.set_rem_size(rem);
        self.list_state.remeasure();
        cx.notify();
    }

    pub fn step_text_size(&mut self, delta: i32, window: &mut Window, cx: &mut Context<Self>) {
        let current = i32::from(locus_core::sanitize_text_scale_pct(
            self.settings.appearance.text_scale_pct,
        ));
        self.set_text_size(current + delta, window, cx);
    }

    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_hidden = !self.sidebar_hidden;
        self.dismiss_rail_menus();
        self.paper_drag = None;
        let value = if self.sidebar_hidden { "yes" } else { "no" };
        let result = self.store.set_pref(SIDEBAR_HIDDEN, value);
        self.saved(result, cx);
        cx.notify();
    }

    pub fn toggle_right_sidebar(&mut self, cx: &mut Context<Self>) {
        self.right_sidebar_hidden = !self.right_sidebar_hidden;
        let hidden = self.right_sidebar_hidden;
        self.update_settings(|s| s.right_sidebar_collapsed = hidden, cx);
        cx.notify();
    }

    /// Show a tab because the app needs it. The reviewer's own choice stays saved.
    pub fn show_tab(&mut self, tab: RightTab, cx: &mut Context<Self>) {
        if tab != self.right_tab {
            let side = if tab.index() > self.right_tab.index() {
                1.0
            } else {
                -1.0
            };
            self.enter_rail(side * 22.0, 460.0, 1.0);
            // A tab opened later shows the result as it is.
            self.analysis.reveal = None;
        }
        self.right_tab = tab;
        cx.notify();
    }

    /// Bring the rail's body in again from `from`.
    pub fn enter_rail(&mut self, from: f32, stiffness: f32, fade: f32) {
        self.rail_enter = RailEnter {
            generation: self.rail_enter.generation + 1,
            from,
            stiffness,
            fade,
        };
    }

    /// Note how far the open paper's analysis has come. One that ends in view is revealed;
    /// a paper that comes into view already analyzed is just shown.
    fn watch_analysis(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let entry = self.workspace.as_ref().and_then(|ws| ws.current());
        let paper_id = entry.map_or("", |e| e.paper.id.as_str());
        let steps = entry.and_then(|e| match &e.job {
            Some(PaperJob::Analyzing { steps }) => Some(steps),
            _ => None,
        });
        let watch = &mut self.analysis;
        if watch.paper_id != paper_id {
            watch.paper_id = paper_id.to_string();
            watch.seen_steps = steps.map_or(0, Vec::len);
            watch.seen_reply_steps = self.replies.get(paper_id).map_or(0, |r| r.steps.len());
            watch.steps = steps.cloned();
            watch.reveal = None;
            return;
        }
        if entry.is_some_and(|e| e.job.is_some()) {
            watch.reveal = None;
        } else if let Some(before) = watch.steps.take() {
            watch.serial += 1;
            watch.reveal = Some(Reveal {
                serial: watch.serial,
                started: now,
                steps: before,
            });
        }
        if watch.steps.is_none() && steps.is_some() {
            // A new run, whose steps all arrive in view.
            watch.seen_steps = 0;
        }
        if watch.steps.as_ref() != steps {
            watch.steps = steps.cloned();
        }
        let revealing = watch
            .reveal
            .as_ref()
            .is_some_and(|r| now.duration_since(r.started) < REVEAL);
        if revealing && !cx.reduce_motion() {
            window.request_animation_frame();
        }
    }

    /// The reviewer picked a tab, which is where the next launch opens.
    pub fn choose_tab(&mut self, tab: RightTab, cx: &mut Context<Self>) {
        self.model_menu = None;
        self.clear_lens_swipe();
        self.drop_lens_entrance();
        self.show_tab(tab, cx);
        let result = self.store.set_pref(TAB_CHOSEN, "yes");
        self.saved(result, cx);
        self.update_settings(|s| s.last_tab = tab.as_str().into(), cx);
    }

    pub fn model_menu_open(&self) -> bool {
        self.model_menu.is_some()
    }

    pub(crate) fn toggle_model_menu(
        &mut self,
        host: MenuHost,
        slot: ScreenerSlot,
        cx: &mut Context<Self>,
    ) {
        let open = !self.menu_was_open;
        if open {
            self.model_menu = Some(host);
            self.menu_slot = slot;
            if self.accounts.claude.is_none() {
                self.refresh_provider_auth(cx);
            }
            if !self.accounts.models_loaded && !self.accounts.models_checking {
                self.refresh_provider_models(cx);
            }
        } else {
            self.model_menu = None;
        }
        cx.notify();
    }

    /// Which slot answers next. Falls back to Primary unless the screener pair is active.
    pub(crate) fn effective_chat_slot(&self) -> ScreenerSlot {
        let pair_shown = match self.current() {
            Some(e) if self.is_tutorial(&e.paper.project_id) => {
                e.primary_run.is_some() && e.secondary_run.is_some()
            }
            _ => crate::ai_bridge::dual_ready(&self.settings, &self.accounts.models),
        };
        if pair_shown {
            self.chat_slot
        } else {
            ScreenerSlot::Primary
        }
    }

    /// One-way sync: changing to Screener 1 or 2 sets who answers next; `Both` leaves it alone.
    pub(crate) fn set_lens(
        &mut self,
        lens: DualViewLens,
        how: LensMove,
        cx: &mut Context<Self>,
    ) {
        let old = self.dual_lens;
        if let Some(slot) = lens.slot() {
            self.chat_slot = slot;
        }
        self.dual_lens = lens;
        if lens != old {
            if self.tutorial_step() == Some(crate::tutorial::TourStep::Compare) {
                self.hide_tutorial_notes(cx);
            }
            if how == LensMove::Click {
                self.clear_lens_swipe();
                let side = if lens.index() > old.index() {
                    1.0
                } else {
                    -1.0
                };
                self.lens_enter = RailEnter {
                    generation: self.lens_enter.generation + 1,
                    from: side * 22.0,
                    stiffness: 460.0,
                    fade: 1.0,
                };
            }
            if self.current_reply().is_none() {
                self.chat_scroll = ScrollHandle::new();
            }
        } else if how == LensMove::Click {
            self.clear_lens_swipe();
        }
        cx.notify();
    }

    /// Clicking a composer chip changes who answers next without moving the reading lens.
    pub(crate) fn set_chat_slot(&mut self, slot: ScreenerSlot, cx: &mut Context<Self>) {
        self.chat_slot = slot;
        cx.notify();
    }

    // --- Resizing ---------------------------------------------------------------------------

    pub fn begin_resize(
        &mut self,
        target: ResizeTarget,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        // A panel squeezed by a small window is dragged from what is on screen.
        let start_value = match target {
            ResizeTarget::LeftSidebar => self.drawn_sidebar_w,
            ResizeTarget::RightSidebar => self.tray_w,
            ResizeTarget::RowDensity => f32::from(self.row_density),
        };
        self.resize_drag = Some(ResizeDrag {
            target,
            start: at,
            start_value,
        });
        cx.notify();
    }

    pub fn update_resize(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = self.resize_drag else {
            return;
        };
        let dx = f32::from(at.x - drag.start.x);
        let dy = f32::from(at.y - drag.start.y);
        match drag.target {
            ResizeTarget::LeftSidebar => {
                self.left_sidebar_w = within(drag.start_value + dx, SIDEBAR_RANGE);
            }
            ResizeTarget::RightSidebar => {
                self.right_sidebar_w = within(drag.start_value - dx, TRAY_RANGE);
                self.clear_lens_swipe();
            }
            // Up packs the rows tighter, down gives them room.
            ResizeTarget::RowDensity => {
                let value = drag.start_value - (dy / DENSITY_STEP).round();
                self.row_density = value.clamp(0.0, f32::from(MAX_DENSITY)) as u8;
            }
        }
        cx.notify();
    }

    pub fn end_resize(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.resize_drag.take() else {
            return;
        };
        let (left, right, density) = (self.left_sidebar_w, self.right_sidebar_w, self.row_density);
        self.update_settings(
            |s| match drag.target {
                ResizeTarget::LeftSidebar => s.left_sidebar_width = left,
                ResizeTarget::RightSidebar => s.right_sidebar_width = right,
                ResizeTarget::RowDensity => s.row_density = density,
            },
            cx,
        );
        cx.notify();
    }

    /// The draggable inner edge of a side panel.
    fn render_resize_edge(
        &self,
        target: ResizeTarget,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let left = target == ResizeTarget::LeftSidebar;
        let line = div().w(px(1.)).h_full();
        div()
            .id(if left { "resize-left" } else { "resize-right" })
            .group("resize-edge")
            .absolute()
            .top_0()
            .bottom_0()
            .w(px(5.))
            .flex()
            .map(|el| {
                if left {
                    el.right_0().justify_end()
                } else {
                    el.left_0()
                }
            })
            .occlude()
            .cursor(CursorStyle::ResizeLeftRight)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.begin_resize(target, ev.position, cx);
                }),
            )
            .child(
                line.bg(t.hover_fill)
                    .group_hover("resize-edge", move |s| s.bg(t.island_btn_hover)),
            )
    }

    /// While a drag is under way it owns the pointer, wherever the pointer goes.
    fn render_resize_overlay(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let drag = self.resize_drag?;
        let cursor = match drag.target {
            ResizeTarget::LeftSidebar | ResizeTarget::RightSidebar => CursorStyle::ResizeLeftRight,
            ResizeTarget::RowDensity => CursorStyle::ResizeUpDown,
        };
        Some(
            div()
                .id("resize-overlay")
                .absolute()
                .inset_0()
                .occlude()
                .cursor(cursor)
                .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        this.update_resize(ev.position, cx);
                    } else {
                        this.end_resize(cx);
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| this.end_resize(cx)),
                ),
        )
    }

    // --- The right rail ---------------------------------------------------------------------

    pub fn refresh_criterion_times(&mut self) {
        self.criterion_updated_times = self
            .workspace
            .as_ref()
            .and_then(|ws| self.store.list_criterion_updated_times(&ws.project.id).ok())
            .unwrap_or_default();
    }

    /// The criterion changed after the current paper was analyzed against it.
    pub fn criterion_is_outdated(&self, criterion_id: &str) -> bool {
        let analyzed = self.current().and_then(|e| e.paper.last_analyzed_at);
        self.criterion_updated_times
            .get(criterion_id)
            .is_some_and(|&updated| is_criterion_stale(updated, analyzed))
    }

    /// The criterion changed after this screener slot analyzed the paper against it.
    pub fn criterion_is_outdated_for(
        &self,
        criterion_id: &str,
        entry: &PaperEntry,
        slot: ScreenerSlot,
    ) -> bool {
        let analyzed = match slot {
            ScreenerSlot::Primary => entry.paper.last_analyzed_at,
            ScreenerSlot::Secondary => entry.secondary_run.as_ref().map(|r| r.created_at),
        };
        self.criterion_updated_times
            .get(criterion_id)
            .is_some_and(|&updated| is_criterion_stale(updated, analyzed))
    }

    // --- Zoom and scroll --------------------------------------------------------------------

    pub fn page_width_at(&self, zoom_pct: u32) -> f32 {
        self.stage_w.clamp(320.0, BASE_PAGE_W) * zoom_pct as f32 / 100.0
    }

    pub fn page_width(&self) -> f32 {
        self.page_width_at(self.zoom_pct)
    }

    /// The part of the document on screen, in unscrolled pixels.
    pub fn viewport_y(&self) -> (f32, f32) {
        let top = (-f32::from(self.pdf_scroll.offset().y)).max(0.0);
        let height = f32::from(self.pdf_scroll.bounds().size.height);
        // Zero until the first layout.
        (top, top + if height > 0.0 { height } else { 800.0 })
    }

    pub fn set_zoom(&mut self, zoom_pct: i32, cx: &mut Context<Self>) {
        let next = zoom_pct.clamp(MIN_ZOOM_PCT as i32, MAX_ZOOM_PCT as i32) as u32;
        if next == self.zoom_pct {
            return;
        }
        self.scrolling = None;
        let (top, bottom) = self.viewport_y();
        let half = (bottom - top) / 2.0;
        let (page, fraction) = self.page_layout().anchor_at(top + half);
        let old_offset_x = f32::from(self.pdf_scroll.offset().x);
        let grow = next as f32 / self.zoom_pct as f32;
        self.zoom_pct = next;
        let y = self.page_layout().y_of(page, fraction) - half;
        self.pdf_scroll
            .set_offset(point(px(old_offset_x * grow), px(-y.max(0.0))));

        self.zoom_id += 1;
        let id = self.zoom_id;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(110))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.zoom_id == id {
                    this.drawn_zoom_pct = this.zoom_pct;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub fn zoom_by(&mut self, delta: i32, cx: &mut Context<Self>) {
        self.set_zoom(self.zoom_pct as i32 + delta, cx);
    }

    /// Zoom by a fraction of the current size, as trackpads and scroll wheels do.
    pub fn zoom_smoothly(&mut self, fraction: f32, cx: &mut Context<Self>) {
        self.zoom_carry += self.zoom_pct as f32 * fraction;
        let whole = self.zoom_carry.trunc();
        self.zoom_carry -= whole;
        self.zoom_by(whole as i32, cx);
    }

    /// Bring a passage into the upper part of the viewport.
    pub fn reveal(&mut self, page: u32, rect: Option<NormRect>) {
        let layout = self.page_layout();
        let idx = page.saturating_sub(1) as usize;
        let y = layout.y_of(idx, rect.map_or(0.0, |r| r.y));
        let above = if rect.is_some() { 140.0 } else { 12.0 };
        let x = rect.map_or(0.0, |r| {
            let view_w = f32::from(self.pdf_scroll.bounds().size.width);
            let spare = (layout.page_w - view_w).max(0.0);
            ((r.x + r.w / 2.0) * layout.page_w - view_w / 2.0).clamp(0.0, spare)
        });
        self.pdf_scroll
            .set_offset(point(px(-x), px(-(y - above).max(0.0))));
    }

    // --- Highlights -------------------------------------------------------------------------

    pub fn show_opening_citation(&mut self) {
        self.active_highlight = self
            .current()
            .filter(|e| !self.ai_hidden_for(&e.paper.id))
            .and_then(|e| e.opening_citation())
            .map(citation_highlight);
    }

    /// Jump to a cited passage, remembering where the reader was.
    pub fn open_citation(&mut self, citation: &VerifiedCitation, cx: &mut Context<Self>) {
        self.active_highlight = Some(citation_highlight(citation));
        self.tutorial_saw_quote(citation.page);
        let Some(id) = self.current().map(|e| e.paper.id.clone()) else {
            return;
        };
        // A second jump keeps the first place, which is the one being read.
        if self.reading_return.is_none() {
            let (top, bottom) = self.viewport_y();
            let page = self.page_layout().page_at(top + (bottom - top) * 0.4);
            let scroll = self.pdf_scroll.offset();
            self.reading_return = Some((id, page, scroll, self.zoom_pct));
        }
        if self.zoom_pct < CITATION_ZOOM {
            self.set_zoom(CITATION_ZOOM as i32, cx);
        }
        let from = self.pdf_scroll.offset();
        self.reveal(citation.page, citation.rects.first().copied());
        let target = self.pdf_scroll.offset();
        self.pdf_scroll.set_offset(from);
        self.scroll_smoothly(target, cx);
        self.pulse += 1;
        cx.notify();
    }

    /// Go back to the place and size the reader had before jumping to a citation.
    pub fn back_to_reading(&mut self, cx: &mut Context<Self>) {
        let Some((id, _, scroll, zoom)) = self.reading_return.take() else {
            return;
        };
        if !self.is_current(&id) {
            return;
        }
        self.set_zoom(zoom as i32, cx);
        self.scroll_smoothly(scroll, cx);
        cx.notify();
    }

    fn scroll_smoothly(&mut self, target: Point<Pixels>, cx: &mut Context<Self>) {
        let from = self.pdf_scroll.offset();
        if cx.reduce_motion() {
            self.pdf_scroll.set_offset(target);
            return;
        }
        self.scrolling = Some(cx.spawn(async move |this, cx| {
            for frame in 1..=SCROLL_FRAMES {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let eased = 1.0 - (1.0 - frame as f32 / SCROLL_FRAMES as f32).powi(3);
                let at = point(
                    from.x + (target.x - from.x) * eased,
                    from.y + (target.y - from.y) * eased,
                );
                let shown = this.update(cx, |this, cx| {
                    this.pdf_scroll.set_offset(at);
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
            }
        }));
    }

    /// Go to the next place this flag occurs, wrapping around.
    pub fn next_flag_hit(&mut self, flag_id: &str, cx: &mut Context<Self>) {
        let at = self.flag_cursor.get(flag_id).copied().unwrap_or(0);
        let count = self.flag_hits_of(flag_id);
        if count == 0 {
            self.notice("Not found in this paper", cx);
            return;
        }
        self.flags_visible = true;
        self.focus_flag_hit(flag_id, at % count, true, cx);
    }

    fn flag_hits_of(&self, flag_id: &str) -> usize {
        self.current().map_or(0, |e| {
            e.flag_hits.iter().filter(|h| h.flag_id == flag_id).count()
        })
    }

    fn focus_flag_hit(&mut self, flag_id: &str, nth: usize, scroll: bool, cx: &mut Context<Self>) {
        let hit = self
            .current()
            .and_then(|e| e.flag_hits.iter().filter(|h| h.flag_id == flag_id).nth(nth))
            .map(|h| (h.page, h.rects.clone()));
        let Some((page, rects)) = hit else {
            return;
        };
        self.flag_cursor.insert(flag_id.to_string(), nth + 1);
        self.tutorial_saw_flag(flag_id);
        if scroll {
            self.reveal(page, rects.first().copied());
        }
        self.active_highlight = Some(ActiveHighlight {
            source: HighlightSource::Flag(flag_id.to_string()),
            page,
            rects,
        });
        cx.notify();
    }

    /// Focus what is highlighted under a click: evidence first, then a flag. Evidence for a
    /// criterion brings that criterion into view. Returns whether anything was there.
    pub fn focus_highlight_at(
        &mut self,
        page_idx: usize,
        at: NormPoint,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(entry) = self.current() else {
            return false;
        };
        let page = page_idx as u32 + 1;
        let citation = entry
            .citations()
            .find(|c| c.page == page && covers(&c.rects, at))
            .cloned();
        if let Some(citation) = citation {
            self.focus_citation(&citation, cx);
            return true;
        }
        if !self.flags_visible {
            return false;
        }
        let hit = entry
            .flag_hits
            .iter()
            .enumerate()
            .find(|(_, h)| h.page == page && covers(&h.rects, at))
            .map(|(i, h)| {
                let nth = entry.flag_hits[..i]
                    .iter()
                    .filter(|other| other.flag_id == h.flag_id)
                    .count();
                (h.flag_id.clone(), nth)
            });
        let Some((flag_id, nth)) = hit else {
            return false;
        };
        self.focus_flag_hit(&flag_id, nth, false, cx);
        true
    }

    fn focus_citation(&mut self, citation: &VerifiedCitation, cx: &mut Context<Self>) {
        self.open_citation(citation, cx);
        let criterion_id = self.current().and_then(|e| {
            e.assessments
                .iter()
                .find(|a| a.citations.iter().any(|c| c.id == citation.id))
                .map(|a| a.criterion_id.clone())
        });
        match criterion_id {
            Some(id) => {
                self.expanded_criteria.insert(id.clone());
                self.show_tab(RightTab::Criteria, cx);
                if let Some(row) = self.criteria().iter().position(|c| c.id == id) {
                    self.criteria_scrolls[self.dual_lens.index()].scroll_to_item(row);
                }
            }
            None => self.show_tab(RightTab::Chat, cx),
        }
        cx.notify();
    }

    pub fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((_, selection)) = &self.text_sel else {
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(selection.quote.clone()));
        self.notice("Copied", cx);
        true
    }

    /// Start a chat question about the selected passage.
    pub fn ask_about_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((page, selection)) = self.text_sel.take() else {
            return;
        };
        self.chat_context = Some(ChatContext::Quote {
            page: page as u32 + 1,
            quote: selection
                .quote
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
        });
        self.show_tab(RightTab::Chat, cx);
        self.chat_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    // --- Find in paper ----------------------------------------------------------------------

    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.is_none() {
            let query = self.find_input.read(cx).value().to_string();
            self.find = Some(Find::default());
            self.set_find_query(query, cx);
        }
        self.find_input
            .update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    pub fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find = None;
        self.find_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    fn set_find_query(&mut self, query: String, cx: &mut Context<Self>) {
        if self.find.as_ref().is_none_or(|find| find.query == query) {
            return;
        }
        // The old matches stay up until the new ones arrive, so typing doesn't flicker.
        self.search(query, true, cx);
    }

    /// Search again after the paper or its text changed, without scrolling.
    pub fn refresh_find(&mut self, cx: &mut Context<Self>) {
        if let Some(find) = &mut self.find {
            find.hits.clear();
            let query = find.query.clone();
            self.search(query, false, cx);
        }
    }

    /// Off the UI thread, because a single letter takes a sixth of a second in a long paper.
    fn search(&mut self, query: String, reveal: bool, cx: &mut Context<Self>) {
        let text = self.current().and_then(|e| e.pdf.text()).cloned();
        let Some(find) = &mut self.find else {
            return;
        };
        find.query = query.clone();
        find.active = 0;
        find.searching = None;
        cx.notify();
        let Some(text) = text.filter(|_| !query.trim().is_empty()) else {
            find.hits.clear();
            return;
        };
        let work = cx
            .background_executor()
            .spawn(async move { text.search(&query) });
        find.searching = Some(cx.spawn(async move |this, cx| {
            let hits = work.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(find) = &mut this.find {
                    find.hits = hits;
                    find.active = 0;
                    find.searching = None;
                }
                if reveal {
                    this.reveal_find_hit(cx);
                }
                cx.notify();
            });
        }));
    }

    pub fn step_find(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else {
            return;
        };
        if !find.hits.is_empty() {
            let count = find.hits.len() as isize;
            find.active = (find.active as isize + delta).rem_euclid(count) as usize;
        }
        self.reveal_find_hit(cx);
    }

    fn reveal_find_hit(&mut self, cx: &mut Context<Self>) {
        let hit = self
            .find
            .as_ref()
            .and_then(|f| f.hits.get(f.active))
            .map(|h| (h.page, h.rects.first().copied()));
        if let Some((page, rect)) = hit {
            self.reveal(page, rect);
        }
        cx.notify();
    }

    // --- Keyboard ---------------------------------------------------------------------------

    fn is_typing(&self, window: &Window, cx: &Context<Self>) -> bool {
        [&self.chat_input, &self.title_input, &self.find_input]
            .iter()
            .any(|input| input.read(cx).focus_handle(cx).is_focused(window))
            || self.is_writing_note(window, cx)
    }

    /// Close the topmost thing that is open.
    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.onboarding.is_some() {
            let mut clear_view = None;
            let mut dismiss = false;
            if let Some(ob) = &mut self.onboarding {
                if ob.open_popup.is_some() {
                    ob.open_popup = None;
                } else if ob.step == crate::onboarding::OnboardingStep::Providers
                    && ob.provider_view != OnboardingProviderView::List
                {
                    let next_view = match ob.provider_view {
                        OnboardingProviderView::Setup(kind) if kind.uses_api_key() => {
                            OnboardingProviderView::ApiKeys
                        }
                        OnboardingProviderView::ApiKeys | OnboardingProviderView::Setup(_) => {
                            OnboardingProviderView::List
                        }
                        OnboardingProviderView::List => OnboardingProviderView::List,
                    };
                    ob.provider_view = next_view;
                    ob.confirm_remove_key = false;
                    ob.confirm_sign_out = None;
                    ob.error_message = None;
                    clear_view = Some(next_view);
                } else {
                    dismiss = true;
                }
            }
            if let Some(next_view) = clear_view {
                crate::provider_card::clear_key_input_for_view(
                    self,
                    crate::provider_card::ProviderCardHost::Onboarding,
                    next_view,
                    window,
                    cx,
                );
                cx.notify();
            } else if dismiss {
                self.finish_onboarding(window, cx);
            } else {
                cx.notify();
            }
            return;
        }
        let mut settings_clear_view = None;
        if let ActiveModal::Settings(form) = &mut self.modal {
            if form.open_menu.is_some() {
                form.open_menu = None;
                cx.notify();
                return;
            }
            if !form.search.read(cx).value().is_empty() {
                let search = form.search.clone();
                search.update(cx, |i, cx| i.set_value("", window, cx));
                self.focus_handle.focus(window, cx);
                cx.notify();
                return;
            }
            if form.page == SettingsPage::Providers
                && self.settings_provider_view != OnboardingProviderView::List
            {
                let next_view = match self.settings_provider_view {
                    OnboardingProviderView::Setup(kind) if kind.uses_api_key() => {
                        OnboardingProviderView::ApiKeys
                    }
                    OnboardingProviderView::ApiKeys | OnboardingProviderView::Setup(_) => {
                        OnboardingProviderView::List
                    }
                    OnboardingProviderView::List => OnboardingProviderView::List,
                };
                self.settings_provider_view = next_view;
                form.confirm_remove_key = false;
                form.confirm_sign_out = None;
                settings_clear_view = Some(next_view);
            }
        }
        if let Some(next_view) = settings_clear_view {
            crate::provider_card::clear_key_input_for_view(
                self,
                crate::provider_card::ProviderCardHost::Settings,
                next_view,
                window,
                cx,
            );
            cx.notify();
            return;
        }
        if self.paper_drag.take().is_some() {
        } else if self.project_drag.take().is_some() {
            self.project_menu_open = false;
        } else if !matches!(self.modal, ActiveModal::None) {
            self.close_modal(window, cx);
        } else if self.paper_menu.take().is_some()
            || self.list_menu.take().is_some()
            || self.citation_context_menu.take().is_some()
        {
        } else if self.share_menu_open {
            self.share_menu_open = false;
        } else if self.project_menu_open {
            self.project_menu_open = false;
        } else if self.reason_menu_open {
            self.reason_menu_open = false;
        } else if self.model_menu.is_some() {
            self.model_menu = None;
        } else if self.update_popover_open || self.limits_popover_open {
            self.update_popover_open = false;
            self.limits_popover_open = false;
        } else if self.find.is_some() {
            self.close_find(window, cx);
        } else if !self.selected_papers.is_empty() {
            self.clear_multi_select(cx);
        } else if self.is_typing(window, cx) {
            if self
                .title_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            {
                self.clear_search(window, cx);
            }
            self.focus_handle.focus(window, cx);
        } else if self.text_sel.is_some() {
            self.text_sel = None;
        } else if !self.title_filter.is_empty() {
            self.clear_search(window, cx);
        } else {
            self.island_pinned = false;
            self.dismiss_notice(cx);
        }
        cx.notify();
    }

    /// Closes every menu and popover of the left sidebar. Call it before opening one, so that
    /// only one is ever open.
    pub fn dismiss_rail_menus(&mut self) {
        self.project_menu_open = false;
        self.list_menu = None;
        self.paper_menu = None;
        self.update_popover_open = false;
        self.limits_popover_open = false;
    }

    pub fn toggle_limits_popover(&mut self, cx: &mut Context<Self>) {
        let open = !self.limits_popover_open;
        self.dismiss_rail_menus();
        self.limits_popover_open = open;
        if open {
            self.refresh_limits_usage();
            if self.accounts.quotas_due() {
                self.refresh_quotas(cx);
            }
        }
        cx.notify();
    }

    pub fn close_limits_popover(&mut self, cx: &mut Context<Self>) {
        if self.limits_popover_open {
            self.limits_popover_open = false;
            cx.notify();
        }
    }

    pub fn toggle_update_popover(&mut self, cx: &mut Context<Self>) {
        let open = !self.update_popover_open;
        self.dismiss_rail_menus();
        self.update_popover_open = open;
        cx.notify();
    }

    pub fn close_update_popover(&mut self, cx: &mut Context<Self>) {
        if self.update_popover_open {
            self.update_popover_open = false;
            cx.notify();
        }
    }

    pub fn check_for_updates(&mut self, manual: bool, cx: &mut Context<Self>) {
        if let Some(sim) = updater::simulated_update_state() {
            self.update_state = sim;
            cx.notify();
            return;
        }
        if matches!(
            self.update_state,
            UpdateState::Checking
                | UpdateState::Downloading { .. }
                | UpdateState::Verifying { .. }
                | UpdateState::ReadyToRelaunch { .. }
                | UpdateState::Installing(_)
        ) {
            return;
        }
        self.update_check_generation = self.update_check_generation.wrapping_add(1);
        let generation = self.update_check_generation;
        self.update_checked_at = Some(Instant::now());
        self.update_state = UpdateState::Checking;
        cx.notify();

        let work = async move {
            // Long enough that a check the reviewer asked for is seen to happen.
            let seen = async {
                if manual {
                    tokio::time::sleep(MANUAL_CHECK_MIN).await;
                }
            };
            tokio::join!(updater::check_latest_release(), seen).0
        };
        self.run_async(work, cx, move |this, result, cx| {
            if this.update_check_generation != generation {
                return;
            }
            if matches!(
                this.update_state,
                UpdateState::Downloading { .. }
                    | UpdateState::Verifying { .. }
                    | UpdateState::ReadyToRelaunch { .. }
                    | UpdateState::Installing(_)
            ) {
                return;
            }
            if result.is_ok() {
                this.update_checked_ok_at = Some(now_epoch_secs());
            }
            this.update_state = match result {
                Ok(Some(release)) => UpdateState::Available(release),
                Ok(None) => UpdateState::UpToDate,
                Err(error) if manual => UpdateState::Failed {
                    release: None,
                    error,
                },
                Err(_) => UpdateState::Idle,
            };
            cx.notify();
        });
    }

    pub fn start_update_download(&mut self, cx: &mut Context<Self>) {
        let release = match &self.update_state {
            UpdateState::Available(r)
            | UpdateState::Failed {
                release: Some(r), ..
            } => r.clone(),
            _ => return,
        };
        let asset_kind = updater::preferred_asset(
            &release,
            updater::replaceable_app_bundle().is_some(),
        )
        .map(|(kind, _)| kind)
        .unwrap_or(updater::AssetKind::Zip);

        self.update_check_generation = self.update_check_generation.wrapping_add(1);
        let generation = self.update_check_generation;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<UpdateState>();
        self.update_state = UpdateState::Downloading {
            release: release.clone(),
            received: 0,
            total: release.zip.as_ref().or(release.dmg.as_ref()).and_then(|a| a.bytes),
            asset: asset_kind,
        };
        cx.notify();

        let progress_tx = tx.clone();
        self.runtime.spawn(async move {
            let final_state = updater::download_and_stage_update(release, progress_tx).await;
            let _ = tx.send(final_state);
        });

        self.update_download_task = Some(cx.spawn(async move |this, cx| {
            while let Some(next_state) = rx.recv().await {
                let is_terminal = !matches!(
                    next_state,
                    UpdateState::Downloading { .. } | UpdateState::Verifying { .. }
                );
                let ok = this.update(cx, |this, cx| {
                    if this.update_check_generation != generation {
                        return;
                    }
                    this.update_state = next_state;
                    if is_terminal {
                        this.update_download_task = None;
                    }
                    cx.notify();
                });
                if ok.is_err() || is_terminal {
                    break;
                }
            }
        }));
    }

    pub fn cancel_update_download(&mut self, cx: &mut Context<Self>) {
        if !matches!(
            self.update_state,
            UpdateState::Downloading { .. } | UpdateState::Verifying { .. }
        ) {
            return;
        }
        let Some(release) = self.update_state.release().cloned() else {
            return;
        };
        self.update_check_generation = self.update_check_generation.wrapping_add(1);
        // Dropping the receiver signals `download_and_stage_update` to clean up staging files.
        self.update_download_task = None;
        self.update_state = UpdateState::Available(release);
        cx.notify();
    }

    pub fn install_staged_update(&mut self, cx: &mut Context<Self>) {
        if !self.screening.is_idle() {
            return;
        }
        let UpdateState::ReadyToRelaunch { release, staged } = self.update_state.clone() else {
            return;
        };
        self.commit_note(cx);
        self.shutdown_builtin_engine();
        let Some(target_app) = updater::replaceable_app_bundle() else {
            self.update_state = UpdateState::Failed {
                release: Some(release),
                error: UpdateError::Permission(
                    "This Locus installation cannot be replaced automatically. Download the DMG installer instead."
                        .into(),
                ),
            };
            cx.notify();
            return;
        };
        self.update_state = UpdateState::Installing(release.clone());
        cx.notify();
        match updater::perform_atomic_swap_and_relaunch(&staged, &target_app) {
            Ok(()) => cx.quit(),
            Err(error) => {
                self.update_state = UpdateState::Failed {
                    release: Some(release),
                    error,
                };
                cx.notify();
            }
        }
    }

    pub fn open_manual_update_installer(&mut self, cx: &mut Context<Self>) {
        let UpdateState::Manual { release, dmg } = self.update_state.clone() else {
            return;
        };
        #[cfg(target_os = "macos")]
        let result = updater::open_installer_dmg(&dmg);
        #[cfg(not(target_os = "macos"))]
        let result = {
            let _ = dmg;
            updater::open_release_url(&release.release_url)
        };
        if let Err(error) = result {
            self.update_state = UpdateState::Failed {
                release: Some(release),
                error,
            };
            cx.notify();
        }
    }

    pub fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.title_filter.clear();
        self.title_input
            .update(cx, |input, cx| input.set_value("", window, cx));
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.db_recovery.is_some() {
            return;
        }
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        if key == "escape" {
            self.escape(window, cx);
            return;
        }
        if mods.secondary(cx) {
            match key {
                "=" | "+" => {
                    self.step_text_size(locus_core::TEXT_SCALE_STEP_PCT, window, cx);
                    cx.stop_propagation();
                    return;
                }
                "-" | "_" => {
                    self.step_text_size(-locus_core::TEXT_SCALE_STEP_PCT, window, cx);
                    cx.stop_propagation();
                    return;
                }
                "0" => {
                    self.set_text_size(i32::from(locus_core::DEFAULT_TEXT_SCALE_PCT), window, cx);
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }
        if let Some(ob) = &self.onboarding {
            if !ob.is_typing(window, cx) {
                match key {
                    "enter" => {
                        let blocked = ob.step == crate::onboarding::OnboardingStep::Providers
                            && !self.accounts.any_connected();
                        if !blocked {
                            self.advance_onboarding(window, cx);
                        }
                    }
                    "left" => self.step_tour_scene(-1, cx),
                    "right" => self.step_tour_scene(1, cx),
                    _ => {}
                }
            }
            return;
        }
        if let ActiveModal::Settings(form) = &self.modal {
            let typing_in_modal = form.is_typing_in_modal(window, cx);
            if (mods.secondary(cx) && key == "f") || (!typing_in_modal && key == "/") {
                self.focus_settings_search(window, cx);
            }
            return;
        }
        if !matches!(self.modal, ActiveModal::None) {
            return;
        }
        let typing = self.is_typing(window, cx);

        if mods.secondary(cx) {
            match key {
                "f" => self.open_find(window, cx),
                "\\" if mods.shift => self.toggle_right_sidebar(cx),
                "|" => self.toggle_right_sidebar(cx),
                "\\" => self.toggle_sidebar(cx),
                "," => self.open_modal(ModalKind::Settings, window, cx),
                "n" => self.open_modal(ModalKind::NewProject, window, cx),
                "o" => self.choose_pdfs(cx),
                "/" => self.open_modal(ModalKind::Shortcuts, window, cx),
                "1" => {
                    if self.right_sidebar_hidden {
                        self.toggle_right_sidebar(cx);
                    }
                    self.choose_tab(RightTab::Chat, cx);
                }
                "2" => {
                    if self.right_sidebar_hidden {
                        self.toggle_right_sidebar(cx);
                    }
                    self.choose_tab(RightTab::Criteria, cx);
                }
                "3" => {
                    if self.right_sidebar_hidden {
                        self.toggle_right_sidebar(cx);
                    }
                    self.choose_tab(RightTab::Flags, cx);
                }
                "k" => {
                    if self.workspace.is_some() {
                        if self.sidebar_hidden {
                            self.sidebar_hidden = false;
                        }
                        let open = !self.project_menu_open;
                        self.dismiss_rail_menus();
                        self.project_menu_open = open;
                        cx.notify();
                    }
                }
                "]" | "}" if mods.shift => self.cycle_project(1, cx),
                "[" | "{" if mods.shift => self.cycle_project(-1, cx),
                "s" if mods.shift => {
                    if !self.selected_papers.is_empty() {
                        let ids: Vec<String> = self.selected_papers.iter().cloned().collect();
                        self.open_share(crate::modals::ShareScope::Selected(ids), window, cx);
                    } else if let Some(id) = self
                        .current()
                        .filter(|e| !e.paper.file_path.is_empty())
                        .map(|e| e.paper.id.clone())
                    {
                        self.open_share(crate::modals::ShareScope::Paper(id), window, cx);
                    }
                }
                "g" if self.find.is_some() => {
                    self.step_find(if mods.shift { -1 } else { 1 }, cx);
                }
                "c" if !typing => {
                    self.copy_selection(cx);
                }
                "backspace" if !typing => {
                    if let Some(id) = self.current().map(|e| e.paper.id.clone()) {
                        self.request_remove_paper(&id, cx);
                    }
                }
                _ => return,
            }
            cx.stop_propagation();
            return;
        }

        // Plain letters are shortcuts only while nothing is being typed.
        if typing || mods.control || mods.alt || mods.platform {
            return;
        }
        match key {
            "j" | "down" => self.step_paper(1, cx),
            "k" | "up" => self.step_paper(-1, cx),
            "d" => {
                if self.current().is_some() {
                    self.island_pinned = !self.island_pinned;
                    cx.notify();
                }
            }
            "i" => self.decide(Decision::Include, cx),
            "e" => self.decide(Decision::Exclude, cx),
            "u" => self.decide(Decision::Unsure, cx),
            "s" => {
                if !self.selected_papers.is_empty() {
                    self.bulk_settle_selected(cx);
                } else if let Some(id) = self.current().map(|e| e.paper.id.clone()) {
                    self.toggle_settle_paper(&id, cx);
                }
            }
            "p" => {
                if !self.selected_papers.is_empty() {
                    self.bulk_pin_selected(cx);
                } else if let Some(id) = self.current().map(|e| e.paper.id.clone()) {
                    self.toggle_pin_paper(&id, cx);
                }
            }
            "n" => self.edit_note(window, cx),
            "a" => self.analyze_lens(cx),
            "c" => self.choose_tab(self.right_tab.next(), cx),
            "t" => self.toggle_theme(window, cx),
            "f" => {
                self.flags_visible = !self.flags_visible;
                cx.notify();
            }
            "=" | "+" => self.zoom_by(ZOOM_STEP, cx),
            "-" => self.zoom_by(-ZOOM_STEP, cx),
            "0" => self.set_zoom(100, cx),
            "?" => self.open_modal(ModalKind::Shortcuts, window, cx),
            "/" if mods.shift => self.open_modal(ModalKind::Shortcuts, window, cx),
            _ => {}
        }
    }
}

fn within(value: f32, (min, max): (f32, f32)) -> f32 {
    value.clamp(min, max)
}

/// Slide in what belongs to a project just switched to. The panels around it stay still.
pub fn slide_in<E: Styled + IntoElement + 'static>(
    element: E,
    id: &'static str,
    (generation, direction): (u64, i8),
    distance: f32,
    stiffness: f32,
) -> impl IntoElement {
    let from = f32::from(direction) * distance;
    enter_from(element, (id, generation), from, stiffness, 0.7)
}

/// Spring into place from `from`, starting `fade` less opaque.
pub fn enter_from<E: Styled + IntoElement + 'static>(
    element: E,
    (id, generation): (&'static str, u64),
    from: f32,
    stiffness: f32,
    fade: f32,
) -> impl IntoElement {
    // Nothing slides on the first paint.
    let from = if generation == 0 { 0.0 } else { from };
    // A little under critical damping, so each panel settles with a hint of give.
    let config = SpringConfig::new(stiffness, 1.7 * stiffness.sqrt(), 1.0);
    element.with_spring(
        (id, generation),
        SpringAnimation::new(config).to(0.0).from(from),
        move |el, offset| {
            let away = (offset / from).abs();
            let away = if away.is_finite() { away.min(1.0) } else { 0.0 };
            el.relative().left(px(offset)).opacity(1.0 - away * fade)
        },
    )
}

/// A side panel that springs open and shut. It keeps its content's width while it moves.
fn collapsible(id: &'static str, open: bool, width: f32, content: AnyElement) -> impl IntoElement {
    let config = SpringConfig::new(420.0, 38.0, 1.0);
    div()
        .relative()
        .h_full()
        .flex_shrink_0()
        .overflow_hidden()
        .child(content)
        .with_spring(
            id,
            SpringAnimation::new(config).to(if open { 1.0 } else { 0.0 }),
            move |el, shown| el.w(px(width * shown.max(0.0))),
        )
}

fn citation_highlight(citation: &VerifiedCitation) -> ActiveHighlight {
    ActiveHighlight {
        source: HighlightSource::citation(citation),
        page: citation.page,
        rects: citation.rects.clone(),
    }
}

fn covers(rects: &[NormRect], p: NormPoint) -> bool {
    const SLACK: f32 = 0.003;
    rects.iter().any(|r| {
        (r.x - SLACK..=r.right() + SLACK).contains(&p.x)
            && (r.y - SLACK..=r.bottom() + SLACK).contains(&p.y)
    })
}

fn sync_component_theme(
    mode: ThemeMode,
    palette: Palette,
    font_family: gpui::SharedString,
    text_scale: f32,
    window: &mut Window,
    cx: &mut Context<LocusApp>,
) {
    let target = if mode.is_dark() {
        gpui_component::ThemeMode::Dark
    } else {
        gpui_component::ThemeMode::Light
    };
    let rem = px(16.0 * text_scale);
    gpui_component::Theme::change(target, Some(window), cx);
    gpui_component::Theme::update(cx, |theme| {
        let root_bg = if palette.glass_active {
            gpui::transparent_black()
        } else {
            palette.window_solid
        };
        theme.font_family = font_family;
        theme.font_size = rem;
        theme.colors.background = root_bg;
        theme.tokens.background = root_bg.into();
        theme.colors.foreground = palette.text;
        theme.colors.muted_foreground = palette.text_muted;
        theme.colors.popover = palette.popover_bg;
        theme.colors.popover_foreground = palette.text;
        theme.colors.primary = palette.accent;
        theme.colors.primary_foreground = palette.accent_fg;
        theme.colors.accent = palette.accent;
        theme.colors.accent_foreground = palette.accent_fg;
        theme.colors.slider_bar = palette.accent;
        theme.colors.slider_thumb = palette.card_bg;
        theme.colors.ring = palette.accent_text;
        theme.colors.caret = palette.accent_text;
        theme.colors.selection = palette.selection_hl;
    });
    window.set_rem_size(rem);
}

impl Render for LocusApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.tutorial_is_open() {
            self.tutorial_targets.begin_frame();
        }
        let view_w = f32::from(window.viewport_size().width);
        let mut left = self.left_sidebar_w;
        let mut right = self.right_sidebar_w;
        let shown = |open: bool, w: f32| if open { w } else { 0.0 };
        let (left_open, right_open) = (!self.sidebar_hidden, !self.right_sidebar_hidden);
        let short = |left, right| {
            MIN_STAGE_W - (view_w - shown(left_open, left) - shown(right_open, right))
        };
        right -= short(left, right).clamp(0.0, right - TRAY_RANGE.0) * shown(right_open, 1.0);
        left -= short(left, right).clamp(0.0, left - SIDEBAR_RANGE.0) * shown(left_open, 1.0);
        self.drawn_sidebar_w = left;
        self.tray_w = right;
        self.stage_w = view_w - shown(left_open, left) - shown(right_open, right) - 2.0 * STAGE_PAD;
        self.scale_factor = window.scale_factor().max(1.0);
        let modal_open = !matches!(self.modal, ActiveModal::None);
        let project = self.workspace.as_ref().map(|ws| ws.project.id.clone());
        let modal_fade = crate::ui::presence("modal", modal_open.then(|| project.clone()), window, cx);
        // A dialog about one project must not fade out showing another's criteria.
        let stale = modal_fade
            .as_ref()
            .is_some_and(|p| p.leaving && p.value != project)
            && !matches!(&self.closing_modal, ActiveModal::Project(state) if state.is_new);
        if modal_open || modal_fade.is_none() || stale {
            self.closing_modal = ActiveModal::None;
        }
        let modal_leaving = modal_fade.as_ref().is_some_and(|p| p.leaving);
        // The glass behind a dialog stays until the dialog has gone.
        let shown_modal = if modal_leaving {
            &self.closing_modal
        } else {
            &self.modal
        };
        // Capture the unobstructed workspace before releasing any of its page textures.
        self.backdrop
            .sync(window, shown_modal, self.palette.glass_active);
        for image in self.pages.take_evicted() {
            let _ = window.drop_image(image);
        }
        self.draw_visible_pages(cx);
        self.sync_modal_rows(window, cx);
        self.advance_swipe(window, cx);
        self.advance_lens_swipe(window, cx);
        self.watch_analysis(window, cx);
        self.advance_project_drag(window);
        self.sync_list();

        let t = self.palette;
        let root_bg = if t.glass_active {
            gpui::transparent_black()
        } else {
            t.window_bg
        };
        let font_family = self.active_font_family();
        let root = div()
            .id("locus-root")
            .track_focus(&self.focus_handle)
            .when(
                matches!(self.modal, ActiveModal::None) && self.onboarding.is_none(),
                |el| el.key_context(KEY_CONTEXT),
            )
            .on_action(cx.listener(|this, _: &SwitchTab, _, cx| {
                this.choose_tab(this.right_tab.next(), cx);
            }))
            .on_action(cx.listener(|this, _: &Undo, _, cx| {
                this.step_history(HistoryStep::Undo, cx);
            }))
            .on_action(cx.listener(|this, _: &Redo, _, cx| {
                this.step_history(HistoryStep::Redo, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| {
                if this.onboarding.is_none() {
                    this.open_modal(ModalKind::Settings, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CheckForUpdates, window, cx| {
                if this.onboarding.is_some() {
                    return;
                }
                if matches!(this.modal, ActiveModal::Settings(_)) || this.workspace.is_none() {
                    // Settings shows the result here, as the sidebar is covered or absent.
                    this.open_settings_page(SettingsPage::General, window, cx);
                } else if matches!(this.modal, ActiveModal::None) {
                    this.sidebar_hidden = false;
                    this.dismiss_rail_menus();
                    this.update_popover_open = true;
                }
                if this.update_state.can_check() {
                    this.check_for_updates(true, cx);
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &NewProject, window, cx| {
                if this.onboarding.is_none() {
                    this.open_modal(ModalKind::NewProject, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ImportPdfs, _, cx| {
                if this.onboarding.is_none() {
                    this.choose_pdfs(cx);
                }
            }))
            .on_action(cx.listener(|_, _: &CloseWindow, window, _| {
                window.remove_window();
            }))
            .on_action(cx.listener(|this, _: &FindInPaper, window, cx| {
                if this.onboarding.is_some() {
                    return;
                }
                if matches!(this.modal, ActiveModal::Settings(_)) {
                    this.focus_settings_search(window, cx);
                } else if matches!(this.modal, ActiveModal::None) {
                    this.open_find(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                if this.onboarding.is_none() {
                    this.toggle_sidebar(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleRightSidebar, _, cx| {
                if this.onboarding.is_none() {
                    this.toggle_right_sidebar(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ZoomIn, _, cx| {
                if this.onboarding.is_none() {
                    this.zoom_by(ZOOM_STEP, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| {
                if this.onboarding.is_none() {
                    this.zoom_by(-ZOOM_STEP, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ZoomReset, _, cx| {
                if this.onboarding.is_none() {
                    this.set_zoom(100, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &IncreaseTextSize, window, cx| {
                this.step_text_size(locus_core::TEXT_SCALE_STEP_PCT, window, cx);
            }))
            .on_action(cx.listener(|this, _: &DecreaseTextSize, window, cx| {
                this.step_text_size(-locus_core::TEXT_SCALE_STEP_PCT, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ResetTextSize, window, cx| {
                this.set_text_size(i32::from(locus_core::DEFAULT_TEXT_SCALE_PCT), window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleTheme, window, cx| {
                this.toggle_theme(window, cx);
            }))
            .on_action(cx.listener(|_, _: &MinimizeWindow, window, _| {
                window.minimize_window();
            }))
            .on_action(cx.listener(|_, _: &ZoomWindow, window, _| {
                window.zoom_window();
            }))
            .on_action(cx.listener(|this, _: &OpenHotkeys, window, cx| {
                if this.onboarding.is_none() {
                    this.open_modal(ModalKind::Shortcuts, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ReplayOnboarding, window, cx| {
                this.close_modal(window, cx);
                this.open_onboarding(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &CopyDiagnosticReport, _, cx| {
                this.copy_diagnostic_report(cx);
            }))
            .on_action(cx.listener(|this, _: &ShowBackups, _, cx| {
                this.show_backups(cx);
            }))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_modifiers_changed(cx.listener(|this, ev: &ModifiersChangedEvent, _, _| {
                this.control_held = ev.modifiers.control;
            }))
            // A pressed row becomes a drag out here. After that the drag's own layer has it.
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                this.drag_project(ev, cx);
                if ev.pressed_button == Some(MouseButton::Left) {
                    this.drag_paper(ev.position, cx);
                } else {
                    this.cancel_paper_drag(cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, _, cx| {
                    this.drop_project(ev.position, cx);
                    this.drop_paper(cx);
                }),
            )
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.import_pdfs(paths.paths().to_vec(), cx);
            }))
            .relative()
            .size_full()
            .flex()
            .flex_row()
            .overflow_hidden()
            .bg(root_bg)
            .text_color(t.text)
            .font_family(font_family);
        if let Some(info) = self.db_recovery.clone() {
            return root
                .child(self.render_db_recovery(&info, t, cx))
                .children(self.render_notice_fallback(t, window, cx))
                .into_any_element();
        }
        if let Some(onboarding) = self.render_onboarding(t, window, cx) {
            return root
                .child(onboarding)
                .children(self.render_notice_fallback(t, window, cx))
                .into_any_element();
        }
        let screen = if self.workspace.is_some() {
            let sidebar = div()
                .relative()
                .w(px(left))
                .h_full()
                .child(self.render_sidebar(t, window, cx))
                .child(self.render_resize_edge(ResizeTarget::LeftSidebar, t, cx))
                .into_any_element();
            let tray = div()
                .relative()
                .w(px(right))
                .h_full()
                .child(self.render_right_tray(t, window, cx))
                .child(self.render_resize_edge(ResizeTarget::RightSidebar, t, cx))
                .into_any_element();
            vec![
                collapsible("sidebar-open", left_open, left, sidebar).into_any_element(),
                self.render_pdf_stage(t, window, cx).into_any_element(),
                collapsible("tray-open", right_open, right, tray).into_any_element(),
            ]
        } else {
            vec![self.render_welcome(t, cx).into_any_element()]
        };
        // Glass would show the app through the dissolving intro at once, so there it fades in.
        // It is all there before the intro has gone, so the desktop never shows through both.
        let progress = self.finished_onboarding_progress(cx);
        let fade_in = progress
            .filter(|_| t.glass_active)
            .map(|progress| (progress / 0.6).min(1.0));
        if modal_leaving {
            std::mem::swap(&mut self.modal, &mut self.closing_modal);
        }
        let modal = self.render_active_modal(t, window, cx);
        if modal_leaving {
            std::mem::swap(&mut self.modal, &mut self.closing_modal);
        }
        let modal = modal_fade
            .zip(modal)
            .map(|(p, modal)| p.fade(div().absolute().inset_0().child(modal)));
        let root = match fade_in {
            // No id, so nothing inside loses its state when this wrapper goes.
            Some(shown) => root.child(
                div()
                    .size_full()
                    .flex()
                    .flex_row()
                    .opacity(shown)
                    .children(screen)
                    .children(modal),
            ),
            None => root.children(screen).children(modal),
        };
        root.children(self.render_tutorial_coach(t, window, cx))
            .children(self.render_notice_fallback(t, window, cx))
            .children(self.render_paper_menu(t, window, cx))
            .children(self.render_resize_overlay(cx))
            .children(self.render_paper_drag(t, cx))
            .children(self.render_project_drag(cx))
            .children(self.render_finished_onboarding(t, progress, window, cx))
            .into_any_element()
    }
}
