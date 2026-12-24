//! Notes locked by version 0.1, read only to import them among the locked
//! notes of today (see `vault`). Each was a file of its own in the notes
//! folder, encrypted with age (https://age-encryption.org): `Diary.md.age`,
//! and `photos/card.jpg.age` for its photos. One master key opens them all.
//! It is kept in `<notes>/.openscribble/`, encrypted with the password
//! (`key.age`) and with a recovery code (`recovery.age`).

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use age::secrecy::{ExposeSecret, SecretString};
use age::x25519;

use crate::i18n::t;
use crate::storage::{self, Kind};
use crate::vault::OpenError;

/// A note locked by version 0.1, decrypted.
#[derive(Clone)]
pub struct OldNote {
    /// Its file name without extensions; made from the title if it was hidden.
    pub name: String,
    pub kind: Kind,
    pub text: String,
    /// Link and content.
    pub photos: Vec<(String, Vec<u8>)>,
}

impl fmt::Debug for OldNote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("OldNote(..)")
    }
}

fn key_dir(folder: &Path) -> PathBuf {
    folder.join(".openscribble")
}

/// The notes in `folder` that version 0.1 locked.
pub fn list(folder: &Path) -> Vec<PathBuf> {
    if !key_dir(folder).join("key.age").exists() {
        return Vec::new();
    }
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    files
        .map(|entry| entry.path())
        .filter(|path| {
            let name = path.to_string_lossy().to_ascii_lowercase();
            name.ends_with(".md.age") || name.ends_with(".txt.age")
        })
        .collect()
}

/// Decrypts all the notes in `folder` that version 0.1 locked, with its
/// password or recovery code. Slow (scrypt): call it off the UI thread.
pub fn read(folder: &Path, secret: &str) -> Result<Vec<OldNote>, OpenError> {
    let key = master_key(folder, secret)?;
    list(folder)
        .into_iter()
        .map(|path| {
            read_note(folder, &path, &key)
                .map_err(|error| OpenError::Other(format!("{}: {error}", path.display())))
        })
        .collect()
}

fn read_note(folder: &Path, path: &Path, key: &x25519::Identity) -> Result<OldNote, String> {
    let decrypt = |file: &Path| {
        let bytes = fs::read(file).map_err(|error| error.to_string())?;
        age::decrypt(key, &bytes).map_err(|error| error.to_string())
    };
    let mut text = String::from_utf8_lossy(&decrypt(path)?).into_owned();
    let mut photos = Vec::new();
    let mut names = HashMap::new();
    for link in storage::photo_links(&text) {
        let file = folder.join(&link);
        let Some(plain) = link.strip_suffix(".age").filter(|_| file.is_file()) else {
            continue;
        };
        photos.push((plain.to_owned(), decrypt(&file)?));
        names.insert(link.clone(), plain.to_owned());
    }

    let plain_path = path.with_extension("");
    let kind = storage::kind(&plain_path);
    if kind == Kind::Plain {
        text = storage::from_txt(&text);
    }
    let name = storage::display_name(&plain_path);
    let hidden = name.len() == 16 && name.bytes().all(|b| b.is_ascii_hexdigit());
    let name = if hidden {
        storage::title_of(&text, kind)
            .and_then(|title| storage::file_name_for(&title))
            .unwrap_or_else(|| t("untitled"))
    } else {
        name
    };
    Ok(OldNote {
        name,
        kind,
        text: storage::relink(&text, &names),
        photos,
    })
}

/// Deletes the notes in `folder` that version 0.1 locked, their photos and
/// their key.
pub fn delete_all(folder: &Path) -> io::Result<()> {
    let notes = list(folder);
    if notes.is_empty() {
        return Ok(());
    }
    let photos = fs::read_dir(folder.join("photos")).into_iter().flatten();
    let photos = photos
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "age"));
    for file in photos.chain(notes) {
        storage::delete(&file)?;
    }
    fs::remove_dir_all(key_dir(folder))
}

/// Opens the master key with the password, or with the recovery code.
fn master_key(folder: &Path, secret: &str) -> Result<x25519::Identity, OpenError> {
    // Each attempt costs about a second of scrypt, so only try the recovery
    // file with something shaped like a recovery code.
    if let Some(code) = normalize_code(secret)
        && let Ok(key) = read_wrapped(&key_dir(folder).join("recovery.age"), &code)
    {
        return Ok(key);
    }
    read_wrapped(&key_dir(folder).join("key.age"), secret)
}

fn read_wrapped(path: &Path, secret: &str) -> Result<x25519::Identity, OpenError> {
    let wrapped = fs::read(path).map_err(|error| OpenError::Other(error.to_string()))?;
    let passphrase = age::scrypt::Identity::new(SecretString::from(secret.to_owned()));
    let contents = match age::decrypt(&passphrase, &wrapped) {
        Ok(contents) => contents,
        Err(
            age::DecryptError::DecryptionFailed
            | age::DecryptError::KeyDecryptionFailed
            | age::DecryptError::NoMatchingKeys
            | age::DecryptError::InvalidMac,
        ) => return Err(OpenError::WrongPassword),
        Err(error) => return Err(OpenError::Other(error.to_string())),
    };
    let damaged = || OpenError::Other(format!("{}: {}", t("vault-damaged"), path.display()));
    let contents = SecretString::from(String::from_utf8(contents).map_err(|_| damaged())?);
    contents
        .expose_secret()
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("AGE-SECRET-KEY-"))
        .and_then(|line| line.parse().ok())
        .ok_or_else(damaged)
}

/// Crockford base32: no I, L, O or U, so the code is easy to copy by hand.
const CODE_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// The recovery code as 0.1 made it (`7KQM-...`, 20 characters in groups of
/// four), if `input` looks like one: any case, with or without dashes and
/// spaces, O read as 0 and I or L as 1.
fn normalize_code(input: &str) -> Option<String> {
    let chars: Vec<u8> = input
        .chars()
        .filter(|c| !matches!(c, '-' | ' '))
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        })
        .map(|c| u8::try_from(c).unwrap_or(b'?'))
        .collect();
    if chars.len() != 20 || !chars.iter().all(|c| CODE_ALPHABET.contains(c)) {
        return None;
    }
    Some(
        chars
            .chunks(4)
            .map(|group| String::from_utf8_lossy(group).into_owned())
            .collect::<Vec<_>>()
            .join("-"),
    )
}

/// A copy, in `folder`, of the notes folder in `tests/fixtures/locked-0.1`,
/// made by the real 0.1.1: "Diary" and "Trip" (the same photo in both) and
/// "Bank PINs", a text note. The names of the last two are hidden. The
/// password is `password 123`.
#[cfg(test)]
pub fn copy_fixture(folder: &Path) {
    let source = Path::new("tests/fixtures/locked-0.1");
    for dir in ["", ".openscribble", "photos"] {
        fs::create_dir_all(folder.join(dir)).unwrap();
        for entry in fs::read_dir(source.join(dir)).unwrap().flatten() {
            if entry.path().is_file() {
                fs::copy(entry.path(), folder.join(dir).join(entry.file_name())).unwrap();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_locked_by_0_1_are_read() {
        crate::i18n::init(None);
        let folder =
            std::env::temp_dir().join(format!("openscribble-legacy-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        copy_fixture(&folder);
        assert_eq!(list(&folder).len(), 3);
        assert!(matches!(
            read(&folder, "wrong"),
            Err(OpenError::WrongPassword)
        ));

        // The recovery code, typed sloppily: lower case, no dashes, O for 0.
        let mut notes = read(&folder, "m6g8s2n5ypft98jto6xm").unwrap();
        assert_eq!(read(&folder, "password 123").unwrap().len(), 3);
        notes.sort_by(|a, b| a.name.cmp(&b.name));
        let names: Vec<_> = notes.iter().map(|note| note.name.as_str()).collect();
        assert_eq!(names, ["Bank PINs", "Diary", "Trip"]);
        assert_eq!(notes[0].kind, Kind::Plain);
        assert_eq!(notes[0].text, "Bank PINs  \n9944  ");
        assert_eq!(
            notes[1].text,
            "# Diary\nsecret 4821\n![](photos/card.jpg)\n"
        );
        for note in &notes[1..] {
            let (link, photo) = &note.photos[0];
            assert!(note.text.contains(&format!("]({link})")));
            assert_eq!(photo, b"PHOTO-BYTES-7730");
        }

        storage::save(&folder.join("Trip.md"), "not locked").unwrap();
        storage::save(&folder.join("photos/trip.jpg"), "not locked").unwrap();
        delete_all(&folder).unwrap();
        let left = |folder: &Path| {
            let files = fs::read_dir(folder).unwrap().flatten();
            let mut names: Vec<_> = files.map(|file| file.file_name()).collect();
            names.sort();
            names
        };
        assert_eq!(left(&folder), ["Trip.md", "photos"]);
        assert_eq!(left(&folder.join("photos")), ["trip.jpg"]);
        fs::remove_dir_all(&folder).unwrap();
    }
}
