//! The user's settings, in a small text file (`settings.txt` in the app's
//! folder, see `paths`), one `name = value` per line.

use std::fs;
use std::io;
use std::path::Path;

/// Which PP-OCRv6 models read the text in photos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OcrModel {
    /// Fastest, about 6 MB; no Japanese kana.
    Tiny,
    /// The default, about 30 MB.
    Small,
    /// Most accurate but slowest, about 132 MB.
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
    /// E.g. `it-IT`; `None` until one is chosen: then it's the system's.
    pub language: Option<String>,
    /// The name of the font of plain notes; `None` for the app's. iced wants
    /// it to last as long as the program.
    pub font: Option<&'static str>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            ocr_model: OcrModel::Small,
            language: None,
            font: None,
        }
    }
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
        let value = value.trim();
        match name.trim() {
            "ocr_model" => {
                let model = OcrModel::ALL.into_iter().find(|m| m.name() == value);
                settings.ocr_model = model.unwrap_or(settings.ocr_model);
            }
            "language" => settings.language = Some(value.to_owned()),
            "font" => settings.font = Some(value.to_owned().leak()),
            _ => {}
        }
    }
    settings
}

pub fn save(path: &Path, settings: &Settings) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let mut text = format!("ocr_model = {}\n", settings.ocr_model.name());
    if let Some(language) = &settings.language {
        text.push_str(&format!("language = {language}\n"));
    }
    if let Some(font) = settings.font {
        text.push_str(&format!("font = {font}\n"));
    }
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
            language: Some("it-IT".to_owned()),
            font: Some("Comic Sans MS"),
        };
        save(&path, &chosen).unwrap();
        assert_eq!(load(&path), chosen);

        fs::write(&path, "ocr_model = huge\nsomething = else\n").unwrap();
        assert_eq!(load(&path), Settings::default(), "unknown values: defaults");
        fs::remove_dir_all(&folder).unwrap();
    }
}
