//! Bringing in a Covidence CSV or RIS export and optionally pairing local PDFs.

use std::path::PathBuf;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, IntoElement, ParentElement, PathPromptOptions,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use gpui_kit_assets::IconName;
use locus_core::{CovidenceRecord, match_records_to_pdf_folder, parse_covidence_csv, parse_ris};

use super::ActiveModal;
use crate::app::LocusApp;
use crate::theme::Palette;
use crate::ui::{ButtonKind, button, dot, icon};
use crate::workspace::Workspace;

const PREVIEW_LIMIT: usize = 4;

#[derive(Default)]
pub struct CovidenceImportState {
    pub records: Vec<CovidenceRecord>,
    pub problem: Option<String>,
    source_name: Option<String>,
    pdf_folder: Option<PathBuf>,
    folder_problem: Option<String>,
}

impl LocusApp {
    pub fn render_covidence_modal(
        &self,
        state: &CovidenceImportState,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let total = state.records.len();
        let matched = state
            .records
            .iter()
            .filter(|r| r.matched_pdf.is_some())
            .count();

        let step_file = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                button(
                    "covidence-choose",
                    "Choose Covidence CSV, Rayyan CSV, or RIS…",
                    if total == 0 {
                        ButtonKind::Primary
                    } else {
                        ButtonKind::Secondary
                    },
                    t,
                )
                .w_full()
                .on_click(cx.listener(|this, _, _, cx| this.choose_covidence_file(cx))),
            )
            .when_some(state.problem.clone(), |el, problem| {
                el.child(div().text_size(crate::ui::ui_px(12.)).text_color(t.red).child(problem))
            })
            .when(total > 0, |el| {
                let source = state
                    .source_name
                    .as_deref()
                    .unwrap_or("Export file")
                    .to_string();
                let count = if total == 1 {
                    "1 study".to_string()
                } else {
                    format!("{total} studies")
                };
                el.child(
                    div()
                        .p(px(10.))
                        .rounded(px(10.))
                        .bg(t.hover_fill)
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(t.text)
                                        .child(source),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(crate::ui::ui_px(12.))
                                        .text_color(t.text_secondary)
                                        .child(count),
                                ),
                        )
                        .children(state.records.iter().take(PREVIEW_LIMIT).map(|rec| {
                            let has_pdf = rec.matched_pdf.is_some();
                            div()
                                .flex()
                                .items_center()
                                .gap(px(7.))
                                .text_size(crate::ui::ui_px(12.))
                                .child(if has_pdf {
                                    icon(IconName::Check, 12., t.green).into_any_element()
                                } else {
                                    dot(5., t.text_muted).into_any_element()
                                })
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_color(t.text_secondary)
                                        .child(rec.title.clone()),
                                )
                        }))
                        .when(total > PREVIEW_LIMIT, |el| {
                            el.child(
                                div()
                                    .text_size(crate::ui::ui_px(11.5))
                                    .text_color(t.text_muted)
                                    .child(format!("+{} more", total - PREVIEW_LIMIT)),
                            )
                        }),
                )
            });

        let step_folder = (total > 0).then(|| {
            let folder_name = state.pdf_folder.as_ref().and_then(|p| {
                p.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .or_else(|| Some(p.display().to_string()))
            });
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    button(
                        "covidence-folder",
                        "Match local PDF folder (optional)…",
                        ButtonKind::Secondary,
                        t,
                    )
                    .w_full()
                    .on_click(cx.listener(|this, _, _, cx| this.choose_covidence_pdf_folder(cx))),
                )
                .when_some(folder_name, |el, name| {
                    el.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .text_size(crate::ui::ui_px(12.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(t.text_secondary)
                                    .child(name),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if matched > 0 {
                                        t.green
                                    } else {
                                        t.text_secondary
                                    })
                                    .child(format!("Matched {matched} of {total} PDFs")),
                            ),
                    )
                })
                .when_some(state.folder_problem.clone(), |el, problem| {
                    el.child(div().text_size(crate::ui::ui_px(12.)).text_color(t.red).child(problem))
                })
        });

        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .text_size(crate::ui::ui_px(12.5))
            .child(step_file)
            .when_some(step_folder, |el, step| el.child(step))
            .when(total > 0, |el| {
                el.child(
                    div().flex().justify_end().child(
                        button(
                            "covidence-import",
                            "Import into project",
                            ButtonKind::Primary,
                            t,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.import_covidence(window, cx);
                        })),
                    ),
                )
            })
            .into_any_element()
    }

    fn choose_covidence_file(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open export".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = chosen.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |this, cx| this.read_covidence_file(path, cx));
            }
        })
        .detach();
    }

    fn choose_covidence_pdf_folder(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Match PDFs from folder".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = chosen.await
                && let Some(folder) = paths.into_iter().next()
            {
                let _ = this.update(cx, |this, cx| this.match_covidence_folder(folder, cx));
            }
        })
        .detach();
    }

    pub fn match_covidence_folder(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        let ActiveModal::CovidenceImport(state) = &mut self.modal else {
            return;
        };
        if state.records.is_empty() {
            return;
        }
        match match_records_to_pdf_folder(&mut state.records, &folder) {
            Ok(_) => {
                state.pdf_folder = Some(folder);
                state.folder_problem = None;
            }
            Err(e) => {
                state.folder_problem = Some(format!("Couldn't read folder. {e}"));
            }
        }
        cx.notify();
    }

    pub fn read_covidence_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let source_name = path.file_name().map(|n| n.to_string_lossy().into_owned());
        let parsed = std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|text| {
                let ris = path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("ris"));
                if ris {
                    Ok(parse_ris(&text))
                } else {
                    parse_covidence_csv(&text).map_err(|e| e.to_string())
                }
            });
        let ActiveModal::CovidenceImport(state) = &mut self.modal else {
            return;
        };
        match parsed {
            Ok(records) => {
                state.problem = records.is_empty().then(|| "No studies in that file".into());
                state.records = records;
                state.source_name = source_name;
                state.pdf_folder = None;
                state.folder_problem = None;
            }
            Err(e) => {
                state.problem = Some(format!("Couldn't read it. {e}"));
                state.records.clear();
                state.source_name = None;
                state.pdf_folder = None;
                state.folder_problem = None;
            }
        }
        cx.notify();
    }

    pub fn import_covidence(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (ActiveModal::CovidenceImport(state), Some(ws)) = (&self.modal, &self.workspace) else {
            return;
        };
        if state.records.is_empty() {
            return;
        }
        let project = ws.project.clone();
        let result = self
            .store
            .import_covidence_records(&project.id, &state.records);
        let Some(summary) = self.saved(result, cx) else {
            return;
        };
        self.close_modal(window, cx);
        let selected = self.current().map(|e| e.paper.id.clone());
        let reloaded = Workspace::load(&self.store, project, selected.as_deref());
        if let Some(workspace) = self.saved(reloaded, cx) {
            self.show_workspace(Some(workspace), cx);
            self.load_papers(cx);
        }
        let added = summary.added_paper_ids.len();
        let added_with_pdf = added.saturating_sub(summary.added_without_pdf);
        let linked = summary.linked_pdfs + added_with_pdf;
        let skipped = summary.skipped_duplicates;
        self.notice(format_covidence_import_notice(added, linked, skipped), cx);
    }
}

fn format_covidence_import_notice(added: usize, linked: usize, skipped: usize) -> String {
    let papers = if added == 1 { "paper" } else { "papers" };
    let dupes = if skipped == 1 {
        "duplicate"
    } else {
        "duplicates"
    };
    format!("Imported {added} {papers} ({linked} linked, {skipped} {dupes} skipped)")
}

#[cfg(test)]
mod tests {
    use super::format_covidence_import_notice;

    #[test]
    fn import_notice_reports_first_match_links_and_duplicates() {
        assert_eq!(
            format_covidence_import_notice(3, 2, 0),
            "Imported 3 papers (2 linked, 0 duplicates skipped)"
        );
        assert_eq!(
            format_covidence_import_notice(1, 1, 1),
            "Imported 1 paper (1 linked, 1 duplicate skipped)"
        );
    }
}
