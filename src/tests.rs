//! Tests of the whole app: they drive `App` with the messages the window
//! sends, and click through the real screens with iced's headless simulator.
//! The slow background steps (scrypt, decoding photos) are run directly, as
//! the tasks would.

use super::*;
use iced::widget::text_editor::Motion;

fn test_folder(name: &str) -> PathBuf {
    let folder =
        std::env::temp_dir().join(format!("openscribble-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    folder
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

/// Picks a photo with "Add photo" and chooses to put it in the note.
fn insert_photo(app: &mut App, source: &Path) {
    let _ = app.update(Message::PhotoPicked(Some(source.to_path_buf())));
    if cfg!(feature = "ocr") {
        assert!(matches!(app.modal, Modal::PhotoChoice(_)));
        let _ = app.update(Message::InsertPhoto);
    }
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
            assert!(
                !name.contains(secret),
                "{secret:?} in the name {}",
                path.display()
            );
            assert!(
                !bytes.windows(secret.len()).any(|w| w == secret.as_bytes()),
                "{secret:?} readable in {}",
                path.display()
            );
        }
    }
}

/// Clicks the text `label` on the screen and handles what that sends.
fn click(app: &mut App, label: &str) {
    let messages: Vec<Message> = {
        let mut ui = iced_test::simulator(app.view());
        ui.click(label)
            .unwrap_or_else(|error| panic!("can't click {label:?}: {error}"));
        ui.into_messages().collect()
    };
    apply(app, messages);
}

/// Clicks a text field, types in it (and presses Enter if asked).
fn type_in(app: &mut App, field: &'static str, text: &str, then_enter: bool) {
    let messages: Vec<Message> = {
        let mut ui = iced_test::simulator(app.view());
        ui.click(iced::widget::Id::from(field))
            .unwrap_or_else(|error| panic!("no field {field:?}: {error}"));
        let _ = ui.typewrite(text);
        if then_enter {
            let _ = ui.tap_key(iced::keyboard::key::Named::Enter);
        }
        ui.into_messages().collect()
    };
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
        let mut ui = iced_test::simulator(app.view());
        let picture = ui.snapshot(&THEME).unwrap();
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
    i18n::init();
    let folder = test_folder("autosave");
    let mut app = App::with_folder(folder.clone());
    let _ = app.update(Message::NewNote(Kind::Markdown));
    type_text(&mut app, "# Hello");
    let path = app.notes[0].path.clone();
    let on_disk = || std::fs::read_to_string(&path).unwrap();

    let _ = app.update(Message::AutosaveTick);
    assert_eq!(on_disk(), "", "saved before typing paused");

    std::thread::sleep(AUTOSAVE_DELAY);
    let _ = app.update(Message::AutosaveTick);
    assert_eq!(on_disk(), "# Hello");
    assert_eq!(app.notes[0].title.as_deref(), Some("Hello"));

    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn plain_text_notes_are_txt_files() {
    i18n::init();
    let folder = test_folder("txt");
    let mut app = App::with_folder(folder.clone());
    let _ = app.update(Message::NewNote(Kind::Text));
    type_text(&mut app, "milk, *bread*");
    let _ = app.update(Message::Format(Tool::Bold));
    assert_eq!(app.content.text(), "milk, *bread*", "no formatting in .txt");

    std::thread::sleep(AUTOSAVE_DELAY);
    let _ = app.update(Message::AutosaveTick);
    let path = &app.notes[0].path;
    assert_eq!(path.extension().unwrap(), "txt");
    assert_eq!(std::fs::read_to_string(path).unwrap(), "milk, *bread*");
    assert_eq!(app.notes[0].label(), "milk, *bread*");

    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn photos_and_their_text_go_where_the_cursor_is() {
    i18n::init();
    let folder = test_folder("photo");
    let mut app = App::with_folder(folder.clone());
    let _ = app.update(Message::NewNote(Kind::Markdown));
    type_text(&mut app, "# Receipts\nbefore");
    let source = folder.join("My Photo (1).JPG");
    std::fs::write(&source, b"not really a photo").unwrap();

    insert_photo(&mut app, &source);
    assert!(folder.join("photos").join("My-Photo--1-.jpg").exists());
    assert_eq!(
        app.content.text(),
        "# Receipts\nbefore\n![](photos/My-Photo--1-.jpg)\n"
    );

    let note = app.notes[0].path.clone();
    let text = Ok("Totale 12,50".to_owned());
    let _ = app.update(Message::PhotoRead { note, text });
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
    i18n::init();
    let folder = test_folder("visual");
    let mut app = App::with_folder(folder.clone());
    let _ = app.update(Message::NewNote(Kind::Markdown));
    type_text(&mut app, "# Trip\nA wonderful day");
    let _ = app.update(Message::Edit(Action::SelectWord));
    click(&mut app, "B");
    assert_eq!(app.content.text(), "# Trip\nA wonderful **day**");

    std::fs::copy("tests/fixtures/ocr-photo.jpg", folder.join("view.jpg")).unwrap();
    let _ = app.update(Message::Edit(Action::Move(Motion::DocumentEnd)));
    insert_photo(&mut app, &folder.join("view.jpg"));
    type_text(&mut app, "- [ ] send the *photos*");
    snapshot(&app, "7-text-view");

    click(&mut app, &t("preview"));
    assert!(
        app.visual
            .as_ref()
            .is_some_and(|visual| !visual.items.is_empty())
    );
    let links = storage::photo_links(&app.content.text());
    let loaded = photos::load_for_display(&folder, &links, None);
    assert_eq!(loaded.len(), 1, "the photo didn't load");
    let _ = app.update(Message::PhotosShown(loaded));
    snapshot(&app, "8-preview");

    click(&mut app, &t("edit"));
    assert!(app.visual.is_none());
    std::fs::remove_dir_all(&folder).unwrap();
}

/// By default a locked note keeps a readable name; only the content is
/// encrypted.
#[test]
fn locked_names_stay_readable_by_default() {
    i18n::init();
    let folder = test_folder("names");
    let mut app = App::with_folder(folder.clone());
    let _ = app.update(Message::NewNote(Kind::Markdown));
    type_text(&mut app, "# Diary\nsecret 4821");
    let photo = format!("card-{}", std::process::id());
    let source = std::env::temp_dir().join(format!("{photo}.jpg"));
    std::fs::write(&source, b"PHOTO-BYTES-7730").unwrap();
    insert_photo(&mut app, &source);
    std::fs::remove_file(&source).unwrap();
    let (key, _) = crypto::create_key(&folder, "password 123").unwrap();
    app.key = Some(key);
    app.has_key = true;

    let _ = app.update(Message::ToggleLock);
    assert_eq!(app.notes[0].path.file_name().unwrap(), "Diary.md.age");
    assert!(
        folder
            .join("photos")
            .join(format!("{photo}.jpg.age"))
            .exists()
    );
    assert_nothing_in_plain_sight(&folder, &["4821", "PHOTO-BYTES-7730"]);

    let _ = app.update(Message::LockSession);
    assert_eq!(
        app.notes[0].label(),
        "🔒 Diary",
        "the name shows while locked"
    );

    let _ = app.update(Message::Select(0));
    let _ = app.update(Message::Unlocked(crypto::unlock(&folder, "password 123")));
    let _ = app.update(Message::ToggleLock);
    assert_eq!(app.notes[0].path.file_name().unwrap(), "Diary.md");
    assert!(folder.join("photos").join(format!("{photo}.jpg")).exists());

    std::fs::remove_dir_all(&folder).unwrap();
}

/// The whole lock story with hidden names: first password, recovery code,
/// locking a note with a photo, autosave, locking the session, unlocking,
/// forgetting the password, and removing the lock again.
#[test]
fn hidden_names_leave_nothing_in_plain_sight() {
    i18n::init();
    let folder = test_folder("lock");
    let secrets = [
        "Bank PINs",
        "4821",
        "9944",
        "PHOTO-BYTES-7730",
        "OCR-WORDS-5512",
    ];
    let mut app = App::with_folder(folder.clone());
    app.settings.hide_locked_names = true;
    let _ = app.update(Message::NewNote(Kind::Markdown));
    type_text(&mut app, "# Bank PINs\nsecret 4821");
    let source = std::env::temp_dir().join(format!("pins-{}.jpg", std::process::id()));
    std::fs::write(&source, b"PHOTO-BYTES-7730").unwrap();
    insert_photo(&mut app, &source);
    let note = app.notes[0].path.clone();
    let text = Ok("OCR-WORDS-5512".to_owned());
    let _ = app.update(Message::PhotoRead { note, text });
    std::fs::remove_file(&source).unwrap();

    // First lock: no password yet, so the app asks for one.
    let _ = app.update(Message::ToggleLock);
    assert!(matches!(app.modal, Modal::NewPassword { .. }));
    let _ = app.update(Message::FirstPasswordInput("short".into()));
    let _ = app.update(Message::SecondPasswordInput("short".into()));
    let _ = app.update(Message::SubmitNewPassword);
    assert!(matches!(
        &app.modal,
        Modal::NewPassword { error: Some(_), .. }
    ));
    let (key, code) = crypto::create_key(&folder, "password 123").unwrap();
    let _ = app.update(Message::KeyCreated(Ok((key, code.clone()))));
    assert!(matches!(app.modal, Modal::RecoveryCode(_)));
    let _ = app.update(Message::RecoveryNoted);
    assert!(
        app.notes[0].locked(),
        "the note wasn't locked after the setup"
    );
    assert_nothing_in_plain_sight(&folder, &secrets);

    // Typing in it: autosave writes only encrypted bytes.
    type_text(&mut app, "\nmore 9944");
    std::thread::sleep(AUTOSAVE_DELAY);
    let _ = app.update(Message::AutosaveTick);
    assert!(!app.dirty);
    assert_nothing_in_plain_sight(&folder, &secrets);

    // Locking the session closes the note and hides its title.
    let _ = app.update(Message::LockSession);
    assert!(app.current.is_none() && app.key.is_none());
    assert_eq!(app.notes[0].label(), format!("🔒 {}", t("locked-note")));

    // Clicking it asks for the password, then opens it.
    let _ = app.update(Message::Select(0));
    assert!(matches!(app.modal, Modal::Unlock { .. }));
    let _ = app.update(Message::Unlocked(crypto::unlock(&folder, "wrong password")));
    assert!(matches!(&app.modal, Modal::Unlock { error: Some(_), .. }));
    let _ = app.update(Message::Unlocked(crypto::unlock(&folder, "password 123")));
    assert_eq!(app.current, Some(0));
    assert_eq!(app.notes[0].title.as_deref(), Some("Bank PINs"));
    assert!(app.content.text().contains("more 9944"));

    // Password forgotten: the recovery code opens it and asks for a new one.
    let _ = app.update(Message::LockSession);
    let _ = app.update(Message::Select(0));
    let _ = app.update(Message::Unlocked(crypto::unlock(&folder, &code)));
    assert!(matches!(
        app.modal,
        Modal::NewPassword {
            reason: NewPassword::AfterRecovery,
            ..
        }
    ));
    let key = app.key.clone().unwrap();
    let saved = crypto::set_password(&folder, &key, "new password 456");
    let _ = app.update(Message::PasswordSaved(saved));
    assert!(matches!(app.modal, Modal::None));
    assert!(crypto::unlock(&folder, "new password 456").is_ok());

    // Removing the lock gives back the plain note and photo.
    let _ = app.update(Message::ToggleLock);
    assert!(!app.notes[0].locked());
    assert_eq!(app.notes[0].path.file_name().unwrap(), "Bank PINs.md");
    let plain = std::fs::read_to_string(&app.notes[0].path).unwrap();
    assert!(plain.contains("secret 4821") && plain.contains("more 9944"));
    assert!(plain.contains("OCR-WORDS-5512"));
    let photo = folder.join(&storage::photo_links(&plain)[0]);
    assert_eq!(std::fs::read(photo).unwrap(), b"PHOTO-BYTES-7730");

    std::fs::remove_dir_all(&folder).unwrap();
}

/// The version without OCR says so in the settings.
#[cfg(not(feature = "ocr"))]
#[test]
fn settings_say_when_ocr_is_not_included() {
    i18n::init();
    let folder = test_folder("noocr");
    let mut app = App::with_folder(folder.clone());
    click(&mut app, &t("settings"));
    snapshot(&app, "10-settings-noocr");
    let mut ui = iced_test::simulator(app.view());
    assert!(ui.find(t("ocr-not-included")).is_ok(), "no notice");
    std::fs::remove_dir_all(&folder).unwrap();
}

/// Clicks and types through the real lock screens with iced's headless
/// simulator.
#[test]
fn lock_screens_work_when_clicked() {
    i18n::init();
    let folder = test_folder("ui");
    let mut app = App::with_folder(folder.clone());
    let _ = app.update(Message::NewNote(Kind::Markdown));
    type_text(&mut app, "# Diary\nDear diary");
    snapshot(&app, "1-note");

    click(&mut app, &t("lock-note"));
    assert!(matches!(app.modal, Modal::NewPassword { .. }));
    type_in(&mut app, PASSWORD_FIELD, "password 123", false);
    type_in(&mut app, REPEAT_FIELD, "password 123", false);
    snapshot(&app, "2-new-password");
    click(&mut app, &t("save-password"));
    let Modal::NewPassword { first, busy, .. } = &app.modal else {
        panic!("the password screen closed too early");
    };
    assert!(*busy && first == "password 123");
    let created = crypto::create_key(&folder, first);
    let _ = app.update(Message::KeyCreated(created));
    snapshot(&app, "3-recovery-code");

    click(&mut app, &t("recovery-done"));
    assert!(app.notes[0].locked());
    snapshot(&app, "4-note-locked");

    click(&mut app, &t("lock-now"));
    assert!(app.key.is_none() && app.current.is_none());
    click(&mut app, "🔒 Diary");
    assert!(matches!(app.modal, Modal::Unlock { .. }));
    type_in(&mut app, PASSWORD_FIELD, "password 123", true);
    snapshot(&app, "5-unlock");
    let Modal::Unlock { input, busy, .. } = &app.modal else {
        panic!("the unlock screen closed too early");
    };
    assert!(*busy && input == "password 123");
    let unlocked = crypto::unlock(&folder, input);
    let _ = app.update(Message::Unlocked(unlocked));
    assert!(app.content.text().contains("Dear diary"));
    snapshot(&app, "6-unlocked");

    click(&mut app, &t("settings"));
    assert!(matches!(app.modal, Modal::Settings));
    snapshot(&app, "9-settings");

    std::fs::remove_dir_all(&folder).unwrap();
}
