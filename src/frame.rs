//! Where the window is: the app opens it as the user left it, and the first
//! time in a size that suits the screen.

use iced::window::{self, Id};
use iced::{Point, Size, Task};

/// In pixels on Windows; elsewhere in those of iced, that are bigger on a
/// sharp screen. When it's maximized, where it goes after that.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub maximized: bool,
}

impl Frame {
    /// As the settings write it.
    pub fn read(text: &str) -> Option<Self> {
        let (numbers, maximized) = match text.strip_suffix(" maximized") {
            Some(numbers) => (numbers, true),
            None => (text, false),
        };
        let numbers: Vec<i32> = numbers.split(' ').map(|n| n.parse().unwrap_or(0)).collect();
        let [x, y, width, height] = numbers[..] else {
            return None;
        };
        (width > 0 && height > 0).then_some(Self {
            x,
            y,
            width,
            height,
            maximized,
        })
    }

    pub fn write(&self) -> String {
        let maximized = if self.maximized { " maximized" } else { "" };
        format!(
            "{} {} {} {}{maximized}",
            self.x, self.y, self.width, self.height
        )
    }
}

/// The size of the first window on a screen like this.
pub fn first_size(screen: Size) -> Size {
    let (width, height) = (screen.width * 0.7, screen.height * 0.8);
    Size::new(width.min(1500.0), height.min(1000.0)).max(MIN_SIZE)
}

/// Narrower than this, the toolbar's buttons don't fit.
pub const MIN_SIZE: Size = Size::new(760.0, 450.0);

/// How the window has to be made. With `None` it's the first time: it's in the
/// middle of the screen once it has the size for it.
pub fn settings(frame: Option<Frame>) -> window::Settings {
    let middle = |_, screen: Size| {
        let size = first_size(screen);
        Point::new(
            (screen.width - size.width) / 2.0,
            (screen.height - size.height) / 2.0,
        )
    };
    let mut settings = window::Settings {
        size: Size::new(1000.0, 700.0),
        min_size: Some(MIN_SIZE),
        position: window::Position::SpecificWith(middle),
        // `show` does it, when it's in its place.
        visible: false,
        ..window::Settings::default()
    };
    if let Some(frame) = frame.filter(|_| cfg!(not(windows))) {
        settings.size = Size::new(frame.width as f32, frame.height as f32);
        settings.position = window::Position::Specific(Point::new(frame.x as f32, frame.y as f32));
    }
    settings
}

pub fn show<T: Send + 'static>(id: Id) -> Task<T> {
    window::set_mode(id, window::Mode::Windowed)
}

#[cfg(windows)]
pub use windows::{of, put};

/// iced doesn't know where a maximized window was before, nor if the screen it
/// was on is still there.
#[cfg(windows)]
mod windows {
    use super::*;
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowPlacement, SW_HIDE, SW_SHOWMAXIMIZED, SW_SHOWMINIMIZED, SetWindowPlacement,
        WINDOWPLACEMENT, WPF_RESTORETOMAXIMIZED,
    };

    fn placement() -> WINDOWPLACEMENT {
        WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        }
    }

    /// Where the window is.
    pub fn of(id: Id, _before: Option<Frame>) -> Task<Frame> {
        window::raw_id::<()>(id).map(Some).and_then(|window| {
            let mut now = placement();
            // SAFETY: `now` is what Windows fills in; it refuses a window that is gone.
            let done = unsafe { GetWindowPlacement(window as HWND, &mut now) };
            let RECT {
                left,
                top,
                right,
                bottom,
            } = now.rcNormalPosition;
            let minimized = now.showCmd == SW_SHOWMINIMIZED as u32;
            let frame = Frame {
                x: left,
                y: top,
                width: right - left,
                height: bottom - top,
                maximized: now.showCmd == SW_SHOWMAXIMIZED as u32
                    || minimized && now.flags & WPF_RESTORETOMAXIMIZED != 0,
            };
            if done != 0 {
                Task::done(frame)
            } else {
                Task::none()
            }
        })
    }

    /// Puts the window, still hidden, where it was. Windows moves it if no
    /// screen is there any more.
    pub fn put<T: Send + 'static>(id: Id, frame: Frame) -> Task<T> {
        let Frame {
            x,
            y,
            width,
            height,
            maximized,
        } = frame;
        let placed = window::raw_id::<()>(id).then(move |window| {
            let place = WINDOWPLACEMENT {
                showCmd: SW_HIDE as u32,
                rcNormalPosition: RECT {
                    left: x,
                    top: y,
                    right: x.saturating_add(width),
                    bottom: y.saturating_add(height),
                },
                ..placement()
            };
            // Twice: on a screen with bigger letters winit makes the window
            // bigger too as it gets there, and here the size is right already.
            for _ in 0..2 {
                // SAFETY: `place` is complete; Windows refuses a window that is gone.
                unsafe { SetWindowPlacement(window as HWND, &place) };
            }
            Task::none()
        });
        placed.chain(window::maximize(id, maximized))
    }
}

/// Where the window is. On Wayland nobody knows: the desktop decides.
// shortcut: a size chosen just before maximizing is lost, it goes back to the
// one from `before`. Follow the window as it changes if somebody misses it.
#[cfg(not(windows))]
pub fn of(id: Id, before: Option<Frame>) -> Task<Frame> {
    window::size(id).then(move |size| {
        window::is_maximized(id).then(move |maximized| {
            window::position(id).map(move |position| {
                let position = position.unwrap_or_default();
                let now = Frame {
                    x: position.x.round() as i32,
                    y: position.y.round() as i32,
                    width: size.width.round() as i32,
                    height: size.height.round() as i32,
                    maximized,
                };
                match before {
                    Some(before) if maximized => Frame {
                        maximized,
                        ..before
                    },
                    _ => now,
                }
            })
        })
    })
}

/// `settings` did the rest: X11 doesn't maximize a window that is still hidden.
#[cfg(not(windows))]
pub fn put<T: Send + 'static>(id: Id, frame: Frame) -> Task<T> {
    if !frame.maximized {
        return Task::none();
    }
    show(id).chain(window::maximize(id, true))
}

#[cfg(test)]
#[test]
fn a_frame_survives_a_restart() {
    for (text, maximized) in [("-8 20 1000 700", false), ("5 5 800 600 maximized", true)] {
        let frame = Frame::read(text).unwrap();
        assert_eq!((frame.write().as_str(), frame.maximized), (text, maximized));
    }
    for text in [
        "",
        "maximized",
        "1 2 3",
        "1 2 0 4",
        "1 2 3 -4",
        "1 2 3 4 5",
        "1 2 3 4x",
        "a b c d",
    ] {
        assert_eq!(Frame::read(text), None, "{text}");
    }
    let sizes = [
        (1920.0, 1080.0),
        (1366.0, 768.0),
        (3840.0, 2160.0),
        (800.0, 480.0),
    ];
    let sizes = sizes.map(|(width, height)| first_size(Size::new(width, height)));
    let expected = [
        (1344.0, 864.0),
        (956.2, 614.4),
        (1500.0, 1000.0),
        (760.0, 450.0),
    ];
    assert_eq!(
        sizes,
        expected.map(|(width, height)| Size::new(width, height))
    );
}
