//! The system's trash, so a note deleted by mistake can come back.

use std::io;
use std::path::PathBuf;

/// Moves `files` to the trash. Where there is none, as on a network drive,
/// Windows asks if they can be deleted: after a "no" they are still there.
#[cfg(all(windows, not(test)))]
pub use windows::put;

/// The files' folders have to be on this computer's disks: from another disk
/// they are copied.
#[cfg(all(unix, not(test)))]
pub use unix::put;

/// Tests leave the real trash alone.
#[cfg(test)]
pub fn put(files: &[PathBuf]) -> io::Result<()> {
    let trash =
        std::env::temp_dir().join(format!("openscribble-test-trash-{}", std::process::id()));
    std::fs::create_dir_all(&trash)?;
    for file in files {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let (stem, suffix) = name.split_once('.').unwrap_or((&name, "x"));
        std::fs::rename(file, crate::storage::unused_name(&trash, stem, suffix, "-"))?;
    }
    Ok(())
}

#[cfg(windows)]
#[cfg_attr(test, allow(dead_code))]
mod windows {
    use super::*;
    use std::os::windows::ffi::OsStrExt;

    use windows_sys::Win32::UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
        FOF_WANTNUKEWARNING, SHFILEOPSTRUCTW, SHFileOperationW,
    };

    pub fn put(files: &[PathBuf]) -> io::Result<()> {
        // Each path ends with a zero, and the list with another one.
        let mut list = Vec::new();
        for file in files {
            list.extend(
                std::path::absolute(file)?
                    .as_os_str()
                    .encode_wide()
                    .chain([0]),
            );
        }
        if list.is_empty() {
            return Ok(());
        }
        list.push(0);
        // On another thread: its messages would come to the app's window while
        // it's still busy with this.
        let result = std::thread::spawn(move || {
            let flags = FOF_ALLOWUNDO
                | FOF_NOCONFIRMATION
                | FOF_NOERRORUI
                | FOF_SILENT
                | FOF_WANTNUKEWARNING;
            let mut task = SHFILEOPSTRUCTW {
                wFunc: FO_DELETE,
                pFrom: list.as_ptr(),
                fFlags: flags as u16,
                ..Default::default()
            };
            // SAFETY: `list` lives until the end and is written as Windows wants.
            unsafe { SHFileOperationW(&mut task) }
        });
        match result.join().expect("the trash thread panicked") {
            0 => Ok(()),
            // Not one of the usual error numbers of Windows.
            code => Err(io::Error::other(format!(
                "{} ({code:#x})",
                crate::i18n::t("trash-failed")
            ))),
        }
    }
}

/// As freedesktop.org says: the file goes in `Trash/files`, and `Trash/info`
/// says where it was.
#[cfg(unix)]
#[cfg_attr(test, allow(dead_code))]
mod unix {
    use super::*;
    use std::fmt::Write as _;
    use std::fs;
    use std::io::Write as _;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::DirBuilderExt;
    use std::path::Path;

    pub fn put(files: &[PathBuf]) -> io::Result<()> {
        let trash = dirs::data_dir()
            .ok_or(io::ErrorKind::NotFound)?
            .join("Trash");
        files.iter().try_for_each(|file| put_in(&trash, file))
    }

    pub fn put_in(trash: &Path, file: &Path) -> io::Result<()> {
        let (files, infos) = (trash.join("files"), trash.join("info"));
        for folder in [&files, &infos] {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(folder)?;
        }
        let mut path = String::new();
        for &byte in std::path::absolute(file)?.as_os_str().as_bytes() {
            if byte.is_ascii_alphanumeric() || b"/-_.~".contains(&byte) {
                path.push(byte.into());
            } else {
                let _ = write!(path, "%{byte:02X}");
            }
        }
        let info = format!("[Trash Info]\nPath={path}\nDeletionDate={}\n", now());
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        // Making the information file reserves the name.
        let mut number = 1;
        let (place, about) = loop {
            let name = match number {
                1 => name.to_string(),
                _ => format!("{number} {name}"),
            };
            let about = infos.join(format!("{name}.trashinfo"));
            match fs::File::create_new(&about) {
                Ok(mut open) if !files.join(&name).exists() => {
                    open.write_all(info.as_bytes())?;
                    break (files.join(name), about);
                }
                Ok(_) => fs::remove_file(about)?,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
            number += 1;
        };
        let moved = match fs::rename(file, &place) {
            Err(error) if error.kind() == io::ErrorKind::CrossesDevices => {
                fs::copy(file, &place).and_then(|_| fs::remove_file(file))
            }
            moved => moved,
        };
        // Unless the copy is the only one left.
        if moved.is_err() && (file.exists() || !place.exists()) {
            let _ = fs::remove_file(place);
            let _ = fs::remove_file(about);
        }
        moved
    }

    /// The local time, as `2026-12-26T09:05:00`.
    fn now() -> String {
        // SAFETY: `localtime_r` writes in `parts`, that is all numbers.
        let parts = unsafe {
            let time = libc::time(std::ptr::null_mut());
            let mut parts: libc::tm = std::mem::zeroed();
            libc::localtime_r(&time, &mut parts);
            parts
        };
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            parts.tm_year + 1900,
            parts.tm_mon + 1,
            parts.tm_mday,
            parts.tm_hour,
            parts.tm_min,
            parts.tm_sec
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Leaves two small files in the real trash: `cargo test -- --ignored`.
    #[cfg(windows)]
    #[test]
    #[ignore = "uses the real trash"]
    fn files_go_to_the_trash_of_windows() {
        let folder = std::env::temp_dir().join("openscribble-real-trash");
        std::fs::create_dir_all(&folder).unwrap();
        let files = ["perché 東京.note.md", "two.png"].map(|name| folder.join(name));
        for file in &files {
            std::fs::write(file, "openscribble trash test").unwrap();
        }
        windows::put(&files).unwrap();
        assert!(files.iter().all(|file| !file.exists()));
        assert!(windows::put(&files).is_err(), "they aren't there any more");
        windows::put(&[]).unwrap();
        std::fs::remove_dir(&folder).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn files_go_to_the_trash_of_linux() {
        use std::fs;
        let folder =
            std::env::temp_dir().join(format!("openscribble-trash-{}", std::process::id()));
        let (trash, file) = (folder.join("Trash"), folder.join("perché 1.md"));
        fs::create_dir_all(&folder).unwrap();
        for text in ["first", "second"] {
            fs::write(&file, text).unwrap();
            unix::put_in(&trash, &file).unwrap();
            assert!(!file.exists());
        }
        assert_eq!(
            fs::read_to_string(trash.join("files/perché 1.md")).unwrap(),
            "first"
        );
        assert_eq!(
            fs::read_to_string(trash.join("files/2 perché 1.md")).unwrap(),
            "second"
        );
        let info = fs::read_to_string(trash.join("info/2 perché 1.md.trashinfo")).unwrap();
        let path = format!("Path={}/perch%C3%A9%201.md\n", folder.display());
        assert!(
            info.starts_with("[Trash Info]\n") && info.contains(&path),
            "{info}"
        );
        assert!(
            unix::put_in(&trash, &file).is_err(),
            "it isn't there any more"
        );
        assert_eq!(fs::read_dir(trash.join("info")).unwrap().count(), 2);
        fs::remove_dir_all(&folder).unwrap();
    }
}
