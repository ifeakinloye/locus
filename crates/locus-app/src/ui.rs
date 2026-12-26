//! The small set of controls every screen is built from.

use std::panic::Location;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnimationExt, AnyElement, AnyView, App, AppContext, AssetSource, Bounds, ContentMask, Div,
    Element, ElementId, Entity, FontWeight, GlobalElementId, Hsla, InspectorElementId,
    InteractiveElement, IntoElement, LayoutId, MouseButton, ParentElement, Pixels, RenderImage,
    SharedString, SpringAnimation, SpringConfig, Stateful, StatefulInteractiveElement, Styled,
    Window, div, point, px, relative,
};
use gpui_component::Icon;
use gpui_component::input::{Input, InputState};
use gpui_component::tooltip::Tooltip;
use gpui_kit_assets::{Assets, IconName, icon_assets};
use image::{Frame, RgbaImage};

use crate::theme::Palette;

/// Text and line-height size expressed in `rems` so `window.set_rem_size(...)`
/// (Cmd+/Cmd- on macOS, Ctrl+/Ctrl- on Windows) scales UI typography smoothly everywhere.
/// At the default 16px rem size (100%), `ui_px(12.5)` resolves to exactly `12.5px`.
#[inline]
pub fn ui_px(px_at_100: f32) -> gpui::Rems {
    gpui::rems(px_at_100 / 16.0)
}

icon_assets!(
    ExtraIcons,
    [
        CircleArrowUp,
        CircleDashed,
        Download,
        Eraser,
        ExternalLink,
        FilePlus,
        Flag,
        FolderInput,
        Gauge,
        Keyboard,
        Link,
        ListChecks,
        Pin,
        PinOff,
        Quote,
        RotateCcw,
        ScanText,
        Share,
        StarFill,
        StickyNote,
        Target,
        Trash,
        Users,
        // Project symbols (`PROJECT_ICONS`) that the default bundle lacks.
        Activity,
        Apple,
        Atom,
        Award,
        Baby,
        Bandage,
        Bed,
        Biohazard,
        Bone,
        Bookmark,
        Brain,
        Briefcase,
        ClipboardList,
        Clock,
        Compass,
        Database,
        Dna,
        Dumbbell,
        Ear,
        Flame,
        FlaskConical,
        GraduationCap,
        HeartPulse,
        Hospital,
        Layers,
        Leaf,
        Library,
        Lightbulb,
        Microscope,
        Pill,
        Puzzle,
        Scale,
        ScrollText,
        Shield,
        Smartphone,
        Sprout,
        Stethoscope,
        Syringe,
        Tag,
        Telescope,
        TestTubes,
        Thermometer,
        Virus,
        Zap
    ]
);

/// A Lucide icon a project can have as its symbol.
pub struct ProjectIcon {
    pub slug: &'static str,
    pub icon: IconName,
    /// Space-separated words that search and auto-pick match.
    pub keywords: &'static str,
}

/// How a stored symbol says it is an icon (`icon:<slug>`) and not an emoji.
pub const PROJECT_ICON_PREFIX: &str = "icon:";

macro_rules! project_icons {
    ($($slug:literal $icon:ident $keywords:literal),* $(,)?) => {
        &[$(ProjectIcon { slug: $slug, icon: IconName::$icon, keywords: $keywords }),*]
    };
}

/// Medical and research icons first, so they win auto-pick ties over the general ones.
pub const PROJECT_ICONS: &[ProjectIcon] = project_icons![
    "microscope" Microscope "microscope laboratory assay biomarker histology pathology science research",
    "dna" Dna "dna gene genes genetic genomic genomics rna hereditary sequencing crispr",
    "brain" Brain "brain neuro neurology neurological cognitive cognition stroke dementia psychiatry psychological mental depression anxiety",
    "heart-pulse" HeartPulse "cardiac cardiovascular cardiology heart hypertension arrhythmia pulse",
    "heart" Heart "heart love wellbeing compassion palliative",
    "stethoscope" Stethoscope "stethoscope clinical clinic doctor physician nurse nursing primary-care",
    "pill" Pill "pill drug drugs medication pharmacological pharmacology antibiotic opioid ssri",
    "syringe" Syringe "syringe vaccine vaccines vaccination injection immunization immunisation insulin anesthesia anaesthesia",
    "flask-conical" FlaskConical "flask beaker chemistry chemical experiment compound preclinical",
    "test-tubes" TestTubes "test-tubes blood serum specimen samples diabetes glucose hematology haematology",
    "activity" Activity "activity monitoring signal ecg vital physical fitness",
    "hospital" Hospital "hospital inpatient ward emergency surgery surgical icu",
    "bone" Bone "bone fracture osteoporosis orthopaedic orthopedic musculoskeletal spine joint arthritis",
    "eye" Eye "eye eyes vision visual retina ophthalmic ophthalmology glaucoma",
    "ear" Ear "ear hearing auditory tinnitus audiology deaf",
    "baby" Baby "baby infant infants neonatal newborn birth preterm perinatal pregnancy pregnant maternal child children pediatric paediatric",
    "virus" Virus "virus viral infection infectious covid influenza hiv pathogen epidemic pandemic",
    "biohazard" Biohazard "biohazard hazard toxic toxicity toxicology contamination bacterial sepsis antimicrobial",
    "bandage" Bandage "bandage wound wounds injury injuries trauma burn burns ulcer dressing",
    "thermometer" Thermometer "thermometer fever temperature malaria heat hypothermia",
    "atom" Atom "atom physics radiation radiology radiotherapy nuclear imaging",
    "telescope" Telescope "telescope astronomy space scoping exploratory horizon",
    "apple" Apple "apple diet dietary nutrition nutritional food eating obesity weight metabolic",
    "dumbbell" Dumbbell "dumbbell exercise strength training sport fitness rehabilitation physiotherapy",
    "bed" Bed "bed sleep insomnia bedtime circadian apnea apnoea rest",
    "leaf" Leaf "leaf plant herbal botany ecology nature environment environmental sustainability",
    "sprout" Sprout "sprout seedling growth development developmental agriculture prevention",
    "book-open" BookOpen "book books reading literature review systematic synthesis reference",
    "library" Library "library collection archive catalog evidence",
    "scroll-text" ScrollText "scroll guideline guidelines history historical manuscript",
    "file-text" FileText "file paper document article report protocol screening",
    "folder" Folder "folder project files",
    "graduation-cap" GraduationCap "graduation education educational student students university school teaching learning academic",
    "clipboard-list" ClipboardList "clipboard checklist survey questionnaire audit",
    "users" Users "users people community family families social caregivers",
    "globe" Globe "globe global world international country countries climate epidemiology",
    "target" Target "target goal precision accuracy diagnostic",
    "tag" Tag "tag label category classification",
    "layers" Layers "layers stack overview umbrella meta-analysis",
    "database" Database "database registry dataset datasets informatics",
    "cpu" Cpu "cpu computer computing software technology engineering",
    "bot" Bot "bot robot ai artificial intelligence machine-learning algorithm llm automation chatbot",
    "smartphone" Smartphone "smartphone phone mobile app apps digital online internet telehealth mhealth",
    "shield" Shield "shield safety protection security privacy",
    "scale" Scale "scale balance law legal ethics ethical justice policy equity",
    "compass" Compass "compass direction navigation exploration",
    "clock" Clock "clock duration timing longitudinal chronic waiting",
    "award" Award "award excellence achievement",
    "bookmark" Bookmark "bookmark saved favorite favourite",
    "briefcase" Briefcase "briefcase work workplace occupational business employment economic",
    "lightbulb" Lightbulb "lightbulb idea innovation hypothesis insight",
    "flame" Flame "flame fire burnout stress inflammation",
    "sun" Sun "sun light daylight morning skin dermatology",
    "moon" Moon "moon night nighttime sleep melatonin",
    "zap" Zap "zap energy electric pain stimulation lightning",
    "puzzle" Puzzle "puzzle autism adhd neurodevelopmental problem-solving",
];

/// The icon a stored symbol names, if it is `icon:<slug>` with a slug in the catalog.
pub fn project_symbol_icon(symbol: &str) -> Option<IconName> {
    let slug = symbol.strip_prefix(PROJECT_ICON_PREFIX)?;
    PROJECT_ICONS
        .iter()
        .find(|entry| entry.slug == slug)
        .map(|entry| entry.icon)
}

/// A project's symbol: its Lucide icon, or the emoji as text. `None` when it has none.
pub fn render_project_symbol(symbol: Option<&str>, size: f32, color: Hsla) -> Option<AnyElement> {
    let symbol = symbol.filter(|s| !s.trim().is_empty())?;
    let slot = div().flex_shrink_0();
    let element = if symbol.starts_with(PROJECT_ICON_PREFIX) {
        // A slug this build doesn't know still gets an icon, never the raw `icon:` text.
        let name = project_symbol_icon(symbol).unwrap_or(IconName::BookOpen);
        slot.child(icon(name, size, color))
    } else {
        slot.text_size(crate::ui::ui_px(size))
            .text_color(color)
            .child(SharedString::from(symbol.to_string()))
    };
    Some(element.into_any_element())
}

const CHAT_BUBBLE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M7.9 20A9 9 0 1 0 4 16.1L2 22Z"/></svg>"#;

pub const CHAT_ICON_PATH: &str = "icons/locus-chat.svg";

const FILTER_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18"/><path d="M7 12h10"/><path d="M10 18h4"/></svg>"#;

pub const FILTER_ICON_PATH: &str = "icons/locus-filter.svg";

// Official brand SVG marks (Claude / Anthropic starburst, OpenAI blossom for Codex,
// Google Antigravity arch, Google Gemini 4-point star, OpenRouter routing mark).
const CLAUDE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="currentColor"><path d="m4.714 15.956 4.718-2.647.079-.23-.079-.128h-.23l-.789-.048-2.696-.073-2.337-.097-2.266-.122-.571-.121L0 11.784l.055-.352.48-.322.686.06 1.52.104 2.279.158 1.653.097 2.449.255h.389l.055-.158-.134-.097-.103-.097-2.356-1.596-2.55-1.688-1.336-.971-.723-.492-.364-.461-.158-1.008.656-.723.881.061.225.061.892.686 1.906 1.475 2.489 1.834.365.303.146-.103.018-.073-.164-.273-1.354-2.447-1.445-2.489-.644-1.032-.17-.619a3 3 0 0 1-.103-.729L6.283.134 6.696 0l.996.134.419.364.619 1.415 1.002 2.228 1.555 3.03.455.898.243.832.091.255h.158V9.01l.128-1.706.237-2.095.23-2.695.079-.76.377-.911.747-.492.583.28.48.686-.067.443-.285 1.851-.559 2.902-.364 1.943h.213l.242-.243.984-1.305 1.652-2.064.728-.82.85-.904.547-.431h1.032l.759 1.129-.34 1.166-1.063 1.348-.88 1.142-1.263 1.7-.79 1.36.073.11.188-.019 2.854-.607 1.542-.279 1.84-.316.832.389.091.395-.328.808-1.967.486-2.307.461-3.437.814-.042.03.048.061 1.549.146.662.036h1.621l3.018.225.789.522.474.638-.079.486-1.215.619-1.639-.388-3.825-.911-1.312-.328h-.182v.109l1.093 1.069 2.004 1.809 2.508 2.332.127.577-.322.455-.34-.048-2.204-1.658-.85-.747-1.925-1.621h-.128v.17l.444.649 2.343 3.522.121 1.081-.17.352-.607.213-.668-.122-1.372-1.924-1.415-2.168-1.142-1.943-.139.079-.674 7.256-.316.37-.729.279-.607-.461-.322-.747.322-1.475.388-1.925.316-1.53.285-1.9.17-.632-.012-.042-.14.018-1.433 1.967-2.179 2.945-1.724 1.845-.413.164-.717-.37.067-.662.401-.589 2.386-3.036 1.439-1.882.929-1.087-.006-.158h-.055l-6.332 4.117-1.129.146-.486-.455.061-.747.23-.243 1.907-1.312Z"/></svg>"#;

const CODEX_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="currentColor"><path d="M22.282 9.821a5.985 5.985 0 0 0-.516-4.91 6.046 6.046 0 0 0-6.51-2.9A6.065 6.065 0 0 0 4.981 4.18a5.985 5.985 0 0 0-3.998 2.9 6.046 6.046 0 0 0 .743 7.097 5.98 5.98 0 0 0 .51 4.911 6.051 6.051 0 0 0 6.515 2.9A5.985 5.985 0 0 0 13.26 24a6.056 6.056 0 0 0 5.772-4.206 5.99 5.99 0 0 0 3.997-2.9 6.056 6.056 0 0 0-.747-7.073zM13.26 22.43a4.476 4.476 0 0 1-2.876-1.04l.141-.081 4.779-2.758a.795.795 0 0 0 .392-.681v-6.737l2.02 1.168a.071.071 0 0 1 .038.052v5.583a4.504 4.504 0 0 1-4.494 4.494zM3.6 18.304a4.47 4.47 0 0 1-.535-3.014l.142.085 4.783 2.759a.771.771 0 0 0 .78 0l5.843-3.369v2.332a.08.08 0 0 1-.033.062L9.74 19.95a4.5 4.5 0 0 1-6.14-1.646zM2.34 7.896a4.485 4.485 0 0 1 2.366-1.973V11.6a.766.766 0 0 0 .388.676l5.815 3.355-2.02 1.168a.076.076 0 0 1-.071 0l-4.83-2.786A4.504 4.504 0 0 1 2.34 7.896zm16.597 3.855l-5.833-3.387L15.119 7.2a.076.076 0 0 1 .071 0l4.83 2.791a4.494 4.494 0 0 1-.676 8.105v-5.678a.79.79 0 0 0-.407-.667zm2.01-3.023l-.141-.085-4.774-2.782a.776.776 0 0 0-.785 0L9.409 9.23V6.897a.066.066 0 0 1 .028-.061l4.83-2.787a4.5 4.5 0 0 1 6.68 4.66zm-12.64 4.135l-2.02-1.164a.08.08 0 0 1-.038-.057V6.075a4.5 4.5 0 0 1 7.375-3.453l-.142.08L8.704 5.46a.795.795 0 0 0-.393.681zm1.097-2.365l2.602-1.5 2.607 1.5v2.999l-2.597 1.5-2.607-1.5Z"/></svg>"#;

// Traced from the Antigravity app icon. The colored marks are drawn from these two paths,
// which may only use absolute `M`, `C` and `Z` (see `mark_outline`).
const ANTIGRAVITY_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="currentColor"><path d="M12 2.55C14.88 2.55 15.85 5.58 16.8 8.24C17.76 10.93 18.25 15.92 21.54 19.63C23.03 21.26 20.87 21.4 20.03 20.58C15.98 17.92 15.87 12.36 12 12.55C8.13 12.36 8.02 17.92 3.97 20.58C3.13 21.4 0.97 21.26 2.46 19.63C5.75 15.92 6.24 10.93 7.2 8.24C8.15 5.58 9.12 2.55 12 2.55Z"/></svg>"#;

const GEMINI_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="currentColor"><path d="M12 1.5C12 7.3 16.7 12 22.5 12C16.7 12 12 16.7 12 22.5C12 16.7 7.3 12 1.5 12C7.3 12 12 7.3 12 1.5Z"/></svg>"#;

const OPENROUTER_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round"><path d="M3 12h4.2c3.8 0 4.6-6 9.3-6H21"/><path d="M7.2 12c3.8 0 4.6 6 9.3 6H21"/><path d="m18 3 3 3-3 3"/><path d="m18 15 3 3-3 3"/></svg>"#;

const LOCAL_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="20" height="14" x="2" y="3" rx="2"/><path d="M8 21h8"/><path d="M12 17v4"/></svg>"#;

const MIC_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 19v3"/><path d="M19 10v2a7 7 0 0 1-14 0v-2"/><rect x="9" y="2" width="6" height="13" rx="3"/></svg>"#;

const CLAUDE_ICON_PATH: &str = "icons/locus-claude.svg";
const CODEX_ICON_PATH: &str = "icons/locus-codex.svg";
const ANTIGRAVITY_ICON_PATH: &str = "icons/locus-antigravity.svg";
const GEMINI_ICON_PATH: &str = "icons/locus-gemini.svg";
const OPENROUTER_ICON_PATH: &str = "icons/locus-openrouter.svg";
const LOCAL_ICON_PATH: &str = "icons/locus-local.svg";
const MIC_ICON_PATH: &str = "icons/locus-mic.svg";

/// The icons this app draws itself.
const OWN_ICONS: [(&str, &[u8]); 9] = [
    (CHAT_ICON_PATH, CHAT_BUBBLE_SVG),
    (FILTER_ICON_PATH, FILTER_SVG),
    (CLAUDE_ICON_PATH, CLAUDE_SVG),
    (CODEX_ICON_PATH, CODEX_SVG),
    (ANTIGRAVITY_ICON_PATH, ANTIGRAVITY_SVG),
    (GEMINI_ICON_PATH, GEMINI_SVG),
    (OPENROUTER_ICON_PATH, OPENROUTER_SVG),
    (LOCAL_ICON_PATH, LOCAL_SVG),
    (MIC_ICON_PATH, MIC_SVG),
];

/// The component library's icons plus the few others this app draws.
pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> gpui::Result<Option<std::borrow::Cow<'static, [u8]>>> {
        if let Some((_, svg)) = OWN_ICONS.iter().find(|(own, _)| *own == path) {
            return Ok(Some(std::borrow::Cow::Borrowed(*svg)));
        }
        match ExtraIcons.load(path)? {
            Some(bytes) => Ok(Some(bytes)),
            None => Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        let mut paths = Assets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        if path.is_empty() || path == "icons" {
            paths.extend(OWN_ICONS.map(|(path, _)| path.into()));
        }
        Ok(paths)
    }
}

pub fn icon(name: IconName, size: f32, color: Hsla) -> Icon {
    Icon::new(name).size(px(size)).text_color(color)
}

/// Neutral 5-point filled star marking pay-as-you-go API-billed accounts.
pub fn billing_star_icon(size: f32, t: Palette) -> Icon {
    icon(IconName::StarFill, size, t.text_secondary)
}

pub fn chat_icon(size: f32, color: Hsla) -> Icon {
    own_icon(CHAT_ICON_PATH, size, color)
}

/// Three lines, longest first.
pub fn filter_icon(size: f32, color: Hsla) -> Icon {
    own_icon(FILTER_ICON_PATH, size, color)
}

/// The mark of a model's maker: `local`, `claude`/`anthropic_api`, `codex`/`openai_api`,
/// `antigravity`, `gemini`/`gemini_api`, or OpenRouter.
pub fn provider_icon(lab: &str, size: f32, color: Hsla) -> Icon {
    let path = match lab {
        "local" => LOCAL_ICON_PATH,
        "claude" | "anthropic_api" => CLAUDE_ICON_PATH,
        "codex" | "openai_api" => CODEX_ICON_PATH,
        "antigravity" => ANTIGRAVITY_ICON_PATH,
        "gemini" | "gemini_api" => GEMINI_ICON_PATH,
        _ => OPENROUTER_ICON_PATH,
    };
    own_icon(path, size, color)
}

/// A maker's mark in its own colors when `colored`, otherwise in `mono_color`. The Local,
/// OpenAI and OpenRouter marks have no color of their own.
pub fn provider_mark(lab: &str, size: f32, colored: bool, mono_color: Hsla) -> AnyElement {
    let picture = |image: Arc<RenderImage>| {
        gpui::img(image)
            .size(px(size))
            .flex_shrink_0()
            .into_any_element()
    };
    match lab {
        "local" => provider_icon(lab, size, mono_color).into_any_element(),
        "antigravity" if colored => picture(antigravity_colored_image()),
        "gemini" | "gemini_api" if colored => picture(gemini_colored_image()),
        "claude" | "anthropic_api" if colored => {
            provider_icon(lab, size, gpui::rgb(0xD97757).into()).into_any_element()
        }
        _ => provider_icon(lab, size, mono_color).into_any_element(),
    }
}

/// The Antigravity arch: blue legs, turning green, yellow and red toward the peak.
fn antigravity_colored_image() -> Arc<RenderImage> {
    // Color anchors in the mark's view box, placed as on the app icon.
    const STOPS: [(f32, f32, u32); 9] = [
        (10.0, 3.4, 0xFBBC04),
        (13.9, 3.4, 0xEA4335),
        (15.8, 6.6, 0xEA4335),
        (8.2, 8.4, 0x34A853),
        (12.0, 11.3, 0x3B82F6),
        (8.0, 13.0, 0x3B82F6),
        (16.4, 12.5, 0x4285F4),
        (5.0, 18.0, 0x3B82F6),
        (19.0, 18.0, 0x3B82F6),
    ];
    const SPREAD: f32 = 1.9;
    static IMAGE: OnceLock<Arc<RenderImage>> = OnceLock::new();
    IMAGE
        .get_or_init(|| {
            raster_mark(ANTIGRAVITY_SVG, |x, y| {
                let mut sum = [0.0; 3];
                let mut total = 0.0;
                for (sx, sy, hex) in STOPS {
                    let distance_sq = (x - sx).powi(2) + (y - sy).powi(2);
                    let weight = (-distance_sq / (2.0 * SPREAD * SPREAD)).exp() + 1e-9;
                    let color = channels(hex);
                    sum = std::array::from_fn(|i| sum[i] + color[i] * weight);
                    total += weight;
                }
                sum.map(|channel| channel / total)
            })
        })
        .clone()
}

/// The Gemini star: blue at the lower left, through indigo to coral at the upper right.
fn gemini_colored_image() -> Arc<RenderImage> {
    const STOPS: [(f32, u32); 4] = [
        (0.0, 0x1BA1E3),
        (0.3, 0x4285F4),
        (0.7, 0x9B72CB),
        (1.0, 0xD96570),
    ];
    static IMAGE: OnceLock<Arc<RenderImage>> = OnceLock::new();
    IMAGE
        .get_or_init(|| {
            raster_mark(GEMINI_SVG, |x, y| {
                let along = (((x - y) / 48.0 + 0.3) / 0.6).clamp(0.0, 1.0);
                let next = STOPS
                    .iter()
                    .position(|&(at, _)| along <= at)
                    .unwrap_or(STOPS.len() - 1)
                    .max(1);
                let ((from, a), (to, b)) = (STOPS[next - 1], STOPS[next]);
                let mix = (along - from) / (to - from);
                let (a, b) = (channels(a), channels(b));
                std::array::from_fn(|i| a[i] + (b[i] - a[i]) * mix)
            })
        })
        .clone()
}

/// The red, green and blue of `0xRRGGBB`, each from 0 to 255.
fn channels(hex: u32) -> [f32; 3] {
    [16, 8, 0].map(|shift| ((hex >> shift) & 0xFF) as f32)
}

/// The outline of one of the mark SVGs, as a polygon in its view box.
fn mark_outline(svg: &[u8]) -> Vec<(f32, f32)> {
    const STEPS: u8 = 12;
    let svg = std::str::from_utf8(svg).expect("mark is UTF-8");
    let path = svg
        .split(" d=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("mark has a path");
    let numbers: Vec<f32> = path
        .split([' ', 'M', 'C', 'Z'])
        .filter(|part| !part.is_empty())
        .map(|part| part.parse().expect("path number"))
        .collect();
    // The first pair is the start, and every six numbers after it are one cubic curve.
    let mut start = (numbers[0], numbers[1]);
    let mut points = vec![start];
    for curve in numbers[2..].as_chunks::<6>().0 {
        for step in 1..=STEPS {
            let t = f32::from(step) / f32::from(STEPS);
            let u = 1.0 - t;
            let weights = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
            let along = |p: [f32; 4]| (0..4).map(|i| weights[i] * p[i]).sum::<f32>();
            points.push((
                along([start.0, curve[0], curve[2], curve[4]]),
                along([start.1, curve[1], curve[3], curve[5]]),
            ));
        }
        start = (curve[4], curve[5]);
    }
    points
}

/// Even-odd test of a point against a closed polygon.
fn inside(outline: &[(f32, f32)], x: f32, y: f32) -> bool {
    let mut inside = false;
    let mut last = outline[outline.len() - 1];
    for &point in outline {
        if (point.1 > y) != (last.1 > y)
            && x < point.0 + (y - point.1) / (last.1 - point.1) * (last.0 - point.0)
        {
            inside = !inside;
        }
        last = point;
    }
    inside
}

/// A 64px picture of a mark filled by `shade`, sampled 4×4 per pixel for smooth edges.
fn raster_mark(svg: &[u8], shade: impl Fn(f32, f32) -> [f32; 3]) -> Arc<RenderImage> {
    const SIZE: u32 = 64;
    const SAMPLES: u32 = 4;
    let outline = mark_outline(svg);
    let unit = 24.0 / SIZE as f32;
    let image = RgbaImage::from_fn(SIZE, SIZE, |x, y| {
        let covered = (0..SAMPLES * SAMPLES)
            .filter(|i| {
                let sx = x as f32 + ((i % SAMPLES) as f32 + 0.5) / SAMPLES as f32;
                let sy = y as f32 + ((i / SAMPLES) as f32 + 0.5) / SAMPLES as f32;
                inside(&outline, sx * unit, sy * unit)
            })
            .count() as u32;
        let [r, g, b] = shade((x as f32 + 0.5) * unit, (y as f32 + 0.5) * unit)
            .map(|channel| channel.round() as u8);
        let alpha = (covered * 255 / (SAMPLES * SAMPLES)) as u8;
        // GPUI reads straight (not premultiplied) BGRA. Clear pixels keep their color so
        // that scaling the picture down leaves no dark fringe.
        image::Rgba([b, g, r, alpha])
    });
    Arc::new(RenderImage::new(vec![Frame::new(image)]))
}

pub fn mic_icon(size: f32, color: Hsla) -> Icon {
    own_icon(MIC_ICON_PATH, size, color)
}

fn own_icon(path: &'static str, size: f32, color: Hsla) -> Icon {
    Icon::empty().path(path).size(px(size)).text_color(color)
}

const TOOLTIP_W: f32 = 320.0;

/// Global UI flags read by tooltip builders so toggling `Show tooltips` updates every surface.
#[derive(Clone, Copy, Debug)]
pub struct UiPrefs {
    pub show_tooltips: bool,
}

impl gpui::Global for UiPrefs {}

fn tooltips_enabled(cx: &App) -> bool {
    cx.try_global::<UiPrefs>()
        .is_none_or(|prefs| prefs.show_tooltips)
}

fn empty_tooltip(_window: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|_| EmptyTooltipView).into()
}

struct EmptyTooltipView;
impl gpui::Render for EmptyTooltipView {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
        gpui::Empty
    }
}

pub fn tooltip(
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |window, cx| {
        if !tooltips_enabled(cx) {
            return empty_tooltip(window, cx);
        }
        Tooltip::new(text.clone())
            .max_w(px(TOOLTIP_W))
            .text_size(crate::ui::ui_px(12.))
            .build(window, cx)
    }
}

/// Explanation or error tooltip that stays visible even when general tooltips are turned off.
pub fn tooltip_always(
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |window, cx| {
        Tooltip::new(text.clone())
            .max_w(px(TOOLTIP_W))
            .text_size(crate::ui::ui_px(12.))
            .build(window, cx)
    }
}

/// Hotkey-style tooltip: action label on the left, muted shortcut hint on the right.
pub fn command_tooltip(
    command: crate::commands::Command,
    t: Palette,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let info = crate::commands::spec(command);
    command_tooltip_as(info.label, command, t)
}

/// Hotkey-style tooltip with a custom contextual label (e.g. "Unpin" for `PinPaper`).
pub fn command_tooltip_as(
    label: impl Into<SharedString>,
    command: crate::commands::Command,
    t: Palette,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let label = label.into();
    let shortcut: SharedString = crate::commands::spec(command).shortcut_text().into();
    move |window, cx| {
        if !tooltips_enabled(cx) {
            return empty_tooltip(window, cx);
        }
        let label = label.clone();
        let shortcut = shortcut.clone();
        Tooltip::element(move |_, _| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .child(div().text_color(t.text).child(label.clone()))
                .child(div().text_color(t.text_muted).child(shortcut.clone()))
        })
        .max_w(px(TOOLTIP_W))
        .text_size(crate::ui::ui_px(12.))
        .build(window, cx)
    }
}

/// A square icon button whose tooltip uses the hotkey-style command layout.
pub fn command_icon_button(
    id: impl Into<ElementId>,
    name: IconName,
    command: crate::commands::Command,
    t: Palette,
) -> Stateful<Div> {
    let info = crate::commands::spec(command);
    command_icon_button_as(id, name, info.label, command, t)
}

pub fn command_icon_button_as(
    id: impl Into<ElementId>,
    name: IconName,
    label: impl Into<SharedString>,
    command: crate::commands::Command,
    t: Palette,
) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(26.))
        .flex_shrink_0()
        .rounded(px(7.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(move |s| s.bg(t.hover_fill))
        .tooltip(command_tooltip_as(label, command, t))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(icon(name, 15., t.text_secondary))
}

/// A whole quote, which its chip shows only the start of, and where clicking leads.
pub fn quote_tooltip(
    quote: &str,
    page: u32,
    t: Palette,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let quote = SharedString::from(quote.split_whitespace().collect::<Vec<_>>().join(" "));
    move |window, cx| {
        let quote = quote.clone();
        Tooltip::element(move |_, _| {
            div()
                .py(px(3.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(div().line_height(crate::ui::ui_px(17.)).child(quote.clone()))
                .child(
                    div()
                        .text_color(t.text_secondary)
                        .child(format!("Jump to page {page}")),
                )
        })
        .max_w(px(TOOLTIP_W))
        .text_size(crate::ui::ui_px(12.))
        .build(window, cx)
    }
}

/// A square button that shows only an icon, so the tooltip is required.
pub fn icon_button(
    id: impl Into<ElementId>,
    name: IconName,
    tip: impl Into<SharedString>,
    t: Palette,
) -> Stateful<Div> {
    icon_button_custom(id, icon(name, 15., t.text_secondary), tip, t)
}

/// `icon_button` with an icon that is not in the library.
pub fn icon_button_custom(
    id: impl Into<ElementId>,
    glyph: Icon,
    tip: impl Into<SharedString>,
    t: Palette,
) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(26.))
        .flex_shrink_0()
        .rounded(px(7.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(move |s| s.bg(t.hover_fill))
        .tooltip(tooltip(tip))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(glyph)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    /// At most one per view.
    Primary,
    Secondary,
    /// No fill until hovered.
    Quiet,
    /// Takes something away.
    Destructive,
}

pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    kind: ButtonKind,
    t: Palette,
) -> Stateful<Div> {
    button_enabled(id, label, kind, true, t)
}

/// Same geometry and fill as [`button`], omitting hover styling and pointer cursor when disabled.
pub fn button_enabled(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    kind: ButtonKind,
    enabled: bool,
    t: Palette,
) -> Stateful<Div> {
    let (bg, hover, fg) = match kind {
        ButtonKind::Primary => (t.primary_bg, t.primary_hover, t.primary_fg),
        ButtonKind::Secondary => (t.selected_fill, t.island_btn_hover, t.text),
        ButtonKind::Quiet => (gpui::transparent_black(), t.hover_fill, t.text_secondary),
        ButtonKind::Destructive => (t.red_soft, t.red_hl, t.red),
    };
    div()
        .id(id)
        .h(px(28.))
        .px(px(11.))
        .flex_shrink_0()
        .rounded(px(8.))
        .bg(bg)
        .text_color(fg)
        .text_size(crate::ui::ui_px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .when(enabled, |el| {
            el.cursor_pointer().hover(move |s| s.bg(hover))
        })
        .when(!enabled, |el| el.opacity(0.45).cursor_default())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(label.into())
}

/// Slides and fades a confirmation in from the right as it appears. It is still under
/// reduced motion, which includes "Disable animations".
pub fn confirm_in(id: impl Into<ElementId>, confirmation: Div) -> impl IntoElement {
    confirmation.relative().with_spring(
        id,
        SpringAnimation::new(SpringConfig::new(520.0, 36.0, 1.0))
            .to(1.0)
            .from(0.0),
        |el, shown| {
            el.opacity(shown.clamp(0.0, 1.0))
                .left(px(8.0 * (1.0 - shown)))
        },
    )
}

/// Fades a menu or floating bar down into place as it opens, still under reduced motion.
/// It moves by margin, so an absolutely placed element keeps its position.
pub fn drop_in(
    element: impl Styled + IntoElement + 'static,
    id: impl Into<ElementId>,
) -> impl IntoElement {
    element.with_spring(
        id,
        SpringAnimation::new(SpringConfig::new(420.0, 32.0, 1.0))
            .to(1.0)
            .from(0.0),
        |el, shown| {
            el.mt(px((shown - 1.0) * 6.0))
                .opacity(shown.clamp(0.0, 1.0))
        },
    )
}

/// A quiet button with a plus, for adding something in place.
pub fn add_button(id: impl Into<ElementId>, label: &'static str, t: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(28.))
        .px(px(8.))
        .flex_shrink_0()
        .rounded(px(8.))
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(crate::ui::ui_px(12.5))
        .text_color(t.text_secondary)
        .cursor_pointer()
        .hover(move |s| s.bg(t.hover_fill))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(icon(IconName::Plus, 13., t.text_secondary))
        .child(label)
}

pub fn switch(id: impl Into<ElementId>, on: bool, t: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .w(px(28.))
        .h(px(16.))
        .flex_shrink_0()
        .rounded_full()
        .p(px(2.))
        .bg(if on { t.switch_on_bg } else { t.switch_off_bg })
        .flex()
        .items_center()
        .cursor_pointer()
        .when(on, |el| el.justify_end())
        .child(div().size(px(12.)).rounded_full().bg(t.switch_knob))
}

/// One choice in a row of mutually exclusive ones. Wrap them in `segments`.
pub fn segment(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
    t: Palette,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(24.))
        .px(px(10.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .text_size(crate::ui::ui_px(12.))
        .cursor_pointer()
        .map(|el| {
            if selected {
                el.bg(if t.is_dark {
                    t.island_btn_hover
                } else {
                    t.card_bg
                })
                .text_color(t.text)
                .shadow(vec![t.card_shadow()])
            } else {
                el.text_color(t.text_secondary)
                    .hover(move |s| s.text_color(t.text))
            }
        })
        .child(label.into())
}

pub fn segments(t: Palette) -> Div {
    div()
        .p(px(2.))
        .rounded(px(8.))
        .bg(t.hover_fill)
        .flex()
        .flex_shrink_0()
}

/// The filled box around a text input.
pub fn field(t: Palette) -> Div {
    div()
        .px(px(2.))
        .rounded(px(8.))
        .bg(t.hover_fill)
        .flex()
        .items_center()
        .text_size(crate::ui::ui_px(12.5))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

pub fn text_field(state: &Entity<InputState>, t: Palette) -> Div {
    field(t).h(px(30.)).child(
        Input::new(state)
            .appearance(false)
            .w_full()
            .text_size(crate::ui::ui_px(12.5)),
    )
}

/// A floating surface. It takes clicks, so nothing behind it reacts.
pub fn popover(t: Palette) -> Div {
    div()
        .occlude()
        .rounded(px(11.))
        .bg(t.popover_bg)
        .border(px(0.5))
        .border_color(t.island_ring)
        .shadow(vec![t.popover_shadow()])
}

pub fn menu_item(
    id: impl Into<ElementId>,
    name: IconName,
    label: impl Into<SharedString>,
    t: Palette,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(30.))
        .px(px(8.))
        .rounded(px(7.))
        .flex()
        .items_center()
        .gap(px(9.))
        .text_size(crate::ui::ui_px(12.5))
        .text_color(t.text)
        .cursor_pointer()
        .hover(move |s| s.bg(t.hover_fill))
        .child(icon(name, 14., t.text_secondary))
        .child(div().flex_1().min_w_0().truncate().child(label.into()))
}

/// A dropdown option row with no leading icon and a trailing check when selected.
pub fn menu_choice(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
    t: Palette,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(28.))
        .px(px(8.))
        .rounded(px(7.))
        .flex()
        .items_center()
        .gap(px(8.))
        .text_size(crate::ui::ui_px(12.5))
        .text_color(t.text)
        .cursor_pointer()
        .hover(move |s| s.bg(t.hover_fill))
        .child(div().flex_1().min_w_0().truncate().child(label.into()))
        .when(selected, |el| {
            el.child(icon(IconName::Check, 13., t.accent).flex_shrink_0())
        })
}

const ENTER: Duration = Duration::from_millis(160);
const EXIT: Duration = Duration::from_millis(120);
/// How far a menu travels as it opens or closes.
const TRAVEL: f32 = 4.0;

pub(crate) struct Slot<T> {
    value: Option<T>,
    open: bool,
    from: f32,
    since: Instant,
}

impl<T: Clone> Slot<T> {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            value: None,
            open: false,
            from: 0.0,
            since: now,
        }
    }

    pub(crate) fn shown(&self, now: Instant) -> f32 {
        let (to, full) = if self.open { (1.0, ENTER) } else { (0.0, EXIT) };
        let left = (to - self.from).abs();
        if left == 0.0 {
            return to;
        }
        let elapsed = now.saturating_duration_since(self.since).as_secs_f32();
        let t = (elapsed / (full.as_secs_f32() * left)).min(1.0);
        self.from + (to - self.from) * (1.0 - (1.0 - t).powi(3))
    }

    pub(crate) fn step(
        &mut self,
        current: Option<T>,
        now: Instant,
        still: bool,
    ) -> Option<Presence<T>> {
        let open = current.is_some();
        if open != self.open {
            // Turning round part way starts from where it is.
            let shown = self.shown(now);
            (self.from, self.since, self.open) = (shown, now, open);
        }
        if still {
            self.from = if open { 1.0 } else { 0.0 };
        }
        let shown = self.shown(now);
        if open {
            self.value = current;
        } else if shown <= 0.0 {
            self.value = None;
        }
        self.value.clone().map(|value| Presence {
            value,
            shown,
            leaving: !open,
        })
    }
}

/// Something that floats, while it is on screen: opening, open, or on its way out.
pub struct Presence<T> {
    /// What it shows. While leaving, the last thing it showed.
    pub value: T,
    pub shown: f32,
    pub leaving: bool,
}

/// Keeps a menu, pill or dialog drawn until it has faded away. `current` is what to show, or
/// `None` once closed. Call it on every frame, open or not, or it never sees the close.
pub fn presence<T: Clone + 'static>(
    id: impl Into<ElementId>,
    current: Option<T>,
    window: &mut Window,
    cx: &mut App,
) -> Option<Presence<T>> {
    let now = cx.background_executor().now();
    let still = cx.reduce_motion();
    let slot = window.use_keyed_state(id, cx, |_, _| Slot::new(now));
    let presence = slot.update(cx, |slot, _| slot.step(current, now, still));
    if presence.as_ref().is_some_and(|p| p.leaving || p.shown < 1.0) {
        window.request_animation_frame();
    }
    presence
}

impl<T> Presence<T> {
    /// Fades and slides a menu. Goes inside `deferred`, never around it.
    pub fn apply(&self, el: impl Styled + IntoElement) -> Fading {
        Fading {
            dy: px((self.shown - 1.0) * TRAVEL),
            ..self.fade(el)
        }
    }

    /// Fades and slides an upward-opening popover into place from its trigger below.
    pub fn rise(&self, el: impl Styled + IntoElement) -> Fading {
        Fading {
            dy: px((1.0 - self.shown) * TRAVEL),
            ..self.fade(el)
        }
    }

    /// Fades in place.
    pub fn fade(&self, el: impl Styled + IntoElement) -> Fading {
        self.inert(el.opacity(self.shown))
    }

    /// Leaves the look to the caller, and only takes away its hitboxes on the way out.
    pub fn inert(&self, el: impl IntoElement) -> Fading {
        Fading {
            child: el.into_any_element(),
            dy: px(0.),
            inert: self.leaving,
        }
    }
}

/// Paints its child but leaves it no hitboxes, so whatever is underneath stays usable. GPUI has
/// no `pointer-events: none`.
pub fn inert(el: impl IntoElement) -> Fading {
    Fading {
        child: el.into_any_element(),
        dy: px(0.),
        inert: true,
    }
}

pub struct Fading {
    child: AnyElement,
    dy: Pixels,
    inert: bool,
}

// Do not also implement `IntoElement`: GPUI has a blanket impl for every `Element` (E0119).
impl Element for Fading {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        // The child's own layout node, so an absolutely placed menu keeps its containing block.
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        // A hitbox is clipped to the mask it is made under; painting has its own.
        let mask = self.inert.then(|| ContentMask {
            bounds: Bounds::default(),
        });
        window.with_content_mask(mask, |window| {
            window.with_element_offset(point(px(0.), self.dy), |window| {
                self.child.prepaint(window, cx);
            })
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

/// How much of a limit is left, with an optional tick where even use would have left it.
pub fn limit_bar(
    left_pct: f32,
    expected_left_pct: Option<f32>,
    bar_color: Hsla,
    t: Palette,
) -> Div {
    let depleted = left_pct <= 0.5 && bar_color == t.red;
    let track_bg = if depleted {
        t.red_soft
    } else {
        t.selected_fill
    };
    let tick = expected_left_pct.filter(|&exp| left_pct > 0.5 && exp > 2.0 && exp < 98.0);
    div()
        .relative()
        .w_full()
        .h(px(12.))
        .flex()
        .items_center()
        .child(
            div()
                .w_full()
                .h(px(6.))
                .rounded_full()
                .bg(track_bg)
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .rounded_full()
                        .bg(bar_color)
                        .w(relative((left_pct / 100.0).clamp(0.0, 1.0))),
                ),
        )
        .when_some(tick, |el, exp| {
            el.child(
                div()
                    .absolute()
                    .top(px(1.))
                    .left(relative((exp / 100.0).clamp(0.0, 1.0)))
                    .ml(px(-0.75))
                    .w(px(1.5))
                    .h(px(10.))
                    .rounded_full()
                    .bg(t.text.opacity(0.55)),
            )
        })
}

pub fn dot(size: f32, color: Hsla) -> Div {
    div()
        .size(px(size))
        .rounded_full()
        .flex_shrink_0()
        .bg(color)
}

/// A title, an optional explanation and the buttons that fix the emptiness.
pub fn empty_state(
    title: impl Into<SharedString>,
    detail: Option<SharedString>,
    actions: impl IntoIterator<Item = gpui::AnyElement>,
    t: Palette,
) -> Div {
    let actions: Vec<_> = actions.into_iter().collect();
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(6.))
        .child(
            div()
                .text_size(crate::ui::ui_px(15.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.text)
                .child(title.into()),
        )
        .when_some(detail, |el, detail| {
            el.child(
                div()
                    .max_w(px(340.))
                    .text_center()
                    .text_size(crate::ui::ui_px(12.5))
                    .line_height(crate::ui::ui_px(18.))
                    .text_color(t.text_secondary)
                    .child(detail),
            )
        })
        .when(!actions.is_empty(), |el| {
            el.child(div().pt(px(10.)).flex().gap(px(8.)).children(actions))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_project_icon_is_bundled_under_one_slug() {
        let mut slugs = std::collections::HashSet::new();
        for entry in PROJECT_ICONS {
            assert!(slugs.insert(entry.slug), "{} is listed twice", entry.slug);
            let path = entry.icon.path();
            assert_eq!(path.as_ref(), format!("icons/{}.svg", entry.slug));
            assert!(
                matches!(AppAssets.load(&path), Ok(Some(_))),
                "{path} is not bundled"
            );
        }
    }

    #[test]
    fn sidebar_utility_icons_are_bundled() {
        for name in [
            IconName::Settings,
            IconName::Gauge,
            IconName::CircleArrowUp,
            IconName::CircleDashed,
            IconName::CircleCheck,
            IconName::CircleAlert,
            IconName::RotateCw,
            IconName::ArrowDown,
            IconName::ChevronRight,
            IconName::RefreshCw,
        ] {
            let path = name.path();
            assert!(
                matches!(AppAssets.load(&path), Ok(Some(_))),
                "{path} is not bundled"
            );
        }
    }

    #[test]
    fn a_symbol_is_an_icon_only_with_the_prefix_and_a_known_slug() {
        assert_eq!(
            project_symbol_icon("icon:heart-pulse"),
            Some(IconName::HeartPulse)
        );
        assert_eq!(project_symbol_icon("heart-pulse"), None);
        assert_eq!(project_symbol_icon("icon:nope"), None);
        assert_eq!(project_symbol_icon("🧬"), None);
    }
}
