use std::collections::HashMap;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use gpui_kit_assets::IconName;
use locus_core::{CalibrationReport, CriterionDrift, compute_calibration_report};

use super::section;
use crate::app::LocusApp;
use crate::theme::Palette;
use crate::ui::{empty_state, icon, tooltip};
use crate::workspace::{ListFilter, Workspace};

pub fn compare(ws: &Workspace) -> CalibrationReport {
    let papers: Vec<_> = ws.papers.iter().map(|e| e.paper.clone()).collect();
    let assessments: HashMap<_, _> = ws
        .papers
        .iter()
        .map(|e| (e.paper.id.clone(), e.assessments.clone()))
        .collect();
    compute_calibration_report(&ws.criteria, &papers, &assessments)
}

fn describe_drift(drift: &CriterionDrift) -> String {
    let papers = |n: usize| {
        if n == 1 {
            "1 paper".to_string()
        } else {
            format!("{n} papers")
        }
    };
    match (drift.too_strict_count, drift.too_lenient_count) {
        (strict, 0) => format!("Too strict on {}", papers(strict)),
        (0, lenient) => format!("Too lenient on {}", papers(lenient)),
        (strict, lenient) => format!(
            "Too strict on {} and too lenient on {}",
            papers(strict),
            papers(lenient)
        ),
    }
}

impl LocusApp {
    pub(super) fn render_calibration(
        &self,
        report: &CalibrationReport,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(rate) = report.agreement_rate else {
            return div()
                .py(px(36.))
                .flex()
                .justify_center()
                .child(empty_state(
                    "Nothing to compare yet",
                    Some("Include or exclude a few papers the AI has analyzed. You'll see here where it disagrees with you.".into()),
                    [],
                    t,
                ))
                .into_any_element();
        };
        let blinded = self
            .workspace
            .as_ref()
            .is_some_and(|ws| ws.project.hide_ai_until_decided);
        let (headline_pct, headline_text) = match (report.sensitivity, report.recall_summary()) {
            (Some(sens), Some(summary)) => (format!("{:.0}%", sens * 100.0), summary),
            _ => (
                format!("{:.0}%", rate * 100.0),
                format!(
                    "The AI agreed with you on {} of {}",
                    report.agreement_count, report.evaluated_count
                ),
            ),
        };
        let cell = |label: &'static str, value: usize, highlight_miss: bool| {
            div()
                .flex_1()
                .px(px(10.))
                .py(px(8.))
                .rounded(px(8.))
                .bg(t.card_bg)
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(crate::ui::ui_px(11.5))
                        .text_color(t.text_secondary)
                        .child(label),
                )
                .child(
                    div()
                        .text_size(crate::ui::ui_px(17.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if highlight_miss && value > 0 {
                            t.amber
                        } else {
                            t.text
                        })
                        .child(value.to_string()),
                )
        };
        let confusion = div()
            .p(px(8.))
            .rounded(px(12.))
            .bg(t.hover_fill)
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .child(cell(
                        "You included, AI included",
                        report.human_include_ai_include,
                        false,
                    ))
                    .child(cell(
                        "You included, AI excluded",
                        report.human_include_ai_exclude,
                        true,
                    )),
            )
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .child(cell(
                        "You excluded, AI included",
                        report.human_exclude_ai_include,
                        false,
                    ))
                    .child(cell(
                        "You excluded, AI excluded",
                        report.human_exclude_ai_exclude,
                        false,
                    )),
            );
        let missed = report.missed_includes.iter().map(|m| {
            let why = match &m.failed_criterion {
                Some(c) => Some(format!("Excluded on {}", c.title)),
                None => m.ai_reason.clone(),
            };
            self.render_disagreement(&m.paper_id, &m.paper_title, why, t, cx)
        });
        let missed: Vec<AnyElement> = missed.collect();
        let wrongly_included: Vec<AnyElement> = report
            .false_includes
            .iter()
            .filter_map(|id| {
                let entry = self.workspace.as_ref()?.paper(id)?;
                let why = entry.paper.ai_reason.clone();
                Some(self.render_disagreement(id, &entry.paper.title, why, t, cx))
            })
            .collect();
        let drifts = report.criterion_drifts.iter().map(|d| {
            div()
                .py(px(5.))
                .flex()
                .justify_between()
                .gap(px(16.))
                .text_size(crate::ui::ui_px(12.5))
                .child(div().flex_1().min_w_0().child(d.criterion_title.clone()))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(t.text_secondary)
                        .child(describe_drift(d)),
                )
        });
        let list = |title: &'static str, rows: Vec<AnyElement>| {
            div().flex().flex_col().child(section(title)).children(rows)
        };

        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .text_size(crate::ui::ui_px(34.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(headline_pct),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(crate::ui::ui_px(13.))
                                            .text_color(t.text)
                                            .child(headline_text),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::ui::ui_px(12.))
                                            .text_color(t.text_secondary)
                                            .child(format!(
                                                "Overall agreement {:.0}% ({} of {})",
                                                rate * 100.0,
                                                report.agreement_count,
                                                report.evaluated_count
                                            )),
                                    ),
                            ),
                    )
                    .when(!blinded, |el| {
                        el.child(
                            div()
                                .text_size(crate::ui::ui_px(11.5))
                                .text_color(t.text_muted)
                                .child("You saw AI suggestions before deciding, which may bias agreement."),
                        )
                    }),
            )
            .child(confusion)
            .when(!missed.is_empty(), |el| {
                el.child(list("You included, the AI excluded", missed))
            })
            .when(!wrongly_included.is_empty(), |el| {
                el.child(list("You excluded, the AI included", wrongly_included))
            })
            .when(!report.criterion_drifts.is_empty(), |el| {
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .child(section("Criteria to reword"))
                        .children(drifts),
                )
            })
            .into_any_element()
    }

    pub fn open_disagreement(
        &mut self,
        paper_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let papers = self.workspace.as_ref().map_or(&[][..], |ws| &ws.papers);
        let Some(idx) = papers.iter().position(|e| e.paper.id == paper_id) else {
            return;
        };
        let settled = papers[idx].paper.settled;
        self.close_modal(window, cx);
        // A filter, a search or the settled section could hide the paper from the list.
        self.list_filter = ListFilter::All;
        self.clear_search(window, cx);
        self.settled_open |= settled;
        self.select_paper(idx, cx);
    }

    /// A paper the reviewer and the AI judged differently. Clicking opens it.
    fn render_disagreement(
        &self,
        paper_id: &str,
        title: &str,
        why: Option<String>,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = paper_id.to_string();
        div()
            .id(SharedString::from(format!("calibration-{paper_id}")))
            .mx(px(-10.))
            .px(px(10.))
            .py(px(7.))
            .rounded(px(9.))
            .flex()
            .items_center()
            .gap(px(10.))
            .cursor_pointer()
            .hover(move |s| s.bg(t.hover_fill))
            .tooltip(tooltip("Open this paper"))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_disagreement(&id, window, cx);
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(div().text_size(crate::ui::ui_px(13.)).child(title.to_string()))
                    .when_some(why, |el, why| {
                        el.child(
                            div()
                                .text_size(crate::ui::ui_px(12.))
                                .text_color(t.text_secondary)
                                .child(why),
                        )
                    }),
            )
            .child(icon(IconName::ChevronRight, 14., t.text_muted))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drift_says_which_way_the_ai_leans() {
        let drift = |too_strict_count, too_lenient_count| {
            describe_drift(&CriterionDrift {
                criterion_id: String::new(),
                criterion_title: String::new(),
                too_strict_count,
                too_lenient_count,
            })
        };
        assert_eq!(drift(1, 0), "Too strict on 1 paper");
        assert_eq!(drift(0, 2), "Too lenient on 2 papers");
        assert_eq!(
            drift(2, 1),
            "Too strict on 2 papers and too lenient on 1 paper"
        );
    }
}
