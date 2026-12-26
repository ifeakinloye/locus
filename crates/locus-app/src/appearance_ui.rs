//! Shared native Appearance controls used by both Settings -> Appearance and Onboarding:
//! - Real draggable `Slider` rows (Grain, Glass translucency)
//! - Adaptive color swatch row with a conic rainbow dot & anchored color wheel popover
//! - Searchable macOS font dropdown enumerating all installed system & uploaded fonts

use std::cell::Cell;
use std::f32::consts::TAU;
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Anchor, AnyElement, AppContext, Bounds, Context, CursorStyle, DispatchPhase, Div, Entity,
    FontWeight, Hsla, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement, Pixels, Point, SharedString, StatefulInteractiveElement, Styled,
    Subscription, Window, anchored, canvas, deferred, div, linear_color_stop, linear_gradient, px,
};
use gpui_component::ActiveTheme as _;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit_assets::IconName;
use locus_core::normalize_hex_color;

use crate::app::LocusApp;
use crate::color::{
    Rgb, SwatchPreset, hsl_to_rgb, lerp_rgb, parse_hex, relative_luminance, rgb_to_hex, rgb_to_hsl,
};
use crate::theme::{Palette, color_wheel_texture, installed_font_families, rainbow_dot_texture};
use crate::ui::{ButtonKind, button, field, icon, menu_choice, popover, presence, tooltip};

const WHEEL_SIZE: f32 = 172.0;
const RETICLE_SIZE: f32 = 20.0;
const TRACK_W: f32 = 26.0;
const TRACK_H: f32 = 132.0;
const THUMB_SIZE: f32 = 18.0;
const DEFAULT_STRENGTH: f32 = 75.0;

pub fn swatch_hsla(hex: &str) -> Hsla {
    rgb_hsla(parse_hex(hex).unwrap_or([0.5, 0.5, 0.5]))
}

/// Which color channel a `ColorPickerControl` edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorTarget {
    Surface,
    Accent,
}

impl ColorTarget {
    fn placeholder(self) -> &'static str {
        match self {
            Self::Surface => "5B8FC9",
            Self::Accent => "2563EB",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Surface => "Surface color",
            Self::Accent => "Accent color",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Surface => "Custom surface color",
            Self::Accent => "Custom accent color",
        }
    }
}

/// Where the reticle and the brightness thumb sit. Strength lives in its own `SliderState`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct WheelPick {
    /// Clockwise from the right, matching `color_wheel_texture`.
    hue: f32,
    /// 0 at the neutral center, 1 on the vivid rim.
    radius: f32,
    /// 0 at the moon, 1 at the sun, 0.5 leaves the wheel as painted.
    brightness: f32,
    /// The mode this position was worked out for. The wheel's center differs between modes.
    dark: bool,
}

/// Radial easing of `color_wheel_texture`, so the picked color is the one under the pointer.
const WHEEL_CURVE: f32 = 0.88;
const RIM_SATURATION: f32 = 0.96;

/// Grey level of the wheel's center.
fn core_level(brightness: f32, dark: bool) -> f32 {
    let (lo, hi): (f32, f32) = if dark { (12.0, 115.0) } else { (110.0, 255.0) };
    (lo + (hi - lo) * brightness) / 255.0
}

/// HSL lightness of the wheel's rim: 0.54 at neutral brightness, as in the texture.
fn rim_lightness(brightness: f32) -> f32 {
    if brightness < 0.5 {
        0.18 + (0.54 - 0.18) * brightness * 2.0
    } else {
        0.54 + (0.84 - 0.54) * (brightness - 0.5) * 2.0
    }
}

impl WheelPick {
    fn neutral(dark: bool) -> Self {
        Self {
            hue: 215.0,
            radius: 0.0,
            brightness: if dark { 0.5 } else { 0.85 },
            dark,
        }
    }

    fn rgb(self, strength: f32) -> Rgb {
        let rim = hsl_to_rgb(
            self.hue,
            RIM_SATURATION * strength / 100.0,
            rim_lightness(self.brightness),
        );
        lerp_rgb(
            [core_level(self.brightness, self.dark); 3],
            rim,
            self.radius.powf(WHEEL_CURVE),
        )
    }

    fn hex(self, strength: f32) -> String {
        rgb_to_hex(self.rgb(strength))
    }

    /// Inverse of `rgb`. A color can be reached with several brightness and strength pairs, so
    /// this takes the exact match closest to neutral brightness and `strength`. With `lock`,
    /// strength stays put and only the wheel and brightness move.
    fn solve(rgb: Rgb, dark: bool, strength: f32, lock: bool) -> (Self, f32) {
        const STEPS: u32 = 400;
        let (hue, _, light) = rgb_to_hsl(rgb);
        let chroma = rgb[0].max(rgb[1]).max(rgb[2]) - rgb[0].min(rgb[1]).min(rgb[2]);
        let wanted = strength / 100.0;
        let mut best = (f32::MAX, Self::neutral(dark), wanted);
        for step in 0..=STEPS {
            let brightness = step as f32 / STEPS as f32;
            let core = core_level(brightness, dark);
            let rim = rim_lightness(brightness);
            // The center is grey, so lightness and chroma both blend linearly toward the rim.
            let blend = ((light - core) / (rim - core)).clamp(0.0, 1.0);
            let full = blend * (1.0 - (2.0 * rim - 1.0).abs()) * RIM_SATURATION;
            let s = if lock || full < 1e-4 {
                wanted
            } else {
                (chroma / full).clamp(0.0, 1.0)
            };
            let miss = (core + (rim - core) * blend - light).powi(2) + (full * s - chroma).powi(2);
            let cost = miss * 1e5 + (s - wanted).powi(2) + (brightness - 0.5).powi(2);
            if cost < best.0 {
                let pick = Self {
                    hue,
                    radius: blend.powf(1.0 / WHEEL_CURVE),
                    brightness,
                    dark,
                };
                best = (cost, pick, s);
            }
        }
        (best.1, (best.2 * 100.0).round())
    }

    /// Move the reticle to the pointer, stopping at the rim.
    fn at_wheel_point(self, position: Point<Pixels>, bounds: Bounds<Pixels>) -> Self {
        let offset = position - bounds.center();
        let (dx, dy) = (f32::from(offset.x), f32::from(offset.y));
        let reach = (f32::from(bounds.size.width) * 0.5).max(1.0);
        let dist = (dx * dx + dy * dy).sqrt();
        Self {
            // At the exact center there is no angle, so the last hue holds.
            hue: if dist < 0.5 {
                self.hue
            } else {
                dy.atan2(dx).to_degrees().rem_euclid(360.0)
            },
            radius: (dist / reach).clamp(0.0, 1.0),
            ..self
        }
    }

    /// Move the brightness thumb to the pointer. The top of the track is brightest.
    fn at_track_point(self, position: Point<Pixels>, bounds: Bounds<Pixels>) -> Self {
        let travel = (f32::from(bounds.size.height) - THUMB_SIZE).max(1.0);
        let y = f32::from(position.y - bounds.top()) - THUMB_SIZE * 0.5;
        Self {
            brightness: (1.0 - y / travel).clamp(0.0, 1.0),
            ..self
        }
    }
}

/// The picker's shared state, cloned into its event handlers.
#[derive(Clone)]
struct PickerModel {
    target: ColorTarget,
    pick: Rc<Cell<WheelPick>>,
    strength: Entity<SliderState>,
    hex_input: Entity<InputState>,
}

impl PickerModel {
    fn strength(&self, cx: &gpui::App) -> f32 {
        self.strength.read(cx).value().end()
    }

    /// Take a new wheel or brightness position and apply the color it lands on.
    fn commit(
        &self,
        this: &mut LocusApp,
        pick: WheelPick,
        persist: bool,
        window: &mut Window,
        cx: &mut Context<LocusApp>,
    ) {
        self.pick.set(pick);
        let hex = pick.hex(self.strength(cx));
        self.set_hex_text(Some(&hex), window, cx);
        apply_color(this, self.target, Some(hex), persist, window, cx);
    }

    /// The field shows its own `#`, so the text holds only the digits.
    fn set_hex_text(&self, hex: Option<&str>, window: &mut Window, cx: &mut Context<LocusApp>) {
        let digits = hex.unwrap_or_default().trim_start_matches('#').to_string();
        self.hex_input
            .update(cx, |i, cx| i.set_value(digits, window, cx));
    }

    /// Point the wheel, brightness and strength at a color that came from elsewhere.
    fn adopt(&self, hex: Option<&str>, window: &mut Window, cx: &mut Context<LocusApp>) {
        let dark = cx.theme().is_dark();
        let now = self.pick.get();
        if let Some(hex) = hex
            && now.dark == dark
            && now.hex(self.strength(cx)).eq_ignore_ascii_case(hex)
        {
            return;
        }
        let (pick, strength) = initial_pick(self.target, hex, dark);
        self.pick.set(pick);
        self.strength
            .update(cx, |st, cx| st.set_value(strength, window, cx));
    }
}

fn initial_pick(target: ColorTarget, hex: Option<&str>, dark: bool) -> (WheelPick, f32) {
    let rgb = hex.and_then(parse_hex).or_else(|| match target {
        // No surface color is neutral, which is the center of the wheel.
        ColorTarget::Surface => None,
        ColorTarget::Accent => parse_hex(target.placeholder()),
    });
    match rgb {
        Some(rgb) => WheelPick::solve(rgb, dark, DEFAULT_STRENGTH, false),
        None => (WheelPick::neutral(dark), DEFAULT_STRENGTH),
    }
}

/// Color wheel, brightness, strength and hex picker.
pub struct ColorPickerControl {
    pub target: ColorTarget,
    pub strength: Entity<SliderState>,
    pub hex_input: Entity<InputState>,
    pick: Rc<Cell<WheelPick>>,
    wheel_bounds: Rc<Cell<Bounds<Pixels>>>,
    dragging_wheel: Rc<Cell<bool>>,
    brightness_bounds: Rc<Cell<Bounds<Pixels>>>,
    dragging_brightness: Rc<Cell<bool>>,
    _subs: Vec<Subscription>,
}

impl ColorPickerControl {
    pub fn retire(&mut self) {
        self._subs.clear();
    }

    pub fn new(
        target: ColorTarget,
        initial_hex: Option<&str>,
        window: &mut Window,
        cx: &mut Context<LocusApp>,
    ) -> Self {
        let (pick, start_strength) = initial_pick(target, initial_hex, cx.theme().is_dark());
        let strength = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(100.0)
                .step(1.0)
                .default_value(start_strength)
        });
        let digits = initial_hex.unwrap_or_default().trim_start_matches('#');
        let hex_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(target.placeholder())
                .default_value(digits.to_string())
        });
        let model = PickerModel {
            target,
            pick: Rc::new(Cell::new(pick)),
            strength: strength.clone(),
            hex_input: hex_input.clone(),
        };
        let pick = model.pick.clone();
        let hex_model = model.clone();

        let subs = vec![
            cx.subscribe_in(&strength, window, move |this, _, event, window, cx| {
                let persist = matches!(event, SliderEvent::Release(_));
                model.commit(this, model.pick.get(), persist, window, cx);
            }),
            cx.subscribe_in(&hex_input, window, move |this, input, event, window, cx| {
                let raw = input.read(cx).value().to_string();
                match event {
                    InputEvent::Change => {
                        if let Some(hex) = normalize_hex_color(&raw) {
                            hex_model.adopt(Some(&hex), window, cx);
                            // Saved right away: Done can close the popover before a blur.
                            apply_color(this, target, Some(hex), true, window, cx);
                        } else {
                            cx.notify();
                        }
                    }
                    InputEvent::PressEnter { .. } | InputEvent::Blur => {
                        if raw.trim().is_empty() {
                            hex_model.adopt(None, window, cx);
                            apply_color(this, target, None, true, window, cx);
                        } else if let Some(hex) = normalize_hex_color(&raw) {
                            hex_model.set_hex_text(Some(&hex), window, cx);
                            apply_color(this, target, Some(hex), true, window, cx);
                        }
                    }
                    _ => {}
                }
            }),
        ];

        Self {
            target,
            strength,
            hex_input,
            pick,
            wheel_bounds: Rc::default(),
            dragging_wheel: Rc::default(),
            brightness_bounds: Rc::default(),
            dragging_brightness: Rc::default(),
            _subs: subs,
        }
    }

    fn model(&self) -> PickerModel {
        PickerModel {
            target: self.target,
            pick: self.pick.clone(),
            strength: self.strength.clone(),
            hex_input: self.hex_input.clone(),
        }
    }

    pub fn sync_from_hex(
        &self,
        hex: Option<&str>,
        window: &mut Window,
        cx: &mut Context<LocusApp>,
    ) {
        let model = self.model();
        model.adopt(hex, window, cx);
        model.set_hex_text(hex, window, cx);
    }

    /// The wheel's center flips between black and white with the mode, so the same color sits
    /// somewhere else on it after a switch.
    fn pick_for_mode(&self, active_hex: Option<&str>, strength: f32, dark: bool) -> WheelPick {
        let mut pick = self.pick.get();
        if pick.dark != dark {
            pick = match active_hex.and_then(parse_hex) {
                Some(rgb) => WheelPick::solve(rgb, dark, strength, true).0,
                None => initial_pick(self.target, None, dark).0,
            };
            self.pick.set(pick);
        }
        pick
    }

    fn render_wheel(
        &self,
        pick: WheelPick,
        live: Rgb,
        t: Palette,
        cx: &mut Context<LocusApp>,
    ) -> Div {
        let angle = pick.hue / 360.0 * TAU;
        let reach = WHEEL_SIZE * 0.5 * pick.radius;
        let left = WHEEL_SIZE * 0.5 + reach * angle.cos() - RETICLE_SIZE * 0.5;
        let top = WHEEL_SIZE * 0.5 + reach * angle.sin() - RETICLE_SIZE * 0.5;
        let (ring, outline) = if relative_luminance(live) > 0.80 {
            (gpui::black().opacity(0.78), gpui::white().opacity(0.60))
        } else {
            (gpui::white(), gpui::black().opacity(0.35))
        };
        let shift = (pick.brightness - 0.5) * 2.0;
        let tint = if shift < 0.0 {
            gpui::black().opacity(-shift * 0.70)
        } else {
            gpui::white().opacity(shift * 0.45)
        };

        drag_area(
            div().size(px(WHEEL_SIZE)).flex_shrink_0(),
            self.wheel_bounds.clone(),
            self.dragging_wheel.clone(),
            self.model(),
            WheelPick::at_wheel_point,
            cx,
        )
        .cursor(CursorStyle::Crosshair)
        .child(
            gpui::img(color_wheel_texture(t.is_dark))
                .size_full()
                .rounded_full(),
        )
        .child(div().absolute().inset(px(1.)).rounded_full().bg(tint))
        .child(
            div()
                .absolute()
                .left(px(left - 1.0))
                .top(px(top - 1.0))
                .size(px(RETICLE_SIZE + 2.0))
                .rounded_full()
                .border(px(1.))
                .border_color(outline)
                .child(
                    div()
                        .size_full()
                        .rounded_full()
                        .border(px(2.5))
                        .border_color(ring)
                        .bg(rgb_hsla(live)),
                ),
        )
    }

    fn render_brightness(&self, pick: WheelPick, t: Palette, cx: &mut Context<LocusApp>) -> Div {
        let thumb_top = (1.0 - pick.brightness) * (TRACK_H - THUMB_SIZE);
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .child(icon(IconName::Sun, 14., t.text_secondary))
            .child(
                drag_area(
                    div().w(px(TRACK_W)).h(px(TRACK_H)).flex_shrink_0(),
                    self.brightness_bounds.clone(),
                    self.dragging_brightness.clone(),
                    self.model(),
                    WheelPick::at_track_point,
                    cx,
                )
                .cursor_pointer()
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left(px((TRACK_W - 8.0) * 0.5))
                        .w(px(8.))
                        .h_full()
                        .rounded_full()
                        .border(px(0.5))
                        .border_color(t.island_ring)
                        .bg(linear_gradient(
                            180.,
                            linear_color_stop(swatch_hsla("#F4F4F5"), 0.),
                            linear_color_stop(swatch_hsla("#1C1C1F"), 1.),
                        )),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(thumb_top))
                        .left(px((TRACK_W - THUMB_SIZE) * 0.5))
                        .size(px(THUMB_SIZE))
                        .rounded_full()
                        .bg(gpui::white())
                        .border(px(0.5))
                        .border_color(gpui::black().opacity(0.22))
                        .shadow(vec![t.card_shadow()]),
                ),
            )
            .child(icon(IconName::Moon, 14., t.text_secondary))
    }

    fn render_popover(
        &self,
        id_prefix: &'static str,
        active_hex: Option<&str>,
        on_toggle: impl Fn(&mut LocusApp, &mut Window, &mut Context<LocusApp>) + Copy + 'static,
        on_preset: impl Fn(&mut LocusApp, Option<String>, &mut Window, &mut Context<LocusApp>)
        + Copy
        + 'static,
        t: Palette,
        cx: &mut Context<LocusApp>,
    ) -> Div {
        let raw_hex = self.hex_input.read(cx).value().to_string();
        let hex_invalid = !raw_hex.trim().is_empty() && normalize_hex_color(&raw_hex).is_none();
        let strength = self.strength.read(cx).value().end();
        let pick = self.pick_for_mode(active_hex, strength, t.is_dark);
        let live = active_hex
            .and_then(parse_hex)
            .unwrap_or_else(|| pick.rgb(strength));
        let divider = || div().h(px(1.)).w_full().flex_shrink_0().bg(t.hover_fill);
        let row_label = |text: &'static str| {
            div()
                .text_size(crate::ui::ui_px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.text)
                .child(text)
        };

        popover(t)
            .w(px(292.))
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .h(px(26.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(9.))
                            .child(
                                div()
                                    .size(px(22.))
                                    .rounded_full()
                                    .bg(rgb_hsla(live))
                                    .border(px(0.5))
                                    .border_color(t.island_ring),
                            )
                            .child(
                                div()
                                    .text_size(crate::ui::ui_px(13.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.text)
                                    .child(self.target.title()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .when(active_hex.is_some(), |el| {
                                el.child(
                                    button((id_prefix, 901u32), "Reset", ButtonKind::Quiet, t)
                                        .h(px(26.))
                                        .px(px(9.))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            on_preset(this, None, window, cx);
                                        })),
                                )
                            })
                            .child(
                                button((id_prefix, 902u32), "Done", ButtonKind::Primary, t)
                                    .h(px(26.))
                                    .px(px(12.))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        // Don't leave the keyboard with a field that is gone.
                                        this.focus_handle.focus(window, cx);
                                        on_toggle(this, window, cx);
                                    })),
                            ),
                    ),
            )
            .child(divider())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(16.))
                    .px(px(4.))
                    .child(self.render_wheel(pick, live, t, cx))
                    .child(self.render_brightness(pick, t, cx)),
            )
            .child(divider())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(row_label("Strength"))
                            .child(
                                div()
                                    .text_size(crate::ui::ui_px(12.))
                                    .text_color(t.text_secondary)
                                    .child(format!("{}%", strength.round() as u8)),
                            ),
                    )
                    .child(Slider::new(&self.strength)),
            )
            .child(divider())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(12.))
                            .child(row_label("Hex"))
                            .child(
                                field(t)
                                    .h(px(30.))
                                    .w(px(132.))
                                    .px(px(10.))
                                    .gap(px(6.))
                                    .child(div().text_color(t.text_muted).child("#"))
                                    .child(
                                        div().flex_1().min_w_0().child(
                                            Input::new(&self.hex_input)
                                                .appearance(false)
                                                .px_0()
                                                .w_full()
                                                .text_size(crate::ui::ui_px(12.5)),
                                        ),
                                    ),
                            ),
                    )
                    .when(hex_invalid, |el| {
                        el.child(
                            div()
                                .text_size(crate::ui::ui_px(11.))
                                .text_color(t.red)
                                .child("Enter 6 digits, like 5B8FC9"),
                        )
                    }),
            )
    }

    /// Render the swatch presets + rainbow custom-color dot + anchored popover when `open`.
    #[allow(clippy::too_many_arguments)]
    pub fn render_swatches(
        &self,
        id_prefix: &'static str,
        presets: &'static [SwatchPreset],
        active_hex: Option<&str>,
        dot_size: f32,
        gap_px: f32,
        open: bool,
        on_toggle: impl Fn(&mut LocusApp, &mut Window, &mut Context<LocusApp>) + Copy + 'static,
        on_preset: impl Fn(&mut LocusApp, Option<String>, &mut Window, &mut Context<LocusApp>)
        + Copy
        + 'static,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<LocusApp>,
    ) -> AnyElement {
        let is_custom = active_hex.is_some_and(|hex| {
            !presets
                .iter()
                .any(|p| p.hex.is_some_and(|ph| ph.eq_ignore_ascii_case(hex)))
        });
        let radius = dot_size * 0.5;
        let inner_radius = (dot_size - 4.0) * 0.5;

        let rainbow_tip: SharedString = if is_custom {
            format!("Custom color ({})", active_hex.unwrap_or_default()).into()
        } else {
            self.target.label().into()
        };

        let rainbow_img = rainbow_dot_texture();
        let picker_popover = presence(
            SharedString::from(format!("{id_prefix}-menu")),
            open.then_some(()),
            window,
            cx,
        )
        .map(|p| {
            let pop = self.render_popover(id_prefix, active_hex, on_toggle, on_preset, t, cx);
            deferred(
                anchored()
                    .anchor(Anchor::TopRight)
                    .snap_to_window_with_margin(px(8.))
                    .child(div().pt(px(dot_size + 6.)).child(p.apply(pop))),
            )
            .with_priority(3)
        });

        div()
            .flex()
            .items_center()
            .gap(px(gap_px))
            .children(presets.iter().enumerate().map(|(idx, preset)| {
                let selected = match (active_hex, preset.hex) {
                    (None, None) => true,
                    (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                    _ => false,
                };
                let hex = preset.hex.map(String::from);
                let fill_color = if self.target == ColorTarget::Accent && preset.hex.is_none() {
                    t.text
                } else {
                    swatch_hsla(preset.preview_hex)
                };
                div()
                    .id((id_prefix, idx))
                    .size(px(dot_size))
                    .flex_shrink_0()
                    .rounded(px(radius))
                    .p(px(2.))
                    .border(px(1.5))
                    .border_color(if selected {
                        t.text
                    } else {
                        gpui::transparent_black()
                    })
                    .cursor_pointer()
                    .tooltip(tooltip(preset.name))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        on_preset(this, hex.clone(), window, cx);
                    }))
                    .child(div().size_full().rounded(px(inner_radius)).bg(fill_color))
            }))
            .child(
                div()
                    .relative()
                    .flex_shrink_0()
                    .child(
                        div()
                            .id((id_prefix, 999u32))
                            .size(px(dot_size))
                            .rounded(px(radius))
                            .p(px(2.))
                            .border(px(1.5))
                            .border_color(if is_custom || open {
                                t.text
                            } else {
                                gpui::transparent_black()
                            })
                            .cursor_pointer()
                            .tooltip(tooltip(rainbow_tip))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                on_toggle(this, window, cx);
                            }))
                            .child(gpui::img(rainbow_img).size_full().rounded(px(inner_radius))),
                    )
                    .children(picker_popover),
            )
            .into_any_element()
    }
}

/// Make `el` draggable. The press starts on the element. Moves and the release are read from the
/// window, so a drag keeps tracking when the pointer leaves the element.
fn drag_area(
    el: Div,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    dragging: Rc<Cell<bool>>,
    model: PickerModel,
    locate: fn(WheelPick, Point<Pixels>, Bounds<Pixels>) -> WheelPick,
    cx: &mut Context<LocusApp>,
) -> Div {
    let view = cx.entity().downgrade();
    let press = (bounds.clone(), dragging.clone(), model.clone());
    let painted = bounds.clone();
    let tracker = canvas(
        move |now, _, _| painted.set(now),
        move |_, (), window, _| {
            // Always listening: a quick click can be released before the next paint.
            let on_move = (view.clone(), dragging.clone(), model.clone());
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                let (view, dragging, model) = &on_move;
                if phase != DispatchPhase::Capture || !dragging.get() {
                    return;
                }
                // The button can come up outside the window, where no release is delivered.
                let held = ev.pressed_button == Some(MouseButton::Left);
                dragging.set(held);
                let pick = if held {
                    locate(model.pick.get(), ev.position, bounds.get())
                } else {
                    model.pick.get()
                };
                let _ = view.update(cx, |this, cx| model.commit(this, pick, !held, window, cx));
            });
            window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture
                    && ev.button == MouseButton::Left
                    && dragging.replace(false)
                {
                    let pick = model.pick.get();
                    let _ = view.update(cx, |this, cx| model.commit(this, pick, true, window, cx));
                }
            });
        },
    )
    .absolute()
    .inset_0();

    el.relative()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                let (bounds, dragging, model) = &press;
                dragging.set(true);
                let pick = locate(model.pick.get(), ev.position, bounds.get());
                model.commit(this, pick, false, window, cx);
            }),
        )
        .child(tracker)
}

fn rgb_hsla([r, g, b]: Rgb) -> Hsla {
    gpui::Rgba { r, g, b, a: 1.0 }.into()
}

fn apply_color(
    this: &mut LocusApp,
    target: ColorTarget,
    hex: Option<String>,
    persist: bool,
    window: &mut Window,
    cx: &mut Context<LocusApp>,
) {
    match target {
        ColorTarget::Surface => this.settings.appearance.surface = hex,
        ColorTarget::Accent => this.settings.appearance.accent = hex,
    }
    if persist {
        // `update_settings` skips the write when nothing changed, and the live preview has
        // already put this color in `settings`. Save directly.
        let result = this.store.save_settings(&this.settings);
        this.saved(result, cx);
    }
    this.apply_theme(window, cx);
}

/// Searchable dropdown over all installed macOS fonts + uploaded custom fonts + System.
pub struct FontPickerControl {
    pub search: Entity<InputState>,
    pub installed_fonts: Arc<Vec<String>>,
    _sub: Subscription,
}

impl FontPickerControl {
    pub fn new(window: &mut Window, cx: &mut Context<LocusApp>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search fonts"));
        let sub = cx.subscribe_in(&search, window, |_, _, event, _, cx| {
            if let InputEvent::Change = event {
                cx.notify();
            }
        });
        let installed_fonts = Arc::new(installed_font_families(cx));
        Self {
            search,
            installed_fonts,
            _sub: sub,
        }
    }

    pub fn refresh_fonts(&mut self, cx: &gpui::App) {
        self.installed_fonts = Arc::new(installed_font_families(cx));
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_dropdown(
        &self,
        id_prefix: &'static str,
        active_font: Option<&str>,
        open: bool,
        on_toggle: impl Fn(&mut LocusApp, &mut Window, &mut Context<LocusApp>) + Copy + 'static,
        on_select: impl Fn(&mut LocusApp, Option<String>, &mut Window, &mut Context<LocusApp>)
        + Copy
        + 'static,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<LocusApp>,
    ) -> AnyElement {
        let label_str = active_font.unwrap_or("System").to_string();
        let query = self.search.read(cx).value().trim().to_ascii_lowercase();

        let menu = presence(
            SharedString::from(format!("{id_prefix}-menu")),
            open.then_some(()),
            window,
            cx,
        )
        .map(|p| {
            let mut items: Vec<(Option<String>, String)> = Vec::new();
            if query.is_empty() || "system".contains(&query) {
                items.push((None, "System".to_string()));
            }
            for family in self.installed_fonts.iter() {
                if query.is_empty() || family.to_ascii_lowercase().contains(&query) {
                    items.push((Some(family.clone()), family.clone()));
                }
            }
            // If an uploaded font isn't yet in installed_fonts, keep it visible at the top.
            if let Some(current) = active_font
                && !items.iter().any(|(f, _)| f.as_deref() == Some(current))
                && (query.is_empty() || current.to_ascii_lowercase().contains(&query))
            {
                items.insert(0, (Some(current.to_string()), current.to_string()));
            }

            let empty = items.is_empty();
            let m = popover(t)
                .w(px(260.))
                .p(px(6.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    field(t)
                        .h(px(28.))
                        .px(px(8.))
                        .gap(px(6.))
                        .child(icon(IconName::Search, 13., t.text_muted))
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&self.search)
                                    .appearance(false)
                                    .w_full()
                                    .text_size(crate::ui::ui_px(12.5)),
                            ),
                        ),
                )
                .child(
                    div()
                        .id((id_prefix, 777u32))
                        .max_h(px(232.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .when(empty, |el| {
                            el.child(
                                div()
                                    .py(px(16.))
                                    .flex()
                                    .justify_center()
                                    .text_size(crate::ui::ui_px(12.))
                                    .text_color(t.text_muted)
                                    .child("No matching fonts"),
                            )
                        })
                        .children(items.into_iter().enumerate().map(|(idx, (family, label))| {
                            let selected = active_font == family.as_deref();
                            menu_choice((id_prefix, idx + 1000), label, selected, t).on_click(
                                cx.listener(move |this, _, window, cx| {
                                    on_select(this, family.clone(), window, cx);
                                }),
                            )
                        })),
                );
            deferred(
                anchored()
                    .anchor(Anchor::TopRight)
                    .snap_to_window_with_margin(px(8.))
                    .child(div().pt(px(34.)).child(p.apply(m))),
            )
            .with_priority(3)
        });

        let trigger_tip: SharedString = label_str.clone().into();
        div()
            .relative()
            .flex_shrink_0()
            .child(
                div()
                    .id(id_prefix)
                    .h(px(30.))
                    .max_w(px(184.))
                    .px(px(11.))
                    .rounded(px(8.))
                    .bg(t.hover_fill)
                    .hover(move |s| s.bg(t.selected_fill))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(crate::ui::ui_px(12.5))
                    .text_color(t.text)
                    .tooltip(tooltip(trigger_tip))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        on_toggle(this, window, cx);
                    }))
                    .child(div().min_w_0().truncate().child(label_str))
                    .child(icon(IconName::ChevronDown, 13., t.text_muted)),
            )
            .children(menu)
            .into_any_element()
    }
}

/// Real continuous 0..=100% slider paired with a crisp right-aligned readout and reserved reset slot.
#[allow(clippy::too_many_arguments)]
pub fn render_percent_slider(
    reset_id: &'static str,
    state: &Entity<SliderState>,
    value: u8,
    default_value: u8,
    slider_w: f32,
    on_reset: Option<impl Fn(&mut LocusApp, &mut Window, &mut Context<LocusApp>) + Copy + 'static>,
    t: Palette,
    cx: &mut Context<LocusApp>,
) -> AnyElement {
    let show_reset = on_reset.is_some() && value != default_value;
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .when(on_reset.is_some(), |el| {
            let slot = div().w(px(52.)).flex().justify_end();
            el.child(if let (true, Some(reset_fn)) = (show_reset, on_reset) {
                slot.child(
                    button(reset_id, "Reset", ButtonKind::Quiet, t)
                        .h(px(26.))
                        .px(px(8.))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            reset_fn(this, window, cx);
                        })),
                )
            } else {
                slot
            })
        })
        .child(div().w(px(slider_w)).child(Slider::new(state)))
        .child(
            div()
                .w(px(36.))
                .flex()
                .justify_end()
                .text_size(crate::ui::ui_px(12.))
                .text_color(t.text_secondary)
                .child(format!("{value}%")),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::{ACCENT_PRESETS, SURFACE_PRESETS};
    use gpui::{point, size};

    fn assert_close(a: Rgb, b: Rgb, tolerance: f32, what: &str) {
        for i in 0..3 {
            assert!((a[i] - b[i]).abs() <= tolerance, "{what}: {a:?} vs {b:?}");
        }
    }

    #[test]
    fn every_preset_has_a_place_on_the_wheel() {
        for dark in [false, true] {
            for hex in SURFACE_PRESETS
                .iter()
                .chain(ACCENT_PRESETS)
                .filter_map(|p| p.hex)
            {
                let rgb = parse_hex(hex).unwrap();
                let (pick, strength) = WheelPick::solve(rgb, dark, DEFAULT_STRENGTH, false);
                // Strength snaps to whole percents, so allow a couple of steps in 255.
                assert_close(
                    pick.rgb(strength),
                    rgb,
                    0.012,
                    &format!("{hex} dark={dark}"),
                );
            }
        }
    }

    #[test]
    fn center_and_strength_follow_the_mode() {
        let at = |brightness, dark| WheelPick {
            brightness,
            ..WheelPick::neutral(dark)
        };
        assert_eq!(at(0.0, true).hex(75.0), "#0C0C0C");
        assert_eq!(at(1.0, true).hex(75.0), "#737373");
        assert_eq!(at(0.0, false).hex(75.0), "#6E6E6E");
        assert_eq!(at(1.0, false).hex(75.0), "#FFFFFF");

        // Neutral endpoints round-trip back to the center without jumping reticle or thumb.
        for (dark, hex, want_b) in [
            (false, "#6E6E6E", 0.0),
            (false, "#FFFFFF", 1.0),
            (true, "#0C0C0C", 0.0),
            (true, "#737373", 1.0),
        ] {
            let (pick, _) =
                WheelPick::solve(parse_hex(hex).unwrap(), dark, DEFAULT_STRENGTH, false);
            assert!(
                pick.radius < 0.01,
                "{hex} dark={dark} jumped off center: {pick:?}"
            );
            assert!(
                (pick.brightness - want_b).abs() < 0.02,
                "{hex} dark={dark} brightness: {}",
                pick.brightness
            );
        }

        let rim = WheelPick {
            radius: 1.0,
            ..WheelPick::neutral(true)
        };
        let [r, g, b] = rim.rgb(0.0);
        assert!((r - g).abs() < 1e-4 && (g - b).abs() < 1e-4);
        assert!(rgb_to_hsl(rim.rgb(100.0)).1 > 0.9);
    }

    #[test]
    fn light_mode_sun_to_moon_darkens_without_hue_shift() {
        use crate::color::{contrast, derive_surfaces, rgb_to_lch};

        // Neutral center: Moon is visibly darker than Sun.
        let sun_neutral = WheelPick {
            brightness: 1.0,
            ..WheelPick::neutral(false)
        }
        .hex(75.0);
        let moon_neutral = WheelPick {
            brightness: 0.0,
            ..WheelPick::neutral(false)
        }
        .hex(75.0);
        let s_sun = derive_surfaces(false, Some(&sun_neutral));
        let s_moon = derive_surfaces(false, Some(&moon_neutral));
        assert!(
            rgb_to_lch(s_sun.window).l - rgb_to_lch(s_moon.window).l >= 0.05,
            "neutral Light Sun->Moon window shift too small: sun={} moon={}",
            rgb_to_lch(s_sun.window).l,
            rgb_to_lch(s_moon.window).l
        );
        assert!(contrast(s_moon.text, s_moon.sidebar) >= 7.0);

        // Chromatic seed (warm clay/amber ~25°): Moon deepens surface without snapping to blue 265°.
        let sun_warm = WheelPick {
            hue: 25.0,
            radius: 0.85,
            brightness: 1.0,
            dark: false,
        }
        .hex(75.0);
        let moon_warm = WheelPick {
            hue: 25.0,
            radius: 0.85,
            brightness: 0.0,
            dark: false,
        }
        .hex(75.0);
        let w_sun = derive_surfaces(false, Some(&sun_warm));
        let w_moon = derive_surfaces(false, Some(&moon_warm));
        assert!(
            rgb_to_lch(w_sun.sidebar).l - rgb_to_lch(w_moon.sidebar).l >= 0.12,
            "chromatic Light Sun->Moon sidebar shift too small: sun={} moon={}",
            rgb_to_lch(w_sun.sidebar).l,
            rgb_to_lch(w_moon.sidebar).l
        );
        let hue_diff = (rgb_to_lch(w_sun.sidebar).h - rgb_to_lch(w_moon.sidebar).h).abs();
        let hue_diff = hue_diff.min(360.0 - hue_diff);
        assert!(
            hue_diff < 15.0,
            "Light Sun->Moon shifted hue by {hue_diff}° (sun={}, moon={})",
            rgb_to_lch(w_sun.sidebar).h,
            rgb_to_lch(w_moon.sidebar).h
        );
        assert!(contrast(w_moon.text, w_moon.sidebar) >= 7.0);
    }

    #[test]
    fn pointer_maps_to_the_reticle_and_thumb() {
        let wheel = Bounds::new(
            point(px(100.), px(50.)),
            size(px(WHEEL_SIZE), px(WHEEL_SIZE)),
        );
        let start = WheelPick::neutral(true);
        let below = wheel.center() + point(px(0.), px(43.));
        let pick = start.at_wheel_point(below, wheel);
        assert!((pick.hue - 90.0).abs() < 0.01 && (pick.radius - 0.5).abs() < 0.01);
        // Outside the wheel the reticle stays on the rim.
        let far = start.at_wheel_point(wheel.center() + point(px(-400.), px(0.)), wheel);
        assert!((far.hue - 180.0).abs() < 0.01 && far.radius == 1.0);

        let track = Bounds::new(point(px(0.), px(0.)), size(px(TRACK_W), px(TRACK_H)));
        assert_eq!(
            start
                .at_track_point(point(px(9.), px(-20.)), track)
                .brightness,
            1.0
        );
        assert_eq!(
            start
                .at_track_point(point(px(9.), px(500.)), track)
                .brightness,
            0.0
        );
    }
}
