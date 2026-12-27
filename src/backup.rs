//! A copy of all the notes in a new folder, wherever the user wants. Inside:
//! `notes/`, like the notes folder, and `locked-notes.vault` with
//! `locked-photos/`, encrypted as they are.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::vault;

/// In the copy until it's complete: the app or the computer can stop halfway.
const INCOMPLETE: &str = "INCOMPLETE";

/// Copies the notes in the folder `notes` and those locked in `vault` in a new
/// folder in `place`. Returns where; if it fails nothing is left of it.
pub fn make(notes: &Path, vault: &Path, place: &Path) -> io::Result<PathBuf> {
    let backup = new_folder(place)?;
    let mark = backup.join(INCOMPLETE);
    let made = fs::write(&mark, "")
        .and_then(|()| copy_notes(notes, &backup.join("notes")))
        .and_then(|()| copy_locked(vault, &backup))
        .and_then(|()| fs::remove_file(&mark));
    if made.is_err() {
        let _ = fs::remove_dir_all(&backup);
    }
    made.map(|()| backup)
}

/// `OpenScribble backup`, or `OpenScribble backup 2`... if taken.
fn new_folder(place: &Path) -> io::Result<PathBuf> {
    let mut number = 1;
    loop {
        let folder = place.join(match number {
            1 => "OpenScribble backup".to_owned(),
            _ => format!("OpenScribble backup {number}"),
        });
        match fs::create_dir(&folder) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => number += 1,
            made => return made.map(|()| folder),
        }
    }
}

fn copy_notes(notes: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir(to)?;
    // All listed before the first copy: `to` can be inside `notes`.
    let mut files = list(notes, false)?;
    // The second one has the key of the notes locked by version 0.1.
    for folder in ["photos", ".openscribble"].map(|name| notes.join(name)) {
        if folder.try_exists()? {
            files.extend(list(&folder, true)?);
        }
    }
    copy_all(&files, notes, to)
}

fn copy_locked(vault: &Path, to: &Path) -> io::Result<()> {
    if !vault.try_exists()? {
        return Ok(());
    }
    // The two files go together: nobody saves them in the meantime.
    let _lock = vault::lock(vault);
    let mut files = list(&vault::photos_folder(vault), false)?;
    files.retain(|file| file.extension().is_some_and(|ext| ext == "vault"));
    files.push(vault.to_path_buf());
    copy_all(&files, vault.parent().unwrap_or(Path::new("")), to)
}

/// The files in `folder` and, if `deep`, in the folders inside it.
fn list(folder: &Path, deep: bool) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(folder).map_err(|error| about(folder, &error))? {
        let path = entry?.path();
        if path.is_dir() {
            if deep {
                files.extend(list(&path, true)?);
            }
        // The others are saves in progress.
        } else if path.is_file() && path.extension().is_none_or(|ext| ext != "tmp") {
            files.push(path);
        }
    }
    Ok(files)
}

fn copy_all(files: &[PathBuf], from: &Path, to: &Path) -> io::Result<()> {
    files.iter().try_for_each(|file| {
        let name = file.strip_prefix(from).map_err(io::Error::other)?;
        copy(file, &to.join(name)).map_err(|error| about(file, &error))
    })
}

/// Unlike `fs::copy`, it ends when the copy is really on the disk, that may be
/// about to be unplugged, and keeps the date everywhere: the list of the notes
/// is in that order.
fn copy(from: &Path, to: &Path) -> io::Result<()> {
    if let Some(folder) = to.parent() {
        fs::create_dir_all(folder)?;
    }
    let mut source = fs::File::open(from)?;
    let mut copy = fs::File::create_new(to)?;
    let data = source.metadata()?;
    io::copy(&mut source, &mut copy)?;
    // Not all disks can keep them.
    let _ = data.modified().and_then(|time| copy.set_modified(time));
    #[cfg(unix)]
    let _ = copy.set_permissions(data.permissions());
    copy.sync_all()
}

/// The same error, that says which file it's about.
fn about(file: &Path, error: &io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{}: {error}", file.display()))
}
