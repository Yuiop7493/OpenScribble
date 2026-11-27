//! Locked notes, encrypted with age (https://age-encryption.org) so they can
//! also be opened with the official `age` tool.
//!
//! One master key (an age X25519 identity) seals every locked note and its
//! photos. It is stored twice in `<notes>/.openscribble/`, each copy encrypted
//! with scrypt: `key.age` with the user's password and `recovery.age` with a
//! recovery code that is shown once. The password is typed once per session,
//! saving stays instant, and changing the password rewrites only `key.age`.
//!
//! A locked note gets a random file name (`<random>.md.age`), and so do its
//! photos (`photos/<random>.jpg.age`): neither the title nor the photo is
//! left anywhere in plain form.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use age::secrecy::{ExposeSecret, SecretString};
use age::x25519;

use crate::storage;

/// The unlocked master key. It lives only in memory.
#[derive(Clone)]
pub struct MasterKey(Arc<x25519::Identity>);

impl fmt::Debug for MasterKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MasterKey(..)")
    }
}

impl MasterKey {
    pub fn encrypt(&self, plaintext: &[u8]) -> Result<Vec<u8>, String> {
        age::encrypt(&self.0.to_public(), plaintext).map_err(|error| error.to_string())
    }

    pub fn decrypt(&self, ciphertext: &[u8]) -> Result<Vec<u8>, String> {
        age::decrypt(self.0.as_ref(), ciphertext).map_err(|error| error.to_string())
    }

    pub fn decrypt_text(&self, ciphertext: &[u8]) -> Result<String, String> {
        Ok(String::from_utf8_lossy(&self.decrypt(ciphertext)?).into_owned())
    }
}

#[derive(Debug, Clone)]
pub enum UnlockError {
    /// Neither the password nor the recovery code matched.
    WrongSecret,
    Other(String),
}

fn key_dir(folder: &Path) -> PathBuf {
    folder.join(".openscribble")
}

fn key_file(folder: &Path) -> PathBuf {
    key_dir(folder).join("key.age")
}

fn recovery_file(folder: &Path) -> PathBuf {
    key_dir(folder).join("recovery.age")
}

/// True once a password has been chosen for this notes folder.
pub fn has_key(folder: &Path) -> bool {
    key_file(folder).exists()
}

/// Creates the master key, protected by `password` and by a new recovery
/// code, which is returned so it can be shown once. Never replaces an
/// existing key: the notes locked with it would become unreadable.
pub fn create_key(folder: &Path, password: &str) -> Result<(MasterKey, String), String> {
    if has_key(folder) {
        return Err("this notes folder already has a key".to_owned());
    }
    let identity = x25519::Identity::generate();
    let code = recovery_code()?;
    fs::create_dir_all(key_dir(folder)).map_err(|error| error.to_string())?;
    write_wrapped(&recovery_file(folder), &identity, &code)?;
    write_wrapped(&key_file(folder), &identity, password)?;
    Ok((MasterKey(Arc::new(identity)), code))
}

/// Opens the master key with the password, or with the recovery code (then
/// the flag is true and the user should choose a new password).
pub fn unlock(folder: &Path, secret: &str) -> Result<(MasterKey, bool), UnlockError> {
    // Each attempt costs about a second of scrypt, so only try the recovery
    // file with something shaped like a recovery code.
    if let Some(code) = normalize_code(secret) {
        if let Ok(identity) = read_wrapped(&recovery_file(folder), &code) {
            return Ok((MasterKey(Arc::new(identity)), true));
        }
    }
    let identity = read_wrapped(&key_file(folder), secret)?;
    Ok((MasterKey(Arc::new(identity)), false))
}

/// Stores a new password for the key (to change it, or after a recovery).
pub fn set_password(folder: &Path, key: &MasterKey, password: &str) -> Result<(), String> {
    write_wrapped(&key_file(folder), &key.0, password)
}

/// Encrypts an identity with a passphrase. The plain content is a normal age
/// identity file, so `age -d -i key.age note.md.age` works too.
fn write_wrapped(path: &Path, identity: &x25519::Identity, secret: &str) -> Result<(), String> {
    let contents = SecretString::from(format!(
        "# OpenScribble master key\n{}\n",
        identity.to_string().expose_secret()
    ));
    let recipient = age::scrypt::Recipient::new(SecretString::from(secret.to_owned()));
    let wrapped = age::encrypt(&recipient, contents.expose_secret().as_bytes())
        .map_err(|error| error.to_string())?;
    storage::write_atomic(path, &wrapped).map_err(|error| error.to_string())
}

fn read_wrapped(path: &Path, secret: &str) -> Result<x25519::Identity, UnlockError> {
    let wrapped = fs::read(path).map_err(|error| UnlockError::Other(error.to_string()))?;
    let passphrase = age::scrypt::Identity::new(SecretString::from(secret.to_owned()));
    let contents = match age::decrypt(&passphrase, &wrapped) {
        Ok(contents) => contents,
        Err(
            age::DecryptError::DecryptionFailed
            | age::DecryptError::KeyDecryptionFailed
            | age::DecryptError::NoMatchingKeys
            | age::DecryptError::InvalidMac,
        ) => return Err(UnlockError::WrongSecret),
        Err(error) => return Err(UnlockError::Other(error.to_string())),
    };
    let damaged = || UnlockError::Other(format!("{} is damaged", path.display()));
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

/// 20 random characters in groups of four (100 bits), e.g. `7KQM-...`.
fn recovery_code() -> Result<String, String> {
    let mut bytes = [0u8; 20];
    getrandom::fill(&mut bytes).map_err(|error| error.to_string())?;
    let chars: Vec<u8> = bytes
        .iter()
        .map(|b| CODE_ALPHABET[usize::from(b & 31)])
        .collect();
    Ok(chars
        .chunks(4)
        .map(|group| String::from_utf8_lossy(group).into_owned())
        .collect::<Vec<_>>()
        .join("-"))
}

/// The recovery code as created, if `input` looks like one: any case, with
/// or without dashes and spaces, O read as 0 and I or L as 1.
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

/// 16 random hex digits, for file names that say nothing about the content.
pub fn random_name() -> Result<String, String> {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).map_err(|error| error.to_string())?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Where an encrypted photo goes: `photos/<stem>.<ext>.age`, or a random
/// name when names are hidden. Returns the path and the link.
fn locked_photo_path(
    folder: &Path,
    stem: &str,
    ext: &str,
    hide_names: bool,
) -> Result<(PathBuf, String), String> {
    let stem = if hide_names {
        random_name()?
    } else {
        stem.to_owned()
    };
    storage::unused_photo_path(folder, &stem, &format!("{ext}.age"))
        .map_err(|error| error.to_string())
}

/// Locks a plain note and the photos it links. The note is named
/// `<base_name>.md.age` (`.txt.age`), or gets a random name if
/// `hide_names`. The new files are written before the plain ones are
/// removed, so a crash never loses anything. Returns the locked note's path
/// and its text with the new photo links.
pub fn lock_note(
    folder: &Path,
    path: &Path,
    text: &str,
    key: &MasterKey,
    hide_names: bool,
    base_name: &str,
) -> Result<(PathBuf, String), String> {
    let mut text = text.to_owned();
    let mut plain_photos = Vec::new();
    for link in storage::photo_links(&text) {
        let photo = folder.join(&link);
        if link.ends_with(".age") || !photo.is_file() {
            continue;
        }
        let bytes = fs::read(&photo).map_err(|error| error.to_string())?;
        let link_path = Path::new(&link);
        let stem = link_path.file_stem().unwrap_or_default().to_string_lossy();
        let ext = link_path.extension().unwrap_or_default().to_string_lossy();
        let (locked_photo, new_link) = locked_photo_path(folder, &stem, &ext, hide_names)?;
        storage::write_atomic(&locked_photo, &key.encrypt(&bytes)?)
            .map_err(|error| error.to_string())?;
        text = text.replace(&format!("]({link})"), &format!("]({new_link})"));
        plain_photos.push(photo);
    }
    let suffix = format!("{}.age", storage::kind(path).extension());
    let locked = if hide_names {
        folder.join(format!("{}.{suffix}", random_name()?))
    } else {
        storage::unused_name(folder, base_name, &suffix, " ")
    };
    storage::write_atomic(&locked, &key.encrypt(text.as_bytes())?)
        .map_err(|error| error.to_string())?;
    fs::remove_file(path).map_err(|error| error.to_string())?;
    for photo in plain_photos {
        fs::remove_file(photo).map_err(|error| error.to_string())?;
    }
    Ok((locked, text))
}

/// Stores a photo for a locked note, encrypted. Returns the link to put in
/// the note.
pub fn import_photo(
    folder: &Path,
    source: &Path,
    key: &MasterKey,
    hide_names: bool,
) -> Result<String, String> {
    let bytes = fs::read(source).map_err(|error| error.to_string())?;
    let (path, link) = locked_photo_path(
        folder,
        &storage::photo_stem(source),
        &storage::photo_extension(source),
        hide_names,
    )?;
    storage::write_atomic(&path, &key.encrypt(&bytes)?).map_err(|error| error.to_string())?;
    Ok(link)
}

/// Adds `snippet` at the end of the locked note at `path`.
pub fn append(path: &Path, snippet: &str, key: &MasterKey) -> Result<(), String> {
    let mut text = key.decrypt_text(&fs::read(path).map_err(|error| error.to_string())?)?;
    text.push_str(storage::separator(&text));
    text.push_str(snippet);
    storage::write_atomic(path, &key.encrypt(text.as_bytes())?).map_err(|error| error.to_string())
}

/// Turns a locked note and its photos back into plain files; the note is
/// saved as `<base_name>.md` (`.txt`). Returns the plain note's path and
/// text.
pub fn unlock_note(
    folder: &Path,
    path: &Path,
    text: &str,
    key: &MasterKey,
    base_name: &str,
) -> Result<(PathBuf, String), String> {
    let mut text = text.to_owned();
    let mut locked_photos = Vec::new();
    for link in storage::photo_links(&text) {
        let photo = folder.join(&link);
        let Some(plain_name) = link.strip_suffix(".age") else {
            continue;
        };
        if !photo.is_file() {
            continue;
        }
        let bytes = key.decrypt(&fs::read(&photo).map_err(|error| error.to_string())?)?;
        let plain_path = Path::new(plain_name);
        let ext = plain_path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("jpg");
        let stem = plain_path.file_stem().unwrap_or_default().to_string_lossy();
        let stem = if storage::is_random_name(&stem) {
            "photo".into()
        } else {
            stem
        };
        let (copy, new_link) =
            storage::unused_photo_path(folder, &stem, ext).map_err(|error| error.to_string())?;
        storage::write_atomic(&copy, &bytes).map_err(|error| error.to_string())?;
        text = text.replace(&format!("]({link})"), &format!("]({new_link})"));
        locked_photos.push(photo);
    }
    let plain = storage::new_note_path(folder, base_name, storage::kind(path));
    storage::write_atomic(&plain, text.as_bytes()).map_err(|error| error.to_string())?;
    fs::remove_file(path).map_err(|error| error.to_string())?;
    for photo in locked_photos {
        fs::remove_file(photo).map_err(|error| error.to_string())?;
    }
    Ok((plain, text))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_folder(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("notes-app-crypto-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn password_and_recovery_code_open_the_same_key() {
        let folder = test_folder("key");
        let (key, code) = create_key(&folder, "correct horse").unwrap();
        let sealed = key.encrypt(b"hello").unwrap();
        assert!(
            create_key(&folder, "other").is_err(),
            "an existing key was replaced"
        );

        let (by_password, via_code) = unlock(&folder, "correct horse").unwrap();
        assert!(!via_code);
        assert_eq!(by_password.decrypt(&sealed).unwrap(), b"hello");

        // Typed sloppily: lower case, no dashes.
        let sloppy = code.replace('-', "").to_lowercase();
        let (by_code, via_code) = unlock(&folder, &sloppy).unwrap();
        assert!(via_code);
        assert_eq!(by_code.decrypt(&sealed).unwrap(), b"hello");

        assert!(matches!(
            unlock(&folder, "wrong"),
            Err(UnlockError::WrongSecret)
        ));

        set_password(&folder, &by_code, "new password").unwrap();
        assert!(matches!(
            unlock(&folder, "correct horse"),
            Err(UnlockError::WrongSecret)
        ));
        assert!(unlock(&folder, "new password").is_ok());
        assert!(
            unlock(&folder, &code).is_ok(),
            "the recovery code stopped working"
        );

        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn key_file_is_a_normal_age_identity_file() {
        let folder = test_folder("format");
        let (key, _) = create_key(&folder, "pw").unwrap();
        let note = key.encrypt(b"# Secret").unwrap();

        // What `age -d -i key.age note.md.age` does: decrypt the identity
        // file with the passphrase, parse it, decrypt the note.
        let wrapped = fs::read(key_file(&folder)).unwrap();
        let passphrase = age::scrypt::Identity::new(SecretString::from("pw".to_owned()));
        let identity_file = age::decrypt(&passphrase, &wrapped).unwrap();
        let identities = age::IdentityFile::from_buffer(&identity_file[..])
            .unwrap()
            .into_identities()
            .unwrap();
        let decryptor = age::Decryptor::new(&note[..]).unwrap();
        let mut reader = decryptor
            .decrypt(identities.iter().map(|identity| identity.as_ref() as _))
            .unwrap();
        let mut plain = String::new();
        std::io::Read::read_to_string(&mut reader, &mut plain).unwrap();
        assert_eq!(plain, "# Secret");

        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn recovery_codes_are_well_formed() {
        let code = recovery_code().unwrap();
        assert_eq!(code.len(), 24);
        assert_eq!(normalize_code(&code), Some(code.clone()));
        assert_eq!(normalize_code("not a code"), None);
    }
}
