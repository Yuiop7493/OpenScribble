# OpenScribble

A fantastic notes app with cool features like OCR support, encryption,
markdown and photos.

Local-first: notes are plain Markdown files in a folder you can open with
anything. The interface is drawn by [iced](https://iced.rs) (no Electron, no
web view). Windows and Linux. Free software under the GNU GPL 3.0 or later.

## Run

    cargo run --release              # notes go in Documents/OpenScribble
    cargo run --release -- D:\notes  # or in any folder you pick

## Text in photos

"Add photo" copies the photo into the notes folder (`photos/`), links it in
the note and adds the text found in it. The text is read on your computer by
PaddleOCR PP-OCRv6 models (Latin alphabets, Greek, Chinese, Japanese) through
[oar-ocr](https://github.com/GreatV/oar-ocr); nothing is uploaded. The models
(about 30 MB) download the first time, into `%APPDATA%\openscribble\models`
or `~/.local/share/openscribble/models`.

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

- A locked note gets a random file name (`<random>.md.age`), and so do its
  photos (`photos/<random>.jpg.age`): titles and photos are not readable on
  disk.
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

## Languages

The app follows the system language (English and Italian so far); force one
with `NOTES_LANG=en`. The text lives in `locales/<language>/main.ftl`
([Fluent](https://projectfluent.org)): to add a language, copy the English
file, translate it and add it to `LOCALES` in `src/i18n.rs`.

## Tests

    cargo test --release

The OCR test is skipped by default because it needs ONNX Runtime and the
models: point `ORT_DYLIB_PATH` at the library and run
`cargo test --release -- --ignored`. `NOTES_SNAPSHOTS=<folder>` also saves
pictures of the lock screens, drawn by iced's headless simulator.

## License

GNU General Public License, version 3 or (at your option) any later version:
see [LICENSE](LICENSE).
