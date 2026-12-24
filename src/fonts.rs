//! The fonts that plain notes can have: those of the system, and those that
//! the user imports, copied in the app's folder.

use std::path::{Path, PathBuf};
use std::sync::{RwLockWriteGuard, mpsc};
use std::time::Duration;
use std::{fs, thread};

use iced::advanced::graphics::text::cosmic_text::{self, CacheKey, CacheKeyFlags, SwashCache};
use iced::advanced::graphics::text::{self, FontSystem, cosmic_text::fontdb::Database};

use crate::i18n::t_with;
use crate::storage;

/// The types of files that can be imported.
pub const TYPES: [&str; 4] = ["ttf", "otf", "ttc", "otc"];

/// The app's own: its icons, those of iced, and the one that notes have when
/// no other is chosen.
const NOT_LISTED: [&str; 3] = ["lucide", "Iced-Icons", "Inter"];

fn system() -> RwLockWriteGuard<'static, FontSystem> {
    text::font_system().write().expect("fonts load without a panic")
}

/// Loads the fonts that were imported.
pub fn load(folder: &Path) {
    system().raw().db_mut().load_fonts_dir(folder);
}

/// The names of the fonts to choose from, in alphabetical order.
pub fn names() -> Vec<String> {
    let mut names = names_in(system().raw().db());
    names.retain(|name| !NOT_LISTED.contains(&name.as_str()));
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup();
    names
}

/// The first name of a font is the English one.
fn names_in(fonts: &Database) -> Vec<String> {
    let names = fonts.faces().filter_map(|face| face.families.first());
    names.map(|(name, _)| name.clone()).collect()
}

/// Whether all the letters of a font can be drawn. A damaged one can make that
/// panic or never end: the app would close, or stop, each time it opens.
/// shortcut: a drawing that never ends keeps a thread busy until the app
/// closes; if such fonts turn out to be common, use a process and end it.
fn draws(font: Database) -> bool {
    let (done, wait) = mpsc::channel();
    thread::spawn(move || {
        let faces: Vec<_> = font.faces().map(|face| (face.id, face.weight)).collect();
        let mut fonts = cosmic_text::FontSystem::new_with_locale_and_db(String::new(), font);
        let mut letters = SwashCache::new();
        for (id, weight) in faces {
            let Some(font) = fonts.get_font(id, weight) else {
                return;
            };
            for letter in 0..font.as_swash().glyph_metrics(&[]).glyph_count() {
                let flags = CacheKeyFlags::empty();
                let (key, ..) = CacheKey::new(id, letter, 16.0, (0.0, 0.0), weight, flags);
                letters.get_image_uncached(&mut fonts, key);
            }
        }
        let _ = done.send(());
    });
    wait.recv_timeout(Duration::from_secs(30)).is_ok()
}

/// Copies the files of a font into `folder` and loads them, all or none.
/// Returns the name of the font.
pub fn import(files: &[PathBuf], folder: &Path) -> Result<String, String> {
    let mut fonts = Vec::new();
    for file in files {
        let data = fs::read(file).map_err(|error| error.to_string())?;
        let mut font = Database::new();
        font.load_font_data(data.clone());
        let extension = storage::photo_extension(file);
        match names_in(&font).into_iter().next() {
            Some(name) if TYPES.contains(&extension.as_str()) && draws(font) => {
                fonts.push((name, storage::photo_stem(file), extension, data));
            }
            _ => {
                let file = file.file_name().unwrap_or_default().to_string_lossy();
                return Err(t_with("not-a-font", &[("file", file.into_owned())]));
            }
        }
    }
    let mut first = None;
    for (name, stem, extension, data) in fonts {
        let mut copies = fs::read_dir(folder).into_iter().flatten().flatten();
        if !copies.any(|copy| fs::read(copy.path()).is_ok_and(|copy| copy == data)) {
            let copy = storage::unused_name(folder, &stem, &extension, "-");
            storage::write_atomic(&copy, &data).map_err(|error| error.to_string())?;
        }
        system().load_font(data.into());
        first.get_or_insert(name);
    }
    Ok(first.unwrap_or_default())
}
