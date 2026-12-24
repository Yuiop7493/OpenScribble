//! Icons from Lucide (ISC license, `assets/fonts/LICENSE-lucide.txt`), drawn
//! from a font that keeps only the icons the app uses (8 KB instead of 1 MB).

use iced::Font;
use iced::widget::{Text, text};

pub const FONT_BYTES: &[u8] = include_bytes!("../assets/fonts/lucide-subset.ttf");
pub const FONT: Font = Font::with_name("lucide");

pub const BOLD: char = '\u{e05d}';
pub const ITALIC: char = '\u{e0fb}';
pub const HEADING: char = '\u{e384}';
pub const LIST: char = '\u{e106}';
pub const CHECKLIST: char = '\u{e1d0}';
pub const CODE: char = '\u{e093}';
pub const PAPERCLIP: char = '\u{e12d}';
pub const EYE: char = '\u{e0ba}';
pub const PENCIL: char = '\u{e1f9}';
pub const LOCK: char = '\u{e10b}';
pub const LOCK_OPEN: char = '\u{e10c}';
pub const SETTINGS: char = '\u{e154}';
pub const PLUS: char = '\u{e13d}';
pub const FILE_TEXT: char = '\u{e0cc}';
pub const CHECK: char = '\u{e06c}';
pub const KEY: char = '\u{e4a3}';
pub const NOTEBOOK: char = '\u{e596}';

pub fn icon<'a>(glyph: char) -> Text<'a> {
    text(glyph.to_string()).font(FONT).size(16)
}

/// The one of iced's drop-down lists.
pub fn arrow<'a>() -> Text<'a> {
    use iced::advanced::text::Renderer;
    text(iced::Renderer::ARROW_DOWN_ICON).font(iced::Renderer::ICON_FONT)
}
