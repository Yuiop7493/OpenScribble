//! The look: one dark theme with a soft blue accent, the Inter font, and the
//! styles of the app's buttons, panels and fields.

use std::sync::LazyLock;

use iced::overlay::menu;
use iced::theme::Palette;
use iced::widget::{button, container, pick_list, scrollable, text_editor, text_input};
use iced::{Background, Border, Color, Font, Theme, border, font};

/// Inter (SIL Open Font License, `assets/fonts/LICENSE-inter.txt`), built
/// into the app so it looks the same everywhere: Latin, Greek and Cyrillic;
/// other scripts come from the system's fonts. The bold italic is the bold,
/// slanted as much as the italic.
pub const FONTS: [&[u8]; 5] = [
    include_bytes!("../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
    include_bytes!("../assets/fonts/Inter-Bold.ttf"),
    include_bytes!("../assets/fonts/Inter-Italic.ttf"),
    include_bytes!("../assets/fonts/Inter-BoldItalic.ttf"),
];
pub const FONT: Font = Font::with_name("Inter");
pub const SEMIBOLD: Font = Font {
    weight: font::Weight::Semibold,
    ..FONT
};
/// For writing Markdown, where signs count.
pub const CODE: Font = Font::MONOSPACE;

pub const BACKGROUND: Color = Color::from_rgb8(0x14, 0x15, 0x1a);
pub const SIDEBAR: Color = Color::from_rgb8(0x19, 0x1a, 0x20);
pub const SURFACE: Color = Color::from_rgb8(0x22, 0x23, 0x2b);
pub const HOVER: Color = Color::from_rgb8(0x29, 0x2a, 0x33);
pub const LINE: Color = Color::from_rgb8(0x2e, 0x2f, 0x39);
pub const TEXT: Color = Color::from_rgb8(0xe6, 0xe7, 0xeb);
pub const MUTED: Color = Color::from_rgb8(0x8b, 0x8e, 0x99);
pub const ACCENT: Color = Color::from_rgb8(0x7c, 0x9c, 0xff);
pub const WARNING: Color = Color::from_rgb8(0xf2, 0xc0, 0x5c);
pub const DANGER: Color = Color::from_rgb8(0xf0, 0x6a, 0x6a);

pub static THEME: LazyLock<Theme> = LazyLock::new(|| {
    Theme::custom(
        "OpenScribble",
        Palette {
            background: BACKGROUND,
            text: TEXT,
            primary: ACCENT,
            success: Color::from_rgb8(0x5f, 0xd3, 0x8d),
            warning: WARNING,
            danger: DANGER,
        },
    )
});

fn button_style(background: Option<Color>, text: Color, radius: f32) -> button::Style {
    button::Style {
        background: background.map(Background::Color),
        text_color: text,
        border: border::rounded(radius),
        ..button::Style::default()
    }
}

/// Icon buttons: no background until the pointer is on them.
pub fn ghost(_theme: &Theme, status: button::Status) -> button::Style {
    match status {
        button::Status::Active => button_style(None, MUTED, 8.0),
        button::Status::Hovered => button_style(Some(HOVER), TEXT, 8.0),
        button::Status::Pressed => button_style(Some(LINE), TEXT, 8.0),
        button::Status::Disabled => button_style(None, MUTED.scale_alpha(0.35), 8.0),
    }
}

/// The same for what can't be undone.
pub fn ghost_danger(theme: &Theme, status: button::Status) -> button::Style {
    let style = ghost(theme, status);
    match status {
        button::Status::Disabled => style,
        _ => button::Style {
            text_color: DANGER,
            ..style
        },
    }
}

pub fn primary(_theme: &Theme, status: button::Status) -> button::Style {
    filled(ACCENT, Color::from_rgb8(0x9a, 0xb3, 0xff), status)
}

/// For what can't be undone.
pub fn danger(_theme: &Theme, status: button::Status) -> button::Style {
    filled(DANGER, Color::from_rgb8(0xf5, 0x8f, 0x8f), status)
}

fn filled(color: Color, hovered: Color, status: button::Status) -> button::Style {
    let dark = Color::from_rgb8(0x10, 0x11, 0x16);
    match status {
        button::Status::Active => button_style(Some(color), dark, 8.0),
        button::Status::Hovered | button::Status::Pressed => {
            button_style(Some(hovered), dark, 8.0)
        }
        button::Status::Disabled => button_style(Some(color.scale_alpha(0.4)), dark, 8.0),
    }
}

pub fn secondary(_theme: &Theme, status: button::Status) -> button::Style {
    match status {
        button::Status::Active => button_style(Some(SURFACE), TEXT, 8.0),
        button::Status::Hovered | button::Status::Pressed => button_style(Some(HOVER), TEXT, 8.0),
        button::Status::Disabled => button_style(Some(SURFACE), MUTED, 8.0),
    }
}

/// A note in the list: highlighted when open, softly on hover.
pub fn note(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let background = match (selected, status) {
            (true, _) => Some(SURFACE),
            (false, button::Status::Hovered | button::Status::Pressed) => {
                Some(SURFACE.scale_alpha(0.6))
            }
            (false, _) => None,
        };
        button_style(background, TEXT, 10.0)
    }
}

/// One half of a switch: Notes / Markdown, Edit / Preview.
pub fn segment(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| match (active, status) {
        (true, _) => button_style(Some(LINE), TEXT, 7.0),
        (false, button::Status::Hovered | button::Status::Pressed) => {
            button_style(None, TEXT, 7.0)
        }
        (false, _) => button_style(None, MUTED, 7.0),
    }
}

pub fn sidebar(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(SIDEBAR.into()),
        ..container::Style::default()
    }
}

/// Thin lines between areas.
pub fn divider(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(LINE.into()),
        ..container::Style::default()
    }
}

pub fn switch(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(SURFACE.into()),
        border: border::rounded(10),
        ..container::Style::default()
    }
}

/// Dims the window behind a card.
pub fn backdrop(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Color::from_rgba8(0x08, 0x09, 0x0c, 0.6).into()),
        ..container::Style::default()
    }
}

/// The screens shown over a note (password, settings...). No shadow: tiny-skia
/// draws it whole at each small change, over what doesn't change, so with every
/// key and blink of the cursor the screen would get darker.
pub fn card(_theme: &Theme) -> container::Style {
    container::Style {
        text_color: Some(TEXT),
        background: Some(SIDEBAR.into()),
        border: Border {
            color: LINE,
            width: 1.0,
            radius: 16.0.into(),
        },
        ..container::Style::default()
    }
}

pub fn tooltip(_theme: &Theme) -> container::Style {
    container::Style {
        text_color: Some(TEXT),
        background: Some(SURFACE.into()),
        border: Border {
            color: LINE,
            width: 1.0,
            radius: 6.0.into(),
        },
        ..container::Style::default()
    }
}

/// The writing area: no box around it, just the text.
pub fn editor(_theme: &Theme, _status: text_editor::Status) -> text_editor::Style {
    text_editor::Style {
        background: Background::Color(Color::TRANSPARENT),
        border: Border::default(),
        placeholder: MUTED.scale_alpha(0.7),
        value: TEXT,
        selection: ACCENT.scale_alpha(0.3),
    }
}

pub fn input(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let focused = matches!(status, text_input::Status::Focused { .. });
    text_input::Style {
        background: Background::Color(BACKGROUND),
        border: Border {
            color: if focused { ACCENT } else { LINE },
            width: 1.0,
            radius: 8.0.into(),
        },
        placeholder: MUTED,
        value: TEXT,
        selection: ACCENT.scale_alpha(0.3),
        ..text_input::default(theme, status)
    }
}

/// A field that opens the list of its values.
pub fn choice(_theme: &Theme, status: pick_list::Status) -> pick_list::Style {
    let background = match status {
        pick_list::Status::Active => SURFACE,
        pick_list::Status::Hovered | pick_list::Status::Opened { .. } => HOVER,
    };
    pick_list::Style {
        text_color: TEXT,
        placeholder_color: MUTED,
        handle_color: MUTED,
        background: background.into(),
        border: border::rounded(8),
    }
}

/// The list opened by a `choice`.
pub fn choices(_theme: &Theme) -> menu::Style {
    menu::Style {
        background: SURFACE.into(),
        border: border::rounded(8).color(LINE).width(1),
        text_color: TEXT,
        selected_text_color: TEXT,
        selected_background: LINE.into(),
        shadow: iced::Shadow::default(),
    }
}

/// Thin scrollbars that stay out of the way.
pub fn scrollbar(theme: &Theme, status: scrollable::Status) -> scrollable::Style {
    let mut style = scrollable::default(theme, status);
    for rail in [&mut style.vertical_rail, &mut style.horizontal_rail] {
        rail.background = None;
        rail.scroller.background = LINE.into();
        rail.scroller.border = border::rounded(4);
    }
    style
}
