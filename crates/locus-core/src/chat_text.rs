//! The small part of Markdown that chat answers use, and their inline citation markers.

/// A run of one line of an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Inline {
    Text {
        text: String,
        bold: bool,
        italic: bool,
        code: bool,
    },
    /// The citation ids of one marker, such as `[cit_1, cit_2]`.
    Cite(Vec<String>),
}

#[derive(Copy, Clone, Default)]
struct Style {
    bold: bool,
    italic: bool,
}

/// One entry per line. List markers become bullets and headings become bold.
pub fn parse_chat_markdown(text: &str) -> Vec<Vec<Inline>> {
    without_partial_marker(text.trim_end())
        .lines()
        .map(|line| {
            let mut out = Vec::new();
            let body = line.trim_start();
            let heading = body.trim_start_matches('#');
            if heading.len() < body.len() && heading.starts_with(' ') {
                let style = Style {
                    bold: true,
                    italic: false,
                };
                parse_line(heading.trim(), style, &mut out);
            } else if let Some(item) = body.strip_prefix("- ").or_else(|| body.strip_prefix("* ")) {
                push_text(&mut out, "• ", Style::default(), false);
                parse_line(item, Style::default(), &mut out);
            } else {
                parse_line(line, Style::default(), &mut out);
            }
            out
        })
        .collect()
}

/// An earlier answer as the model should see it again. Its citation ids are no longer valid.
pub fn strip_citation_markers(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('[') {
        out.push_str(&rest[..at]);
        match citation_marker(&rest[at..]) {
            Some((_, len)) => {
                out.truncate(out.trim_end_matches(' ').len());
                rest = &rest[at + len..];
            }
            None => {
                out.push('[');
                rest = &rest[at + 1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// A marker still being streamed is hidden until it closes.
fn without_partial_marker(text: &str) -> &str {
    let Some(at) = text.rfind('[') else {
        return text;
    };
    let tail = &text[at..];
    let partial = ["[cit_", "[citation_"].iter().any(|prefix| {
        prefix.starts_with(tail) || (tail.starts_with(prefix) && !tail.contains(']'))
    });
    if partial { &text[..at] } else { text }
}

/// The ids and byte length of a marker at the start of `text`.
fn citation_marker(text: &str) -> Option<(Vec<String>, usize)> {
    let end = text.strip_prefix('[')?.find(']')? + 1;
    let ids: Vec<String> = text[1..end]
        .split([',', ';', ' '])
        .filter(|id| !id.is_empty())
        .map(|id| id.replacen("citation_", "cit_", 1))
        .collect();
    let valid = |id: &String| {
        id.strip_prefix("cit_")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    (!ids.is_empty() && ids.iter().all(valid)).then_some((ids, end + 1))
}

/// Where `delimiter` closes a span opened at the start of `text`, if it does.
fn closing(text: &str, delimiter: &str) -> Option<usize> {
    let inner = text.strip_prefix(delimiter)?;
    if inner.starts_with(char::is_whitespace) {
        return None;
    }
    inner.match_indices(delimiter).find_map(|(at, _)| {
        let before = inner[..at].chars().next_back()?;
        let after = inner[at + delimiter.len()..].chars().next();
        let mark = delimiter.chars().next();
        // A single mark must not close on half of a double one.
        let doubled = delimiter.len() == 1 && (Some(before) == mark || after == mark);
        let inside_word = delimiter.starts_with('_') && after.is_some_and(char::is_alphanumeric);
        (!before.is_whitespace() && !doubled && !inside_word).then_some(at)
    })
}

fn push_text(out: &mut Vec<Inline>, new: &str, style: Style, is_code: bool) {
    if new.is_empty() {
        return;
    }
    if let Some(Inline::Text {
        text,
        bold,
        italic,
        code,
    }) = out.last_mut()
        && (*bold, *italic, *code) == (style.bold, style.italic, is_code)
    {
        text.push_str(new);
        return;
    }
    out.push(Inline::Text {
        text: new.into(),
        bold: style.bold,
        italic: style.italic,
        code: is_code,
    });
}

fn parse_line(line: &str, style: Style, out: &mut Vec<Inline>) {
    let mut at = 0;
    let mut plain = 0;
    'scan: while at < line.len() {
        let rest = &line[at..];
        if let Some((ids, len)) = citation_marker(rest) {
            push_text(out, &line[plain..at], style, false);
            out.push(Inline::Cite(ids));
            at += len;
            plain = at;
            continue;
        }
        if let Some(end) = closing(rest, "`") {
            push_text(out, &line[plain..at], style, false);
            push_text(out, &rest[1..=end], style, true);
            at += end + 2;
            plain = at;
            continue;
        }
        let in_word = line[..at]
            .chars()
            .next_back()
            .is_some_and(char::is_alphanumeric);
        for delimiter in ["**", "__", "*", "_"] {
            if delimiter.starts_with('_') && in_word {
                continue;
            }
            if let Some(end) = closing(rest, delimiter) {
                push_text(out, &line[plain..at], style, false);
                let mut inner = style;
                if delimiter.len() == 2 {
                    inner.bold = true;
                } else {
                    inner.italic = true;
                }
                let len = delimiter.len();
                parse_line(&rest[len..len + end], inner, out);
                at += end + 2 * len;
                plain = at;
                continue 'scan;
            }
        }
        // An unmatched double mark stays whole, so its second half opens nothing.
        at += if rest.starts_with("**") || rest.starts_with("__") {
            2
        } else {
            rest.chars().next().map_or(1, char::len_utf8)
        };
    }
    push_text(out, &line[plain..], style, false);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str, bold: bool, italic: bool) -> Inline {
        Inline::Text {
            text: text.into(),
            bold,
            italic,
            code: false,
        }
    }

    #[test]
    fn reads_emphasis_and_markers() {
        assert_eq!(
            parse_chat_markdown("[citation_1]"),
            parse_chat_markdown("[cit_1]")
        );
        let line = &parse_chat_markdown("In **India**, *not* China [cit_1].")[0];
        assert_eq!(
            line,
            &[
                run("In ", false, false),
                run("India", true, false),
                run(", ", false, false),
                run("not", false, true),
                run(" China ", false, false),
                Inline::Cite(vec!["cit_1".into()]),
                run(".", false, false),
            ]
        );
    }

    #[test]
    fn leaves_ordinary_marks_alone() {
        for text in ["2 * 3 * 4", "snake_case_name", "**open", "[1] and [note]"] {
            assert_eq!(parse_chat_markdown(text)[0], [run(text, false, false)]);
        }
    }

    #[test]
    fn hides_streaming_markers_and_strips_old_ones() {
        assert_eq!(
            parse_chat_markdown("Yes [cit_")[0],
            [run("Yes ", false, false)]
        );
        assert_eq!(
            strip_citation_markers("In India [cit_1, cit_2]. See [1]."),
            "In India. See [1]."
        );
    }
}
