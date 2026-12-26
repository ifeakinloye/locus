//! The reviewer's own note about a paper, shown under its criteria and exported with it.

use gpui::{
    AnyElement, AppContext, Context, Entity, Focusable, InteractiveElement, IntoElement,
    ParentElement, StatefulInteractiveElement, Styled, Subscription, Window, div, px,
};
use gpui_component::input::{InputEvent, Textarea, TextareaState};

use crate::app::LocusApp;
use crate::cli::RightTab;
use crate::theme::Palette;
use crate::ui::{add_button, field, tooltip};
use crate::workspace::PaperEntry;

pub struct NoteEditor {
    paper_id: String,
    pub input: Entity<TextareaState>,
    _events: Subscription,
}

impl LocusApp {
    pub fn edit_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_note(cx);
        let Some(entry) = self.current() else {
            return;
        };
        let paper_id = entry.paper.id.clone();
        let note = entry.paper.user_note.clone().unwrap_or_default();
        // The editor is drawn only under the criteria.
        self.show_tab(RightTab::Criteria, cx);
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 5)
                .submit_on_enter(true)
                .placeholder("Add a note")
                .default_value(note)
        });
        let events = cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { shift: false, .. } => {
                this.focus_handle.focus(window, cx);
                this.commit_note(cx);
            }
            InputEvent::Blur => this.commit_note(cx),
            _ => {}
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        self.note_editor = Some(NoteEditor {
            paper_id,
            input,
            _events: events,
        });
        cx.notify();
    }

    /// Open a paper with its note ready to type in.
    pub fn write_note_for(&mut self, paper_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self
            .workspace
            .as_ref()
            .and_then(|ws| ws.papers.iter().position(|e| e.paper.id == paper_id))
        else {
            return;
        };
        self.commit_note(cx);
        self.select_paper(idx, cx);
        if self.right_sidebar_hidden {
            self.toggle_right_sidebar(cx);
        }
        self.edit_note(window, cx);
    }

    /// Save the note being written and close its editor. A note that can't be saved stays open.
    pub fn commit_note(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.note_editor.take() else {
            return;
        };
        cx.notify();
        let typed = editor.input.read(cx).value().trim().to_string();
        let Some(entry) = self.paper_mut(&editor.paper_id) else {
            return;
        };
        let mut new = entry.reviewer_decision();
        let note = (!typed.is_empty()).then_some(typed);
        if new.note == note {
            return;
        }
        new.note = note;
        if !self.write_decision(&editor.paper_id, new, cx) {
            self.note_editor = Some(editor);
        }
    }

    pub fn is_writing_note(&self, window: &Window, cx: &Context<Self>) -> bool {
        self.note_editor
            .as_ref()
            .is_some_and(|editor| editor.input.read(cx).focus_handle(cx).is_focused(window))
    }

    pub fn render_note(
        &self,
        entry: &PaperEntry,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let row = div().flex_shrink_0().px(px(6.)).pt(px(4.)).pb(px(4.));
        if let Some(editor) = &self.note_editor {
            return row
                .child(
                    field(t).py(px(3.)).child(
                        Textarea::new(&editor.input)
                            .appearance(false)
                            .w_full()
                            .text_size(crate::ui::ui_px(12.5)),
                    ),
                )
                .into_any_element();
        }
        let edit = cx.listener(|this, _, window, cx| this.edit_note(window, cx));
        match &entry.paper.user_note {
            None => row
                .flex()
                .child(
                    add_button("add-note", "Add note", t)
                        .tooltip(tooltip("Add a note to this paper, included in exports"))
                        .on_click(edit),
                )
                .into_any_element(),
            Some(note) => row
                .child(
                    div()
                        .id("note")
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(9.))
                        .cursor_pointer()
                        .hover(move |s| s.bg(t.hover_fill))
                        .tooltip(tooltip("Edit your note"))
                        .on_click(edit)
                        .child(
                            div()
                                .text_size(crate::ui::ui_px(12.5))
                                .line_height(crate::ui::ui_px(18.))
                                .text_color(t.text_secondary)
                                .line_clamp(4)
                                .child(note.clone()),
                        ),
                )
                .into_any_element(),
        }
    }
}
