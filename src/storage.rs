//! Notes are Markdown files in one folder, so they stay readable without this
//! app; their photos are in `photos/` next to them. The file's name tells the
//! two parts of the app apart: `Trip.md` is for the Markdown editor,
//! `Shopping.note.md` is a plain note. Locked notes are in an encrypted file
//! instead (see `vault`).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;
use std::time::SystemTime;

use crate::captions::{self, Captions};
use crate::photos::Photo;
use crate::{i18n, rich, trash};

/// `Documents/OpenScribble`, or `~/OpenScribble` if the system has no
/// Documents folder.
pub fn default_folder() -> PathBuf {
    dirs::document_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_default()
        .join("OpenScribble")
}

/// The two parts of the app, each with its own notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Text formatted with the buttons, where a typed `**` is just text, with
    /// photos under it. Its file is Markdown too (see `rich`).
    Plain,
    /// Markdown with its formatting, and photos where the text says.
    Markdown,
}

impl Kind {
    pub fn extension(self) -> &'static str {
        match self {
            Kind::Plain => "note.md",
            Kind::Markdown => "md",
        }
    }
}

fn lowercase_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}

/// `.txt` files are plain notes too: version 0.1 made some.
pub fn kind(path: &Path) -> Kind {
    let name = lowercase_name(path);
    if name.ends_with(".note.md") || name.ends_with(".txt") {
        Kind::Plain
    } else {
        Kind::Markdown
    }
}

/// A note's file name without its extension.
pub fn display_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let lower = name.to_ascii_lowercase();
    let end = [".note.md", ".md", ".txt"]
        .iter()
        .find(|suffix| lower.ends_with(*suffix))
        .map_or(name.len(), |suffix| name.len() - suffix.len());
    name[..end].to_owned()
}

/// The name somebody gave to a note: that of its file, unless it's the one
/// that every new note gets (`Untitled`, `Untitled 2`... in any language).
pub fn given_name(path: &Path) -> Option<String> {
    static UNTITLED: LazyLock<Vec<String>> =
        LazyLock::new(|| i18n::everywhere("untitled").collect());
    let name = display_name(path);
    let is_number = |rest: &str| rest.trim_start().bytes().all(|b| b.is_ascii_digit());
    let is_new = |untitled: &String| name.strip_prefix(untitled).is_some_and(is_number);
    (!UNTITLED.iter().any(is_new)).then_some(name)
}

/// All notes in `folder`, most recently changed first.
pub fn list_notes(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let mut notes: Vec<(SystemTime, PathBuf)> = fs::read_dir(folder)?
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .map(|entry| entry.path())
        .filter(|path| {
            let name = lowercase_name(path);
            name.ends_with(".md") || name.ends_with(".txt")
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

/// In the notes folder, so it goes where they go: the names of the files of
/// the pinned notes, one per line.
const PINNED: &str = ".pinned";

pub fn read_pinned(folder: &Path) -> io::Result<BTreeSet<String>> {
    match fs::read_to_string(folder.join(PINNED)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(BTreeSet::new()),
        names => Ok(names?.lines().map(str::to_owned).collect()),
    }
}

pub fn save_pinned(folder: &Path, names: &BTreeSet<String>) -> io::Result<()> {
    let lines: String = names.iter().map(|name| format!("{name}\n")).collect();
    write_atomic(&folder.join(PINNED), lines.as_bytes())
}

/// Likewise: the captions of the photos.
const CAPTIONS: &str = ".captions";

/// Changes the captions of the photos in `folder` and gives them back, without
/// those of photos that are gone: what was in a photo goes away with it.
pub fn change_captions(folder: &Path, new: Captions) -> io::Result<Captions> {
    let file = folder.join(CAPTIONS);
    let old = match fs::read(&file) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        bytes => bytes?,
    };
    // As they are there: another window of the app may have added some.
    let mut captions = captions::read(&String::from_utf8_lossy(&old));
    captions.extend(new);
    captions.retain(|link, _| folder.join(link).exists());
    let text = captions::write(&captions);
    if text.as_bytes() != old {
        write_atomic(&file, text.as_bytes())?;
    }
    Ok(captions)
}

/// All the photos in `folder`, the newest first: the link of each, and what
/// changes if another photo takes its place.
#[cfg(feature = "ocr")]
pub fn list_photos(folder: &Path) -> Vec<(String, String)> {
    let files = fs::read_dir(folder.join("photos")).into_iter().flatten().flatten();
    let mut photos: Vec<_> = files
        .filter_map(|file| {
            let data = file.metadata().ok().filter(fs::Metadata::is_file)?;
            let time = data.modified().ok()?.duration_since(SystemTime::UNIX_EPOCH).ok()?;
            let link = format!("photos/{}", file.file_name().to_str()?);
            // Its caption wouldn't fit on a line.
            let usual = !link.contains(char::is_control);
            usual.then_some((time.as_secs(), link, data.len()))
        })
        .collect();
    photos.sort_by(|a, b| b.cmp(a));
    let photo = |(time, link, size)| (link, format!("{size} {time}"));
    photos.into_iter().map(photo).collect()
}

/// The Markdown of a note. Fails if it isn't UTF-8: shown with its odd bytes
/// replaced, the next save would destroy them.
pub fn read(path: &Path) -> io::Result<String> {
    let text = fs::read_to_string(path)?;
    Ok(if is_txt(path) { from_txt(&text) } else { text })
}

/// A plain note of version 0.1: its file is just what was typed.
fn is_txt(path: &Path) -> bool {
    lowercase_name(path).ends_with(".txt")
}

/// The Markdown for what is in a `.txt`.
pub fn from_txt(text: &str) -> String {
    let (typed, photos) = split_photos(text, Kind::Plain);
    join_photos(&rich::to_markdown(typed, &[]), &photos)
}

/// Where `write_atomic` writes before the swap.
fn temporary(path: &Path) -> PathBuf {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!(".{name}.tmp"))
}

/// Writes to a temporary file next to the target, then swaps it in: a crash
/// or power cut never leaves a half-written file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    // The swap would replace a link, not the file it leads to.
    #[cfg(unix)]
    let path = &fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let tmp = temporary(path);
    let write = |mut file: fs::File| {
        // A file that only its owner can read stays that way.
        #[cfg(unix)]
        if let Ok(old) = fs::metadata(path) {
            let _ = file.set_permissions(old.permissions());
        }
        file.write_all(bytes).and_then(|()| file.sync_all())
    };
    let written = fs::File::create(&tmp)
        .and_then(write)
        .and_then(|()| fs::rename(&tmp, path));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    // Linux can take half a minute to write a swap to the disk by itself.
    #[cfg(unix)]
    if let Some(Ok(folder)) = path.parent().map(fs::File::open) {
        let _ = folder.sync_all();
    }
    written
}

pub fn save(path: &Path, text: &str) -> io::Result<()> {
    write_atomic(path, text.as_bytes())
}

/// Writes the Markdown of a note. Returns where: a `.txt` that got formatting
/// or photos becomes a `.note.md`.
pub fn save_note(path: &Path, text: &str) -> io::Result<PathBuf> {
    if !is_txt(path) {
        return save(path, text).map(|()| path.to_path_buf());
    }
    let (typed, _) = rich::from_markdown(text);
    if rich::to_markdown(&typed, &[]) == text {
        return save(path, &typed).map(|()| path.to_path_buf());
    }
    let folder = path.parent().unwrap_or(Path::new(""));
    let new = new_note_path(folder, &display_name(path), Kind::Plain);
    save(&new, text)?;
    if let Err(error) = delete(path) {
        let _ = fs::remove_file(&new);
        return Err(error);
    }
    Ok(new)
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

/// `Untitled.md` (`.note.md`), or `Untitled 2.md`... if taken.
pub fn new_note_path(folder: &Path, base: &str, kind: Kind) -> PathBuf {
    unused_name(folder, base, kind.extension(), " ")
}

/// Gives a note's file another name, with a number after it if taken. Returns
/// where it is then.
pub fn rename_note(path: &Path, base: &str) -> io::Result<PathBuf> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let suffix = &name[display_name(path).len()..];
    let folder = path.parent().unwrap_or(Path::new(""));
    let mut new = folder.join(format!("{base}{suffix}"));
    // For Windows `trip.md` is there if `Trip.md` is: it's this same file.
    if new.exists() && fs::canonicalize(&new)? != fs::canonicalize(path)? {
        new = unused_name(folder, base, suffix.trim_start_matches('.'), " ");
    }
    fs::rename(path, &new).map(|()| new)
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
    let words: Vec<_> = name.split_whitespace().collect();
    let mut name = words.join(" ").trim_end_matches('.').trim_end().to_owned();
    // `x.note.md` would be a plain note.
    if name.to_ascii_lowercase().ends_with(".note") {
        name.replace_range(name.len() - 5..name.len() - 4, "_");
    }
    if RESERVED.contains(&name.to_ascii_uppercase().as_str()) {
        name.push('_');
    }
    (!name.is_empty()).then_some(name)
}

/// The lines of a note that have text, without its photos and the signs that
/// don't show.
fn text_lines(text: &str, kind: Kind) -> impl Iterator<Item = String> {
    let (text, _) = split_photos(text, kind);
    text.lines().filter_map(move |line| {
        let line = match kind {
            Kind::Plain => {
                let (line, _) = rich::read_line(line);
                let marker = rich::marker(&line).unwrap_or_default();
                line[marker.len()..].trim().to_owned()
            }
            Kind::Markdown => {
                let line = line.trim();
                if line.starts_with("![") || line.starts_with("```") {
                    return None;
                }
                let line = line.trim_start_matches(['#', '>']).trim_start();
                let line = ["- [ ] ", "- [x] ", "- [X] ", "- ", "* ", "+ "]
                    .iter()
                    .find_map(|marker| line.strip_prefix(marker))
                    .unwrap_or(line);
                line.replace(['*', '`'], "")
                    .replace("__", "")
                    .trim()
                    .to_owned()
            }
        };
        (!line.is_empty()).then_some(line)
    })
}

/// The note's first line of text.
pub fn title_of(text: &str, kind: Kind) -> Option<String> {
    text_lines(text, kind)
        .next()
        .map(|line| line.chars().take(60).collect())
}

/// The line after the title, for the list of notes.
pub fn excerpt_of(text: &str, kind: Kind) -> Option<String> {
    text_lines(text, kind)
        .nth(1)
        .map(|line| line.chars().take(80).collect())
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
pub fn import_photo(folder: &Path, photo: &Photo) -> io::Result<String> {
    let source = photo.path();
    let (copy, link) = unused_photo_path(folder, &photo_stem(source), &photo_extension(source))?;
    fs::write(&copy, photo.read()?)?;
    Ok(link)
}

/// The `photos/...` links in a note, in order, each once. A link that climbs
/// out of the folder (`photos/../..`) is not a photo of ours: locking a note
/// deletes the plain copies of its photos.
pub fn photo_links(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    text.match_indices("](photos/")
        .filter_map(|(start, _)| {
            let rest = &text[start + 2..];
            Some(rest[..rest.find(')')?].to_owned())
        })
        .filter(|link| {
            Path::new(link)
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
        })
        .filter(|link| seen.insert(link.clone()))
        .collect()
}

/// `text` with its photo links changed as `names` says (old link, new link).
/// In one pass, so a new link is never taken for an old one.
pub fn relink(text: &str, names: &HashMap<String, String>) -> String {
    let mut relinked = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("](photos/") {
        let (before, link) = rest.split_at(start + 2);
        let (link, after) = link.split_at(link.find(')').unwrap_or(link.len()));
        relinked.push_str(before);
        relinked.push_str(names.get(link).map_or(link, String::as_str));
        rest = after;
    }
    relinked + rest
}

/// The photos behind `links` (link and content), read from the notes folder.
/// Missing ones are left out.
pub fn read_photos(folder: &Path, links: &[String]) -> io::Result<Vec<(String, Vec<u8>)>> {
    links
        .iter()
        .filter_map(|link| match fs::read(folder.join(link)) {
            Ok(bytes) => Some(Ok((link.clone(), bytes))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => Some(Err(error)),
        })
        .collect()
}

/// True if a note in `folder` other than `except` links the photo `link`.
pub fn photo_used_elsewhere(folder: &Path, link: &str, except: &Path) -> bool {
    let needle = format!("]({link})");
    list_notes(folder).unwrap_or_default().iter().any(|note| {
        note != except
            && fs::read(note)
                .is_ok_and(|bytes| String::from_utf8_lossy(&bytes).contains(&needle))
    })
}

/// Writes `text` at `path`, and its `photos` (link and content) in `photos/`
/// next to it under free names. Returns the text with the new links. If it
/// fails nothing is left of it: the note can be a locked one.
pub fn save_with_photos(
    path: &Path,
    text: &str,
    photos: &[(String, Vec<u8>)],
) -> io::Result<String> {
    let folder = path.parent().unwrap_or(Path::new(""));
    let mut copies = Vec::new();
    let mut write = || {
        let mut names = HashMap::new();
        for (link, bytes) in photos {
            // There already, from an earlier copy: one is enough.
            if fs::read(folder.join(link)).is_ok_and(|other| other == *bytes) {
                continue;
            }
            let source = Path::new(link);
            let (copy, new_link) =
                unused_photo_path(folder, &photo_stem(source), &photo_extension(source))?;
            write_atomic(&copy, bytes)?;
            copies.push(copy);
            names.insert(link.clone(), new_link);
        }
        let text = relink(text, &names);
        save(path, &text).map(|()| text)
    };
    let written = write();
    if written.is_err() {
        for copy in copies {
            let _ = fs::remove_file(copy);
        }
    }
    written
}

/// True for the files that `import_note` takes.
pub fn is_note(file: &Path) -> bool {
    let name = lowercase_name(file);
    file.is_file() && (name.ends_with(".md") || name.ends_with(".txt"))
}

/// Moves a `.md` or `.txt` file among the notes in `folder`, with a copy of the
/// photos it has in `photos/`. A `.txt` becomes the Markdown file of a note of
/// this `kind`. Returns where the note is, and if the old file is gone.
pub fn import_note(folder: &Path, file: &Path, kind: Kind) -> io::Result<(PathBuf, io::Result<()>)> {
    let from = file.parent().unwrap_or(Path::new(""));
    if fs::canonicalize(from)? == fs::canonicalize(folder)? {
        // One of the notes already.
        let name = file.file_name().unwrap_or_default();
        return Ok((folder.join(name), Ok(())));
    }
    let bytes = fs::read(file)?;
    let text = decode(&bytes).ok_or(io::ErrorKind::InvalidData)?;
    let (kind, text) = match (is_txt(file), kind) {
        (false, _) => (self::kind(file), text),
        (true, Kind::Plain) => (kind, from_txt(&text)),
        (true, Kind::Markdown) => (kind, text),
    };
    let new = new_note_path(folder, &display_name(file), kind);
    let photos = read_photos(from, &photo_links(&text))?;
    save_with_photos(&new, &text, &photos)?;
    // If the note isn't exactly the file, that goes to the trash.
    let same = fs::read(&new).is_ok_and(|new| new == bytes);
    let gone = if same { delete(file) } else { trash::put(&[file.to_path_buf()]) };
    Ok((new, gone))
}

/// The text in a file of any age: UTF-8, UTF-16, or what Windows used before
/// in western Europe. `None` if it isn't text.
fn decode(bytes: &[u8]) -> Option<String> {
    /// From 0x80 to 0x9F; the rest is as in Unicode.
    const WINDOWS_1252: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8d}Ž\u{8f}\u{90}‘’“”•–—˜™š›œ\u{9d}žŸ";
    let utf_16 = |bytes: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<_> = bytes.chunks_exact(2).map(|pair| unit([pair[0], pair[1]])).collect();
        String::from_utf16(&units).ok()
    };
    match bytes {
        [0xef, 0xbb, 0xbf, text @ ..] => String::from_utf8(text.to_vec()).ok(),
        [0xff, 0xfe, text @ ..] => utf_16(text, u16::from_le_bytes),
        [0xfe, 0xff, text @ ..] => utf_16(text, u16::from_be_bytes),
        _ if bytes.contains(&0) => None,
        _ => Some(String::from_utf8(bytes.to_vec()).unwrap_or_else(|_| {
            let old = |byte: &u8| match byte {
                0x80..=0x9f => WINDOWS_1252.chars().nth(usize::from(byte - 0x80)).unwrap_or(' '),
                _ => char::from(*byte),
            };
            bytes.iter().map(old).collect()
        })),
    }
}

/// Deletes `file`; the error says which one it is.
pub fn delete(file: &Path) -> io::Result<()> {
    fs::remove_file(file)
        .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", file.display())))
}

/// Deletes for ever a note and the photos behind `links`, except those that
/// other notes use, and the text that a crash in the middle of a save may have
/// left. Tries every file, then reports the first that is still there.
pub fn remove_note(folder: &Path, note: &Path, links: &[String]) -> io::Result<()> {
    let others = photos_of(folder, note, links).chain([temporary(note)]);
    std::iter::once(note.to_path_buf())
        .chain(others.filter(|file| file.exists()))
        .map(|file| delete(&file))
        .fold(Ok(()), |first, result| first.and(result))
}

/// Moves the same files to the trash.
pub fn trash_note(folder: &Path, note: &Path, links: &[String]) -> io::Result<()> {
    let files = std::iter::once(note.to_path_buf()).chain(photos_of(folder, note, links));
    trash::put(&files.filter(|file| file.exists()).collect::<Vec<_>>())?;
    let left = temporary(note);
    if left.exists() { delete(&left) } else { Ok(()) }
}

/// The photos behind `links` that no note but this one uses.
fn photos_of(folder: &Path, note: &Path, links: &[String]) -> impl Iterator<Item = PathBuf> {
    links
        .iter()
        .filter(move |link| !photo_used_elsewhere(folder, link, note))
        .map(move |link| folder.join(link))
}

/// A note's text without its photos, and their links. In a plain note they are
/// the last lines of the file, one Markdown link each, so that any Markdown
/// program shows them; in a Markdown note they are part of the text.
pub fn split_photos(text: &str, kind: Kind) -> (&str, Vec<String>) {
    let mut body = text;
    let mut photos = Vec::new();
    while kind == Kind::Plain {
        let lines = body.strip_suffix('\n').unwrap_or(body);
        let line = lines.rsplit('\n').next().unwrap_or_default();
        let mut links = photo_links(line);
        if links.len() != 1 || line.trim_end() != format!("![]({})", links[0]) {
            break;
        }
        photos.append(&mut links);
        body = &body[..lines.len() - line.len()];
    }
    if !photos.is_empty() {
        body = body.strip_suffix("\n\n").unwrap_or(body);
    }
    photos.reverse();
    (body, photos)
}

/// The opposite of `split_photos`.
pub fn join_photos(body: &str, photos: &[String]) -> String {
    if photos.is_empty() {
        return body.to_owned();
    }
    let links: String = photos
        .iter()
        .map(|link| format!("![]({link})\n"))
        .collect();
    format!("{body}\n\n{links}")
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

/// `text` with `snippet` added at its end.
pub fn appended(text: &str, snippet: &str) -> String {
    format!("{text}{}{snippet}", separator(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn saving_keeps_links_and_permissions() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let folder =
            std::env::temp_dir().join(format!("openscribble-links-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let (file, link) = (folder.join("file"), folder.join("link"));
        fs::write(&file, "old").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        symlink(&file, &link).unwrap();
        write_atomic(&link, b"new").unwrap();
        assert!(link.is_symlink());
        assert_eq!(fs::read(&file).unwrap(), b"new");
        let mode = fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn note_names_and_kinds() {
        for (name, expected, title) in [
            ("Bank PINs.md", Kind::Markdown, "Bank PINs"),
            ("Milk.Note.MD", Kind::Plain, "Milk"),
            ("list.TXT", Kind::Plain, "list"),
        ] {
            assert_eq!(kind(Path::new(name)), expected);
            assert_eq!(display_name(Path::new(name)), title);
        }
        assert_eq!(file_name_for("milk **bread**: 2?").unwrap(), "milk bread 2");
        assert_eq!(file_name_for("***"), None);
        // Those of new notes, in any language, aren't names.
        for (name, given) in [
            ("Untitled.md", None),
            ("Senza titolo 12.note.md", None),
            ("Untitled song.txt", Some("Untitled song")),
            ("math.rs.note.md", Some("math.rs")),
        ] {
            assert_eq!(given_name(Path::new(name)).as_deref(), given);
        }
        // A Markdown note doesn't become a plain one because of its title.
        let name = file_name_for("Release.note").unwrap();
        assert_eq!(kind(Path::new(&format!("{name}.md"))), Kind::Markdown);
    }

    #[test]
    fn photos_of_plain_notes_are_the_last_lines() {
        let photos = ["photos/a.jpg".to_owned(), "photos/b.png".to_owned()];
        for body in ["", "milk", "milk\n", "milk\n\n\n", "![](photos/x.jpg) milk"] {
            let file = join_photos(body, &photos);
            assert_eq!(split_photos(&file, Kind::Plain), (body, photos.to_vec()));
            assert_eq!(split_photos(&file, Kind::Markdown), (&*file, vec![]));
            assert_eq!(join_photos(body, &[]), body);
        }
        let file = "\r\nmilk\r\n![](photos/a.jpg)\r\n![](photos/b.png)";
        assert_eq!(split_photos(file, Kind::Plain).1, photos);
        let outside = "milk\n\n![](photos/../../x.jpg)\n";
        assert_eq!(split_photos(outside, Kind::Plain), (outside, vec![]));
        assert_eq!(title_of(&join_photos("", &photos), Kind::Plain), None);
    }

    /// Notes of version 0.1 stay `.txt` until they get what only Markdown has.
    #[test]
    fn text_files_become_markdown_when_they_need_to() {
        let folder = std::env::temp_dir().join(format!("openscribble-txt-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let old = folder.join("list.txt");
        save(&old, "milk **2**\r\n• bread\r\n").unwrap();
        let text = read(&old).unwrap();
        assert_eq!(text, "milk \\*\\*2\\*\\*  \n- bread  \n");
        assert_eq!(save_note(&old, &format!("{text}tea  ")).unwrap(), old);
        let typed = fs::read_to_string(&old).unwrap();
        assert_eq!(typed, "milk **2**\n• bread\ntea");
        for text in ["**milk**  ", "milk  \n\n![](photos/a.jpg)\n"] {
            save(&old, "milk").unwrap();
            let new = save_note(&old, text).unwrap();
            assert_eq!(kind(&new), Kind::Plain);
            assert_eq!(read(&new).unwrap(), text);
            assert!(!old.exists() && display_name(&new).starts_with("list"));
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn old_files_are_read() {
        let utf_16 = |unit: fn(u16) -> [u8; 2]| "\u{feff}È €".encode_utf16().flat_map(unit).collect();
        let files: [Vec<u8>; 5] = [
            "È €".into(),
            "\u{feff}È €".into(),
            utf_16(u16::to_le_bytes),
            utf_16(u16::to_be_bytes),
            b"\xc8 \x80".into(),
        ];
        for file in files {
            assert_eq!(decode(&file).as_deref(), Some("È €"), "{file:?}");
        }
        assert_eq!(decode(b"\x89PNG\0"), None);
        assert_eq!(decode(b"\x9f").as_deref(), Some("Ÿ"), "the last of the list");
    }

    #[test]
    fn copies_never_replace_other_photos() {
        let folder =
            std::env::temp_dir().join(format!("openscribble-copies-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        save(&folder.join("photos/a.jpg"), "someone else's").unwrap();
        let text = "![](photos/a.jpg) ![](photos/b.jpg)";
        let photos = ["photos/a.jpg", "photos/b.jpg"].map(|link| (link.into(), b"new".to_vec()));
        // The second time the copies are there already.
        for _ in 0..2 {
            save_with_photos(&folder.join("Trip.md"), text, &photos).unwrap();
        }
        assert_eq!(read(&folder.join("photos/a.jpg")).unwrap(), "someone else's");
        for link in photo_links(&read(&folder.join("Trip.md")).unwrap()) {
            assert_eq!(read(&folder.join(link)).unwrap(), "new");
        }
        // The note can't be written: its photos don't stay there either.
        let files = |folder: &Path| fs::read_dir(folder).unwrap().count();
        let before = files(&folder.join("photos"));
        fs::create_dir(folder.join("Taken.md")).unwrap();
        let photos = [("photos/a.jpg".to_owned(), b"newer".to_vec())];
        save_with_photos(&folder.join("Taken.md"), text, &photos).unwrap_err();
        assert_eq!(files(&folder.join("photos")), before);
        assert_eq!(files(&folder), 3, "a .tmp is left");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn titles_and_excerpts_skip_the_markdown() {
        let md = Kind::Markdown;
        let text = "![](photos/a.jpg)\n# Trip\n\n- [ ] buy **bread**\nmore";
        assert_eq!(title_of(text, md).as_deref(), Some("Trip"));
        assert_eq!(excerpt_of(text, md).as_deref(), Some("buy bread"));
        assert_eq!(title_of("**Bold** `title`", md).as_deref(), Some("Bold title"));
        assert_eq!(excerpt_of("only a title", md), None);
        let text = "- [ ]   \n\u{a0}milk, **bread** \\*2\\*  \n- [x] tea  ";
        let title = title_of(text, Kind::Plain);
        assert_eq!(title.as_deref(), Some("milk, bread *2*"));
        assert_eq!(excerpt_of(text, Kind::Plain).as_deref(), Some("tea"));
    }

    #[test]
    fn photo_links_are_found_and_changed() {
        let text = "![](photos/a.jpg) ![](photos/b.png) ![](photos/a.jpg) ![](photos/../x.md)";
        assert_eq!(
            photo_links(text),
            ["photos/a.jpg", "photos/b.png"],
            "each once, and nothing outside the folder"
        );
        // `a` takes the name `b` had: `b` must not follow it.
        let names = HashMap::from([
            ("photos/a.jpg".to_owned(), "photos/b.png".to_owned()),
            ("photos/b.png".to_owned(), "photos/c.png".to_owned()),
        ]);
        assert_eq!(
            relink(text, &names),
            "![](photos/b.png) ![](photos/c.png) ![](photos/b.png) ![](photos/../x.md)"
        );
        assert_eq!(relink("cut short ](photos/a", &names), "cut short ](photos/a");
    }

    #[test]
    fn removing_a_note_keeps_photos_that_others_use() {
        let folder =
            std::env::temp_dir().join(format!("openscribble-storage-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        for (name, text) in [
            ("photos/shared.jpg", "1"),
            ("photos/own.jpg", "2"),
            ("A.md", "![](photos/shared.jpg) ![](photos/own.jpg)"),
            (".A.md.tmp", "half a save"),
            ("B.md", "![](photos/shared.jpg)"),
        ] {
            save(&folder.join(name), text).unwrap();
        }
        let links = ["photos/shared.jpg".to_owned(), "photos/own.jpg".to_owned()];
        remove_note(&folder, &folder.join("A.md"), &links).unwrap();
        assert!(!folder.join("A.md").exists() && !folder.join("photos/own.jpg").exists());
        assert!(!folder.join(".A.md.tmp").exists());
        assert!(folder.join("B.md").exists() && folder.join("photos/shared.jpg").exists());
        fs::remove_dir_all(&folder).unwrap();
    }
}
