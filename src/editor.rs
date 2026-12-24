//! Markdown made easy: the toolbar buttons and shortcuts write the Markdown,
//! so nobody has to type asterisks. While editing, the text shows as it is
//! written; "Preview" shows it formatted. In plain notes the same buttons
//! change how the text looks instead (see `rich`).

use std::sync::Arc;

use iced::widget::text_editor::{Action, Content, Cursor, Edit, Motion, Position};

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

pub fn line_text(content: &Content, line: usize) -> String {
    content
        .line(line)
        .map(|line| line.text.into_owned())
        .unwrap_or_default()
}

fn cursor_line(content: &Content) -> (usize, String) {
    let line = content.cursor().position.line;
    (line, line_text(content, line))
}

/// Replaces the first `old_len` bytes of `line` with `new`, keeping the
/// cursor on the same piece of text.
pub fn replace_line_start(content: &mut Content, line: usize, old_len: usize, new: &str) {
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

pub fn paste(content: &mut Content, text: &str) {
    content.perform(Action::Edit(Edit::Paste(Arc::new(text.to_owned()))));
}

#[cfg(test)]
mod tests {
    use super::*;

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
