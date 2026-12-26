//! Exchange one project section at a time. No local paper IDs or reviewer decisions are imported.
use super::*;
use crate::ui::{confirm_in, presence};
use gpui::PathPromptOptions;
use locus_core::transfer::{FlagSet, SharedCalibration, SharedCriterion, SharedDrift};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy)]
enum Section {
    Protocol,
    Criteria,
    Flags,
    Calibration,
}

impl Section {
    const ALL: [Self; 4] = [
        Self::Protocol,
        Self::Criteria,
        Self::Flags,
        Self::Calibration,
    ];
    fn label(self) -> &'static str {
        match self {
            Self::Protocol => "Protocol",
            Self::Criteria => "Criteria",
            Self::Flags => "Flags",
            Self::Calibration => "Calibration",
        }
    }

    fn export(self, ws: &Workspace) -> serde_json::Result<String> {
        match self {
            Self::Protocol => serde_json::to_string_pretty(&ProtocolFile {
                protocol: ws.project.protocol_text.clone(),
            }),
            Self::Criteria => serde_json::to_string_pretty(&CriteriaFile {
                criteria: ws.criteria.iter().map(SharedCriterion::from).collect(),
            }),
            Self::Flags => serde_json::to_string_pretty(&FlagSet::from_flags(&ws.flags)),
            Self::Calibration => {
                let report = calibration::compare(ws);
                serde_json::to_string_pretty(&SharedCalibration {
                    project: ws.project.name.clone(),
                    agreements: report.agreement_count as u32,
                    unsure: report.unsure_count as u32,
                    missed_includes: report
                        .missed_includes
                        .into_iter()
                        .map(|m| m.paper_title)
                        .collect(),
                    false_includes: report
                        .false_includes
                        .iter()
                        .filter_map(|id| ws.paper(id).map(|e| e.paper.title.clone()))
                        .collect(),
                    drifts: report
                        .criterion_drifts
                        .into_iter()
                        .map(|d| SharedDrift {
                            criterion: d.criterion_title,
                            too_strict: d.too_strict_count as u32,
                            too_lenient: d.too_lenient_count as u32,
                        })
                        .collect(),
                })
            }
        }
    }

    fn parse(self, json: &str) -> Result<Import, String> {
        let invalid = || format!("Choose a valid {} JSON file.", self.label());
        match self {
            Self::Protocol => {
                let file: ProtocolFile = serde_json::from_str(json).map_err(|_| invalid())?;
                if file.protocol.trim().is_empty() {
                    return Err("The protocol is empty.".into());
                }
                Ok(Import::Protocol(file.protocol))
            }
            Self::Criteria => serde_json::from_str::<CriteriaFile>(json)
                .map(|f| Import::Criteria(f.criteria))
                .map_err(|_| invalid()),
            Self::Flags => serde_json::from_str(json)
                .map(Import::Flags)
                .map_err(|_| invalid()),
            Self::Calibration => serde_json::from_str(json)
                .map(Import::Calibration)
                .map_err(|_| invalid()),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProtocolFile {
    protocol: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CriteriaFile {
    criteria: Vec<SharedCriterion>,
}

pub(super) enum Import {
    Protocol(String),
    Criteria(Vec<SharedCriterion>),
    Flags(FlagSet),
    Calibration(SharedCalibration),
}

#[derive(Default)]
pub(super) enum TransferState {
    #[default]
    Closed,
    Menu,
    Delete,
    Replace(Import),
}
impl TransferState {
    pub(super) fn confirming(&self) -> bool {
        matches!(self, Self::Delete | Self::Replace(_))
    }
}

impl LocusApp {
    pub(super) fn dismiss_project_action(&mut self, cx: &mut Context<Self>) -> bool {
        if let ActiveModal::Project(state) = &mut self.modal {
            if !matches!(state.transfer, TransferState::Closed) {
                state.transfer = TransferState::Closed;
            } else if state.flags.clearing.take().is_none() {
                return false;
            }
            cx.notify();
            return true;
        }
        false
    }

    pub(super) fn render_transfer_menu(
        &self,
        state: &ProjectModalState,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = matches!(state.transfer, TransferState::Menu);
        let trigger = div()
            .id("project-transfer")
            .size(px(26.))
            .rounded(px(7.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |s| s.bg(t.hover_fill))
            .child(icon(IconName::Share, 15., t.text_secondary))
            .when(!open, |el| el.tooltip(tooltip("Import or export JSON")))
            .when(open, |el| el.bg(t.selected_fill))
            .on_click(cx.listener(move |this, _, _, cx| {
                if let ActiveModal::Project(s) = &mut this.modal {
                    s.transfer = if open {
                        TransferState::Closed
                    } else {
                        TransferState::Menu
                    };
                    s.protocol.model_menu_open = false;
                    s.flags.clearing = None;
                    cx.notify();
                }
            }));
        let delete = icon_button("ask-delete-project", IconName::Trash, "Delete project", t)
            .on_click(cx.listener(|this, _, _, cx| {
                if let ActiveModal::Project(s) = &mut this.modal {
                    s.transfer = TransferState::Delete;
                    s.protocol.model_menu_open = false;
                    s.flags.clearing = None;
                    cx.notify();
                }
            }));
        let menu = presence("project-transfer", open.then_some(()), window, cx).map(|p| {
            let rows = Section::ALL.map(|section| {
                let index = section as usize;
                let import = button(("import-section", index), "Import", ButtonKind::Quiet, t)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.pick_import(section, window, cx)
                    }));
                let export = button(("export-section", index), "Export", ButtonKind::Quiet, t)
                    .on_click(cx.listener(move |this, _, _, cx| this.export_section(section, cx)));
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .pl(px(8.))
                    .text_size(crate::ui::ui_px(12.5))
                    .child(div().flex_1().child(section.label()))
                    .child(import)
                    .child(export)
            });
            let menu = popover(t)
                .id("project-transfer-menu")
                .absolute()
                .top(px(32.))
                .right_0()
                .w(px(252.))
                .p(px(6.))
                .flex()
                .flex_col()
                .gap(px(3.))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    if let ActiveModal::Project(s) = &mut this.modal
                        && matches!(s.transfer, TransferState::Menu)
                    {
                        s.transfer = TransferState::Closed;
                        cx.notify();
                    }
                }))
                .children(rows);
            deferred(p.apply(menu)).with_priority(2)
        });
        let anchor = div().relative().child(trigger).children(menu);
        let folder_path = self
            .workspace
            .as_ref()
            .and_then(|ws| ws.project.folder_path.clone())
            .or_else(|| self.settings.library_folder.clone());
        let open_folder = folder_path.map(|path| {
            icon_button(
                "open-project-folder-modal",
                IconName::Folder,
                "Open file location",
                t,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_folder_in_file_manager(std::path::Path::new(&path), cx);
            }))
        });
        div()
            .flex()
            .items_center()
            .gap(px(3.))
            .children(open_folder)
            .child(delete)
            .child(anchor)
            .into_any_element()
    }

    pub(super) fn render_project_confirmation(
        &self,
        state: &ProjectModalState,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (question, action) = match state.transfer {
            TransferState::Delete => (
                if self.open_project_folder_moves_to_trash() {
                    "Delete this project and all decisions? Its folder moves to Trash."
                } else {
                    "Delete this project and all decisions? PDFs stay on disk."
                },
                "Delete project",
            ),
            TransferState::Replace(Import::Protocol(_)) => (
                "Replace the protocol text? Criteria stay unchanged.",
                "Replace protocol",
            ),
            _ => ("Replace the previous imported report?", "Replace report"),
        };
        let row = div()
            .h(px(54.))
            .px(px(20.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(crate::ui::ui_px(12.5))
            .child(div().flex_1().child(question))
            .child(
                button("cancel-project-action", "Cancel", ButtonKind::Quiet, t).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.dismiss_project_action(cx);
                    }),
                ),
            )
            .child(
                button("confirm-project-action", action, ButtonKind::Destructive, t).on_click(
                    cx.listener(|this, _, window, cx| {
                        let ActiveModal::Project(state) = &mut this.modal else {
                            return;
                        };
                        match std::mem::take(&mut state.transfer) {
                            TransferState::Delete => {
                                this.close_modal(window, cx);
                                this.delete_open_project(cx);
                            }
                            TransferState::Replace(import) => {
                                this.apply_import(import, true, window, cx)
                            }
                            _ => {}
                        }
                    }),
                ),
            );
        confirm_in("project-confirmation", row).into_any_element()
    }

    fn export_section(&mut self, section: Section, cx: &mut Context<Self>) {
        self.dismiss_project_action(cx);
        let Some(ws) = &self.workspace else {
            return;
        };
        let Ok(json) = section.export(ws) else {
            self.notice("Couldn't prepare the JSON file.", cx);
            return;
        };
        let name = format!(
            "{} {}.json",
            ws.project.name.replace(['/', ':', '\\'], "-"),
            section.label()
        );
        let folder = std::env::home_dir().unwrap_or_else(std::env::temp_dir);
        let chosen = cx.prompt_for_new_path(&folder, Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            let written = cx
                .background_executor()
                .spawn(async move { std::fs::write(path, json) })
                .await;
            let _ = this.update(cx, |this, cx| match written {
                Ok(()) => this.notice(format!("{} exported", section.label()), cx),
                Err(e) => this.notice(format!("Couldn't export. {e}"), cx),
            });
        })
        .detach();
    }

    fn pick_import(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_project_action(cx);
        let Some(project) = self.workspace.as_ref().map(|ws| ws.project.id.clone()) else {
            return;
        };
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(format!("Import {} JSON", section.label()).into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let result = cx
                .background_executor()
                .spawn(async move {
                    use std::io::Read;
                    let mut text = String::new();
                    std::fs::File::open(path)
                        .and_then(|file| file.take(8 * 1024 * 1024 + 1).read_to_string(&mut text))
                        .map_err(|e| format!("Couldn't read the JSON file. {e}"))?;
                    if text.len() > 8 * 1024 * 1024 {
                        return Err("Choose a JSON file under 8 MB.".into());
                    }
                    section.parse(&text)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if !this
                    .workspace
                    .as_ref()
                    .is_some_and(|ws| ws.project.id == project)
                {
                    return;
                }
                match result {
                    Ok(import) => this.apply_import(import, false, window, cx),
                    Err(error) => this.notice(error, cx),
                }
            });
        })
        .detach();
    }

    pub(super) fn apply_import(
        &mut self,
        import: Import,
        confirmed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(ws), ActiveModal::Project(state)) = (&self.workspace, &mut self.modal) else {
            return;
        };
        if state.is_new {
            return;
        }
        let project = ws.project.id.clone();
        if !confirmed
            && match &import {
                Import::Protocol(text) => {
                    !ws.project.protocol_text.trim().is_empty() && text != &ws.project.protocol_text
                }
                Import::Calibration(_) => state.shared_report.is_some(),
                _ => false,
            }
        {
            state.transfer = TransferState::Replace(import);
            cx.notify();
            return;
        }
        match import {
            Import::Protocol(text) => {
                let input = state.protocol.protocol.clone();
                if self
                    .saved(self.store.update_project_protocol(&project, &text), cx)
                    .is_none()
                {
                    return;
                }
                if let Some(ws) = &mut self.workspace {
                    ws.project.protocol_text.clone_from(&text);
                }
                if let Some(listed) = self.projects.iter_mut().find(|p| p.id == project) {
                    listed.protocol_text.clone_from(&text);
                }
                input.update(cx, |input, cx| input.set_value(text, window, cx));
                self.switch_project_tab(ProjectTab::Protocol, window, cx);
                self.notice("Protocol imported", cx);
            }
            Import::Criteria(rows) => {
                let Some(added) = self.saved(self.store.import_criteria(&project, rows), cx) else {
                    return;
                };
                let count = added.len();
                if let Some(ws) = &mut self.workspace {
                    ws.criteria.extend(added);
                }
                self.switch_project_tab(ProjectTab::Protocol, window, cx);
                self.notice(
                    match count {
                        0 => "No new criteria".into(),
                        1 => "Added one criterion".into(),
                        n => format!("Added {n} criteria"),
                    },
                    cx,
                );
            }
            Import::Flags(set) => {
                self.switch_project_tab(ProjectTab::Flags, window, cx);
                self.merge_flags(set, cx);
            }
            Import::Calibration(report) => {
                if self
                    .saved(
                        self.store.save_shared_calibration(&project, Some(&report)),
                        cx,
                    )
                    .is_none()
                {
                    return;
                }
                if let ActiveModal::Project(s) = &mut self.modal {
                    s.shared_report = Some(report);
                }
                self.switch_project_tab(ProjectTab::Calibration, window, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn render_shared_report(
        &self,
        report: &SharedCalibration,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let evaluated =
            report.agreements as usize + report.missed_includes.len() + report.false_includes.len();
        let mut summary = div()
            .rounded(px(12.))
            .bg(t.card_bg)
            .p(px(14.))
            .mb(px(18.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .text_size(crate::ui::ui_px(12.5))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(format!("Imported from {}", report.project)),
                    )
                    .child(
                        icon_button(
                            "remove-shared-report",
                            IconName::Close,
                            "Remove imported report",
                            t,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            let Some(ws) = &this.workspace else {
                                return;
                            };
                            if this
                                .saved(this.store.save_shared_calibration(&ws.project.id, None), cx)
                                .is_some()
                                && let ActiveModal::Project(state) = &mut this.modal
                            {
                                state.shared_report = None;
                                cx.notify();
                            }
                        })),
                    ),
            )
            .child(format!(
                "{} agreements on {evaluated} papers. {} marked unsure.",
                report.agreements, report.unsure
            ));
        for (title, items) in [
            ("Reviewer included, AI excluded", &report.missed_includes),
            ("Reviewer excluded, AI included", &report.false_includes),
        ] {
            if !items.is_empty() {
                summary = summary.child(section(title)).children(
                    items
                        .iter()
                        .map(|s| div().text_color(t.text_secondary).child(s.clone())),
                );
            }
        }
        for d in &report.drifts {
            summary = summary.child(
                div()
                    .flex()
                    .justify_between()
                    .child(div().flex_1().child(d.criterion.clone()))
                    .child(format!(
                        "Too strict on {}, too lenient on {}",
                        d.too_strict, d.too_lenient
                    )),
            );
        }
        summary.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use locus_core::{CriterionKind, FlagPolarity, LocusStore};

    #[test]
    fn sections_round_trip_without_local_ids_or_cross_section_imports() {
        let db = LocusStore::open_in_memory().unwrap();
        let a = db
            .create_project("Team A", "Review randomized studies.")
            .unwrap();
        let b = db.create_project("Team B", "Existing text").unwrap();
        let original = db
            .add_criterion_with_options(
                &a.id,
                "Setting",
                "",
                CriterionKind::OneOf,
                &["Clinic".into(), "Hospital".into()],
                true,
            )
            .unwrap();
        let current = db
            .add_criterion(&b.id, "Design", "", CriterionKind::Inclusion, true)
            .unwrap();
        db.add_keyword_flags(&a.id, FlagPolarity::Negative, &["case report".into()])
            .unwrap();
        let ws = Workspace::load(&db, a, None).unwrap();
        for section in Section::ALL {
            let text = section.export(&ws).unwrap();
            assert!(!text.contains(&ws.project.id));
            for other in Section::ALL {
                if section as usize != other as usize {
                    assert!(other.parse(&text).is_err());
                }
            }
            for _ in 0..2 {
                match section.parse(&text).unwrap() {
                    Import::Protocol(protocol) => assert_eq!(protocol, ws.project.protocol_text),
                    Import::Criteria(rows) => {
                        db.import_criteria(&b.id, rows).unwrap();
                    }
                    Import::Flags(set) => {
                        db.import_flags(&b.id, set).unwrap();
                    }
                    Import::Calibration(report) => {
                        db.save_shared_calibration(&b.id, Some(&report)).unwrap()
                    }
                }
            }
        }
        let rows = db.list_criteria(&b.id).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0], current);
        assert_ne!(rows[1].id, original.id);
        assert_eq!(rows[1].options, original.options);
        assert!(rows[1].approved);
        let flags = db.list_flags(&b.id).unwrap();
        assert_eq!(flags.len(), 1);
        assert_eq!(flags[0].terms, ["case report"]);
        assert_eq!(
            db.shared_calibration(&b.id).unwrap().unwrap().project,
            "Team A"
        );
        db.delete_project(&b.id).unwrap();
        assert!(db.shared_calibration(&b.id).unwrap().is_none());
    }

    #[test]
    fn invalid_section_rolls_back_every_row() {
        let db = LocusStore::open_in_memory().unwrap();
        let p = db.create_project("Team", "").unwrap();
        let Import::Criteria(rows)=Section::Criteria.parse(r#"{"criteria":[{"title":"Trial","kind":"inclusion"},{"title":"Site","kind":"one_of"}]}"#).unwrap() else{panic!()};
        assert!(db.import_criteria(&p.id, rows).is_err());
        assert!(db.list_criteria(&p.id).unwrap().is_empty());
        let Import::Flags(set) = Section::Flags
            .parse(r#"{"include":["trial"],"exclude":[" "],"neutral":[]}"#)
            .unwrap()
        else {
            panic!()
        };
        assert!(db.import_flags(&p.id, set).is_err());
        assert!(db.list_flags(&p.id).unwrap().is_empty());
        assert!(Section::Protocol.parse(r#"{"protocol":"  "}"#).is_err());
    }
}
