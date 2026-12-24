//! Locked notes live in one encrypted file, `locked-notes.vault` in the app's
//! folder (see `paths`). The app decrypts it into memory, never to disk.
//!
//! - The key comes from the password through Argon2id with 2 GiB of memory:
//!   whoever tries to guess the password needs that much for every try, and
//!   memory is what graphics cards and special chips have too little of.
//! - XChaCha20-Poly1305 encrypts the content and notices any change to it.
//! - Without the password nothing shows of the notes: not their names, nor
//!   how many or how long they are. They are encrypted all together, with
//!   zeros after them so that the file's size is always a power of two.
//!
//! There is no recovery: whoever forgets the password can't open it.
//!
//! The file: `MAGIC`, salt, check, nonce, the encrypted content, its tag. The
//! content: for each file its name and its bytes, each after its length (64
//! bits, little endian); a name of length 0 ends the list.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use argon2::{Algorithm, Argon2, Block, Params, Version};
use chacha20poly1305::aead::OsRng;
use chacha20poly1305::aead::rand_core::RngCore;
use chacha20poly1305::{AeadCore, AeadInPlace, KeyInit, Tag, XChaCha20Poly1305, XNonce};

use crate::i18n::t;
use crate::storage::{self, Kind};

/// What the file is, and the version of its format: changing the format, or
/// one of the numbers for Argon2, needs a new version that still reads this.
const MAGIC: [u8; 16] = *b"OpenScribble v1\n";

/// 2 GiB is the first choice of RFC 9106, which makes do with one pass. Three
/// take 3 seconds on a desktop computer of 2022. Tests use less.
const MEMORY_KIB: u32 = if cfg!(test) { 1 << 10 } else { 2 << 20 };
const PASSES: u32 = 3;

/// The smallest file: enough for the text of hundreds of notes, so its size
/// says something only when there are photos.
const MIN_SIZE: usize = if cfg!(test) { 1 << 10 } else { 1 << 20 };

const SALT: std::ops::Range<usize> = 16..48;
const CHECK: std::ops::Range<usize> = 48..80;
const NONCE: std::ops::Range<usize> = 80..104;
const HEADER_SIZE: usize = 104;
const TAG_SIZE: usize = 16;

type Header = [u8; HEADER_SIZE];
type Files = BTreeMap<String, Vec<u8>>;

#[derive(Debug, Clone)]
pub enum OpenError {
    WrongPassword,
    Other(String),
}

/// What the password becomes. Kept while the notes are open, so the slow part
/// runs once and not at every save.
#[derive(Clone)]
struct Key {
    salt: [u8; 32],
    /// The second half of what Argon2 gives (the first is the key). In the
    /// file it tells a wrong password from a damaged file.
    check: [u8; 32],
    cipher: XChaCha20Poly1305,
}

impl Key {
    fn new(password: &str, salt: [u8; 32]) -> Result<Self, String> {
        let params = Params::new(MEMORY_KIB, PASSES, 1, Some(64)).expect("valid numbers");
        // A plain `vec!` would end the program if the memory isn't there.
        let mut memory = Vec::new();
        memory
            .try_reserve_exact(params.block_count())
            .map_err(|_| t("not-enough-memory"))?;
        memory.resize(params.block_count(), Block::default());
        let mut output = [0; 64];
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into_with_memory(password.as_bytes(), &salt, &mut output, &mut memory)
            .map_err(|error| error.to_string())?;
        let (key, check) = output.split_at(32);
        Ok(Self {
            salt,
            check: check.try_into().expect("32 bytes"),
            cipher: XChaCha20Poly1305::new(key.into()),
        })
    }

    /// True if this key made the file that starts with `header`.
    fn made(&self, header: &Header) -> bool {
        header[SALT] == self.salt && header[CHECK] == self.check
    }

    /// The whole encrypted file, with a new random nonce.
    fn seal(&self, files: &Files) -> Result<Vec<u8>, String> {
        let mut file = [&MAGIC[..], &self.salt, &self.check].concat();
        file.extend(XChaCha20Poly1305::generate_nonce(&mut OsRng));
        for (name, bytes) in files {
            for part in [name.as_bytes(), bytes] {
                file.extend((part.len() as u64).to_le_bytes());
                file.extend(part);
            }
        }
        // With room for the length 0 that ends the list.
        let size = (file.len() + 8 + TAG_SIZE).next_power_of_two();
        file.resize(size.max(MIN_SIZE) - TAG_SIZE, 0);
        let (header, content) = file.split_at_mut(HEADER_SIZE);
        let tag = self
            .cipher
            .encrypt_in_place_detached(XNonce::from_slice(&header[NONCE]), header, content)
            .map_err(|error| error.to_string())?;
        file.extend(tag);
        Ok(file)
    }

    /// The files in an encrypted `file`; `None` if it's damaged.
    fn unseal(&self, mut file: Vec<u8>) -> Option<Files> {
        let tag = file.split_off(file.len().checked_sub(TAG_SIZE)?);
        let (header, content) = file.split_at_mut_checked(HEADER_SIZE)?;
        let nonce = XNonce::from_slice(&header[NONCE]);
        self.cipher
            .decrypt_in_place_detached(nonce, header, content, Tag::from_slice(&tag))
            .ok()?;

        let mut rest = &*content;
        let mut next = || {
            let (length, after) = rest.split_first_chunk()?;
            let length = usize::try_from(u64::from_le_bytes(*length)).ok()?;
            let (part, after) = after.split_at_checked(length)?;
            rest = after;
            Some(part.to_vec())
        };
        let mut files = Files::new();
        loop {
            let name = next()?;
            if name.is_empty() {
                return Some(files);
            }
            files.insert(String::from_utf8(name).ok()?, next()?);
        }
    }
}

/// The open file: the notes and their photos in memory, and the key to write
/// them back.
#[derive(Clone)]
pub struct Vault {
    path: PathBuf,
    key: Key,
    files: Files,
    /// The start of the file as the app last read or wrote it. Its nonce is
    /// new at every save, so it shows if another window of the app wrote.
    header: Option<Header>,
    /// Files the app changed or removed since then.
    changed: BTreeSet<String>,
}

impl fmt::Debug for Vault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Vault(..)")
    }
}

fn is_note(name: &str) -> bool {
    !name.starts_with("photos/")
}

impl Vault {
    /// A new, empty file, written to disk on the first save. Slow (it makes
    /// the key): call it off the UI thread.
    pub fn create(path: &Path, password: &str) -> Result<Self, String> {
        let mut salt = [0; 32];
        OsRng.fill_bytes(&mut salt);
        Ok(Self {
            path: path.to_path_buf(),
            key: Key::new(password, salt)?,
            files: Files::new(),
            header: None,
            changed: BTreeSet::new(),
        })
    }

    /// Opens and decrypts the file. Slow: call it off the UI thread.
    pub fn open(path: &Path, password: &str) -> Result<Self, OpenError> {
        let damaged = || OpenError::Other(t("vault-damaged"));
        let file = fs::read(path).map_err(|error| OpenError::Other(error.to_string()))?;
        let header: Header = *file.first_chunk().ok_or_else(damaged)?;
        if !header.starts_with(&MAGIC) {
            return Err(damaged());
        }
        let salt = header[SALT].try_into().expect("32 bytes");
        let key = Key::new(password, salt).map_err(OpenError::Other)?;
        if !key.made(&header) {
            return Err(OpenError::WrongPassword);
        }
        Ok(Self {
            path: path.to_path_buf(),
            files: key.unseal(file).ok_or_else(damaged)?,
            key,
            header: Some(header),
            changed: BTreeSet::new(),
        })
    }

    /// The notes inside, by name.
    pub fn note_names(&self) -> Vec<String> {
        self.files
            .keys()
            .filter(|name| is_note(name))
            .cloned()
            .collect()
    }

    pub fn get(&self, name: &str) -> Option<&[u8]> {
        self.files.get(name).map(Vec::as_slice)
    }

    /// The text of the note `name`.
    pub fn text(&self, name: &str) -> Option<String> {
        Some(String::from_utf8_lossy(self.get(name)?).into_owned())
    }

    pub fn put(&mut self, name: &str, bytes: Vec<u8>) {
        self.files.insert(name.to_owned(), bytes);
        self.changed.insert(name.to_owned());
    }

    fn remove(&mut self, name: &str) {
        self.changed.insert(name.to_owned());
        self.files.remove(name);
    }

    /// Adds a note and its photos (link and content) under free names, and
    /// changes the links to match. Returns the note's name.
    pub fn add_note(
        &mut self,
        base: &str,
        kind: Kind,
        text: &str,
        photos: Vec<(String, Vec<u8>)>,
    ) -> String {
        let mut names = HashMap::new();
        for (link, bytes) in photos {
            let name = self.unused_photo_name(Path::new(&link));
            self.put(&name, bytes);
            names.insert(link, name);
        }
        let name = self.unused_note_name(base, kind);
        self.put(&name, storage::relink(text, &names).into_bytes());
        name
    }

    /// Removes a note and its photos, except those that other notes use.
    pub fn remove_note(&mut self, name: &str) {
        let links = storage::photo_links(&self.text(name).unwrap_or_default());
        self.remove(name);
        for link in links {
            self.remove_photo(&link);
        }
    }

    /// Removes the photo `link`, unless a note uses it.
    pub fn remove_photo(&mut self, link: &str) {
        let needle = format!("]({link})");
        let used = self.files.iter().any(|(name, bytes)| {
            is_note(name) && String::from_utf8_lossy(bytes).contains(&needle)
        });
        if !used {
            self.remove(link);
        }
    }

    /// `<base>.md` (`.note.md`), or `<base> 2.md`... if taken.
    fn unused_note_name(&self, base: &str, kind: Kind) -> String {
        (1..)
            .map(|n| match n {
                1 => format!("{base}.{}", kind.extension()),
                n => format!("{base} {n}.{}", kind.extension()),
            })
            .find(|name| !self.files.contains_key(name))
            .expect("some name is free")
    }

    /// The name (and link) for a copy of the photo at `source`:
    /// `photos/<stem>.<ext>`, or `photos/<stem>-2.<ext>`... if taken.
    pub fn unused_photo_name(&self, source: &Path) -> String {
        let stem = storage::photo_stem(source);
        let ext = storage::photo_extension(source);
        (1..)
            .map(|n| match n {
                1 => format!("photos/{stem}.{ext}"),
                n => format!("photos/{stem}-{n}.{ext}"),
            })
            .find(|name| !self.files.contains_key(name))
            .expect("some name is free")
    }

    /// Encrypts everything and writes the file. What another window of the
    /// app saved meanwhile is kept, for every file not changed here.
    // shortcut: each save writes the whole file, on the UI thread: 0.3 s with
    // 200 MB of photos. Save in the background if files get bigger.
    pub fn save(&mut self) -> Result<(), String> {
        self.take_outside_changes()?;
        let file = self.key.seal(&self.files)?;
        storage::write_atomic(&self.path, &file).map_err(|error| error.to_string())?;
        self.header = file.first_chunk().copied();
        self.changed.clear();
        Ok(())
    }

    /// Writes the file again with the password of `fresh`, just made by
    /// `create`: that is the slow part, already done.
    pub fn set_password(&mut self, fresh: &Self) -> Result<(), String> {
        // Read with the old key, before it changes.
        self.take_outside_changes()?;
        let old = std::mem::replace(&mut self.key, fresh.key.clone());
        let saved = self.save();
        if saved.is_err() {
            self.key = old;
        }
        saved
    }

    fn take_outside_changes(&mut self) -> Result<(), String> {
        let mut header = [0; HEADER_SIZE];
        match fs::File::open(&self.path).and_then(|mut file| file.read_exact(&mut header)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.to_string()),
            Ok(()) if self.header == Some(header) => return Ok(()),
            Ok(()) if !self.key.made(&header) => return Err(t("vault-has-another-password")),
            Ok(()) => {}
        }
        let file = fs::read(&self.path).map_err(|error| error.to_string())?;
        let mut merged = self.key.unseal(file).ok_or_else(|| t("vault-damaged"))?;
        for name in &self.changed {
            match self.files.get(name) {
                Some(bytes) => merged.insert(name.clone(), bytes.clone()),
                None => merged.remove(name),
            };
        }
        self.files = merged;
        self.header = Some(header);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_folder(name: &str) -> PathBuf {
        crate::i18n::init();
        let folder =
            std::env::temp_dir().join(format!("openscribble-vault-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn nothing_shows_without_the_password() {
        let folder = test_folder("open");
        let path = folder.join("locked-notes.vault");
        let mut vault = Vault::create(&path, "password 123").unwrap();
        vault.save().unwrap();
        assert_eq!(fs::read(&path).unwrap().len(), MIN_SIZE);
        vault.put("Diary.md", b"# Diary\nsecret 4821".to_vec());
        vault.put("Empty.note.md", Vec::new());
        vault.put("photos/card.jpg", b"PHOTO-BYTES-7730".to_vec());
        vault.save().unwrap();

        let file = fs::read(&path).unwrap();
        assert_eq!(file.len(), MIN_SIZE, "the size says how much is inside");
        for secret in [&b"Diary"[..], b"Empty", b"card", b"4821", b"PHOTO"] {
            assert!(
                !file.windows(secret.len()).any(|w| w == secret),
                "readable on disk"
            );
        }
        assert!(matches!(
            Vault::open(&path, "Password 123"),
            Err(OpenError::WrongPassword)
        ));
        let mut open = Vault::open(&path, "password 123").unwrap();
        assert_eq!(open.note_names(), ["Diary.md", "Empty.note.md"]);
        assert_eq!(open.get("Diary.md").unwrap(), b"# Diary\nsecret 4821");
        assert_eq!(open.get("Empty.note.md").unwrap(), b"");
        assert_eq!(open.get("photos/card.jpg").unwrap(), b"PHOTO-BYTES-7730");

        // Bigger only by doubling, also when the content just fits or doesn't.
        for size in 850..1000 {
            open.put("photos/card.jpg", vec![7; size]);
            open.save().unwrap();
            let on_disk = fs::metadata(&path).unwrap().len();
            assert!(on_disk == 1024 || on_disk == 2048, "{on_disk} bytes");
            let again = Vault::open(&path, "password 123").unwrap();
            assert_eq!(again.files, open.files);
        }

        // One bit is enough to notice: a damaged file isn't a wrong password.
        let mut file = fs::read(&path).unwrap();
        for bad in [NONCE.start, HEADER_SIZE, 1500, file.len() - 1] {
            file[bad] ^= 1;
            fs::write(&path, &file).unwrap();
            assert!(matches!(
                Vault::open(&path, "password 123"),
                Err(OpenError::Other(_))
            ));
            file[bad] ^= 1;
        }
        for cut in [0, 50, HEADER_SIZE, 1500] {
            fs::write(&path, &file[..cut]).unwrap();
            assert!(matches!(
                Vault::open(&path, "password 123"),
                Err(OpenError::Other(_))
            ));
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    /// A file written when this format was new: if it doesn't open any more,
    /// nobody's locked notes do.
    #[test]
    fn files_of_version_1_always_open() {
        crate::i18n::init();
        let path = Path::new("tests/fixtures/locked-notes.vault");
        let vault = Vault::open(path, "password 123").unwrap();
        assert_eq!(vault.note_names(), ["Diary.md", "Shopping.note.md"]);
        assert_eq!(vault.text("Diary.md").as_deref(), Some("# Diary\nperché 4821"));
        assert_eq!(vault.get("photos/card.jpg").unwrap(), b"PHOTO-BYTES-7730");
    }

    #[test]
    fn a_new_password_replaces_the_old_one() {
        let folder = test_folder("password");
        let path = folder.join("locked-notes.vault");
        let mut vault = Vault::create(&path, "password 123").unwrap();
        vault.put("Diary.md", b"secret".to_vec());
        vault.save().unwrap();
        let fresh = Vault::create(&path, "new password 456").unwrap();
        vault.set_password(&fresh).unwrap();
        assert!(matches!(
            Vault::open(&path, "password 123"),
            Err(OpenError::WrongPassword)
        ));
        let open = Vault::open(&path, "new password 456").unwrap();
        assert_eq!(open.get("Diary.md").unwrap(), b"secret");

        // A new file never replaces one that has another password.
        let mut other = Vault::create(&path, "password 123").unwrap();
        other.put("Other.md", b"other".to_vec());
        assert!(other.save().is_err());
        assert!(Vault::open(&path, "new password 456").is_ok());
        fs::remove_dir_all(&folder).unwrap();
    }

    /// Two windows of the app on the same file: neither loses what the other
    /// saved.
    #[test]
    fn changes_made_in_another_window_are_kept() {
        let folder = test_folder("merge");
        let path = folder.join("locked-notes.vault");
        let mut app = Vault::create(&path, "pw").unwrap();
        for name in ["A.md", "C.md", "D.md"] {
            app.put(name, b"old".to_vec());
        }
        app.save().unwrap();

        let mut other = Vault::open(&path, "pw").unwrap();
        other.put("B.md", b"b from the other".to_vec());
        other.put("C.md", b"c from the other".to_vec());
        other.save().unwrap();

        app.put("A.md", b"a from here".to_vec());
        app.remove_note("D.md");
        app.save().unwrap();
        let reopened = Vault::open(&path, "pw").unwrap();
        assert_eq!(reopened.note_names(), ["A.md", "B.md", "C.md"]);
        assert_eq!(reopened.get("A.md").unwrap(), b"a from here");
        assert_eq!(reopened.get("B.md").unwrap(), b"b from the other");
        assert_eq!(reopened.get("C.md").unwrap(), b"c from the other");
        fs::remove_dir_all(&folder).unwrap();
    }
}
