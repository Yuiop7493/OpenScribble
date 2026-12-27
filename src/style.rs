//! The look: a dark theme and a light one, with a soft blue accent, the Inter
//! font, and the styles of the app's buttons, panels and fields.

use std::sync::LazyLock;

use iced::overlay::menu;
use iced::theme::Palette;
use iced::widget::{button, container, pick_list, scrollable, text, text_editor, text_input};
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

/// The colours of a theme.
pub struct Colors {
    pub background: Color,
    pub sidebar: Color,
    pub surface: Color,
    pub hover: Color,
    pub line: Color,
    pub text: Color,
    pub muted: Color,
    pub accent: Color,
    pub accent_hover: Color,
    pub success: Color,
    pub warning: Color,
    pub danger: Color,
    pub danger_hover: Color,
    /// The text of the buttons filled with a colour.
    pub on_fill: Color,
    /// Over the window, behind a card.
    pub shade: Color,
}

pub static DARK: Colors = Colors {
    background: Color::from_rgb8(0x14, 0x15, 0x1a),
    sidebar: Color::from_rgb8(0x19, 0x1a, 0x20),
    surface: Color::from_rgb8(0x22, 0x23, 0x2b),
    hover: Color::from_rgb8(0x29, 0x2a, 0x33),
    line: Color::from_rgb8(0x2e, 0x2f, 0x39),
    text: Color::from_rgb8(0xe6, 0xe7, 0xeb),
    muted: Color::from_rgb8(0x8b, 0x8e, 0x99),
    accent: Color::from_rgb8(0x7c, 0x9c, 0xff),
    accent_hover: Color::from_rgb8(0x9a, 0xb3, 0xff),
    success: Color::from_rgb8(0x5f, 0xd3, 0x8d),
    warning: Color::from_rgb8(0xf2, 0xc0, 0x5c),
    danger: Color::from_rgb8(0xf0, 0x6a, 0x6a),
    danger_hover: Color::from_rgb8(0xf5, 0x8f, 0x8f),
    on_fill: Color::from_rgb8(0x10, 0x11, 0x16),
    shade: Color::from_rgba8(0x08, 0x09, 0x0c, 0.6),
};

pub static LIGHT: Colors = Colors {
    background: Color::from_rgb8(0xfd, 0xfd, 0xfe),
    sidebar: Color::from_rgb8(0xf3, 0xf4, 0xf7),
    surface: Color::from_rgb8(0xe6, 0xe8, 0xee),
    hover: Color::from_rgb8(0xdc, 0xdf, 0xe7),
    line: Color::from_rgb8(0xd0, 0xd3, 0xdd),
    text: Color::from_rgb8(0x1d, 0x1f, 0x26),
    muted: Color::from_rgb8(0x5a, 0x5e, 0x6b),
    accent: Color::from_rgb8(0x3a, 0x5b, 0xd9),
    accent_hover: Color::from_rgb8(0x2c, 0x49, 0xb8),
    success: Color::from_rgb8(0x1b, 0x7a, 0x43),
    warning: Color::from_rgb8(0x8f, 0x58, 0x00),
    danger: Color::from_rgb8(0xc4, 0x2f, 0x2f),
    danger_hover: Color::from_rgb8(0xa3, 0x22, 0x22),
    on_fill: Color::WHITE,
    shade: Color::from_rgba8(0x1d, 0x1f, 0x26, 0.35),
};

fn made_of(name: &'static str, colors: &Colors) -> Theme {
    Theme::custom(
        name,
        Palette {
            background: colors.background,
            text: colors.text,
            primary: colors.accent,
            success: colors.success,
            warning: colors.warning,
            danger: colors.danger,
        },
    )
}

pub fn theme(light: bool) -> Theme {
    static THEMES: LazyLock<[Theme; 2]> =
        LazyLock::new(|| [made_of("Dark", &DARK), made_of("Light", &LIGHT)]);
    THEMES[usize::from(light)].clone()
}

pub fn colors(theme: &Theme) -> &'static Colors {
    if theme.extended_palette().is_dark { &DARK } else { &LIGHT }
}

fn colored(color: Color) -> text::Style {
    text::Style { color: Some(color) }
}

pub fn normal_text(theme: &Theme) -> text::Style {
    colored(colors(theme).text)
}

pub fn muted_text(theme: &Theme) -> text::Style {
    colored(colors(theme).muted)
}

pub fn faint_text(theme: &Theme) -> text::Style {
    colored(colors(theme).line)
}

pub fn accent_text(theme: &Theme) -> text::Style {
    colored(colors(theme).accent)
}

pub fn warning_text(theme: &Theme) -> text::Style {
    colored(colors(theme).warning)
}

pub fn danger_text(theme: &Theme) -> text::Style {
    colored(colors(theme).danger)
}

#[cfg(test)]
#[test]
fn texts_can_be_read_on_every_background() {
    for theme in [theme(false), theme(true)] {
        let c = colors(&theme);
        for behind in [c.background, c.sidebar, c.surface] {
            for text in [c.text, c.muted, c.accent, c.warning, c.danger] {
                let contrast = text.relative_contrast(behind);
                assert!(contrast >= 4.5, "{theme}: {text:?} on {behind:?}: {contrast}");
            }
        }
        for fill in [c.accent, c.accent_hover, c.danger, c.danger_hover] {
            assert!(c.on_fill.relative_contrast(fill) >= 4.5, "{theme}: {fill:?}");
        }
    }
}

fn button_style(background: Option<Color>, text: Color, radius: f32) -> button::Style {
    button::Style {
        background: background.map(Background::Color),
        text_color: text,
        border: border::rounded(radius),
        ..button::Style::default()
    }
}

/// Icon buttons: no background until the pointer is on them.
pub fn ghost(theme: &Theme, status: button::Status) -> button::Style {
    let colors = colors(theme);
    match status {
        button::Status::Active => button_style(None, colors.muted, 8.0),
        button::Status::Hovered => button_style(Some(colors.hover), colors.text, 8.0),
        button::Status::Pressed => button_style(Some(colors.line), colors.text, 8.0),
        button::Status::Disabled => button_style(None, colors.muted.scale_alpha(0.35), 8.0),
    }
}

/// The same for what can't be undone.
pub fn ghost_danger(theme: &Theme, status: button::Status) -> button::Style {
    let colors = colors(theme);
    let style = ghost(theme, status);
    match status {
        button::Status::Disabled => style,
        _ => button::Style {
            text_color: colors.danger,
            ..style
        },
    }
}

pub fn primary(theme: &Theme, status: button::Status) -> button::Style {
    let colors = colors(theme);
    filled(colors.accent, colors.accent_hover, colors.on_fill, status)
}

/// For what can't be undone.
pub fn danger(theme: &Theme, status: button::Status) -> button::Style {
    let colors = colors(theme);
    filled(colors.danger, colors.danger_hover, colors.on_fill, status)
}

fn filled(color: Color, hovered: Color, text: Color, status: button::Status) -> button::Style {
    match status {
        button::Status::Active => button_style(Some(color), text, 8.0),
        button::Status::Hovered | button::Status::Pressed => {
            button_style(Some(hovered), text, 8.0)
        }
        button::Status::Disabled => button_style(Some(color.scale_alpha(0.4)), text, 8.0),
    }
}

pub fn secondary(theme: &Theme, status: button::Status) -> button::Style {
    let colors = colors(theme);
    match status {
        button::Status::Active => button_style(Some(colors.surface), colors.text, 8.0),
        button::Status::Hovered | button::Status::Pressed => {
            button_style(Some(colors.hover), colors.text, 8.0)
        }
        button::Status::Disabled => button_style(Some(colors.surface), colors.muted, 8.0),
    }
}

/// A note in the list: highlighted when open, softly on hover.
pub fn note(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let colors = colors(theme);
        let background = match (selected, status) {
            (true, _) => Some(colors.surface),
            (false, button::Status::Hovered | button::Status::Pressed) => {
                Some(colors.surface.scale_alpha(0.6))
            }
            (false, _) => None,
        };
        button_style(background, colors.text, 10.0)
    }
}

/// One half of a switch: Notes / Markdown, Edit / Preview.
pub fn segment(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let colors = colors(theme);
        match (active, status) {
            (true, _) => button_style(Some(colors.line), colors.text, 7.0),
            (false, button::Status::Hovered | button::Status::Pressed) => {
                button_style(None, colors.text, 7.0)
            }
            (false, _) => button_style(None, colors.muted, 7.0),
        }
    }
}

pub fn sidebar(theme: &Theme) -> container::Style {
    let colors = colors(theme);
    container::Style {
        background: Some(colors.sidebar.into()),
        ..container::Style::default()
    }
}

/// Thin lines between areas.
pub fn divider(theme: &Theme) -> container::Style {
    let colors = colors(theme);
    container::Style {
        background: Some(colors.line.into()),
        ..container::Style::default()
    }
}

pub fn switch(theme: &Theme) -> container::Style {
    let colors = colors(theme);
    container::Style {
        background: Some(colors.surface.into()),
        border: border::rounded(10),
        ..container::Style::default()
    }
}

/// Dims the window behind a card.
pub fn backdrop(theme: &Theme) -> container::Style {
    let colors = colors(theme);
    container::Style {
        background: Some(colors.shade.into()),
        ..container::Style::default()
    }
}

/// The screens shown over a note (password, settings...). No shadow: tiny-skia
/// draws it whole at each small change, over what doesn't change, so with every
/// key and blink of the cursor the screen would get darker.
pub fn card(theme: &Theme) -> container::Style {
    let colors = colors(theme);
    container::Style {
        text_color: Some(colors.text),
        background: Some(colors.sidebar.into()),
        border: Border {
            color: colors.line,
            width: 1.0,
            radius: 16.0.into(),
        },
        ..container::Style::default()
    }
}

pub fn tooltip(theme: &Theme) -> container::Style {
    let colors = colors(theme);
    container::Style {
        text_color: Some(colors.text),
        background: Some(colors.surface.into()),
        border: Border {
            color: colors.line,
            width: 1.0,
            radius: 6.0.into(),
        },
        ..container::Style::default()
    }
}

/// The writing area: no box around it, just the text.
pub fn editor(theme: &Theme, _status: text_editor::Status) -> text_editor::Style {
    let colors = colors(theme);
    text_editor::Style {
        background: Background::Color(Color::TRANSPARENT),
        border: Border::default(),
        placeholder: colors.muted.scale_alpha(0.7),
        value: colors.text,
        selection: colors.accent.scale_alpha(0.3),
    }
}

pub fn input(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let colors = colors(theme);
    let focused = matches!(status, text_input::Status::Focused { .. });
    text_input::Style {
        background: Background::Color(colors.background),
        border: Border {
            color: if focused { colors.accent } else { colors.line },
            width: 1.0,
            radius: 8.0.into(),
        },
        placeholder: colors.muted,
        value: colors.text,
        selection: colors.accent.scale_alpha(0.3),
        ..text_input::default(theme, status)
    }
}

/// A field that opens the list of its values.
pub fn choice(theme: &Theme, status: pick_list::Status) -> pick_list::Style {
    let colors = colors(theme);
    let background = match status {
        pick_list::Status::Active => colors.surface,
        pick_list::Status::Hovered | pick_list::Status::Opened { .. } => colors.hover,
    };
    pick_list::Style {
        text_color: colors.text,
        placeholder_color: colors.muted,
        handle_color: colors.muted,
        background: background.into(),
        border: border::rounded(8),
    }
}

/// The list opened by a `choice`.
pub fn choices(theme: &Theme) -> menu::Style {
    let colors = colors(theme);
    menu::Style {
        background: colors.surface.into(),
        border: border::rounded(8).color(colors.line).width(1),
        text_color: colors.text,
        selected_text_color: colors.text,
        selected_background: colors.line.into(),
        shadow: iced::Shadow::default(),
    }
}

/// Thin scrollbars that stay out of the way.
pub fn scrollbar(theme: &Theme, status: scrollable::Status) -> scrollable::Style {
    let colors = colors(theme);
    let mut style = scrollable::default(theme, status);
    for rail in [&mut style.vertical_rail, &mut style.horizontal_rail] {
        rail.background = None;
        rail.scroller.background = colors.line.into();
        rail.scroller.border = border::rounded(4);
    }
    style
}
