//! Where the app keeps its own files: in the user's data folder, wherever the
//! program itself is. Updating, moving or deleting the program never touches
//! them, and one built from source finds the same ones as an installed one.
//!
//! - Windows: `%LOCALAPPDATA%\OpenScribble`.
//! - Linux: `~/.local/share/openscribble`.
//! - `OPENSCRIBBLE_HOME` overrides both.
//!
//! Inside: `locked-notes.vault` and `locked-photos/`, the encrypted notes and
//! their photos, `settings.txt`, `fonts/`, the imported ones, and `models/`
//! for OCR. The other notes are in Documents (see `storage`).

use std::path::PathBuf;

const NAME: &str = if cfg!(windows) {
    "OpenScribble"
} else {
    "openscribble"
};

fn app_dir() -> PathBuf {
    match std::env::var_os("OPENSCRIBBLE_HOME") {
        Some(dir) => PathBuf::from(dir),
        None => dirs::data_local_dir().unwrap_or_default().join(NAME),
    }
}

pub fn vault_file() -> PathBuf {
    app_dir().join("locked-notes.vault")
}

pub fn settings_file() -> PathBuf {
    app_dir().join("settings.txt")
}

#[cfg(feature = "ocr")]
pub fn models_dir() -> PathBuf {
    app_dir().join("models")
}

/// True if Inno Setup installed the app: its uninstaller is next to it.
pub fn installed() -> bool {
    std::env::current_exe().is_ok_and(|exe| exe.with_file_name("unins000.exe").exists())
}
