//! What Ctrl+V pastes, photos too: iced only reads text there.

use iced::Task;

use crate::photos::Photo;

/// What the clipboard has for a note.
#[derive(Debug, Clone)]
pub enum Found {
    Text(String),
    Photos(Vec<Photo>),
    /// Why it can't be read.
    Problem(String),
}

#[cfg(windows)]
pub use windows::{read, read_text};

#[cfg(windows)]
mod windows {
    use super::*;
    use std::path::PathBuf;

    use clipboard_win::{Clipboard, SysResult, formats, raw};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;

    enum Copied {
        Files(Vec<PathBuf>),
        Png(Vec<u8>),
        /// As Windows keeps pictures: a BMP without the start of its file.
        Dib(Vec<u8>),
    }

    /// How browsers and others also copy a picture, with its transparency.
    fn png() -> u32 {
        raw::register_format("PNG").map_or(0, Into::into)
    }

    /// True if Ctrl+V is about photos. Programs such as Excel copy a picture
    /// with the text: then it's about the text.
    fn has_photos() -> bool {
        let there = raw::is_format_avail;
        let picture = there(formats::CF_DIB) || there(png());
        there(formats::CF_HDROP) || picture && !there(formats::CF_UNICODETEXT)
    }

    /// With the app's window, so a program that hands over what was copied
    /// knows who asks; iced doesn't say it. This runs on the thread of the
    /// window.
    fn open() -> SysResult<Clipboard> {
        // SAFETY: it only reads which one it is.
        Clipboard::new_attempts_for(unsafe { GetActiveWindow() }, 10)
    }

    /// The text to paste, if there is some.
    pub fn read_text() -> Task<Option<String>> {
        let mut text = Vec::new();
        let read = open().and_then(|_open| raw::get_string(&mut text));
        Task::done(read.ok().and_then(|_| String::from_utf8(text).ok()))
    }

    fn copied() -> SysResult<Copied> {
        let _open = open()?;
        let mut bytes = Vec::new();
        if raw::is_format_avail(formats::CF_HDROP) {
            let mut files = Vec::new();
            raw::get_file_list_path(&mut files)?;
            Ok(Copied::Files(files))
        } else if raw::is_format_avail(png()) {
            raw::get_vec(png(), &mut bytes)?;
            Ok(Copied::Png(bytes))
        } else {
            raw::get_vec(formats::CF_DIB, &mut bytes)?;
            Ok(Copied::Dib(bytes))
        }
    }

    pub fn read() -> Task<Found> {
        if !has_photos() {
            return read_text().map(|text| Found::Text(text.unwrap_or_default()));
        }
        let copied = copied();
        // Making a PNG of a whole screen takes a moment.
        let photos = move || match copied.map_err(|error| error.to_string())? {
            Copied::Files(files) => Ok(files.into_iter().map(Photo::File).collect()),
            Copied::Png(bytes) => Ok(vec![Photo::Copied(bytes.into())]),
            Copied::Dib(bytes) => {
                let png = crate::photos::png_from_dib(&bytes).map_err(|error| error.to_string())?;
                Ok(vec![Photo::Copied(png.into())])
            }
        };
        Task::perform(crate::blocking(photos), |photos| {
            photos.map_or_else(Found::Problem, Found::Photos)
        })
    }
}

#[cfg(unix)]
pub use unix::{read, read_text};

#[cfg(unix)]
mod unix {
    use super::*;
    use std::ffi::OsString;
    use std::io;
    use std::os::unix::ffi::OsStringExt;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};

    use crate::i18n::t_with;

    pub fn read_text() -> Task<Option<String>> {
        iced::clipboard::read()
    }

    /// Text comes from iced. For the rest there are the desktops' own programs,
    /// that only run if there is no text, or if it could be a list of files.
    pub fn read() -> Task<Found> {
        iced::clipboard::read().then(|text| match text {
            Some(text) if !text.starts_with('/') && !text.starts_with("file://") => {
                Task::done(Found::Text(text))
            }
            text => Task::perform(crate::blocking(move || photos(text)), |found| found),
        })
    }

    fn photos(text: Option<String>) -> Found {
        let (program, package) = match std::env::var_os("WAYLAND_DISPLAY") {
            Some(display) if !display.is_empty() => ("wl-paste", "wl-clipboard"),
            _ => ("xclip", "xclip"),
        };
        let ask = |kind: &str| {
            let mut command = Command::new(program);
            match program {
                "xclip" => command.args(["-selection", "clipboard", "-out", "-target", kind]),
                _ => command.args(["--no-newline", "--type", kind]),
            };
            let output = command.stdin(Stdio::null()).stderr(Stdio::null()).output()?;
            let there = output.status.success();
            Ok::<_, io::Error>(if there { output.stdout } else { Vec::new() })
        };
        let found = ask("text/uri-list").and_then(|list| {
            let files = files(&String::from_utf8_lossy(&list));
            if !files.is_empty() || text.is_some() {
                return Ok(files.into_iter().map(Photo::File).collect());
            }
            let picture = ask("image/png")?;
            // Some programs give what they have whatever is asked.
            Ok(match picture.starts_with(b"\x89PNG") {
                true => vec![Photo::Copied(picture.into())],
                false => vec![],
            })
        });
        match (found, text) {
            (Ok(photos), _) if !photos.is_empty() => Found::Photos(photos),
            (_, Some(text)) => Found::Text(text),
            // Neither text nor photos.
            (Ok(none), None) => Found::Photos(none),
            (Err(error), None) if error.kind() == io::ErrorKind::NotFound => {
                Found::Problem(t_with("paste-needs", &[("program", package.to_owned())]))
            }
            (Err(error), None) => Found::Problem(error.to_string()),
        }
    }

    /// The files of a list such as `file:///home/a%20b.png`, one per line.
    pub fn files(list: &str) -> Vec<PathBuf> {
        let paths = list.lines().filter_map(|line| {
            let line = line.trim().strip_prefix("file://")?;
            let mut rest = line[line.find('/')?..].bytes();
            let mut path = Vec::new();
            while let Some(byte) = rest.next() {
                path.push(match byte {
                    b'%' => {
                        let digits = [rest.next()?, rest.next()?];
                        u8::from_str_radix(str::from_utf8(&digits).ok()?, 16).ok()?
                    }
                    byte => byte,
                });
            }
            Some(OsString::from_vec(path).into())
        });
        paths.collect()
    }
}

#[cfg(all(test, unix))]
#[test]
fn lists_of_files_are_read() {
    let list = "# comment\r\nfile:///home/a%20b/perch%C3%A9.png\r\nfile://pc/x.jpg\n\
        https://a/b.png\n/x\nfile:///bad%2\n";
    let files = unix::files(list);
    assert_eq!(files, ["/home/a b/perché.png", "/x.jpg"].map(std::path::PathBuf::from));
}
