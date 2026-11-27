//! The user's settings, in a small text file (`settings.txt` in the app's
//! config folder), one `name = value` per line.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Which PP-OCRv6 models read the text in photos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OcrModel {
    /// Fastest, about 6 MB; no Japanese kana.
    Tiny,
    /// The default, about 30 MB.
    Small,
    /// Most accurate and slowest, about 132 MB.
    Medium,
}

impl OcrModel {
    pub const ALL: [OcrModel; 3] = [OcrModel::Tiny, OcrModel::Small, OcrModel::Medium];

    pub fn name(self) -> &'static str {
        match self {
            OcrModel::Tiny => "tiny",
            OcrModel::Small => "small",
            OcrModel::Medium => "medium",
        }
    }

    /// How much is downloaded, in MB.
    pub fn megabytes(self) -> u32 {
        match self {
            OcrModel::Tiny => 6,
            OcrModel::Small => 30,
            OcrModel::Medium => 132,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub ocr_model: OcrModel,
    /// Locked notes and their photos get random file names. Off by default:
    /// names stay readable and only the content is encrypted.
    pub hide_locked_names: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            ocr_model: OcrModel::Small,
            hide_locked_names: false,
        }
    }
}

/// `<config dir>/openscribble/settings.txt`.
pub fn default_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_default()
        .join("openscribble")
        .join("settings.txt")
}

/// The settings saved at `path`; defaults for anything missing.
pub fn load(path: &Path) -> Settings {
    let mut settings = Settings::default();
    let Ok(text) = fs::read_to_string(path) else {
        return settings;
    };
    for line in text.lines() {
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        match (name.trim(), value.trim()) {
            ("ocr_model", value) => {
                if let Some(model) = OcrModel::ALL.into_iter().find(|m| m.name() == value) {
                    settings.ocr_model = model;
                }
            }
            ("hide_locked_names", value) => settings.hide_locked_names = value == "true",
            _ => {}
        }
    }
    settings
}

pub fn save(path: &Path, settings: &Settings) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let text = format!(
        "ocr_model = {}\nhide_locked_names = {}\n",
        settings.ocr_model.name(),
        settings.hide_locked_names
    );
    crate::storage::write_atomic(path, text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_a_restart() {
        let folder =
            std::env::temp_dir().join(format!("openscribble-settings-{}", std::process::id()));
        let path = folder.join("settings.txt");
        assert_eq!(load(&path), Settings::default(), "no file: defaults");

        let chosen = Settings {
            ocr_model: OcrModel::Medium,
            hide_locked_names: true,
        };
        save(&path, &chosen).unwrap();
        assert_eq!(load(&path), chosen);

        fs::write(&path, "ocr_model = huge\nsomething = else\n").unwrap();
        assert_eq!(load(&path), Settings::default(), "unknown values: defaults");
        fs::remove_dir_all(&folder).unwrap();
    }
}
