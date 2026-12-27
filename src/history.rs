//! Undo and redo. The text field has neither, so the note as it was before
//! each step is kept here, as long as the note is open.

use std::sync::Arc;

use iced::widget::text_editor::{Action, Content, Cursor, Edit, Motion, Position};

use crate::editor;
use crate::rich::Looks;

/// The most text kept, in bytes: the oldest steps go first.
const MOST: usize = 8 << 20;

/// The open note at some moment, without the photos under it.
pub struct Moment {
    pub text: String,
    /// Empty in a Markdown note.
    pub looks: Arc<Looks>,
    pub cursor: Cursor,
}

/// What was done last, to put together what is done in one go.
#[derive(Clone, Copy, PartialEq)]
enum Step {
    /// True after a space: the next word is another step.
    Typing(bool),
    Deleting,
    Other,
}

pub struct History {
    before: Vec<Moment>,
    after: Vec<Moment>,
    last: Step,
}

impl Default for History {
    fn default() -> Self {
        Self {
            before: Vec::new(),
            after: Vec::new(),
            last: Step::Other,
        }
    }
}

impl History {
    /// True if `action` can start a new step: the note as it is now has to be
    /// kept, with `keep`, if the action changes it.
    pub fn starts(&mut self, action: &Action) -> bool {
        let step = match action {
            Action::Scroll { .. } => return false,
            Action::Edit(Edit::Insert(c)) => Step::Typing(c.is_whitespace()),
            Action::Edit(Edit::Backspace | Edit::Delete) => Step::Deleting,
            _ => Step::Other,
        };
        let goes_on = match (self.last, step) {
            (Step::Typing(space), Step::Typing(now)) => now || !space,
            (last, step) => step != Step::Other && last == step,
        };
        self.last = step;
        // A click can tick a box.
        !goes_on && (action.is_edit() || matches!(action, Action::Click(_)))
    }

    /// Keeps the note as it was before a step.
    pub fn keep(&mut self, moment: Moment) {
        self.after.clear();
        self.before.push(moment);
        let mut size: usize = self.before.iter().map(size).sum();
        let mut old = 0;
        while size > MOST && old + 1 < self.before.len() {
            size -= self::size(&self.before[old]);
            old += 1;
        }
        self.before.drain(..old);
    }

    /// The same, for a step that isn't an `Action` of the text field.
    pub fn keep_alone(&mut self, moment: Moment) {
        self.keep(moment);
        self.last = Step::Other;
    }

    /// The note one step back, or forward again; it's `now` like this. `None`
    /// if there is nothing to undo or redo.
    pub fn go(&mut self, back: bool, now: Moment) -> Option<Moment> {
        let (from, to) = match back {
            true => (&mut self.before, &mut self.after),
            false => (&mut self.after, &mut self.before),
        };
        self.last = Step::Other;
        // Some steps change nothing, such as Backspace at the start.
        let then = std::iter::from_fn(|| from.pop())
            .find(|then| then.text != now.text || then.looks != now.looks)?;
        to.push(now);
        Some(then)
    }

    pub fn can_go(&self, back: bool) -> bool {
        !if back { &self.before } else { &self.after }.is_empty()
    }
}

/// About what a moment takes: each letter has its look.
fn size(moment: &Moment) -> usize {
    moment.text.len() * 2
}

/// Makes `new` the text of the field. Only what differs is written, so the note
/// doesn't jump to its start.
pub fn change(content: &mut Content, new: &str) {
    let old = content.text();
    let pairs = old.chars().zip(new.chars()).take_while(|(a, b)| a == b);
    let mut start: usize = pairs.map(|(a, _)| a.len_utf8()).sum();
    let pairs = old[start..].chars().rev().zip(new[start..].chars().rev());
    let pairs = pairs.take_while(|(a, b)| a == b);
    let mut end: usize = pairs.map(|(a, _)| a.len_utf8()).sum();
    // Windows ends a line with two characters, that stay together.
    if old[..start].ends_with('\r') {
        start -= 1;
    }
    if old[old.len() - end..].starts_with('\n') && old[..old.len() - end].ends_with('\r')
        || new[new.len() - end..].starts_with('\n') && new[..new.len() - end].ends_with('\r')
    {
        end -= 1;
    }
    let (from, to) = (position(&old, start), position(&old, old.len() - end));
    // Otherwise `move_to` goes on from an old selection.
    content.perform(Action::Move(Motion::Home));
    content.move_to(Cursor {
        position: to,
        selection: (from != to).then_some(from),
    });
    let new = &new[start..new.len() - end];
    if !new.is_empty() {
        editor::paste(content, new);
    } else if from != to {
        content.perform(Action::Edit(Edit::Delete));
    }
}

fn position(text: &str, at: usize) -> Position {
    let before = &text[..at];
    Position {
        line: before.matches('\n').count(),
        column: at - before.rfind('\n').map_or(0, |end| end + 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_differs_is_written() {
        let texts = [
            "",
            "one",
            "one two",
            "one\ntwo\nthree",
            "one\n\nthree",
            "perché\n東京",
            "perchè\n東",
            "a\r\nb\r\nc",
            "a\r\nc",
            "a\r\n\r\nc",
            "aaaa",
            "aa",
        ];
        for old in texts {
            for new in texts {
                // The two kinds of lines never meet in a note.
                if old.contains('\r') != new.contains('\r')
                    && (old.contains('\n') && new.contains('\n'))
                {
                    continue;
                }
                let mut content = Content::with_text(old);
                change(&mut content, new);
                assert_eq!(content.text(), new, "from {old:?}");
            }
        }
    }

    #[test]
    fn old_steps_make_room() {
        let mut history = History::default();
        let moment = |text: String| Moment {
            text,
            looks: Arc::default(),
            cursor: Cursor {
                position: Position { line: 0, column: 0 },
                selection: None,
            },
        };
        for n in 0..10 {
            history.keep(moment(n.to_string().repeat(MOST / 8)));
        }
        assert_eq!(history.before.len(), 4);
        // One bigger than all the room can still be undone.
        history.keep(moment("x".repeat(MOST)));
        assert_eq!(history.before.len(), 1);
        assert!(
            history
                .go(true, moment("y".into()))
                .unwrap()
                .text
                .starts_with('x')
        );
        assert!(!history.can_go(true) && history.can_go(false));
        assert_eq!(history.go(false, moment("x".into())).unwrap().text, "y");
    }
}
