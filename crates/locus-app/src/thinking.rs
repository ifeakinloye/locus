//! What a model is doing while it works, as short steps in place of its raw reasoning.

use gpui::SharedString;
use locus_ai::StreamEvent;

use crate::workspace::{ThinkingKind, ThinkingStep};

/// The longest detail line a step keeps.
const DETAIL_CHARS: usize = 80;
/// The longest heading taken as a step's title.
const TITLE_CHARS: usize = 60;

/// One change to the list of steps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepUpdate {
    /// Something new has begun.
    Start(ThinkingStep),
    /// Progress on the open step with this title, which begins if there is none.
    Upsert(ThinkingStep),
    /// The oldest open step with this title is done.
    Finish { title: String },
    /// The latest line of reasoning from one model.
    Detail {
        source: Option<SharedString>,
        text: String,
    },
}

/// Reads one model's stream. `source` names the model when two are reading at once.
pub struct ThinkingReader {
    source: Option<SharedString>,
    /// Reasoning that has not reached the end of its sentence or line.
    unfinished: String,
}

impl ThinkingReader {
    pub fn new(source: Option<SharedString>) -> Self {
        Self {
            source,
            unfinished: String::new(),
        }
    }

    pub fn read(&mut self, event: &StreamEvent) -> Vec<StepUpdate> {
        match event {
            StreamEvent::ToolStart { name, summary } => {
                self.unfinished.clear();
                let (kind, title) = tool(name, summary);
                let detail = match kind {
                    // The summary is `Checking a quote: "..."`.
                    ThinkingKind::Quote => summary
                        .split_once('"')
                        .map(|(_, quote)| quote.trim_end_matches('"'))
                        .map(|quote| format!("\"{}\"", short(quote, DETAIL_CHARS))),
                    ThinkingKind::Criterion => Some(short(
                        summary.strip_prefix("Assessing ").unwrap_or(summary),
                        DETAIL_CHARS,
                    )),
                    _ => None,
                };
                vec![StepUpdate::Start(ThinkingStep {
                    kind,
                    source: self.source.clone(),
                    title: self.titled(title),
                    detail,
                    done: false,
                })]
            }
            StreamEvent::ToolEnd { name, .. } => vec![StepUpdate::Finish {
                title: self.titled(tool(name, name).1),
            }],
            StreamEvent::ThinkingDelta { text } => self.reason(text),
            _ => Vec::new(),
        }
    }

    fn titled(&self, title: &str) -> String {
        match &self.source {
            Some(source) => format!("{source}: {title}"),
            None => title.to_string(),
        }
    }

    /// Headings become steps. Other lines only replace the detail under the latest one.
    fn reason(&mut self, delta: &str) -> Vec<StepUpdate> {
        self.unfinished.push_str(delta);
        let mut updates = Vec::new();
        while let Some(end) = sentence_end(&self.unfinished) {
            let line: String = self.unfinished.drain(..end).collect();
            updates.extend(self.line(&line));
        }
        // A bold heading is whole before the line break after it arrives.
        if is_bold_heading(self.unfinished.trim()) {
            let line = std::mem::take(&mut self.unfinished);
            updates.extend(self.line(&line));
        }
        updates
    }

    fn line(&self, line: &str) -> Option<StepUpdate> {
        let line = line.trim();
        let heading = line.starts_with('#') || is_bold_heading(line);
        let text = short(line, if heading { TITLE_CHARS } else { DETAIL_CHARS });
        if text.is_empty() {
            return None;
        }
        Some(if heading {
            StepUpdate::Start(ThinkingStep {
                kind: ThinkingKind::Note,
                source: self.source.clone(),
                title: self.titled(&text),
                detail: None,
                done: false,
            })
        } else {
            StepUpdate::Detail {
                source: self.source.clone(),
                text,
            }
        })
    }
}

/// The kind and title of the step a tool call shows as.
fn tool<'a>(name: &str, summary: &'a str) -> (ThinkingKind, &'a str) {
    match name {
        "cite" => (ThinkingKind::Quote, "Checking quote"),
        "record_criterion" => (ThinkingKind::Criterion, "Recording criterion"),
        "recommend_decision" => (ThinkingKind::Decision, "Recommending decision"),
        "propose_decision_change" => (ThinkingKind::Decision, "Proposing decision change"),
        _ => (ThinkingKind::Reading, summary),
    }
}

/// What is happening now in a few words, for where only one step fits.
pub fn live_title(steps: &[ThinkingStep]) -> String {
    let current = steps.iter().rev().find(|s| !s.done).or(steps.last());
    // With two screeners every title starts with the model's name, which there is no room for.
    let title = current.map_or("", |step| {
        let raw = step.title.as_str();
        match &step.source {
            Some(source) => raw
                .strip_prefix(source.as_ref())
                .and_then(|rest| rest.strip_prefix(": "))
                .unwrap_or(raw),
            None => raw,
        }
    });
    match title {
        "" | "Thinking" => "Analyzing".to_string(),
        "Reading the paper" => "Reading paper".to_string(),
        _ => title.to_string(),
    }
}

/// A step for work done before the model starts.
pub fn reading(title: &str, detail: Option<String>) -> ThinkingStep {
    ThinkingStep {
        kind: ThinkingKind::Reading,
        source: None,
        title: title.to_string(),
        detail,
        done: false,
    }
}

pub fn apply_step(steps: &mut Vec<ThinkingStep>, update: StepUpdate) {
    match update {
        StepUpdate::Start(step) => start(steps, step),
        StepUpdate::Upsert(step) => {
            match steps.iter_mut().find(|s| !s.done && s.title == step.title) {
                Some(open) => open.detail = step.detail,
                None => start(steps, step),
            }
        }
        StepUpdate::Finish { title } => {
            if let Some(open) = steps.iter_mut().find(|s| !s.done && s.title == title) {
                open.done = true;
            }
        }
        StepUpdate::Detail { source, text } => {
            let mine = |s: &ThinkingStep| {
                !s.done && s.kind == ThinkingKind::Note && s.source == source
            };
            match steps.iter_mut().rev().find(|s| mine(s)) {
                Some(open) => open.detail = Some(text),
                None => {
                    let title = match &source {
                        Some(source) => format!("{source}: Thinking"),
                        None => "Thinking".to_string(),
                    };
                    start(
                        steps,
                        ThinkingStep {
                            kind: ThinkingKind::Note,
                            source,
                            title,
                            detail: Some(text),
                            done: false,
                        },
                    );
                }
            }
        }
    }
}

/// Reading and reasoning are over once something else begins for the same screener.
fn start(steps: &mut Vec<ThinkingStep>, step: ThinkingStep) {
    for open in steps.iter_mut().filter(|s| {
        matches!(s.kind, ThinkingKind::Reading | ThinkingKind::Note)
            && (s.source == step.source || (s.kind == ThinkingKind::Reading && s.source.is_none()))
    }) {
        open.done = true;
    }
    steps.push(step);
}

/// Where the first whole sentence or line of `text` ends.
fn sentence_end(text: &str) -> Option<usize> {
    let line = text.find('\n').map(|at| at + 1);
    let sentence = text.find(". ").map(|at| at + 2);
    match (line, sentence) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

fn is_bold_heading(line: &str) -> bool {
    line.len() > 4 && line.starts_with("**") && line.ends_with("**")
}

/// One line without Markdown marks, cut at a word if it is long.
fn short(text: &str, limit: usize) -> String {
    let plain = text
        .trim_start_matches(['#', '-', '*', ' '])
        .replace(['*', '`'], "");
    let line = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= limit {
        return line;
    }
    let cut: String = line.chars().take(limit).collect();
    let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(head, _)| head);
    format!("{cut}\u{2026}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start(name: &str, summary: &str) -> StreamEvent {
        StreamEvent::ToolStart {
            name: name.into(),
            summary: summary.into(),
        }
    }

    fn end(name: &str) -> StreamEvent {
        StreamEvent::ToolEnd {
            name: name.into(),
            ok: true,
        }
    }

    fn thought(text: &str) -> StreamEvent {
        StreamEvent::ThinkingDelta { text: text.into() }
    }

    fn run(
        steps: &mut Vec<ThinkingStep>,
        reader: &mut ThinkingReader,
        events: impl IntoIterator<Item = StreamEvent>,
    ) {
        for event in events {
            for update in reader.read(&event) {
                apply_step(steps, update);
            }
        }
    }

    #[test]
    fn tool_calls_open_steps_and_close_them() {
        let mut steps = vec![reading("Reading the paper", None)];
        let mut reader = ThinkingReader::new(None);
        run(
            &mut steps,
            &mut reader,
            [start(
                "cite",
                "Checking a quote: \"Participants aged 18 to 64\"",
            )],
        );
        assert!(steps[0].done, "reading is over once the model acts");
        assert_eq!(steps[1].kind, ThinkingKind::Quote);
        assert_eq!(steps[1].title, "Checking quote");
        assert_eq!(
            steps[1].detail.as_deref(),
            Some("\"Participants aged 18 to 64\"")
        );
        assert!(!steps[1].done);

        run(
            &mut steps,
            &mut reader,
            [
                end("cite"),
                start("record_criterion", "Assessing Adolescent population"),
            ],
        );
        assert!(steps[1].done && !steps[2].done);
        assert_eq!(
            steps[2].label(),
            "Recording criterion: Adolescent population"
        );
    }

    #[test]
    fn reasoning_shows_as_short_lines() {
        let mut steps = Vec::new();
        let mut reader = ThinkingReader::new(None);
        run(&mut steps, &mut reader, [thought("The trial enrolled")]);
        assert!(steps.is_empty(), "half a sentence says nothing yet");

        let long = " adults. It then randomised them in a way described at great length, \
                    with several clauses that no one could scan while waiting for an answer.\n";
        run(&mut steps, &mut reader, [thought(long)]);
        assert_eq!(steps.len(), 1);
        let detail = steps[0].detail.clone().unwrap();
        assert!(detail.starts_with("It then randomised") && detail.ends_with('\u{2026}'));
        assert!(detail.chars().count() <= DETAIL_CHARS + 1);

        run(&mut steps, &mut reader, [thought("**Checking outcomes**")]);
        assert!(steps[0].done);
        assert_eq!(steps[1].title, "Checking outcomes");
    }

    #[test]
    fn the_live_title_is_the_open_step_in_a_few_words() {
        assert_eq!(live_title(&[]), "Analyzing");
        let mut steps = vec![reading("Reading the paper", None)];
        assert_eq!(live_title(&steps), "Reading paper");

        let mut claude = ThinkingReader::new(Some("Claude".into()));
        run(&mut steps, &mut claude, [thought("A first thought. ")]);
        assert_eq!(live_title(&steps), "Analyzing");

        run(
            &mut steps,
            &mut claude,
            [start("cite", "Checking a quote: \"a\"")],
        );
        assert_eq!(live_title(&steps), "Checking quote");
    }

    #[test]
    fn two_screeners_keep_their_own_steps() {
        let mut steps = Vec::new();
        let mut claude = ThinkingReader::new(Some("Claude".into()));
        let mut codex = ThinkingReader::new(Some("Codex".into()));
        run(
            &mut steps,
            &mut claude,
            [start("cite", "Checking a quote: \"a\"")],
        );
        run(
            &mut steps,
            &mut codex,
            [start("cite", "Checking a quote: \"b\"")],
        );
        run(&mut steps, &mut codex, [end("cite")]);
        assert!(!steps[0].done && steps[1].done);
    }

    #[test]
    fn two_antigravity_models_keep_separate_steps() {
        let mut steps = Vec::new();
        let mut helium = ThinkingReader::new(Some("Gemini Helium".into()));
        let mut neon = ThinkingReader::new(Some("Gemini 4 Neon".into()));

        run(
            &mut steps,
            &mut helium,
            [thought("Checking participants. ")],
        );
        run(&mut steps, &mut neon, [thought("Checking design. ")]);
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].source.as_deref(), Some("Gemini Helium"));
        assert_eq!(steps[1].source.as_deref(), Some("Gemini 4 Neon"));
        assert!(!steps[0].done && !steps[1].done);

        // A new line of reasoning from Helium updates only Helium's open note.
        run(&mut steps, &mut helium, [thought("Found 120 adults. ")]);
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].detail.as_deref(), Some("Found 120 adults."));
        assert_eq!(steps[1].detail.as_deref(), Some("Checking design."));

        // Starting a tool call for Helium closes Helium's note, leaving Neon's open.
        run(
            &mut steps,
            &mut helium,
            [start("cite", "Checking a quote: \"aged 18\"")],
        );
        assert!(steps[0].done);
        assert!(!steps[1].done);
        assert!(!steps[2].done);
        assert_eq!(live_title(&steps), "Checking quote");
    }
}
