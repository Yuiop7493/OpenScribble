//! Tests of the whole app: they drive `App` with the messages the window
//! sends, and click through the real screens with iced's headless simulator.
//! The slow background steps (making keys, decoding photos) are run directly,
//! as the tasks would.

use super::*;
use iced::mouse;
use iced::widget::text_editor::Motion;
use iced_test::Simulator;
use iced_test::selector::Candidate;

/// An app on an empty notes folder, with its vault next to it. Returns the
/// folder with both.
fn test_app(name: &str) -> (PathBuf, App) {
    i18n::init(None);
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
    let _ = app.update(Message::Autosave);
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

/// The text of a photo arrives for `note`.
fn photo_read(app: &mut App, note: Place, text: &str) {
    app.reading_photo = Some(note);
    let _ = app.update(Message::PhotoRead(Ok(text.to_owned())));
}

/// Locks the open note, or removes its lock.
fn toggle_lock(app: &mut App) {
    let note = app.current_place().unwrap();
    let _ = app.update(Message::ToggleLock(note));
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
    Simulator::with_size(app_settings(), window_settings(None).size, app.view())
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

/// Opens the menu of a note with the right button of the mouse on its title.
fn open_menu(app: &mut App, title: &str) {
    let mut ui = screen(app);
    let place = ui.find(title).unwrap().bounds().center();
    ui.point_at(place);
    let _ = ui.simulate([iced::Event::Mouse(mouse::Event::ButtonPressed(
        mouse::Button::Right,
    ))]);
    let messages: Vec<Message> = ui.into_messages().collect();
    menu_found(app, messages);
}

/// Handles what opens a menu, and finds the note's row as the app does then.
fn menu_found(app: &mut App, messages: Vec<Message>) {
    let [Message::ShowNoteMenu(index)] = messages[..] else {
        panic!("{messages:?}");
    };
    apply(app, messages);
    let row = screen(app).find(row_id(index)).unwrap().visible_bounds();
    let note = app.notes[index].place.clone();
    let _ = app.update(Message::NoteMenu(note, row.unwrap()));
}

/// Clicks a point of the window.
fn click_at(app: &mut App, x: f32, y: f32) {
    let mut ui = screen(app);
    ui.point_at(iced::Point::new(x, y));
    let _ = ui.simulate(iced_test::simulator::click());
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
    snapshot_of(&mut screen(app), name);
}

fn snapshot_of(ui: &mut Simulator<'_, Message>, name: &str) {
    if let Some(folder) = std::env::var_os("NOTES_SNAPSHOTS") {
        save_picture(ui, &PathBuf::from(folder).join(name));
    }
}

/// Saves a picture of the screen. Returns its file: iced adds the renderer to
/// the name.
fn save_picture(ui: &mut Simulator<'_, Message>, path: &Path) -> PathBuf {
    let file = PathBuf::from(format!("{}-tiny-skia.png", path.display()));
    // iced only writes the picture if none exists.
    let _ = std::fs::remove_file(&file);
    let picture = ui.snapshot(&style::theme(false)).unwrap();
    assert!(picture.matches_image(path).unwrap());
    file
}

#[test]
fn changes_are_saved_in_time() {
    let (folder, mut app) = test_app("autosave");
    snapshot(&app, "0-empty");
    click(&mut app, &t("part-markdown"));
    click(&mut app, &icons::PLUS.to_string());
    type_text(&mut app, "# Hello");
    let path = app.notes[0].place.path().to_path_buf();
    let on_disk = || std::fs::read_to_string(&path).unwrap();

    assert_eq!(on_disk(), "", "saved at every letter");

    autosave(&mut app);
    assert_eq!(on_disk(), "# Hello");
    assert_eq!(app.notes[0].title.as_deref(), Some("Hello"));

    // A letter typed and deleted leaves nothing to write.
    type_text(&mut app, "x");
    assert!(app.dirty);
    let _ = app.update(Message::Edit(Action::Edit(Edit::Backspace)));
    assert!(!app.dirty);

    // The window doesn't close by itself, or the last words would be lost.
    assert!(!window_settings(None).exit_on_close_request);
    type_text(&mut app, " you");
    let _ = app.update(Message::CloseRequested);
    assert_eq!(on_disk(), "# Hello you");

    // When it can't save, the first try to close shows why; so does the next
    // one, if the app could save in between.
    let good = std::mem::replace(&mut app.notes[0].place, Place::File(path.join("no.md")));
    type_text(&mut app, "!");
    let _ = app.update(Message::CloseRequested);
    assert!(app.close_requested && matches!(app.status, Status::Error(_)));
    app.notes[0].place = good;
    autosave(&mut app);
    assert!(!app.close_requested);
    assert_eq!(on_disk(), "# Hello you!");

    // The app ends without being asked, as when the desktop ends before it.
    type_text(&mut app, "!");
    drop(app);
    assert_eq!(on_disk(), "# Hello you!!");

    std::fs::remove_dir_all(&folder).unwrap();
}

/// Each part shows only its notes, and comes back to the one left open.
#[test]
fn the_two_parts_keep_their_notes_apart() {
    let (folder, mut app) = test_app("parts");
    click(&mut app, &icons::PLUS.to_string());
    type_text(&mut app, "shopping");
    click(&mut app, &t("part-markdown"));
    assert!(app.current.is_none() && app.content.text().is_empty());
    assert!(!shows(&app, "shopping"));
    click(&mut app, &icons::PLUS.to_string());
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
    assert_eq!(app.notes[0].label(), "list");
    assert_eq!(app.notes[0].under_label().unwrap(), "milk, **bread**");
    assert_eq!(app.content.text(), "milk, **bread**\n# 2");

    // Upright, so it's higher than the window when it shows big.
    let photo = ::image::open("tests/fixtures/ocr-photo.jpg").unwrap();
    photo.rotate90().save(folder.join("view.jpg")).unwrap();
    insert_photo(&mut app, &folder.join("view.jpg"));
    insert_photo(&mut app, &folder.join("view.jpg"));
    assert_eq!(app.content.text(), "milk, **bread**\n# 2");
    let path = folder.join("notes/list.note.md");
    assert!(!old.exists(), "a .txt with photos");
    assert_eq!(
        storage::read(&path).unwrap(),
        "milk, \\*\\*bread\\*\\*  \n\\# 2  \n\n![](photos/view.jpg)\n![](photos/view-2.jpg)\n"
    );
    load_photos(&mut app);
    snapshot(&app, "1-plain-note");

    // Text read from a photo goes above the photos, also in a closed note.
    let note = app.notes[0].place.clone();
    let _ = app.update(Message::NewNote);
    photo_read(&mut app, note, "Totale 12,50");
    app = restart(&folder);
    assert_eq!(app.content.text(), "milk, **bread**\n# 2\n\nTotale 12,50\n");
    assert_eq!(app.attached, ["photos/view.jpg", "photos/view-2.jpg"]);

    // The first photo, big, and out of the note.
    load_photos(&mut app);
    click_at(&mut app, 340.0, 580.0);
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

/// In plain notes the buttons change how the text looks, without signs. In the
/// file it's Markdown.
#[test]
fn plain_notes_are_formatted_with_the_buttons() {
    let (folder, mut app) = test_app("formatting");
    new_note(&mut app, Kind::Plain);
    click_tool(&mut app, icons::HEADING);
    type_text(&mut app, "Trip\nA ");
    click_tool(&mut app, icons::BOLD);
    type_text(&mut app, "wonderful");
    click_tool(&mut app, icons::ITALIC);
    type_text(&mut app, " day");
    click_tool(&mut app, icons::BOLD);
    click_tool(&mut app, icons::ITALIC);
    type_text(&mut app, ", **sunny**\n");
    click_tool(&mut app, icons::CHECKLIST);
    type_text(&mut app, "tickets\npassport\n\nend ");
    click_tool(&mut app, icons::CODE);
    type_text(&mut app, "4+4");
    let text = "Trip\nA wonderful day, **sunny**\n☐ tickets\n☐ passport\nend 4+4";
    assert_eq!(app.content.text(), text);
    // The box of the first thing to do.
    click_at(&mut app, 310.0, 141.0);
    type_text(&mut app, "!");
    let text = text.replace("☐ tickets", "☑ tickets!");
    assert_eq!(app.content.text(), text);
    autosave(&mut app);
    let path = open_note(&app).place.path().to_path_buf();
    let markdown = "# Trip  \nA **wonderful *day***, \\*\\*sunny\\*\\*  \n\
        - [x] tickets!  \n- [ ] passport  \nend `4+4`  ";
    assert_eq!(storage::read(&path).unwrap(), markdown);
    assert_eq!(app.notes[0].label(), "Trip");
    snapshot(&app, "1c-formatting");

    // Opened again it looks the same, and not like plain text.
    let mut again = restart(&folder);
    assert_eq!(again.content.text(), text);
    // One has something to undo, the other doesn't.
    app.history = History::default();
    let saved = folder.join("formatting");
    let same = |app: &App| {
        let picture = screen(app).snapshot(&style::theme(false)).unwrap();
        picture.matches_hash(&saved).unwrap()
    };
    assert!(same(&app) && same(&again));
    // A comma in bold too: the letters of a word can look different.
    let comma = markdown.replace("day***,", "day,***");
    for other in [rich::to_markdown(&text, &[]), comma] {
        again.formatting = Formatting::new(rich::from_markdown(&other).1);
        assert!(!same(&again), "{other} looks the same");
    }

    // In the smallest window the toolbar still fits, on one line.
    let size = window_settings(None).min_size.unwrap();
    let mut ui = Simulator::<Message>::with_size(app_settings(), size, app.view());
    let last = ui.find(t("add-photo")).unwrap().bounds();
    assert!(last.x + last.width < size.width && last.height < 20.0, "{last:?}");
    drop(ui);
    // In a big one the text takes all the room.
    let size = Size::new(1900.0, 1000.0);
    let mut ui = Simulator::<Message>::with_size(app_settings(), size, app.view());
    let field = ui.find(iced::widget::Id::from(NOTE_FIELD)).unwrap().bounds();
    assert_eq!(field.x + field.width, size.width);
    drop(ui);

    std::fs::remove_dir_all(&folder).unwrap();
}

/// Text on the margins of the field would stay there when a long note scrolls.
#[test]
fn long_notes_leave_the_margins_empty() {
    let (folder, mut app) = test_app("long");
    let text = format!("{}{}", "(gÀ|\n".repeat(99), "W".repeat(999));
    let background = style::DARK.background.into_rgba8();
    for kind in [Kind::Plain, Kind::Markdown] {
        new_note(&mut app, kind);
        let paste = Edit::Paste(Arc::new(text.clone()));
        let _ = app.update(Message::Edit(Action::Edit(paste)));
        for height in [700.0, 707.0, 715.0] {
            for lines in [0, -5, 5] {
                let _ = app.update(Message::Edit(Action::Scroll { lines }));
                let size = Size::new(1000.0, height);
                let mut ui = Simulator::<Message>::with_size(app_settings(), size, app.view());
                let field = ui.find(iced::widget::Id::from(NOTE_FIELD)).unwrap().bounds();
                let picture = save_picture(&mut ui, &folder.join("long"));
                drop(ui);
                let picture = ::image::open(picture).unwrap().to_rgba8();
                let scale = picture.width() as f32 / size.width;
                let text = field.shrink(iced::padding::horizontal(32).top(24).bottom(12));
                // Without the scrollbar.
                let field = field.shrink(iced::padding::right(10));
                let mut written = false;
                for (x, y, color) in picture.enumerate_pixels() {
                    let place = iced::Point::new(x as f32 / scale, y as f32 / scale);
                    if text.contains(place) {
                        written |= color.0 != background;
                    } else if field.contains(place) {
                        assert_eq!(color.0, background, "{kind:?} {height} {lines} {place}");
                    }
                }
                assert!(written);
            }
        }
    }
    drop(app);
    std::fs::remove_dir_all(&folder).unwrap();
}

/// A long note has a scrollbar, that can be dragged; a short one doesn't.
#[test]
fn long_notes_have_a_scrollbar() {
    let (folder, mut app) = test_app("scrollbar");
    // Where the bar is, from the top of the field: its two ends.
    let bar = |app: &App| {
        let mut ui = screen(app);
        let field = ui.find(iced::widget::Id::from(NOTE_FIELD)).unwrap().bounds();
        let picture = ::image::open(save_picture(&mut ui, &folder.join("bar"))).unwrap();
        let picture = picture.to_rgba8();
        let scale = picture.height() as f32 / 700.0;
        let line = style::DARK.line.into_rgba8();
        let x = ((field.x + field.width - 5.0) * scale) as u32;
        let from = (field.y * scale) as u32;
        let to = ((field.y + field.height) * scale) as u32;
        let rows: Vec<_> = (from..to).filter(|&y| picture.get_pixel(x, y).0 == line).collect();
        let place = |y: &u32| *y as f32 / scale - field.y;
        Some((place(rows.first()?), place(rows.last()?), field))
    };
    // Takes the bar at `from` and leaves it at `to`, both from the field's top.
    let drag = |app: &mut App, field: Rectangle, from: f32, to: f32| {
        let mut ui = screen(app);
        // The bar is where it was drawn last.
        save_picture(&mut ui, &folder.join("bar"));
        let point = |y| iced::Point::new(field.x + field.width - 5.0, field.y + y);
        ui.point_at(point(from));
        let button = mouse::Button::Left;
        let _ = ui.simulate([Event::Mouse(mouse::Event::ButtonPressed(button))]);
        ui.point_at(point(to));
        let position = point(to);
        let _ = ui.simulate([
            Event::Mouse(mouse::Event::CursorMoved { position }),
            Event::Mouse(mouse::Event::ButtonReleased(button)),
            Event::Mouse(mouse::Event::CursorMoved { position: point(from) }),
        ]);
        let messages: Vec<_> = ui.into_messages().collect();
        let scrolls = |m: &Message| matches!(m, Message::Edit(Action::Scroll { .. }));
        assert!(messages.iter().all(scrolls), "{messages:?}");
        apply(app, messages);
    };
    for kind in [Kind::Plain, Kind::Markdown] {
        new_note(&mut app, kind);
        type_text(&mut app, "short");
        assert!(bar(&app).is_none());
        // Lines, and paragraphs that take many of them.
        let text = "line\n".repeat(60) + &"many words ".repeat(300) + &"\nline".repeat(60);
        let paste = Edit::Paste(Arc::new(text));
        let _ = app.update(Message::Edit(Action::Edit(paste)));
        // The cursor is at the end, and the note too.
        let (_, end, field) = bar(&app).unwrap();
        assert!(field.height - end < 5.0, "{end} of {}", field.height);
        snapshot(&app, "22-scrollbar");
        let _ = app.update(Message::Edit(Action::Scroll { lines: -9999 }));
        let (start, end, _) = bar(&app).unwrap();
        assert!(start < 5.0 && end < field.height * 0.5, "{start} {end}");

        drag(&mut app, field, start + 5.0, 300.0);
        let (middle, _, _) = bar(&app).unwrap();
        assert!((middle - 295.0).abs() < 15.0, "{middle}");
        drag(&mut app, field, middle + 5.0, 9999.0);
        drag(&mut app, field, field.height - 9.0, 9999.0);
        assert!(field.height - bar(&app).unwrap().1 < 5.0);
        // A click where the bar isn't brings it there.
        drag(&mut app, field, 3.0, 3.0);
        assert!(bar(&app).unwrap().0 < 5.0);
        assert!(app.note_text().starts_with("short"));
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

/// The name of a note is that of its file, and the list shows it. Notes without
/// one show their first line.
#[test]
fn notes_can_have_a_name() {
    let (folder, mut app) = test_app("name");
    for text in ["milk\nbread", "#[inline]\npub fn floor()"] {
        new_note(&mut app, Kind::Plain);
        type_text(&mut app, text);
    }
    let rename = |app: &mut App, label: &str, name: &str| {
        open_menu(app, label);
        click(app, &t("rename"));
        assert!(matches!(app.modal, Modal::Rename { .. }));
        snapshot(app, "16-rename");
        let _ = app.update(Message::NameInput(String::new()));
        type_in(app, NAME_FIELD, name, true);
        assert!(matches!(app.modal, Modal::None) && matches!(app.status, Status::Saved));
    };
    let list = |app: &App| {
        let under = |note: &Note| note.under_label().cloned().unwrap_or_default();
        let notes = app.notes.iter();
        notes.map(|note| format!("{}|{}", note.label(), under(note))).collect::<Vec<_>>()
    };
    assert_eq!(list(&app), ["#[inline]|pub fn floor()", "milk|bread"]);

    rename(&mut app, "#[inline]", "math.rs");
    assert_eq!(list(&app), ["math.rs|#[inline]", "milk|bread"]);
    assert!(folder.join("notes/math.rs.note.md").exists());
    snapshot(&app, "15-name");
    // The open note goes on in the new file.
    type_text(&mut app, "\n// end");
    autosave(&mut app);
    let text = storage::read(&folder.join("notes/math.rs.note.md")).unwrap();
    assert!(text.contains("// end"));
    // A name that another note has, and one that isn't good for a file.
    rename(&mut app, "milk", "math.rs");
    assert_eq!(list(&app), ["math.rs|#[inline]", "math.rs 2|milk"]);
    rename(&mut app, "math.rs 2", "24/12: MILK");
    for (label, name) in [("24 12 MILK", "milk"), ("milk", "Milk"), ("Milk", "Milk")] {
        rename(&mut app, label, name);
    }
    assert_eq!(list(&app), ["math.rs|#[inline]", "Milk|milk"]);

    // A locked note keeps its name, takes others, and loses them.
    toggle_lock(&mut app);
    choose_password(&mut app, "password 123");
    assert_eq!(list(&app), ["Milk|milk", "math.rs|#[inline]"]);
    rename(&mut app, "math.rs", "floor");
    assert!(open_note(&app).locked());
    let mut app = restart(&folder);
    let _ = app.update(Message::ShowUnlock);
    unlock(&mut app, "password 123");
    assert_eq!(list(&app), ["Milk|milk", "floor|#[inline]"]);
    rename(&mut app, "floor", "");
    rename(&mut app, "Milk", " ");
    assert_eq!(list(&app), ["milk|bread", "#[inline]|pub fn floor()"]);
    let files = std::fs::read_dir(folder.join("notes")).unwrap();
    let files: Vec<_> = files.map(|file| file.unwrap().file_name()).collect();
    assert_eq!(files, [format!("{}.note.md", t("untitled")).as_str()]);

    std::fs::remove_dir_all(&folder).unwrap();
}

/// The menu of a note works on that one: the open note stays open.
#[test]
fn the_menu_of_a_note_exports_locks_and_deletes_it() {
    let (folder, mut app) = test_app("menu");
    let photo = folder.join("card.jpg");
    std::fs::write(&photo, b"PHOTO-BYTES-7730").unwrap();
    for text in ["pins 4821", "old list", "shopping"] {
        new_note(&mut app, Kind::Plain);
        type_text(&mut app, text);
        if text != "shopping" {
            insert_photo(&mut app, &photo);
        }
    }
    std::fs::remove_file(&photo).unwrap();
    let files = || {
        let mut names: Vec<_> = ["notes", "notes/photos"]
            .iter()
            .flat_map(|dir| std::fs::read_dir(folder.join(dir)).unwrap().flatten())
            .map(|file| file.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    let shopping_is_open = |app: &App| {
        assert_eq!(open_note(app).title.as_deref(), Some("shopping"));
        assert_eq!(app.content.text(), "shopping");
    };

    // The three dots: a click elsewhere closes the menu.
    let mut ui = screen(&app);
    let dots = ui.click("•••").unwrap().bounds();
    let messages: Vec<Message> = ui.into_messages().collect();
    menu_found(&mut app, messages);
    let last = screen(&app).find(t("delete")).unwrap().bounds();
    assert!((130.0..190.0).contains(&(last.y - dots.y)), "{dots:?} {last:?}");
    click_at(&mut app, 700.0, 300.0);
    assert!(matches!(app.modal, Modal::None));

    // Lock.
    open_menu(&mut app, "pins 4821");
    snapshot(&app, "13-note-menu");
    click(&mut app, &t("lock-note"));
    choose_password(&mut app, "password 123");
    shopping_is_open(&app);
    assert_nothing_in_plain_sight(&folder, &["4821"]);
    open_menu(&mut app, "pins 4821");
    click(&mut app, &t("export"));
    assert!(shows(&app, &t("export-locked")) && shows(&app, &t("export-photos")));
    let _ = app.update(Message::CancelModal);
    open_menu(&mut app, "pins 4821");
    click(&mut app, &t("remove-lock"));
    shopping_is_open(&app);
    assert_eq!(app.notes.iter().filter(|note| note.locked()).count(), 0);

    // Delete, once it's confirmed.
    let before = files();
    for delete in [false, true] {
        open_menu(&mut app, "old list");
        click(&mut app, &t("delete"));
        assert!(matches!(&app.modal, Modal::DeleteNote(_)));
        snapshot(&app, "14-delete-note");
        click(&mut app, &t(if delete { "delete" } else { "cancel" }));
        assert!(matches!(app.modal, Modal::None));
        assert_eq!(files().len(), before.len() - if delete { 2 } else { 0 });
    }
    shopping_is_open(&app);
    assert!(!shows(&app, "old list"));

    // The open note, a locked one.
    click(&mut app, "pins 4821");
    toggle_lock(&mut app);
    assert!(open_note(&app).locked());
    open_menu(&mut app, "pins 4821");
    click(&mut app, &t("delete"));
    click(&mut app, &t("delete"));
    assert!(app.current.is_none() && app.content.text().is_empty());
    let vault = Vault::open(&app.vault_file, "password 123").unwrap();
    assert!(vault.note_names().is_empty() && vault.get("photos/card.jpg").is_none());
    assert_eq!(app.notes.len(), 1);

    // A row at the bottom of the window: the menu stays in it.
    let note = app.notes[0].place.clone();
    let row = Rectangle::new(iced::Point::new(12.0, 660.0), Size::new(246.0, 36.0));
    let _ = app.update(Message::NoteMenu(note, row));
    let last = screen(&app).find(t("delete")).unwrap().bounds();
    assert!(last.y > 600.0 && last.y + last.height < 690.0, "{last:?}");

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
        std::fs::read_to_string(&path).unwrap()
    };
    new_note(&mut app, Kind::Plain);
    type_text(&mut app, "**milk**\nbread");
    let _ = app.update(Message::Edit(Action::SelectWord));
    let _ = app.update(Message::Format(Tool::Bold));
    open_menu(&mut app, "**milk**");
    click(&mut app, &t("export"));
    assert!(matches!(app.modal, Modal::Export { .. }));
    assert!(!shows(&app, &t("export-locked")));
    click(&mut app, &t("export-txt"));
    assert!(matches!(app.modal, Modal::None));
    assert_eq!(export(&mut app, "txt"), "**milk**\nbread");
    assert_eq!(export(&mut app, "md"), "\\*\\*milk\\*\\*  \n**bread**  ");

    let source = folder.join("card.jpg");
    std::fs::write(&source, b"PHOTO-BYTES-7730").unwrap();
    insert_photo(&mut app, &source);
    toggle_lock(&mut app);
    choose_password(&mut app, "password 123");
    let _ = app.update(Message::Export(app.current_place().unwrap()));
    assert!(shows(&app, &t("export-locked")) && shows(&app, &t("export-photos")));
    snapshot(&app, "12-export");
    let mut ui = screen(&app);
    ui.click(t("export-txt").as_str()).unwrap();
    assert_eq!(ui.into_messages().count(), 0, "photos in a .txt");
    let _ = app.update(Message::CancelModal);
    assert_eq!(
        export(&mut app, "md"),
        "\\*\\*milk\\*\\*  \n**bread**  \n\n![](photos/card.jpg)\n"
    );
    let photo = std::fs::read(copies.join("photos/card.jpg")).unwrap();
    assert_eq!(photo, b"PHOTO-BYTES-7730");
    // The name of the copy is that of the note.
    let _ = app.update(Message::LockSession);
    assert!(app.notice.is_none());

    new_note(&mut app, Kind::Markdown);
    type_text(&mut app, "# Trip\n**day**");
    let _ = app.update(Message::Export(app.current_place().unwrap()));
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
    photo_read(&mut app, note, "Totale 12,50");
    assert!(app.preview.is_none());
    assert_eq!(
        app.content.text(),
        "# Receipts\nbefore\n![](photos/My-Photo--1-.jpg)\nTotale 12,50\n"
    );
    assert_eq!(app.notes[0].title.as_deref(), Some("Receipts"));

    drop(app);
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
    let size = window_settings(None).min_size.unwrap();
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
        let picture = screen(app).snapshot(&style::theme(false)).unwrap();
        picture.matches_hash(&saved).unwrap()
    };
    assert!(same(&app), "the first picture is only saved");
    let without = app.content.text().replace("A wonderful **day**\n", "");
    app.preview = Some(markdown::parse(&without).collect());
    assert!(!same(&app), "the line above the photo doesn't show");

    click(&mut app, &t("edit"));
    assert!(app.preview.is_none());
    drop(app);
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

    open_menu(&mut app, "Diary");
    click(&mut app, &t("lock-note"));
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
    open_menu(&mut app, "Diary");
    click(&mut app, &t("remove-lock"));
    assert!(!open_note(&app).locked());
    let path = folder.join(format!("notes/{}.md", t("untitled")));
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
    toggle_lock(&mut app);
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
    photo_read(&mut app, note, "OCR-WORDS-5512");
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
    toggle_lock(&mut app);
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
        toggle_lock(&mut app);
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

/// Without their photos the locked notes open all the same: the app says what
/// is wrong, still saves what is typed, and leaves the photos' file alone.
#[test]
fn locked_notes_open_without_their_photos() {
    let (folder, mut app) = test_app("no-photos");
    let photo = Path::new("tests/fixtures/ocr-photo.jpg");
    new_note(&mut app, Kind::Plain);
    type_text(&mut app, "Trip");
    insert_photo(&mut app, photo);
    toggle_lock(&mut app);
    choose_password(&mut app, "password 123");
    assert!(open_note(&app).locked() && !shows(&app, &t("locked-photos-unreadable")));

    let mut files = std::fs::read_dir(folder.join("locked-photos")).unwrap().flatten();
    let photos = files.find(|file| file.file_name() != "lock").unwrap().path();
    std::fs::write(&photos, "damaged").unwrap();
    let mut app = restart(&folder);
    click(&mut app, &t("unlock-notes"));
    unlock(&mut app, "password 123");
    click(&mut app, "Trip");
    assert!(shows(&app, &t("locked-photos-unreadable")));
    snapshot(&app, "7b-no-photos");

    // Neither a new photo nor the end of an old one gets in the way of the text.
    insert_photo(&mut app, photo);
    assert_eq!(app.attached.len(), 1);
    let _ = app.update(Message::ShowPhoto(app.attached[0].clone()));
    let _ = app.update(Message::RemovePhoto);
    assert!(matches!(app.status, Status::Error(_)));
    type_text(&mut app, "to Rome ");
    autosave(&mut app);
    assert_eq!(std::fs::read(&photos).unwrap(), b"damaged");
    let vault = Vault::open(&app.vault_file, "password 123").unwrap();
    assert!(vault.text(&vault.note_names()[0]).unwrap().contains("to Rome"));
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
            toggle_lock(&mut app);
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
    toggle_lock(&mut app);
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
fn plain_notes_can_have_another_font() {
    let (folder, mut app) = test_app("font");
    new_note(&mut app, Kind::Plain);
    click(&mut app, &icons::SETTINGS.to_string());
    // Of these files, only the first is a good font: drawing the letters of
    // the damaged one would close the app.
    let font = PathBuf::from("assets/fonts/lucide-subset.ttf");
    let (page, note) = (folder.join("page.ttf"), folder.join("font.md"));
    std::fs::write(&page, "<html>").unwrap();
    std::fs::copy(&font, &note).unwrap();
    let damaged = folder.join("damaged.ttf");
    let mut data = std::fs::read(&font).unwrap();
    let quarter = data.len() / 4;
    data[quarter..quarter * 2].fill(0);
    std::fs::write(&damaged, data).unwrap();
    let import = |app: &mut App, files: &[&PathBuf]| {
        let files: Vec<_> = files.iter().map(|file| file.to_path_buf()).collect();
        let result = fonts::import(&files, &app.fonts_folder());
        let _ = app.update(Message::FontImported(Some(result)));
    };
    for bad in [&page, &note, &damaged, &folder.join("nothing.ttf")] {
        import(&mut app, &[&font, bad]);
        assert!(matches!(&app.modal, Modal::Settings { error: Some(_), .. }));
        assert!(app.settings.font.is_none() && !app.fonts_folder().exists());
    }
    // Two times the same one is one copy.
    for _ in 0..2 {
        import(&mut app, &[&font]);
        assert!(matches!(&app.modal, Modal::Settings { error: None, .. }));
        assert_eq!(app.settings.font, Some("lucide"));
        assert_eq!(std::fs::read_dir(app.fonts_folder()).unwrap().count(), 1);
    }
    assert_eq!(app.note_font(), icons::FONT);

    // The list opens under the font in use, and closes when one is chosen.
    let arrow = <iced::Renderer as iced::advanced::text::Renderer>::ARROW_DOWN_ICON;
    click(&mut app, &arrow.to_string());
    snapshot(&app, "10d-fonts");
    click(&mut app, &t("default-font"));
    assert_eq!(app.note_font(), style::FONT);
    assert!(matches!(app.modal, Modal::Settings { fonts: false, .. }));
    std::fs::remove_dir_all(&folder).unwrap();
}

/// With a change in `vendor/cosmic-text`.
#[test]
fn fonts_without_bold_and_italic_get_them() {
    let folder = std::env::temp_dir().join(format!("openscribble-bold-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    // With another name, this is a font with one file only.
    let mut data = std::fs::read("assets/fonts/Inter-Regular.ttf").unwrap();
    for start in 0..data.len() {
        if data[start..].starts_with(b"\0I\0n\0t\0e\0r") {
            data[start + 1] = b'E';
        }
    }
    let file = folder.join("enter.ttf");
    std::fs::write(&file, data).unwrap();
    assert_eq!(fonts::import(&[file], &folder).unwrap(), "Enter");
    let (bold, italic) = (iced::font::Weight::Bold, iced::font::Style::Italic);
    let plain = Font::with_name("Enter");
    // The last one is what comes instead of a font that isn't there.
    let looks = [
        ("plain", plain),
        ("bold", Font { weight: bold, ..plain }),
        ("italic", Font { style: italic, ..plain }),
        ("both", Font { weight: bold, style: italic, ..plain }),
        ("other", Font { weight: bold, ..Font::with_name("No such font") }),
    ];
    let pictures: std::collections::HashSet<_> = looks
        .into_iter()
        .map(|(name, font)| {
            let letter = container(text("a").font(font).size(40)).padding(20);
            let mut ui = Simulator::with_size(app_settings(), Size::new(80.0, 90.0), letter);
            std::fs::read(save_picture(&mut ui, &folder.join(name))).unwrap()
        })
        .collect();
    assert_eq!(pictures.len(), looks.len());
    std::fs::remove_dir_all(&folder).unwrap();
}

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
    ui.click(icons::PLUS.to_string()).unwrap();
    let editor = iced::Point::new(600.0, 100.0);
    ui.point_at(editor);
    let _ = ui.simulate(iced_test::simulator::click());
    let _ = ui.typewrite("typed blindly");
    assert_eq!(ui.into_messages().count(), 0);

    // The list of the languages opens under the one in use, that is at the
    // end of the line.
    let mut ui = screen(&app);
    let label = ui.find(t("language-section")).unwrap().bounds();
    let list = iced::Point::new(label.x + label.width + 20.0, label.center_y());
    for line in 1..=2 {
        for y in [0.0, 32.0 * line as f32] {
            let position = iced::Point::new(list.x, list.y + y);
            ui.point_at(position);
            let moved = iced::Event::Mouse(mouse::Event::CursorMoved { position });
            let _ = ui.simulate([moved]);
            snapshot_of(&mut ui, "10c-languages");
            let _ = ui.simulate(iced_test::simulator::click());
        }
    }
    let chosen: Vec<_> = ui.into_messages().collect();
    let [Message::ChooseLanguage(first), Message::ChooseLanguage(second)] = &chosen[..] else {
        panic!("{chosen:?}");
    };
    assert_eq!([first, second], ["English", "Italiano"]);
    // Only the one in use: the other tests, running now, share it.
    let used = i18n::languages().find(|(_, name)| *name == t("language-name"));
    let (tag, name) = used.unwrap();
    let _ = app.update(Message::ChooseLanguage(name));
    assert_eq!(app.settings.language.as_deref(), Some(tag));

    click(&mut app, &t("close"));
    assert!(matches!(app.modal, Modal::None));
    std::fs::remove_dir_all(&folder).unwrap();
}

/// The copy has everything, up to the last word typed, and opens as it is.
#[test]
fn all_notes_are_copied_in_a_backup() {
    let (folder, mut app) = test_app("backup");
    let photo = Path::new("tests/fixtures/ocr-photo.jpg");
    new_note(&mut app, Kind::Plain);
    type_text(&mut app, "Diary");
    insert_photo(&mut app, photo);
    toggle_lock(&mut app);
    choose_password(&mut app, "password 123");
    new_note(&mut app, Kind::Markdown);
    type_text(&mut app, "Trip");
    insert_photo(&mut app, photo);
    let trip = app.current_place().unwrap();
    let _ = app.update(Message::TogglePin(trip.clone()));
    // An old date, that the copy keeps, and a save cut short, that isn't in it.
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    let list = app.folder.join("list.txt");
    std::fs::write(&list, "milk").unwrap();
    let file = std::fs::File::options().write(true).open(&list).unwrap();
    file.set_modified(old).unwrap();
    std::fs::write(app.folder.join(".x.md.tmp"), "").unwrap();
    std::fs::create_dir_all(app.folder.join(".openscribble")).unwrap();
    std::fs::write(app.folder.join(".openscribble/key.age"), "key").unwrap();
    type_text(&mut app, " to Rome");
    assert!(app.dirty);

    let _ = app.update(Message::ShowSettings);
    assert!(shows(&app, &t("backup")));
    let _ = app.update(Message::BackupTo(None));
    assert!(matches!(app.modal, Modal::Settings { .. }));
    // Even in the notes folder itself.
    let place = app.folder.clone();
    let _ = app.update(Message::BackupTo(Some(place.clone())));
    assert!(matches!(app.modal, Modal::None) && !app.dirty);
    assert!(shows(&app, &t("backup-working")));
    let make = || backup::make(&app.folder, &app.vault_file, &place);
    let copies = [make().unwrap(), make().unwrap()];
    assert_ne!(copies[0], copies[1]);
    let _ = app.update(Message::BackupMade(Ok(copies[1].clone())));
    let path = copies[1].display().to_string();
    assert!(shows(&app, &t_with("backup-done", &[("path", path)])));

    for copy in &copies {
        let notes = copy.join("notes");
        assert!(!copy.join("INCOMPLETE").exists() && !notes.join(".x.md.tmp").exists());
        assert!(!notes.join("OpenScribble backup").exists());
        assert!(notes.join(".openscribble/key.age").exists());
        let date = std::fs::metadata(notes.join("list.txt")).unwrap().modified();
        assert_eq!(date.unwrap(), old);
        let mut app = restart(copy);
        assert_eq!(app.notes.len(), 2);
        let trip = app.position(&Place::File(notes.join(trip.path().file_name().unwrap())));
        let _ = app.update(Message::Select(trip.unwrap()));
        assert!(app.note_text().contains("Trip") && app.note_text().contains(" to Rome"));
        assert!(notes.join(&app.photo_links()[0]).exists());
        assert_eq!(app.pins.len(), 1);
        let _ = app.update(Message::ShowPart(Kind::Plain));
        click(&mut app, &t("unlock-notes"));
        unlock(&mut app, "password 123");
        click(&mut app, "Diary");
        assert!(open_note(&app).locked() && !shows(&app, &t("locked-photos-unreadable")));
        assert_eq!(locked_photos(app.vault.as_ref().unwrap(), &app.attached).len(), 1);
    }

    // Without the notes there is no copy, not even half of one.
    let place = folder.join("other");
    std::fs::create_dir(&place).unwrap();
    backup::make(&folder.join("gone"), &app.vault_file, &place).unwrap_err();
    assert_eq!(std::fs::read_dir(&place).unwrap().count(), 0);
    std::fs::remove_dir_all(&folder).unwrap();
}

/// A right click on the text opens a menu to copy and paste, with or without
/// how the text looks.
#[test]
fn text_is_copied_and_pasted_with_the_right_button() {
    let (folder, mut app) = test_app("text-menu");
    let right_click = |app: &mut App, x: f32, y: f32| {
        let mut ui = screen(app);
        ui.point_at(iced::Point::new(x, y));
        let _ = ui.simulate([Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right))]);
        let messages = ui.into_messages().collect();
        apply(app, messages);
    };
    let paste = |app: &mut App, text: &str| {
        let _ = app.update(Message::Pasted(Found::Text(text.into())));
    };
    let plain = |app: &mut App, text: &str| {
        let paste = Edit::Paste(Arc::new(text.into()));
        let _ = app.update(Message::Edit(Action::Edit(paste)));
    };
    let end = |app: &mut App| {
        let _ = app.update(Message::Edit(Action::Move(Motion::DocumentEnd)));
    };
    new_note(&mut app, Kind::Plain);
    let _ = app.update(Message::Format(Tool::Bold));
    type_text(&mut app, "milk");
    let _ = app.update(Message::Format(Tool::Bold));
    type_text(&mut app, " and bread");

    // Nothing is selected: the cursor goes there, and there is nothing to copy.
    let _ = app.update(Message::Edit(Action::Move(Motion::DocumentStart)));
    right_click(&mut app, 700.0, 90.0);
    assert!(matches!(app.modal, Modal::TextMenu(_)));
    assert_eq!(app.content.cursor().position.column, "milk and bread".len());
    snapshot(&app, "23-text-menu");
    let mut ui = screen(&app);
    ui.click(t("copy").as_str()).unwrap();
    assert_eq!(ui.into_messages().count(), 0);
    // A click outside closes it, and doesn't reach the text.
    click_at(&mut app, 600.0, 400.0);
    assert!(matches!(app.modal, Modal::None));

    // The selection stays, wherever the click is.
    let _ = app.update(Message::Edit(Action::SelectAll));
    right_click(&mut app, 990.0, 600.0);
    assert_eq!(app.content.selection().as_deref(), Some("milk and bread"));
    snapshot(&app, "23b-text-menu-edge");
    click(&mut app, &t("copy"));
    assert!(matches!(app.modal, Modal::None) && app.copied.is_some());

    end(&mut app);
    type_text(&mut app, "\n");
    paste(&mut app, "milk and bread");
    assert_eq!(app.note_text(), "**milk** and bread  \n**milk** and bread  ");
    let _ = app.update(Message::Undo);
    assert_eq!(app.note_text().trim_end(), "**milk** and bread");
    plain(&mut app, "milk and bread");
    assert_eq!(app.note_text(), "**milk** and bread  \nmilk and bread  ");
    // Something else was copied since.
    type_text(&mut app, "\n");
    paste(&mut app, "milk");
    assert!(app.note_text().ends_with("\nmilk  "));

    // Many lines, with a title and a list, as Windows gives them back.
    new_note(&mut app, Kind::Plain);
    let _ = app.update(Message::Format(Tool::Heading));
    type_text(&mut app, "Trip\n");
    let _ = app.update(Message::Format(Tool::List));
    type_text(&mut app, "bag ");
    let _ = app.update(Message::Format(Tool::Italic));
    type_text(&mut app, "red");
    let trip = "# Trip  \n- bag *red*  ";
    assert_eq!(app.note_text(), trip);
    let _ = app.update(Message::Edit(Action::SelectAll));
    let _ = app.update(Message::Copy);
    end(&mut app);
    // The second one ends the list.
    type_text(&mut app, "\n\n");
    paste(&mut app, "Trip\r\n• bag red");
    assert_eq!(app.note_text(), format!("{trip}\n{trip}"));
    // In a Markdown note its signs show.
    new_note(&mut app, Kind::Markdown);
    paste(&mut app, "Trip\n• bag red");
    assert_eq!(app.content.text(), trip.trim_end());

    // Part of a word, over a selection; and Markdown copied stays as it is.
    new_note(&mut app, Kind::Plain);
    let _ = app.update(Message::Format(Tool::Bold));
    type_text(&mut app, "abcd");
    for _ in 0..2 {
        let _ = app.update(Message::Edit(Action::Select(Motion::Left)));
    }
    let _ = app.update(Message::Copy);
    new_note(&mut app, Kind::Plain);
    type_text(&mut app, "xyz");
    let _ = app.update(Message::Edit(Action::Select(Motion::Left)));
    paste(&mut app, "cd");
    assert_eq!(app.note_text(), "xy**cd**  ");
    new_note(&mut app, Kind::Markdown);
    type_text(&mut app, "**x**");
    let _ = app.update(Message::Edit(Action::SelectAll));
    let _ = app.update(Message::Copy);
    assert!(app.copied.is_none());
    paste(&mut app, "");
    assert_eq!(app.content.text(), "**x**", "nothing to paste");

    // It doesn't tick a box, nor open under another screen.
    new_note(&mut app, Kind::Plain);
    let _ = app.update(Message::Format(Tool::Checklist));
    type_text(&mut app, "tea");
    let to_do = app.note_text();
    right_click(&mut app, 308.0, 90.0);
    assert!(matches!(app.modal, Modal::TextMenu(_)) && app.note_text() == to_do);
    let _ = app.update(Message::ShowSettings);
    right_click(&mut app, 900.0, 300.0);
    assert!(matches!(app.modal, Modal::Settings { .. }));
    std::fs::remove_dir_all(&folder).unwrap();
}

/// Ctrl+Z takes back a word, a button or a paste at a time, with how the text
/// looked; Ctrl+Y does it again.
#[test]
fn steps_can_be_undone() {
    let (folder, mut app) = test_app("undo");
    new_note(&mut app, Kind::Plain);
    type_text(&mut app, "one two\nthree");
    let _ = app.update(Message::Edit(Action::SelectAll));
    click_tool(&mut app, icons::BOLD);
    for _ in 0..2 {
        let _ = app.update(Message::Edit(Action::Edit(Edit::Backspace)));
    }
    type_text(&mut app, "x");
    let shown = |app: &App| (app.content.text(), app.note_text());
    let mut steps = vec![shown(&app)];
    while app.history.can_go(true) {
        let _ = app.update(Message::Undo);
        steps.push(shown(&app));
    }
    let texts: Vec<_> = steps.iter().map(|(_, markdown)| markdown.as_str()).collect();
    assert_eq!(
        texts,
        [
            "**x**  ",
            "",
            "**one two**  \n**three**  ",
            "one two  \nthree  ",
            "one two  \n",
            "one two  ",
            "one   ",
            "",
        ]
    );
    assert!(!app.dirty, "the empty note is the one on the disk");
    let _ = app.update(Message::Undo);
    assert_eq!(app.content.text(), "");

    // Forward again, with the button too: the same steps.
    for step in steps.iter().rev().skip(1) {
        let _ = app.update(Message::Redo);
        assert_eq!(shown(&app), *step);
    }
    assert!(!app.history.can_go(false));
    let mut ui = screen(&app);
    ui.click("↺").unwrap();
    assert!(matches!(ui.into_messages().collect::<Vec<_>>()[..], [Message::Undo]));
    let _ = app.update(Message::Undo);
    // Something new: what was undone is gone.
    type_text(&mut app, "y");
    assert!(!app.history.can_go(false));
    assert_eq!(app.content.text(), "y");
    let _ = app.update(Message::Undo);
    assert_eq!(app.note_text(), "", "an undo stops the word");

    // What was selected is selected again, and is written over.
    type_text(&mut app, "abc");
    let _ = app.update(Message::Edit(Action::SelectAll));
    type_text(&mut app, "d");
    let _ = app.update(Message::Undo);
    assert_eq!(app.content.selection().as_deref(), Some("abc"));
    let _ = app.update(Message::Undo);
    assert_eq!((app.content.text().as_str(), app.content.selection()), ("", None));

    // A box that was ticked, and a list.
    click_tool(&mut app, icons::CHECKLIST);
    type_text(&mut app, "milk\neggs");
    click_at(&mut app, 310.0, 89.0);
    assert_eq!(app.content.text(), "☑ milk\n☐ eggs");
    let _ = app.update(Message::Undo);
    assert_eq!(app.content.text(), "☐ milk\n☐ eggs");
    snapshot(&app, "15-undo");

    // Markdown, where a button writes signs. Another note starts anew.
    new_note(&mut app, Kind::Markdown);
    assert!(!app.history.can_go(true) && !app.history.can_go(false));
    type_text(&mut app, "word");
    let _ = app.update(Message::Edit(Action::SelectWord));
    click_tool(&mut app, icons::BOLD);
    assert_eq!(app.content.text(), "**word**");
    let _ = app.update(Message::Undo);
    assert_eq!(app.content.text(), "word");
    let _ = app.update(Message::Undo);
    assert_eq!(app.content.text(), "");
    // Not while its finished page shows.
    let _ = app.update(Message::Redo);
    let _ = app.update(Message::ShowPreview(true));
    let _ = app.update(Message::Undo);
    assert!(app.preview.is_some() && app.content.text() == "word");

    // Or it would be saved when the app ends, after the folder is gone.
    autosave(&mut app);
    std::fs::remove_dir_all(&folder).unwrap();
}

/// Another program writes in the notes folder while the app is open.
#[test]
fn notes_changed_by_other_programs_are_kept() {
    let (folder, mut app) = test_app("outside");
    new_note(&mut app, Kind::Markdown);
    type_text(&mut app, "first line\nmine");
    autosave(&mut app);
    let _ = app.update(Message::AskRename(app.current_place().unwrap()));
    let _ = app.update(Message::NameInput("Trip".into()));
    let _ = app.update(Message::Rename);
    let path = folder.join("notes/Trip.md");
    let read = |name: &str| std::fs::read_to_string(folder.join("notes").join(name)).unwrap();

    // Written again as it was: nothing happened.
    std::fs::write(&path, "first line\nmine").unwrap();
    type_text(&mut app, "!");
    let _ = app.update(Message::Focused);
    autosave(&mut app);
    assert_eq!((read("Trip.md").as_str(), app.notes.len()), ("first line\nmine!", 1));

    // Changed while the app was behind another window: it shows that.
    std::fs::write(&path, "first line, longer\ntheirs").unwrap();
    let _ = app.update(Message::Focused);
    assert_eq!(app.content.text(), "first line, longer\ntheirs");
    assert!(!app.dirty && app.notice == Some(t("changed-outside")));
    assert_eq!(app.notes[0].title.as_deref(), Some("first line, longer"));
    let cursor = app.content.cursor().position;
    assert_eq!((cursor.line, cursor.column), (1, 5), "the cursor stays where it was");
    type_text(&mut app, "+");
    autosave(&mut app);
    assert_eq!((read("Trip.md").as_str(), app.notes.len()), ("first line, longer\ntheir+s", 1));

    // Changed while the user writes: both stay.
    type_text(&mut app, " and mine");
    std::fs::write(&path, "only theirs").unwrap();
    let _ = app.update(Message::Focused);
    assert!(app.dirty, "nothing is lost before the save");
    autosave(&mut app);
    assert_eq!(read("Trip.md"), "only theirs");
    assert_eq!(read("Trip 2.md"), "first line, longer\ntheir+ and mines");
    assert_eq!(open_note(&app).label(), "Trip 2");
    assert_eq!(app.notes[1].label(), "Trip");
    assert_eq!(app.notice, Some(t("saved-apart")));
    // From now on it's written there.
    type_text(&mut app, "!");
    autosave(&mut app);
    assert_eq!((read("Trip.md").as_str(), app.notes.len()), ("only theirs", 2));
    assert!(read("Trip 2.md").contains('!'));
    snapshot(&app, "16-changed-outside");

    // Not text any more: it isn't written over, nor shown.
    let _ = app.update(Message::Select(1));
    std::fs::write(&path, b"\xff\xfe\x00").unwrap();
    let _ = app.update(Message::Focused);
    assert_eq!(app.content.text(), "only theirs");
    type_text(&mut app, "x");
    autosave(&mut app);
    assert_eq!(std::fs::read(&path).unwrap(), b"\xff\xfe\x00");
    assert_eq!(read("Trip 3.md"), "xonly theirs");

    // A `.txt` isn't kept as it's read: that isn't a change.
    let old = folder.join("notes/old.txt");
    std::fs::write(&old, "a *b*\n\n# c").unwrap();
    let _ = app.update(Message::Focused);
    let _ = app.update(Message::ShowPart(Kind::Plain));
    click(&mut app, "a *b*");
    for letter in ["x", "y"] {
        type_text(&mut app, letter);
        autosave(&mut app);
        let _ = app.update(Message::Focused);
    }
    assert_eq!(read("old.txt"), "xya *b*\n\n# c");
    assert_eq!(app.notes.iter().filter(|note| note.kind() == Kind::Plain).count(), 1);
    assert!(app.notice.is_none());
    std::fs::remove_file(&old).unwrap();
    let _ = app.update(Message::ShowPart(Kind::Markdown));

    // Files that come and go. The open note stays, even without its file.
    std::fs::write(folder.join("notes/New.md"), "from elsewhere").unwrap();
    for name in ["Trip.md", "Trip 2.md", "Trip 3.md"] {
        std::fs::remove_file(folder.join("notes").join(name)).unwrap();
    }
    let _ = app.update(Message::Focused);
    let names: Vec<_> = app.notes.iter().map(Note::label).collect();
    assert_eq!(names, ["New", "Trip 3"]);
    assert_eq!((app.content.text().as_str(), app.current), ("xonly theirs", Some(1)));
    type_text(&mut app, "y");
    autosave(&mut app);
    assert_eq!(read("Trip 3.md"), "yxonly theirs");

    std::fs::remove_dir_all(&folder).unwrap();
}

/// What is deleted goes to the trash; what was locked never does.
#[test]
fn deleted_notes_go_to_the_trash() {
    let (folder, mut app) = test_app("trash");
    let trash = format!("openscribble-test-trash-{}", std::process::id());
    let trash = std::env::temp_dir().join(trash);
    let in_trash = |content: &str| {
        let files = std::fs::read_dir(&trash).into_iter().flatten().flatten();
        // Those of the other tests come and go.
        let read = |path| std::fs::read(path).unwrap_or_default();
        files.filter(|file| read(file.path()).starts_with(content.as_bytes())).count()
    };
    let photo = folder.join("trash-photo.jpg");
    std::fs::write(&photo, "PHOTO-OF-THE-TRASH").unwrap();
    for text in ["note for the trash", "secret for nobody"] {
        new_note(&mut app, Kind::Plain);
        type_text(&mut app, text);
        insert_photo(&mut app, &photo);
        autosave(&mut app);
    }
    std::fs::remove_file(&photo).unwrap();
    toggle_lock(&mut app);
    choose_password(&mut app, "password 123");
    assert_eq!((in_trash("secret for nobody"), in_trash("PHOTO-OF-THE-TRASH")), (0, 0));

    open_menu(&mut app, "secret for nobody");
    click(&mut app, &t("delete"));
    let title = [("title", "secret for nobody".into())];
    assert!(shows(&app, &t_with("delete-locked-note-hint", &title)));
    click(&mut app, &t("delete"));
    assert_eq!((in_trash("secret for nobody"), in_trash("PHOTO-OF-THE-TRASH")), (0, 0));

    open_menu(&mut app, "note for the trash");
    click(&mut app, &t("delete"));
    assert!(shows(&app, &t_with("delete-hint", &[("title", "note for the trash".into())])));
    click(&mut app, &t("delete"));
    assert_eq!((in_trash("note for the trash"), in_trash("PHOTO-OF-THE-TRASH")), (1, 1));
    assert!(app.notes.is_empty() && matches!(app.status, Status::Saved));

    // Put back from there, it's in the list again.
    std::fs::write(folder.join("notes/Untitled.note.md"), "note for the trash  ").unwrap();
    let _ = app.update(Message::Focused);
    assert!(shows(&app, "note for the trash"));

    std::fs::remove_dir_all(&folder).unwrap();
}

/// The field above the list keeps only the notes with those words, shows them
/// in the text and goes from one to the next.
#[test]
fn notes_can_be_searched() {
    let (folder, mut app) = test_app("search");
    for text in ["Caffè\nmilk and **sugar**", "trip\nperché no\nPERCHE sì", "bread"] {
        new_note(&mut app, Kind::Plain);
        type_text(&mut app, text);
    }
    new_note(&mut app, Kind::Markdown);
    type_text(&mut app, "# Coffee\nil perchè");
    let _ = app.update(Message::ShowPart(Kind::Plain));
    assert_eq!(app.content.text(), "bread");

    type_in(&mut app, SEARCH_FIELD, "perche", false);
    assert!(shows(&app, "trip") && !shows(&app, "bread") && !shows(&app, "Caffè"));
    assert!(shows(&app, &t_with("found-in-markdown", &[("count", "1".into())])));
    let cursor = |app: &App| {
        let cursor = app.content.cursor();
        assert!(cursor.selection.is_none());
        (cursor.position.line, cursor.position.column)
    };
    click(&mut app, "trip");
    assert_eq!(cursor(&app), (1, "perché".len()));
    snapshot(&app, "17-search");
    let before = app.content.text();
    for place in [(2, 6), (1, 7), (2, 6)] {
        type_in(&mut app, SEARCH_FIELD, "", true);
        assert_eq!(cursor(&app), place);
    }
    assert_eq!(app.content.text(), before, "searching doesn't write");

    // The part that has it.
    let _ = app.update(Message::ShowPart(Kind::Markdown));
    assert!(shows(&app, "Coffee"));
    snapshot(&app, "17b-search-markdown");
    let _ = app.update(Message::ShowPart(Kind::Plain));

    // Signs as they show, not as they are in the file; names; nothing.
    for (words, notes) in [("**sugar**", 1), (r"\*", 0), ("  milk ", 1), ("zzz", 0), ("   ", 3)] {
        let _ = app.update(Message::SearchInput(words.into()));
        let found = app.notes.iter().filter(|note| note.found && note.kind() == Kind::Plain);
        assert_eq!(found.count(), notes, "{words:?}");
        assert_eq!(shows(&app, &t("nothing-found")), notes == 0, "{words:?}");
    }
    let bread = app.notes.iter().find(|note| note.title.as_deref() == Some("bread"));
    let _ = app.update(Message::AskRename(bread.unwrap().place.clone()));
    let _ = app.update(Message::NameInput("Shopping".into()));
    let _ = app.update(Message::Rename);
    let _ = app.update(Message::SearchInput("SHOP".into()));
    assert!(shows(&app, "Shopping"));

    // A locked note is found only while it's open.
    click(&mut app, "Shopping");
    toggle_lock(&mut app);
    choose_password(&mut app, "password 123");
    let _ = app.update(Message::SearchInput("bread".into()));
    assert!(shows(&app, "Shopping"));
    autosave(&mut app);
    assert!(shows(&app, "Shopping"));
    let _ = app.update(Message::LockSession);
    assert!(!shows(&app, "Shopping") && shows(&app, &t("nothing-found")));

    // The button stops; a new note doesn't hide.
    click(&mut app, "×");
    assert!(app.search.is_empty() && shows(&app, "trip"));
    let _ = app.update(Message::SearchInput("trip".into()));
    let _ = app.update(Message::NewNote);
    assert!(app.search.is_empty() && app.notes.iter().all(|note| note.found));

    std::fs::remove_dir_all(&folder).unwrap();
}

/// Pinned notes are before the others, also after a restart, with another name
/// or locked.
#[test]
fn notes_can_be_pinned() {
    let (folder, mut app) = test_app("pins");
    for text in ["bread", "trip", "milk"] {
        new_note(&mut app, Kind::Plain);
        type_text(&mut app, text);
        autosave(&mut app);
    }
    let listed = |app: &App| {
        let mut ui = screen(app);
        let mut notes: Vec<_> = ["bread", "trip", "milk", "Holidays"]
            .into_iter()
            .filter_map(|name| Some((ui.find(name).ok()?.bounds().y as i32, name)))
            .collect();
        notes.sort();
        notes.into_iter().map(|(_, name)| name).collect::<Vec<_>>()
    };
    // The open note, that is also in the field.
    let _ = app.update(Message::Select(1));
    assert!(!shows(&app, &t("pinned-section")) && !shows(&app, &t("others-section")));

    open_menu(&mut app, "bread");
    click(&mut app, &t("pin"));
    assert_eq!(listed(&app), ["bread", "milk", "trip"]);
    assert!(shows(&app, &t("pinned-section")) && shows(&app, &t("others-section")));
    assert_eq!(app.content.text(), "trip", "the open note stays open");
    snapshot(&app, "18-pinned");
    let mut again = restart(&folder);
    assert_eq!(listed(&again)[0], "bread");

    // Renamed, locked and back, it stays; and what is locked shows nowhere.
    let bread = |app: &App| app.notes.iter().find(|note| note.pinned).unwrap().place.clone();
    let _ = again.update(Message::AskRename(bread(&again)));
    let _ = again.update(Message::NameInput("Holidays".into()));
    let _ = again.update(Message::Rename);
    assert_eq!(storage::read_pinned(&again.folder).unwrap().first().unwrap(), "Holidays.note.md");
    let _ = again.update(Message::ToggleLock(bread(&again)));
    choose_password(&mut again, "password 123");
    assert_eq!(listed(&again)[0], "Holidays");
    assert!(again.notes.iter().any(|note| note.locked() && note.pinned));
    assert_nothing_in_plain_sight(&folder, &["Holidays"]);
    let locked = bread(&again);
    for pinned in [false, true] {
        let _ = again.update(Message::TogglePin(locked.clone()));
        assert_eq!(again.notes.iter().any(|note| note.pinned), pinned);
    }
    let _ = again.update(Message::ToggleLock(locked));
    assert!(again.notes[0].pinned && !again.notes[0].locked());
    assert!(storage::read_pinned(&again.folder).unwrap().contains("Holidays.note.md"));

    // Another window of the app, and a note that is gone.
    let trip = again.notes.iter().find(|note| note.label() == "trip").unwrap();
    let names = ["gone.md".into(), file_name(trip.place.path())].into();
    storage::save_pinned(&again.folder, &names).unwrap();
    let _ = again.update(Message::Focused);
    assert_eq!(listed(&again)[0], "trip");
    open_menu(&mut again, "trip");
    click(&mut again, &t("unpin"));
    assert!(storage::read_pinned(&again.folder).unwrap().is_empty());

    drop((app, again));
    std::fs::remove_dir_all(&folder).unwrap();
}

/// After some time without using the app the locked notes close, and what was
/// being written is saved.
#[test]
fn locked_notes_lock_again_by_themselves() {
    let (folder, mut app) = test_app("idle");
    new_note(&mut app, Kind::Plain);
    type_text(&mut app, "secret");
    toggle_lock(&mut app);
    choose_password(&mut app, "password 123");
    type_text(&mut app, "!");
    let _ = app.update(Message::AskRename(app.current_place().unwrap()));
    let _ = app.update(Message::Idle(599));
    assert!(app.vault.is_some());
    app.settings.lock_after = 0;
    let _ = app.update(Message::Idle(u64::MAX));
    assert!(app.vault.is_some(), "never");
    let _ = app.update(Message::ChooseLockAfter(minutes(5)));
    let _ = app.update(Message::Idle(300));
    assert!(app.vault.is_none() && app.current.is_none() && app.content.text().is_empty());
    assert!(matches!(app.modal, Modal::None) && app.notes.is_empty() && !app.dirty);
    assert_eq!(app.notice, Some(t_with("locked-by-itself", &[("time", minutes(5))])));
    let vault = Vault::open(&app.vault_file, "password 123").unwrap();
    assert!(vault.text(&vault.note_names()[0]).unwrap().contains('!'));
    std::fs::remove_dir_all(&folder).unwrap();
}

/// Photos pasted, or dropped on the window; those for a locked note never go
/// on the disk in the clear.
#[test]
fn photos_can_be_pasted_and_dropped() {
    let (folder, mut app) = test_app("paste");
    let picture = ::image::RgbImage::from_fn(60, 40, |x, _| ::image::Rgb([x as u8 * 4, 90, 200]));
    let mut png = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut png, ::image::ImageFormat::Png).unwrap();
    let png = png.into_inner();
    let pasted = || Message::Pasted(Found::Photos(vec![Photo::Copied(png.clone().into())]));
    let photos = |app: &App| {
        let files = std::fs::read_dir(app.folder.join("photos"));
        files.map_or(0, Iterator::count)
    };

    // No note, or not a photo: it says so.
    let _ = app.update(pasted());
    assert!(matches!(app.modal, Modal::None) && app.notice == Some(t("no-note-open")));
    new_note(&mut app, Kind::Plain);
    let _ = app.update(Message::PhotoPicked(Some("C:/list.pdf".into())));
    assert!(matches!(app.modal, Modal::None) && app.notice == Some(t("not-a-photo")));

    // One pasted, then two dropped together.
    let _ = app.update(pasted());
    if cfg!(feature = "ocr") {
        assert!(shows(&app, &t("photo-pasted")));
        snapshot(&app, "19-pasted");
        click(&mut app, &t("insert-photo"));
    }
    let copy = app.folder.join("photos/photo.png");
    assert!(std::fs::read(&copy).unwrap() == png, "it isn't as it was");
    let files = ["one.PNG", "two.png"].map(|name| folder.join(name));
    for file in &files {
        std::fs::write(file, &png).unwrap();
        let _ = app.update(Message::PhotoPicked(Some(file.clone())));
    }
    if cfg!(feature = "ocr") {
        assert!(shows(&app, &t_with("photos-chosen", &[("count", "2".into())])));
        click(&mut app, &t("insert-photo"));
    }
    assert_eq!((app.attached.len(), photos(&app)), (3, 3));

    // Under another screen nothing is added.
    let _ = app.update(Message::ShowSettings);
    let _ = app.update(pasted());
    assert!(matches!(app.modal, Modal::Settings { .. }) && app.attached.len() == 3);
    let _ = app.update(Message::CancelModal);

    // Text goes on as before, and can be undone.
    let _ = app.update(Message::Pasted(Found::Text("some text".into())));
    assert_eq!(app.content.text(), "some text");
    let _ = app.update(Message::Undo);
    assert_eq!(app.content.text(), "");

    // In a locked note.
    new_note(&mut app, Kind::Markdown);
    toggle_lock(&mut app);
    choose_password(&mut app, "password 123");
    let _ = app.update(Message::ShowPreview(true));
    let _ = app.update(pasted());
    if cfg!(feature = "ocr") {
        click(&mut app, &t("insert-photo"));
    }
    assert!(app.preview.is_none() && app.content.text().contains("![](photos/photo.png)"));
    autosave(&mut app);
    assert!(app.vault.as_ref().unwrap().get("photos/photo.png") == Some(&png[..]));
    assert_eq!(photos(&app), 3, "a copy in the clear");

    std::fs::remove_dir_all(&folder).unwrap();
}

/// A `.md` file dropped on the window is moved among the notes; a `.txt` one
/// becomes a note of the part that shows.
#[test]
fn dropped_files_become_notes() {
    let (folder, mut app) = test_app("drop");
    let from = folder.join("from");
    let file = |name: &str, bytes: &[u8]| {
        let path = from.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        path
    };
    let drop_file = |app: &mut App, path: &Path| {
        let _ = app.update(Message::Dropped(path.to_path_buf()));
        app.current_place()
    };
    let saved = |app: &App, name: &str| std::fs::read_to_string(app.folder.join(name)).unwrap();
    new_note(&mut app, Kind::Plain);
    type_text(&mut app, "typing");

    // It opens in its part, just as it was, and what was typed is saved.
    let trip = file("Trip.md", b"# Trip\r\n**day**");
    assert_eq!(drop_file(&mut app, &trip), Some(Place::File(app.folder.join("Trip.md"))));
    assert!(app.part == Kind::Markdown && !trip.exists());
    assert_eq!(saved(&app, "Trip.md"), "# Trip\r\n**day**");
    assert_eq!(app.notes.len(), 2);
    let moved = t_with("note-moved", &[("folder", app.folder.display().to_string())]);
    assert!(shows(&app, &moved) && !app.dirty);
    snapshot(&app, "24-dropped");

    // The same name again, with photos: one of them has a name that is taken.
    let trip = file("Trip.md", b"![](photos/a.jpg) ![](photos/gone.jpg)");
    let photo = file("photos/a.jpg", b"new");
    storage::save(&app.folder.join("photos/a.jpg"), "someone else's").unwrap();
    drop_file(&mut app, &trip);
    assert_eq!(saved(&app, "Trip 2.md"), "![](photos/a-2.jpg) ![](photos/gone.jpg)");
    assert_eq!(saved(&app, "photos/a-2.jpg"), "new");
    assert_eq!(saved(&app, "photos/a.jpg"), "someone else's");
    assert!(!trip.exists() && photo.exists(), "other files may use the photo");

    // Text: in the Markdown part as it is, in the other one what it shows.
    let list = file("List.TXT", b"**perch\xe9**\r\n# milk");
    drop_file(&mut app, &list);
    assert_eq!(saved(&app, "List.md"), "**perché**\r\n# milk");
    let _ = app.update(Message::ShowPart(Kind::Plain));
    let list = file("List.txt", "**perché**\r\n# milk".as_bytes());
    drop_file(&mut app, &list);
    assert!(app.part == Kind::Plain && !list.exists());
    assert_eq!(app.content.text(), "**perché**\n# milk");
    assert_eq!(saved(&app, "List.note.md"), "\\*\\*perché\\*\\*  \n\\# milk  ");

    // Not text, one of the notes, not a note: nothing moves.
    let count = app.notes.len();
    let picture = file("picture.txt", b"\x89PNG\0\0");
    drop_file(&mut app, &picture);
    assert!(picture.exists() && app.notice.as_ref().unwrap().contains(&t("not-text")));
    let old = app.folder.join("Trip.md");
    assert_eq!(drop_file(&mut app, &old), Some(Place::File(old.clone())));
    assert!(old.exists());
    let pdf = file("list.pdf", b"x");
    drop_file(&mut app, &pdf);
    assert!(pdf.exists() && app.notice == Some(t("not-a-photo")));
    // Nor under another screen.
    let later = file("Later.md", b"x");
    let _ = app.update(Message::ShowSettings);
    drop_file(&mut app, &later);
    assert!(later.exists() && app.notes.len() == count);
    std::fs::remove_dir_all(&folder).unwrap();
}

/// The search finds what the photos show. The caption of a photo goes where the
/// photo goes: in the clear, in the encrypted file or away.
#[test]
fn photos_are_found_by_what_they_show() {
    let (folder, mut app) = test_app("captions");
    let photo = Path::new("tests/fixtures/ocr-clean.png");
    let file = app.folder.join(".captions");
    let search = |app: &mut App, words: &str| {
        let _ = app.update(Message::SearchInput(words.to_owned()));
        app.notes.iter().filter(|note| note.found).count()
    };
    // As the app does in the background.
    let describe = |app: &mut App, locked, text: &str| {
        let link = app.photo_links().remove(0);
        let size = std::fs::metadata(photo).unwrap().len();
        let caption = Caption {
            stamp: if locked { size.to_string() } else { "old".to_owned() },
            things: vec!["receipt".to_owned()],
            text: text.to_owned(),
        };
        app.describing = true;
        let _ = app.update(Message::Described { locked, link, caption: Ok(caption) });
        assert!(!app.describing);
    };

    new_note(&mut app, Kind::Markdown);
    type_text(&mut app, "Something else");
    new_note(&mut app, Kind::Plain);
    insert_photo(&mut app, photo);
    describe(&mut app, false, "Bagno Perla 12,50");
    assert_eq!(search(&mut app, "perla"), 0, "it's off");
    app.settings.captions = true;
    assert_eq!(search(&mut app, "PERLA scontrino"), 1);
    snapshot(&app, "20-found-in-photo");
    assert_eq!(search(&mut app, "perla cane"), 0);
    let link = app.attached[0].clone();
    let _ = app.update(Message::ShowPhoto(link.clone()));
    assert!(shows(&app, &app.caption_text(&link).unwrap()));
    snapshot(&app, "21-caption");
    let _ = app.update(Message::CancelModal);
    #[cfg(feature = "ocr")]
    {
        let _ = app.describe_next();
        assert_eq!(app.photos_left, 1, "the caption was about another photo");
    }

    // Not the open note, and after a restart.
    let _ = app.update(Message::ShowPart(Kind::Markdown));
    assert_eq!(search(&mut app, "perla"), 1);
    drop(app);
    let mut app = restart(&folder);
    app.settings.captions = true;
    let _ = app.update(Message::ShowPart(Kind::Plain));
    assert_eq!(search(&mut app, "perla"), 1);

    toggle_lock(&mut app);
    choose_password(&mut app, "password 123");
    assert_eq!(std::fs::read(&file).unwrap(), b"", "what the photo says is still there");
    assert_eq!(search(&mut app, "perla"), 0);
    describe(&mut app, true, "Bagno Perla 12,50");
    assert_eq!(search(&mut app, "perla"), 1);
    assert_nothing_in_plain_sight(&folder, &["Perla", "receipt"]);
    let _ = app.update(Message::LockSession);
    assert!(app.locked_captions.is_empty());
    let _ = app.update(Message::ShowUnlock);
    unlock(&mut app, "password 123");
    assert_eq!(search(&mut app, "perla"), 1);
    #[cfg(feature = "ocr")]
    assert_eq!(app.photos_left, 0);

    // One that comes when the notes are closed is about nothing any more, and
    // after a failure the app waits.
    let _ = app.update(Message::LockSession);
    let late = |caption| Message::Described { locked: true, link: link.clone(), caption };
    let _ = app.update(late(Ok(Caption::default())));
    assert!(app.locked_captions.is_empty() && app.captions.is_empty());
    app.describing = true;
    let _ = app.update(late(Err("no model".to_owned())));
    assert!(app.describing && app.notice.as_ref().unwrap().contains("no model"));
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn the_link_under_the_cursor_is_known() {
    let (folder, mut app) = test_app("links");
    new_note(&mut app, Kind::Markdown);
    type_text(&mut app, "è https://a.it, [qui](https://b.it) e basta");
    let mut at = |column: usize| {
        app.move_cursor(text_editor::Cursor {
            position: text_editor::Position { line: 0, column },
            selection: None,
        });
        app.link_at_cursor()
    };
    let expected = [None, Some("https://a.it"), Some("https://b.it"), None];
    assert_eq!([0, 5, 20, 40].map(&mut at).each_ref().map(Option::as_deref), expected);
    autosave(&mut app);
    std::fs::remove_dir_all(&folder).unwrap();
}

/// The place of the window is kept, and nothing else changes in the settings.
#[test]
fn the_window_is_remembered() {
    let (folder, mut app) = test_app("frame");
    let file = folder.join("settings.txt");
    app.settings_file = Some(file.clone());
    settings::save(&file, &Settings { light: true, ..Settings::default() }).unwrap();
    let frame = Frame::read("10 20 1000 700 maximized");
    let _ = app.update(Message::Quit(None));
    let _ = app.update(Message::Quit(frame));
    assert_eq!(settings::load(&file), Settings { light: true, frame, ..Settings::default() });
    let _ = app.update(Message::ShowSettings);
    assert!(shows(&app, &format!("OpenScribble {}", env!("CARGO_PKG_VERSION"))));
    std::fs::remove_dir_all(&folder).unwrap();
}

/// The light theme, on every kind of screen.
#[test]
fn there_is_a_light_theme() {
    let (folder, mut app) = test_app("light");
    let dark = screen(&app).snapshot(&app.theme()).unwrap();
    let _ = app.update(Message::ChooseTheme(t("theme-light")));
    assert!(app.settings.light);
    let picture = folder.join("light");
    assert!(dark.matches_hash(&picture).unwrap());
    let now = screen(&app).snapshot(&app.theme()).unwrap();
    assert!(!now.matches_hash(&picture).unwrap(), "it looks the same");

    let shot = |app: &App, name: &str| {
        if let Some(folder) = std::env::var_os("NOTES_SNAPSHOTS") {
            let picture = screen(app).snapshot(&app.theme()).unwrap();
            let file = PathBuf::from(folder).join(name);
            let _ = std::fs::remove_file(file.with_file_name(format!("{name}-tiny-skia.png")));
            assert!(picture.matches_image(file).unwrap());
        }
    };
    new_note(&mut app, Kind::Plain);
    click_tool(&mut app, icons::HEADING);
    type_text(&mut app, "Trip\nA ");
    click_tool(&mut app, icons::BOLD);
    type_text(&mut app, "wonderful day\n");
    click_tool(&mut app, icons::CHECKLIST);
    type_text(&mut app, "tickets\npassport");
    let _ = app.update(Message::TogglePin(app.current_place().unwrap()));
    new_note(&mut app, Kind::Plain);
    type_text(&mut app, "milk, tickets");
    let _ = app.update(Message::SearchInput("tickets".into()));
    let _ = app.update(Message::Select(1));
    shot(&app, "20-light");
    let _ = app.update(Message::ShowSettings);
    shot(&app, "20b-light-settings");
    let _ = app.update(Message::CancelModal);
    let _ = app.update(Message::AskDeleteNote(app.current_place().unwrap()));
    shot(&app, "20c-light-delete");
    let _ = app.update(Message::CancelModal);
    new_note(&mut app, Kind::Markdown);
    let text = "# Title\nSome `code` and [a link](https://example.com)\n\n\
        ```\nlet x = 1;\n```\n\n> quote";
    type_text(&mut app, text);
    let _ = app.update(Message::ShowPreview(true));
    shot(&app, "20d-light-preview");
    autosave(&mut app);
    std::fs::remove_dir_all(&folder).unwrap();
}
