//! Bold, italic, titles and lists in plain notes. The text field only knows
//! text, so how each letter looks is kept apart (`Looks`) and painted over it
//! (`Painter`). In the file it's Markdown, so other programs show it right;
//! signs typed by hand, such as `**`, are text and stay text.

use std::iter::repeat_n;
use std::ops::Range;
use std::sync::Arc;

use iced::advanced::text::Highlighter;
use iced::advanced::text::highlighter::Format;
use iced::widget::text_editor::{Action, Content, Cursor, Edit, Position};
use iced::{Font, Theme, font};

use crate::editor::{self, Tool, line_text};
use crate::{links, search, style};

/// How a letter looks: a sum of these.
pub type Look = u8;
pub const BOLD: Look = 1;
pub const ITALIC: Look = 2;
pub const CODE: Look = 4;
/// All the letters of a line have it, or none.
pub const TITLE: Look = 8;

/// For each line of a note, the look of each byte of its text.
pub type Looks = Vec<Vec<Look>>;

/// What an item of a list starts with.
pub const BULLET: &str = "• ";
pub const TO_DO: &str = "☐ ";
pub const DONE: &str = "☑ ";

/// The same in Markdown. The last ones start with the first.
const LISTS: [(&str, &str); 3] = [(BULLET, "- "), (TO_DO, "- [ ] "), (DONE, "- [x] ")];

/// Markdown drops the spaces before a line, or takes it for code: these stay.
const INDENT: [(char, char); 2] = [(' ', '\u{a0}'), ('\t', '\u{2003}')];

/// What `line` starts with, if it's an item of a list.
pub fn marker(line: &str) -> Option<&'static str> {
    let mut markers = LISTS.iter().map(|(marker, _)| *marker);
    markers.find(|marker| line.starts_with(marker))
}

/// The lines of `text`, whatever system it comes from.
fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.split("\r\n").flat_map(|text| text.split(['\r', '\n']))
}

/// A plain note in Markdown that shows what the note does: signs that were
/// typed stay signs, and each line stays a line.
pub fn to_markdown(text: &str, looks: &[Vec<Look>]) -> String {
    let looks = looks.iter().map(Vec::as_slice).chain(std::iter::repeat(&[][..]));
    let lines = lines(text).zip(looks).map(|(line, looks)| write_line(line, looks));
    lines.collect::<Vec<_>>().join("\n")
}

fn write_line(line: &str, looks: &[Look]) -> String {
    if line.is_empty() {
        return String::new();
    }
    let title = looks.iter().any(|look| look & TITLE != 0);
    // An empty item would turn the line above into a title.
    let list = LISTS
        .iter()
        .find(|(marker, _)| line.starts_with(marker) && line.len() > marker.len());
    let (sign, rest) = match list {
        _ if title => ("# ", line),
        Some((marker, sign)) => (*sign, &line[marker.len()..]),
        None => ("", line),
    };
    let words = rest.trim_start_matches([' ', '\t']);
    let indent = rest[..rest.len() - words.len()].chars();
    let mut markdown = sign.to_owned();
    markdown.extend(indent.map(|c| if c == '\t' { INDENT[1].1 } else { INDENT[0].1 }));
    let start = line.len() - words.len();
    write_words(&mut markdown, words, looks.get(start..).unwrap_or_default());
    // The two spaces keep the line break.
    markdown + "  "
}

/// The signs that turn bold and italic on or off.
fn signs(change: Look) -> &'static str {
    ["", "*", "**", "***"][usize::from(change & BOLD) * 2 + usize::from(change & ITALIC) / 2]
}

// shortcut: other programs may show some signs where bold ends inside italic
// (or the other way round), or in the middle of a word next to punctuation.
// Close and open both, or use HTML tags, if somebody needs it.
fn write_words(markdown: &mut String, words: &str, looks: &[Look]) {
    let mut letters: Vec<(char, Look)> = words
        .char_indices()
        .map(|(i, c)| (c, looks.get(i).map_or(0, |look| look & !TITLE)))
        .collect();
    // Markdown wants its signs next to a word: spaces only keep the look that
    // the words on both sides have.
    for _ in 0..2 {
        let mut near = 0;
        for (c, look) in &mut letters {
            if c.is_whitespace() {
                *look &= near;
            }
            near = *look;
        }
        letters.reverse();
    }

    let digits = words.bytes().take_while(u8::is_ascii_digit).count();
    let neighbour = |i: usize| letters.get(i).map_or(' ', |(c, _)| *c);
    let (mut now, mut i) = (0, 0);
    for run in letters.chunk_by(|a, b| a.1 == b.1) {
        let look = run[0].1;
        markdown.push_str(signs(now ^ look));
        now = look;
        if look & CODE != 0 {
            let code: String = run.iter().map(|(c, _)| c).collect();
            let inside = code.split(|c| c != '`').map(str::len).max().unwrap_or(0);
            let fence = "`".repeat(inside + 1);
            // One space on each side isn't part of the code, if there is some.
            let edges = code.starts_with([' ', '`']) || code.ends_with('`');
            let pad = if edges && !is_blank(&code) { " " } else { "" };
            markdown.extend([&fence, pad, &code, pad, &fence]);
            i += run.len();
            continue;
        }
        for &(c, _) in run {
            let before = if i == 0 { ' ' } else { neighbour(i - 1) };
            let after = neighbour(i + 1);
            let is_sign = match c {
                '\\' | '`' | '*' | '[' | '<' => true,
                '~' => before == '~' || after == '~',
                // Between letters it's part of the word.
                '_' => !(before.is_alphanumeric() && after.is_alphanumeric()),
                '#' | '>' | '-' | '+' | '=' | '|' => i == 0,
                '.' | ')' => digits > 0 && i == digits,
                _ => false,
            };
            if is_sign {
                markdown.push('\\');
            }
            markdown.push(c);
            i += 1;
        }
    }
    markdown.push_str(signs(now));
}

/// The opposite of `to_markdown`: the text to show and how it looks. Markdown
/// that the app doesn't write shows as it is.
pub fn from_markdown(markdown: &str) -> (String, Looks) {
    let (lines, looks): (Vec<_>, Vec<_>) = lines(markdown).map(read_line).unzip();
    (lines.join("\n"), looks)
}

/// The same for one line.
pub fn read_line(line: &str) -> (String, Vec<Look>) {
    let line = line.strip_suffix("  ").unwrap_or(line);
    let title = line.strip_prefix("# ").filter(|title| !title.is_empty());
    let list = LISTS.iter().rev().find(|(_, sign)| line.starts_with(sign));
    let (mut text, title, rest) = match (title, list) {
        (Some(rest), _) => (String::new(), TITLE, rest),
        (None, Some((marker, sign))) => ((*marker).to_owned(), 0, &line[sign.len()..]),
        (None, None) => (String::new(), 0, line),
    };
    let words = rest.trim_start_matches(INDENT.map(|(_, c)| c));
    let indent = rest[..rest.len() - words.len()].chars();
    text.extend(indent.map(|c| if c == INDENT[1].1 { '\t' } else { ' ' }));
    let mut looks = vec![title; text.len()];
    match read_words(words, title) {
        Some((words, words_looks)) => {
            text.push_str(&words);
            looks.extend(words_looks);
        }
        None => {
            text.push_str(words);
            looks.extend(repeat_n(title, words.len()));
        }
    }
    (text, looks)
}

/// `None` if the signs don't match: then they are just text.
fn read_words(words: &str, title: Look) -> Option<(String, Vec<Look>)> {
    let mut text = String::with_capacity(words.len());
    let mut looks = Vec::with_capacity(words.len());
    let mut look = title;
    let mut rest = words;
    while let Some(c) = rest.chars().next() {
        let run = rest.len() - rest.trim_start_matches(c).len();
        let after = &rest[run..];
        let (shown, its_look, next) = match c {
            '\\' if rest[1..].starts_with(|c: char| c.is_ascii_punctuation()) => {
                (&rest[1..2], look, &rest[2..])
            }
            '*' => {
                let before = &words[..words.len() - rest.len()];
                let alone = before.is_empty() || before.ends_with(char::is_whitespace);
                if run > 3 || (alone && (after.is_empty() || after.starts_with(' '))) {
                    return None;
                }
                look ^= [0, ITALIC, BOLD, BOLD | ITALIC][run];
                ("", look, after)
            }
            '`' => {
                let end = end_of_code(after, run)?;
                let code = &after[..end];
                let inner = code.strip_prefix(' ').and_then(|code| code.strip_suffix(' '));
                let shown = inner.filter(|_| !is_blank(code)).unwrap_or(code);
                (shown, look | CODE, &after[end + run..])
            }
            _ => (&rest[..c.len_utf8()], look, &rest[c.len_utf8()..]),
        };
        text.push_str(shown);
        looks.extend(repeat_n(its_look, shown.len()));
        rest = next;
    }
    (look == title).then_some((text, looks))
}

fn is_blank(code: &str) -> bool {
    code.bytes().all(|b| b == b' ')
}

/// Where the next run of exactly `fence` backticks starts.
fn end_of_code(text: &str, fence: usize) -> Option<usize> {
    let mut start = 0;
    loop {
        start += text[start..].find('`')?;
        let run = text[start..].bytes().take_while(|&b| b == b'`').count();
        if run == fence {
            return Some(start);
        }
        start += run;
    }
}

/// What was copied from a plain note: the clipboard only has its text.
pub struct Copied {
    text: String,
    looks: Looks,
}

impl Copied {
    /// True if `text`, from the clipboard, is still this.
    pub fn is(&self, text: &str) -> bool {
        lines(&self.text).eq(lines(text))
    }

    /// For a Markdown note; `None` if it's text like any other.
    pub fn markdown(&self) -> Option<String> {
        let looks = self.looks.iter().flatten().any(|look| *look != 0);
        let formatted = looks || lines(&self.text).any(|line| marker(line).is_some());
        formatted.then(|| to_markdown(&self.text, &self.looks).trim_end().to_owned())
    }
}

/// How the open note looks, kept in step with its text in the text field.
#[derive(Default)]
pub struct Formatting {
    pub looks: Arc<Looks>,
    /// For the letters typed next.
    pub typing: Look,
}

impl Formatting {
    pub fn new(looks: Looks) -> Self {
        Self {
            looks: Arc::new(looks),
            typing: 0,
        }
    }

    /// Does what the field asks, to the text and to how it looks. True if the
    /// text changed.
    pub fn perform(&mut self, content: &mut Content, action: Action) -> bool {
        match action {
            Action::Edit(Edit::Enter) => self.enter(content),
            Action::Edit(edit) => self.edit(content, edit),
            Action::Scroll { .. } => {
                content.perform(action);
                return false;
            }
            _ => {
                let in_text = matches!(action, Action::Click(point) if point.x >= 0.0);
                content.perform(action);
                let ticked = in_text && self.tick(content);
                self.typing = self.look_at_cursor(content);
                return ticked;
            }
        }
        true
    }

    /// The cursor was moved without `perform`.
    pub fn moved(&mut self, content: &Content) {
        self.typing = self.look_at_cursor(content);
    }

    /// The selected text with its look; `None` if there is none.
    pub fn copy(&self, content: &mut Content) -> Option<Copied> {
        let text = content.selection().filter(|text| !text.is_empty())?;
        let (start, end) = selected(content);
        let mut looks = self.looks[start.line..=end.line].to_vec();
        // The end first: it can be the same line.
        looks.last_mut()?.truncate(end.column);
        looks.first_mut()?.drain(..start.column);
        Some(Copied { text, looks })
    }

    /// Gives its look back to `copied`, just pasted: it ends at the cursor. A
    /// line is a title if it starts with one, as when typing.
    pub fn paint(&mut self, content: &Content, copied: &Copied) {
        let end = content.cursor().position;
        let first = end.line + 1 - copied.looks.len();
        let lines = &mut Arc::make_mut(&mut self.looks)[first..=end.line];
        let last = lines.len() - 1;
        for (number, (line, looks)) in lines.iter_mut().zip(&copied.looks).enumerate() {
            let to = if number == last { end.column } else { line.len() };
            line[to - looks.len()..to].copy_from_slice(looks);
            let title = line.first().map_or(0, |look| look & TITLE);
            line.iter_mut().for_each(|look| *look = *look & !TITLE | title);
        }
        self.typing = self.look_at_cursor(content);
    }

    /// A button of the toolbar: changes the selection, or what is typed next.
    /// True if the text changed.
    pub fn apply(&mut self, content: &mut Content, tool: Tool) -> bool {
        match tool {
            Tool::Bold => self.toggle(content, BOLD),
            Tool::Italic => self.toggle(content, ITALIC),
            Tool::Code => self.toggle(content, CODE),
            Tool::Heading => self.toggle(content, TITLE),
            Tool::List => self.toggle_list(content, BULLET),
            Tool::Checklist => self.toggle_list(content, TO_DO),
        }
    }

    fn edit(&mut self, content: &mut Content, edit: Edit) {
        let (start, _) = selected(content);
        content.perform(Action::Edit(edit));
        // The change ends at the cursor: what follows is as long as it was.
        let end = content.cursor().position;
        let (first, start) = (start.line, start.column).min((end.line, end.column));
        let looks = Arc::make_mut(&mut self.looks);
        let last = end.line + looks.len() - content.line_count();
        let after = line_text(content, end.line).len() - end.column;
        let after = looks[last].len() - after;
        let after = looks[last].split_off(after);
        let mut line = looks[first][..start].to_vec();
        let mut changed = Vec::new();
        for number in first..end.line {
            line.resize(line_text(content, number).len(), self.typing);
            changed.push(std::mem::take(&mut line));
            // What follows a title is text.
            self.typing &= !TITLE;
        }
        line.resize(end.column, self.typing);
        line.extend(after);
        changed.push(line);
        for line in &mut changed {
            let title = line.first().map_or(0, |look| look & TITLE);
            line.iter_mut().for_each(|look| *look = *look & !TITLE | title);
        }
        if let Some(look) = changed.last().and_then(|line| line.first()) {
            self.typing = self.typing & !TITLE | look & TITLE;
        }
        looks.splice(first..=last, changed);
    }

    /// Enter goes on with a list; on an empty item it ends it.
    fn enter(&mut self, content: &mut Content) {
        if content.selection().is_some_and(|text| !text.is_empty()) {
            self.edit(content, Edit::Backspace);
        }
        let Position { line, column } = content.cursor().position;
        let text = line_text(content, line);
        match marker(&text) {
            Some(marker) if text == marker => self.mark(content, line, ""),
            Some(marker) if column >= marker.len() => {
                self.edit(content, Edit::Enter);
                let next = if marker == DONE { TO_DO } else { marker };
                self.mark(content, line + 1, next);
            }
            _ => self.edit(content, Edit::Enter),
        }
    }

    /// Makes a line start with `new` instead of its marker, if it has one.
    fn mark(&mut self, content: &mut Content, line: usize, new: &str) {
        let old = marker(&line_text(content, line)).map_or(0, str::len);
        editor::replace_line_start(content, line, old, new);
        let looks = &mut Arc::make_mut(&mut self.looks)[line];
        let title = looks.first().map_or(0, |look| look & TITLE);
        looks.splice(..old, repeat_n(title, new.len()));
    }

    /// After a click: if it was on the box of an item, ticks it or unticks it.
    fn tick(&mut self, content: &mut Content) -> bool {
        let Position { line, column } = content.cursor().position;
        let new = match marker(&line_text(content, line)) {
            Some(TO_DO) if column < TO_DO.len() => DONE,
            Some(DONE) if column < DONE.len() => TO_DO,
            _ => return false,
        };
        self.mark(content, line, new);
        // What is typed next belongs to the item.
        let column = line_text(content, line).len();
        let end = Position { line, column };
        select(content, end, end);
        true
    }

    /// The look of the letter before the cursor, or of the first one of the
    /// line or of the selection.
    fn look_at_cursor(&self, content: &Content) -> Look {
        let Cursor {
            position,
            selection,
        } = content.cursor();
        let (line, column) = match selection.filter(|other| *other != position) {
            Some(other) => (position.line, position.column).min((other.line, other.column)),
            None => (position.line, position.column.saturating_sub(1)),
        };
        let text = marker(&line_text(content, line)).map_or(0, str::len);
        self.looks[line].get(column.max(text)).copied().unwrap_or(0)
    }

    /// Gives `look` to the selected letters, or takes it away if they all have
    /// it. A title is always whole lines.
    fn toggle(&mut self, content: &mut Content, look: Look) -> bool {
        let (start, end) = selected(content);
        let lines = &mut Arc::make_mut(&mut self.looks)[start.line..=end.line];
        let mut letters: Vec<&mut Look> = lines
            .iter_mut()
            .zip(start.line..)
            .flat_map(|(line, number)| {
                let whole = look == TITLE;
                let from = if whole || number > start.line { 0 } else { start.column };
                let to = if whole || number < end.line { line.len() } else { end.column };
                &mut line[from..to]
            })
            .collect();
        let on = if letters.is_empty() {
            self.typing & look == 0
        } else {
            letters.iter().any(|letter| **letter & look == 0)
        };
        let set = |old: Look| if on { old | look } else { old & !look };
        for letter in &mut letters {
            **letter = set(**letter);
        }
        self.typing = set(self.typing);
        !letters.is_empty()
    }

    /// Turns the selected lines into items of a list, or back into text if
    /// they all are.
    fn toggle_list(&mut self, content: &mut Content, item: &'static str) -> bool {
        let (mut start, mut end) = selected(content);
        let is_item = |content: &Content, line| match marker(&line_text(content, line)) {
            Some(DONE) => item == TO_DO,
            other => other == Some(item),
        };
        let on = !(start.line..=end.line).all(|line| is_item(content, line));
        for line in start.line..=end.line {
            if on && is_item(content, line) {
                continue;
            }
            let before = line_text(content, line).len();
            self.mark(content, line, if on { item } else { "" });
            let after = line_text(content, line).len();
            for at in [&mut start, &mut end] {
                if at.line == line {
                    at.column = (at.column + after).saturating_sub(before);
                }
            }
            if on {
                // An item isn't a title.
                let looks = &mut Arc::make_mut(&mut self.looks)[line];
                looks.iter_mut().for_each(|look| *look &= !TITLE);
                self.typing &= !TITLE;
            }
        }
        select(content, start, end);
        true
    }
}

/// Where the selection starts and ends; twice the cursor if there is none.
fn selected(content: &mut Content) -> (Position, Position) {
    let Some(text) = content.selection().filter(|text| !text.is_empty()) else {
        let cursor = content.cursor().position;
        return (cursor, cursor);
    };
    // After a double click the field knows that a word is selected, but doesn't
    // say where it is. Written again in its place, it ends at the cursor.
    editor::paste(content, &text);
    let end = content.cursor().position;
    let line = end.line - text.matches('\n').count();
    let first = text.split('\n').next().unwrap_or_default();
    let column = if line == end.line {
        end.column
    } else {
        line_text(content, line).len()
    };
    let start = Position {
        line,
        column: column - first.len(),
    };
    select(content, start, end);
    (start, end)
}

fn select(content: &mut Content, start: Position, end: Position) {
    content.move_to(Cursor {
        position: end,
        selection: (start != end).then_some(start),
    });
}

/// Only for `Painter`: the box of a thing to do.
const BOX: Look = 16;

/// Only for `Painter`: what the user searches.
const FOUND: Look = 32;

/// Only for `Painter`: a web address.
const LINK: Look = 64;

/// Paints on the text field the looks, and the words that are searched. A
/// Markdown note only has these.
pub struct Painter {
    looks: Arc<Looks>,
    search: String,
    /// The font of the note.
    font: Font,
    /// The next line to paint.
    line: usize,
}

impl Highlighter for Painter {
    type Settings = (Arc<Looks>, Font, String);
    type Highlight = (Look, Font);
    type Iterator<'a> = std::vec::IntoIter<(Range<usize>, (Look, Font))>;

    fn new((looks, font, search): &Self::Settings) -> Self {
        Self {
            looks: looks.clone(),
            search: search.clone(),
            font: *font,
            line: 0,
        }
    }

    /// Another font makes iced paint every line again by itself.
    fn update(&mut self, (looks, font, search): &Self::Settings) {
        let lines = self.looks.iter().zip(looks.iter());
        self.change_line(lines.take_while(|(old, new)| old == new).count());
        if self.search != *search {
            self.change_line(0);
            self.search.clone_from(search);
        }
        self.looks = looks.clone();
        self.font = *font;
    }

    fn change_line(&mut self, line: usize) {
        self.line = self.line.min(line);
    }

    fn highlight_line(&mut self, text: &str) -> Self::Iterator<'_> {
        let looks = self.looks.get(self.line).map_or(&[][..], Vec::as_slice);
        self.line += 1;
        let marker = marker(text).unwrap_or_default();
        let mut end = marker.len();
        let tick_box = matches!(marker, TO_DO | DONE).then(|| (0..end - 1, BOX));
        let runs = looks.get(end..).unwrap_or_default().chunk_by(|a, b| a == b);
        let spans = runs.map(|run| {
            let start = end;
            end += run.len();
            (start..end, run[0])
        });
        let spans = tick_box.into_iter().chain(spans.filter(|(_, look)| *look != 0));
        // The last ones go over the others, with the same look.
        let links = links::find(text).into_iter().map(|(range, _)| (range, LINK));
        let found = search::find(text, &self.search).into_iter().map(|range| (range, FOUND));
        let over = links.chain(found).flat_map(|(range, look)| {
            let mut end = range.start;
            let runs = looks.get(range.clone()).unwrap_or_default().chunk_by(|a, b| a == b);
            let mut spans: Vec<_> = runs
                .map(|run| {
                    let start = end;
                    end += run.len();
                    (start..end, run[0] | look)
                })
                .collect();
            if spans.is_empty() {
                spans.push((range, look));
            }
            spans
        });
        let spans = spans.chain(over);
        let spans: Vec<_> = spans.map(|(range, look)| (range, (look, self.font))).collect();
        spans.into_iter()
    }

    fn current_line(&self) -> usize {
        self.line
    }
}

/// How `Painter` shows a look, in a note with this font. A title has a colour
/// because the text field draws all its text in one size.
pub fn format((look, font): &(Look, Font), theme: &Theme) -> Format<Font> {
    let colors = style::colors(theme);
    let mut font = if look & CODE != 0 {
        style::CODE
    } else {
        *font
    };
    if look & (BOLD | TITLE) != 0 {
        font.weight = font::Weight::Bold;
    }
    if look & ITALIC != 0 {
        font.style = font::Style::Italic;
    }
    if *look == BOX {
        // Windows would show ☑ as a coloured picture and ☐ as a sign.
        font = Font::with_name("Segoe UI Symbol");
    }
    let color = match look {
        look if look & FOUND != 0 => Some(colors.warning),
        look if look & (TITLE | LINK) != 0 => Some(colors.accent),
        _ => None,
    };
    Format {
        color,
        font: Some(font),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::widget::text_editor::Motion;
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

    /// Numbers less than the one asked for, always the same.
    fn random() -> impl FnMut(usize) -> usize {
        let mut seed = 7u32;
        move |n| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as usize % n
        }
    }

    /// The looks of `text` where `words` are written with `look`.
    fn looks(text: &str, marked: &[(&str, Look)]) -> Looks {
        text.split('\n')
            .map(|line| {
                let mut looks = vec![0; line.len()];
                for (words, look) in marked {
                    if let Some(start) = line.find(words) {
                        looks[start..start + words.len()].fill(*look);
                    }
                }
                looks
            })
            .collect()
    }

    #[test]
    fn formatting_becomes_markdown_and_comes_back() {
        for (text, marked, markdown) in [
            ("milk\n\nbread", &[][..], "milk  \n\nbread  "),
            ("milk and bread", &[("milk", BOLD)], "**milk** and bread  "),
            (
                "very **very** good",
                &[("very**", ITALIC)],
                "very \\*\\**very\\*\\** good  ",
            ),
            ("both", &[("both", BOLD | ITALIC)], "***both***  "),
            ("one two", &[("one", BOLD), ("two", ITALIC)], "**one** *two*  "),
            ("onetwo", &[("one", BOLD), ("two", ITALIC)], "**one***two*  "),
            ("run a`b", &[("a`b", CODE)], "run ``a`b``  "),
            ("`", &[("`", CODE)], "`` ` ``  "),
            ("Trip\nday 1", &[("Trip", TITLE)], "# Trip  \nday 1  "),
            ("A trip", &[("A ", TITLE), ("trip", TITLE | ITALIC)], "# A *trip*  "),
            ("• milk\n• ", &[("milk", BOLD)], "- **milk**  \n•   "),
            ("☐ milk\n☑ bread", &[], "- [ ] milk  \n- [x] bread  "),
            ("\ttab\n  - two", &[], "\u{2003}tab  \n\u{a0}\u{a0}\\- two  "),
            ("a_b https://x.it/~me/a_b?c=1&d=2", &[], "a_b https://x.it/~me/a_b?c=1&d=2  "),
        ] {
            let looks = looks(text, marked);
            assert_eq!(to_markdown(text, &looks), markdown);
            assert_eq!(from_markdown(markdown), (text.to_owned(), looks), "{markdown}");
        }
        // The space at the end of a word selected with it isn't bold.
        let bold = looks("milk and", &[("milk ", BOLD)]);
        assert_eq!(to_markdown("milk and", &bold), "**milk** and  ");
    }

    /// Signs that aren't as the app writes them are text.
    #[test]
    fn other_markdown_loses_nothing() {
        for text in [
            "5 * 3 = 15", "5 * 3 * 2", "a ** b", "****", "`open", "**open", "## x", "# ", "a\\b",
        ] {
            assert_eq!(from_markdown(text), (text.to_owned(), looks(text, &[])));
        }
        assert_eq!(from_markdown("milk\r\nbread\rtea\r\n").0, "milk\nbread\ntea\n");
    }

    fn type_text(formatting: &mut Formatting, content: &mut Content, text: &str) {
        for c in text.chars() {
            let edit = if c == '\n' { Edit::Enter } else { Edit::Insert(c) };
            assert!(formatting.perform(content, Action::Edit(edit)));
        }
    }

    fn markdown(formatting: &Formatting, content: &Content) -> String {
        to_markdown(&content.text(), &formatting.looks)
    }

    #[test]
    fn buttons_change_the_look_and_not_the_text() {
        let (mut note, mut content) = (Formatting::new(vec![vec![]]), Content::new());
        note.apply(&mut content, Tool::Heading);
        type_text(&mut note, &mut content, "Trip\na ");
        assert!(!note.apply(&mut content, Tool::Bold), "nothing changed yet");
        type_text(&mut note, &mut content, "big");
        note.apply(&mut content, Tool::Bold);
        type_text(&mut note, &mut content, " day");
        assert_eq!(content.text(), "Trip\na big day");
        assert_eq!(markdown(&note, &content), "# Trip  \na **big** day  ");

        // A word selected with a double click, that says only where the click
        // was; then with the keyboard, both ways.
        note.perform(&mut content, Action::SelectWord);
        for bold in ["**day**", "day"] {
            assert!(note.apply(&mut content, Tool::Bold));
            assert_eq!(content.selection().as_deref(), Some("day"));
            assert_eq!(markdown(&note, &content), format!("# Trip  \na **big** {bold}  "));
        }
        for motion in [Motion::DocumentStart, Motion::DocumentEnd] {
            note.perform(&mut content, Action::Select(motion));
            note.apply(&mut content, Tool::Italic);
            assert_eq!(markdown(&note, &content).matches('*').count() % 2, 0);
        }
    }

    #[test]
    fn lists_go_on_by_themselves() {
        let (mut note, mut content) = (Formatting::new(vec![vec![]]), Content::new());
        note.apply(&mut content, Tool::Checklist);
        type_text(&mut note, &mut content, "milk\nbread\n\nend");
        assert_eq!(content.text(), "☐ milk\n☐ bread\nend");
        // A click on the first box, then on its text.
        let click = |x| Action::Click(iced::Point::new(x, 1.0));
        note.perform(&mut content, Action::Move(Motion::DocumentStart));
        assert!(note.tick(&mut content));
        assert_eq!(content.text(), "☑ milk\n☐ bread\nend");
        assert!(!note.perform(&mut content, click(-5.0)), "a click on the margin");
        // All the lines, and back.
        note.perform(&mut content, Action::SelectAll);
        note.apply(&mut content, Tool::Checklist);
        assert_eq!(content.text(), "☑ milk\n☐ bread\n☐ end");
        note.apply(&mut content, Tool::List);
        assert_eq!(content.text(), "• milk\n• bread\n• end");
        assert_eq!(content.selection().unwrap(), content.text());
        note.apply(&mut content, Tool::List);
        assert_eq!(content.text(), "milk\nbread\nend");
    }

    /// Whatever is typed, pasted and deleted, every letter keeps its look:
    /// here the capital ones are bold.
    #[test]
    fn looks_follow_the_letters() {
        let mut random = random();
        let (mut note, mut content) = (Formatting::new(vec![vec![]]), Content::new());
        for step in 0..5_000 {
            // Somewhere, sometimes with a selection.
            for select in [false, random(3) == 0] {
                let line = random(content.line_count());
                let text = line_text(&content, line);
                let places = text.char_indices().map(|(i, _)| i).chain([text.len()]);
                let places: Vec<_> = places.collect();
                let position = Position {
                    line,
                    column: places[random(places.len())],
                };
                let selection = select.then(|| content.cursor().position);
                if select || step % 2 == 0 {
                    content.move_to(Cursor { position, selection });
                }
            }
            if random(4) == 0 {
                note.perform(&mut content, Action::SelectWord);
            }
            let big = random(2) == 0;
            note.typing = if big { BOLD } else { 0 };
            let paste = ["è", "ab\r\ncd", "\n", "e\n\nf\n", "", "😀"][random(6)];
            let paste = if big { paste.to_uppercase() } else { paste.to_owned() };
            note.edit(
                &mut content,
                match random(7) {
                    0 => Edit::Enter,
                    1 => Edit::Backspace,
                    2 => Edit::Delete,
                    3 => Edit::Insert(if big { 'X' } else { 'x' }),
                    _ => Edit::Paste(Arc::new(paste)),
                },
            );
            assert_eq!(note.looks.len(), content.line_count());
            for (line, looks) in content.lines().zip(note.looks.iter()) {
                assert_eq!(line.text.len(), looks.len());
                for (i, c) in line.text.char_indices().filter(|(_, c)| c.is_alphabetic()) {
                    assert_eq!(looks[i] == BOLD, c.is_uppercase(), "{:?}", line.text);
                }
            }
            if content.text().len() > 200 {
                note.perform(&mut content, Action::SelectAll);
                note.perform(&mut content, Action::Edit(Edit::Delete));
            }
        }
    }

    /// Any text with any look: read back it's the same, and another Markdown
    /// program shows that text too.
    #[test]
    fn random_notes_come_back_the_same() {
        let mut random = random();
        let pieces = [
            "a", "è", "Z9", " ", "  ", "\t", "*", "**", "_", "`", "``", "\\", "#", "# ", "- ",
            "• ", "☐ ", "☑ ", "1. ", "[", "](photos/a.jpg)", "!", "<b>", "~~", "|", ">", "=",
            "-", "+", "😀",
        ];
        for _ in 0..20_000 {
            let (mut text, mut looks) = (String::new(), Vec::new());
            let title = if random(6) == 0 { TITLE } else { 0 };
            for _ in 0..random(9) {
                let piece = pieces[random(pieces.len())];
                let look = [0, 0, BOLD, ITALIC, CODE, BOLD | ITALIC, BOLD | CODE][random(7)];
                text.push_str(piece);
                looks.extend(repeat_n(look | title, piece.len()));
            }
            let markdown = to_markdown(&text, &[looks]);
            let (shown, looks) = from_markdown(&markdown);
            assert_eq!(shown, text, "{markdown:?}");
            assert_eq!(looks[0].len(), text.len());
            assert_eq!(to_markdown(&shown, &looks), markdown, "changes when saved again");
        }
    }

    /// The Markdown, read by another program, shows the same text and looks.
    #[test]
    fn other_programs_show_the_same() {
        let lines = [
            ("**bold** *it* _x_ __y__ ~~z~~ `code` \\", 0),
            ("# title", 0),
            ("> quote", BOLD),
            ("- [ ] milk", ITALIC),
            ("+ 1", 0),
            ("1. one", CODE),
            ("2) two", BOLD | ITALIC),
            ("    four spaces *here*", 0),
            ("===", 0),
            ("---", BOLD),
            ("[link](https://x.it) <b> ![](photos/a.jpg)", 0),
            ("| a | b |", 0),
            ("|---|---|", 0),
        ];
        let text = lines.map(|(line, _)| line).join("\n");
        let looks = lines.map(|(line, look)| vec![look; line.len()]);
        let options = Options::all() - Options::ENABLE_SMART_PUNCTUATION;
        let (mut shown, mut look) = (vec![(String::new(), 0)], 0);
        for event in Parser::new_ext(&to_markdown(&text, &looks), options) {
            match event {
                Event::Text(words) => {
                    let line = shown.last_mut().unwrap();
                    line.0.push_str(&words);
                    line.1 |= look;
                }
                Event::Code(words) => *shown.last_mut().unwrap() = (words.to_string(), CODE),
                Event::HardBreak => shown.push((String::new(), 0)),
                Event::Start(Tag::Strong) => look |= BOLD,
                Event::Start(Tag::Emphasis) => look |= ITALIC,
                Event::End(TagEnd::Strong) => look &= !BOLD,
                Event::End(TagEnd::Emphasis) => look &= !ITALIC,
                Event::Start(Tag::Paragraph) | Event::End(TagEnd::Paragraph) => {}
                event => panic!("{event:?}"),
            }
        }
        let shown = shown.iter().map(|(line, look)| (line.replace('\u{a0}', " "), *look));
        assert_eq!(shown.collect::<Vec<_>>(), lines.map(|(line, look)| (line.to_owned(), look)));
    }
}
