//! Locked notes live in two encrypted files in the app's folder (see `paths`):
//! `locked-notes.vault` has the notes, and one in `locked-photos/` has their
//! photos, which are bigger and change less often: saving a note doesn't write
//! them again. The app decrypts both into memory, never to disk.
//!
//! - The key comes from the password through Argon2id with 2 GiB of memory:
//!   whoever tries to guess the password needs that much for every try, and
//!   memory is what graphics cards and special chips have too little of.
//! - The photos have a random key, which is with the notes: their file is no
//!   help in guessing the password. File and key are new every time a photo is
//!   added or removed, so an older file can't take the place of the last one.
//! - XChaCha20-Poly1305 encrypts the content and notices any change to it.
//! - Without the password nothing shows of the notes: not their names, nor
//!   how many or how long they are. They are encrypted all together, with
//!   zeros after them so that the file's size is always a power of two. So are
//!   the photos, and their file is there even if there are none.
//!
//! There is no recovery: whoever forgets the password can't open them.
//!
//! `locked-notes.vault`: `MAGIC`, salt, check, nonce, the encrypted content,
//! its tag. The photos' file: nonce, encrypted content, tag. The content: for
//! each file its name and its bytes, each after its length (64 bits, little
//! endian); a name of length 0 ends the list. With the notes there is one
//! named `PHOTOS`, that says which is the photos' file (see `PhotosFile`);
//! `PINNED`, if there are any, has the names of the pinned notes, one per line,
//! and `CAPTIONS` what the photos show (see `captions`).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use argon2::{Algorithm, Argon2, Block, Params, Version};
use chacha20poly1305::aead::OsRng;
use chacha20poly1305::aead::rand_core::RngCore;
use chacha20poly1305::{AeadCore, AeadInPlace, KeyInit, Tag, XChaCha20Poly1305, XNonce};

use crate::captions::{self, Captions};
use crate::i18n::t;
use crate::photos::Photo;
use crate::storage::{self, Kind};

/// What the file is, and the version of its format: changing the format, or
/// one of the numbers for Argon2, needs a new version that still reads these.
const MAGIC: [u8; 16] = *b"OpenScribble v2\n";

/// Version 1 had the photos with the notes. The first save makes it a 2.
const MAGIC_V1: [u8; 16] = *b"OpenScribble v1\n";

/// 2 GiB is the first choice of RFC 9106, which makes do with one pass. Three
/// take 3 seconds on a desktop computer of 2022. Tests use less.
const MEMORY_KIB: u32 = if cfg!(test) { 1 << 10 } else { 2 << 20 };
const PASSES: u32 = 3;

/// The smallest size of both files: enough for the text of hundreds of notes,
/// so in practice only photos make one grow.
const MIN_SIZE: usize = if cfg!(test) { 1 << 10 } else { 1 << 20 };

const SALT: std::ops::Range<usize> = 16..48;
const CHECK: std::ops::Range<usize> = 48..80;
/// What comes before the nonce in `locked-notes.vault`.
const START_SIZE: usize = 80;
const NONCE_SIZE: usize = 24;
const HEADER_SIZE: usize = START_SIZE + NONCE_SIZE;
const TAG_SIZE: usize = 16;

/// No note and no photo can have this name.
const PHOTOS: &str = "photos/";
/// The same. Version 1.0.0 of the app shows these as notes.
const PINNED: &str = "pinned";
const CAPTIONS: &str = "captions";

type Header = [u8; HEADER_SIZE];
type Files = BTreeMap<String, Vec<u8>>;

/// The photos' file, all random: 8 bytes for its name and 32 for its key. The
/// first 4 never change, so the app knows which files are of these notes.
type PhotosFile = [u8; 40];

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
        let mut memory: Vec<Block> = Vec::new();
        memory
            .try_reserve_exact(params.block_count())
            .map_err(|_| t("not-enough-memory"))?;
        #[cfg(target_os = "linux")]
        {
            if fs::read_to_string("/proc/meminfo").is_ok_and(|text| !enough_memory(&text)) {
                return Err(t("not-enough-memory"));
            }
            // Where Linux gives large pages only to who asks (Fedora, Ubuntu),
            // they make the key in 3.6 seconds instead of 4.9.
            const LARGE: usize = 2 << 20;
            let start = memory.as_mut_ptr().cast::<u8>();
            let skip = start.align_offset(LARGE);
            let size = (memory.capacity() * Block::SIZE).saturating_sub(skip);
            // SAFETY: a hint about memory that belongs to `memory`.
            unsafe { libc::madvise(start.wrapping_add(skip).cast(), size, libc::MADV_HUGEPAGE) };
        }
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
        can_read(header) && header[SALT] == self.salt && header[CHECK] == self.check
    }
}

/// True if a file that starts with `header` is of a version known here.
fn can_read(header: &Header) -> bool {
    header.starts_with(&MAGIC) || header.starts_with(&MAGIC_V1)
}

/// A file with `start`, that anyone can read, a new random nonce, and `files`
/// encrypted.
fn seal<'a>(
    cipher: &XChaCha20Poly1305,
    start: &[u8],
    files: impl Iterator<Item = (&'a str, &'a [u8])> + Clone,
) -> Result<Vec<u8>, String> {
    let header_size = start.len() + NONCE_SIZE;
    let length = |(name, bytes): (&str, &[u8])| 8 + name.len() + 8 + bytes.len();
    // With room for the length 0 that ends the list.
    let size = header_size + files.clone().map(length).sum::<usize>() + 8 + TAG_SIZE;
    let size = size.next_power_of_two().max(MIN_SIZE);
    // All at once: a vector that grows leaves copies of the notes behind.
    let mut file = Vec::with_capacity(size);
    file.extend(start);
    file.extend(XChaCha20Poly1305::generate_nonce(&mut OsRng));
    for (name, bytes) in files {
        for part in [name.as_bytes(), bytes] {
            file.extend((part.len() as u64).to_le_bytes());
            file.extend(part);
        }
    }
    file.resize(size - TAG_SIZE, 0);
    let (header, content) = file.split_at_mut(header_size);
    let tag = cipher
        .encrypt_in_place_detached(XNonce::from_slice(&header[start.len()..]), header, content)
        .map_err(|error| error.to_string())?;
    file.extend(tag);
    Ok(file)
}

/// The files in one made by `seal` with a start of `start_size` bytes; `None`
/// if it's damaged.
fn unseal(cipher: &XChaCha20Poly1305, start_size: usize, mut file: Vec<u8>) -> Option<Files> {
    let tag = file.split_off(file.len().checked_sub(TAG_SIZE)?);
    let (header, content) = file.split_at_mut_checked(start_size + NONCE_SIZE)?;
    let nonce = XNonce::from_slice(&header[start_size..]);
    cipher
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

fn photos_cipher(photos: &PhotosFile) -> XChaCha20Poly1305 {
    XChaCha20Poly1305::new(photos[8..].into())
}

/// The folder with the photos of the notes in `vault`.
pub fn photos_folder(vault: &Path) -> PathBuf {
    vault.with_file_name("locked-photos")
}

/// Deletes the photos of the notes in `vault`, when they are deleted too.
pub fn delete_photos(vault: &Path) -> io::Result<()> {
    let folder = photos_folder(vault);
    match fs::remove_dir_all(&folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            let message = format!("{}: {error}", folder.display());
            Err(io::Error::new(error.kind(), message))
        }
        _ => Ok(()),
    }
}

/// Writes a file that only its owner can read.
fn write_private(path: &Path, file: &[u8]) -> Result<(), String> {
    storage::write_atomic(path, file).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn is_photo(name: &str) -> bool {
    name.starts_with("photos/")
}

/// The open files: the notes and their photos in memory, and the key to write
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
    /// The photos' file on the disk, if there is one.
    photos: Option<PhotosFile>,
    /// A photo was added or removed since it was written.
    photos_changed: bool,
    /// It's missing or damaged: its photos aren't in `files`.
    photos_unreadable: bool,
}

impl fmt::Debug for Vault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Vault(..)")
    }
}

impl Vault {
    fn new(path: &Path, key: Key) -> Self {
        Self {
            path: path.to_path_buf(),
            key,
            files: Files::new(),
            header: None,
            changed: BTreeSet::new(),
            photos: None,
            photos_changed: false,
            photos_unreadable: false,
        }
    }

    /// New, empty files, written to disk on the first save. Slow (it makes
    /// the key): call it off the UI thread.
    pub fn create(path: &Path, password: &str) -> Result<Self, String> {
        let mut salt = [0; 32];
        OsRng.fill_bytes(&mut salt);
        Ok(Self::new(path, Key::new(password, salt)?))
    }

    /// Opens and decrypts the files. Slow: call it off the UI thread.
    pub fn open(path: &Path, password: &str) -> Result<Self, OpenError> {
        let damaged = || OpenError::Other(t("vault-damaged"));
        let file = fs::read(path).map_err(|error| OpenError::Other(error.to_string()))?;
        let header: &Header = file.first_chunk().ok_or_else(damaged)?;
        if !can_read(header) {
            return Err(damaged());
        }
        let salt = header[SALT].try_into().expect("32 bytes");
        let key = Key::new(password, salt).map_err(OpenError::Other)?;
        if !key.made(header) {
            return Err(OpenError::WrongPassword);
        }
        let mut vault = Self::new(path, key);
        vault.take_outside_changes().map_err(OpenError::Other)?;
        Ok(vault)
    }

    /// The notes inside, by name.
    pub fn note_names(&self) -> Vec<String> {
        self.files
            .keys()
            .filter(|name| !is_photo(name) && *name != PINNED && *name != CAPTIONS)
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

    /// What to tell the user if the photos can't be read.
    pub fn photos_problem(&self) -> Option<String> {
        self.photos_unreadable.then(|| t("locked-photos-unreadable"))
    }

    pub fn put(&mut self, name: &str, bytes: Vec<u8>) {
        self.photos_changed |= is_photo(name);
        self.files.insert(name.to_owned(), bytes);
        self.changed.insert(name.to_owned());
    }

    fn remove(&mut self, name: &str) {
        self.photos_changed |= is_photo(name);
        self.changed.insert(name.to_owned());
        self.files.remove(name);
        if is_photo(name) {
            self.add_captions(Captions::new());
        }
    }

    /// All the photos: the link of each, and its size.
    #[cfg(feature = "ocr")]
    pub fn photos(&self) -> impl Iterator<Item = (&str, usize)> {
        let photos = self.files.iter().filter(|(name, _)| is_photo(name));
        photos.map(|(name, bytes)| (name.as_str(), bytes.len()))
    }

    pub fn captions(&self) -> Captions {
        self.text(CAPTIONS).map(|text| captions::read(&text)).unwrap_or_default()
    }

    /// Also takes away those of photos that are gone.
    pub fn add_captions(&mut self, new: Captions) {
        let mut captions = self.captions();
        captions.extend(new);
        captions.retain(|link, _| self.files.contains_key(link));
        let text = captions::write(&captions).into_bytes();
        if text.is_empty() {
            if self.files.contains_key(CAPTIONS) {
                self.remove(CAPTIONS);
            }
        } else if self.get(CAPTIONS) != Some(&text) {
            self.put(CAPTIONS, text);
        }
    }

    pub fn is_pinned(&self, name: &str) -> bool {
        let names = self.text(PINNED).unwrap_or_default();
        names.lines().any(|other| other == name)
    }

    /// Pins the note `name`, or not any more.
    pub fn pin(&mut self, name: &str, pinned: bool) {
        if self.is_pinned(name) == pinned {
            return;
        }
        let names = self.text(PINNED).unwrap_or_default();
        let others = names.lines().filter(|other| *other != name);
        let names: Vec<_> = others.chain(pinned.then_some(name)).collect();
        match names[..] {
            [] => self.remove(PINNED),
            _ => self.put(PINNED, names.join("\n").into_bytes()),
        }
    }

    /// Adds a note and its photos (link and content) under free names, and
    /// changes the links to match. Returns the note's name.
    pub fn add_note(
        &mut self,
        base: &str,
        kind: Kind,
        text: &str,
        photos: Vec<(String, Vec<u8>)>,
    ) -> Result<String, String> {
        // Another window may have taken the names.
        self.take_outside_changes()?;
        let mut names = HashMap::new();
        for (link, bytes) in photos {
            let name = self.unused_photo_name(Path::new(&link));
            self.put(&name, bytes);
            names.insert(link, name);
        }
        let name = self.unused_note_name(base, kind);
        self.put(&name, storage::relink(text, &names).into_bytes());
        Ok(name)
    }

    /// Adds a copy of a photo, as it is. Returns its link.
    pub fn add_photo(&mut self, photo: &Photo) -> Result<String, String> {
        self.take_outside_changes()?;
        self.check_photos()?;
        let bytes = photo.read().map_err(|error| error.to_string())?;
        let name = self.unused_photo_name(photo.path());
        self.put(&name, bytes.into_owned());
        Ok(name)
    }

    /// Gives a note another name, with a number after it if taken. Returns it.
    pub fn rename_note(&mut self, name: &str, base: &str) -> Result<String, String> {
        // It moves the text, that another window may have changed.
        self.take_outside_changes()?;
        let Some(bytes) = self.files.get(name).cloned() else {
            return Ok(name.to_owned());
        };
        let pinned = self.is_pinned(name);
        self.pin(name, false);
        self.remove(name);
        let new = self.unused_note_name(base, storage::kind(Path::new(name)));
        self.put(&new, bytes);
        self.pin(&new, pinned);
        Ok(new)
    }

    /// Removes a note and its photos, except those that other notes use.
    pub fn remove_note(&mut self, name: &str) {
        let links = storage::photo_links(&self.text(name).unwrap_or_default());
        self.pin(name, false);
        self.remove(name);
        for link in links {
            self.remove_photo(&link);
        }
    }

    /// Removes the photo `link`, unless a note uses it.
    pub fn remove_photo(&mut self, link: &str) {
        let needle = format!("]({link})");
        let used = self.files.iter().any(|(name, bytes)| {
            !is_photo(name)
                && name != CAPTIONS
                && String::from_utf8_lossy(bytes).contains(&needle)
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
    fn unused_photo_name(&self, source: &Path) -> String {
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

    /// Encrypts the notes and writes them; the photos only if one was added or
    /// removed. What another window of the app saved meanwhile is kept, for
    /// every file not changed here.
    // shortcut: a new photo writes all of them again, on the UI thread: 0.3 s
    // with 200 MB. Save them in the background if files get bigger.
    pub fn save(&mut self) -> Result<(), String> {
        let _lock = self.take_outside_changes()?;
        self.write()
    }

    /// Writes the files again with the password of `fresh`, just made by
    /// `create`: that is the slow part, already done.
    pub fn set_password(&mut self, fresh: &Self) -> Result<(), String> {
        // Read with the old key, before it changes.
        let _lock = self.take_outside_changes()?;
        let old = std::mem::replace(&mut self.key, fresh.key.clone());
        // Who knows the old password may also have the key of the photos.
        self.photos_changed |= !self.photos_unreadable;
        let saved = self.write();
        if saved.is_err() {
            self.key = old;
        }
        saved
    }

    /// Whenever the power goes, what is on the disk works: the notes only say
    /// which is the new photos' file when it's complete, and the old one goes
    /// after that.
    fn write(&mut self) -> Result<(), String> {
        let photos = match self.photos {
            Some(photos)
                if !self.photos_changed
                    && (self.photos_unreadable || self.photos_path(&photos).exists()) =>
            {
                photos
            }
            _ => self.write_photos()?,
        };
        let new = self.photos != Some(photos);
        let start = [&MAGIC[..], &self.key.salt, &self.key.check].concat();
        let notes = self.entries(true).chain([(PHOTOS, &photos[..])]);
        let file = seal(&self.key.cipher, &start, notes)?;
        if let Err(error) = write_private(&self.path, &file) {
            if new {
                let _ = fs::remove_file(self.photos_path(&photos));
            }
            return Err(error);
        }
        self.header = file.first_chunk().copied();
        self.changed.clear();
        if new {
            self.photos = Some(photos);
            self.photos_changed = false;
            self.photos_unreadable = false;
            self.delete_old_photos(&photos);
        }
        Ok(())
    }

    /// Writes the photos in a new file with a new key.
    fn write_photos(&self) -> Result<PhotosFile, String> {
        self.check_photos()?;
        let mut photos = [0; 40];
        OsRng.fill_bytes(&mut photos);
        let ours = self.photos.as_ref().map_or(&self.key.salt[..4], |old| &old[..4]);
        photos[..4].copy_from_slice(ours);
        let file = seal(&photos_cipher(&photos), &[], self.entries(false))?;
        write_private(&self.photos_path(&photos), &file)?;
        Ok(photos)
    }

    /// Fails if there is a photos' file that can't be read: a new one would
    /// take its place, and it may only need to be put back from a copy.
    fn check_photos(&self) -> Result<(), String> {
        let there = |photos| self.photos_path(photos).try_exists().unwrap_or(true);
        match self.photos_problem() {
            Some(problem) if self.photos.as_ref().is_some_and(there) => Err(problem),
            _ => Ok(()),
        }
    }

    /// Deletes the photos' files of these notes that aren't `photos`: the one
    /// before, and what a crash in the middle of a save may have left.
    fn delete_old_photos(&self, photos: &PhotosFile) {
        let (ours, last) = (hex(&photos[..4]), hex(&photos[..8]));
        let files = fs::read_dir(photos_folder(&self.path));
        for file in files.into_iter().flatten().flatten() {
            let name = file.file_name();
            let name = name.to_string_lossy();
            let name = name.trim_start_matches('.');
            if name.starts_with(&ours) && !name.starts_with(&last) {
                let _ = fs::remove_file(file.path());
            }
        }
    }

    fn photos_path(&self, photos: &PhotosFile) -> PathBuf {
        photos_folder(&self.path).join(format!("{}.vault", hex(&photos[..8])))
    }

    /// Either the notes or the photos: name and content.
    fn entries(&self, notes: bool) -> impl Iterator<Item = (&str, &[u8])> + Clone {
        self.files
            .iter()
            .filter(move |(name, _)| is_photo(name) != notes)
            .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
    }

    /// Reads what another window of the app saved meanwhile. The files stay
    /// closed to other windows until what it returns is dropped.
    fn take_outside_changes(&mut self) -> Result<Option<fs::File>, String> {
        let lock = lock(&self.path);
        let mut header = [0; HEADER_SIZE];
        match fs::File::open(&self.path).and_then(|mut file| file.read_exact(&mut header)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(lock),
            Err(error) => return Err(error.to_string()),
            // Photos that couldn't be read may be back in their place.
            Ok(()) if self.header == Some(header) && !self.photos_unreadable => return Ok(lock),
            Ok(()) if !self.key.made(&header) => return Err(t("vault-has-another-password")),
            Ok(()) => {}
        }
        let file = fs::read(&self.path).map_err(|error| error.to_string())?;
        let damaged = || t("vault-damaged");
        let mut merged = unseal(&self.key.cipher, START_SIZE, file).ok_or_else(damaged)?;
        self.photos = merged.remove(PHOTOS).and_then(|bytes| bytes.try_into().ok());
        // Those of version 1 have to move to a file of their own.
        self.photos_changed |= merged.keys().any(|name| is_photo(name));
        self.photos_unreadable = false;
        if let Some(photos) = self.photos {
            let file = fs::read(self.photos_path(&photos)).unwrap_or_default();
            match unseal(&photos_cipher(&photos), 0, file) {
                Some(photos) => merged.extend(photos),
                None => self.photos_unreadable = true,
            }
        }
        for name in &self.changed {
            match self.files.get(name) {
                Some(bytes) => merged.insert(name.clone(), bytes.clone()),
                None => merged.remove(name),
            };
        }
        self.files = merged;
        self.header = Some(header);
        Ok(lock)
    }
}

/// Until what it returns is dropped, nobody else saves `vault` or its photos.
/// `None` where files can't be locked: there, two windows that save in the
/// same instant can lose a change.
pub fn lock(vault: &Path) -> Option<fs::File> {
    let folder = photos_folder(vault);
    fs::create_dir_all(&folder).ok()?;
    let file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(folder.join("lock"))
        .ok()?;
    file.lock().ok()?;
    Some(file)
}

/// Linux also promises memory that it doesn't have, then has to end some
/// program: reads in the text of `/proc/meminfo` if there is enough.
#[cfg(target_os = "linux")]
fn enough_memory(meminfo: &str) -> bool {
    let free: u64 = meminfo
        .lines()
        .filter(|line| line.starts_with("MemAvailable:") || line.starts_with("SwapFree:"))
        .filter_map(|line| line.split_whitespace().nth(1)?.parse::<u64>().ok())
        .sum();
    free >= MEMORY_KIB.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn memory_is_checked_before_it_is_used() {
        let meminfo = |free, swap| {
            format!("MemTotal: 9000 kB\nMemAvailable:   {free} kB\nSwapFree:  {swap} kB\n")
        };
        assert!(enough_memory(&meminfo(600, 424)));
        assert!(!enough_memory(&meminfo(600, 423)));
    }

    fn test_folder(name: &str) -> PathBuf {
        crate::i18n::init(None);
        let folder =
            std::env::temp_dir().join(format!("openscribble-vault-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    /// The photos' file of the notes at `path`. There must be no other.
    fn photos_file(path: &Path) -> PathBuf {
        let files = fs::read_dir(photos_folder(path)).unwrap();
        let mut files: Vec<_> = files.map(|file| file.unwrap().path()).collect();
        files.retain(|file| !file.ends_with("lock"));
        assert_eq!(files.len(), 1, "{files:?}");
        files.remove(0)
    }

    #[test]
    fn nothing_shows_without_the_password() {
        let folder = test_folder("open");
        let path = folder.join("locked-notes.vault");
        let sizes = || [&path, &photos_file(&path)].map(|file| fs::metadata(file).unwrap().len());
        let mut vault = Vault::create(&path, "password 123").unwrap();
        vault.save().unwrap();
        assert_eq!(sizes(), [1024, 1024]);
        vault.put("Diary.md", b"# Diary\nsecret 4821".to_vec());
        vault.put("Empty.note.md", Vec::new());
        vault.put("photos/card.jpg", b"PHOTO-BYTES-7730".to_vec());
        vault.save().unwrap();

        assert_eq!(sizes(), [1024, 1024], "the size says how much is inside");
        for file in [&path, &photos_file(&path)] {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = fs::metadata(file).unwrap().permissions().mode();
                assert_eq!(mode & 0o777, 0o600, "other users can copy it");
            }
            let file = fs::read(file).unwrap();
            for secret in [&b"Diary"[..], b"Empty", b"photos", b"card", b"4821", b"PHOTO"] {
                assert!(
                    !file.windows(secret.len()).any(|w| w == secret),
                    "readable on disk"
                );
            }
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
        for (file, name, fits) in [(0, "Diary.md", 780), (1, "photos/card.jpg", 945)] {
            for size in fits - 9..fits + 9 {
                open.put(name, vec![7; size]);
                open.save().unwrap();
                assert_eq!(sizes()[file], if size <= fits { 1024 } else { 2048 });
                let again = Vault::open(&path, "password 123").unwrap();
                assert_eq!(again.files, open.files);
            }
        }

        // One bit is enough to notice: a damaged file isn't a wrong password.
        let mut file = fs::read(&path).unwrap();
        for bad in [START_SIZE, HEADER_SIZE, 1500, file.len() - 1] {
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

    /// Files written when their format was new: if they don't open any more,
    /// nobody's locked notes do. In version 1 the photos are with the notes;
    /// the first save moves them.
    #[test]
    fn files_of_every_version_always_open() {
        let folder = test_folder("versions");
        let path = folder.join("locked-notes.vault");
        for fixture in ["tests/fixtures", "tests/fixtures/locked-2"].map(Path::new) {
            fs::create_dir_all(photos_folder(&path)).unwrap();
            for name in ["locked-notes.vault", "locked-photos/0a0b0c0d01020304.vault"] {
                if fixture.join(name).exists() {
                    fs::copy(fixture.join(name), folder.join(name)).unwrap();
                }
            }
            for _ in ["as it was", "saved"] {
                let mut vault = Vault::open(&path, "password 123").unwrap();
                assert_eq!(vault.note_names(), ["Diary.md", "Shopping.note.md"]);
                assert_eq!(vault.text("Diary.md").as_deref(), Some("# Diary\nperché 4821"));
                assert_eq!(vault.get("photos/card.jpg").unwrap(), b"PHOTO-BYTES-7730");
                vault.save().unwrap();
                assert!(fs::read(&path).unwrap().starts_with(&MAGIC));
            }
            // A window of version 1 that is still open writes like this.
            let mut vault = Vault::open(&path, "password 123").unwrap();
            let start = [&MAGIC_V1[..], &vault.key.salt, &vault.key.check].concat();
            let photos = vault.photos.unwrap();
            let files = [("A.md", &b"a"[..]), (PHOTOS, &photos), ("photos/new.jpg", b"new")];
            let old = seal(&vault.key.cipher, &start, files.into_iter()).unwrap();
            fs::write(&path, old).unwrap();
            vault.save().unwrap();
            let vault = Vault::open(&path, "password 123").unwrap();
            assert_eq!(vault.get("photos/card.jpg").unwrap(), b"PHOTO-BYTES-7730");
            assert_eq!(vault.get("photos/new.jpg").unwrap(), b"new");
            photos_file(&path);
            fs::remove_dir_all(photos_folder(&path)).unwrap();
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn pinned_notes_keep_their_pin() {
        let folder = test_folder("pins");
        let path = folder.join("locked-notes.vault");
        let mut vault = Vault::create(&path, "pw").unwrap();
        for name in ["A.md", "B.md"] {
            vault.put(name, b"text".to_vec());
            vault.pin(name, true);
        }
        let name = vault.rename_note("A.md", "C").unwrap();
        vault.save().unwrap();
        let mut vault = Vault::open(&path, "pw").unwrap();
        assert!(vault.is_pinned(&name) && vault.is_pinned("B.md") && !vault.is_pinned("A.md"));
        assert_eq!(vault.note_names(), ["B.md", "C.md"], "the list isn't a note");
        vault.remove_note("B.md");
        vault.pin("C.md", false);
        assert_eq!(vault.files.len(), 1, "no list if nothing is pinned");
        fs::remove_dir_all(&folder).unwrap();
    }

    /// What was in a photo goes away with it.
    #[test]
    fn captions_stay_with_their_photos() {
        let folder = test_folder("captions");
        let path = folder.join("locked-notes.vault");
        let mut vault = Vault::create(&path, "pw").unwrap();
        let links = ["photos/a.png", "photos/b.png"];
        for link in links {
            vault.put(link, b"photo".to_vec());
        }
        vault.put("Trip.md", b"![](photos/a.png)".to_vec());
        let caption = |link: &str| captions::read(&format!("{link}\t5\tdog\ttext\n"));
        for link in links.iter().chain(&["photos/gone.png"]) {
            vault.add_captions(caption(link));
        }
        vault.save().unwrap();
        let mut vault = Vault::open(&path, "pw").unwrap();
        assert!(vault.captions().keys().eq(&links));
        assert_eq!(vault.note_names(), ["Trip.md"], "they aren't a note");
        vault.remove_photo(links[1]);
        assert_eq!(vault.captions(), caption(links[0]));
        vault.remove_note("Trip.md");
        assert!(vault.files.is_empty());
        fs::remove_dir_all(&folder).unwrap();
    }

    /// Typing doesn't write the photos again; they are kept byte for byte, and
    /// an old file can't take the place of the last one.
    #[test]
    fn photos_have_a_file_of_their_own() {
        let folder = test_folder("photos");
        let path = folder.join("locked-notes.vault");
        let state = || (photos_file(&path), fs::read(photos_file(&path)).unwrap());
        let source = Path::new("tests/fixtures/ocr-photo.jpg");
        let mut vault = Vault::create(&path, "pw").unwrap();
        let link = vault.add_photo(&Photo::File(source.into())).unwrap();
        vault.put("Trip.md", format!("![]({link})").into_bytes());
        vault.save().unwrap();
        let old = state();
        vault.put("Trip.md", format!("more ![]({link})").into_bytes());
        vault.save().unwrap();
        assert!(state() == old, "the photos were written again");
        assert_eq!(fs::metadata(&path).unwrap().len(), 1024);
        let open = Vault::open(&path, "pw").unwrap();
        assert!(open.get(&link).unwrap() == fs::read(source).unwrap());

        vault.remove_note("Trip.md");
        vault.save().unwrap();
        assert_ne!(state().0, old.0);
        fs::write(photos_file(&path), old.1).unwrap();
        let open = Vault::open(&path, "pw").unwrap();
        assert!(open.photos_problem().is_some() && open.get(&link).is_none());
        fs::remove_dir_all(&folder).unwrap();
    }

    /// The power goes in the middle of a save, after any of its steps.
    #[test]
    fn a_save_cut_short_loses_nothing() {
        let folder = test_folder("crash");
        let path = folder.join("locked-notes.vault");
        let mut vault = Vault::create(&path, "pw").unwrap();
        let mut state = |text: &str, photo: &str| {
            vault.put("A.md", text.into());
            vault.put(photo, photo.into());
            vault.save().unwrap();
            [path.clone(), photos_file(&path)].map(|file| (fs::read(&file).unwrap(), file))
        };
        let [old_notes, old_photos] = &state("old", "photos/a.jpg");
        let [new_notes, new_photos] = &state("new", "photos/b.jpg");
        let name = new_photos.1.file_name().unwrap().to_string_lossy();
        let half = &(b"half".to_vec(), new_photos.1.with_file_name(format!(".{name}.tmp")));
        for (files, text, photos) in [
            ([old_notes, old_photos, half], "old", 1),
            ([old_notes, old_photos, new_photos], "old", 1),
            ([new_notes, old_photos, new_photos], "new", 2),
        ] {
            fs::remove_dir_all(photos_folder(&path)).unwrap();
            fs::create_dir(photos_folder(&path)).unwrap();
            for (bytes, file) in files {
                fs::write(file, bytes).unwrap();
            }
            let mut open = Vault::open(&path, "pw").unwrap();
            assert_eq!(open.text("A.md").as_deref(), Some(text));
            assert_eq!(open.entries(false).count(), photos);
            // The next photo takes away what was left.
            open.put("photos/c.jpg", b"c".to_vec());
            open.save().unwrap();
            photos_file(&path);
            let open = Vault::open(&path, "pw").unwrap();
            assert_eq!(open.entries(false).count(), photos + 1);
        }

        // The photos are written, then the notes can't be: as a full disk does.
        let blocked = folder.join(".locked-notes.vault.tmp");
        fs::create_dir(&blocked).unwrap();
        let mut open = Vault::open(&path, "pw").unwrap();
        open.put("photos/d.jpg", b"d".to_vec());
        let before = photos_file(&path);
        assert!(open.save().is_err());
        assert_eq!(photos_file(&path), before);
        fs::remove_dir(&blocked).unwrap();
        open.save().unwrap();
        assert!(Vault::open(&path, "pw").unwrap().get("photos/d.jpg").is_some());
        fs::remove_dir_all(&folder).unwrap();
    }

    /// Without its photos a note opens all the same, and nothing throws away
    /// a photos' file that is only damaged, or set aside.
    #[test]
    fn photos_that_cant_be_read_are_not_thrown_away() {
        let folder = test_folder("unreadable");
        let path = folder.join("locked-notes.vault");
        let source = folder.join("other.jpg");
        fs::write(&source, b"other").unwrap();
        let mut vault = Vault::create(&path, "pw").unwrap();
        vault.put("A.md", b"![](photos/a.jpg)".to_vec());
        vault.put("photos/a.jpg", b"a".to_vec());
        vault.save().unwrap();
        let photos = photos_file(&path);
        let good = fs::read(&photos).unwrap();
        let mut bad = good.clone();
        bad[500] ^= 1;

        fs::write(&photos, &bad).unwrap();
        let mut open = Vault::open(&path, "pw").unwrap();
        assert!(open.photos_problem().is_some());
        assert!(open.add_photo(&Photo::File(source.clone())).is_err());
        let mut without = open.clone();
        without.remove_note("A.md");
        assert!(without.save().is_err());
        open.put("B.md", b"b".to_vec());
        open.save().unwrap();
        let fresh = Vault::create(&path, "new pw").unwrap();
        open.set_password(&fresh).unwrap();
        assert_eq!(fs::read(photos_file(&path)).unwrap(), bad);

        // Put back from a copy, they are all there at the next save.
        fs::remove_file(&photos).unwrap();
        open.save().unwrap();
        assert!(open.photos_problem().is_some());
        fs::write(&photos, &good).unwrap();
        open.save().unwrap();
        assert!(open.photos_problem().is_none());
        assert_eq!(open.get("photos/a.jpg").unwrap(), b"a");

        // Who starts again with other notes keeps the photos of the old ones.
        let aside = folder.join("aside");
        fs::rename(&path, &aside).unwrap();
        let mut other = Vault::create(&path, "pw").unwrap();
        for photo in ["photos/b.jpg", "photos/c.jpg"] {
            other.put(photo, b"b".to_vec());
            other.save().unwrap();
        }
        fs::rename(&aside, &path).unwrap();
        let mut open = Vault::open(&path, "new pw").unwrap();
        assert_eq!(open.get("photos/a.jpg").unwrap(), b"a");

        // Gone while the notes are open, they are written again; before that,
        // the next photo starts a new file.
        fs::remove_file(&photos).unwrap();
        open.save().unwrap();
        let mut open = Vault::open(&path, "new pw").unwrap();
        assert_eq!(open.get("photos/a.jpg").unwrap(), b"a");
        delete_photos(&path).unwrap();
        open.save().unwrap();
        delete_photos(&path).unwrap();
        let mut open = Vault::open(&path, "new pw").unwrap();
        assert!(open.photos_problem().is_some());
        assert_eq!(open.add_photo(&Photo::File(source.clone())).unwrap(), "photos/other.jpg");
        open.save().unwrap();
        assert!(open.photos_problem().is_none());
        photos_file(&path);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_new_password_replaces_the_old_one() {
        let folder = test_folder("password");
        let path = folder.join("locked-notes.vault");
        let mut vault = Vault::create(&path, "password 123").unwrap();
        vault.put("Diary.md", b"secret".to_vec());
        vault.put("photos/a.jpg", b"a".to_vec());
        vault.save().unwrap();
        let (old, photos) = (fs::read(&path).unwrap(), photos_file(&path));
        let fresh = Vault::create(&path, "new password 456").unwrap();
        vault.set_password(&fresh).unwrap();
        assert!(matches!(
            Vault::open(&path, "password 123"),
            Err(OpenError::WrongPassword)
        ));
        let open = Vault::open(&path, "new password 456").unwrap();
        assert_eq!(open.get("Diary.md").unwrap(), b"secret");
        assert_eq!(open.get("photos/a.jpg").unwrap(), b"a");

        // A new file never replaces one that has another password.
        let mut other = Vault::create(&path, "password 123").unwrap();
        other.put("Other.md", b"other".to_vec());
        assert!(other.save().is_err());
        assert!(Vault::open(&path, "new password 456").is_ok());

        // An old copy with the old password doesn't open the photos of today.
        fs::rename(photos_file(&path), photos).unwrap();
        fs::write(&path, old).unwrap();
        let open = Vault::open(&path, "password 123").unwrap();
        assert!(open.photos_problem().is_some());
        fs::remove_dir_all(&folder).unwrap();
    }

    /// Two windows of the app on the same file: neither loses what the other
    /// saved.
    #[test]
    fn changes_made_in_another_window_are_kept() {
        let folder = test_folder("merge");
        let path = folder.join("locked-notes.vault");
        let mut app = Vault::create(&path, "pw").unwrap();
        for name in ["A.md", "C.md", "D.md", "E.md"] {
            app.put(name, b"old".to_vec());
        }
        app.save().unwrap();

        let mut other = Vault::open(&path, "pw").unwrap();
        other.put("B.md", b"b from the other".to_vec());
        other.put("C.md", b"c from the other".to_vec());
        other.put("E.md", b"e from the other".to_vec());
        other.save().unwrap();

        app.put("A.md", b"a from here".to_vec());
        app.remove_note("D.md");
        assert_eq!(app.rename_note("E.md", "B").unwrap(), "B 2.md");
        app.save().unwrap();
        let reopened = Vault::open(&path, "pw").unwrap();
        assert_eq!(reopened.note_names(), ["A.md", "B 2.md", "B.md", "C.md"]);
        assert_eq!(reopened.get("B 2.md").unwrap(), b"e from the other");
        assert_eq!(reopened.get("A.md").unwrap(), b"a from here");
        assert_eq!(reopened.get("B.md").unwrap(), b"b from the other");
        assert_eq!(reopened.get("C.md").unwrap(), b"c from the other");

        // The same names in both, for notes and photos.
        for (window, name) in [(&mut app, "New.md"), (&mut other, "New 2.md")] {
            let photos = vec![("photos/p.jpg".to_owned(), name.into())];
            let text = "![](photos/p.jpg)";
            assert_eq!(window.add_note("New", Kind::Markdown, text, photos).unwrap(), name);
            window.save().unwrap();
        }
        let reopened = Vault::open(&path, "pw").unwrap();
        for name in ["New.md", "New 2.md"] {
            let link = &storage::photo_links(&reopened.text(name).unwrap())[0];
            assert_eq!(reopened.get(link).unwrap(), name.as_bytes());
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn windows_that_save_together_wait_for_each_other() {
        let folder = test_folder("together");
        let path = folder.join("locked-notes.vault");
        Vault::create(&path, "pw").unwrap().save().unwrap();
        std::thread::scope(|scope| {
            for window in 0..4 {
                let path = &path;
                scope.spawn(move || {
                    let mut vault = Vault::open(path, "pw").unwrap();
                    for n in 0..8 {
                        vault.put(&format!("{window} {n}.md"), b"text".to_vec());
                        vault.save().unwrap();
                        vault.put(&format!("photos/{window}-{n}.jpg"), b"photo".to_vec());
                        vault.save().unwrap();
                    }
                });
            }
        });
        let vault = Vault::open(&path, "pw").unwrap();
        assert_eq!((vault.entries(true).count(), vault.entries(false).count()), (32, 32));
        photos_file(&path);
        fs::remove_dir_all(&folder).unwrap();
    }
}
