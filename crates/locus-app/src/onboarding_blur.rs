//! Real Gaussian blur for the onboarding step transitions.
//!
//! GPUI has no per-element blur, so each moving group of a step is described by a [`GroupSpec`],
//! redrawn into a transparent picture with CoreGraphics, blurred at four strengths with Accelerate
//! box convolutions, and crossfaded over the live element. At rest only the live element is drawn.
//!
//! Without CoreText (not macOS) there are no pictures, and the groups simply fade and slide.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use gpui::{
    BackgroundExecutor, Bounds, Corners, IntoElement, RenderImage, SharedString, Styled, Task,
    canvas, point, px, size,
};
use locus_ai::BuiltInBlurSpec;

use crate::theme::Palette;

/// Room around a picture, in logical px, for the blur to spread into.
pub const BLUR_PAD: f32 = 56.0;
/// The four blur strengths of a group, in logical px, sharpest first. The first is barely soft,
/// so the last step to the live element reads as focus arriving rather than as two pictures.
const SIGMAS: [f32; 4] = [1.0, 3.0, 7.5, 16.0];
/// The share of logical resolution each strength is kept at. A blurred picture holds no fine
/// detail, so the GPU scales it back up without loss.
const SCALES: [f32; 4] = [1.0, 0.5, 0.5, 0.25];
/// The blur amount (0 to 1) at which each of the five layers, live first, is shown alone.
const FOCUS_STOPS: [f32; 5] = [0.0, 0.30, 0.56, 0.80, 1.0];

/// The outer rim of a picture, faded so the widest blur ends without an edge.
const FEATHER: f32 = 18.0;
/// How much of that rim is left unpainted: one texel of the softest picture.
const EDGE: f32 = 4.0;

// --- Curves ---------------------------------------------------------------------------------

/// CSS `cubic-bezier(x1, y1, x2, y2)` at time `t`.
pub fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let along = |a: f32, b: f32, s: f32| {
        let u = 1.0 - s;
        3.0 * u * u * s * a + 3.0 * u * s * s * b + s * s * s
    };
    let (mut low, mut high) = (0.0_f32, 1.0_f32);
    for _ in 0..24 {
        let mid = 0.5 * (low + high);
        if along(x1, x2, mid) < t {
            low = mid;
        } else {
            high = mid;
        }
    }
    along(y1, y2, 0.5 * (low + high))
}

/// The share of each layer at `blur_t`, where `stops` says where each one is alone. Only two
/// neighbours are ever shown, and the shares sum to 1.
fn weights_at<const N: usize>(stops: [f32; N], blur_t: f32) -> [f32; N] {
    let t = blur_t.clamp(0.0, 1.0);
    let mut weights = [0.0; N];
    let upper = (1..N).find(|&i| t <= stops[i]).unwrap_or(N - 1);
    let from = stops[upper - 1];
    let s = ((t - from) / (stops[upper] - from)).clamp(0.0, 1.0);
    let s = s + 0.25 * (s * s * (3.0 - 2.0 * s) - s);
    weights[upper - 1] = 1.0 - s;
    weights[upper] = s;
    weights
}

/// Source-over attenuates the lower layer by (1 - alpha_above). Undo that
/// exactly on solid areas. Only adjacent levels overlap.
fn over<const N: usize>(weights: [f32; N], master: f32, coverage: [f32; N]) -> [f32; N] {
    std::array::from_fn(|i| {
        if weights[i] == 0.0 {
            return 0.0;
        }
        let above = weights.get(i + 1).copied().unwrap_or(0.0);
        if above == 0.0 {
            return master * weights[i];
        }
        let remaining = 1.0 - master * coverage[i];
        master * weights[i] / (weights[i] + remaining * above)
    })
}

/// How much of the live element and the 1, 3, 7.5 and 16px pictures make up a blur of
/// `blur_t` (0 to 1).
pub fn focus_weights(blur_t: f32) -> [f32; 5] {
    weights_at(FOCUS_STOPS, blur_t)
}

impl Pyramid {
    /// The opacity to paint each layer with, sharpest first, each one over the one before.
    pub fn opacities(&self, blur: f32, master: f32) -> [f32; 5] {
        let coverage = std::array::from_fn(|i| self.levels.get(i).map_or(0., |l| l.coverage));
        over(focus_weights(blur), master, coverage)
    }
}

/// One blurred picture, and the logical size to draw it at.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
struct Level {
    coverage: f32,
    image: Arc<RenderImage>,
    w: f32,
    h: f32,
}

/// A group rasterized at four blur strengths, sharpest first.
pub struct Pyramid {
    levels: [Level; 4],
}

/// The picture of one blur level over its group. Fill the parent with it: it reaches
/// `BLUR_PAD` beyond the group's edges.
pub fn blur_layer(pyramid: &Arc<Pyramid>, level: usize) -> impl IntoElement {
    let level = &pyramid.levels[level];
    let (image, w, h) = (level.image.clone(), level.w, level.h);
    canvas(
        |_, _, _| (),
        move |group, (), window, _| {
            let origin = group.origin - point(px(BLUR_PAD), px(BLUR_PAD));
            let at = Bounds::new(origin, size(px(w), px(h)));
            let shown = at.dilate(px(-EDGE));
            let _ = window.paint_image(shown, at, Corners::default(), image.clone(), 0, false);
        },
    )
    .absolute()
    .inset_0()
}

// --- What a group looks like ----------------------------------------------------------------

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct ProviderRowSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub billing: &'static str,
    pub is_api: bool,
    pub status: String,
    pub ready: bool,
    pub warning: bool,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub enum ProviderSetupKind {
    ApiKey {
        name: String,
        env_var: &'static str,
        oauth: bool,
        env_managed: bool,
        connected: bool,
        exhausted: bool,
        signing_in: bool,
        verifying: bool,
        typed: bool,
        has_error: bool,
    },
    Cli {
        needs_install: bool,
        installing: bool,
        signing_in: bool,
        connected: bool,
        has_error: bool,
        button_label: &'static str,
    },
    LocalBuiltIn(BuiltInBlurSpec),
    LocalExternal {
        endpoint: u8,
        has_error: bool,
    },
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct ProviderSetupSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub is_api: bool,
    pub status: &'static str,
    pub ready: bool,
    pub warning: bool,
    pub body: ProviderSetupKind,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum FolderStatusTone {
    Muted,
    Good,
    Error,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub enum ProviderCardSpec {
    List(Vec<ProviderRowSpec>),
    ApiKeys {
        status: String,
        ready: bool,
        warning: bool,
        rows: Vec<ProviderRowSpec>,
    },
    Setup(ProviderSetupSpec),
}

/// Everything drawn in one group of an onboarding step. Any change redraws the pictures.
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub enum GroupSpec {
    Heading {
        title: &'static str,
        lede: Option<&'static str>,
    },
    Providers(ProviderCardSpec),
    ProvidersFooter {
        show_back: bool,
        later: bool,
        next: &'static str,
        enabled: bool,
        primary: bool,
    },
    Folder {
        /// Whether the `New folder` view is active (`false` = `Browse`).
        new_tab: bool,
        name: String,
        display_path: String,
        parent_display_path: String,
        new_name: String,
        status: String,
        status_tone: FolderStatusTone,
        show_reset: bool,
        show_open: bool,
        show_missing_icon: bool,
    },
    FolderFooter {
        later: bool,
        next: &'static str,
    },
    /// Label and whether this is the primary action.
    StartAction(&'static str, bool),
    QuietAction(&'static str),
}

/// The key includes all inputs to the painter, including user-selected colors and font.
type CachedGroup = (u64, Arc<Pyramid>);

fn group_picture(
    previous: Option<CachedGroup>,
    spec: &GroupSpec,
    t: Palette,
    font: &str,
) -> Option<CachedGroup> {
    let mut hasher = DefaultHasher::new();
    spec.hash(&mut hasher);
    format!("{t:?}").hash(&mut hasher);
    font.hash(&mut hasher);
    let key = hasher.finish();
    if previous.as_ref().is_some_and(|(built, _)| *built == key) {
        return previous;
    }
    Some((key, Arc::new(picture(spec, t, font)?)))
}

/// A transition reads an immutable set of pictures. Build independent groups
/// concurrently, then publish the complete set before advancing the clock.
#[derive(Default)]
pub struct BlurCache {
    entries: HashMap<(usize, usize), CachedGroup>,
}

impl BlurCache {
    pub fn prepare(
        &self,
        steps: Vec<(usize, Vec<GroupSpec>)>,
        palette: Palette,
        font: SharedString,
        executor: &BackgroundExecutor,
    ) -> Task<Self> {
        let mut jobs = Vec::new();
        for (step, groups) in steps {
            for (i, spec) in groups.into_iter().enumerate() {
                let slot = (step, i);
                let previous = self.entries.get(&slot).cloned();
                let font = font.clone();
                jobs.push((
                    slot,
                    executor.spawn(async move { group_picture(previous, &spec, palette, &font) }),
                ));
            }
        }
        executor.spawn(async move {
            let mut entries = HashMap::new();
            for (slot, job) in jobs {
                if let Some(group) = job.await {
                    entries.insert(slot, group);
                }
            }
            Self { entries }
        })
    }

    pub fn groups<const N: usize>(&self, step: usize) -> [Option<Arc<Pyramid>>; N] {
        std::array::from_fn(|group| self.entries.get(&(step, group)).map(|(_, p)| p.clone()))
    }

    /// Keep only the pictures of the steps on screen.
    pub fn retain_steps(&mut self, steps: &[usize]) {
        self.entries.retain(|(step, _), _| steps.contains(step));
    }
}

#[cfg(not(target_os = "macos"))]
fn picture(_: &GroupSpec, _: Palette, _: &str) -> Option<Pyramid> {
    None
}

#[cfg(target_os = "macos")]
fn picture(spec: &GroupSpec, t: Palette, font: &str) -> Option<Pyramid> {
    let mut picture = painter::build_pyramid(
        &painter::draw(spec, t, font),
        (!t.glass_active).then_some(t.window_solid),
        SIGMAS,
        SCALES,
    );
    if t.glass_active && matches!(spec, GroupSpec::Providers { .. } | GroupSpec::Folder { .. }) {
        // The controls travel and focus with their panel. Use the actual tint
        // behind them, so ink from labels cannot make the glass itself pulse.
        for level in &mut picture.levels {
            level.coverage = t.glass_card_bg.a;
        }
    }
    Some(picture)
}

/// Draws a group the way its live elements lay it out, 600px wide.
#[cfg(target_os = "macos")]
mod painter {
    use std::ffi::c_void;
    use std::sync::Arc;

    use core_foundation::attributed_string::CFMutableAttributedString;
    use core_foundation::base::{CFRange, TCFType};
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::number::CFNumber;
    use core_foundation::string::CFString;
    use core_graphics::base::kCGImageAlphaPremultipliedLast;
    use core_graphics::color_space::CGColorSpace;
    use core_graphics::context::{CGContext, CGLineCap, CGLineJoin};
    use core_graphics::geometry::{CGPoint, CGRect, CGSize};
    use core_text::font::{
        CTFont, kCTFontSystemFontType, new_from_descriptor, new_ui_font_for_language,
    };
    use core_text::font_descriptor::{
        kCTFontFamilyNameAttribute, kCTFontTraitsAttribute, kCTFontWeightTrait, new_from_attributes,
    };
    use core_text::line::CTLine;
    use core_text::string_attributes::{
        kCTFontAttributeName, kCTForegroundColorFromContextAttributeName,
    };
    use gpui::{Hsla, RenderImage, Rgba};
    use image::{Frame, RgbaImage};
    use locus_ai::SECRET_STORE_NAME;

    use super::{
        BLUR_PAD, BuiltInBlurSpec, FEATHER, FolderStatusTone, GroupSpec, Level, ProviderCardSpec,
        ProviderSetupKind, Pyramid,
    };
    use crate::onboarding::{
        FOLDER_BODY_H, FOLDER_FOOTER_H, FOLDER_HEADER_H, FOLDER_SEG_W, FOLDER_TRACK_H,
        FOLDER_TRACK_PAD, OPEN_FOLDER_LABEL,
    };
    use crate::theme::{DEFAULT_FONT_FAMILY, Palette};

    // --- Pixels -----------------------------------------------------------------------------

    const DRAWN: f32 = 1.0;

    /// A picture in premultiplied RGBA, 0 to 1. Blurring premultiplied color keeps clear pixels
    /// from darkening the edges around them.
    #[derive(Clone)]
    pub(super) struct Buffer {
        pub w: usize,
        pub h: usize,
        pub px: Vec<[f32; 4]>,
    }

    impl Buffer {
        pub fn new(w: usize, h: usize) -> Self {
            Self {
                w,
                h,
                px: vec![[0.0; 4]; w * h],
            }
        }

        /// Half the size, each pixel the mean of four.
        fn halved(&self) -> Self {
            let mut out = Self::new(self.w.div_ceil(2), self.h.div_ceil(2));
            for (y, line) in self.px.chunks_exact(self.w).enumerate() {
                let row = &mut out.px[(y / 2) * out.w..][..out.w];
                for (pair, into) in line.chunks(2).zip(row) {
                    for p in pair {
                        let [r, g, b, a] = *p;
                        let [or, og, ob, oa] = *into;
                        *into = [or + r * 0.25, og + g * 0.25, ob + b * 0.25, oa + a * 0.25];
                    }
                }
            }
            out
        }

        /// Gaussian blur of `sigma` pixels, as three box blurs across and three down.
        pub fn blurred(&self, sigma: f32) -> Self {
            let mut a = self.clone();
            let mut b = Self::new(self.w, self.h);
            for width in box_widths(sigma) {
                convolve(&a, &mut b, width, 1);
                convolve(&b, &mut a, 1, width);
            }
            a
        }

        /// Resolve translucent ink against the actual backing color before crossfading.
        pub(super) fn resolve_surface(&mut self, bg: Rgba) {
            for [r, g, b, a] in &mut self.px {
                if *a > 0. && *a < 1. {
                    let alpha = (*a * 24.).min(1.);
                    let backing = alpha - *a;
                    *r += bg.r * backing;
                    *g += bg.g * backing;
                    *b += bg.b * backing;
                    *a = alpha;
                }
            }
        }

        /// Fade the outermost `rim` pixels to nothing.
        pub fn feather(&mut self, rim: f32) {
            let ramp = |i: usize, len: usize| {
                let d = i.min(len - 1 - i) as f32;
                let s = (d / rim).clamp(0.0, 1.0);
                s * s * (3.0 - 2.0 * s)
            };
            let columns: Vec<f32> = (0..self.w).map(|x| ramp(x, self.w)).collect();
            let h = self.h;
            for (y, line) in self.px.chunks_exact_mut(self.w).enumerate() {
                let fy = ramp(y, h);
                for (p, fx) in line.iter_mut().zip(&columns) {
                    let f = fy * fx;
                    if f < 1.0 {
                        let [r, g, b, a] = *p;
                        *p = [r * f, g * f, b * f, a * f];
                    }
                }
            }
        }

        /// Straight (not premultiplied) BGRA, which is what GPUI reads.
        pub fn to_bgra(&self) -> Vec<u8> {
            let mut out = vec![0_u8; self.px.len() * 4];
            for (p, into) in self.px.iter().zip(out.as_chunks_mut::<4>().0) {
                let [r, g, b, a] = *p;
                let un = if a > 1e-6 { 255.0 / a } else { 0.0 };
                into[0] = (b * un + 0.5) as u8;
                into[1] = (g * un + 0.5) as u8;
                into[2] = (r * un + 0.5) as u8;
                into[3] = (a * 255.0 + 0.5) as u8;
            }
            out
        }
    }

    /// The widths of three box blurs that together match a Gaussian of `sigma`.
    fn box_widths(sigma: f32) -> [usize; 3] {
        let target = 12.0 * sigma * sigma;
        let mut narrow = (target / 3.0 + 1.0).sqrt().floor() as i32;
        if narrow % 2 == 0 {
            narrow -= 1;
        }
        let n = narrow as f32;
        let narrow_passes =
            ((target - 3.0 * n * n - 12.0 * n - 9.0) / (-4.0 * n - 4.0)).round() as i32;
        std::array::from_fn(|i| {
            let width = if (i as i32) < narrow_passes {
                narrow
            } else {
                narrow + 2
            };
            width.max(1) as usize
        })
    }

    #[repr(C)]
    struct VImageBuffer {
        data: *mut c_void,
        height: usize,
        width: usize,
        row_bytes: usize,
    }

    const BACKGROUND_FILL: u32 = 4;

    #[link(name = "Accelerate", kind = "framework")]
    unsafe extern "C" {
        fn vImageConvolve_ARGBFFFF(
            src: *const VImageBuffer,
            dest: *const VImageBuffer,
            temp: *mut c_void,
            offset_x: usize,
            offset_y: usize,
            kernel: *const f32,
            kernel_height: u32,
            kernel_width: u32,
            background: *const f32,
            flags: u32,
        ) -> isize;
    }

    fn convolve(src: &Buffer, dst: &mut Buffer, width: usize, height: usize) {
        let kernel = vec![1.0 / (width * height) as f32; width * height];
        let describe = |data: *const [f32; 4], w: usize, h: usize| VImageBuffer {
            data: data.cast_mut().cast(),
            height: h,
            width: w,
            row_bytes: w * size_of::<[f32; 4]>(),
        };
        let from = describe(src.px.as_ptr(), src.w, src.h);
        let into = describe(dst.px.as_mut_ptr(), dst.w, dst.h);
        let clear = [0.0_f32; 4];
        let error = unsafe {
            vImageConvolve_ARGBFFFF(
                &from,
                &into,
                std::ptr::null_mut(),
                0,
                0,
                kernel.as_ptr(),
                height as u32,
                width as u32,
                clear.as_ptr(),
                BACKGROUND_FILL,
            )
        };
        debug_assert_eq!(error, 0, "convolution of {} by {}", src.w, src.h);
    }

    pub(super) fn build_pyramid(
        drawn: &Buffer,
        surface: Option<Hsla>,
        sigmas: [f32; 4],
        scales: [f32; 4],
    ) -> Pyramid {
        let half = drawn.halved();
        let quarter = half.halved();
        let levels = std::array::from_fn(|i| {
            let scale = scales[i];
            let source = if scale >= DRAWN {
                drawn
            } else if scale >= DRAWN * 0.5 {
                &half
            } else {
                &quarter
            };
            let mut blurred = source.blurred(sigmas[i] * scale);
            if let Some(surface) = surface {
                blurred.resolve_surface(surface.into());
            }
            blurred.feather(FEATHER * scale);
            let pixels = RgbaImage::from_raw(blurred.w as u32, blurred.h as u32, blurred.to_bgra())
                .expect("four bytes per pixel");
            let (mut sum, mut squared) = (0.0, 0.0);
            for pixel in blurred.px.iter().step_by(7) {
                let a = pixel[3];
                sum += a;
                squared += a * a;
            }
            let coverage = (squared / sum.max(1e-6)).clamp(0.0, 1.0);
            Level {
                coverage: if surface.is_some() || coverage > 0.85 {
                    1.0
                } else {
                    coverage
                },
                image: Arc::new(RenderImage::new(vec![Frame::new(pixels)])),
                w: blurred.w as f32 / scale,
                h: blurred.h as f32 / scale,
            }
        });
        Pyramid { levels }
    }

    // --- Drawing ----------------------------------------------------------------------------

    /// Every group is as wide as the step's column.
    const W: f32 = 600.0;
    const REGULAR: f64 = 0.0;
    const MEDIUM: f64 = 0.23;
    const SEMIBOLD: f64 = 0.3;

    #[derive(Clone, Copy)]
    struct Type<'a> {
        family: &'a str,
        size: f32,
        weight: f64,
    }

    impl Type<'_> {
        fn font(self) -> CTFont {
            let size = f64::from(self.size);
            let system = matches!(self.family, DEFAULT_FONT_FAMILY | ".AppleSystemUIFont");
            let weight = CFNumber::from(self.weight);
            let traits = unsafe {
                CFDictionary::from_CFType_pairs(&[(
                    CFString::wrap_under_get_rule(kCTFontWeightTrait),
                    weight.as_CFType(),
                )])
            };
            let traits_key = unsafe { CFString::wrap_under_get_rule(kCTFontTraitsAttribute) };
            if !system {
                let family_key =
                    unsafe { CFString::wrap_under_get_rule(kCTFontFamilyNameAttribute) };
                let attributes = CFDictionary::from_CFType_pairs(&[
                    (family_key, CFString::new(self.family).as_CFType()),
                    (traits_key.clone(), traits.as_CFType()),
                ]);
                let font = new_from_descriptor(&new_from_attributes(&attributes), size);
                if font.family_name() == self.family {
                    return font;
                }
            }
            let ui = new_ui_font_for_language(kCTFontSystemFontType, size, None);
            if self.weight == REGULAR {
                return ui;
            }
            let attributes = CFDictionary::from_CFType_pairs(&[(traits_key, traits.as_CFType())]);
            ui.copy_descriptor()
                .create_copy_with_attributes(attributes.to_untyped())
                .map_or(ui, |d| new_from_descriptor(&d, size))
        }

        fn line(self, text: &str) -> CTLine {
            let mut string = CFMutableAttributedString::new();
            string.replace_str(&CFString::new(text), CFRange::init(0, 0));
            let all = CFRange::init(0, string.char_len());
            unsafe {
                string.set_attribute(all, kCTFontAttributeName, &self.font());
                string.set_attribute(
                    all,
                    kCTForegroundColorFromContextAttributeName,
                    &CFBoolean::true_value(),
                );
            }
            CTLine::new_with_attributed_string(string.as_concrete_TypeRef())
        }

        fn width(self, text: &str) -> f32 {
            self.line(text).get_typographic_bounds().width as f32
        }

        fn wrap(self, text: &str, max: f32) -> Vec<(usize, &str)> {
            let mut lines = Vec::new();
            let (mut start, mut end) = (0, 0);
            for word in text.split_inclusive(' ') {
                let next = end + word.len();
                if end > start && self.width(text[start..next].trim_end()) > max {
                    lines.push((start, &text[start..end]));
                    start = end;
                }
                end = next;
            }
            lines.push((start, &text[start..]));
            lines
        }
    }

    /// A canvas measured from the group's top left corner, y downwards.
    struct Paint {
        cg: CGContext,
        height: f32,
    }

    impl Paint {
        fn point(&self, x: f32, y: f32) -> (f64, f64) {
            (
                f64::from(x + BLUR_PAD),
                f64::from(self.height - (y + BLUR_PAD)),
            )
        }

        fn rect_of(&self, x: f32, y: f32, w: f32, h: f32) -> CGRect {
            let (left, bottom) = self.point(x, y + h);
            CGRect::new(
                &CGPoint::new(left, bottom),
                &CGSize::new(f64::from(w), f64::from(h)),
            )
        }

        fn color(&self, color: Hsla) {
            let c = Rgba::from(color);
            self.cg.set_rgb_fill_color(
                f64::from(c.r),
                f64::from(c.g),
                f64::from(c.b),
                f64::from(c.a),
            );
            self.cg.set_rgb_stroke_color(
                f64::from(c.r),
                f64::from(c.g),
                f64::from(c.b),
                f64::from(c.a),
            );
        }

        fn path(&self, x: f32, y: f32, w: f32, h: f32, radius: f32) {
            let r = f64::from(radius.min(w * 0.5).min(h * 0.5).max(0.0));
            let area = self.rect_of(x, y, w, h);
            let (x0, y0) = (area.origin.x, area.origin.y);
            let (x1, y1) = (x0 + area.size.width, y0 + area.size.height);
            let k = r * (1.0 - 0.552_284_8);
            let cg = &self.cg;
            cg.begin_path();
            cg.move_to_point(x0 + r, y0);
            cg.add_line_to_point(x1 - r, y0);
            cg.add_curve_to_point(x1 - k, y0, x1, y0 + k, x1, y0 + r);
            cg.add_line_to_point(x1, y1 - r);
            cg.add_curve_to_point(x1, y1 - k, x1 - k, y1, x1 - r, y1);
            cg.add_line_to_point(x0 + r, y1);
            cg.add_curve_to_point(x0 + k, y1, x0, y1 - k, x0, y1 - r);
            cg.add_line_to_point(x0, y0 + r);
            cg.add_curve_to_point(x0, y0 + k, x0 + k, y0, x0 + r, y0);
            cg.close_path();
        }

        fn fill(&self, x: f32, y: f32, w: f32, h: f32, radius: f32, color: Hsla) {
            self.color(color);
            self.path(x, y, w, h, radius);
            self.cg.fill_path();
        }

        #[allow(clippy::too_many_arguments)]
        fn border(&self, x: f32, y: f32, w: f32, h: f32, radius: f32, width: f32, color: Hsla) {
            let half = width * 0.5;
            self.color(color);
            self.cg.set_line_width(f64::from(width));
            self.path(x + half, y + half, w - width, h - width, radius - half);
            self.cg.stroke_path();
        }

        fn polyline(&self, points: &[(f32, f32)], width: f32, color: Hsla) {
            self.color(color);
            self.cg.set_line_width(f64::from(width));
            self.cg.set_line_cap(CGLineCap::CGLineCapRound);
            self.cg.set_line_join(CGLineJoin::CGLineJoinRound);
            self.cg.begin_path();
            for (i, &(x, y)) in points.iter().enumerate() {
                let (x, y) = self.point(x, y);
                if i == 0 {
                    self.cg.move_to_point(x, y);
                } else {
                    self.cg.add_line_to_point(x, y);
                }
            }
            self.cg.stroke_path();
        }

        fn glyph(&self, cx: f32, cy: f32, side: f32, lines: &[&[(f32, f32)]], color: Hsla) {
            let unit = side / 24.0;
            for line in lines {
                let points: Vec<_> = line
                    .iter()
                    .map(|&(x, y)| (cx + (x - 12.0) * unit, cy + (y - 12.0) * unit))
                    .collect();
                self.polyline(&points, 2.2 * unit, color);
            }
        }

        fn text(&self, x: f32, cy: f32, text: &str, style: Type, color: Hsla) -> f32 {
            let line = style.line(text);
            let bounds = line.get_typographic_bounds();
            let baseline = cy + ((bounds.ascent - bounds.descent) * 0.5) as f32;
            let (x, y) = self.point(x, baseline);
            self.color(color);
            self.cg.set_text_position(x, y);
            line.draw(&self.cg);
            bounds.width as f32
        }

        fn centered(&self, cx: f32, cy: f32, text: &str, style: Type, color: Hsla) {
            self.text(cx - style.width(text) * 0.5, cy, text, style, color);
        }

        fn right(&self, right: f32, cy: f32, text: &str, style: Type, color: Hsla) -> f32 {
            let width = style.width(text);
            self.text(right - width, cy, text, style, color);
            width
        }

        fn button(
            &self,
            (x, y, w, h): (f32, f32, f32, f32),
            radius: f32,
            fill: Option<Hsla>,
            label: &str,
            style: Type,
            color: Hsla,
        ) {
            if let Some(fill) = fill {
                self.fill(x, y, w, h, radius, fill);
            }
            self.centered(x + w * 0.5, y + h * 0.5, label, style, color);
        }
    }

    fn canvas(height: f32) -> Paint {
        let span = |v: f32| ((v + 2.0 * BLUR_PAD).ceil() as usize).next_multiple_of(8);
        let tall = span(height);
        let (w, h) = ((span(W) as f32 * DRAWN) as usize, (tall as f32 * DRAWN) as usize);
        let cg = CGContext::create_bitmap_context(
            None,
            w,
            h,
            8,
            w * 4,
            &CGColorSpace::create_device_rgb(),
            kCGImageAlphaPremultipliedLast,
        );
        cg.set_allows_antialiasing(true);
        cg.set_should_antialias(true);
        cg.set_should_smooth_fonts(false);
        cg.set_should_subpixel_position_fonts(true);
        cg.set_should_subpixel_quantize_fonts(false);
        cg.scale(f64::from(DRAWN), f64::from(DRAWN));
        Paint {
            cg,
            height: tall as f32,
        }
    }

    fn pixels(mut paint: Paint) -> Buffer {
        let (w, h) = (paint.cg.width(), paint.cg.height());
        let mut out = Buffer::new(w, h);
        for (into, from) in out.px.iter_mut().zip(paint.cg.data().as_chunks::<4>().0) {
            let unit = 1.0 / 255.0;
            *into = [
                f32::from(from[0]) * unit,
                f32::from(from[1]) * unit,
                f32::from(from[2]) * unit,
                f32::from(from[3]) * unit,
            ];
        }
        out
    }

    pub(super) fn draw(spec: &GroupSpec, t: Palette, font: &str) -> Buffer {
        let ui = |size: f32, weight: f64| Type {
            family: font,
            size,
            weight,
        };
        match spec {
            GroupSpec::Heading { title, lede } => heading(title, *lede, t, ui),
            GroupSpec::Providers(spec) => providers(spec, t, ui),
            GroupSpec::ProvidersFooter {
                show_back,
                later,
                next,
                enabled,
                primary,
            } => {
                let p = canvas(32.0);
                let label = ui(12.5, MEDIUM);
                if *show_back {
                    back(&p, 0.0, 16.0, t, label);
                }
                let fade = if *enabled { 1.0 } else { 0.4 };
                let (bg, fg) = if *primary {
                    (t.primary_bg.opacity(fade), t.primary_fg.opacity(fade))
                } else {
                    (t.selected_fill.opacity(fade), t.text.opacity(fade))
                };
                p.button(
                    (W - 112.0, 0.0, 112.0, 32.0),
                    8.0,
                    Some(bg),
                    next,
                    label,
                    fg,
                );
                if *later {
                    p.right(
                        W - 112.0 - 8.0 - 11.0,
                        16.0,
                        "Set up later",
                        label,
                        t.text_secondary,
                    );
                }
                pixels(p)
            }
            GroupSpec::Folder {
                new_tab,
                name,
                display_path,
                parent_display_path,
                new_name,
                status,
                status_tone,
                show_reset,
                show_open,
                show_missing_icon,
            } => folder(
                *new_tab,
                name,
                display_path,
                parent_display_path,
                new_name,
                status,
                *status_tone,
                *show_reset,
                *show_open,
                *show_missing_icon,
                t,
                ui,
            ),
            GroupSpec::FolderFooter { later, next } => {
                let p = canvas(32.0);
                let label = ui(12.5, MEDIUM);
                back(&p, 0.0, 16.0, t, label);
                p.button(
                    (W - 112.0, 0.0, 112.0, 32.0),
                    8.0,
                    Some(t.primary_bg),
                    next,
                    label,
                    t.primary_fg,
                );
                if *later {
                    p.right(
                        W - 112.0 - 8.0 - 11.0,
                        16.0,
                        "Set up later",
                        label,
                        t.text_secondary,
                    );
                }
                pixels(p)
            }
            GroupSpec::StartAction(label, primary) => {
                let p = canvas(36.);
                let (fill, color) = if *primary {
                    (t.primary_bg, t.primary_fg)
                } else {
                    (t.selected_fill, t.text)
                };
                p.button(
                    (180.0, 0., 240.0, 36.0),
                    10.0,
                    Some(fill),
                    label,
                    ui(13.5, MEDIUM),
                    color,
                );
                pixels(p)
            }
            GroupSpec::QuietAction(label) => {
                let p = canvas(28.0);
                p.centered(300.0, 14.0, label, ui(12.5, MEDIUM), t.text_secondary);
                pixels(p)
            }
        }
    }

    // --- The library folder -----------------------------------------------------------------

    fn fitted(style: Type, text: &str, max: f32) -> String {
        if style.width(text) <= max {
            return text.to_string();
        }
        let mut kept = text.to_string();
        while kept.pop().is_some() {
            let cut = format!("{kept}…");
            if style.width(&cut) <= max {
                return cut;
            }
        }
        "…".into()
    }

    #[allow(clippy::too_many_arguments)]
    fn folder<'a>(
        new_tab: bool,
        name: &str,
        path: &str,
        parent_path: &str,
        new_name: &str,
        status: &str,
        status_tone: FolderStatusTone,
        show_reset: bool,
        show_open: bool,
        show_missing_icon: bool,
        t: Palette,
        ui: impl Fn(f32, f64) -> Type<'a>,
    ) -> Buffer {
        let edge = if t.glass_active { 0.5 } else { 0.0 };
        let height =
            8.0 + 2.0 * edge + FOLDER_HEADER_H + 1.0 + FOLDER_BODY_H + 1.0 + FOLDER_FOOTER_H;
        let p = canvas(height);
        panel(&p, height, t);

        let inset = 16.0 + edge;
        let right = W - inset;
        let text_x = inset + 28.0;
        let label = ui(12.5, MEDIUM);
        let note = ui(12.5, REGULAR);
        let small = ui(12.0, REGULAR);
        let mut top = 4.0 + edge;

        let button = |end: f32, cy: f32, words: &str, fill: Option<Hsla>, color: Hsla| {
            let w = label.width(words) + 22.0;
            p.button(
                (end - w, cy - 14.0, w, 28.0),
                8.0,
                fill,
                words,
                label,
                color,
            );
            end - w
        };

        let track_y = top + (FOLDER_HEADER_H - FOLDER_TRACK_H) * 0.5;
        let track_w = FOLDER_TRACK_PAD * 2.0 + FOLDER_SEG_W * 2.0;
        p.fill(inset, track_y, track_w, FOLDER_TRACK_H, 8.0, t.hover_fill);
        let active_idx = usize::from(new_tab);
        let pill_bg = if t.is_dark {
            t.island_btn_hover
        } else {
            t.card_bg
        };
        let pill_x = inset + FOLDER_TRACK_PAD + active_idx as f32 * FOLDER_SEG_W;
        p.fill(
            pill_x,
            track_y + FOLDER_TRACK_PAD,
            FOLDER_SEG_W,
            FOLDER_TRACK_H - 2.0 * FOLDER_TRACK_PAD,
            6.0,
            pill_bg,
        );
        for (idx, seg_label) in ["Browse", "New folder"].into_iter().enumerate() {
            let sx = inset + FOLDER_TRACK_PAD + idx as f32 * FOLDER_SEG_W;
            let color = if idx == active_idx {
                t.text
            } else {
                t.text_secondary
            };
            p.text(
                sx + (FOLDER_SEG_W - small.width(seg_label)) * 0.5,
                track_y + FOLDER_TRACK_H * 0.5,
                seg_label,
                small,
                color,
            );
        }
        top += FOLDER_HEADER_H;

        p.fill(inset, top, W - 2.0 * inset, 1.0, 0.0, t.hover_fill);
        top += 1.0;

        if new_tab {
            let content_top = top + (FOLDER_BODY_H - (24.0 + 8.0 + 30.0)) * 0.5;
            let parent_cy = content_top + 12.0;
            let change_w = small.width("Change…") + 16.0;
            p.text(
                right - change_w + 8.0,
                parent_cy,
                "Change…",
                small,
                t.text_secondary,
            );
            let inside_w = small.width("Inside");
            p.text(inset, parent_cy, "Inside", small, t.text_muted);
            let parent_x = inset + inside_w + 8.0;
            let parent_room = (right - change_w - 8.0 - parent_x).max(0.0);
            p.text(
                parent_x,
                parent_cy,
                &fitted(small, parent_path, parent_room),
                small,
                t.text_secondary,
            );

            let input_y = content_top + 24.0 + 8.0;
            let input_cy = input_y + 15.0;
            let create_w = label.width("Create") + 22.0;
            let create_x = right - create_w;
            p.button(
                (create_x, input_y, create_w, 30.0),
                8.0,
                Some(t.selected_fill),
                "Create",
                label,
                t.text,
            );
            let input_w = (create_x - 8.0 - inset).max(0.0);
            p.fill(inset, input_y, input_w, 30.0, 8.0, t.hover_fill);
            let (words, color) = if new_name.is_empty() {
                ("Folder name", t.text_muted)
            } else {
                (new_name, t.text)
            };
            p.text(
                inset + 12.0,
                input_cy,
                &fitted(note, words, (input_w - 24.0).max(0.0)),
                note,
                color,
            );
        } else {
            let cy = top + FOLDER_BODY_H * 0.5;
            let mut at = button(right, cy, "Browse…", Some(t.selected_fill), t.text);
            if show_reset {
                at = button(at - 6.0, cy, "Reset", None, t.text_secondary);
            }
            p.glyph(
                inset + 9.0,
                cy,
                18.0,
                &[&[
                    (3.0, 5.0),
                    (9.0, 5.0),
                    (11.5, 7.5),
                    (21.0, 7.5),
                    (21.0, 19.0),
                    (3.0, 19.0),
                    (3.0, 5.0),
                ]],
                t.accent,
            );
            let room = (at - 10.0 - text_x).max(0.0);
            let title = ui(13.5, MEDIUM);
            p.text(text_x, cy - 8.0, &fitted(title, name, room), title, t.text);
            p.text(
                text_x,
                cy + 9.0,
                &fitted(small, path, room),
                small,
                t.text_muted,
            );
        }
        top += FOLDER_BODY_H;

        p.fill(inset, top, W - 2.0 * inset, 1.0, 0.0, t.hover_fill);
        top += 1.0;

        let cy = top + FOLDER_FOOTER_H * 0.5;
        let status_color = match status_tone {
            FolderStatusTone::Muted => t.text_secondary,
            FolderStatusTone::Good => t.green,
            FolderStatusTone::Error => t.red,
        };
        let status_x = if new_tab { inset } else { text_x };
        let status_end = if show_open {
            button(right, cy, OPEN_FOLDER_LABEL, None, t.text_secondary) - 10.0
        } else {
            right
        };
        if !new_tab && show_missing_icon {
            p.glyph(
                inset + 9.0,
                cy,
                15.0,
                &[&[(5.0, 12.0), (19.0, 12.0)], &[(12.0, 5.0), (12.0, 19.0)]],
                t.text_muted,
            );
        }
        let status_room = (status_end - status_x).max(0.0);
        p.text(
            status_x,
            cy,
            &fitted(note, status, status_room),
            note,
            status_color,
        );
        pixels(p)
    }

    fn back(p: &Paint, x: f32, cy: f32, t: Palette, style: Type) {
        p.text(x + 11.0, cy, "Back", style, t.text_secondary);
    }

    fn heading<'a>(
        title: &str,
        lede: Option<&str>,
        t: Palette,
        ui: impl Fn(f32, f64) -> Type<'a>,
    ) -> Buffer {
        let body = ui(14.0, REGULAR);
        let lines = lede.map(|lede| body.wrap(lede, 480.0)).unwrap_or_default();
        let height = if lines.is_empty() {
            34.0
        } else {
            42.0 + 20.0 * lines.len() as f32
        };
        let p = canvas(height);
        p.centered(300.0, 17.0, title, ui(28.0, SEMIBOLD), t.text);
        for (i, (_, line)) in lines.into_iter().enumerate() {
            let cy = 52.0 + 20.0 * i as f32;
            p.centered(300.0, cy, line, body, t.text_secondary);
        }
        pixels(p)
    }

    fn panel(p: &Paint, height: f32, t: Palette) {
        p.fill(0.0, 0.0, W, height, 12.0, t.glass_card_bg);
        if t.glass_active {
            p.border(0.0, 0.0, W, height, 12.0, 0.5, t.island_ring);
        }
    }

    /// Stand-ins for the provider marks, which blur to much the same shapes.
    fn mark(p: &Paint, id: &str, cx: f32, cy: f32, color: Hsla) {
        let lines: &[&[(f32, f32)]] = match id {
            "local" => &[
                &[
                    (3.0, 5.0),
                    (21.0, 5.0),
                    (21.0, 16.0),
                    (3.0, 16.0),
                    (3.0, 5.0),
                ],
                &[(12.0, 16.0), (12.0, 20.0)],
                &[(8.0, 20.0), (16.0, 20.0)],
            ],
            "claude" | "anthropic_api" => &[
                &[(12.0, 2.0), (12.0, 22.0)],
                &[(2.0, 12.0), (22.0, 12.0)],
                &[(5.0, 5.0), (19.0, 19.0)],
                &[(19.0, 5.0), (5.0, 19.0)],
            ],
            "codex" | "openai_api" => &[&[
                (12.0, 2.0),
                (20.5, 7.0),
                (20.5, 17.0),
                (12.0, 22.0),
                (3.5, 17.0),
                (3.5, 7.0),
                (12.0, 2.0),
            ]],
            "antigravity" | "gemini_api" => &[&[
                (3.0, 20.0),
                (9.0, 6.0),
                (12.0, 3.0),
                (15.0, 6.0),
                (21.0, 20.0),
            ]],
            "api_keys" => &[
                &[
                    (5.0, 12.0),
                    (7.5, 9.5),
                    (10.0, 12.0),
                    (7.5, 14.5),
                    (5.0, 12.0),
                ],
                &[(10.0, 12.0), (20.0, 12.0)],
                &[(17.0, 12.0), (17.0, 15.5)],
                &[(20.0, 12.0), (20.0, 15.0)],
            ],
            _ => &[
                &[(3.0, 12.0), (8.0, 12.0), (14.0, 6.0), (21.0, 6.0)],
                &[(8.0, 12.0), (14.0, 18.0), (21.0, 18.0)],
            ],
        };
        p.glyph(cx, cy, 16.0, lines, color);
    }

    fn providers<'a>(
        spec: &ProviderCardSpec,
        t: Palette,
        ui: impl Fn(f32, f64) -> Type<'a>,
    ) -> Buffer {
        use crate::provider_card::{
            BACK_BTN_SIZE, CARD_PAD_X, CARD_PAD_Y, DIVIDER_H, LEGEND_GAP, LEGEND_H, ROW_H,
            SETUP_BODY_H, SETUP_HEADER_H, card_height,
        };
        let edge = if t.glass_active { 0.5 } else { 0.0 };
        let card_h = card_height(t.glass_active);
        let total_h = card_h + LEGEND_GAP + LEGEND_H;
        let p = canvas(total_h);
        panel(&p, card_h, t);

        let inset = CARD_PAD_X + edge;
        let right = W - inset;
        let star = |cx: f32, cy: f32, size: f32, color: Hsla| {
            let pts: [(f32, f32); 11] = [
                (12.0, 2.0),
                (15.09, 8.26),
                (22.0, 9.27),
                (17.0, 14.14),
                (18.18, 21.02),
                (12.0, 17.77),
                (5.82, 21.02),
                (7.0, 14.14),
                (2.0, 9.27),
                (8.91, 8.26),
                (12.0, 2.0),
            ];
            p.glyph(cx, cy, size, &[&pts], color);
        };

        let status_color = |ready: bool, warning: bool| {
            if warning {
                t.amber
            } else if ready {
                t.green
            } else {
                t.text_muted
            }
        };

        let note = ui(12.5, REGULAR);
        let label = ui(12.5, MEDIUM);
        let billing_type = ui(12.0, REGULAR);
        let draw_rows = |top: &mut f32, rows: &[super::ProviderRowSpec]| {
            for (i, row) in rows.iter().enumerate() {
                if i > 0 {
                    p.fill(inset, *top, W - 2.0 * inset, DIVIDER_H, 0.0, t.hover_fill);
                    *top += DIVIDER_H;
                }
                let cy = *top + ROW_H * 0.5;
                mark(&p, row.id, inset + 8.0, cy, t.text);
                let name_x = inset + 26.0;
                let name_style = ui(13.5, REGULAR);
                p.text(name_x, cy, row.name, name_style, t.text);
                if row.is_api {
                    let star_x = name_x + name_style.width(row.name) + 10.5;
                    star(star_x, cy, 11.0, t.text_secondary);
                }
                let chev_x = right - 6.5;
                p.glyph(
                    chev_x,
                    cy,
                    13.0,
                    &[&[(9.0, 6.0), (15.0, 12.0), (9.0, 18.0)]],
                    t.text_muted,
                );
                let status_right = right - 23.0;
                p.right(
                    status_right,
                    cy,
                    &row.status,
                    note,
                    status_color(row.ready, row.warning),
                );
                if !row.billing.is_empty() {
                    p.right(
                        status_right - 126.0,
                        cy,
                        row.billing,
                        billing_type,
                        t.text_muted,
                    );
                }
                *top += ROW_H;
            }
        };
        let draw_back_header = |top: &mut f32, id: &str, name: &str, is_api: bool, status: &str, ready: bool, warning: bool| {
            let hcy = *top + SETUP_HEADER_H * 0.5;
            p.fill(
                inset,
                hcy - BACK_BTN_SIZE * 0.5,
                BACK_BTN_SIZE,
                BACK_BTN_SIZE,
                7.0,
                t.hover_fill,
            );
            p.glyph(
                inset + BACK_BTN_SIZE * 0.5,
                hcy,
                15.0,
                &[
                    &[(19.0, 12.0), (5.0, 12.0)],
                    &[(12.0, 19.0), (5.0, 12.0), (12.0, 5.0)],
                ],
                t.text,
            );
            let mark_x = inset + BACK_BTN_SIZE + 18.0;
            mark(&p, id, mark_x, hcy, t.text);
            let name_x = mark_x + 18.0;
            let name_style = ui(13.5, MEDIUM);
            p.text(name_x, hcy, name, name_style, t.text);
            if is_api {
                let star_x = name_x + name_style.width(name) + 10.5;
                star(star_x, hcy, 11.0, t.text_secondary);
            }
            p.right(right, hcy, status, note, status_color(ready, warning));
            *top += SETUP_HEADER_H;
            p.fill(inset, *top, W - 2.0 * inset, DIVIDER_H, 0.0, t.hover_fill);
            *top += DIVIDER_H;
        };

        match spec {
            ProviderCardSpec::List(rows) => {
                let mut top = CARD_PAD_Y + edge;
                draw_rows(&mut top, rows);
            }
            ProviderCardSpec::ApiKeys {
                status,
                ready,
                warning,
                rows,
            } => {
                let mut top = CARD_PAD_Y + edge;
                draw_back_header(&mut top, "api_keys", "API keys", true, status, *ready, *warning);
                draw_rows(&mut top, rows);
            }
            ProviderCardSpec::Setup(setup) => {
                let mut top = CARD_PAD_Y + edge;
                draw_back_header(
                    &mut top,
                    setup.id,
                    setup.name,
                    setup.is_api,
                    setup.status,
                    setup.ready,
                    setup.warning,
                );
                let mid_y = top + SETUP_BODY_H * 0.5;
                match &setup.body {
                    ProviderSetupKind::ApiKey {
                        name,
                        env_var,
                        oauth,
                        env_managed,
                        connected,
                        exhausted,
                        signing_in,
                        verifying,
                        typed,
                        has_error,
                    } => {
                        if *env_managed {
                            let msg = format!("Using {env_var}.");
                            p.text(inset, mid_y, &msg, ui(13.0, REGULAR), t.text);
                        } else if *connected {
                            let msg =
                                format!("Connected with your {name} key in {SECRET_STORE_NAME}.");
                            p.text(inset, mid_y - 16.0, &msg, ui(13.0, REGULAR), t.text);
                            if *oauth && *exhausted {
                                p.text(
                                    inset,
                                    mid_y + 4.0,
                                    "$0 credits remaining.",
                                    note,
                                    t.amber,
                                );
                            }
                            let w = label.width("Remove key") + 22.0;
                            p.button(
                                (right - w, mid_y + 8.0, w, 28.0),
                                8.0,
                                None,
                                "Remove key",
                                label,
                                t.text_secondary,
                            );
                        } else if *signing_in || *verifying {
                            let msg = if *verifying {
                                "Verifying key…"
                            } else {
                                "Finish signing in in your browser…"
                            };
                            p.text(inset, mid_y - 18.0, msg, ui(13.0, REGULAR), t.text);
                            let w = label.width("Cancel") + 22.0;
                            p.button(
                                (inset, mid_y + 6.0, w, 28.0),
                                8.0,
                                None,
                                "Cancel",
                                label,
                                t.text_secondary,
                            );
                        } else if *oauth {
                            let top_y = mid_y - if *has_error { 46.0 } else { 36.0 };
                            p.text(
                                inset,
                                top_y,
                                "Pay-as-you-go access to Claude, GPT, and Gemini.",
                                note,
                                t.text_secondary,
                            );
                            p.button(
                                (inset, top_y + 18.0, W - 2.0 * inset, 32.0),
                                8.0,
                                Some(t.primary_bg),
                                "Sign in with OpenRouter",
                                label,
                                t.primary_fg,
                            );
                            let btn_text = if *typed {
                                "Verify and save"
                            } else {
                                "Get API key"
                            };
                            let btn_w = label.width(btn_text) + 22.0;
                            let row_y = top_y + 58.0;
                            let field_w = (W - 2.0 * inset) - btn_w - 8.0;
                            p.fill(inset, row_y, field_w, 30.0, 8.0, t.hover_fill);
                            let (txt, color) = if *typed {
                                ("••••••••", t.text)
                            } else {
                                ("Paste OpenRouter API key", t.text_muted)
                            };
                            p.text(inset + 12.0, row_y + 15.0, txt, note, color);
                            p.button(
                                (right - btn_w, row_y, btn_w, 30.0),
                                8.0,
                                Some(t.selected_fill),
                                btn_text,
                                label,
                                t.text,
                            );
                        } else {
                            let row_y = mid_y - 20.0;
                            let btn_text = if *typed { "Save key" } else { "Get a key" };
                            let btn_w = label.width(btn_text) + 22.0;
                            let field_w = (W - 2.0 * inset) - btn_w - 8.0;
                            p.fill(inset, row_y, field_w, 30.0, 8.0, t.hover_fill);
                            let (txt, color) = if *typed {
                                ("••••••••", t.text)
                            } else {
                                ("Paste API key", t.text_muted)
                            };
                            p.text(inset + 12.0, row_y + 15.0, txt, note, color);
                            p.button(
                                (right - btn_w, row_y, btn_w, 30.0),
                                8.0,
                                Some(if *typed {
                                    t.primary_bg
                                } else {
                                    t.selected_fill
                                }),
                                btn_text,
                                label,
                                if *typed { t.primary_fg } else { t.text },
                            );
                            let stored = format!("Stored in {SECRET_STORE_NAME}.");
                            p.text(
                                inset,
                                row_y + 48.0,
                                &stored,
                                ui(12.0, REGULAR),
                                t.text_muted,
                            );
                        }
                    }
                    ProviderSetupKind::Cli {
                        needs_install,
                        installing,
                        signing_in,
                        connected,
                        has_error: _,
                        button_label,
                    } => {
                        if *installing || *signing_in {
                            let msg = if *installing {
                                format!("Installing {}…", setup.name)
                            } else {
                                "Finish signing in in your browser…".into()
                            };
                            p.text(inset, mid_y - 16.0, &msg, ui(13.0, REGULAR), t.text);
                            let w = label.width("Cancel") + 22.0;
                            p.button(
                                (inset, mid_y + 8.0, w, 28.0),
                                8.0,
                                None,
                                "Cancel",
                                label,
                                t.text_secondary,
                            );
                        } else if *needs_install {
                            p.fill(inset, mid_y - 15.0, W - 2.0 * inset, 30.0, 8.0, t.hover_fill);
                            let w = label.width(button_label) + 22.0;
                            p.button(
                                (inset, mid_y + 24.0, w, 28.0),
                                8.0,
                                Some(t.primary_bg),
                                button_label,
                                label,
                                t.primary_fg,
                            );
                        } else if *connected {
                            p.text(
                                inset,
                                mid_y - 12.0,
                                setup.status,
                                ui(13.0, REGULAR),
                                t.text,
                            );
                            let w = label.width("Sign out") + 22.0;
                            p.button(
                                (right - w, mid_y + 8.0, w, 28.0),
                                8.0,
                                None,
                                "Sign out",
                                label,
                                t.text_secondary,
                            );
                        } else {
                            let w = label.width(button_label) + 22.0;
                            p.button(
                                (inset, mid_y + 6.0, w, 28.0),
                                8.0,
                                Some(t.primary_bg),
                                button_label,
                                label,
                                t.primary_fg,
                            );
                        }
                    }
                    ProviderSetupKind::LocalBuiltIn(spec) => {
                        use crate::builtin_card::{
                            BODY_PAD_TOP, MEDGEMMA_TERMS_COPY, OPTION_ROW_H, SLOT_ACTIONS_GAP,
                            SLOT_ACTIONS_H, SLOT_FOOTER_H, SLOT_LINES_GAP, SLOT_LINES_H,
                            SLOT_TITLE_H, format_gb,
                        };
                        let body_top = top + BODY_PAD_TOP;
                        let lines_y = body_top + SLOT_TITLE_H + SLOT_LINES_GAP;
                        let act_cy_for = |lines_h: f32| {
                            lines_y
                                + lines_h.min(SLOT_LINES_H)
                                + SLOT_ACTIONS_GAP
                                + (SLOT_ACTIONS_H - 28.0) * 0.5
                        };
                        let foot_cy = top + SETUP_BODY_H - SLOT_FOOTER_H * 0.5;
                        let title_style = ui(13.0, MEDIUM);
                        let small_style = ui(12.0, REGULAR);
                        let draw_footer = |left_text: &str, right_text: Option<&str>| {
                            if !left_text.is_empty() {
                                p.text(inset, foot_cy, left_text, small_style, t.text_muted);
                            }
                            if let Some(r) = right_text {
                                p.right(right, foot_cy, r, small_style, t.text_muted);
                            }
                        };
                        let draw_title = |model_id: &str| {
                            let info = locus_ai::builtin::find_model(model_id)
                                .unwrap_or(&locus_ai::builtin::catalog()[0]);
                            p.text(
                                inset,
                                body_top + SLOT_TITLE_H * 0.5,
                                info.name,
                                title_style,
                                t.text,
                            );
                            let side = format_gb(info.total_bytes());
                            p.right(
                                right,
                                body_top + SLOT_TITLE_H * 0.5,
                                &side,
                                note,
                                t.text_secondary,
                            );
                        };
                        let draw_bar = |pct: u8, muted: bool| {
                            let track_y = lines_y + 5.0;
                            let track_w = W - 2.0 * inset;
                            p.fill(inset, track_y, track_w, 6.0, 3.0, t.hover_fill);
                            let fill_w = track_w * (f32::from(pct.min(100)) / 100.0);
                            if fill_w > 0.0 {
                                p.fill(
                                    inset,
                                    track_y,
                                    fill_w,
                                    6.0,
                                    3.0,
                                    if muted { t.text_muted } else { t.accent },
                                );
                            }
                        };
                        match spec {
                            BuiltInBlurSpec::Choose { row_count } => {
                                let count = usize::from((*row_count).min(4));
                                for i in 0..count {
                                    let ry = body_top + i as f32 * OPTION_ROW_H + OPTION_ROW_H * 0.5;
                                    p.fill(inset + 24.0, ry - 5.0, 112.0, 10.0, 4.0, t.hover_fill);
                                    p.fill(inset + 172.0, ry - 4.0, 140.0, 8.0, 4.0, t.hover_fill);
                                    p.fill(right - 46.0, ry - 4.0, 46.0, 8.0, 4.0, t.hover_fill);
                                }
                            }
                            BuiltInBlurSpec::Terms { model } => {
                                draw_title(model);
                                let act_cy = act_cy_for(SLOT_LINES_H);
                                for (i, (_, line)) in note
                                    .wrap(MEDGEMMA_TERMS_COPY, W - 2.0 * inset)
                                    .into_iter()
                                    .take(3)
                                    .enumerate()
                                {
                                    p.text(
                                        inset,
                                        lines_y + 8.5 + i as f32 * 17.0,
                                        line.trim_end(),
                                        note,
                                        t.text_secondary,
                                    );
                                }
                                let mut bx = inset;
                                let w1 = label.width("Agree and download") + 22.0;
                                p.button(
                                    (bx, act_cy, w1, 28.0),
                                    8.0,
                                    Some(t.primary_bg),
                                    "Agree and download",
                                    label,
                                    t.primary_fg,
                                );
                                bx += w1 + 8.0;
                                let w2 = label.width("Read the terms") + 22.0;
                                p.button(
                                    (bx, act_cy, w2, 28.0),
                                    8.0,
                                    Some(t.selected_fill),
                                    "Read the terms",
                                    label,
                                    t.text,
                                );
                                bx += w2 + 8.0;
                                let w3 = label.width("Cancel") + 22.0;
                                p.button(
                                    (bx, act_cy, w3, 28.0),
                                    8.0,
                                    None,
                                    "Cancel",
                                    label,
                                    t.text_secondary,
                                );
                            }
                            BuiltInBlurSpec::Offer {
                                model,
                                has_alternatives,
                            } => {
                                draw_title(model);
                                let act_cy = act_cy_for(38.0);
                                p.text(
                                    inset,
                                    lines_y + 8.5,
                                    "Recommended for this Mac",
                                    note,
                                    t.text_secondary,
                                );
                                let w1 = label.width("Download") + 22.0;
                                p.button(
                                    (inset, act_cy, w1, 28.0),
                                    8.0,
                                    Some(t.primary_bg),
                                    "Download",
                                    label,
                                    t.primary_fg,
                                );
                                if *has_alternatives {
                                    let w2 = label.width("Choose another model") + 22.0;
                                    p.button(
                                        (inset + w1 + 8.0, act_cy, w2, 28.0),
                                        8.0,
                                        None,
                                        "Choose another model",
                                        label,
                                        t.text_secondary,
                                    );
                                }
                                draw_footer(
                                    "Papers never leave this Mac.",
                                    Some("Use Ollama or another server"),
                                );
                            }
                            BuiltInBlurSpec::LowDisk { model } => {
                                draw_title(model);
                                let act_cy = act_cy_for(38.0);
                                p.text(
                                    inset,
                                    lines_y + 8.5,
                                    "Not enough free space on this Mac.",
                                    note,
                                    t.amber,
                                );
                                p.text(
                                    inset,
                                    lines_y + 29.5,
                                    "Free up space, then download.",
                                    note,
                                    t.text_secondary,
                                );
                                let w1 = label.width("Open Storage settings") + 22.0;
                                p.button(
                                    (inset, act_cy, w1, 28.0),
                                    8.0,
                                    Some(t.selected_fill),
                                    "Open Storage settings",
                                    label,
                                    t.text,
                                );
                                draw_footer(
                                    "Papers never leave this Mac.",
                                    Some("Use Ollama or another server"),
                                );
                            }
                            BuiltInBlurSpec::Downloading {
                                model,
                                percent_step,
                            } => {
                                draw_title(model);
                                let act_cy = act_cy_for(38.0);
                                draw_bar(*percent_step, false);
                                p.right(
                                    right,
                                    lines_y + 29.5,
                                    &format!("{percent_step}%"),
                                    note,
                                    t.text_secondary,
                                );
                                let w1 = label.width("Pause") + 22.0;
                                p.button(
                                    (inset, act_cy, w1, 28.0),
                                    8.0,
                                    Some(t.selected_fill),
                                    "Pause",
                                    label,
                                    t.text,
                                );
                                let w2 = label.width("Cancel") + 22.0;
                                p.button(
                                    (inset + w1 + 8.0, act_cy, w2, 28.0),
                                    8.0,
                                    None,
                                    "Cancel",
                                    label,
                                    t.text_secondary,
                                );
                                draw_footer(
                                    "Keeps downloading if you continue.",
                                    Some("Use Ollama or another server"),
                                );
                            }
                            BuiltInBlurSpec::Verifying { model } => {
                                draw_title(model);
                                let act_cy = act_cy_for(38.0);
                                draw_bar(100, false);
                                p.text(
                                    inset,
                                    lines_y + 29.5,
                                    "Checking the file…",
                                    note,
                                    t.text_secondary,
                                );
                                let w1 = label.width("Cancel") + 22.0;
                                p.button(
                                    (inset, act_cy, w1, 28.0),
                                    8.0,
                                    Some(t.selected_fill),
                                    "Cancel",
                                    label,
                                    t.text,
                                );
                                draw_footer(
                                    "Keeps downloading if you continue.",
                                    Some("Use Ollama or another server"),
                                );
                            }
                            BuiltInBlurSpec::Paused {
                                model,
                                percent_step,
                                confirming_discard,
                            } => {
                                draw_title(model);
                                let act_cy = act_cy_for(38.0);
                                draw_bar(*percent_step, true);
                                let line = if *confirming_discard {
                                    "Discard the downloaded data?"
                                } else {
                                    "Paused. It resumes where it left off."
                                };
                                p.text(inset, lines_y + 29.5, line, note, t.text_secondary);
                                if *confirming_discard {
                                    let w1 = label.width("Keep") + 22.0;
                                    p.button(
                                        (inset, act_cy, w1, 28.0),
                                        8.0,
                                        Some(t.selected_fill),
                                        "Keep",
                                        label,
                                        t.text,
                                    );
                                    let w2 = label.width("Discard") + 22.0;
                                    p.button(
                                        (inset + w1 + 8.0, act_cy, w2, 28.0),
                                        8.0,
                                        Some(t.red_soft),
                                        "Discard",
                                        label,
                                        t.red,
                                    );
                                } else {
                                    let w1 = label.width("Resume") + 22.0;
                                    p.button(
                                        (inset, act_cy, w1, 28.0),
                                        8.0,
                                        Some(t.primary_bg),
                                        "Resume",
                                        label,
                                        t.primary_fg,
                                    );
                                    let w2 = label.width("Cancel") + 22.0;
                                    p.button(
                                        (inset + w1 + 8.0, act_cy, w2, 28.0),
                                        8.0,
                                        None,
                                        "Cancel",
                                        label,
                                        t.text_secondary,
                                    );
                                }
                                draw_footer(
                                    "Keeps downloading if you continue.",
                                    Some("Use Ollama or another server"),
                                );
                            }
                            BuiltInBlurSpec::DownloadFailed { model } => {
                                draw_title(model);
                                let act_cy = act_cy_for(17.0);
                                p.text(
                                    inset,
                                    lines_y + 8.5,
                                    "No connection. It resumes where it left off.",
                                    note,
                                    t.amber,
                                );
                                let w1 = label.width("Try again") + 22.0;
                                p.button(
                                    (inset, act_cy, w1, 28.0),
                                    8.0,
                                    Some(t.primary_bg),
                                    "Try again",
                                    label,
                                    t.primary_fg,
                                );
                                draw_footer(
                                    "Papers never leave this Mac.",
                                    Some("Use Ollama or another server"),
                                );
                            }
                            BuiltInBlurSpec::Ready {
                                model,
                                loaded,
                                on_battery,
                            } => {
                                draw_title(model);
                                let act_cy =
                                    act_cy_for(if *loaded || *on_battery { 38.0 } else { 17.0 });
                                let line1 = if *loaded {
                                    "Using memory while loaded."
                                } else {
                                    "Not using memory. Loads when you screen."
                                };
                                p.text(inset, lines_y + 8.5, line1, note, t.text_secondary);
                                if *on_battery {
                                    p.text(
                                        inset,
                                        lines_y + 29.5,
                                        "Plug in for long batches.",
                                        note,
                                        t.text_secondary,
                                    );
                                }
                                if *loaded {
                                    let w1 = label.width("Unload") + 22.0;
                                    p.button(
                                        (inset, act_cy, w1, 28.0),
                                        8.0,
                                        Some(t.selected_fill),
                                        "Unload",
                                        label,
                                        t.text,
                                    );
                                } else {
                                    let w1 = label.width("Choose another model") + 22.0;
                                    p.button(
                                        (inset, act_cy, w1, 28.0),
                                        8.0,
                                        Some(t.selected_fill),
                                        "Choose another model",
                                        label,
                                        t.text,
                                    );
                                }
                                draw_footer(
                                    "Papers never leave this Mac.",
                                    Some("Use Ollama or another server"),
                                );
                            }
                            BuiltInBlurSpec::OutOfMemory { model } => {
                                draw_title(model);
                                let act_cy = act_cy_for(38.0);
                                p.text(
                                    inset,
                                    lines_y + 8.5,
                                    "Ran out of memory while screening.",
                                    note,
                                    t.amber,
                                );
                                p.text(
                                    inset,
                                    lines_y + 29.5,
                                    "Close other apps, then try again.",
                                    note,
                                    t.text_secondary,
                                );
                                let w1 = label.width("Try again") + 22.0;
                                p.button(
                                    (inset, act_cy, w1, 28.0),
                                    8.0,
                                    Some(t.primary_bg),
                                    "Try again",
                                    label,
                                    t.primary_fg,
                                );
                                draw_footer(
                                    "Papers never leave this Mac.",
                                    Some("Use Ollama or another server"),
                                );
                            }
                            BuiltInBlurSpec::EngineMissing => {
                                draw_title("qwen3.5-4b");
                                p.text(
                                    inset,
                                    lines_y + 8.5,
                                    "The built-in engine is missing. Reinstall Locus.",
                                    note,
                                    t.amber,
                                );
                                draw_footer(
                                    "Papers never leave this Mac.",
                                    Some("Use Ollama or another server"),
                                );
                            }
                        }
                    }
                    ProviderSetupKind::LocalExternal {
                        endpoint,
                        has_error,
                    } => {
                        let seg_labels = ["Ollama", "LM Studio", "Custom"];
                        let seg_w = 234.0;
                        let seg_h = 28.0;
                        let top_y = top + 16.0;
                        p.fill(inset, top_y, seg_w, seg_h, 8.0, t.hover_fill);
                        let mut sx = inset + 2.0;
                        for (i, text) in seg_labels.into_iter().enumerate() {
                            let w = (seg_w - 4.0) / 3.0;
                            if i as u8 == *endpoint {
                                p.fill(
                                    sx,
                                    top_y + 2.0,
                                    w,
                                    seg_h - 4.0,
                                    6.0,
                                    if t.is_dark {
                                        t.island_btn_hover
                                    } else {
                                        t.card_bg
                                    },
                                );
                            }
                            p.text(
                                sx + (w - ui(12.0, REGULAR).width(text)) * 0.5,
                                top_y + seg_h * 0.5,
                                text,
                                ui(12.0, REGULAR),
                                if i as u8 == *endpoint {
                                    t.text
                                } else {
                                    t.text_secondary
                                },
                            );
                            sx += w;
                        }
                        if *endpoint == 2 {
                            let row_y = top_y + 40.0;
                            let ctx_w = 136.0;
                            let url_w = (W - 2.0 * inset) - ctx_w - 8.0;
                            p.fill(inset, row_y, url_w, 30.0, 8.0, t.hover_fill);
                            p.text(
                                inset + 10.0,
                                row_y + 15.0,
                                "http://127.0.0.1:8080/v1",
                                note,
                                t.text_muted,
                            );
                            p.fill(right - ctx_w, row_y, ctx_w, 30.0, 8.0, t.hover_fill);
                            p.text(
                                right - ctx_w + 10.0,
                                row_y + 15.0,
                                "Context tokens",
                                note,
                                t.text_muted,
                            );
                            let btn_w = label.width("Test & save") + 22.0;
                            p.button(
                                (right - btn_w, row_y + 40.0, btn_w, 28.0),
                                8.0,
                                Some(t.primary_bg),
                                "Test & save",
                                label,
                                t.primary_fg,
                            );
                            if *has_error {
                                p.text(
                                    inset,
                                    row_y + 54.0,
                                    "Use a loopback address.",
                                    ui(12.0, REGULAR),
                                    t.red,
                                );
                            }
                        } else {
                            let subtitle = if *endpoint == 0 {
                                "Runs on this Mac. Papers never leave your computer."
                            } else {
                                "Local server (http://127.0.0.1:1234)."
                            };
                            p.text(inset, top_y + 48.0, subtitle, note, t.text_secondary);
                            let btn_w = label.width("Check again") + 22.0;
                            p.button(
                                (inset, top_y + 80.0, btn_w, 28.0),
                                8.0,
                                Some(t.selected_fill),
                                "Check again",
                                label,
                                t.text,
                            );
                        }
                        if locus_core::builtin_local_supported() {
                            let foot_cy =
                                top + SETUP_BODY_H - crate::builtin_card::SLOT_FOOTER_H * 0.5;
                            p.right(
                                right,
                                foot_cy,
                                "Use built-in model",
                                ui(12.0, REGULAR),
                                t.text_muted,
                            );
                        }
                    }
                }
            }
        }

        let show_legend = match spec {
            ProviderCardSpec::List(_) | ProviderCardSpec::ApiKeys { .. } => true,
            ProviderCardSpec::Setup(setup) => setup.is_api,
        };
        if show_legend {
            let legend_cy = card_h + LEGEND_GAP + LEGEND_H * 0.5;
            star(5.0, legend_cy, 10.0, t.text_secondary);
            p.text(
                15.0,
                legend_cy,
                "API usage is billed separately.",
                ui(12.0, REGULAR),
                t.text_muted,
            );
        }
        pixels(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cubic_bezier_keeps_its_ends_and_only_rises() {
        for (x1, y1, x2, y2) in [(0.16, 0.84, 0.24, 1.0), (0.5, 0.0, 0.75, 0.4)] {
            assert_eq!(cubic_bezier(x1, y1, x2, y2, 0.0), 0.0);
            assert_eq!(cubic_bezier(x1, y1, x2, y2, 1.0), 1.0);
            let mut last = 0.0;
            for i in 0..=1000 {
                let v = cubic_bezier(x1, y1, x2, y2, i as f32 / 1000.0);
                assert!(v >= last - 1e-5 && v <= 1.0 + 1e-5, "{i}: {v} after {last}");
                last = v;
            }
        }
        for i in 1..10 {
            let t = i as f32 / 10.0;
            assert!((cubic_bezier(0.25, 0.25, 0.75, 0.75, t) - t).abs() < 1e-5);
        }
    }

    #[test]
    fn focus_weights_always_sum_to_one_without_jumps() {
        for (stop, at) in FOCUS_STOPS.into_iter().enumerate() {
            assert!((focus_weights(at)[stop] - 1.0).abs() < 1e-6, "{at}");
        }
        let mut last = focus_weights(0.0);
        for i in 0..=1000 {
            let t = i as f32 / 1000.0;
            let w = focus_weights(t);
            assert!((w.iter().sum::<f32>() - 1.0).abs() < 1e-5);
            assert!(w.iter().all(|v| (0.0..=1.0).contains(v)));
            for k in 0..5 {
                assert!((w[k] - last[k]).abs() < 0.025, "jump at {i}");
            }
            assert!(t < FOCUS_STOPS[1] || w[0] == 0.0, "live at {t}");
            last = w;
        }
        for alone in 0..5 {
            let weights = std::array::from_fn(|i| if i == alone { 1.0 } else { 0.0 });
            assert_eq!(over(weights, 0.7, [1.0; 5]), weights.map(|w| w * 0.7));
        }
    }

    #[test]
    fn a_glass_panel_keeps_its_tint_through_every_focus_stop() {
        for tint in [0.065, 0.52] {
            for i in 0..=240 {
                let t = i as f32 / 240.;
                let opacity = 1. - t;
                let layers = over(focus_weights(t), opacity, [tint; 5]);
                let visible = 1. - layers.iter().map(|a| 1. - tint * a).product::<f32>();
                assert!((visible - opacity * tint).abs() < 1e-6);
            }
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod picture_tests {
    use super::painter::Buffer;
    use super::*;
    use crate::onboarding::FolderContents;
    use crate::theme::ThemeMode;

    fn block(w: usize, h: usize, color: [f32; 3]) -> Buffer {
        let pad = BLUR_PAD as usize;
        let mut out = Buffer::new(w + 2 * pad, h + 2 * pad);
        for y in pad..pad + h {
            for x in pad..pad + w {
                out.px[y * out.w + x] = [color[0], color[1], color[2], 1.0];
            }
        }
        out
    }

    #[test]
    fn surface_blending_keeps_button_colors_and_clear_padding() {
        for background in [gpui::rgb(0x111118), gpui::rgb(0xf8f8f9)] {
            let mut buffer = Buffer::new(5, 1);
            let alphas = [0., 0.01, 0.1, 0.4, 1.];
            for (pixel, alpha) in buffer.px.iter_mut().zip(alphas) {
                *pixel = [0.7 * alpha, 0.3 * alpha, 0.9 * alpha, alpha];
            }
            let original = buffer.clone();
            buffer.resolve_surface(background);
            assert_eq!(buffer.px[0], [0.; 4]);
            assert!(buffer.px[2..].iter().all(|pixel| pixel[3] == 1.));
            for (old, new) in original.px.iter().zip(buffer.px) {
                for (i, bg) in [background.r, background.g, background.b]
                    .into_iter()
                    .enumerate()
                {
                    let expected = old[i] + bg * (1. - old[3]);
                    let actual = new[i] + bg * (1. - new[3]);
                    assert!((expected - actual).abs() < 1e-6);
                }
            }
        }
    }

    #[test]
    fn three_box_blurs_spread_like_a_gaussian() {
        for sigma in [2.0_f32, 5.0, 5.5] {
            let mut dot = Buffer::new(101, 101);
            dot.px[50 * 101 + 50] = [1.0; 4];
            let out = dot.blurred(sigma);
            let total: f32 = out.px.iter().map(|p| p[3]).sum();
            assert!((total - 1.0).abs() < 0.01, "{sigma}: kept {total}");
            let spread: f32 = (0..101 * 101)
                .map(|i| out.px[i][3] * ((i % 101) as f32 - 50.0).powi(2))
                .sum();
            assert!(
                (spread.sqrt() - sigma).abs() < sigma * 0.1,
                "{sigma}: {}",
                spread.sqrt()
            );
        }
    }

    #[test]
    fn blur_diffuses_into_the_padding_and_stays_clean_as_straight_bgra() {
        let color = [0.8, 0.4, 0.2];
        let base = block(100, 40, color);
        for (level, sigma) in SIGMAS.into_iter().enumerate() {
            let mut out = base.blurred(sigma);
            out.feather(FEATHER);
            let alpha = |x: usize, y: usize| out.px[y * out.w + x][3];
            let mid = out.h / 2;
            let halo: Vec<f32> = (1..=4)
                .map(|k| alpha(BLUR_PAD as usize - 1 - (k - 1) * level.max(1) * 3, mid))
                .collect();
            assert!(halo[0] > 0.0, "no halo at {sigma}");
            assert!(halo.windows(2).all(|w| w[0] >= w[1]), "{sigma}: {halo:?}");
            for x in 0..out.w {
                assert_eq!(alpha(x, 0), 0.0);
                assert_eq!(alpha(x, out.h - 1), 0.0);
            }
            for p in &out.px {
                assert!(p.iter().all(|c| c.is_finite() && (0.0..=1.001).contains(c)));
                assert!(p[0] <= p[3] + 1e-4, "color outran alpha: {p:?}");
            }
            let bytes = out.to_bgra();
            assert_eq!(bytes[3], 0);
            for (p, b) in out.px.iter().zip(bytes.as_chunks::<4>().0) {
                if p[3] > 0.01 {
                    for (got, want) in [(b[2], color[0]), (b[1], color[1]), (b[0], color[2])] {
                        assert!(got.abs_diff((want * 255.0) as u8) <= 2, "{b:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn every_group_draws_and_blurs() {
        let t = Palette::build(ThemeMode::Light, &Default::default());
        let row = |id, name, billing, is_api, status: &str| ProviderRowSpec {
            id,
            name,
            billing,
            is_api,
            status: status.to_string(),
            ready: status == "Signed in" || status == "Connected",
            warning: false,
        };
        let specs = [
            GroupSpec::Heading {
                title: "Connect an AI provider",
                lede: Some(
                    "Screen full-text PDFs against your criteria. Analysis sends paper content to the provider you choose.",
                ),
            },
            GroupSpec::Providers(ProviderCardSpec::List(vec![
                row("api_keys", "API keys", "API", true, "2 connected"),
                row("claude", "Claude", "Subscription", false, "Signed in"),
                row("codex", "Codex (ChatGPT)", "Subscription", false, "Signed in"),
                row(
                    "antigravity",
                    "Antigravity (Gemini)",
                    "Subscription",
                    false,
                    "Signed in",
                ),
                row("local", "Local", "On this Mac", false, "Ready"),
            ])),
            GroupSpec::Providers(ProviderCardSpec::ApiKeys {
                status: "2 connected".into(),
                ready: true,
                warning: false,
                rows: vec![
                    row("anthropic_api", "Anthropic API", "", false, "Connected"),
                    row("openai_api", "OpenAI API", "", false, "Add key"),
                    row("gemini_api", "Gemini API", "", false, "Add key"),
                    row("openrouter", "OpenRouter", "", false, "Connected"),
                ],
            }),
            GroupSpec::Providers(ProviderCardSpec::Setup(ProviderSetupSpec {
                id: "local",
                name: "Local",
                is_api: false,
                status: "Set up",
                ready: false,
                warning: false,
                body: ProviderSetupKind::LocalBuiltIn(BuiltInBlurSpec::Offer {
                    model: "qwen3.5-9b",
                    has_alternatives: true,
                }),
            })),
            GroupSpec::Providers(ProviderCardSpec::Setup(ProviderSetupSpec {
                id: "local",
                name: "Local",
                is_api: false,
                status: "Downloading",
                ready: false,
                warning: false,
                body: ProviderSetupKind::LocalBuiltIn(BuiltInBlurSpec::Downloading {
                    model: "qwen3.5-9b",
                    percent_step: 40,
                }),
            })),
            GroupSpec::Providers(ProviderCardSpec::Setup(ProviderSetupSpec {
                id: "local",
                name: "Choose a model",
                is_api: false,
                status: "Set up",
                ready: false,
                warning: false,
                body: ProviderSetupKind::LocalBuiltIn(BuiltInBlurSpec::Choose { row_count: 4 }),
            })),
            GroupSpec::Providers(ProviderCardSpec::Setup(ProviderSetupSpec {
                id: "local",
                name: "Local",
                is_api: false,
                status: "Set up",
                ready: false,
                warning: false,
                body: ProviderSetupKind::LocalBuiltIn(BuiltInBlurSpec::Terms {
                    model: "medgemma-2-e4b",
                }),
            })),
            GroupSpec::Providers(ProviderCardSpec::Setup(ProviderSetupSpec {
                id: "local",
                name: "Local",
                is_api: false,
                status: "Ready",
                ready: true,
                warning: false,
                body: ProviderSetupKind::LocalBuiltIn(BuiltInBlurSpec::Ready {
                    model: "qwen3.5-9b",
                    loaded: true,
                    on_battery: true,
                }),
            })),
            GroupSpec::Providers(ProviderCardSpec::Setup(ProviderSetupSpec {
                id: "local",
                name: "Local",
                is_api: false,
                status: "Needs attention",
                ready: false,
                warning: true,
                body: ProviderSetupKind::LocalBuiltIn(BuiltInBlurSpec::OutOfMemory {
                    model: "qwen3.5-9b",
                }),
            })),
            GroupSpec::Providers(ProviderCardSpec::Setup(ProviderSetupSpec {
                id: "local",
                name: "Local",
                is_api: false,
                status: "Needs attention",
                ready: false,
                warning: true,
                body: ProviderSetupKind::LocalBuiltIn(BuiltInBlurSpec::EngineMissing),
            })),
            GroupSpec::Providers(ProviderCardSpec::Setup(ProviderSetupSpec {
                id: "local",
                name: "Local",
                is_api: false,
                status: "Ready",
                ready: true,
                warning: false,
                body: ProviderSetupKind::LocalExternal {
                    endpoint: 0,
                    has_error: false,
                },
            })),
            GroupSpec::Providers(ProviderCardSpec::Setup(ProviderSetupSpec {
                id: "anthropic_api",
                name: "Anthropic API",
                is_api: true,
                status: "Add key",
                ready: false,
                warning: false,
                body: ProviderSetupKind::ApiKey {
                    name: "Anthropic API".into(),
                    env_var: "ANTHROPIC_API_KEY",
                    oauth: false,
                    env_managed: false,
                    connected: false,
                    exhausted: false,
                    signing_in: false,
                    verifying: false,
                    typed: false,
                    has_error: false,
                },
            })),
            GroupSpec::Providers(ProviderCardSpec::Setup(ProviderSetupSpec {
                id: "openrouter",
                name: "OpenRouter",
                is_api: true,
                status: "Connect",
                ready: false,
                warning: false,
                body: ProviderSetupKind::ApiKey {
                    name: "OpenRouter".into(),
                    env_var: "OPENROUTER_API_KEY",
                    oauth: true,
                    env_managed: false,
                    connected: true,
                    exhausted: false,
                    signing_in: false,
                    verifying: false,
                    typed: false,
                    has_error: false,
                },
            })),
            GroupSpec::ProvidersFooter {
                show_back: false,
                later: true,
                next: "Continue",
                enabled: false,
                primary: true,
            },
            GroupSpec::StartAction("Create project", true),
            GroupSpec::StartAction("Try tutorial project", false),
            GroupSpec::QuietAction("Back"),
            GroupSpec::Folder {
                new_tab: true,
                name: "Locus".into(),
                display_path: "~/Documents/Locus".into(),
                parent_display_path: "~/Documents".into(),
                new_name: "Systematic Reviews".into(),
                status: "Creates ~/Documents/Systematic Reviews".into(),
                status_tone: FolderStatusTone::Muted,
                show_reset: false,
                show_open: false,
                show_missing_icon: false,
            },
            GroupSpec::Folder {
                new_tab: true,
                name: "Locus".into(),
                display_path: "~/Documents/Locus".into(),
                parent_display_path: "~/Documents".into(),
                new_name: "a/b".into(),
                status: "Use a name without slashes.".into(),
                status_tone: FolderStatusTone::Error,
                show_reset: false,
                show_open: false,
                show_missing_icon: false,
            },
            GroupSpec::Folder {
                new_tab: false,
                name: "A folder with a very long name that cannot fit on its line at all".into(),
                display_path: "~/Documents/Reviews/2026/Adolescent anxiety/Locus".repeat(3),
                parent_display_path: "~/Documents/Reviews/2026".into(),
                new_name: String::new(),
                status: FolderContents::Projects(3).line(),
                status_tone: FolderStatusTone::Good,
                show_reset: true,
                show_open: true,
                show_missing_icon: false,
            },
            GroupSpec::Folder {
                new_tab: false,
                name: "Locus".into(),
                display_path: "~/Documents/Locus".into(),
                parent_display_path: "~/Documents".into(),
                new_name: String::new(),
                status: FolderContents::Missing.line(),
                status_tone: FolderStatusTone::Muted,
                show_reset: false,
                show_open: false,
                show_missing_icon: true,
            },
            GroupSpec::FolderFooter {
                later: true,
                next: "Continue",
            },
        ];
        for spec in &specs {
            let base = painter::draw(spec, t, ".SystemUIFont");
            assert!(base.px.iter().any(|p| p[3] > 0.5), "{spec:?} is empty");
            let first = group_picture(None, spec, t, ".SystemUIFont").unwrap();
            let again = group_picture(Some(first.clone()), spec, t, ".SystemUIFont").unwrap();
            assert!(
                Arc::ptr_eq(&first.1, &again.1),
                "an unchanged group was redrawn"
            );
        }

        // Browse and New folder keep identical dimensions in both themes.
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let palette = Palette::build(mode, &Default::default());
            let browse = painter::draw(
                &GroupSpec::Folder {
                    new_tab: false,
                    name: "Locus".into(),
                    display_path: "~/Documents/Locus".into(),
                    parent_display_path: "~/Documents".into(),
                    new_name: String::new(),
                    status: FolderContents::Projects(3).line(),
                    status_tone: FolderStatusTone::Good,
                    show_reset: false,
                    show_open: true,
                    show_missing_icon: false,
                },
                palette,
                ".SystemUIFont",
            );
            let new_folder = painter::draw(
                &GroupSpec::Folder {
                    new_tab: true,
                    name: "Locus".into(),
                    display_path: "~/Documents/Locus".into(),
                    parent_display_path: "~/Documents".into(),
                    new_name: "Systematic Reviews".into(),
                    status: "Creates ~/Documents/Systematic Reviews".into(),
                    status_tone: FolderStatusTone::Muted,
                    show_reset: false,
                    show_open: false,
                    show_missing_icon: false,
                },
                palette,
                ".SystemUIFont",
            );
            assert_eq!((browse.w, browse.h), (new_folder.w, new_folder.h));
        }
    }
}
