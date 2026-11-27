//! Markdown made easy in the text view: bold looks bold while its `**` fade
//! out, and buttons or shortcuts write the Markdown, so nobody has to type
//! asterisks.

use std::ops::Range;
use std::sync::Arc;

use iced::advanced::text::highlighter::Format;
use iced::font::{Style, Weight};
use iced::widget::text::Highlighter;
use iced::widget::text_editor::{Action, Content, Cursor, Edit, Motion, Position};
use iced::{Font, Theme};

/// How a piece of a line looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// Markdown signs (`#`, `>`...), faded.
    Marker,
    /// The faded signs around bold, italic and code text. They use the same
    /// font as the text they wrap: cosmic-text 0.15 draws a plain-ASCII word
    /// (`**day**`) all in the font of its first character.
    BoldMarker,
    ItalicMarker,
    CodeMarker,
    Heading,
    Bold,
    Italic,
    Code,
    Link,
    Photo,
    Quote,
    List,
}

/// Styles Markdown line by line. Remembers, for every line it reached,
/// whether that line starts inside a ``` code block.
pub struct MarkdownLook {
    in_code: Vec<bool>,
    line: usize,
}

impl Highlighter for MarkdownLook {
    type Settings = ();
    type Highlight = Look;
    type Iterator<'a> = std::vec::IntoIter<(Range<usize>, Look)>;

    fn new(_settings: &Self::Settings) -> Self {
        Self {
            in_code: vec![false],
            line: 0,
        }
    }

    fn update(&mut self, _settings: &Self::Settings) {}

    fn change_line(&mut self, line: usize) {
        if line < self.line {
            self.line = line;
            self.in_code.truncate(line + 1);
        }
    }

    fn highlight_line(&mut self, text: &str) -> Self::Iterator<'_> {
        let (looks, in_code_after) = line_looks(text, self.in_code[self.line]);
        self.line += 1;
        self.in_code.truncate(self.line);
        self.in_code.push(in_code_after);
        looks.into_iter()
    }

    fn current_line(&self) -> usize {
        self.line
    }
}

/// The looks of one line, and whether a code block is open after it.
pub fn line_looks(line: &str, in_code: bool) -> (Vec<(Range<usize>, Look)>, bool) {
    let whole = |look| vec![(0..line.len(), look)];
    if line.trim_start().starts_with("```") {
        return (whole(Look::Code), !in_code);
    }
    if in_code {
        return (whole(Look::Code), true);
    }
    let mut looks = Vec::new();
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) && line[hashes..].starts_with(' ') {
        looks.push((0..hashes, Look::Marker));
        looks.push((hashes..line.len(), Look::Heading));
        return (looks, false);
    }
    let indent = line.len() - line.trim_start().len();
    let rest = &line[indent..];
    if rest.starts_with("> ") || rest == ">" {
        looks.push((indent..indent + 1, Look::Marker));
        looks.push((indent + 1..line.len(), Look::Quote));
        return (looks, false);
    }
    let mut start = indent;
    if let Some(marker) = list_marker(rest) {
        looks.push((indent..indent + marker, Look::List));
        start += marker;
    }
    inline_looks(line, start, &mut looks);
    (looks, false)
}

/// Length of a list marker at the start of `text` (`- `, `* `, `+ `, `1. `),
/// with a checkbox (`[ ] `, `[x] `) after it if there is one.
fn list_marker(text: &str) -> Option<usize> {
    let bullet = if ["- ", "* ", "+ "].iter().any(|m| text.starts_with(m)) {
        2
    } else {
        let digits = text.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 || !text[digits..].starts_with(". ") {
            return None;
        }
        digits + 2
    };
    let checkbox = ["[ ] ", "[x] ", "[X] "]
        .iter()
        .any(|c| text[bullet..].starts_with(c));
    Some(if checkbox { bullet + 4 } else { bullet })
}

/// Bold, italic, code, links and photos inside a line, from byte `start`.
fn inline_looks(line: &str, start: usize, looks: &mut Vec<(Range<usize>, Look)>) {
    const MARKS: [(&str, Look, Look); 5] = [
        ("**", Look::Bold, Look::BoldMarker),
        ("__", Look::Bold, Look::BoldMarker),
        ("`", Look::Code, Look::CodeMarker),
        ("*", Look::Italic, Look::ItalicMarker),
        ("_", Look::Italic, Look::ItalicMarker),
    ];
    let mut i = start;
    'scan: while i < line.len() {
        let rest = &line[i..];
        if let Some(end) = link_end(rest) {
            let look = if rest.starts_with('!') {
                Look::Photo
            } else {
                Look::Link
            };
            looks.push((i..i + end, look));
            i += end;
            continue;
        }
        for (mark, look, marker) in MARKS {
            // `_` only counts at the start of a word, so snake_case stays plain.
            let inside_word = line[..i]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric);
            if !rest.starts_with(mark) || (mark.starts_with('_') && inside_word) {
                continue;
            }
            let inner = i + mark.len();
            let Some(length) = line[inner..].find(mark).filter(|&length| length > 0) else {
                continue;
            };
            let close = inner + length;
            looks.push((i..inner, marker));
            looks.push((inner..close, look));
            looks.push((close..close + mark.len(), marker));
            i = close + mark.len();
            continue 'scan;
        }
        i += rest.chars().next().map_or(1, char::len_utf8);
    }
}

/// Length of `[text](target)` or `![text](target)` at the start of `text`.
fn link_end(text: &str) -> Option<usize> {
    let open = if text.starts_with("![") {
        2
    } else if text.starts_with('[') {
        1
    } else {
        return None;
    };
    let middle = open + text[open..].find("](")?;
    let close = middle + 2 + text[middle + 2..].find(')')?;
    Some(close + 1)
}

/// Colors and fonts for each look.
pub fn format(look: &Look, theme: &Theme) -> Format<Font> {
    let palette = theme.extended_palette();
    let text = palette.background.base.text;
    let bold = Font {
        weight: Weight::Bold,
        ..Font::DEFAULT
    };
    let italic = Font {
        style: Style::Italic,
        ..Font::DEFAULT
    };
    let faded = text.scale_alpha(0.35);
    let (color, font) = match look {
        Look::Marker => (Some(faded), None),
        Look::BoldMarker => (Some(faded), Some(bold)),
        Look::ItalicMarker => (Some(faded), Some(italic)),
        Look::CodeMarker => (Some(faded), Some(Font::MONOSPACE)),
        Look::Heading => (Some(palette.primary.strong.color), Some(bold)),
        Look::Bold => (None, Some(bold)),
        Look::Italic => (None, Some(italic)),
        Look::Code => (Some(palette.success.base.color), Some(Font::MONOSPACE)),
        Look::Link => (Some(palette.primary.base.color), None),
        Look::Photo => (Some(palette.warning.base.color), Some(italic)),
        Look::Quote => (Some(text.scale_alpha(0.7)), Some(italic)),
        Look::List => (Some(palette.primary.base.color), Some(bold)),
    };
    Format { color, font }
}

/// The formatting buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Bold,
    Italic,
    Code,
    /// Each press: title, smaller title, smaller still, back to text.
    Heading,
    List,
    Checklist,
}

/// Writes the Markdown for `tool` around the selection, or at the cursor.
pub fn apply(content: &mut Content, tool: Tool) {
    match tool {
        Tool::Bold => wrap(content, "**"),
        Tool::Italic => wrap(content, "*"),
        Tool::Code => wrap(content, "`"),
        Tool::Heading => {
            let (line, text) = cursor_line(content);
            let level = text.bytes().take_while(|&b| b == b'#').count();
            let old = if level > 0 && text[level..].starts_with(' ') {
                level + 1
            } else {
                0
            };
            let new = match old {
                0 => "# ",
                2 => "## ",
                3 => "### ",
                _ => "",
            };
            replace_line_start(content, line, old, new);
        }
        Tool::List => toggle_list(content, "- "),
        Tool::Checklist => toggle_list(content, "- [ ] "),
    }
}

fn wrap(content: &mut Content, mark: &str) {
    match content.selection() {
        Some(selected) => {
            // Pressing the button again on wrapped text unwraps it.
            let replacement = match selected
                .strip_prefix(mark)
                .and_then(|inner| inner.strip_suffix(mark))
                .filter(|inner| !inner.is_empty())
            {
                Some(inner) => inner.to_owned(),
                None => format!("{mark}{selected}{mark}"),
            };
            paste(content, &replacement);
        }
        None => {
            paste(content, &format!("{mark}{mark}"));
            for _ in 0..mark.len() {
                content.perform(Action::Move(Motion::Left));
            }
        }
    }
}

fn toggle_list(content: &mut Content, prefix: &str) {
    let (line, text) = cursor_line(content);
    let old = list_marker(&text).unwrap_or(0);
    let existing = &text[..old];
    let same = existing == prefix || (prefix.contains('[') && existing.contains('['));
    replace_line_start(content, line, old, if same { "" } else { prefix });
}

fn cursor_line(content: &Content) -> (usize, String) {
    let line = content.cursor().position.line;
    let text = content
        .line(line)
        .map(|line| line.text.into_owned())
        .unwrap_or_default();
    (line, text)
}

/// Replaces the first `old_len` bytes of `line` with `new`, keeping the
/// cursor on the same piece of text.
fn replace_line_start(content: &mut Content, line: usize, old_len: usize, new: &str) {
    let column = content.cursor().position.column;
    content.move_to(Cursor {
        position: Position {
            line,
            column: old_len,
        },
        selection: Some(Position { line, column: 0 }),
    });
    if !new.is_empty() {
        paste(content, new);
    } else if old_len > 0 {
        content.perform(Action::Edit(Edit::Delete));
    }
    let column = (column + new.len()).saturating_sub(old_len).max(new.len());
    content.move_to(Cursor {
        position: Position { line, column },
        selection: None,
    });
}

fn paste(content: &mut Content, text: &str) {
    content.perform(Action::Edit(Edit::Paste(Arc::new(text.to_owned()))));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn looks(line: &str) -> Vec<(&str, Look)> {
        line_looks(line, false)
            .0
            .into_iter()
            .map(|(range, look)| (&line[range], look))
            .collect()
    }

    #[test]
    fn markdown_signs_fade_and_text_takes_the_style() {
        assert_eq!(
            looks("**bold** and *it* and `x` snake_case"),
            [
                ("**", Look::BoldMarker),
                ("bold", Look::Bold),
                ("**", Look::BoldMarker),
                ("*", Look::ItalicMarker),
                ("it", Look::Italic),
                ("*", Look::ItalicMarker),
                ("`", Look::CodeMarker),
                ("x", Look::Code),
                ("`", Look::CodeMarker),
            ]
        );
        assert_eq!(
            looks("## Città"),
            [("##", Look::Marker), (" Città", Look::Heading)]
        );
        assert_eq!(
            looks("- [ ] buy ![](photos/a.jpg)"),
            [("- [ ] ", Look::List), ("![](photos/a.jpg)", Look::Photo)]
        );
        let (code, open) = line_looks("```rust", false);
        assert_eq!((code.len(), open), (1, true));
        assert_eq!(line_looks("**not bold**", true).0[0].1, Look::Code);
    }

    #[test]
    fn buttons_write_the_markdown() {
        let mut content = Content::with_text("hello world");
        content.perform(Action::SelectWord);
        apply(&mut content, Tool::Bold);
        assert_eq!(content.text(), "**hello** world");

        apply(&mut content, Tool::Heading);
        assert_eq!(content.text(), "# **hello** world");
        apply(&mut content, Tool::Heading);
        assert_eq!(content.text(), "## **hello** world");
        apply(&mut content, Tool::Heading);
        apply(&mut content, Tool::Heading);
        assert_eq!(
            content.text(),
            "**hello** world",
            "fourth press: back to text"
        );

        apply(&mut content, Tool::Checklist);
        assert_eq!(content.text(), "- [ ] **hello** world");
        apply(&mut content, Tool::List);
        assert_eq!(content.text(), "- **hello** world");
        apply(&mut content, Tool::List);
        assert_eq!(content.text(), "**hello** world");

        let mut empty = Content::with_text("");
        apply(&mut empty, Tool::Italic);
        empty.perform(Action::Edit(Edit::Insert('x')));
        assert_eq!(empty.text(), "*x*", "the cursor lands between the signs");
    }
}
