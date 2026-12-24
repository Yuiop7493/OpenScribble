//! Tests of the whole app: they drive `App` with the messages the window
//! sends, and click through the real screens with iced's headless simulator.
//! The slow background steps (making keys, decoding photos) are run directly,
//! as the tasks would.

use super::*;
use iced::widget::text_editor::Motion;
use iced_test::Simulator;
use iced_test::selector::Candidate;

/// An app on an empty notes folder, with its vault next to it. Returns the
/// folder with both.
fn test_app(name: &str) -> (PathBuf, App) {
    i18n::init();
    let folder =
        std::env::temp_dir().join(format!("openscribble-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let app = restart(&folder);
    (folder, app)
}

fn restart(folder: &Path) -> App {
    App::with_folder(folder.join("notes"), folder.join("locked-notes.vault")).0
}

/// Starts a new note in one of the two parts of the app.
fn new_note(app: &mut App, kind: Kind) {
    let _ = app.update(Message::ShowPart(kind));
    let _ = app.update(Message::NewNote);
}

fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        let edit = if c == '\n' {
            Edit::Enter
        } else {
            Edit::Insert(c)
        };
        let _ = app.update(Message::Edit(Action::Edit(edit)));
    }
}

/// Lets the autosave write what was typed.
fn autosave(app: &mut App) {
    std::thread::sleep(AUTOSAVE_DELAY);
    let _ = app.update(Message::AutosaveTick);
    assert!(!app.dirty);
}

/// Picks a photo with "Add photo" and chooses to put it in the note.
fn insert_photo(app: &mut App, source: &Path) {
    let _ = app.update(Message::PhotoPicked(Some(source.to_path_buf())));
    if cfg!(feature = "ocr") {
        assert!(matches!(app.modal, Modal::PhotoChoice(_)));
        let _ = app.update(Message::InsertPhoto);
    }
}

/// Loads the photos of the open note, as the app does in the background.
fn load_photos(app: &mut App) {
    let links = app.photo_links();
    let photos = storage::read_photos(&app.folder, &links).unwrap();
    let place = app.current_place().unwrap();
    let loaded = photos::load_for_display(photos);
    assert_eq!(loaded.len(), links.len(), "some photo didn't load");
    let _ = app.update(Message::PhotosLoaded(place, loaded));
}

/// Types a new password twice and waits for the app to make its key.
fn choose_password(app: &mut App, password: &str) {
    let _ = app.update(Message::PasswordInput(password.into()));
    let _ = app.update(Message::SecondPasswordInput(password.into()));
    let _ = app.update(Message::SubmitNewPassword);
    password_ready(app, password);
}

fn password_ready(app: &mut App, password: &str) {
    assert!(app.waiting());
    let fresh = Vault::create(&app.vault_file, password);
    let _ = app.update(Message::PasswordReady(fresh));
}

/// Types the password of the locked notes and waits for the app to open them.
fn unlock(app: &mut App, password: &str) {
    let _ = app.update(Message::PasswordInput(password.into()));
    let _ = app.update(Message::SubmitPassword);
    unlocked(app, password);
}

fn unlocked(app: &mut App, password: &str) {
    assert!(app.waiting());
    let answer = Vault::open(&app.vault_file, password);
    let _ = app.update(Message::Unlocked(answer));
}

fn open_note(app: &App) -> &Note {
    &app.notes[app.current.expect("no open note")]
}

/// Fails if any file under `folder`, or any file name, contains one of
/// `secrets`.
fn assert_nothing_in_plain_sight(folder: &Path, secrets: &[&str]) {
    for entry in std::fs::read_dir(folder).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            assert_nothing_in_plain_sight(&path, secrets);
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        let name = path.file_name().unwrap().to_string_lossy();
        for secret in secrets {
            let readable = bytes.windows(secret.len()).any(|w| w == secret.as_bytes());
            assert!(
                !name.contains(secret) && !readable,
                "{secret:?} readable in {}",
                path.display()
            );
        }
    }
}

/// The window, as the app draws it now.
fn screen(app: &App) -> Simulator<'_, Message> {
    Simulator::with_size(app_settings(), window_settings().size, app.view())
}

fn shows(app: &App, text: &str) -> bool {
    screen(app).find(text).is_ok()
}

/// Clicks the text `label` on the screen and handles what that sends.
fn click(app: &mut App, label: &str) {
    let mut ui = screen(app);
    ui.click(label)
        .unwrap_or_else(|error| panic!("can't click {label:?}: {error}"));
    let messages: Vec<Message> = ui.into_messages().collect();
    apply(app, messages);
}

/// Clicks an icon of the toolbar above the note.
fn click_tool(app: &mut App, glyph: char) {
    let mut ui = screen(app);
    let place = ui
        .find(|candidate: Candidate<'_>| match candidate {
            Candidate::Text {
                content, bounds, ..
            } if content.chars().eq([glyph]) && bounds.x > 270.0 && bounds.y < 52.0 => {
                Some(bounds.center())
            }
            _ => None,
        })
        .unwrap_or_else(|error| panic!("no {glyph:?} in the toolbar: {error}"));
    ui.point_at(place);
    let _ = ui.simulate(iced_test::simulator::click());
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(!messages.is_empty(), "{glyph:?} is disabled");
    apply(app, messages);
}

/// Clicks a text field, types in it (and presses Enter if asked).
fn type_in(app: &mut App, field: &'static str, text: &str, then_enter: bool) {
    let mut ui = screen(app);
    ui.click(iced::widget::Id::from(field))
        .unwrap_or_else(|error| panic!("no field {field:?}: {error}"));
    let _ = ui.typewrite(text);
    if then_enter {
        let _ = ui.tap_key(keyboard::key::Named::Enter);
    }
    let messages: Vec<Message> = ui.into_messages().collect();
    apply(app, messages);
}

fn apply(app: &mut App, messages: Vec<Message>) {
    for message in messages {
        let _ = app.update(message);
    }
}

/// With `NOTES_SNAPSHOTS` set to a folder, saves a picture of the screen.
fn snapshot(app: &App, name: &str) {
    if let Some(folder) = std::env::var_os("NOTES_SNAPSHOTS") {
        let picture = screen(app).snapshot(&style::THEME).unwrap();
        // iced only writes the picture if none exists (it adds the renderer
        // to the name), so remove the old one first.
        let old = PathBuf::from(&folder).join(format!("{name}-tiny-skia.png"));
        let _ = std::fs::remove_file(old);
        picture
            .matches_image(PathBuf::from(folder).join(name))
            .unwrap();
    }
}

#[test]
fn autosave_waits_for_a_pause_then_writes() {
    let (folder, mut app) = test_app("autosave");
    snapshot(&app, "0-empty");
    click(&mut app, &t("part-markdown"));
    click(&mut app, &t("new-markdown"));
    type_text(&mut app, "# Hello");
    let path = app.notes[0].place.path().to_path_buf();
    let on_disk = || std::fs::read_to_string(&path).unwrap();

    let _ = app.update(Message::AutosaveTick);
    assert_eq!(on_disk(), "", "saved before typing paused");

    autosave(&mut app);
    assert_eq!(on_disk(), "# Hello");
    assert_eq!(app.notes[0].title.as_deref(), Some("Hello"));

    // When it can't save, the first try to close shows why; so does the next
    // one, if the app could save in between.
    let good = std::mem::replace(&mut app.notes[0].place, Place::File(path.join("no.md")));
    type_text(&mut app, "!");
    let _ = app.update(Message::CloseRequested);
    assert!(app.close_requested && matches!(app.status, Status::Error(_)));
    app.notes[0].place = good;
    autosave(&mut app);
    assert!(!app.close_requested);
    assert_eq!(on_disk(), "# Hello!");

    std::fs::remove_dir_all(&folder).unwrap();
}

/// Each part shows only its notes, and comes back to the one left open.
#[test]
fn the_two_parts_keep_their_notes_apart() {
    let (folder, mut app) = test_app("parts");
    click(&mut app, &t("new-note"));
    type_text(&mut app, "shopping");
    click(&mut app, &t("part-markdown"));
    assert!(app.current.is_none() && app.content.text().is_empty());
    assert!(!shows(&app, "shopping"));
    click(&mut app, &t("new-markdown"));
    type_text(&mut app, "# Trip");
    assert!(shows(&app, "Trip"));

    click(&mut app, &t("part-plain"));
    assert_eq!(app.content.text(), "shopping");
    assert!(!shows(&app, "Trip"));
    click(&mut app, &t("part-markdown"));
    assert_eq!(app.content.text(), "# Trip");

    // The app starts from the note changed last, in its part.
    type_text(&mut app, "\n");
    autosave(&mut app);
    let mut app = restart(&folder);
    assert_eq!(app.content.text(), "\n# Trip");
    click(&mut app, &t("part-plain"));
    assert_eq!(app.content.text(), "shopping");

    std::fs::remove_dir_all(&folder).unwrap();
}

/// In a plain note `**` is just text. Its photos show under it, and are links
/// at the end of the file.
#[test]
fn plain_notes_show_what_is_typed_and_their_photos() {
    let (folder, _) = test_app("plain");
    // One made by version 0.1.
    let old = folder.join("notes/list.txt");
    std::fs::write(&old, "milk, **bread**\n# 2").unwrap();
    let mut app = restart(&folder);
    assert_eq!(app.notes[0].label(), "milk, **bread**");
    let _ = app.update(Message::Format(Tool::Bold));
    assert!(!shows(&app, &icons::BOLD.to_string()));
    assert_eq!(app.content.text(), "milk, **bread**\n# 2", "formatted");

    // Upright, so it's higher than the window when it shows big.
    let photo = ::image::open("tests/fixtures/ocr-photo.jpg").unwrap();
    photo.rotate90().save(folder.join("view.jpg")).unwrap();
    insert_photo(&mut app, &folder.join("view.jpg"));
    insert_photo(&mut app, &folder.join("view.jpg"));
    assert_eq!(app.content.text(), "milk, **bread**\n# 2");
    autosave(&mut app);
    let path = folder.join("notes/list.note.md");
    assert!(!old.exists(), "a .txt with photos");
    assert_eq!(
        storage::read(&path).unwrap(),
        "milk, **bread**\n# 2\n\n![](photos/view.jpg)\n![](photos/view-2.jpg)\n"
    );
    load_photos(&mut app);
    snapshot(&app, "1-plain-note");

    // Text read from a photo goes above the photos, also in a closed note.
    let note = app.notes[0].place.clone();
    let _ = app.update(Message::NewNote);
    let text = Ok("Totale 12,50".to_owned());
    let _ = app.update(Message::PhotoRead { note, text });
    app = restart(&folder);
    assert_eq!(app.content.text(), "milk, **bread**\n# 2\n\nTotale 12,50\n");
    assert_eq!(app.attached, ["photos/view.jpg", "photos/view-2.jpg"]);

    // The first photo, big, and out of the note.
    load_photos(&mut app);
    let mut ui = screen(&app);
    ui.point_at(iced::Point::new(340.0, 580.0));
    let _ = ui.simulate(iced_test::simulator::click());
    let messages: Vec<Message> = ui.into_messages().collect();
    apply(&mut app, messages);
    assert!(matches!(&app.modal, Modal::Photo(link) if link == "photos/view.jpg"));
    snapshot(&app, "1b-photo");
    let card = screen(&app).find(t("close")).unwrap().bounds();
    assert!(card.y > 20.0 && card.y < 100.0, "the photo doesn't fit: {card:?}");
    click(&mut app, &t("remove-photo"));
    assert_eq!(app.attached, ["photos/view-2.jpg"]);
    assert!(storage::read(&path).unwrap().ends_with("\n\n![](photos/view-2.jpg)\n"));
    assert!(!folder.join("notes/photos/view.jpg").exists());
    assert!(folder.join("notes/photos/view-2.jpg").exists());

    std::fs::remove_dir_all(&folder).unwrap();
}

/// A copy in another folder, in the format chosen on the screen: text only
/// without photos, and with a warning if the note is locked.
#[test]
fn notes_are_exported() {
    let (folder, mut app) = test_app("export");
    let copies = folder.join("copies");
    let export = |app: &mut App, extension| {
        let note = app.current_place().unwrap();
        let path = copies.join("copy").with_extension(extension);
        let message = Message::ExportTo {
            note,
            extension,
            path: Some(path.clone()),
        };
        let _ = app.update(message);
        assert!(app.notice.as_ref().unwrap().contains("copy"));
        storage::read(&path).unwrap()
    };
    new_note(&mut app, Kind::Plain);
    type_text(&mut app, "**milk**\nbread");
    click(&mut app, &t("export"));
    assert!(matches!(app.modal, Modal::Export));
    assert!(!shows(&app, &t("export-locked")));
    click(&mut app, &t("export-txt"));
    assert!(matches!(app.modal, Modal::None));
    assert_eq!(export(&mut app, "txt"), "**milk**\nbread");
    assert_eq!(export(&mut app, "md"), "\\*\\*milk\\*\\*  \nbread  \n");

    let source = folder.join("card.jpg");
    std::fs::write(&source, b"PHOTO-BYTES-7730").unwrap();
    insert_photo(&mut app, &source);
    let _ = app.update(Message::ToggleLock);
    choose_password(&mut app, "password 123");
    click(&mut app, &t("export"));
    assert!(shows(&app, &t("export-locked")) && shows(&app, &t("export-photos")));
    snapshot(&app, "12-export");
    let mut ui = screen(&app);
    ui.click(t("export-txt").as_str()).unwrap();
    assert_eq!(ui.into_messages().count(), 0, "photos in a .txt");
    let _ = app.update(Message::CancelModal);
    assert_eq!(
        export(&mut app, "md"),
        "\\*\\*milk\\*\\*  \nbread  \n\n\n![](photos/card.jpg)\n"
    );
    let photo = std::fs::read(copies.join("photos/card.jpg")).unwrap();
    assert_eq!(photo, b"PHOTO-BYTES-7730");
    // The name of the copy is that of the note.
    let _ = app.update(Message::LockSession);
    assert!(app.notice.is_none());

    new_note(&mut app, Kind::Markdown);
    type_text(&mut app, "# Trip\n**day**");
    let _ = app.update(Message::Export);
    assert_eq!(export(&mut app, "md"), "# Trip\n**day**");

    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn photos_and_their_text_go_where_the_cursor_is() {
    let (folder, mut app) = test_app("photo");
    new_note(&mut app, Kind::Markdown);
    type_text(&mut app, "# Receipts\nbefore");
    let source = folder.join("My Photo (1).JPG");
    std::fs::write(&source, b"not really a photo").unwrap();

    insert_photo(&mut app, &source);
    assert!(folder.join("notes/photos/My-Photo--1-.jpg").exists());
    assert_eq!(
        app.content.text(),
        "# Receipts\nbefore\n![](photos/My-Photo--1-.jpg)\n"
    );

    // The text comes while the preview shows: back to the text, to see it.
    let _ = app.update(Message::ShowPreview(true));
    let note = app.notes[0].place.clone();
    let text = Ok("Totale 12,50".to_owned());
    let _ = app.update(Message::PhotoRead { note, text });
    assert!(app.preview.is_none());
    assert_eq!(
        app.content.text(),
        "# Receipts\nbefore\n![](photos/My-Photo--1-.jpg)\nTotale 12,50\n"
    );
    assert_eq!(app.notes[0].title.as_deref(), Some("Receipts"));

    std::fs::remove_dir_all(&folder).unwrap();
}

/// The formatting buttons and the preview, clicked on the real screen.
#[test]
fn formatting_buttons_and_preview_when_clicked() {
    let (folder, mut app) = test_app("preview");
    new_note(&mut app, Kind::Markdown);
    type_text(&mut app, "# Trip\nA wonderful day");
    let _ = app.update(Message::Edit(Action::SelectWord));
    click_tool(&mut app, icons::BOLD);
    assert_eq!(app.content.text(), "# Trip\nA wonderful **day**");

    std::fs::copy("tests/fixtures/ocr-photo.jpg", folder.join("view.jpg")).unwrap();
    let _ = app.update(Message::Edit(Action::Move(Motion::DocumentEnd)));
    insert_photo(&mut app, &folder.join("view.jpg"));
    type_text(&mut app, "- [ ] send the *photos*");
    snapshot(&app, "2-note");
    // In the smallest window the toolbar still fits, on one line.
    let size = window_settings().min_size.unwrap();
    let mut ui = Simulator::<Message>::with_size(app_settings(), size, app.view());
    let last = ui.find(t("preview")).unwrap().bounds();
    assert!(last.x + last.width < size.width && last.height < 20.0, "{last:?}");
    drop(ui);

    click(&mut app, &t("preview"));
    assert!(!app.preview.as_ref().expect("no preview").is_empty());
    load_photos(&mut app);
    snapshot(&app, "3-preview");

    // The line right above the photo is on the page too: without it, the
    // picture changes.
    let saved = folder.join("preview");
    let same = |app: &App| {
        let picture = screen(app).snapshot(&style::THEME).unwrap();
        picture.matches_hash(&saved).unwrap()
    };
    assert!(same(&app), "the first picture is only saved");
    let without = app.content.text().replace("A wonderful **day**\n", "");
    app.preview = Some(markdown::parse(&without).collect());
    assert!(!same(&app), "the line above the photo doesn't show");

    click(&mut app, &t("edit"));
    assert!(app.preview.is_none());
    std::fs::remove_dir_all(&folder).unwrap();
}

/// Clicks and types through the real lock screens.
#[test]
fn lock_screens_work_when_clicked() {
    let (folder, mut app) = test_app("lock");
    new_note(&mut app, Kind::Markdown);
    type_text(&mut app, "# Diary\nsecret 4821");
    let source = std::env::temp_dir().join(format!("card-{}.jpg", std::process::id()));
    std::fs::write(&source, b"PHOTO-BYTES-7730").unwrap();
    insert_photo(&mut app, &source);
    std::fs::remove_file(&source).unwrap();

    click_tool(&mut app, icons::LOCK);
    assert!(matches!(app.modal, Modal::NewPassword { .. }));
    type_in(&mut app, PASSWORD_FIELD, "password 123", false);
    type_in(&mut app, REPEAT_FIELD, "password 123", false);
    snapshot(&app, "4-new-password");
    click(&mut app, &t("save-password"));
    password_ready(&mut app, "password 123");
    assert!(open_note(&app).locked());
    assert_eq!(app.notes.len(), 1, "the plain note is still listed");
    snapshot(&app, "5-note-locked");
    assert_nothing_in_plain_sight(&folder, &["4821", "PHOTO-BYTES-7730"]);

    click(&mut app, &t("lock-now"));
    assert!(app.vault.is_none() && app.current.is_none() && app.notes.is_empty());
    assert_eq!(app.content.text(), "", "the text is still on the screen");
    click(&mut app, &t("unlock-notes"));
    assert!(matches!(app.modal, Modal::Password { .. }));
    type_in(&mut app, PASSWORD_FIELD, "wrong password", true);
    unlocked(&mut app, "wrong password");
    assert!(app.vault.is_none());
    snapshot(&app, "6-wrong-password");
    type_in(&mut app, PASSWORD_FIELD, "password 123", true);
    unlocked(&mut app, "password 123");
    click(&mut app, "Diary");
    assert!(app.content.text().contains("secret 4821"));

    // Removing the lock gives back the plain note and photo.
    click_tool(&mut app, icons::LOCK_OPEN);
    assert!(!open_note(&app).locked());
    let path = folder.join("notes/Diary.md");
    assert_eq!(open_note(&app).place, Place::File(path.clone()));
    let plain = storage::read(&path).unwrap();
    assert!(plain.contains("secret 4821"));
    let photo = app.folder.join(&storage::photo_links(&plain)[0]);
    assert_eq!(std::fs::read(photo).unwrap(), b"PHOTO-BYTES-7730");
    assert!(app.vault.as_ref().unwrap().note_names().is_empty());

    std::fs::remove_dir_all(&folder).unwrap();
}

/// The whole story: first password, locking a note with a photo, autosave,
/// unlocking after a restart, and a new password. Before the password nothing
/// says what the locked notes are, or how many.
#[test]
fn locked_notes_leave_nothing_in_plain_sight() {
    let (folder, mut app) = test_app("hidden");
    let secrets = [
        "Bank PINs",
        "4821",
        "9944",
        "PHOTO-BYTES-7730",
        "OCR-WORDS-5512",
        "pins-photo",
    ];
    new_note(&mut app, Kind::Plain);
    type_text(&mut app, "Bank PINs\nsecret 4821");

    // First lock: no password yet, so the app asks for one.
    let _ = app.update(Message::ToggleLock);
    let _ = app.update(Message::PasswordInput("password 12".into()));
    let _ = app.update(Message::SecondPasswordInput("password 12".into()));
    let _ = app.update(Message::SubmitNewPassword);
    assert!(!app.waiting(), "a short password was accepted");
    choose_password(&mut app, "password 123");
    assert!(open_note(&app).locked());

    // Writing in it, with a photo and its text: only encrypted bytes on disk.
    let source = std::env::temp_dir().join(format!("pins-photo-{}.jpg", std::process::id()));
    std::fs::write(&source, b"PHOTO-BYTES-7730").unwrap();
    insert_photo(&mut app, &source);
    std::fs::remove_file(&source).unwrap();
    let note = open_note(&app).place.clone();
    let text = Ok("OCR-WORDS-5512".to_owned());
    let _ = app.update(Message::PhotoRead { note, text });
    type_text(&mut app, "\nmore 9944");
    autosave(&mut app);
    assert_nothing_in_plain_sight(&folder, &secrets);

    // After a restart one button opens them all; each is in its part.
    let mut app = restart(&folder);
    assert!(app.notes.is_empty());
    click(&mut app, &t("unlock-notes"));
    unlock(&mut app, "password 123");
    click(&mut app, &t("part-markdown"));
    assert!(!shows(&app, "Bank PINs"));
    click(&mut app, &t("part-plain"));
    click(&mut app, "Bank PINs");
    let text = app.content.text();
    assert!(text.contains("OCR-WORDS-5512") && text.contains("more 9944"));
    let photo = app.attached[0].clone();
    let vault = app.vault.as_ref().unwrap();
    assert_eq!(vault.get(&photo).unwrap(), b"PHOTO-BYTES-7730");

    // An answer that comes after "Cancel" changes nothing.
    let _ = app.update(Message::ChangePassword);
    let _ = app.update(Message::CancelModal);
    let late = Vault::create(&app.vault_file, "typed by mistake");
    let _ = app.update(Message::PasswordReady(late));
    assert!(Vault::open(&app.vault_file, "password 123").is_ok());

    // A photo taken out of a locked note leaves the vault too.
    let _ = app.update(Message::ShowPhoto(photo.clone()));
    let _ = app.update(Message::RemovePhoto);
    let on_disk = Vault::open(&app.vault_file, "password 123").unwrap();
    assert!(on_disk.get(&photo).is_none());

    let _ = app.update(Message::ChangePassword);
    choose_password(&mut app, "new password 456");
    assert!(matches!(app.modal, Modal::None));
    assert!(Vault::open(&app.vault_file, "password 123").is_err());
    assert!(Vault::open(&app.vault_file, "new password 456").is_ok());
    assert_nothing_in_plain_sight(&folder, &secrets);

    std::fs::remove_dir_all(&folder).unwrap();
}

/// Whatever goes wrong while locking, the note is never lost, and the app
/// says so when a plain copy is left.
#[test]
fn failed_locks_lose_nothing() {
    let (folder, mut app) = test_app("fail");
    new_note(&mut app, Kind::Markdown);
    type_text(&mut app, "# Diary\nsecret 4821");

    // The vault can't be written: its folder is a file.
    std::fs::write(folder.join("file"), "").unwrap();
    app.vault_file = folder.join("file/locked-notes.vault");
    let _ = app.update(Message::ToggleLock);
    choose_password(&mut app, "password 123");
    assert!(matches!(app.status, Status::Error(_)));
    assert!(!open_note(&app).locked() && !app.has_vault);
    let plain = open_note(&app).place.path().to_path_buf();
    assert!(storage::read(&plain).unwrap().contains("secret 4821"));

    // The plain copy can't be deleted: another program keeps it open.
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        let _ = app.update(Message::LockSession);
        app.vault_file = folder.join("locked-notes.vault");
        let _ = app.update(Message::ToggleLock);
        let other_program = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&plain)
            .unwrap();
        choose_password(&mut app, "password 123");
        assert!(open_note(&app).locked());
        let Status::Error(error) = &app.status else {
            panic!("the app didn't say that a plain copy is left");
        };
        assert!(error.contains("Diary") || error.contains(&t("untitled")));
        snapshot(&app, "7-plain-copy-left");
        drop(other_program);
    }

    std::fs::remove_dir_all(&folder).unwrap();
}

/// Notes locked with version 0.1 join the locked ones, with their photos.
#[test]
fn notes_locked_by_0_1_are_imported() {
    let (folder, _) = test_app("import");
    legacy::copy_fixture(&folder.join("notes"));
    let mut app = restart(&folder);
    click(&mut app, &t("import-old"));
    choose_password(&mut app, "new password 456");
    assert!(matches!(app.modal, Modal::Password { import: true, .. }));
    snapshot(&app, "8-import");
    for (secret, imported) in [("wrong", false), ("password 123", true)] {
        let _ = app.update(Message::PasswordInput(secret.into()));
        let _ = app.update(Message::SubmitPassword);
        assert!(app.waiting());
        let answer = legacy::read(&app.folder, secret);
        let _ = app.update(Message::OldNotesRead(answer));
        assert_eq!(matches!(app.modal, Modal::None), imported);
    }
    let labels: Vec<_> = app.notes.iter().map(Note::label).collect();
    assert_eq!(labels, ["Bank PINs", "Diary", "Trip"]);
    snapshot(&app, "9-imported");
    assert!(legacy::list(&app.folder).is_empty());

    let mut app = restart(&folder);
    assert!(!app.old_notes && app.notes.is_empty());
    click(&mut app, &t("unlock-notes"));
    unlock(&mut app, "new password 456");
    assert!(shows(&app, "Bank PINs"), "the .txt isn't a plain note");
    click(&mut app, &t("part-markdown"));
    click(&mut app, "Trip");
    let photo = &storage::photo_links(&app.content.text())[0];
    let vault = app.vault.as_ref().unwrap();
    assert_eq!(vault.get(photo).unwrap(), b"PHOTO-BYTES-7730");

    std::fs::remove_dir_all(&folder).unwrap();
}

/// Who forgot the password deletes all locked notes, those of version 0.1
/// too, and starts again with a new one.
#[test]
fn a_forgotten_password_costs_the_locked_notes_only() {
    let (folder, _) = test_app("forgotten");
    legacy::copy_fixture(&folder.join("notes"));
    let mut app = restart(&folder);
    for text in ["secret 4821", "shopping"] {
        new_note(&mut app, Kind::Plain);
        type_text(&mut app, text);
        if text != "shopping" {
            let _ = app.update(Message::ToggleLock);
            choose_password(&mut app, "password 123");
        }
    }
    autosave(&mut app);
    std::fs::write(folder.join(".locked-notes.vault.tmp"), "half a save").unwrap();

    let _ = app.update(Message::AskDeleteLocked);
    snapshot(&app, "11-delete-locked");
    let not_yet = t("delete-word").chars().skip(1).collect::<String>();
    type_in(&mut app, CONFIRM_FIELD, &not_yet, false);
    let _ = app.update(Message::DeleteLocked);
    let mut ui = screen(&app);
    ui.click(t("delete-locked").as_str()).unwrap();
    assert_eq!(ui.into_messages().count(), 0, "the word isn't complete");
    assert!(app.vault_file.exists() && !legacy::list(&app.folder).is_empty());

    let _ = app.update(Message::ConfirmInput(t("delete-word").to_lowercase()));
    click(&mut app, &t("delete-locked"));
    assert!(matches!(app.modal, Modal::None));
    assert!(app.vault.is_none() && !app.has_vault && !app.old_notes);
    let left: Vec<_> = std::fs::read_dir(&folder)
        .unwrap()
        .flatten()
        .map(|file| file.file_name())
        .collect();
    assert_eq!(left, ["notes"]);
    assert_eq!(app.notes.len(), 1);
    assert_eq!(app.content.text(), "shopping");

    // With nothing left to delete the screen says so.
    let _ = app.update(Message::AskDeleteLocked);
    assert!(shows(&app, &t("nothing-locked")));
    let _ = app.update(Message::CancelModal);
    let _ = app.update(Message::ToggleLock);
    choose_password(&mut app, "new password 456");
    assert!(open_note(&app).locked());

    std::fs::remove_dir_all(&folder).unwrap();
}

/// The admin part of the settings: only after the secret keys, and never in
/// an installed app.
#[test]
fn secret_keys_open_the_admin_part() {
    use keyboard::key::Named::{ArrowDown, ArrowLeft, ArrowRight, ArrowUp};
    let (folder, mut app) = test_app("admin");
    let arrows = [
        ArrowUp, ArrowUp, ArrowDown, ArrowDown, ArrowLeft, ArrowRight, ArrowLeft, ArrowRight,
    ];
    let letters = ["B", "a"].map(|letter| keyboard::Key::Character(letter.into()));
    for installed in [true, false] {
        app.installed = installed;
        let _ = app.update(Message::ShowSettings);
        for key in arrows.map(keyboard::Key::Named).into_iter().chain(letters.clone()) {
            assert!(!shows(&app, &t("delete-locked")));
            let _ = app.update(Message::KeyPressed(key));
        }
        assert_eq!(shows(&app, &t("delete-locked")), !installed);
    }
    snapshot(&app, "10b-admin");
    click(&mut app, &t("delete-locked"));
    assert!(matches!(app.modal, Modal::DeleteLocked { .. }));
    std::fs::remove_dir_all(&folder).unwrap();
}

/// The settings open over the note, which can't be clicked meanwhile.
#[test]
fn settings_cover_the_note() {
    let (folder, mut app) = test_app("settings");
    new_note(&mut app, Kind::Plain);
    click(&mut app, &icons::SETTINGS.to_string());
    assert!(matches!(app.modal, Modal::Settings { .. }));
    snapshot(&app, "10-settings");
    let mut ui = screen(&app);
    if cfg!(not(feature = "ocr")) {
        assert!(ui.find(t("ocr-not-included")).is_ok(), "no notice");
    }
    ui.click(t("new-note").as_str()).unwrap();
    let editor = iced::Point::new(600.0, 100.0);
    ui.point_at(editor);
    let _ = ui.simulate(iced_test::simulator::click());
    let _ = ui.typewrite("typed blindly");
    assert_eq!(ui.into_messages().count(), 0);

    click(&mut app, &t("close"));
    assert!(matches!(app.modal, Modal::None));
    std::fs::remove_dir_all(&folder).unwrap();
}
