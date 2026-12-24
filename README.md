# OpenScribble

A fantastic notes app with cool features like OCR support, encrypted notes,
markdown editing and photo support!

Local-first: notes are plain files in a folder you can open with anything.
The interface is drawn by [iced](https://iced.rs) (no Electron, no web view).
Windows and Linux. Free software under the GNU GPL 3.0 or later.

## What it does

- **Markdown notes made easy.** The buttons (or Ctrl+B, Ctrl+I, Ctrl+E) write
  the Markdown for you: no need to type asterisks. While you type, bold looks
  bold, titles stand out and the Markdown signs fade. "Preview" switches to
  the finished page, photos included, and "Edit" switches back.
- **Plain text notes** (`.txt`) for when Markdown isn't wanted.
- **Photos in the middle of the text.** For each photo you choose: put the
  photo in the note, or turn it into text (OCR).
- **Locked notes**: encrypted with a password, with a recovery code.
- Autosave, English and Italian interface.

## Build and run

Install [Rust](https://rustup.rs), then:

    cargo run --release                          # notes go in Documents/OpenScribble
    cargo run --release -- D:\notes              # or in any folder you pick
    cargo build --release --no-default-features  # the version without OCR

The version without OCR is smaller (about 16 MB instead of 36) and needs no
ONNX Runtime; everything else works the same.

## Arch Linux

`packaging/arch/PKGBUILD` builds both versions from the same sources, as two
packages: `openscribble` (with text recognition; it brings `onnxruntime-cpu`
from the Arch repositories) and `openscribble-noocr` (without). Install one of
the two:

    cd packaging/arch
    makepkg -s                                        # sources from GitHub
    OPENSCRIBBLE_GIT=file://$HOME/OpenScribble makepkg -s   # or from a local checkout
    sudo pacman -U openscribble-0.1.1-1-x86_64.pkg.tar.zst  # or openscribble-noocr-…

While the GitHub repository is private, use the SSH address instead:
`OPENSCRIBBLE_GIT=ssh://git@github.com/Yuiop7493/OpenScribble.git makepkg -s`.

The app then appears in the application menu. It runs on Wayland and on
X11; "Add photo" uses the desktop's file picker (`xdg-desktop-portal`).

## Reading text in photos (OCR)

The text is read on your computer by PaddleOCR PP-OCRv6 models (Latin
alphabets, Greek, Chinese, Japanese) through
[oar-ocr](https://github.com/GreatV/oar-ocr); photos are never uploaded. The
first time, the app asks before downloading the model, once, into
`%APPDATA%\openscribble\models` or `~/.local/share/openscribble/models`.
In Settings you choose the model (Tiny about 6 MB and fastest, Small about
30 MB, Medium about 132 MB and most accurate) and can delete it again.

It needs ONNX Runtime next to the program (tested with 1.32):
`onnxruntime.dll` on Windows, from the
[Microsoft.ML.OnnxRuntime](https://www.nuget.org/packages/Microsoft.ML.OnnxRuntime)
package (`runtimes/win-x64/native/`), which also needs the Microsoft Visual
C++ runtime; `libonnxruntime.so` on Linux, or the system's copy.

## Locked notes

"Lock note" encrypts a note and its photos with [age](https://age-encryption.org).
The first time, the app asks for a password (at least 8 characters) and shows
a recovery code once: write it down, it is the only way back if the password
is forgotten. The password is typed once per session; "Lock now" forgets it.

- A locked note can't be opened without the password or the recovery code.
- File names stay readable by default (`Diary.md.age`, `photos/card.jpg.age`):
  only the content is encrypted. In Settings you can hide the names instead:
  notes locked from then on get random names.
- One master key seals all locked notes. It is kept in `.openscribble/`
  inside the notes folder, encrypted twice: with the password (`key.age`) and
  with the recovery code (`recovery.age`). Changing the password rewrites
  only `key.age`.
- Without this app, the official age tool opens a note:
  `age -d -i .openscribble/key.age NOTE.md.age` (it asks for the password).
- Not hidden: how many locked notes there are, their sizes and when they
  changed. A note saved in plain text before being locked may still be
  recoverable from the disk with forensic tools, so lock private notes before
  writing in them. The photo you pick stays where it was; only the copy in
  the notes folder is encrypted.

## Settings and languages

Settings are kept in `%APPDATA%\openscribble\settings.txt` (`~/.config/openscribble/`
on Linux). The app follows the system language (English and Italian so far);
force one with `NOTES_LANG=en`. The text lives in `locales/<language>/main.ftl`
([Fluent](https://projectfluent.org)): to add a language, copy the English
file, translate it and add it to `LOCALES` in `src/i18n.rs`.

## Tests

    cargo test --release
    cargo test --release --no-default-features

The OCR test is skipped by default because it needs ONNX Runtime and the
models: point `ORT_DYLIB_PATH` at the library and run
`cargo test --release -- --ignored`. `NOTES_SNAPSHOTS=<folder>` also saves
pictures of the screens, drawn by iced's headless simulator.

## License

GNU General Public License, version 3 or (at your option) any later version:
see [LICENSE](LICENSE).
