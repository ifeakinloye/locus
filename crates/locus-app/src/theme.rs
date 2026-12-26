use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use gpui::{
    AnyElement, Bounds, BoxShadow, ContentMask, Corners, Hsla, IntoElement, ParentElement, Pixels,
    RenderImage, Rgba, Styled, WindowAppearance, canvas, div, point, px, size,
};
use image::{Frame, RgbaImage};
use locus_core::{AppearanceSettings, ThemePreference};

use crate::color::{Rgb, derive_accent, derive_surfaces, hsl_to_rgb, lerp_rgb};

#[cfg(target_os = "macos")]
pub const DEFAULT_FONT_FAMILY: &str = ".SystemUIFont";
#[cfg(target_os = "windows")]
pub const DEFAULT_FONT_FAMILY: &str = "Segoe UI";
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub const DEFAULT_FONT_FAMILY: &str = "sans-serif";

#[allow(dead_code)]
#[cfg(target_os = "macos")]
pub const MONO_FONT_FAMILY: &str = "Menlo";
#[allow(dead_code)]
#[cfg(target_os = "windows")]
pub const MONO_FONT_FAMILY: &str = "Consolas";
#[allow(dead_code)]
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub const MONO_FONT_FAMILY: &str = "monospace";

#[allow(dead_code)]
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub const SERIF_FONT_FAMILY: &str = "Georgia";
#[allow(dead_code)]
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub const SERIF_FONT_FAMILY: &str = "serif";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    Light,
    Dark,
}

impl ThemeMode {
    /// The mode to draw in, given the preference and the system's current appearance.
    pub fn resolve(preference: ThemePreference, system: WindowAppearance) -> Self {
        let system_dark = matches!(
            system,
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        match preference {
            ThemePreference::Light => Self::Light,
            ThemePreference::Dark => Self::Dark,
            ThemePreference::System if system_dark => Self::Dark,
            ThemePreference::System => Self::Light,
        }
    }

    pub fn is_dark(self) -> bool {
        matches!(self, Self::Dark)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub is_dark: bool,
    pub glass_active: bool,
    pub grain_opacity: f32,

    // Active surfaces (the stage retains its own surface tint)
    pub window_bg: Hsla,
    pub sidebar_bg: Hsla,
    pub tray_bg: Hsla,
    pub card_bg: Hsla,
    /// Translucent card/composer fill used on behind-window glass surfaces (`Onboarding`, composer).
    pub glass_card_bg: Hsla,

    // Guaranteed-opaque surfaces (for modals, drag previews, settings panes, stage)
    pub window_solid: Hsla,
    pub sidebar_solid: Hsla,
    pub tray_solid: Hsla,

    // The two halves of the Settings window (over a shared frosted workspace)
    pub settings_rail_bg: Hsla,
    pub settings_pane_bg: Hsla,

    pub text: Hsla,
    pub text_secondary: Hsla,
    pub text_muted: Hsla,
    pub hover_fill: Hsla,
    pub selected_fill: Hsla,

    // User-chosen accent (decoupled from semantic flag blue)
    pub accent: Hsla,
    pub accent_fg: Hsla,
    pub accent_text: Hsla,
    pub accent_soft: Hsla,

    // Dynamic Island pill
    pub island_bg: Hsla,
    pub island_ring: Hsla,
    pub island_text: Hsla,
    pub island_muted: Hsla,
    pub island_btn: Hsla,
    pub island_btn_hover: Hsla,

    // Semantic tones (invariant across accent choices)
    pub green: Hsla,
    #[allow(dead_code)]
    pub green_fg: Hsla,
    pub green_soft: Hsla,
    pub green_hl: Hsla,
    pub amber: Hsla,
    pub amber_soft: Hsla,
    pub amber_hl: Hsla,
    pub red: Hsla,
    pub red_soft: Hsla,
    pub red_hl: Hsla,
    pub blue: Hsla,
    pub blue_hl: Hsla,
    pub selection_hl: Hsla,
    /// Evidence that is not the one being read. `amber_hl` marks that one.
    pub citation_hl: Hsla,
    pub search_hl: Hsla,
    pub search_active_hl: Hsla,

    // Primary button
    pub primary_bg: Hsla,
    pub primary_hover: Hsla,
    pub primary_fg: Hsla,

    // Menus, dialogs and the search bar
    pub popover_bg: Hsla,
    pub scrim: Hsla,

    // Switch
    pub switch_on_bg: Hsla,
    pub switch_off_bg: Hsla,
    pub switch_knob: Hsla,
}

impl Palette {
    pub fn build(mode: ThemeMode, appearance: &AppearanceSettings) -> Self {
        let dark = mode.is_dark();
        let s = derive_surfaces(dark, appearance.surface.as_deref());
        let a = derive_accent(dark, appearance.accent.as_deref(), &s);

        let translucency = (f32::from(appearance.translucency.min(100)) / 100.0).clamp(0.0, 1.0);
        let glass_active = appearance.glass && appearance.translucency > 0;

        // A glass surface's alpha, given its (dark, light) ranges from 0% to 100% translucency.
        let glass_alpha = |dark_range: (f32, f32), light_range: (f32, f32)| {
            if !glass_active {
                return 1.0;
            }
            let (max_alpha, min_alpha) = if dark { dark_range } else { light_range };
            max_alpha - translucency * (max_alpha - min_alpha)
        };

        // Crystal-clear macOS behind-window Liquid Glass on sidebar and right tray.
        let sidebar_alpha = glass_alpha((0.86, 0.34), (0.82, 0.22));
        let tray_alpha = glass_alpha((0.88, 0.42), (0.86, 0.28));
        // Keep readable contrast even over the white of a PDF page.
        let settings_rail_alpha = glass_alpha((0.90, 0.66), (0.90, 0.68));
        let settings_pane_alpha = glass_alpha((0.94, 0.73), (0.95, 0.76));
        // The island and menus stay opaque, so PDF text never shows through them.
        let glass_card_bg = if glass_active {
            if dark {
                rgba_f(255, 255, 255, 0.065)
            } else {
                rgba_f(255, 255, 255, 0.52)
            }
        } else {
            rgb_a(s.card, 1.0)
        };

        // Boost secondary/muted text toward primary text when glass is active so labels stay sharp
        // even over colorful desktop wallpapers.
        let text_boost = if glass_active {
            (if dark { 0.45 } else { 0.60 }) * translucency
        } else {
            0.0
        };
        let text_secondary_rgb = lerp_rgb(s.text_secondary, s.text, text_boost);
        let text_muted_rgb = lerp_rgb(s.text_muted, s.text, text_boost);

        // Subtle Arc/Zen-style fine film grain (rendered at 1:1 physical pixels on chrome surfaces).
        let grain_opacity =
            (f32::from(appearance.grain.min(100)) / 100.0) * if dark { 0.24 } else { 0.18 };

        let window_solid = rgb_a(s.window, 1.0);
        let sidebar_solid = rgb_a(s.sidebar, 1.0);
        let tray_solid = rgb_a(s.tray, 1.0);

        let accent = rgb_a(a.fill, 1.0);
        let accent_hover = rgb_a(a.hover, 1.0);
        let accent_fg = rgb_a(a.fg, 1.0);
        let accent_text = rgb_a(a.text, 1.0);
        let accent_soft = rgb_a(a.text, a.soft_alpha);

        let (green, green_fg, green_soft, amber, amber_soft, red, red_soft, blue) = if dark {
            (
                rgba_f(74, 222, 128, 1.0),
                rgba_f(11, 20, 14, 1.0),
                rgba_f(74, 222, 128, 0.16),
                rgba_f(245, 185, 66, 1.0),
                rgba_f(245, 185, 66, 0.18),
                rgba_f(248, 113, 113, 1.0),
                rgba_f(248, 113, 113, 0.19),
                rgba_f(96, 165, 250, 1.0),
            )
        } else {
            (
                rgba_f(29, 138, 86, 1.0),
                rgba_f(255, 255, 255, 1.0),
                rgba_f(29, 138, 86, 0.13),
                rgba_f(180, 109, 18, 1.0),
                rgba_f(245, 180, 35, 0.19),
                rgba_f(207, 58, 58, 1.0),
                rgba_f(207, 58, 58, 0.12),
                rgba_f(37, 99, 235, 1.0),
            )
        };

        Self {
            is_dark: dark,
            glass_active,
            grain_opacity,

            window_bg: rgb_a(s.window, glass_alpha((0.92, 0.49), (0.90, 0.38))),
            sidebar_bg: rgb_a(s.sidebar, sidebar_alpha),
            tray_bg: rgb_a(s.tray, tray_alpha),
            card_bg: rgb_a(s.card, 1.0),
            glass_card_bg,

            window_solid,
            sidebar_solid,
            tray_solid,

            settings_rail_bg: rgb_a(s.sidebar, settings_rail_alpha),
            settings_pane_bg: rgb_a(s.window, settings_pane_alpha),

            text: rgb_a(s.text, 1.0),
            text_secondary: rgb_a(text_secondary_rgb, 1.0),
            text_muted: rgb_a(text_muted_rgb, 1.0),
            hover_fill: if dark {
                rgba_f(255, 255, 255, 0.06)
            } else {
                rgba_f(0, 0, 0, 0.045)
            },
            selected_fill: if dark {
                rgba_f(255, 255, 255, 0.105)
            } else {
                rgba_f(0, 0, 0, 0.075)
            },

            accent,
            accent_fg,
            accent_text,
            accent_soft,

            island_bg: rgb_a(s.popover, 1.0),
            // Brighter on glass, so floating surfaces keep a rim over a white page.
            island_ring: match (dark, glass_active) {
                (true, false) => rgba_f(255, 255, 255, 0.10),
                (true, true) => rgba_f(255, 255, 255, 0.16),
                (false, false) => rgba_f(0, 0, 0, 0.08),
                (false, true) => rgba_f(0, 0, 0, 0.12),
            },
            island_text: rgb_a(s.text, 1.0),
            island_muted: rgb_a(text_muted_rgb, 1.0),
            island_btn: if dark {
                rgba_f(255, 255, 255, 0.09)
            } else {
                rgba_f(0, 0, 0, 0.045)
            },
            island_btn_hover: if dark {
                rgba_f(255, 255, 255, 0.15)
            } else {
                rgba_f(0, 0, 0, 0.085)
            },

            green,
            green_fg,
            green_soft,
            green_hl: rgba_f(167, 243, 208, 0.50),
            amber,
            amber_soft,
            amber_hl: rgba_f(255, 196, 32, 0.62),
            red,
            red_soft,
            red_hl: rgba_f(254, 202, 202, 0.54),
            blue,
            blue_hl: rgba_f(191, 219, 254, 0.52),
            selection_hl: rgb_a(a.text, 0.24),
            citation_hl: rgba_f(253, 230, 138, 0.26),
            search_hl: rgba_f(255, 235, 59, 0.42),
            search_active_hl: rgba_f(255, 152, 0, 0.62),

            primary_bg: accent,
            primary_hover: accent_hover,
            primary_fg: accent_fg,

            popover_bg: rgb_a(s.popover, 1.0),
            scrim: if dark {
                rgba_f(0, 0, 0, 0.36)
            } else {
                rgba_f(0, 0, 0, 0.14)
            },

            switch_on_bg: accent,
            switch_off_bg: if dark {
                rgba_f(255, 255, 255, 0.20)
            } else {
                rgba_f(0, 0, 0, 0.16)
            },
            switch_knob: accent_fg,
        }
    }

    pub fn page_shadow(self) -> BoxShadow {
        if self.is_dark {
            BoxShadow {
                color: rgba_f(0, 0, 0, 0.24),
                offset: point(px(0.), px(3.)),
                blur_radius: px(18.),
                spread_radius: px(0.),
                inset: false,
            }
        } else {
            BoxShadow {
                color: rgba_f(0, 0, 0, 0.06),
                offset: point(px(0.), px(2.)),
                blur_radius: px(16.),
                spread_radius: px(0.),
                inset: false,
            }
        }
    }

    pub fn card_shadow(self) -> BoxShadow {
        BoxShadow {
            color: rgba_f(0, 0, 0, if self.is_dark { 0.08 } else { 0.03 }),
            offset: point(px(0.), px(1.)),
            blur_radius: px(2.),
            spread_radius: px(0.),
            inset: false,
        }
    }

    pub fn popover_shadow(self) -> BoxShadow {
        BoxShadow {
            color: rgba_f(0, 0, 0, if self.is_dark { 0.16 } else { 0.08 }),
            offset: point(px(0.), px(6.)),
            blur_radius: px(20.),
            spread_radius: px(0.),
            inset: false,
        }
    }

    pub fn island_shadow(self) -> BoxShadow {
        BoxShadow {
            color: rgba_f(0, 0, 0, if self.is_dark { 0.18 } else { 0.08 }),
            offset: point(px(0.), px(4.)),
            blur_radius: px(16.),
            spread_radius: px(0.),
            inset: false,
        }
    }
}

fn rgba_f(r: u8, g: u8, b: u8, a: f32) -> Hsla {
    Rgba {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a,
    }
    .into()
}

fn rgb_a(rgb: Rgb, a: f32) -> Hsla {
    Rgba {
        r: rgb[0],
        g: rgb[1],
        b: rgb[2],
        a,
    }
    .into()
}

const GRAIN_TILE_PX: u32 = 256;

/// Procedural fine monochrome film-grain tile (straight BGRA for GPUI's Metal shader),
/// generated once in memory and tiled at 1:1 physical pixels so it stays razor-sharp.
pub fn grain_texture() -> Arc<RenderImage> {
    static GRAIN: OnceLock<Arc<RenderImage>> = OnceLock::new();
    GRAIN
        .get_or_init(|| {
            let mut buf = vec![0u8; (GRAIN_TILE_PX * GRAIN_TILE_PX * 4) as usize];
            let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
            let mut next_u8 = || -> u8 {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 32) as u8
            };
            for px_chunk in buf.as_chunks_mut::<4>().0 {
                // Triangular zero-mean noise: gentle mid-tones dominate, extreme specks are rare.
                let n = i16::from(next_u8()) - i16::from(next_u8()); // -255..=255
                let light = n >= 0;
                let mag = n.unsigned_abs();
                // Keep per-texel straight alpha refined (0..180) so grain looks like fine paper/film.
                let alpha = ((mag * 180) / 255) as u8;
                let v = if light { 255u8 } else { 0u8 };
                // Straight BGRA (unpremultiplied — GPUI Metal shader multiplies alpha itself).
                px_chunk[0] = v;
                px_chunk[1] = v;
                px_chunk[2] = v;
                px_chunk[3] = alpha;
            }
            let image =
                RgbaImage::from_raw(GRAIN_TILE_PX, GRAIN_TILE_PX, buf).expect("grain buffer size");
            Arc::new(RenderImage::new(vec![Frame::new(image)]))
        })
        .clone()
}

/// Paint `grain_texture()` tiled at exact 1:1 physical display pixels inside the parent surface,
/// clipped cleanly to its bounds. Place between a surface's background fill and its content.
pub fn grain_layer(image: Arc<RenderImage>, opacity: f32) -> AnyElement {
    grain_layer_rounded(image, opacity, Corners::default())
}

/// [`grain_layer`] for a surface with rounded corners. GPUI's content mask is rectangular, so the
/// tiles in the corners carry the radii themselves.
pub fn grain_layer_rounded(
    image: Arc<RenderImage>,
    opacity: f32,
    radii: Corners<Pixels>,
) -> AnyElement {
    div()
        .absolute()
        .inset_0()
        .opacity(opacity)
        .child(
            canvas(
                move |_, _, _| (),
                move |bounds, (), window, _| {
                    let scale = window.scale_factor().max(1.0);
                    let tile = (GRAIN_TILE_PX as f32) / scale;
                    if tile <= 1.0
                        || f32::from(bounds.size.width) <= 0.0
                        || f32::from(bounds.size.height) <= 0.0
                    {
                        return;
                    }
                    let widest = [
                        radii.top_left,
                        radii.top_right,
                        radii.bottom_left,
                        radii.bottom_right,
                    ]
                    .into_iter()
                    .fold(0.0, |widest, r| f32::max(widest, f32::from(r)))
                    .min(tile / 2.0);
                    let cols = grain_spans(f32::from(bounds.size.width), tile, widest);
                    let rows = grain_spans(f32::from(bounds.size.height), tile, widest);
                    let pick = |corner: bool, r: Pixels| if corner { r } else { px(0.) };
                    window.with_content_mask(Some(ContentMask { bounds }), |window| {
                        for (row, &(y, h)) in rows.iter().enumerate() {
                            let (top, bottom) = (row == 0, row + 1 == rows.len());
                            for (col, &(x, w)) in cols.iter().enumerate() {
                                let (left, right) = (col == 0, col + 1 == cols.len());
                                let origin =
                                    point(bounds.origin.x + px(x), bounds.origin.y + px(y));
                                let _ = window.paint_image(
                                    Bounds::new(origin, size(px(w), px(h))),
                                    Bounds::new(origin, size(px(tile), px(tile))),
                                    Corners {
                                        top_left: pick(top && left, radii.top_left),
                                        top_right: pick(top && right, radii.top_right),
                                        bottom_left: pick(bottom && left, radii.bottom_left),
                                        bottom_right: pick(bottom && right, radii.bottom_right),
                                    },
                                    image.clone(),
                                    0,
                                    false,
                                );
                            }
                        }
                    });
                },
            )
            .size_full(),
        )
        .into_any_element()
}

/// Splits `length` into `(start, length)` spans no longer than `tile`. The last span is kept at
/// least `min` long, so that it can hold a corner radius.
fn grain_spans(length: f32, tile: f32, min: f32) -> Vec<(f32, f32)> {
    let mut spans = Vec::new();
    let mut start = 0.0;
    while start < length {
        let mut end = (start + tile).min(length);
        if end < length && length - end < min {
            end = length - min;
        }
        spans.push((start, end - start));
        start = end;
    }
    spans
}

/// Antialiased 2D color wheel texture (256x256 straight BGRA) for the Sidenote-style picker.
/// Center fades to pure black in dark mode and pure white in light mode, matching the mode.
pub fn color_wheel_texture(dark: bool) -> Arc<RenderImage> {
    static DARK_WHEEL: OnceLock<Arc<RenderImage>> = OnceLock::new();
    static LIGHT_WHEEL: OnceLock<Arc<RenderImage>> = OnceLock::new();
    let slot = if dark { &DARK_WHEEL } else { &LIGHT_WHEEL };
    slot.get_or_init(|| {
        const SIZE: u32 = 256;
        let mut buf = vec![0u8; (SIZE * SIZE * 4) as usize];
        let center = (SIZE as f32 - 1.0) * 0.5;
        let radius = (SIZE as f32) * 0.5 - 1.5;
        for y in 0..SIZE {
            for x in 0..SIZE {
                let dx = x as f32 - center;
                let dy = y as f32 - center;
                let dist = (dx * dx + dy * dy).sqrt();
                let alpha = ((radius - dist + 0.85).clamp(0.0, 1.0) * 255.0).round() as u8;
                let r_norm = (dist / radius).clamp(0.0, 1.0);
                // Angle: red on right/bottom-right, smooth full spectrum around the disc.
                let angle = dy.atan2(dx).to_degrees().rem_euclid(360.0);
                let rim = hsl_to_rgb(angle, 0.96, 0.54);
                let core = if dark {
                    [0.06, 0.06, 0.07]
                } else {
                    [0.99, 0.99, 1.0]
                };
                // Gentle radial curve so inner greys/pastels & outer vibrant hues are both easy to pick.
                let blend = r_norm.powf(0.88);
                let rgb = lerp_rgb(core, rim, blend);
                let idx = ((y * SIZE + x) * 4) as usize;
                // Straight BGRA
                buf[idx] = (rgb[2].clamp(0.0, 1.0) * 255.0).round() as u8;
                buf[idx + 1] = (rgb[1].clamp(0.0, 1.0) * 255.0).round() as u8;
                buf[idx + 2] = (rgb[0].clamp(0.0, 1.0) * 255.0).round() as u8;
                buf[idx + 3] = alpha;
            }
        }
        let image = RgbaImage::from_raw(SIZE, SIZE, buf).expect("wheel buffer size");
        Arc::new(RenderImage::new(vec![Frame::new(image)]))
    })
    .clone()
}

/// Antialiased conic rainbow color-wheel dot (straight BGRA) for custom color picker triggers.
pub fn rainbow_dot_texture() -> Arc<RenderImage> {
    static RAINBOW: OnceLock<Arc<RenderImage>> = OnceLock::new();
    RAINBOW
        .get_or_init(|| {
            const SIZE: u32 = 48;
            let mut buf = vec![0u8; (SIZE * SIZE * 4) as usize];
            let center = (SIZE as f32 - 1.0) * 0.5;
            let radius = (SIZE as f32) * 0.5 - 1.0;
            for y in 0..SIZE {
                for x in 0..SIZE {
                    let dx = x as f32 - center;
                    let dy = y as f32 - center;
                    let dist = (dx * dx + dy * dy).sqrt();
                    let alpha = ((radius - dist + 0.75).clamp(0.0, 1.0) * 255.0).round() as u8;
                    let angle = dy.atan2(dx).to_degrees().rem_euclid(360.0);
                    let sat = (dist / radius).clamp(0.25, 1.0);
                    let light = 0.56 + (1.0 - sat) * 0.24;
                    let [r, g, b] = hsl_to_rgb(angle, 0.88, light);
                    let idx = ((y * SIZE + x) * 4) as usize;
                    // Straight BGRA
                    buf[idx] = (b.clamp(0.0, 1.0) * 255.0).round() as u8;
                    buf[idx + 1] = (g.clamp(0.0, 1.0) * 255.0).round() as u8;
                    buf[idx + 2] = (r.clamp(0.0, 1.0) * 255.0).round() as u8;
                    buf[idx + 3] = alpha;
                }
            }
            let image = RgbaImage::from_raw(SIZE, SIZE, buf).expect("rainbow buffer size");
            Arc::new(RenderImage::new(vec![Frame::new(image)]))
        })
        .clone()
}

/// Enumerate all user-facing installed font families (plus memory-registered custom fonts),
/// excluding internal dot-prefixed macOS system families.
pub fn installed_font_families(cx: &gpui::App) -> Vec<String> {
    let mut set = BTreeSet::new();
    for name in cx.text_system().all_font_names() {
        let trimmed = name.trim();
        if trimmed.is_empty() || trimmed.starts_with('.') {
            continue;
        }
        set.insert(trimmed.to_string());
    }
    set.into_iter().collect()
}

/// Directory where user-uploaded fonts are stored inside Locus's app support folder.
pub fn custom_fonts_dir() -> Option<PathBuf> {
    let dir = locus_core::LocusStore::default_db_path()
        .parent()?
        .join("fonts");
    Some(dir)
}

/// Copy an uploaded `.ttf`/`.otf` file into app support and register it with GPUI's text system.
/// Returns `(copied_path, detected_family_name)`.
pub fn install_custom_font(source: &Path, cx: &mut gpui::App) -> Result<(PathBuf, String), String> {
    let ext = source
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if !matches!(ext.as_str(), "ttf" | "otf") {
        return Err("Choose a .ttf or .otf font file.".into());
    }
    let bytes = std::fs::read(source).map_err(|e| format!("Couldn't read font file. {e}"))?;
    let before: std::collections::HashSet<String> =
        cx.text_system().all_font_names().into_iter().collect();

    cx.text_system()
        .add_fonts(vec![std::borrow::Cow::Owned(bytes.clone())])
        .map_err(|e| format!("Couldn't load font. {e}"))?;

    let after = cx.text_system().all_font_names();
    let family = after
        .into_iter()
        .find(|name| !before.contains(name) && !name.starts_with('.'))
        .or_else(|| {
            source
                .file_stem()
                .and_then(|s| s.to_str())
                .map(|s| s.replace(['-', '_'], " "))
        })
        .unwrap_or_else(|| DEFAULT_FONT_FAMILY.to_string());

    let dest_dir =
        custom_fonts_dir().ok_or_else(|| "Couldn't locate Locus fonts folder.".to_string())?;
    std::fs::create_dir_all(&dest_dir).map_err(|e| format!("Couldn't create fonts folder. {e}"))?;
    let file_name = source
        .file_name()
        .ok_or_else(|| "Invalid font filename.".to_string())?;
    let dest = dest_dir.join(file_name);
    if dest != source {
        std::fs::write(&dest, bytes).map_err(|e| format!("Couldn't save font file. {e}"))?;
    }
    Ok((dest, family))
}

/// Register every `.ttf`/`.otf` font stored in Locus's custom fonts folder (plus any explicit
/// legacy `custom_font_path`) at startup so previously uploaded fonts remain selectable.
pub fn load_saved_custom_fonts(explicit_path: Option<&str>, cx: &mut gpui::App) {
    let mut loaded = std::collections::HashSet::new();
    let mut load_one = |path: &Path| {
        if !loaded.insert(path.to_path_buf()) {
            return;
        }
        if let Ok(bytes) = std::fs::read(path) {
            let _ = cx
                .text_system()
                .add_fonts(vec![std::borrow::Cow::Owned(bytes)]);
        }
    };
    if let Some(dir) = custom_fonts_dir()
        && let Ok(entries) = std::fs::read_dir(dir)
    {
        for entry in entries.flatten() {
            let path = entry.path();
            let is_font = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "ttf" | "otf"));
            if is_font {
                load_one(&path);
            }
        }
    }
    if let Some(path) = explicit_path {
        load_one(Path::new(path));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overlay_alphas(t: Palette) -> [f32; 4] {
        [t.card_bg, t.island_bg, t.popover_bg, t.window_solid].map(|c| c.a)
    }

    #[test]
    fn glass_surfaces_thin_with_translucency_and_overlays_stay_opaque() {
        for (mode, (sidebar_min, tray_min, glass_card_a), dialog_min) in [
            (ThemeMode::Dark, (0.34, 0.42, 0.065), [0.66, 0.73]),
            (ThemeMode::Light, (0.22, 0.28, 0.52), [0.68, 0.76]),
        ] {
            let mut appearance = AppearanceSettings {
                glass: true,
                translucency: 100,
                ..AppearanceSettings::default()
            };
            let p = Palette::build(mode, &appearance);
            assert!(
                (p.sidebar_bg.a - sidebar_min).abs() < 0.01,
                "{mode:?}: sidebar {} != {sidebar_min}",
                p.sidebar_bg.a
            );
            assert!(
                (p.tray_bg.a - tray_min).abs() < 0.01,
                "{mode:?}: tray {} != {tray_min}",
                p.tray_bg.a
            );
            assert!(
                (p.glass_card_bg.a - glass_card_a).abs() < 0.01,
                "{mode:?}: glass_card {} != {glass_card_a}",
                p.glass_card_bg.a
            );
            for (surface, min) in [p.settings_rail_bg, p.settings_pane_bg]
                .into_iter()
                .zip(dialog_min)
            {
                assert!(
                    (surface.a - min).abs() < 0.01,
                    "{mode:?}: dialog {} != {min}",
                    surface.a
                );
            }
            // Floating overlays over PDF content stay opaque so sharp text never bleeds through.
            assert_eq!(overlay_alphas(p), [1.0; 4]);

            appearance.glass = false;
            let solid = Palette::build(mode, &appearance);
            assert!(p.window_bg.a < 1.0);
            assert_eq!(solid.window_bg.a, 1.0);
            assert_eq!(solid.sidebar_bg.a, 1.0);
            assert_eq!(solid.tray_bg.a, 1.0);
            assert_eq!(overlay_alphas(solid), [1.0; 4]);
            assert_eq!(solid.settings_rail_bg.a, 1.0);
            assert_eq!(solid.settings_pane_bg.a, 1.0);
            assert_eq!(solid.glass_card_bg.a, 1.0);
        }
    }
}

/// One low-resolution picture per dialog. The underlying workspace is inert until dismissal.
/// Capture on opening Settings even in solid mode so switching glass on doesn't capture itself.
#[derive(Default)]
pub struct DialogBackdrop {
    open: bool,
    image: Option<Arc<RenderImage>>,
}

impl DialogBackdrop {
    pub fn sync(
        &mut self,
        window: &mut gpui::Window,
        modal: &crate::modals::ActiveModal,
        glass: bool,
    ) {
        use crate::modals::ActiveModal;
        let open = !matches!(modal, ActiveModal::None);
        if self.open == open {
            return;
        }
        self.open = open;
        if let Some(image) = self.image.take() {
            let _ = window.drop_image(image);
        }
        if open
            && (glass || matches!(modal, ActiveModal::Settings(_)))
            && let Ok(frame) = window.render_to_image()
        {
            let viewport = window.viewport_size();
            let w = (f32::from(viewport.width) / 6.).max(1.) as u32;
            let h = (f32::from(viewport.height) / 6.).max(1.) as u32;
            let small = image::imageops::resize(&frame, w, h, image::imageops::FilterType::Nearest);
            let mut frost = image::imageops::fast_blur(&small, 4.5);
            for pixel in frost.pixels_mut() {
                // GPUI's atlas expects BGRA. Flatten translucent regions so the live text
                // underneath cannot show through the picture, even at maximum translucency.
                pixel.0.swap(0, 2);
                pixel.0[3] = 255;
            }
            self.image = Some(Arc::new(RenderImage::new(vec![Frame::new(frost)])));
        }
    }

    pub fn layer(&self, t: Palette, split: bool) -> AnyElement {
        let image = self.image.clone().filter(|_| t.glass_active);
        let mut pane = t.settings_pane_bg;
        let mut rail = t.settings_rail_bg;
        if image.is_none() {
            pane.a = 1.;
            rail.a = 1.;
        }
        div()
            .absolute()
            .inset_0()
            .flex()
            .children(image.map(|image| {
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| {
                        let full = Bounds::new(point(px(0.), px(0.)), window.viewport_size());
                        let _ = window.paint_image(
                            bounds,
                            full,
                            Corners::all(px(16.)),
                            image,
                            0,
                            false,
                        );
                    },
                )
                .absolute()
                .inset_0()
            }))
            .children(split.then(|| {
                div()
                    .w(px(196.))
                    .h_full()
                    .rounded_tl(px(16.))
                    .rounded_bl(px(16.))
                    .bg(rail)
            }))
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .rounded(px(16.))
                    .rounded_tl(px(if split { 0. } else { 16. }))
                    .rounded_bl(px(if split { 0. } else { 16. }))
                    .bg(pane),
            )
            .into_any_element()
    }
}
