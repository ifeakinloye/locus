//! Exporting PDFs, CSV decisions & evidence, citations (RIS / BibTeX), PRISMA summary, or a project bundle.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, ElementId, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, PathPromptOptions, SharedString, StatefulInteractiveElement, Styled, Window,
    ClipboardItem, div, px,
};
use gpui_kit_assets::IconName;
use locus_core::{
    ChatMessage, Criterion, ExportPaperFilter, FlagPolarity, PrismaSummary,
    compute_prisma_summary, export_project_bibtex, export_project_ris,
};
use locus_pdf::{HighlightOverlay, PdfDocument};

use super::ActiveModal;
use crate::app::LocusApp;
use crate::export::{covidence_note, decisions_csv, evidence_csv};
use crate::theme::Palette;
use crate::ui::{ButtonKind, button, icon, segment, segments, tooltip};
use crate::workspace::PaperEntry;

const HIGHLIGHT_EXPORT_SCALE: f32 = 1.5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShareScope {
    Paper(String),
    Selected(Vec<String>),
    Project,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum ProjectShareMode {
    Csv,
    Citations,
    Prisma,
    #[default]
    Folder,
    Pdfs,
}

pub struct ShareModalState {
    pub scope: ShareScope,
    pub project_mode: ProjectShareMode,
    pub export_filter: ExportPaperFilter,
    pub prisma_copied: bool,
    pub include_highlights: bool,
    formatted: bool,
    pub include_notes: bool,
    selected_ids: Vec<String>,
    active_paper_id: Option<String>,
}

struct SharedPdf {
    pdf: PathBuf,
    stem: String,
    highlights: Vec<(u32, Vec<HighlightOverlay>)>,
}

struct ProjectBundle {
    folder_name: String,
    decisions_csv: String,
    evidence_csv: String,
    protocol: String,
    criteria_json: String,
    pdfs: Vec<(PathBuf, String)>,
    notes: Vec<(String, String)>,
    chats: Vec<(String, String)>,
}

impl LocusApp {
    pub fn open_share(&mut self, scope: ShareScope, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_note(cx);
        self.share_menu_open = false;
        self.dismiss_rail_menus();
        self.focus_handle.focus(window, cx);

        let current_id = self.current().map(|e| e.paper.id.clone());
        let (active_paper_id, selected_ids) = match &scope {
            ShareScope::Paper(id) => (Some(id.clone()), vec![id.clone()]),
            ShareScope::Selected(ids) => (ids.first().cloned().or(current_id), ids.clone()),
            ShareScope::Project => (current_id.clone(), current_id.into_iter().collect()),
        };

        self.modal = ActiveModal::Share(ShareModalState {
            scope,
            project_mode: ProjectShareMode::Folder,
            export_filter: ExportPaperFilter::IncludedOnly,
            prisma_copied: false,
            include_highlights: false,
            formatted: true,
            include_notes: false,
            selected_ids,
            active_paper_id,
        });
        cx.notify();
    }

    fn set_share_mode(&mut self, mode: u8, cx: &mut Context<Self>) {
        let current_id = self.current().map(|e| e.paper.id.clone());
        let ActiveModal::Share(state) = &mut self.modal else {
            return;
        };
        state.scope = match mode {
            0 => {
                let id = state
                    .active_paper_id
                    .clone()
                    .or(current_id)
                    .unwrap_or_default();
                ShareScope::Paper(id)
            }
            1 => ShareScope::Selected(state.selected_ids.clone()),
            _ => ShareScope::Project,
        };
        cx.notify();
    }

    fn collect_shared_pdfs(&self, state: &ShareModalState) -> Vec<SharedPdf> {
        let Some(ws) = &self.workspace else {
            return Vec::new();
        };
        let ids: Vec<&str> = match &state.scope {
            ShareScope::Paper(id) => vec![id.as_str()],
            ShareScope::Selected(ids) => ids.iter().map(String::as_str).collect(),
            ShareScope::Project => state.selected_ids.iter().map(String::as_str).collect(),
        };
        ws.papers
            .iter()
            .filter(|e| ids.contains(&e.paper.id.as_str()) && !e.paper.file_path.is_empty())
            .map(|e| {
                let pdf = PathBuf::from(&e.paper.file_path);
                let stem = export_stem(&e.paper, state.formatted);
                let highlights = if state.include_highlights {
                    collect_page_highlights(e)
                } else {
                    Vec::new()
                };
                SharedPdf {
                    pdf,
                    stem,
                    highlights,
                }
            })
            .collect()
    }

    fn build_project_bundle(
        &self,
        include_notes: bool,
        formatted: bool,
    ) -> locus_core::Result<Option<ProjectBundle>> {
        let Some(ws) = &self.workspace else {
            return Ok(None);
        };
        let decisions = decisions_csv(ws, include_notes)?;
        let evidence = evidence_csv(ws)?;
        let criteria_json = criteria_to_json(&ws.criteria);
        let pdfs = ws
            .papers
            .iter()
            .filter(|e| !e.paper.file_path.is_empty())
            .map(|e| {
                let path = PathBuf::from(&e.paper.file_path);
                let stem = export_stem(&e.paper, formatted);
                (path, stem)
            })
            .collect();

        let mut notes = Vec::new();
        let mut chats = Vec::new();
        if include_notes {
            for entry in &ws.papers {
                let stem = export_stem(&entry.paper, formatted);
                if entry
                    .paper
                    .user_note
                    .as_deref()
                    .is_some_and(|n| !n.trim().is_empty())
                    || !entry.assessments.is_empty()
                {
                    notes.push((stem.clone(), covidence_note(ws, entry)));
                }
                let messages = self
                    .store
                    .list_chat_messages(&entry.paper.id)
                    .unwrap_or_default();
                if !messages.is_empty() {
                    chats.push((stem, format_chat_transcript(&entry.paper.title, &messages)));
                }
            }
        }

        let folder_name = format!("{} export", safe_file_stem(&ws.project.name));
        Ok(Some(ProjectBundle {
            folder_name,
            decisions_csv: decisions,
            evidence_csv: evidence,
            protocol: ws.project.protocol_text.clone(),
            criteria_json,
            pdfs,
            notes,
            chats,
        }))
    }

    pub fn render_share_modal(
        &self,
        state: &ShareModalState,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let body = match &state.scope {
            ShareScope::Paper(_) => self.render_share_paper(state, t, cx),
            ShareScope::Selected(_) => div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.text)
                                .child("Export PDFs"),
                        )
                        .child(
                            button("export-switch-project", "All exports", ButtonKind::Quiet, t)
                                .h(px(24.))
                                .px(px(8.))
                                .text_size(crate::ui::ui_px(12.))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.set_share_mode(2, cx);
                                })),
                        ),
                )
                .child(self.render_formatted_names_checkbox(state.formatted, t, cx))
                .child(self.render_share_selected(state, t, cx))
                .into_any_element(),
            ShareScope::Project => self.render_share_project(state, t, cx),
        };

        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .text_size(crate::ui::ui_px(12.5))
            .child(body)
            .into_any_element()
    }

    fn render_include_notes_checkbox(
        &self,
        checked: bool,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        checkbox_row(
            "export-include-notes",
            "Include reviewer notes",
            Some("Applies to CSV, RIS, BibTeX, and project bundle exports.".into()),
            checked,
            t,
            cx.listener(|this, _, _, cx| {
                if let ActiveModal::Share(state) = &mut this.modal {
                    state.include_notes = !state.include_notes;
                    cx.notify();
                }
            }),
        )
    }

    fn render_formatted_names_checkbox(
        &self,
        checked: bool,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        checkbox_row(
            "formatted-names",
            "Use formatted PDF names",
            Some(
                if checked {
                    "Author – Title – Journal – Date"
                } else {
                    "Original filenames"
                }
                .into(),
            ),
            checked,
            t,
            cx.listener(|this, _, _, cx| {
                if let ActiveModal::Share(state) = &mut this.modal {
                    state.formatted = !state.formatted;
                    cx.notify();
                }
            }),
        )
    }

    fn target_paper_entry<'a>(&'a self, state: &ShareModalState) -> Option<&'a PaperEntry> {
        let ws = self.workspace.as_ref()?;
        match &state.scope {
            ShareScope::Paper(id) if !id.is_empty() => ws.paper(id).or_else(|| ws.current()),
            _ => state
                .active_paper_id
                .as_deref()
                .and_then(|id| ws.paper(id))
                .or_else(|| ws.current()),
        }
    }

    fn render_share_paper(
        &self,
        state: &ShareModalState,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(entry) = self.target_paper_entry(state) else {
            return div()
                .text_color(t.text_secondary)
                .child("No paper selected.")
                .into_any_element();
        };
        let paper_id = entry.paper.id.clone();
        let has_pdf = !entry.paper.file_path.is_empty();
        let highlight_pages = collect_page_highlights(entry).len();
        let copy_label = if self.note_copied {
            "Copied"
        } else {
            "Copy Covidence note"
        };

        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.text)
                            .child("Export PDF"),
                    )
                    .child(
                        button("export-switch-project", "All exports", ButtonKind::Quiet, t)
                            .h(px(24.))
                            .px(px(8.))
                            .text_size(crate::ui::ui_px(12.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_share_mode(2, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .p(px(10.))
                    .rounded(px(10.))
                    .bg(t.hover_fill)
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.text)
                            .child(entry.display_title().to_string()),
                    )
                    .when_some(entry.paper.authors_year.clone(), |el, cite| {
                        el.child(
                            div()
                                .text_size(crate::ui::ui_px(12.))
                                .text_color(t.text_secondary)
                                .child(cite),
                        )
                    })
                    .when(!has_pdf, |el| {
                        el.child(
                            div()
                                .text_size(crate::ui::ui_px(12.))
                                .text_color(t.red)
                                .child("No PDF file linked"),
                        )
                    }),
            )
            .when(has_pdf, |el| {
                el.child(self.render_formatted_names_checkbox(state.formatted, t, cx))
                    .child(checkbox_row(
                        "share-paper-highlights",
                        "Include highlights",
                        (highlight_pages > 0).then(|| {
                            let pages = if highlight_pages == 1 {
                                "page"
                            } else {
                                "pages"
                            };
                            format!("Saves {highlight_pages} highlighted {pages} as PNG")
                        }),
                        state.include_highlights,
                        t,
                        cx.listener(|this, _, _, cx| {
                            if let ActiveModal::Share(state) = &mut this.modal {
                                state.include_highlights = !state.include_highlights;
                                cx.notify();
                            }
                        }),
                    ))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        button("share-copy-note", copy_label, ButtonKind::Secondary, t).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.copy_covidence_note_of(&paper_id, cx);
                            }),
                        ),
                    )
                    .child(
                        button("share-save", "Export PDF…", ButtonKind::Primary, t)
                            .when(!has_pdf, |b| b.opacity(0.45))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.save_shared_selection(window, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_share_selected(
        &self,
        state: &ShareModalState,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(ws) = &self.workspace else {
            return div().into_any_element();
        };
        let available: Vec<&PaperEntry> = ws
            .papers
            .iter()
            .filter(|e| !e.paper.file_path.is_empty())
            .collect();
        let selected_count = available
            .iter()
            .filter(|e| state.selected_ids.contains(&e.paper.id))
            .count();
        let all_ids: Vec<String> = available.iter().map(|e| e.paper.id.clone()).collect();
        let export_label = match selected_count {
            1 => "Export 1 PDF…".to_string(),
            n => format!("Export {n} PDFs…"),
        };

        let checklist = available.iter().map(|entry| {
            let id = entry.paper.id.clone();
            let checked = state.selected_ids.contains(&id);
            let row_id = ElementId::Name(SharedString::from(format!("share-pick-{id}")));
            div()
                .id(row_id)
                .px(px(8.))
                .py(px(6.))
                .rounded(px(8.))
                .flex()
                .items_center()
                .gap(px(8.))
                .cursor_pointer()
                .hover(move |s| s.bg(t.selected_fill))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let ActiveModal::Share(state) = &mut this.modal {
                        if let Some(pos) = state.selected_ids.iter().position(|x| x == &id) {
                            state.selected_ids.remove(pos);
                        } else {
                            state.selected_ids.push(id.clone());
                        }
                        if matches!(state.scope, ShareScope::Selected(_)) {
                            state.scope = ShareScope::Selected(state.selected_ids.clone());
                        }
                        cx.notify();
                    }
                }))
                .child(checkbox_box(checked, t))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(crate::ui::ui_px(12.5))
                        .text_color(t.text)
                        .child(entry.display_title().to_string()),
                )
        });

        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(crate::ui::ui_px(12.))
                            .text_color(t.text_secondary)
                            .child(format!("{selected_count} selected")),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(4.))
                            .child(
                                button("share-select-all", "Select all", ButtonKind::Quiet, t)
                                    .h(px(24.))
                                    .px(px(8.))
                                    .text_size(crate::ui::ui_px(12.))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let ActiveModal::Share(state) = &mut this.modal {
                                            state.selected_ids = all_ids.clone();
                                            if matches!(state.scope, ShareScope::Selected(_)) {
                                                state.scope =
                                                    ShareScope::Selected(state.selected_ids.clone());
                                            }
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(
                                button("share-select-clear", "Clear", ButtonKind::Quiet, t)
                                    .h(px(24.))
                                    .px(px(8.))
                                    .text_size(crate::ui::ui_px(12.))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let ActiveModal::Share(state) = &mut this.modal {
                                            state.selected_ids.clear();
                                            if matches!(state.scope, ShareScope::Selected(_)) {
                                                state.scope = ShareScope::Selected(Vec::new());
                                            }
                                            cx.notify();
                                        }
                                    })),
                            ),
                    ),
            )
            .child(if available.is_empty() {
                div()
                    .p(px(10.))
                    .rounded(px(10.))
                    .bg(t.hover_fill)
                    .text_color(t.text_secondary)
                    .child("No linked PDFs in this project.")
                    .into_any_element()
            } else {
                div()
                    .id("share-pdf-checklist")
                    .max_h(px(190.))
                    .overflow_y_scroll()
                    .p(px(4.))
                    .rounded(px(10.))
                    .bg(t.hover_fill)
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .children(checklist)
                    .into_any_element()
            })
            .child(checkbox_row(
                "share-selected-highlights",
                "Include highlights",
                Some("Saves highlighted pages as PNG beside each PDF".to_string()),
                state.include_highlights,
                t,
                cx.listener(|this, _, _, cx| {
                    if let ActiveModal::Share(state) = &mut this.modal {
                        state.include_highlights = !state.include_highlights;
                        cx.notify();
                    }
                }),
            ))
            .child(
                div().flex().justify_end().child(
                    button("share-save", export_label, ButtonKind::Primary, t)
                        .when(selected_count == 0, |b| b.opacity(0.45))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.save_shared_selection(window, cx);
                        })),
                ),
            )
            .into_any_element()
    }

    fn render_share_project(
        &self,
        state: &ShareModalState,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(ws) = &self.workspace else {
            return div().into_any_element();
        };
        let mode_bar = segments(t).w_full().children(
            [
                ("export-mode-csv", "CSV", ProjectShareMode::Csv),
                ("export-mode-citations", "Citations", ProjectShareMode::Citations),
                ("export-mode-prisma", "PRISMA", ProjectShareMode::Prisma),
                ("export-mode-bundle", "Bundle", ProjectShareMode::Folder),
                ("export-mode-pdfs", "PDFs", ProjectShareMode::Pdfs),
            ]
            .map(|(id, label, target)| {
                segment(id, label, state.project_mode == target, t)
                    .flex_1()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let ActiveModal::Share(state) = &mut this.modal {
                            state.project_mode = target;
                            state.prisma_copied = false;
                            cx.notify();
                        }
                    }))
            }),
        );

        let inner = match state.project_mode {
            ProjectShareMode::Csv => self.render_export_csv(state, t, cx),
            ProjectShareMode::Folder => {
                let paper_count = ws.papers.len();
                let linked_count = ws
                    .papers
                    .iter()
                    .filter(|e| !e.paper.file_path.is_empty())
                    .count();
                let papers_word = if paper_count == 1 { "paper" } else { "papers" };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(
                        div()
                            .p(px(10.))
                            .rounded(px(10.))
                            .bg(t.hover_fill)
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(t.text)
                                    .child(ws.project.name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(crate::ui::ui_px(12.))
                                    .text_color(t.text_secondary)
                                    .child(format!(
                                        "{paper_count} {papers_word}, {linked_count} linked PDFs"
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(crate::ui::ui_px(12.))
                                    .text_color(t.text_secondary)
                                    .child("Includes decisions.csv, evidence.csv, protocol, criteria, and PDFs."),
                            ),
                    )
                    .child(self.render_formatted_names_checkbox(state.formatted, t, cx))
                    .child(self.render_include_notes_checkbox(state.include_notes, t, cx))
                    .child(div().flex().justify_end().child(
                        button("share-save", "Export bundle…", ButtonKind::Primary, t).on_click(
                            cx.listener(|this, _, window, cx| this.save_shared_project(window, cx)),
                        ),
                    ))
                    .into_any_element()
            }
            ProjectShareMode::Citations => self.render_share_citations(state, t, cx),
            ProjectShareMode::Prisma => self.render_share_prisma(state, t, cx),
            ProjectShareMode::Pdfs => div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(self.render_formatted_names_checkbox(state.formatted, t, cx))
                .child(self.render_share_selected(state, t, cx))
                .into_any_element(),
        };

        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(mode_bar)
            .child(inner)
            .into_any_element()
    }

    fn render_export_csv(
        &self,
        state: &ShareModalState,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(ws) = &self.workspace else {
            return div().into_any_element();
        };
        let paper_count = ws.papers.len();
        let papers_word = if paper_count == 1 { "paper" } else { "papers" };
        let empty = paper_count == 0;
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .p(px(10.))
                    .rounded(px(10.))
                    .bg(t.hover_fill)
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.text)
                            .child(format!("{paper_count} {papers_word}")),
                    )
                    .child(
                        div()
                            .text_size(crate::ui::ui_px(12.))
                            .text_color(t.text_secondary)
                            .child("Decisions includes human verdicts and AI summaries. Evidence includes one row per quote and assessment."),
                    ),
            )
            .child(self.render_include_notes_checkbox(state.include_notes, t, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        button("export-evidence-csv", "Export evidence.csv…", ButtonKind::Secondary, t)
                            .when(empty, |b| b.opacity(0.45))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !empty {
                                    this.export_csv_file(CsvExportKind::Evidence, cx);
                                }
                            })),
                    )
                    .child(
                        button("export-decisions-csv", "Export decisions.csv…", ButtonKind::Primary, t)
                            .when(empty, |b| b.opacity(0.45))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !empty {
                                    this.export_csv_file(CsvExportKind::Decisions, cx);
                                }
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_share_citations(
        &self,
        state: &ShareModalState,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(ws) = &self.workspace else {
            return div().into_any_element();
        };
        let total = ws.papers.len();
        let included = ws
            .papers
            .iter()
            .filter(|e| e.paper.user_decision == Some(locus_core::Decision::Include))
            .count();
        let selected_count = match state.export_filter {
            ExportPaperFilter::IncludedOnly => included,
            ExportPaperFilter::All => total,
        };
        let papers_word = if selected_count == 1 { "paper" } else { "papers" };
        let included_only = state.export_filter == ExportPaperFilter::IncludedOnly;
        let empty = selected_count == 0;
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .p(px(10.))
                    .rounded(px(10.))
                    .bg(t.hover_fill)
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(crate::ui::ui_px(12.))
                            .text_color(t.text_secondary)
                            .child("For Zotero, EndNote, Rayyan, or LaTeX."),
                    )
                    .child(
                        div()
                            .text_size(crate::ui::ui_px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.text)
                            .child(format!("{selected_count} {papers_word}")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(checkbox_row(
                        "cite-included-only",
                        "Included papers only",
                        Some(format!("Export only the {included} included papers instead of all {total}.")),
                        included_only,
                        t,
                        cx.listener(|this, _, _, cx| {
                            if let ActiveModal::Share(state) = &mut this.modal {
                                state.export_filter = match state.export_filter {
                                    ExportPaperFilter::IncludedOnly => ExportPaperFilter::All,
                                    ExportPaperFilter::All => ExportPaperFilter::IncludedOnly,
                                };
                                cx.notify();
                            }
                        }),
                    ))
                    .child(self.render_include_notes_checkbox(state.include_notes, t, cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        button("export-bibtex", "Export BibTeX…", ButtonKind::Secondary, t)
                            .when(empty, |b| b.opacity(0.45))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !empty {
                                    this.export_citations_file(CitationFormat::Bibtex, cx);
                                }
                            })),
                    )
                    .child(
                        button("export-ris", "Export RIS…", ButtonKind::Primary, t)
                            .when(empty, |b| b.opacity(0.45))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !empty {
                                    this.export_citations_file(CitationFormat::Ris, cx);
                                }
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_share_prisma(
        &self,
        state: &ShareModalState,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(ws) = &self.workspace else {
            return div().into_any_element();
        };
        let summary = project_prisma_summary(ws);
        let row = |label: String, value: usize, muted: bool| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .py(px(4.))
                .text_size(crate::ui::ui_px(12.5))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(if muted { t.text_secondary } else { t.text })
                        .child(label),
                )
                .child(
                    div()
                        .pl(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if muted { t.text_secondary } else { t.text })
                        .child(value.to_string()),
                )
        };
        let copy_label = if state.prisma_copied {
            "Copied"
        } else {
            "Copy summary"
        };
        let mut counts_box = div()
            .p(px(12.))
            .rounded(px(10.))
            .bg(t.hover_fill)
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(row("Reports sought".into(), summary.reports_sought, false))
            .child(row(
                "Reports not retrieved".into(),
                summary.reports_not_retrieved,
                summary.reports_not_retrieved == 0,
            ))
            .child(row(
                "Reports assessed for eligibility".into(),
                summary.reports_assessed,
                false,
            ))
            .child(row("Reports excluded".into(), summary.excluded, false));

        if !summary.exclusion_reasons.is_empty() {
            for item in &summary.exclusion_reasons {
                counts_box = counts_box.child(
                    div()
                        .pl(px(12.))
                        .child(row(item.reason.clone(), item.count, true)),
                );
            }
        }

        counts_box = counts_box
            .child(div().h(px(1.)).my(px(4.)).bg(t.switch_off_bg))
            .child(row("Studies included".into(), summary.included, false))
            .when(summary.unsure > 0, |el| {
                el.child(row("Unsure".into(), summary.unsure, true))
            })
            .when(summary.pending > 0, |el| {
                el.child(row("Pending".into(), summary.pending, true))
            });

        let incomplete_warning = (summary.unsure > 0 || summary.pending > 0).then(|| {
            let mut parts = Vec::new();
            if summary.unsure > 0 {
                parts.push(format!("{} unsure", summary.unsure));
            }
            if summary.pending > 0 {
                parts.push(format!("{} pending", summary.pending));
            }
            div()
                .text_size(crate::ui::ui_px(12.))
                .text_color(t.amber)
                .child(format!("Incomplete screening: {}.", parts.join(", ")))
        });

        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(counts_box)
            .when_some(incomplete_warning, |el, warning| el.child(warning))
            .child(
                div().flex().justify_end().child(
                    button("prisma-copy", copy_label, ButtonKind::Primary, t).on_click(
                        cx.listener(|this, _, _, cx| this.copy_prisma_summary(cx)),
                    ),
                ),
            )
            .into_any_element()
    }

    fn export_csv_file(&mut self, kind: CsvExportKind, cx: &mut Context<Self>) {
        let Some(ws) = &self.workspace else {
            return;
        };
        let include_notes = match &self.modal {
            ActiveModal::Share(state) => state.include_notes,
            _ => true,
        };
        let (content, suffix, label) = match kind {
            CsvExportKind::Decisions => match decisions_csv(ws, include_notes) {
                Ok(csv) => (csv, "decisions", "decisions.csv"),
                Err(e) => {
                    self.notice(format!("Couldn't export. {e}"), cx);
                    return;
                }
            },
            CsvExportKind::Evidence => match evidence_csv(ws) {
                Ok(csv) => (csv, "evidence", "evidence.csv"),
                Err(e) => {
                    self.notice(format!("Couldn't export. {e}"), cx);
                    return;
                }
            },
        };
        let folder = std::env::home_dir()
            .map(|home| home.join("Documents"))
            .filter(|dir| dir.is_dir())
            .unwrap_or_else(std::env::temp_dir);
        let name = format!("{}-{suffix}.csv", safe_file_stem(&ws.project.name));
        let chosen = cx.prompt_for_new_path(&folder, Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            let written = cx
                .background_executor()
                .spawn(async move { std::fs::write(path, content) })
                .await;
            let _ = this.update(cx, |this, cx| match written {
                Ok(()) => this.notice(format!("Exported {label}"), cx),
                Err(e) => this.notice(format!("Couldn't export. {e}"), cx),
            });
        })
        .detach();
    }

    fn export_citations_file(&mut self, format: CitationFormat, cx: &mut Context<Self>) {
        let Some(ws) = &self.workspace else {
            return;
        };
        let (filter, include_notes) = match &self.modal {
            ActiveModal::Share(state) => (state.export_filter, state.include_notes),
            _ => (ExportPaperFilter::IncludedOnly, true),
        };
        let content = project_citations_export_with_notes(ws, filter, format, include_notes);
        if content.is_empty() {
            self.notice("No matching papers to export", cx);
            return;
        }
        let folder = std::env::home_dir()
            .map(|home| home.join("Documents"))
            .filter(|dir| dir.is_dir())
            .unwrap_or_else(std::env::temp_dir);
        let ext = match format {
            CitationFormat::Ris => "ris",
            CitationFormat::Bibtex => "bib",
        };
        let label = match format {
            CitationFormat::Ris => "RIS",
            CitationFormat::Bibtex => "BibTeX",
        };
        let name = format!("{}.{ext}", safe_file_stem(&ws.project.name));
        let chosen = cx.prompt_for_new_path(&folder, Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            let written = cx
                .background_executor()
                .spawn(async move { std::fs::write(path, content) })
                .await;
            let _ = this.update(cx, |this, cx| match written {
                Ok(()) => this.notice(format!("Exported {label}"), cx),
                Err(e) => this.notice(format!("Couldn't export. {e}"), cx),
            });
        })
        .detach();
    }

    fn copy_prisma_summary(&mut self, cx: &mut Context<Self>) {
        let Some(ws) = &self.workspace else {
            return;
        };
        let text = project_prisma_summary(ws).to_plain_text(&ws.project.name);
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        if let ActiveModal::Share(state) = &mut self.modal {
            state.prisma_copied = true;
        }
        self.notice("PRISMA summary copied", cx);
        cx.notify();
    }

    fn save_shared_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ActiveModal::Share(state) = &self.modal else {
            return;
        };
        let files = self.collect_shared_pdfs(state);
        if files.is_empty() {
            return;
        }
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Save here".into()),
        });
        self.close_modal(window, cx);
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(folders))) = chosen.await else {
                return;
            };
            let Some(folder) = folders.into_iter().next() else {
                return;
            };
            let saved = cx
                .background_executor()
                .spawn(async move { write_shared_pdfs(&files, &folder) })
                .await;
            let _ = this.update(cx, |this, cx| match saved {
                Ok((pdfs, pages)) if pages > 0 => {
                    let pdf_word = if pdfs == 1 { "PDF" } else { "PDFs" };
                    let page_word = if pages == 1 { "page" } else { "pages" };
                    this.notice(
                        format!("Saved {pdfs} {pdf_word} and {pages} highlighted {page_word}"),
                        cx,
                    );
                }
                Ok((pdfs, _)) => {
                    let pdf_word = if pdfs == 1 { "PDF" } else { "PDFs" };
                    this.notice(format!("Saved {pdfs} {pdf_word}"), cx);
                }
                Err(e) => this.notice(format!("Couldn't save. {e}"), cx),
            });
        })
        .detach();
    }

    fn save_shared_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (include_notes, formatted) = match &self.modal {
            ActiveModal::Share(state) => (state.include_notes, state.formatted),
            _ => return,
        };
        let bundle = match self.build_project_bundle(include_notes, formatted) {
            Ok(Some(bundle)) => bundle,
            Ok(None) => return,
            Err(e) => {
                self.notice(format!("Couldn't export. {e}"), cx);
                return;
            }
        };
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Export project here".into()),
        });
        self.close_modal(window, cx);
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(folders))) = chosen.await else {
                return;
            };
            let Some(parent) = folders.into_iter().next() else {
                return;
            };
            let written = cx
                .background_executor()
                .spawn(async move { write_project_bundle(&bundle, &parent) })
                .await;
            let _ = this.update(cx, |this, cx| match written {
                Ok(dest) => {
                    let name = dest
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "export".into());
                    this.notice(format!("Exported to {name}"), cx);
                }
                Err(e) => this.notice(format!("Couldn't export. {e}"), cx),
            });
        })
        .detach();
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum CsvExportKind {
    Decisions,
    Evidence,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CitationFormat {
    Ris,
    Bibtex,
}

pub fn project_prisma_summary(ws: &crate::workspace::Workspace) -> PrismaSummary {
    let papers: Vec<_> = ws.papers.iter().map(|e| e.paper.clone()).collect();
    let assessments: HashMap<_, _> = ws
        .papers
        .iter()
        .map(|e| (e.paper.id.clone(), e.assessments.clone()))
        .collect();
    compute_prisma_summary(&ws.criteria, &papers, &assessments)
}

pub fn project_citations_export_with_notes(
    ws: &crate::workspace::Workspace,
    filter: ExportPaperFilter,
    format: CitationFormat,
    include_notes: bool,
) -> String {
    let papers: Vec<_> = ws.papers.iter().map(|e| e.paper.clone()).collect();
    match format {
        CitationFormat::Ris => export_project_ris(&papers, filter, include_notes),
        CitationFormat::Bibtex => export_project_bibtex(&papers, filter, include_notes),
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn project_citations_export(
    ws: &crate::workspace::Workspace,
    filter: ExportPaperFilter,
    format: CitationFormat,
) -> String {
    project_citations_export_with_notes(ws, filter, format, true)
}

fn checkbox_box(checked: bool, t: Palette) -> gpui::Div {
    div()
        .size(px(16.))
        .flex_shrink_0()
        .rounded(px(5.))
        .flex()
        .items_center()
        .justify_center()
        .map(|el| {
            if checked {
                el.bg(t.primary_bg)
                    .child(icon(IconName::Check, 11., t.primary_fg))
            } else {
                el.border(px(1.)).border_color(t.switch_off_bg)
            }
        })
}

pub(super) fn checkbox_row(
    id: &'static str,
    label: &'static str,
    hint: Option<String>,
    checked: bool,
    t: Palette,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .px(px(6.))
        .py(px(5.))
        .rounded(px(8.))
        .flex()
        .items_center()
        .gap(px(9.))
        .cursor_pointer()
        .hover(move |s| s.bg(t.hover_fill))
        .when_some(hint, |el, tip| el.tooltip(tooltip(tip)))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(on_click)
        .child(checkbox_box(checked, t))
        .child(div().text_size(crate::ui::ui_px(12.5)).text_color(t.text).child(label))
        .into_any_element()
}

fn collect_page_highlights(entry: &PaperEntry) -> Vec<(u32, Vec<HighlightOverlay>)> {
    let mut by_page: BTreeMap<u32, Vec<HighlightOverlay>> = BTreeMap::new();
    for hit in &entry.flag_hits {
        let page_overlays = by_page.entry(hit.page).or_default();
        for rect in &hit.rects {
            let overlay = match hit.polarity {
                FlagPolarity::Positive => HighlightOverlay::positive(*rect),
                FlagPolarity::Neutral => HighlightOverlay::neutral(*rect),
                FlagPolarity::Negative => HighlightOverlay::negative(*rect),
            };
            page_overlays.push(overlay);
        }
    }
    for citation in entry.citations() {
        let page_overlays = by_page.entry(citation.page).or_default();
        for rect in &citation.rects {
            page_overlays.push(HighlightOverlay::amber(*rect));
        }
    }
    by_page.into_iter().filter(|(_, v)| !v.is_empty()).collect()
}

const MAX_EXPORT_STEM_BYTES: usize = 240;

pub(super) fn export_stem(p: &locus_core::Paper, formatted: bool) -> String {
    let original = p.original_file_name.as_deref().unwrap_or(&p.file_path);
    let raw = Path::new(original)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&p.title);
    if !formatted
        || (p.full_title.is_none()
            && p.authors_year.is_none()
            && p.journal.is_none()
            && p.published_date.is_none())
    {
        return cap_stem_bytes(&safe_file_stem(raw), MAX_EXPORT_STEM_BYTES);
    }
    let author = p.authors_year.as_deref().map(|s| {
        if let Some((name, year)) = s.rsplit_once(", ")
            && p.published_date
                .as_ref()
                .is_some_and(|d| d.starts_with(year))
        {
            name
        } else {
            s
        }
    });
    let joined = [
        (author, 44),
        (Some(p.full_title.as_deref().unwrap_or(&p.title)), 104),
        (p.journal.as_deref(), 48),
        (p.published_date.as_deref(), 10),
    ]
    .into_iter()
    .filter_map(|(value, limit)| {
        let mut text = safe_file_stem(value?);
        text.truncate(text.floor_char_boundary(limit));
        let trimmed = text.trim_end_matches(|c: char| c.is_whitespace() || c == '.');
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    })
    .collect::<Vec<_>>()
    .join(" – ");
    cap_stem_bytes(&joined, MAX_EXPORT_STEM_BYTES)
}

fn cap_stem_bytes(stem: &str, max_bytes: usize) -> String {
    let truncated = stem.len() > max_bytes;
    let end = if truncated {
        stem.floor_char_boundary(max_bytes)
    } else {
        stem.len()
    };
    let mut out = stem[..end].trim_end_matches(|c: char| c.is_whitespace() || c == '.');
    if truncated {
        out = out
            .trim_end_matches(|c: char| c.is_whitespace() || c == '–' || c == '.')
            .trim_end_matches(|c: char| c.is_whitespace() || c == '.');
    }
    if out.is_empty() {
        "paper".into()
    } else {
        out.to_string()
    }
}

fn safe_file_stem(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|c| match c {
            c if c.is_control() => '-',
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "paper".into()
    } else {
        trimmed.chars().take(80).collect()
    }
}

fn unique_file_path(folder: &Path, stem: &str, ext: &str) -> PathBuf {
    let mut name = stem.to_string();
    let mut n = 1;
    loop {
        let candidate = folder.join(format!("{name}.{ext}"));
        if !candidate.exists() {
            return candidate;
        }
        n += 1;
        name = format!("{stem} {n}");
    }
}

fn unique_dir_path(parent: &Path, base: &str) -> PathBuf {
    let mut name = base.to_string();
    let mut n = 1;
    loop {
        let candidate = parent.join(&name);
        if !candidate.exists() {
            return candidate;
        }
        n += 1;
        name = format!("{base} {n}");
    }
}

fn write_shared_pdfs(files: &[SharedPdf], folder: &Path) -> std::io::Result<(usize, usize)> {
    let mut highlight_pages_saved = 0usize;
    for file in files {
        let dest = unique_file_path(folder, &file.stem, "pdf");
        std::fs::copy(&file.pdf, &dest)?;
        if !file.highlights.is_empty()
            && let Ok(doc) = PdfDocument::open(&file.pdf)
        {
            let out_stem = dest
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| file.stem.clone());
            let hl_dir = unique_dir_path(folder, &format!("{out_stem} highlights"));
            for (page_num, overlays) in &file.highlights {
                let page_idx = page_num.saturating_sub(1) as usize;
                if let Ok(bitmap) =
                    doc.render_page_with_highlights(page_idx, HIGHLIGHT_EXPORT_SCALE, overlays)
                {
                    let out_path = hl_dir.join(format!("page-{page_num}.png"));
                    if bitmap.save_png(&out_path).is_ok() {
                        highlight_pages_saved += 1;
                    }
                }
            }
        }
    }
    Ok((files.len(), highlight_pages_saved))
}

fn write_project_bundle(bundle: &ProjectBundle, parent: &Path) -> std::io::Result<PathBuf> {
    let dest = unique_dir_path(parent, &bundle.folder_name);
    std::fs::create_dir_all(&dest)?;
    std::fs::write(dest.join("decisions.csv"), &bundle.decisions_csv)?;
    std::fs::write(dest.join("evidence.csv"), &bundle.evidence_csv)?;
    std::fs::write(dest.join("protocol.md"), &bundle.protocol)?;
    std::fs::write(dest.join("criteria.json"), &bundle.criteria_json)?;

    if !bundle.pdfs.is_empty() {
        let pdfs_dir = dest.join("pdfs");
        std::fs::create_dir_all(&pdfs_dir)?;
        for (src, stem) in &bundle.pdfs {
            let target = unique_file_path(&pdfs_dir, stem, "pdf");
            std::fs::copy(src, target)?;
        }
    }

    if !bundle.notes.is_empty() {
        let notes_dir = dest.join("notes");
        std::fs::create_dir_all(&notes_dir)?;
        for (stem, content) in &bundle.notes {
            let target = unique_file_path(&notes_dir, stem, "txt");
            std::fs::write(target, content)?;
        }
    }

    if !bundle.chats.is_empty() {
        let chats_dir = dest.join("conversations");
        std::fs::create_dir_all(&chats_dir)?;
        for (stem, content) in &bundle.chats {
            let target = unique_file_path(&chats_dir, stem, "md");
            std::fs::write(target, content)?;
        }
    }

    Ok(dest)
}

fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn criteria_to_json(criteria: &[Criterion]) -> String {
    let mut ordered: Vec<&Criterion> = criteria.iter().collect();
    ordered.sort_by_key(|c| c.position);
    let mut out = String::from("[\n");
    for (idx, c) in ordered.iter().enumerate() {
        if idx > 0 {
            out.push_str(",\n");
        }
        let options_json = if c.options.is_empty() {
            String::from("[]")
        } else {
            let items: Vec<String> = c.options.iter().map(|opt| json_string(opt)).collect();
            format!("[{}]", items.join(", "))
        };
        out.push_str(&format!(
            "  {{\n    \"id\": {},\n    \"position\": {},\n    \"title\": {},\n    \"description\": {},\n    \"kind\": {},\n    \"options\": {},\n    \"approved\": {}\n  }}",
            json_string(&c.id),
            c.position,
            json_string(&c.title),
            json_string(&c.description),
            json_string(c.kind.as_str()),
            options_json,
            c.approved,
        ));
    }
    out.push_str("\n]\n");
    out
}

fn format_chat_transcript(title: &str, messages: &[ChatMessage]) -> String {
    let mut lines = vec![format!("# {title}"), String::new()];
    for msg in messages {
        let role = match msg.role {
            locus_core::ChatRole::User => "Reviewer",
            locus_core::ChatRole::Assistant => "Assistant",
        };
        lines.push(format!("## {role}"));
        lines.push(msg.content.trim().to_string());
        lines.push(String::new());
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use locus_core::CriterionKind;

    #[test]
    fn safe_file_stem_strips_path_separators_and_handles_blank() {
        assert_eq!(safe_file_stem("Smith/2024: Trial?"), "Smith-2024- Trial-");
        assert_eq!(safe_file_stem(" ... "), "paper");
    }

    #[test]
    fn export_stem_formats_citation_without_duplicate_year_and_sanitizes_original() {
        let paper = locus_core::Paper {
            id: "p1".into(),
            project_id: "proj".into(),
            title: "raw/name:123".into(),
            file_path: "/tmp/Smith & Li – Air quality – Lancet – 2024-03-09.pdf".into(),
            page_count: 1,
            status: locus_core::PaperStatus::Unscreened,
            ai_suggestion: None,
            ai_reason: None,
            ai_primary_criterion_id: None,
            user_decision: None,
            user_exclusion_criterion_id: None,
            user_note: None,
            error_message: None,
            last_analyzed_at: None,
            created_at: 0,
            updated_at: 0,
            settled: false,
            pinned: false,
            authors_year: Some("Smith & Li, 2024".into()),
            full_title: Some("Air quality in schools".into()),
            authors: Some("Anne Smith; Brian Li".into()),
            journal: Some("Lancet".into()),
            published_date: Some("2024-03-09".into()),
            original_file_name: Some("123:raw.pdf".into()),
            doi: None,
            covidence_id: None,
            abstract_text: None,
            decision_updated_at: None,
            exclusion_reason_cleared: false,
            position: 0,
        };
        assert_eq!(
            export_stem(&paper, true),
            "Smith & Li – Air quality in schools – Lancet – 2024-03-09"
        );
        assert_eq!(export_stem(&paper, false), "123-raw");
    }

    #[test]
    fn export_stem_preserves_diacritics_and_caps_utf8_bytes() {
        let mut paper = locus_core::Paper {
            id: "p2".into(),
            project_id: "proj".into(),
            title: "00006454-201602000-00004".into(),
            file_path: "/tmp/00006454-201602000-00004.pdf".into(),
            page_count: 1,
            status: locus_core::PaperStatus::Unscreened,
            ai_suggestion: None,
            ai_reason: None,
            ai_primary_criterion_id: None,
            user_decision: None,
            user_exclusion_criterion_id: None,
            user_note: None,
            error_message: None,
            last_analyzed_at: None,
            created_at: 0,
            updated_at: 0,
            settled: false,
            pinned: false,
            authors_year: Some("Urbańska et al., 2016".into()),
            full_title: Some("Pneumococcal conjugate vaccine effectiveness.".into()),
            authors: Some("Anna Urbańska; Jan Kowalski".into()),
            journal: Some("Pediatr Infect Dis J".into()),
            published_date: Some("2016-02".into()),
            original_file_name: Some("00006454-201602000-00004.pdf".into()),
            doi: None,
            covidence_id: None,
            abstract_text: None,
            decision_updated_at: None,
            exclusion_reason_cleared: false,
            position: 0,
        };
        assert_eq!(
            export_stem(&paper, true),
            "Urbańska et al – Pneumococcal conjugate vaccine effectiveness – Pediatr Infect Dis J – 2016-02"
        );

        // Long CJK metadata must stay strictly <= 240 UTF-8 bytes on a valid char boundary.
        paper.authors_year = Some("日本語の著者名テストケースあいうえおかきくけこさしすせそたちつてと".into());
        paper.full_title = Some("小児肺炎球菌ワクチンの有効性と安全性に関する多施設共同ランダム化比較試験の長期追跡調査結果について".into());
        paper.journal = Some("日本小児感染症学会雑誌アーカイブス".into());
        paper.published_date = Some("2024-05-12".into());
        let stem = export_stem(&paper, true);
        assert!(
            stem.len() <= MAX_EXPORT_STEM_BYTES,
            "stem byte length {} exceeded {MAX_EXPORT_STEM_BYTES}: {stem}",
            stem.len()
        );
        assert!(!stem.ends_with('.'));
        assert!(!stem.ends_with(' '));
        assert!(std::str::from_utf8(stem.as_bytes()).is_ok());

        // Unformatted long multi-byte original filename must also be capped <= 240 bytes.
        paper.original_file_name = Some(format!("{}.pdf", "漢".repeat(100)));
        let raw_stem = export_stem(&paper, false);
        assert!(
            raw_stem.len() <= MAX_EXPORT_STEM_BYTES,
            "raw stem byte length {} exceeded {MAX_EXPORT_STEM_BYTES}",
            raw_stem.len()
        );
        assert!(!raw_stem.ends_with('.'));
        assert!(!raw_stem.ends_with(' '));

        // Trailing dots and spaces are stripped after capping.
        assert_eq!(cap_stem_bytes("Title...   ", 240), "Title");
    }

    #[test]
    fn criteria_json_escapes_quotes_and_preserves_position_order() {
        let criteria = vec![
            Criterion {
                id: "c2".into(),
                project_id: "p".into(),
                position: 1,
                title: "Design \"RCT\"".into(),
                description: "Line 1\nLine 2".into(),
                kind: CriterionKind::Exclusion,
                options: Vec::new(),
                approved: false,
            },
            Criterion {
                id: "c1".into(),
                project_id: "p".into(),
                position: 0,
                title: "Population".into(),
                description: String::new(),
                kind: CriterionKind::Inclusion,
                options: Vec::new(),
                approved: true,
            },
        ];
        let json = criteria_to_json(&criteria);
        let pos_first = json.find("\"c1\"").unwrap();
        let pos_second = json.find("\"c2\"").unwrap();
        assert!(pos_first < pos_second);
        assert!(json.contains("Design \\\"RCT\\\""));
        assert!(json.contains("Line 1\\nLine 2"));
    }
}
