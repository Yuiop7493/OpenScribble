# OpenScribble

A fantastic notes app with cool features like OCR support, encrypted notes, markdown editing and photo support!

Local-first: notes are plain files in a folder you can open with anything.
The interface is drawn by [iced](https://iced.rs) (no Electron, no web view).
Windows and Linux. Free software under the GNU GPL 3.0 or later.

## What it does

The app has two parts, each with its own notes:

- **Notes**, for everyone: the buttons (or Ctrl+B, Ctrl+I, Ctrl+E) make bold,
  italic, titles, lists and things to tick, and no sign shows. `**` and `#`, if
  you type them, are just text. Photos go under the text; a click shows one big.
  In the settings you can choose their font, among those of your computer, or
  import your own: `.ttf` and `.otf` files.
- **Markdown**, for those who know it: the same buttons write the signs, or you
  type them. Photos go in the middle of the text, and "Preview" switches to the
  finished page.

In both:

- **Photos** come in with the button, with Ctrl+V (a screenshot, or files copied
  from their folder) or dropped on the window.
- **Files become notes** when you drop them on the window: a `.md` file is moved
  to the notes folder, with a copy of the photos it has in `photos/`. A `.txt`
  file becomes a `.md` one, in the part that is open, and the old file goes to
  the trash.
- **A menu for each note** of the list, to pin, rename, export, lock or delete it:
  the three dots that show under the pointer, or a right click. The list shows
  the note's name, or its first line until you give it one.
- **Search** (Ctrl+F) in the names and in the text of the notes, whatever the
  capitals and accents. The words found have another colour in the open note;
  Enter or F3 goes to the next ones. Locked notes are searched only while they
  are open.
- **Search inside photos**, if you turn it on in the settings: each photo gets a
  caption with what it shows and what is written in it, and the search looks
  there too. You see it above the photo when you open it big, or by resting the
  pointer on it in a preview.
- **Links** open with Ctrl+click, in the text too: `https://…`, `www.…` and those
  of Markdown.
- **A right click on the text** opens a menu to copy and paste. What is copied
  from a plain note keeps its formatting, unless you choose "Paste without
  formatting" (Ctrl+Shift+V); text from other programs comes in without.
- **Undo** (Ctrl+Z) and redo (Ctrl+Y or Ctrl+Shift+Z), formatting included, as
  long as the note stays open. Photos added or removed aren't undone.
- **Deleted notes go to the system's trash**, with their photos. Locked ones
  don't: they are deleted forever.
- **Photos become text** (OCR), read on your computer: for each photo you
  choose to put it in the note, or only the text that is in it.
- **Locked notes**: encrypted with your password, and completely hidden until
  you type it.
- **Export** of a note where you want, as Markdown or, if it has no photos, as
  plain text.
- **Backup** of all the notes, with a button in the settings.
- **Pinned notes** are before the others in the list.
- Autosave, a dark theme and a light one, and an interface in English or Italian.
- The window opens where you left it, with the same size (on Wayland the desktop
  decides where); the first time, in a size that suits the screen.

## Install on Windows

Run `OpenScribble-<version>-setup.exe`. It needs no administrator, and lets
you leave out the OCR. To make the installer, with
[Inno Setup 6](https://jrsoftware.org/isinfo.php) and `onnxruntime.dll` in
`target/release` (see [below](#reading-text-in-photos-ocr)), double-click
`packaging/windows/build-installer.bat`: it goes in `target/installer`.

## Install on Linux

It runs on Wayland and on X11, and uses the desktop's file dialogs
(`xdg-desktop-portal`, which GNOME, KDE and most desktops bring along). To paste
photos it needs `wl-clipboard` on Wayland and `xclip` on X11. On Wayland photos
can't be dropped on the window yet: the library that draws it doesn't take them.

### Any distribution

`OpenScribble-<version>-x86_64.AppImage` is the whole app, OCR included, in one
file for distributions from 2020 on. Nothing to install: make it executable and
open it.

    chmod +x OpenScribble-1.1.1-x86_64.AppImage
    ./OpenScribble-1.1.1-x86_64.AppImage

If it says that FUSE is missing, install your distribution's `fuse3`, or start
it with `--appimage-extract-and-run`.

`packaging/linux/build-appimage.sh` makes it, in `dist`. It needs, from the Arch
repositories, `cargo-zigbuild` and `squashfs-tools`, and two files in
`target/release`: `libonnxruntime.so`
(see [below](#reading-text-in-photos-ocr)) and `runtime-x86_64` from
[type2-runtime](https://github.com/AppImage/type2-runtime/releases).

### Arch Linux

`packaging/arch/PKGBUILD` builds both versions from the same sources, as two
packages: `openscribble` (with text recognition; it brings `onnxruntime-cpu`
from the Arch repositories) and `openscribble-noocr` (without). Install one of
the two:

    cd packaging/arch
    makepkg -s                                        # sources from GitHub
    OPENSCRIBBLE_GIT=file://$HOME/OpenScribble makepkg -s   # or from a local checkout
    sudo pacman -U openscribble-1.1.1-1-x86_64.pkg.tar.zst  # or openscribble-noocr-…

While the GitHub repository is private, use the SSH address instead:
`OPENSCRIBBLE_GIT=ssh://git@github.com/Yuiop7493/OpenScribble.git makepkg -s`.

The app then appears in the application menu.

## Build and run

Install [Rust](https://rustup.rs), then:

    cargo run --release                          # notes go in Documents/OpenScribble
    cargo run --release -- D:\notes              # or in any folder you pick
    cargo build --release --no-default-features  # the version without OCR

The version without OCR is about half the size and needs no ONNX Runtime;
everything else works the same.

## Where the files are

Notes are in `Documents/OpenScribble` (or in the folder given to the program),
one Markdown file each, with their photos in `photos/`. The file has the name of
the note (`Untitled`, or `Senza titolo` in Italian, if it has none), and says
which part it's of: `Trip.md` is a Markdown note, `Shopping.note.md` a plain one.
In the file of a plain note, signs that were typed have a `\` before them
(`\*\*`), so other programs show them as text too. The `.txt` files of version
0.1 are plain notes as well: one becomes a `.note.md` when it gets formatting or
photos.

The names of the files of the pinned notes are in `.pinned`, in the same folder;
the captions of the photos, if you want them, in `.captions`. You can delete it:
the app makes them again.

The app keeps the rest in one folder, the same for an installed app and for
one built from source: `%LOCALAPPDATA%\OpenScribble` on Windows,
`~/.local/share/openscribble` on Linux, or the one in the `OPENSCRIBBLE_HOME`
variable. In it:

- `locked-notes.vault` and `locked-photos/`: the locked notes and their photos;
- `settings.txt`: the settings;
- `models/`: the models that read text in photos and make their captions;
- `fonts/`: the fonts you imported.

Uninstalling the app on Windows deletes the settings, the models and the
imported fonts, never a note. On Linux it leaves them all.

"Make a copy…", in the settings, copies all the notes to a new folder,
`OpenScribble backup`, wherever you choose. Settings, models and fonts aren't in
it. To put the notes back, close the app, then copy what is in its `notes` folder
(hidden files too) to `Documents/OpenScribble`, and `locked-notes.vault` with
`locked-photos/` to the app's folder: these two go together, replace the locked
notes that are there, and open with the password they had then. A backup with a
file called `INCOMPLETE` in it was cut short: don't rely on it.

## When notes are saved

The open note is in memory: while you write, the app writes it on the disk
every 7 seconds, only if it changed. It saves
at once when you open another note, go to another window or close the app, and
when the computer shuts down or, on Linux, the session ends. A power cut takes
away 7 seconds of writing at most, and so does an X11 server that is killed.
Neither leaves half a note: a new file takes the place of the old one only when
it's complete.

Other programs can change the same files. When you come back to the app's
window, it shows the notes as they are now. If a note was changed there while
you were writing in it, both versions stay: yours goes in a new note, such as
`Trip 2`, and the other keeps its name.

## Reading text in photos (OCR)

The text is read on your computer by PaddleOCR PP-OCRv6 models (Latin
alphabets, Greek, Chinese, Japanese) through
[oar-ocr](https://github.com/GreatV/oar-ocr); photos are never uploaded. The
first time, the app asks before downloading the model, once. In Settings you
choose the model (Tiny about 6 MB and fastest, Small about 30 MB, Medium about
132 MB and most accurate) and can delete it again.

Captions, off until you turn them on in the settings, also need
[SigLIP 2](https://huggingface.co/onnx-community/siglip2-base-patch16-224-ONNX),
another 63 MB, once. It tells which of the almost 500 things in
`assets/things/words.txt` a photo shows: "dog, beach, sea", not a sentence, and
now and then it's wrong. The app looks at the photos one at a time in the
background, about half a second each, and stops when all have a caption. To add
a thing, write it in that file and make its numbers again: `packaging/things`
says how.

It needs ONNX Runtime (tested with 1.32), which the installer for Windows and
the AppImage bring along. An app built from source looks for it next to the
program: `onnxruntime.dll` on Windows, from the
[Microsoft.ML.OnnxRuntime](https://www.nuget.org/packages/Microsoft.ML.OnnxRuntime)
package (`runtimes/win-x64/native/`), which also needs the Microsoft Visual
C++ runtime; on Linux `libonnxruntime.so`, the biggest file in `lib/` of
`onnxruntime-linux-x64-<version>.tgz` from its
[releases](https://github.com/microsoft/onnxruntime/releases), or the system's
copy.

## Locked notes

"Lock note", in the note's menu, moves it among the locked ones with its photos,
and deletes the plain files. All locked notes are in one encrypted file, and
their photos in another, exactly as they were: typing in a note doesn't write
them again. The first time, the app asks for a password (at least 12
characters). It is typed once per session; "Lock now" forgets it, and so does the
app by itself after 10 minutes without using it: in the settings you can choose
from 5 minutes to an hour, or never.

- **Hard to guess**: the key comes from the password through Argon2id, with
  2 GiB of memory and three passes. Every try costs that much to whoever
  copies the file too, graphics cards or not, and opening the notes takes you
  a few seconds. A password of four or five random words is out of reach.
- **Hidden**: until the password is typed, neither the app nor the files say
  what the locked notes are called, how many or how long they are, or if they
  have photos. Each file is always as big as a power of two, 1 MiB or more: only
  photos make theirs grow, by doubling. When each last changed does show.
- **Encrypted** with XChaCha20-Poly1305, which also notices any change made to
  the files. The app decrypts them in memory, never on the disk. The captions of
  their photos are in there too; a photo that gets locked leaves none outside.
- **A key only for the photos**: it's random, it's inside the notes' file, and
  it changes with every photo added or removed. Their file alone is no help in
  guessing the password, and an old one can't take the place of the last one.
- If the photos' file is lost or damaged the notes open without it, and the app
  says so.
- **No recovery**: if the password is forgotten, nobody can open the notes.
  Write it down somewhere safe.
- An exported copy of a locked note isn't locked: the app warns about it. And
  a note saved before being locked may still be recoverable from the disk with
  forensic tools, so lock private notes before writing in them. The photo you
  pick stays where it was; only the copy in the note is encrypted. Photos taken
  out of the note before locking it are in the trash.

### If you forgot the password

You can delete all the locked notes, and start again with a new password; the
other notes aren't touched. In Windows open the Control Panel, "Programs and
Features", choose OpenScribble and then "Change" ("Modify" in the Windows
Settings).

On Linux, and in an app built from source, the same button is in a hidden
"Admin" part of the settings: to see it, open the settings and press
↑ ↑ ↓ ↓ ← → ← → B A.

### Notes locked by version 0.1

That version kept each locked note in a file of its own (`Diary.md.age`). If
the notes folder has some, "Import locked notes" appears below the list: type
the password of that version, or its recovery code, and they join the others.
Then the old files are deleted, as their names can be read.

## Languages

The app follows the system language (English and Italian so far) until you
choose one in the settings; `NOTES_LANG=en` forces one. The text lives in
`locales/<language>/main.ftl` ([Fluent](https://projectfluent.org)): to add a
language, copy the English file, translate it and add it to `LOCALES` in
`src/i18n.rs`.

## Tests

    cargo test --release
    cargo test --release --no-default-features

Three tests are skipped by default. Two, in the version with OCR, need ONNX
Runtime and the models: point `ORT_DYLIB_PATH` at the library. The other, on
Windows, leaves two small files in the real trash. `cargo test --release --
--ignored` runs them. `NOTES_SNAPSHOTS=<folder>` also saves pictures of the
screens, drawn by iced's headless simulator.

## License

GNU General Public License, version 3 or (at your option) any later version:
see [LICENSE](LICENSE). The fonts built into the app have their own licenses,
in `assets/fonts`: [Inter](https://rsms.me/inter) (SIL Open Font License 1.1;
its bold italic is made here, by slanting the bold) and a few
[Lucide](https://lucide.dev) icons (ISC and MIT). `vendor/cosmic-text` is
[cosmic-text](https://github.com/pop-os/cosmic-text) 0.15.0 (MIT or Apache 2.0)
with three changes, explained in `Cargo.toml`. The numbers of the words in
`assets/things` come from Google's SigLIP 2 (Apache 2.0).
