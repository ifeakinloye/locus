//! The paper itself: pages, highlights, text selection, search and the notices above them.

use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Animation, AnimationExt, AnyElement, Context, CursorStyle, Div, FontWeight, Hsla,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement, PinchEvent, Pixels, Point, RenderImage, ScrollEvent, SharedString,
    SpringAnimation, SpringConfig, StatefulInteractiveElement, Styled, Window, deferred, div, img,
    linear_color_stop, linear_gradient, px, relative, rgb,
};
use gpui_component::input::Input;
use gpui_kit_assets::IconName;
use locus_core::FlagPolarity;
use locus_pdf::{NormPoint, NormRect};

use crate::app::{LocusApp, STAGE_PAD, TextDrag, ZOOM_STEP};
use crate::commands::Command;
use crate::modals::ShareScope;
use crate::page_cache::PageKey;
use crate::page_layout::{PAGE_PAD_BOTTOM, PageBox, PageLayout};
use crate::swipe::AdjacentProjectPeek;
use crate::theme::Palette;
use crate::ui::{
    ButtonKind, button, command_icon_button, command_icon_button_as, command_tooltip,
    command_tooltip_as, empty_state, field, icon, icon_button, menu_item, popover, presence,
    tooltip,
};
use crate::workspace::PdfState;

/// Movement smaller than this, as a fraction of the page, is a click and not a drag.
const DRAG_SLACK: f32 = 0.004;
/// Keeps the header clear of the window's traffic lights while the sidebar is hidden.
const TRAFFIC_LIGHTS_W: f32 = if cfg!(target_os = "macos") { 66.0 } else { 0.0 };
/// A stage narrower than this drops the header's counts and folds Find into its button.
const COMPACT_STAGE_W: f32 = 640.0;
/// Find's width at rest and in use.
const FIND_W: f32 = 148.0;
const FIND_OPEN_W: f32 = 268.0;
const FIND_COMPACT_W: f32 = 26.0;
const FIND_COMPACT_OPEN_W: f32 = 224.0;
/// How far below the header pages fade in from the window's color.
const FADE_H: f32 = 28.0;

/// What the header says about one paper.
struct HeaderInfo {
    title: String,
    /// The page being read and how many there are, once the document is open.
    pages: Option<(usize, usize)>,
}

impl LocusApp {
    pub fn render_pdf_stage(
        &self,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let failed = match self.current().map(|e| &e.pdf) {
            Some(PdfState::Error(problem)) => Some(problem.clone()),
            _ => None,
        };
        let body = if self.current().is_none() {
            centered(empty_state(
                "No papers yet",
                None,
                [
                    button("stage-import", "Import PDFs", ButtonKind::Primary, t)
                        .on_click(cx.listener(|this, _, _, cx| this.choose_pdfs(cx)))
                        .into_any_element(),
                ],
                t,
            ))
        } else if let Some(id) = self
            .current()
            .filter(|e| matches!(e.pdf, PdfState::Unlinked))
            .map(|e| e.paper.id.clone())
        {
            centered(
                div()
                    .w(px(380.))
                    .max_w_full()
                    .h(px(260.))
                    .rounded(px(10.))
                    .bg(t.card_bg)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(empty_state(
                        "PDF not linked yet",
                        None,
                        [button("link-pdf", "Link PDF…", ButtonKind::Primary, t)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.choose_pdf_to_link(id.clone(), cx);
                            }))
                            .into_any_element()],
                        t,
                    )),
            )
        } else if let Some(id) = self
            .current()
            .filter(|e| matches!(e.pdf, PdfState::Missing))
            .map(|e| e.paper.id.clone())
        {
            let remove_id = id.clone();
            centered(
                div()
                    .w(px(380.))
                    .max_w_full()
                    .py(px(28.))
                    .px(px(24.))
                    .rounded(px(10.))
                    .bg(t.card_bg)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(empty_state(
                        "PDF file not found",
                        Some(
                            format!(
                                "It may have been moved, renamed, or deleted in {}.",
                                if cfg!(target_os = "macos") {
                                    "Finder"
                                } else if cfg!(target_os = "windows") {
                                    "Explorer"
                                } else {
                                    "folder"
                                }
                            )
                            .into(),
                        ),
                        [
                            button("relink-pdf", "Relink PDF…", ButtonKind::Primary, t)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.choose_pdf_to_link(id.clone(), cx);
                                }))
                                .into_any_element(),
                            button("missing-remove-paper", "Remove paper", ButtonKind::Quiet, t)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.request_remove_paper(&remove_id, cx);
                                }))
                                .into_any_element(),
                        ],
                        t,
                    )),
            )
        } else if let Some(problem) = failed {
            centered(empty_state(
                problem,
                None,
                [button("retry-pdf", "Try again", ButtonKind::Secondary, t)
                    .on_click(cx.listener(|this, _, _, cx| this.retry_pdf(cx)))
                    .into_any_element()],
                t,
            ))
        } else {
            self.render_pages(t, window, cx)
        };

        // The paper and the neighboring project's move together, under a header that stays put.
        // The island stays put too.
        let pane_w = self.stage_w + 2.0 * STAGE_PAD;
        let peek = self.swipe_peek().map(|(peek, _, dir)| {
            div()
                .id("stage-peek")
                .absolute()
                .top_0()
                .bottom_0()
                .w_full()
                .left(px(f32::from(dir) * pane_w))
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(under_header(self.render_peek_pages(peek, t), t))
        });
        let body = self.arrive(
            div().flex_1().min_h_0().child(body),
            "slide-stage",
            30.0,
            300.0,
        );
        let own = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .children(self.render_ocr_strip(t, cx))
            .child(under_header(body, t));
        let paper = div()
            .relative()
            .left(px(self.swipe_progress() * pane_w))
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(own)
            .children(peek);

        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(t.window_bg)
            .flex()
            .flex_col()
            .overflow_hidden()
            .when(t.grain_opacity > 0.001, |el| {
                el.child(crate::theme::grain_layer(
                    self.grain_image.clone(),
                    t.grain_opacity,
                ))
            })
            .child(self.render_stage_header(t, window, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(paper),
            )
            .children(self.render_dynamic_island(t, window, cx))
    }

    /// The page number being read, counting from 1.
    fn page_read(&self, layout: &PageLayout) -> usize {
        let (top, bottom) = self.viewport_y();
        layout.page_at(top + (bottom - top) * 0.4) + 1
    }

    fn peek_header(&self, peek: &AdjacentProjectPeek) -> Option<HeaderInfo> {
        peek.pdf_paper_id.as_ref()?;
        let pages = (!peek.pdf_page_dims.is_empty()).then(|| {
            let layout = PageLayout::new(&peek.pdf_page_dims, self.page_width());
            let top = -f32::from(peek.pdf_scroll.y);
            let height = f32::from(self.pdf_scroll.bounds().size.height);
            (layout.page_at(top + height * 0.4) + 1, peek.pdf_page_count)
        });
        Some(HeaderInfo {
            title: peek.pdf_title.clone(),
            pages,
        })
    }

    /// The neighboring project's paper, drawn where opening it will draw it.
    fn render_peek_pages(&self, peek: &AdjacentProjectPeek, t: Palette) -> AnyElement {
        if peek.pdf_paper_id.is_none() {
            return centered(empty_state(
                "No papers yet",
                None,
                [button("peek-stage-import", "Import PDFs", ButtonKind::Primary, t)
                    .into_any_element()],
                t,
            ));
        }
        let blank = div().flex_1().min_h_0();
        if peek.pdf_page_dims.is_empty() {
            return blank.into_any_element();
        }
        let layout = PageLayout::new(&peek.pdf_page_dims, self.page_width());
        let left =
            (self.canvas_width(&layout) - layout.page_w) / 2.0 + f32::from(peek.pdf_scroll.x);
        let top = -f32::from(peek.pdf_scroll.y);
        let height = f32::from(self.pdf_scroll.bounds().size.height).max(800.0);
        let pages = layout.near(top, top + height).filter_map(|idx| {
            let page = layout.pages.get(idx)?;
            let image = match idx {
                0 => peek.pdf_first_page.clone(),
                _ => peek
                    .pdf_more_pages
                    .iter()
                    .find(|(at, _)| *at == idx)
                    .map(|(_, image)| image.clone()),
            };
            let marks = peek
                .pdf_marks
                .iter()
                .filter(|(at, ..)| *at == idx)
                .map(|(_, r, color)| highlight(r, *color, layout.page_w, page.height));
            Some(
                sheet(left, page.top - top, layout.page_w, page.height, t)
                    .children(marks)
                    .when_some(image, |el, image| {
                        el.child(page_image(image, layout.page_w, page.height))
                    }),
            )
        });
        blank
            .relative()
            .overflow_hidden()
            .children(pages)
            .into_any_element()
    }

    /// The one header. Its controls hold still, and only the titles travel with a swipe.
    fn render_stage_header(
        &self,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let compact = self.stage_w + 2.0 * STAGE_PAD < COMPACT_STAGE_W;
        let finding = self.find.is_some();
        let progress = self.swipe_progress();

        // Whether there is a paper to share, and an open document to zoom and search.
        let ready = (
            self.current().is_some(),
            self.current().is_some_and(|e| e.pdf.document().is_some()),
        );
        // A swipe keeps the controls it began with, dimming any the project now open cannot use,
        // so nothing appears or changes width until it has settled.
        let settled = window.use_keyed_state("stage-chrome", cx, |_, _| ready);
        let (has_share, has_tools) = if progress == 0.0 {
            settled.update(cx, |settled, _| *settled = ready);
            ready
        } else {
            *settled.read(cx)
        };
        let held = |usable: bool, control: AnyElement| {
            div()
                .flex_shrink_0()
                .when(!usable, |el| el.opacity(0.4))
                .child(control)
        };

        let open = self.current().map(|entry| HeaderInfo {
            title: entry.display_title().to_string(),
            pages: entry
                .pdf
                .document()
                .map(|pdf| (self.page_read(&self.page_layout()), pdf.page_count())),
        });
        let back_key = self
            .current()
            .map(|e| SharedString::from(format!("back-to-reading-{}", e.paper.id)))
            .unwrap_or_else(|| SharedString::from("back-to-reading-none"));
        let back_target = (!(compact && finding))
            .then(|| {
                self.reading_return
                    .as_ref()
                    .filter(|(paper_id, ..)| self.is_current(paper_id))
                    .map(|&(_, page, ..)| page)
            })
            .flatten();
        let back = presence(back_key, back_target, window, cx).map(|p| {
            let pill = back_pill(p.value, t)
                .id("back-to-reading")
                .cursor_pointer()
                .hover(move |s| s.bg(t.island_btn_hover))
                .tooltip(tooltip("Return to where you were reading"))
                .on_click(cx.listener(|this, _, _, cx| this.back_to_reading(cx)));
            let shown = p.shown;
            p.inert(
                back_slot(pill)
                    .ml(px(8. * shown))
                    .max_w(px(140. * shown))
                    .top(px(3. * (1.0 - shown)))
                    .opacity(shown),
            )
            .into_any_element()
        });
        let incoming = self.swipe_peek().map(|(peek, _, dir)| {
            let back = peek
                .pdf_return_page
                .map(|page| back_slot(back_pill(page, t)).ml(px(8.)).into_any_element());
            title_layer(
                progress + f32::from(dir),
                self.peek_header(peek),
                back,
                compact,
                t,
            )
        });
        let titles = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .child(title_layer(progress, open, back, compact, t))
            .children(incoming);

        let find_compact = presence(
            "find-compact",
            (has_tools && compact && finding).then_some(()),
            window,
            cx,
        );
        let zoom = (has_tools && !(compact && (finding || find_compact.is_some()))).then(|| {
            let zoom = div()
                .flex()
                .items_center()
                .child(
                    command_icon_button("zoom-out", IconName::Minus, Command::ZoomOut, t)
                        .on_click(cx.listener(|this, _, _, cx| this.zoom_by(-ZOOM_STEP, cx))),
                )
                .child(
                    div()
                        .id("zoom-reset")
                        .w(px(42.))
                        .h(px(26.))
                        .rounded(px(7.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(crate::ui::ui_px(12.))
                        .text_color(t.text_secondary)
                        .cursor_pointer()
                        .hover(move |s| s.bg(t.hover_fill))
                        .tooltip(command_tooltip_as(
                            "Reset zoom to 100%",
                            Command::ZoomReset,
                            t,
                        ))
                        .on_click(cx.listener(|this, _, _, cx| this.set_zoom(100, cx)))
                        .child(format!("{}%", self.zoom_pct)),
                )
                .child(
                    command_icon_button("zoom-in", IconName::Plus, Command::ZoomIn, t)
                        .on_click(cx.listener(|this, _, _, cx| this.zoom_by(ZOOM_STEP, cx))),
                );
            held(ready.1, zoom.into_any_element())
        });
        let find = has_tools.then(|| {
            if compact {
                if let Some(p) = find_compact {
                    let box_el = div()
                        .id("find-box-tip")
                        .flex()
                        .when(!ready.1, |el| el.opacity(0.4))
                        .tooltip(command_tooltip(Command::FindInPaper, t))
                        .child(self.render_find_box(Some(p.shown), t, window, cx));
                    p.inert(box_el).into_any_element()
                } else {
                    let button =
                        command_icon_button("find", IconName::Search, Command::FindInPaper, t)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.open_find(window, cx)),
                            );
                    held(ready.1, button.into_any_element()).into_any_element()
                }
            } else {
                // Not wrapped, so that it can still give way on a very narrow stage.
                div()
                    .id("find-box-tip")
                    .flex()
                    .min_w(px(120.))
                    .when(!ready.1, |el| el.opacity(0.4))
                    .tooltip(command_tooltip(Command::FindInPaper, t))
                    .child(self.render_find_box(None, t, window, cx))
                    .into_any_element()
            }
        });
        let share = has_share.then(|| {
            held(
                ready.0,
                self.render_share_button(t, window, cx).into_any_element(),
            )
        });
        let show_tray = self.right_sidebar_hidden.then(|| {
            command_icon_button_as(
                "show-right-sidebar",
                IconName::PanelRight,
                "Show right sidebar",
                Command::ToggleRightSidebar,
                t,
            )
            .on_click(cx.listener(|this, _, _, cx| this.toggle_right_sidebar(cx)))
        });

        div()
            .h(px(50.))
            .flex_shrink_0()
            .px(px(STAGE_PAD))
            .flex()
            .items_center()
            .gap(px(8.))
            .when(self.sidebar_hidden, |el| {
                el.pl(px(14. + TRAFFIC_LIGHTS_W)).child(
                    command_icon_button_as(
                        "show-sidebar",
                        IconName::PanelLeft,
                        "Show sidebar",
                        Command::ToggleSidebar,
                        t,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx))),
                )
            })
            .child(titles)
            .children(zoom)
            .children(find)
            .children(share)
            .children(show_tray)
    }

    /// Find lives in the header. It widens in use, and its count and arrows fade in.
    fn render_find_box(
        &self,
        compact_shown: Option<f32>,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let find = self.find.as_ref();
        let open = find.is_some();
        let readable = self.current().is_some_and(|e| e.pdf.text().is_some());
        let status = find.map(|find| {
            if find.query.trim().is_empty() {
                String::new()
            } else if !readable {
                "Reading".into()
            } else if find.hits.is_empty() && find.searching.is_some() {
                String::new()
            } else if find.hits.is_empty() {
                "No results".into()
            } else {
                format!("{} of {}", find.active + 1, find.hits.len())
            }
        });
        // The last count stays to fade out with the arrows.
        let last = window.use_keyed_state("find-status", cx, |_, _| String::new());
        let status = match status {
            Some(status) => {
                last.update(cx, |last, _| last.clone_from(&status));
                status
            }
            None => last.read(cx).clone(),
        };
        let small = |id: &'static str, name: IconName, tip: &'static str| {
            icon_button(id, name, tip, t).size(px(22.))
        };
        let extras_base = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .child(
                div()
                    .flex_shrink_0()
                    .pr(px(3.))
                    .text_size(crate::ui::ui_px(11.5))
                    .text_color(t.text_secondary)
                    .child(status),
            )
            .child(
                small(
                    "find-previous",
                    IconName::ChevronUp,
                    "Previous match (Shift+Enter)",
                )
                .on_click(cx.listener(|this, _, _, cx| this.step_find(-1, cx))),
            )
            .child(
                small("find-next", IconName::ChevronDown, "Next match (Enter)")
                    .on_click(cx.listener(|this, _, _, cx| this.step_find(1, cx))),
            )
            .child(
                small("find-close", IconName::Close, "Close (Esc)")
                    .on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx))),
            );
        let box_base = field(t)
            .h(px(28.))
            .pl(px(8.))
            .overflow_hidden()
            .child(icon(IconName::Search, 13., t.text_muted))
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.find_input)
                        .appearance(false)
                        .w_full()
                        .text_size(crate::ui::ui_px(12.5)),
                ),
            );
        if let Some(shown) = compact_shown {
            let now = FIND_COMPACT_W + (FIND_COMPACT_OPEN_W - FIND_COMPACT_W) * shown;
            let extras = extras_base.opacity(shown.clamp(0.0, 1.0));
            return box_base
                .w(px(now))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .flex_shrink_0()
                        .overflow_hidden()
                        .max_w(px(170. * shown))
                        .child(extras),
                )
                .into_any_element();
        }
        let extras = extras_base.with_spring(
            "find-extras",
            // Settles in about a tenth of a second.
            SpringAnimation::new(SpringConfig::new(2000.0, 90.0, 1.0)).to(if open {
                1.0
            } else {
                0.0
            }),
            |el, shown| el.opacity(shown.clamp(0.0, 1.0)),
        );
        let width = if open { FIND_OPEN_W } else { FIND_W };
        box_base
            .with_spring(
                "find-box-w",
                SpringAnimation::new(SpringConfig::new(560.0, 46.0, 1.0))
                    .to(width)
                    .from(width),
                move |el, now: f32| {
                    let grown = ((now - FIND_W) / (FIND_OPEN_W - FIND_W)).clamp(0.0, 1.0);
                    el.w(px(now)).child(
                        div()
                            .flex()
                            .justify_end()
                            .flex_shrink_0()
                            .overflow_hidden()
                            .max_w(px(170. * grown))
                            .child(extras),
                    )
                },
            )
            .into_any_element()
    }

    fn render_share_button(
        &self,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let current = self
            .current()
            .filter(|e| !e.paper.file_path.is_empty())
            .map(|e| e.paper.id.clone());
        let item = |id: &'static str, name: IconName, label: &'static str| {
            menu_item(id, name, label, t).h(px(28.))
        };
        let menu = presence(
            "share-menu",
            self.share_menu_open.then_some(()),
            window,
            cx,
        )
        .map(|p| {
            let menu = popover(t)
                .w(px(216.))
                .p(px(4.))
                .flex()
                .flex_col()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.share_menu_open = false;
                    cx.notify();
                }))
                .when_some(current, |el, id| {
                    let one = id.clone();
                    el.child(item("share-pdf", IconName::Share, "Export…").on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.open_share(ShareScope::Paper(one.clone()), window, cx);
                        }),
                    ))
                    .child(
                        item("share-selected", IconName::FileText, "Export selected…")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_share(ShareScope::Selected(vec![id.clone()]), window, cx);
                            })),
                    )
                })
                .child(
                    item("share-project-menu", IconName::Folder, "Share project…").on_click(
                        cx.listener(|this, _, window, cx| {
                            this.open_share(ShareScope::Project, window, cx);
                        }),
                    ),
                )
                .child(
                    item("share-csv", IconName::Download, "Export CSV").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.share_menu_open = false;
                            this.export_csv(cx);
                        },
                    )),
                );
            deferred(div().absolute().top(px(32.)).right_0().child(p.apply(menu))).with_priority(1)
        });
        div()
            .relative()
            .flex_shrink_0()
            .child(
                command_icon_button_as(
                    "share",
                    IconName::Share,
                    "Export",
                    Command::SharePaper,
                    t,
                )
                .capture_any_mouse_down(cx.listener(|this, _, _, _| {
                    this.menu_was_open = this.share_menu_open;
                }))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.share_menu_open = !this.menu_was_open;
                    cx.notify();
                })),
            )
            .children(menu)
    }

    fn render_ocr_strip(&self, t: Palette, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let entry = self.current()?;
        if !entry.pdf.needs_ocr() {
            return None;
        }
        let strip = div()
            .mx(px(STAGE_PAD))
            .mb(px(8.))
            .pl(px(12.))
            .pr(px(6.))
            .min_h(px(40.))
            .py(px(6.))
            .flex_shrink_0()
            .rounded(px(11.))
            .bg(t.amber_soft)
            .flex()
            .items_center()
            .gap(px(12.))
            .text_size(crate::ui::ui_px(12.5));
        Some(match entry.ocr {
            Some(ocr) => {
                let fraction = ocr.done as f32 / ocr.total.max(1) as f32;
                strip
                    .child(format!(
                        "Recognizing text on page {} of {}",
                        (ocr.done + 1).min(ocr.total),
                        ocr.total
                    ))
                    .child(progress_bar(fraction, t).flex_1().mr(px(6.)))
            }
            None => strip
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child("This PDF is scanned, so its text can't be searched or cited yet"),
                )
                .child(
                    button("run-ocr", "Run OCR", ButtonKind::Primary, t)
                        .tooltip(tooltip(
                            "Run local OCR to enable search, flags, and AI citations",
                        ))
                        .on_click(cx.listener(|this, _, _, cx| this.run_ocr(cx))),
                ),
        })
    }

    // --- Pages ------------------------------------------------------------------------------

    fn canvas_width(&self, layout: &PageLayout) -> f32 {
        (self.stage_w + 2.0 * STAGE_PAD).max(layout.page_w + 2.0 * STAGE_PAD)
    }

    fn render_pages(&self, t: Palette, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let layout = self.page_layout();
        let canvas_w = self.canvas_width(&layout);
        let left = (canvas_w - layout.page_w) / 2.0;
        let canvas_h = layout
            .pages
            .last()
            .map_or(0.0, |p| p.top + p.height + PAGE_PAD_BOTTOM);
        let (top, bottom) = self.viewport_y();
        let near = layout.near(top, bottom);

        let pages = layout.pages.iter().enumerate().map(|(idx, page)| {
            let sheet = sheet(left, page.top, layout.page_w, page.height, t);
            if near.contains(&idx) {
                self.fill_page(sheet, idx, page, layout.page_w, t)
            } else {
                sheet
            }
        });

        div()
            .id("pdf-viewport")
            .size_full()
            .overflow_scroll()
            .track_scroll(&self.pdf_scroll)
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.end_drag(cx)),
            )
            .child(
                div()
                    .id("pdf-canvas")
                    .relative()
                    .flex_shrink_0()
                    .w(px(canvas_w))
                    .h(px(canvas_h))
                    .when(self.over_text, |el| el.cursor(CursorStyle::IBeam))
                    // On the canvas and not the viewport, so it runs before the viewport scrolls.
                    .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                        // The reader's own scrolling wins over a jump still under way.
                        this.scrolling = None;
                        if ev.modifiers.secondary(cx) {
                            let dy = f32::from(ev.delta.pixel_delta(px(20.)).y);
                            this.zoom_smoothly((dy * 0.004).clamp(-0.2, 0.2), cx);
                            cx.stop_propagation();
                        }
                    }))
                    .on_pinch(cx.listener(|this, ev: &PinchEvent, _, cx| {
                        this.zoom_smoothly(ev.delta, cx);
                    }))
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::on_page_press))
                    .on_mouse_move(cx.listener(Self::on_page_move))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseUpEvent, _, cx| this.end_drag(cx)),
                    )
                    .children(pages)
                    .children(self.render_selection_pill(&layout, left, t, window, cx)),
            )
            .into_any_element()
    }

    /// What is highlighted on a page of the open paper, bottom layer first.
    pub fn page_marks(&self, idx: usize, t: Palette) -> Vec<(NormRect, Hsla)> {
        let Some(entry) = self.current() else {
            return Vec::new();
        };
        let number = idx as u32 + 1;
        let mut marks = Vec::new();
        let mut mark = |rects: &mut dyn Iterator<Item = &NormRect>, color: Hsla| {
            marks.extend(joined(rects.copied()).into_iter().map(|r| (r, color)));
        };

        if self.flags_visible {
            for (polarity, color) in [
                (FlagPolarity::Positive, t.green_hl),
                (FlagPolarity::Neutral, t.blue_hl),
                (FlagPolarity::Negative, t.red_hl),
            ] {
                let hits = entry.flag_hits.iter();
                mark(
                    &mut hits
                        .filter(|h| h.page == number && h.polarity == polarity)
                        .flat_map(|h| &h.rects),
                    color,
                );
            }
        }
        let blinded = self.ai_hidden_for(&entry.paper.id);
        let active = self.active_highlight.as_ref().filter(|a| {
            a.page == number
                && (!blinded || !matches!(a.source, crate::app::HighlightSource::Citation(_)))
        });
        if !blinded {
            mark(
                &mut entry
                    .citations()
                    .filter(|c| c.page == number && active.is_none_or(|a| a.rects != c.rects))
                    .flat_map(|c| &c.rects),
                t.citation_hl,
            );
        }
        if let Some(active) = active {
            mark(&mut active.rects.iter(), t.amber_hl);
        }
        if let Some(find) = &self.find {
            for (i, hit) in find
                .hits
                .iter()
                .enumerate()
                .filter(|(_, h)| h.page == number)
            {
                let color = if i == find.active {
                    t.search_active_hl
                } else {
                    t.search_hl
                };
                mark(&mut hit.rects.iter(), color);
            }
        }
        if let Some((_, selection)) = self.text_sel.as_ref().filter(|(page, _)| *page == idx) {
            mark(&mut selection.rects.iter(), t.selection_hl);
        }
        marks
    }

    fn fill_page(
        &self,
        sheet: gpui::Div,
        idx: usize,
        page: &PageBox,
        page_w: f32,
        t: Palette,
    ) -> gpui::Div {
        let Some(entry) = self.current() else {
            return sheet;
        };
        let number = idx as u32 + 1;
        let key = PageKey {
            paper_id: entry.paper.id.clone(),
            page_idx: idx,
            zoom_pct: self.drawn_zoom_pct,
        };
        let mut marks: Vec<AnyElement> = self
            .page_marks(idx, t)
            .iter()
            .map(|(r, color)| highlight(r, *color, page_w, page.height).into_any_element())
            .collect();
        let blinded = self.ai_hidden_for(&entry.paper.id);
        let active = self.active_highlight.as_ref().filter(|a| {
            a.page == number
                && (!blinded || !matches!(a.source, crate::app::HighlightSource::Citation(_)))
        });
        // A jump to or click on evidence expands and pops the highlight so the eye tracks to it.
        let pulses: Vec<AnyElement> = active
            .filter(|_| self.pulse > 0 && !self.settings.disable_animations)
            .map(|a| joined(a.rects.iter().copied()))
            .unwrap_or_default()
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let base_x = r.x * page_w - 1.5;
                let base_y = r.y * page.height - 1.0;
                let base_w = r.w * page_w + 3.0;
                let base_h = r.h * page.height + 2.0;
                div()
                    .absolute()
                    .bg(t.amber_hl)
                    .with_animation(
                        ("pulse", self.pulse * 64 + i as u64),
                        Animation::new(Duration::from_millis(620)),
                        move |el, done| {
                            let rise = 1.0 - (1.0 - (done / 0.30).clamp(0.0, 1.0)).powi(3);
                            let settle = (1.0 - ((done - 0.30) / 0.70).clamp(0.0, 1.0)).powf(1.35);
                            let pop = rise * settle;
                            let dx = 6.0 * pop;
                            let dy = 4.5 * pop;
                            el.left(px(base_x - dx))
                                .top(px(base_y - dy))
                                .w(px(base_w + 2.0 * dx))
                                .h(px(base_h + 2.0 * dy))
                                .rounded(px(2.5 + 2.5 * pop))
                                .opacity((0.92 * settle).clamp(0.0, 1.0))
                        },
                    )
                    .into_any_element()
            })
            .collect();
        // The page image is ink on a clear background, so it goes over the marks.
        marks.extend(pulses);
        sheet
            .children(marks)
            .when_some(self.pages.get(&key), |el, image| {
                el.child(page_image(image, page_w, page.height))
            })
    }

    fn render_selection_pill(
        &self,
        layout: &PageLayout,
        left: f32,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        const PILL_W: f32 = 148.0;
        const PILL_H: f32 = 36.0;
        let paper_key = self
            .current()
            .map(|e| SharedString::from(format!("selection-pill-{}", e.paper.id)))
            .unwrap_or_else(|| SharedString::from("selection-pill-none"));
        let pos = self
            .text_sel
            .as_ref()
            .filter(|_| self.drag.is_none())
            .and_then(|(page, selection)| {
                let (first, last) = (selection.rects.first()?, selection.rects.last()?);
                let above = layout.y_of(*page, first.y) - PILL_H - 8.0;
                let (view_top, _) = self.viewport_y();
                // Under the header's fade the pill would be washed out, so it goes below the selection.
                let y = if above > view_top + FADE_H {
                    above
                } else {
                    layout.y_of(*page, last.bottom()) + 8.0
                };
                let x = ((first.x + first.w / 2.0) * layout.page_w - PILL_W / 2.0)
                    .clamp(0.0, (layout.page_w - PILL_W).max(0.0));
                Some((x, y))
            });
        let p = presence(paper_key, pos, window, cx)?;
        let (x, y) = p.value;
        let pill = popover(t)
            .absolute()
            .left(px(left + x))
            .top(px(y))
            .w(px(PILL_W))
            .h(px(PILL_H))
            .cursor_default()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .flex()
            .items_center()
            .justify_center()
            .gap(px(2.))
            .child(
                button("selection-copy", "Copy", ButtonKind::Quiet, t)
                    .text_color(t.text)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.copy_selection(cx);
                    })),
            )
            .child(
                button("selection-ask", "Ask Locus", ButtonKind::Quiet, t)
                    .text_color(t.text)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.ask_about_selection(window, cx);
                    })),
            );
        Some(p.apply(pill))
    }

    // --- Mouse ------------------------------------------------------------------------------

    /// A window position in the coordinates `PageLayout` uses.
    fn to_page_space(&self, at: Point<Pixels>, layout: &PageLayout) -> (f32, f32) {
        let origin = self.pdf_scroll.bounds().origin;
        let offset = self.pdf_scroll.offset();
        let left = (self.canvas_width(layout) - layout.page_w) / 2.0;
        (
            f32::from(at.x - origin.x - offset.x) - left,
            f32::from(at.y - origin.y - offset.y),
        )
    }

    fn page_point(&self, at: Point<Pixels>) -> Option<(usize, NormPoint)> {
        let layout = self.page_layout();
        let (x, y) = self.to_page_space(at, &layout);
        layout.locate(x, y)
    }

    fn on_page_press(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window, cx);
        self.project_menu_open = false;
        self.text_sel = None;
        if let Some((page, at)) = self.page_point(ev.position) {
            let text = self
                .current()
                .and_then(|e| e.pdf.text())
                .and_then(|text| text.pages.get(page));
            match ev.click_count {
                0 | 1 => {
                    self.drag = Some(TextDrag {
                        page,
                        from: at,
                        to: at,
                    });
                }
                2 => {
                    self.text_sel = text
                        .and_then(|text| text.select_word_at(at))
                        .map(|s| (page, s));
                }
                _ => {
                    self.text_sel = text
                        .and_then(|text| text.select_line_at(at))
                        .map(|s| (page, s));
                }
            }
        }
        cx.notify();
    }

    fn on_page_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.drag.is_some() && ev.pressed_button != Some(MouseButton::Left) {
            self.end_drag(cx);
        }
        let Some(mut drag) = self.drag else {
            let over_text = self.page_point(ev.position).is_some_and(|(page, at)| {
                self.current()
                    .and_then(|e| e.pdf.text())
                    .and_then(|text| text.pages.get(page))
                    .is_some_and(|text| text.has_text_at(at))
            });
            if over_text != self.over_text {
                self.over_text = over_text;
                cx.notify();
            }
            return;
        };
        let layout = self.page_layout();
        let (x, y) = self.to_page_space(ev.position, &layout);
        if let Some(to) = layout.locate_on(drag.page, x, y) {
            drag.to = to;
            self.drag = Some(drag);
            self.text_sel = self.dragged_text(drag);
            cx.notify();
        }
    }

    fn dragged_text(&self, drag: TextDrag) -> Option<(usize, locus_pdf::Selection)> {
        if !drag.moved() {
            return None;
        }
        let text = self.current()?.pdf.text()?.pages.get(drag.page)?;
        Some((drag.page, text.select(drag.from, drag.to)?))
    }

    /// Finish a drag. A press that never moved is a click on whatever is highlighted there.
    fn end_drag(&mut self, cx: &mut Context<Self>) {
        if let Some(drag) = self.drag.take() {
            if !drag.moved() {
                self.focus_highlight_at(drag.page, drag.from, cx);
            }
            cx.notify();
        }
    }
}

impl TextDrag {
    fn moved(&self) -> bool {
        (self.from.x - self.to.x).abs() > DRAG_SLACK || (self.from.y - self.to.y).abs() > DRAG_SLACK
    }
}

/// What sits below the header. Scrolled pages dissolve into the window at its top edge,
/// under a fade that takes no pointer events.
fn under_header(body: impl IntoElement, t: Palette) -> Div {
    div()
        .relative()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .child(body)
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(FADE_H))
                .bg(linear_gradient(
                    180.,
                    linear_color_stop(t.window_solid, 0.0),
                    linear_color_stop(t.window_solid.opacity(0.0), 1.0),
                )),
        )
}

/// One paper's side of the header's title slot, `at` slot widths from its place.
fn title_layer(
    at: f32,
    info: Option<HeaderInfo>,
    back: Option<AnyElement>,
    compact: bool,
    t: Palette,
) -> Div {
    let layer = div()
        .absolute()
        .top_0()
        .bottom_0()
        .w_full()
        .left(relative(at))
        // Keeps the two sides apart as one follows the other across.
        .pr(px(12.))
        .flex()
        .items_center();
    let Some(HeaderInfo { title, pages }) = info else {
        return layer;
    };
    layer
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(crate::ui::ui_px(13.))
                .font_weight(FontWeight::MEDIUM)
                .child(title),
        )
        .children(back)
        .child(div().flex_1())
        .when_some(pages.filter(|_| !compact), |el, (shown, count)| {
            el.child(
                div()
                    .flex_shrink_0()
                    .pl(px(8.))
                    .text_size(crate::ui::ui_px(12.))
                    .text_color(t.text_secondary)
                    .child(format!("Page {shown} of {count}")),
            )
        })
}

/// The way back from a citation jump. `page` counts from 0.
fn back_pill(page: usize, t: Palette) -> Div {
    div()
        .h(px(24.))
        .pl(px(7.))
        .pr(px(9.))
        .flex_shrink_0()
        .rounded_full()
        .bg(t.selected_fill)
        .flex()
        .items_center()
        .gap(px(5.))
        .text_size(crate::ui::ui_px(11.5))
        .child(icon(IconName::ArrowLeft, 12., t.text_secondary))
        .child(format!("Back to p. {}", page + 1))
}

/// Holds the pill, clipping it while its room opens.
fn back_slot(pill: impl IntoElement) -> Div {
    div()
        .relative()
        .flex_shrink_0()
        .overflow_hidden()
        .flex()
        .child(pill)
}

/// The white paper behind a page's marks and ink.
fn sheet(left: f32, top: f32, width: f32, height: f32, t: Palette) -> Div {
    div()
        .absolute()
        .left(px(left))
        .top(px(top))
        .w(px(width))
        .h(px(height))
        .bg(rgb(0xffffff))
        .rounded(px(6.))
        .shadow(vec![t.page_shadow()])
        .overflow_hidden()
}

fn page_image(image: std::sync::Arc<RenderImage>, width: f32, height: f32) -> impl IntoElement {
    img(image).absolute().inset_0().w(px(width)).h(px(height))
}

fn centered(content: impl IntoElement) -> AnyElement {
    div()
        .size_full()
        .pb(px(60.))
        .flex()
        .items_center()
        .justify_center()
        .child(content)
        .into_any_element()
}

/// Merges boxes from different marks that overlap on one line, such as the flag terms
/// "randomized" and "randomized trial". Marks are translucent, so an overlap would look like a
/// second, stronger mark.
fn joined(rects: impl Iterator<Item = NormRect>) -> Vec<NormRect> {
    let mut lines: Vec<NormRect> = Vec::new();
    for mut r in rects {
        while let Some(i) = lines.iter().position(|l| {
            let same_line = (l.center_y() - r.center_y()).abs() <= l.h.max(r.h) * 0.6;
            same_line && l.x <= r.right() && r.x <= l.right()
        }) {
            let l = lines.swap_remove(i);
            let (x, y) = (l.x.min(r.x), l.y.min(r.y));
            r = NormRect {
                x,
                y,
                w: l.right().max(r.right()) - x,
                h: l.bottom().max(r.bottom()) - y,
            };
        }
        lines.push(r);
    }
    lines
}

fn highlight(r: &NormRect, color: Hsla, page_w: f32, page_h: f32) -> Div {
    div()
        .absolute()
        .left(px(r.x * page_w - 1.5))
        .top(px(r.y * page_h - 1.0))
        .w(px(r.w * page_w + 3.0))
        .h(px(r.h * page_h + 2.0))
        .rounded(px(2.5))
        .bg(color)
}

pub fn progress_bar(fraction: f32, t: Palette) -> gpui::Div {
    div().h(px(4.)).rounded_full().bg(t.switch_off_bg).child(
        div()
            .h_full()
            .w(gpui::relative(fraction.clamp(0.0, 1.0)))
            .rounded_full()
            .bg(t.switch_on_bg),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32) -> NormRect {
        NormRect { x, y, w, h: 0.02 }
    }

    #[test]
    fn overlapping_marks_on_one_line_become_one() {
        let boxes = [
            rect(0.1, 0.1, 0.2),
            rect(0.5, 0.1, 0.1),
            rect(0.25, 0.102, 0.3),
        ];
        let lines = joined(boxes.into_iter());
        assert_eq!(lines.len(), 1);
        assert!((lines[0].x - 0.1).abs() < 1e-5 && (lines[0].right() - 0.6).abs() < 1e-5);
    }

    #[test]
    fn separate_words_and_lines_stay_apart() {
        let boxes = [
            rect(0.1, 0.1, 0.1),
            rect(0.3, 0.1, 0.1),
            rect(0.1, 0.13, 0.1),
        ];
        assert_eq!(joined(boxes.into_iter()).len(), 3);
    }
}
