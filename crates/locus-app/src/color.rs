//! Perceptual OKLCH surface & accent derivation with WCAG contrast guarantees.
//!
//! A single chosen surface seed supplies hue and strength; Light or Dark fixes lightness per
//! elevation role so one color becomes a pale tint in Light mode and a deep rich surface in Dark.

pub type Rgb = [f32; 3]; // gamma-encoded sRGB, 0..=1

#[derive(Clone, Copy, Debug)]
pub struct Lch {
    pub l: f32,
    pub c: f32,
    pub h: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct SwatchPreset {
    pub name: &'static str,
    /// `None` represents the default (Neutral surface or Default ink accent).
    pub hex: Option<&'static str>,
    /// Preview dot color in the swatch row.
    pub preview_hex: &'static str,
}

pub const SURFACE_PRESETS: &[SwatchPreset] = &[
    SwatchPreset {
        name: "Neutral",
        hex: None,
        preview_hex: "#8E939E",
    },
    SwatchPreset {
        name: "Ocean",
        hex: Some("#5B8FC9"),
        preview_hex: "#5B8FC9",
    },
    SwatchPreset {
        name: "Sage",
        hex: Some("#6DA07A"),
        preview_hex: "#6DA07A",
    },
    SwatchPreset {
        name: "Teal",
        hex: Some("#54A09B"),
        preview_hex: "#54A09B",
    },
    SwatchPreset {
        name: "Sand",
        hex: Some("#C5A36A"),
        preview_hex: "#C5A36A",
    },
    SwatchPreset {
        name: "Clay",
        hex: Some("#C48468"),
        preview_hex: "#C48468",
    },
    SwatchPreset {
        name: "Rose",
        hex: Some("#C27890"),
        preview_hex: "#C27890",
    },
    SwatchPreset {
        name: "Lilac",
        hex: Some("#9682CC"),
        preview_hex: "#9682CC",
    },
];

pub const ACCENT_PRESETS: &[SwatchPreset] = &[
    SwatchPreset {
        name: "Default",
        hex: None,
        preview_hex: "#2563EB",
    },
    SwatchPreset {
        name: "Blue",
        hex: Some("#2563EB"),
        preview_hex: "#2563EB",
    },
    SwatchPreset {
        name: "Indigo",
        hex: Some("#4F46E5"),
        preview_hex: "#4F46E5",
    },
    SwatchPreset {
        name: "Purple",
        hex: Some("#8B3FD9"),
        preview_hex: "#8B3FD9",
    },
    SwatchPreset {
        name: "Rose",
        hex: Some("#D13C86"),
        preview_hex: "#D13C86",
    },
    SwatchPreset {
        name: "Orange",
        hex: Some("#D9661F"),
        preview_hex: "#D9661F",
    },
    SwatchPreset {
        name: "Teal",
        hex: Some("#0F8A8A"),
        preview_hex: "#0F8A8A",
    },
    SwatchPreset {
        name: "Graphite",
        hex: Some("#5B6472"),
        preview_hex: "#5B6472",
    },
];

pub fn parse_hex(raw: &str) -> Option<Rgb> {
    let hex = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
    if hex.len() != 6 || !hex.is_ascii() {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some([
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
    ])
}

pub fn rgb_to_hex(rgb: Rgb) -> String {
    format!(
        "#{:02X}{:02X}{:02X}",
        (rgb[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgb[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgb[2].clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}

/// Convert HSL (`h_deg` in 0..360, `s` in 0..=1, `l` in 0..=1) to sRGB.
pub fn hsl_to_rgb(h_deg: f32, s: f32, l: f32) -> Rgb {
    let h = h_deg.rem_euclid(360.0) / 60.0;
    let s = s.clamp(0.0, 1.0);
    let l = l.clamp(0.0, 1.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r1, g1, b1) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c * 0.5;
    [r1 + m, g1 + m, b1 + m]
}

pub fn rgb_to_hsl(rgb: Rgb) -> (f32, f32, f32) {
    let [r, g, b] = rgb;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d < 1e-5 {
        return (215.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-5);
    let h = if (max - r).abs() < 1e-5 {
        60.0 * (((g - b) / d).rem_euclid(6.0))
    } else if (max - g).abs() < 1e-5 {
        60.0 * (((b - r) / d) + 2.0)
    } else {
        60.0 * (((r - g) / d) + 4.0)
    };
    (h.rem_euclid(360.0), s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
}

fn to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn to_gamma(c: f32) -> f32 {
    if c <= 0.0031308 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

pub fn rgb_to_lch(rgb: Rgb) -> Lch {
    let [r, g, b] = rgb.map(to_linear);
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();

    let ok_l = 0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s;
    let ok_a = 1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s;
    let ok_b = 0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s;

    let c = (ok_a * ok_a + ok_b * ok_b).sqrt();
    let h = ok_b.atan2(ok_a).to_degrees().rem_euclid(360.0);
    Lch { l: ok_l, c, h }
}

fn lch_to_linear(p: Lch) -> [f32; 3] {
    let rad = p.h.to_radians();
    let ok_a = p.c * rad.cos();
    let ok_b = p.c * rad.sin();

    let l = (p.l + 0.3963377774 * ok_a + 0.2158037573 * ok_b).powi(3);
    let m = (p.l - 0.1055613458 * ok_a - 0.0638541728 * ok_b).powi(3);
    let s = (p.l - 0.0894841775 * ok_a - 1.2914855480 * ok_b).powi(3);

    [
        4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
        -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
        -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s,
    ]
}

/// Lowers chroma until the color sits inside sRGB, keeping hue and lightness stable.
pub fn lch_to_rgb(mut p: Lch) -> Rgb {
    for _ in 0..64 {
        if lch_to_linear(p)
            .iter()
            .all(|x| (-0.0005..=1.0005).contains(x))
        {
            break;
        }
        p.c *= 0.94;
    }
    lch_to_linear(p).map(|v| to_gamma(v.clamp(0.0, 1.0)))
}

pub fn relative_luminance(rgb: Rgb) -> f32 {
    let [r, g, b] = rgb.map(to_linear);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

pub fn contrast(a: Rgb, b: Rgb) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

pub fn over(fg: Rgb, alpha: f32, bg: Rgb) -> Rgb {
    [
        fg[0] * alpha + bg[0] * (1.0 - alpha),
        fg[1] * alpha + bg[1] * (1.0 - alpha),
        fg[2] * alpha + bg[2] * (1.0 - alpha),
    ]
}

pub fn lerp_rgb(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// Derived opaque surface & text roles for one mode and surface seed.
#[derive(Clone, Copy, Debug)]
pub struct DerivedSurfaces {
    pub window: Rgb,
    pub sidebar: Rgb,
    pub tray: Rgb,
    pub card: Rgb,
    pub popover: Rgb,
    pub text: Rgb,
    pub text_secondary: Rgb,
    pub text_muted: Rgb,
}

/// Derive all surface & text roles from a single optional `#RRGGBB` seed.
///
/// Neutral uses a faint cool-neutral hue (265° at 0.08 strength). Any chromatic seed adapts to
/// a pale tint in Light mode and a deep graphite-tinted surface in Dark mode, with a real
/// WCAG-safe lightness response from the seed so Sun/Moon Brightness adjustments remain vivid
/// and never collapse chromatic hues back to neutral blue.
pub fn derive_surfaces(dark: bool, seed_hex: Option<&str>) -> DerivedSurfaces {
    let seed_rgb = seed_hex.and_then(parse_hex);
    let (hue, strength, norm_l) = match seed_rgb {
        Some(rgb) => {
            let lch = rgb_to_lch(rgb);
            let (_, hsl_s, _) = rgb_to_hsl(rgb);
            let rgb_chroma = rgb[0].max(rgb[1]).max(rgb[2]) - rgb[0].min(rgb[1]).min(rgb[2]);
            let (h, s) = if hsl_s >= 0.04 && rgb_chroma >= 0.012 {
                // Scale chroma by the available lightness gamut so darkening or lightening a
                // chromatic seed preserves its hue and tint strength instead of collapsing.
                let gamut = (lch.l.min(1.0 - lch.l) / 0.38).clamp(0.22, 1.0);
                let rel_chroma = lch.c / (0.10 * gamut);
                (lch.h, rel_chroma.max(hsl_s * 0.65).clamp(0.18, 1.0))
            } else {
                (265.0, 0.08)
            };
            // Keep preset seeds (lch.l ~ 0.63..0.73) and `None` centered cleanly near 0.0,
            // while giving Sun/Moon darkness adjustments a clear, WCAG-safe response.
            let center = 0.65;
            let norm = if lch.l < center {
                let span = if dark { 0.42 } else { 0.25 };
                ((lch.l - center) / span).clamp(-1.0, 0.0)
            } else {
                let span = if dark { 0.28 } else { 0.35 };
                ((lch.l - center) / span).clamp(0.0, 1.0)
            };
            (h, s, norm)
        }
        None => (265.0, 0.08, 0.0),
    };
    let shift = |neg: f32, pos: f32| {
        if norm_l < 0.0 {
            norm_l * neg
        } else {
            norm_l * pos
        }
    };
    let make = |base_l: f32, neg: f32, pos: f32, max_c: f32| {
        lch_to_rgb(Lch {
            l: (base_l + shift(neg, pos)).clamp(0.10, 1.0),
            c: max_c * strength,
            h: hue,
        })
    };
    if dark {
        // Real near-black dark mode with distinct elevation steps (window -> tray -> sidebar -> card -> popover).
        let text_lift = norm_l.max(0.0);
        DerivedSurfaces {
            window: make(0.155, 0.050, 0.075, 0.022),
            tray: make(0.182, 0.052, 0.073, 0.026),
            sidebar: make(0.198, 0.053, 0.077, 0.030),
            card: make(0.245, 0.050, 0.065, 0.030),
            popover: make(0.272, 0.052, 0.063, 0.030),
            text: lch_to_rgb(Lch {
                l: 0.955,
                c: 0.008 * strength,
                h: hue,
            }),
            text_secondary: lch_to_rgb(Lch {
                l: 0.785 + text_lift * 0.035,
                c: 0.016 * strength,
                h: hue,
            }),
            text_muted: lch_to_rgb(Lch {
                l: 0.700 + text_lift * 0.040,
                c: 0.018 * strength,
                h: hue,
            }),
        }
    } else {
        let text_deepen = norm_l.min(0.0);
        DerivedSurfaces {
            window: make(0.980, 0.125, 0.010, 0.014),
            tray: make(0.960, 0.135, 0.010, 0.024),
            sidebar: make(0.946, 0.146, 0.012, 0.034),
            card: make(0.996, 0.081, 0.004, 0.005),
            popover: make(0.994, 0.069, 0.004, 0.005),
            text: lch_to_rgb(Lch {
                l: 0.145,
                c: 0.016 * strength,
                h: hue,
            }),
            text_secondary: lch_to_rgb(Lch {
                l: (0.425 + text_deepen * 0.085).clamp(0.32, 0.43),
                c: 0.020 * strength,
                h: hue,
            }),
            text_muted: lch_to_rgb(Lch {
                l: (0.485 + text_deepen * 0.095).clamp(0.37, 0.49),
                c: 0.020 * strength,
                h: hue,
            }),
        }
    }
}

fn step_lightness(mut p: Lch, dark: bool, ok: impl Fn(Rgb) -> bool) -> Rgb {
    while !ok(lch_to_rgb(p)) && (0.18..0.96).contains(&p.l) {
        p.l += if dark { 0.01 } else { -0.01 };
    }
    lch_to_rgb(p)
}

#[derive(Clone, Copy, Debug)]
pub struct DerivedAccent {
    /// Fill for primary buttons, switches, active chips.
    pub fill: Rgb,
    /// Hover state of `fill`.
    pub hover: Rgb,
    /// Text/icon drawn on top of `fill`.
    pub fg: Rgb,
    /// Accent used as text/icon on normal surfaces (and on soft accent fills).
    pub text: Rgb,
    /// Soft alpha to tint chips/selection fills.
    pub soft_alpha: f32,
}

/// Derive contrast-safe accent tokens. When `accent_hex` is `None`, preserves Locus's clean
/// neutral ink primary buttons with classic Locus blue accents (`#2563EB` / `#60A5FA`).
pub fn derive_accent(
    dark: bool,
    accent_hex: Option<&str>,
    surfaces: &DerivedSurfaces,
) -> DerivedAccent {
    let on = if dark {
        surfaces.popover
    } else {
        surfaces.sidebar
    };
    let Some(seed_rgb) = accent_hex.and_then(parse_hex) else {
        let base_blue = if dark {
            parse_hex("#60A5FA").unwrap()
        } else {
            parse_hex("#1D4ED8").unwrap()
        };
        let blue = step_lightness(rgb_to_lch(base_blue), dark, |c| {
            contrast(c, on) >= 4.5 && contrast(c, over(c, 0.14, on)) >= 4.5
        });
        let (fill, hover, fg) = if dark {
            (surfaces.text, [1.0, 1.0, 1.0], surfaces.window)
        } else {
            (
                surfaces.text,
                lerp_rgb(surfaces.text, [1.0; 3], 0.14),
                [1.0; 3],
            )
        };
        return DerivedAccent {
            fill,
            hover,
            fg,
            text: blue,
            soft_alpha: if dark { 0.18 } else { 0.13 },
        };
    };

    let mut p = rgb_to_lch(seed_rgb);
    p.l = if dark {
        p.l.clamp(0.62, 0.78)
    } else {
        p.l.clamp(0.42, 0.58)
    };
    let white = [1.0, 1.0, 1.0];
    let ink = lch_to_rgb(Lch {
        l: 0.18,
        c: 0.02,
        h: p.h,
    });
    let fill = step_lightness(p, dark, |c| {
        contrast(c, on) >= 3.0 && contrast(c, white).max(contrast(c, ink)) >= 4.5
    });
    let fg = if contrast(fill, white) >= contrast(fill, ink) {
        white
    } else {
        ink
    };
    let hover = if dark {
        lerp_rgb(fill, white, 0.12)
    } else {
        lerp_rgb(fill, [0.0, 0.0, 0.0], 0.10)
    };
    let text = step_lightness(p, dark, |c| {
        contrast(c, on) >= 4.5 && contrast(c, over(c, 0.16, on)) >= 4.5
    });
    DerivedAccent {
        fill,
        hover,
        fg,
        text,
        soft_alpha: if dark { 0.18 } else { 0.14 },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_presets_meet_wcag_contrast_in_both_modes() {
        for dark in [false, true] {
            for surface in SURFACE_PRESETS {
                let s = derive_surfaces(dark, surface.hex);
                for bg in [s.window, s.sidebar, s.tray, s.card, s.popover] {
                    assert!(
                        contrast(s.text, bg) >= 7.0,
                        "text contrast failed for {} dark={dark}: {}",
                        surface.name,
                        contrast(s.text, bg)
                    );
                    assert!(
                        contrast(s.text_secondary, bg) >= 4.5,
                        "secondary contrast failed for {} dark={dark}: {}",
                        surface.name,
                        contrast(s.text_secondary, bg)
                    );
                    assert!(
                        contrast(s.text_muted, bg) >= 4.0,
                        "muted contrast failed for {} dark={dark}: {}",
                        surface.name,
                        contrast(s.text_muted, bg)
                    );
                }
                for accent in ACCENT_PRESETS {
                    let a = derive_accent(dark, accent.hex, &s);
                    assert!(
                        contrast(a.fill, a.fg) >= 4.5,
                        "accent fill/fg failed for {}/{} dark={dark}: {}",
                        surface.name,
                        accent.name,
                        contrast(a.fill, a.fg)
                    );
                }
            }
        }
    }

    #[test]
    fn custom_hues_sweep_keeps_text_readable() {
        for dark in [false, true] {
            for deg in (0..360).step_by(10) {
                let rgb = lch_to_rgb(Lch {
                    l: 0.62,
                    c: 0.14,
                    h: deg as f32,
                });
                let hex = format!(
                    "#{:02X}{:02X}{:02X}",
                    (rgb[0] * 255.0).round() as u8,
                    (rgb[1] * 255.0).round() as u8,
                    (rgb[2] * 255.0).round() as u8
                );
                let s = derive_surfaces(dark, Some(&hex));
                assert!(contrast(s.text, s.sidebar) >= 7.0);
                assert!(contrast(s.text_secondary, s.sidebar) >= 4.5);
            }
        }
    }

    #[test]
    fn sun_to_moon_darkens_surfaces_without_hue_jump_and_keeps_wcag_contrast() {
        // Light mode neutral: Sun (#FFFFFF) -> Moon (#6E6E6E) visibly darkens all surfaces.
        let light_sun = derive_surfaces(false, Some("#FFFFFF"));
        let light_moon = derive_surfaces(false, Some("#6E6E6E"));
        assert!(rgb_to_lch(light_sun.window).l - rgb_to_lch(light_moon.window).l >= 0.05);
        assert!(rgb_to_lch(light_sun.sidebar).l - rgb_to_lch(light_moon.sidebar).l >= 0.06);

        // Dark mode neutral: Moon (#0C0C0C) is deeper than Sun (#737373).
        let dark_moon = derive_surfaces(true, Some("#0C0C0C"));
        let dark_sun = derive_surfaces(true, Some("#737373"));
        assert!(rgb_to_lch(dark_sun.window).l > rgb_to_lch(dark_moon.window).l + 0.02);

        // Chromatic sweep across lightnesses (Moon -> Mid -> Sun) in both modes:
        // hue stays locked to the seed and never snaps to cool blue (265°), while contrast holds.
        for dark in [false, true] {
            for deg in (0..360).step_by(30) {
                let dark_seed = rgb_to_hex(hsl_to_rgb(deg as f32, 0.72, 0.18));
                let mid_seed = rgb_to_hex(hsl_to_rgb(deg as f32, 0.72, 0.54));
                let light_seed = rgb_to_hex(hsl_to_rgb(deg as f32, 0.72, 0.84));
                let s_dark = derive_surfaces(dark, Some(&dark_seed));
                let s_mid = derive_surfaces(dark, Some(&mid_seed));
                let s_light = derive_surfaces(dark, Some(&light_seed));

                assert!(
                    rgb_to_lch(s_light.window).l > rgb_to_lch(s_dark.window).l + 0.08,
                    "dark={dark} hue={deg}: window did not darken enough ({} vs {})",
                    rgb_to_lch(s_light.window).l,
                    rgb_to_lch(s_dark.window).l
                );

                // Hue stability between dark/mid/light variants of the same chromatic seed.
                let h_dark = rgb_to_lch(s_dark.sidebar).h;
                let h_mid = rgb_to_lch(s_mid.sidebar).h;
                let h_light = rgb_to_lch(s_light.sidebar).h;
                let dist = |a: f32, b: f32| {
                    let d = (a - b).abs();
                    d.min(360.0 - d)
                };
                assert!(
                    dist(h_dark, h_mid) < 18.0 && dist(h_light, h_mid) < 18.0,
                    "dark={dark} hue={deg}: unstable sidebar hue dark={h_dark} mid={h_mid} light={h_light}"
                );

                for s in [s_dark, s_mid, s_light] {
                    for bg in [s.window, s.sidebar, s.tray, s.card, s.popover] {
                        assert!(
                            contrast(s.text, bg) >= 7.0,
                            "dark={dark} hue={deg}: text contrast {}",
                            contrast(s.text, bg)
                        );
                        assert!(
                            contrast(s.text_secondary, bg) >= 4.5,
                            "dark={dark} hue={deg}: secondary contrast {}",
                            contrast(s.text_secondary, bg)
                        );
                        assert!(
                            contrast(s.text_muted, bg) >= 4.0,
                            "dark={dark} hue={deg}: muted contrast {}",
                            contrast(s.text_muted, bg)
                        );
                    }
                }
            }
        }
    }
}
