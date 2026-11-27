//! Notes are Markdown (`.md`) or plain text (`.txt`) files in one folder, so
//! they stay readable without this app. Locked notes are the same files
//! encrypted (`.md.age`, `.txt.age`; see `crypto`).

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// `Documents/OpenScribble`, or `~/OpenScribble` if the system has no
/// Documents folder.
pub fn default_folder() -> PathBuf {
    dirs::document_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_default()
        .join("OpenScribble")
}

/// Markdown (with formatting and photos) or plain text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Markdown,
    Text,
}

impl Kind {
    pub fn extension(self) -> &'static str {
        match self {
            Kind::Markdown => "md",
            Kind::Text => "txt",
        }
    }
}

fn lowercase_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}

pub fn kind(path: &Path) -> Kind {
    let name = lowercase_name(path);
    if name.trim_end_matches(".age").ends_with(".txt") {
        Kind::Text
    } else {
        Kind::Markdown
    }
}

/// True for a locked note's file (`.md.age` or `.txt.age`).
pub fn is_locked(path: &Path) -> bool {
    let name = lowercase_name(path);
    name.ends_with(".md.age") || name.ends_with(".txt.age")
}

/// A note's file name without `.md`, `.txt` and `.age`.
pub fn display_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut end = name.len();
    for suffix in [".age", ".md", ".txt"] {
        if name[..end].to_ascii_lowercase().ends_with(suffix) {
            end -= suffix.len();
        }
    }
    name[..end].to_owned()
}

/// True for the 16 hex digits given to locked files whose names are hidden.
pub fn is_random_name(name: &str) -> bool {
    name.len() == 16 && name.bytes().all(|b| b.is_ascii_hexdigit())
}

/// All notes in `folder`, most recently changed first.
pub fn list_notes(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let mut notes: Vec<(SystemTime, PathBuf)> = fs::read_dir(folder)?
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .map(|entry| entry.path())
        .filter(|path| {
            let name = lowercase_name(path);
            [".md", ".txt", ".md.age", ".txt.age"]
                .iter()
                .any(|suffix| name.ends_with(suffix))
        })
        .map(|path| {
            let modified = fs::metadata(&path)
                .and_then(|meta| meta.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            (modified, path)
        })
        .collect();
    notes.sort_by(|a, b| b.0.cmp(&a.0));
    Ok(notes.into_iter().map(|(_, path)| path).collect())
}

pub fn read(path: &Path) -> io::Result<String> {
    Ok(String::from_utf8_lossy(&fs::read(path)?).into_owned())
}

/// Writes to a temporary file next to the target, then swaps it in: a crash
/// or power cut never leaves a half-written file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other("file has no name"))?;
    let tmp = path.with_file_name(format!(".{}.tmp", name.to_string_lossy()));
    let mut file = fs::File::create(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp, path)
}

pub fn save(path: &Path, text: &str) -> io::Result<()> {
    write_atomic(path, text.as_bytes())
}

/// `<dir>/<base>.<suffix>`, or with ` 2`, ` 3`... (`separator` + number)
/// after the base if taken.
pub fn unused_name(dir: &Path, base: &str, suffix: &str, separator: &str) -> PathBuf {
    (1..)
        .map(|n| match n {
            1 => dir.join(format!("{base}.{suffix}")),
            n => dir.join(format!("{base}{separator}{n}.{suffix}")),
        })
        .find(|path| !path.exists())
        .expect("some file name is free")
}

/// `Untitled.md`, or `Untitled 2.md`... if taken.
pub fn new_note_path(folder: &Path, base: &str, kind: Kind) -> PathBuf {
    unused_name(folder, base, kind.extension(), " ")
}

/// A file name made from a note title, without the characters Windows or
/// Linux refuse. `None` if nothing usable is left.
pub fn file_name_for(title: &str) -> Option<String> {
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    let name: String = title
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                ' '
            } else {
                c
            }
        })
        .take(60)
        .collect();
    let mut name = name.trim().trim_end_matches('.').trim_end().to_owned();
    if RESERVED.contains(&name.to_ascii_uppercase().as_str()) {
        name.push('_');
    }
    (!name.is_empty()).then_some(name)
}

/// The note's first line of text, without Markdown heading marks (photo
/// lines are skipped).
pub fn title_of(text: &str) -> Option<String> {
    text.lines()
        .map(|line| line.trim_start_matches('#').trim())
        .find(|line| !line.is_empty() && !line.starts_with("!["))
        .map(|line| line.chars().take(60).collect())
}

/// Letters, digits, `-` and `_` (anything else becomes `-`), up to `max`.
fn plain_name(text: &str, max: usize) -> String {
    text.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .take(max)
        .collect()
}

/// A plain file name (without extension) for a copy of the photo at `source`.
pub fn photo_stem(source: &Path) -> String {
    let stem = plain_name(
        &source.file_stem().unwrap_or_default().to_string_lossy(),
        40,
    );
    if stem.trim_matches('-').is_empty() {
        "photo".to_owned()
    } else {
        stem
    }
}

/// The photo's extension, lowercase and safe for a file name.
pub fn photo_extension(source: &Path) -> String {
    let ext = plain_name(&source.extension().unwrap_or_default().to_string_lossy(), 5);
    if ext.is_empty() {
        "img".to_owned()
    } else {
        ext.to_ascii_lowercase()
    }
}

/// `photos/<stem>.<ext>`, or `<stem>-2.<ext>`... if taken; creates the photos
/// folder. Returns the path and the link to put in the note.
pub fn unused_photo_path(folder: &Path, stem: &str, ext: &str) -> io::Result<(PathBuf, String)> {
    let photos = folder.join("photos");
    fs::create_dir_all(&photos)?;
    let path = unused_name(&photos, stem, ext, "-");
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let link = format!("photos/{name}");
    Ok((path, link))
}

/// Copies a photo into `<folder>/photos/` under a plain, unused file name.
/// Returns the link to put in the note (`photos/name.jpg`).
pub fn import_photo(folder: &Path, source: &Path) -> io::Result<String> {
    let (copy, link) = unused_photo_path(folder, &photo_stem(source), &photo_extension(source))?;
    fs::copy(source, &copy)?;
    Ok(link)
}

/// The `photos/...` links in a note, in order.
pub fn photo_links(text: &str) -> Vec<String> {
    text.match_indices("](photos/")
        .filter_map(|(start, _)| {
            let rest = &text[start + 2..];
            Some(rest[..rest.find(')')?].to_owned())
        })
        .collect()
}

/// What to put between a note's text and something added at its end, so
/// the addition starts after a blank line.
pub fn separator(text: &str) -> &'static str {
    if text.is_empty() || text.ends_with("\n\n") {
        ""
    } else if text.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    }
}

/// Adds `snippet` at the end of the note file at `path`.
pub fn append(path: &Path, snippet: &str) -> io::Result<()> {
    let mut text = read(path)?;
    text.push_str(separator(&text));
    text.push_str(snippet);
    save(path, &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_names_and_kinds() {
        assert_eq!(kind(Path::new("a.TXT")), Kind::Text);
        assert_eq!(kind(Path::new("a.txt.age")), Kind::Text);
        assert_eq!(kind(Path::new("a.md.age")), Kind::Markdown);
        assert!(is_locked(Path::new("x.txt.age")) && !is_locked(Path::new("x.txt")));
        assert_eq!(display_name(Path::new("Bank PINs.md.age")), "Bank PINs");
        assert_eq!(display_name(Path::new("list.txt")), "list");
        assert!(is_random_name("0123456789abcdef") && !is_random_name("Bank PINs"));
    }
}
