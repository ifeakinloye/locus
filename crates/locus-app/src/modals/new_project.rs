use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, StatefulInteractiveElement, Styled, Window,
    div, px,
};
use gpui_component::input::Textarea;

use super::{ActiveModal, ProjectModalState};
use crate::app::LocusApp;
use crate::theme::Palette;
use crate::ui::{ButtonKind, PROJECT_ICON_PREFIX, PROJECT_ICONS, button, field};

pub const DEFAULT_PROJECT_ICON: &str = "icon:microscope";

fn tokenize(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if ch.is_ascii_alphabetic() || ch == '-' {
            current.push(ch.to_ascii_lowercase());
        } else if !current.is_empty() {
            let trimmed = current.trim_matches('-');
            if !trimmed.is_empty() {
                words.push(trimmed.to_string());
            }
            current.clear();
        }
    }
    let trimmed = current.trim_matches('-');
    if !trimmed.is_empty() {
        words.push(trimmed.to_string());
    }
    words
}

/// Score Lucide project icons against keywords in the project's name and protocol text.
pub fn auto_pick_icons(name: &str, protocol: &str) -> Vec<String> {
    let name_words = tokenize(name);
    let body_words = tokenize(protocol);
    let mut scored: Vec<(&'static str, usize, usize)> = PROJECT_ICONS
        .iter()
        .enumerate()
        .filter_map(|(idx, entry)| {
            let keywords: Vec<&str> = entry.keywords.split_whitespace().collect();
            let hit = |word: &str| {
                keywords.iter().any(|&kw| {
                    word == kw
                        || (kw.len() > 4 && word.starts_with(kw))
                        || (word.len() > 4 && kw.starts_with(word))
                })
            };
            let name_hits = name_words.iter().filter(|w| hit(w)).count();
            let body_hits = body_words.iter().filter(|w| hit(w)).count();
            let score = name_hits * 5 + body_hits.min(4);
            (score > 0).then_some((entry.slug, score, idx))
        })
        .collect();
    scored.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.2.cmp(&b.2)));
    scored
        .into_iter()
        .map(|(slug, _, _)| format!("{PROJECT_ICON_PREFIX}{slug}"))
        .collect()
}

pub fn default_icon_for(name: &str, protocol: &str) -> String {
    auto_pick_icons(name, protocol)
        .into_iter()
        .next()
        .unwrap_or_else(|| DEFAULT_PROJECT_ICON.to_string())
}

impl LocusApp {
    pub(super) fn submit_new_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ActiveModal::Project(state) = &self.modal else {
            return;
        };
        if !state.is_new {
            return;
        }
        let name_input = state.name.clone();
        let name = name_input.read(cx).value().trim().to_string();
        let protocol = state.protocol.protocol.read(cx).value().to_string();
        let symbol = if state.emoji_auto {
            default_icon_for(&name, &protocol)
        } else {
            state.emoji.clone()
        };
        if name.is_empty() {
            name_input.update(cx, |input, cx| input.focus(window, cx));
        } else if self.create_project(&name, &protocol, cx) {
            self.apply_project_symbol(&symbol, cx);
            self.close_modal(window, cx);
        }
    }

    pub(super) fn render_new_project_body(
        &self,
        state: &ProjectModalState,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let named = !state.name.read(cx).value().trim().is_empty();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                field(t)
                    .bg(t.card_bg)
                    .flex_1()
                    .min_h(px(140.))
                    .py(px(6.))
                    .child(
                        Textarea::new(&state.protocol.protocol)
                            .appearance(false)
                            .h_full()
                            .w_full()
                            .text_size(crate::ui::ui_px(12.5)),
                    ),
            )
            .child(
                div().flex_shrink_0().flex().justify_end().child(
                    button("create-project", "Create project", ButtonKind::Primary, t)
                        .when(!named, |b| b.opacity(0.4))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.submit_new_project(window, cx);
                        })),
                ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_pick_scores_name_higher_than_protocol_and_returns_icon_slugs() {
        let matches = auto_pick_icons(
            "Pediatric Sleep CBT",
            "Randomized trials of insomnia therapy in children with heart monitoring",
        );
        assert!(matches.iter().all(|s| s.starts_with(PROJECT_ICON_PREFIX)));
        assert!(matches.iter().any(|s| s == "icon:bed"));
        assert!(matches.iter().any(|s| s == "icon:baby"));
        assert_eq!(default_icon_for("Zzz", ""), DEFAULT_PROJECT_ICON);
    }
}
