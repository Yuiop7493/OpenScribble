//! OpenScribble: a local-first notes app in two parts, plain notes for
//! everybody and a Markdown editor. Files in one folder, a native UI (iced, no
//! web view), autosave, photos, text recognition in photos that runs on this
//! computer (optional), and notes you can lock with a password.

// Release builds on Windows open no console window next to the app.
#![cfg_attr(all(not(debug_assertions), not(test)), windows_subsystem = "windows")]

// Without OCR nothing makes captions, but those of photos that go away do too.
#[cfg_attr(not(feature = "ocr"), allow(dead_code))]
mod backup;
mod captions;
mod clipboard;
mod editor;
mod field;
mod fonts;
mod frame;
mod history;
mod i18n;
mod icons;
mod legacy;
mod links;
#[cfg(feature = "ocr")]
mod ocr;
mod paths;
mod photos;
mod rich;
mod search;
mod settings;
mod shutdown;
mod storage;
mod style;
mod trash;
mod vault;
#[cfg(feature = "ocr")]
mod vision;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use captions::{Caption, Captions};
use clipboard::Found;
use editor::Tool;
use frame::Frame;
use history::{History, Moment};
use i18n::{t, t_with};
use iced::widget::text_editor::{Action, Binding, Edit, KeyPress, Status as FieldStatus};
use iced::widget::{
    Text, button, column, container, hover, image, markdown, mouse_area, opaque, operation,
    pick_list, responsive, row, scrollable, selector, space, stack, text, text_editor, text_input,
    tooltip,
};
use iced::{
    Alignment, Element, Event, Fill, Font, Length, Point, Rectangle, Shrink, Size, Subscription,
    Task, Theme, Vector, event, keyboard, time, window,
};
use icons::icon;
use legacy::OldNote;
use photos::{Photo, Picture};
use rich::Formatting;
use settings::{OcrModel, Settings};
use storage::Kind;
use vault::{OpenError, Vault};

/// How often the open note is written to disk while it changes.
const AUTOSAVE: Duration = Duration::from_secs(7);

/// How often to see if the locked notes have to lock again.
const IDLE_CHECK: Duration = Duration::from_secs(15);

/// When the user last touched the app, as `now` says it. Not in `App`: that
/// takes a message, and then every move of the mouse draws the window again.
static LAST_USE: AtomicU64 = AtomicU64::new(0);

/// Ctrl is down. Not in `App` for the same reason.
static CTRL: AtomicBool = AtomicBool::new(false);

/// Seconds since 1970. An `Instant` stands still on Linux while the computer
/// sleeps.
fn now() -> u64 {
    let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    since.unwrap_or_default().as_secs()
}

/// Photo formats offered by "Add photo".
const PHOTO_TYPES: [&str; 7] = ["jpg", "jpeg", "png", "webp", "bmp", "tif", "tiff"];

/// Shortest password accepted for locked notes.
const MIN_PASSWORD_CHARS: usize = 12;

/// The text of the open note, to put the cursor in it.
const NOTE_FIELD: &str = "note";
/// The first field of the password screens, likewise.
const PASSWORD_FIELD: &str = "password";
const REPEAT_FIELD: &str = "password-repeat";
/// What to look for in the notes.
const SEARCH_FIELD: &str = "search";
/// Where to type the name of a note.
const NAME_FIELD: &str = "name";
/// Where to type the word that confirms the deletion of all locked notes.
const CONFIRM_FIELD: &str = "confirm";

/// Starts the app on the screen that deletes all locked notes. The installer
/// gives it to the Control Panel, for the button "Change".
const REPAIR: &str = "--repair";

/// Typed in the settings, shows their admin part: an app built from source
/// has no button in the Control Panel.
const SECRET_KEYS: &str = "↑↑↓↓←→←→ba";

/// Height of the photos under a plain note.
const PHOTO_HEIGHT: f32 = 140.0;

/// The menu of a note: five buttons.
const MENU: Size = Size::new(180.0, 182.0);

/// The same for the menu of the text of a note.
const TEXT_MENU: Size = Size::new(200.0, 101.0);

fn main() -> iced::Result {
    // By default glibc keeps the memory of big things that are gone: 60 MB
    // after reading the text in two photos.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: called at the start of `main`, before any thread exists.
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 128 * 1024)
    };
    #[cfg(feature = "ocr")]
    ocr::use_app_folder_for_models();
    iced::application(App::new, App::update, App::view)
        .title(App::title)
        .theme(App::theme)
        .settings(app_settings())
        .subscription(App::subscription)
        .window(window_settings(settings::load(&paths::settings_file()).frame))
        .run()
}

/// The fonts built into the app.
fn app_settings() -> iced::Settings {
    iced::Settings {
        fonts: style::FONTS
            .into_iter()
            .chain([icons::FONT_BYTES])
            .map(Into::into)
            .collect(),
        default_font: style::FONT,
        ..iced::Settings::default()
    }
}

/// Place, size and icon of the window; on Linux also the application id, which
/// the desktop matches with `openscribble.desktop` (taskbar icon and name).
fn window_settings(frame: Option<Frame>) -> window::Settings {
    let icon = ::image::load_from_memory(include_bytes!("../assets/openscribble.png"))
        .ok()
        .and_then(|png| {
            let rgba = png.to_rgba8();
            let (width, height) = rgba.dimensions();
            window::icon::from_rgba(rgba.into_raw(), width, height).ok()
        });
    window::Settings {
        icon,
        // The app saves first.
        exit_on_close_request: false,
        #[cfg(target_os = "linux")]
        platform_specific: window::settings::PlatformSpecific {
            application_id: "openscribble".to_owned(),
            ..Default::default()
        },
        ..frame::settings(frame)
    }
}

/// Where a note is kept.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Place {
    /// A file in the notes folder.
    File(PathBuf),
    /// Locked: its name in the vault.
    Vault(String),
}

impl Place {
    fn path(&self) -> &Path {
        match self {
            Place::File(path) => path,
            Place::Vault(name) => Path::new(name),
        }
    }

    fn kind(&self) -> Kind {
        storage::kind(self.path())
    }
}

struct Note {
    place: Place,
    /// First line of the note; `None` while it's empty.
    title: Option<String>,
    /// The line after the title.
    excerpt: Option<String>,
    /// It has the words that are searched, if there are any.
    found: bool,
    /// It's before the others in the list.
    pinned: bool,
}

impl Note {
    fn new(place: Place, text: Option<&str>) -> Self {
        let mut note = Self {
            place,
            title: None,
            excerpt: None,
            found: true,
            pinned: false,
        };
        note.describe(text.unwrap_or_default());
        note
    }

    /// Takes the title and the excerpt from the note's text.
    fn describe(&mut self, text: &str) {
        let kind = self.kind();
        self.title = storage::title_of(text, kind);
        self.excerpt = storage::excerpt_of(text, kind);
    }

    fn locked(&self) -> bool {
        matches!(self.place, Place::Vault(_))
    }

    fn kind(&self) -> Kind {
        self.place.kind()
    }

    /// What the list of notes shows: its name, or its first line.
    fn label(&self) -> String {
        storage::given_name(self.place.path())
            .or_else(|| self.title.clone())
            .unwrap_or_else(|| t("untitled"))
    }

    /// What the list shows under the label: the next line that says more.
    fn under_label(&self) -> Option<&String> {
        let label = self.label();
        let mut lines = [&self.title, &self.excerpt].into_iter().flatten();
        lines.find(|line| **line != label)
    }

    /// A name for a copy of it, without extension.
    fn file_name(&self) -> String {
        storage::file_name_for(&self.label())
            .unwrap_or_else(|| storage::display_name(self.place.path()))
    }
}

enum Status {
    Saved,
    Unsaved,
    Error(String),
}

/// A screen shown over the note.
// Without OCR some screens and messages are never used.
#[cfg_attr(not(feature = "ocr"), allow(dead_code))]
enum Modal {
    None,
    /// Asks for the password of the locked notes, or for that of the notes
    /// locked by version 0.1 to import them.
    Password {
        input: String,
        error: Option<String>,
        busy: bool,
        import: bool,
    },
    /// Asks for a new password, twice: the first one, or another if the
    /// locked notes are open.
    NewPassword {
        first: String,
        second: String,
        error: Option<String>,
        busy: bool,
    },
    /// Photos were picked: put them in the note, or read their text?
    PhotoChoice(Vec<Photo>),
    /// Reading the photos needs a model that isn't downloaded yet.
    ConfirmDownload(Vec<Photo>),
    /// A photo of a plain note (its link), big.
    Photo(String),
    /// What can be done with a note, under its `row` of the list.
    NoteMenu { note: Place, row: Rectangle },
    /// What can be done with the text of the open note, where it was clicked.
    TextMenu(Point),
    /// Asks for the name of a note; `name` is what is typed so far.
    Rename { note: Place, name: String },
    /// Asks for the format to export a note in.
    Export { note: Place, photos: bool },
    /// Asks before deleting a note.
    DeleteNote(Place),
    /// Asks before deleting all locked notes; `typed` is the answer so far.
    DeleteLocked {
        typed: String,
        error: Option<String>,
    },
    /// With the keys pressed since it opened, as `SECRET_KEYS` writes them, if
    /// the list of the fonts is open, and why one wasn't imported.
    Settings {
        keys: String,
        fonts: bool,
        error: Option<String>,
    },
}

/// What to do once the locked notes are open.
#[derive(Debug, Clone)]
enum AfterUnlock {
    Lock(Place),
    ImportOld,
}

struct App {
    folder: PathBuf,
    /// The encrypted file with the locked notes.
    vault_file: PathBuf,
    /// The part of the app that shows: plain notes or Markdown.
    part: Kind,
    /// The note to open again when the other part shows.
    other_part: Option<Place>,
    /// The notes of both parts: the files in the notes folder, then the
    /// locked notes if they are open.
    notes: Vec<Note>,
    /// The files of the pinned notes as they are written on the disk.
    pins: BTreeSet<String>,
    current: Option<usize>,
    /// The words to look for; only the notes that have them are listed.
    search: String,
    content: text_editor::Content,
    /// How the text of the open note looks if it's a plain one.
    formatting: Formatting,
    /// What was written in the open note since it was opened.
    history: History,
    /// What was copied last, if it was in a plain note.
    copied: Option<rich::Copied>,
    /// The photos of the open note if it's a plain one (their links).
    attached: Vec<String>,
    /// The photos of the open note loaded so far, by link.
    pictures: HashMap<String, Picture>,
    /// Those of all the photos in the notes folder.
    captions: Captions,
    /// Those of the photos of locked notes, while they are open.
    locked_captions: Captions,
    /// A photo is getting its caption. Also once that failed: it would fail
    /// again.
    describing: bool,
    /// How many photos have no caption yet.
    #[cfg_attr(not(feature = "ocr"), allow(dead_code))]
    photos_left: usize,
    /// The finished page of the open Markdown note, shown instead of the text.
    preview: Option<Vec<markdown::Item>>,
    /// The Markdown of the open note as last read or written.
    on_disk: String,
    /// What the file of the open note had in it then, to notice if another
    /// program writes there too. `None` for a locked note.
    file_text: Option<String>,
    /// The open note isn't like that any more.
    dirty: bool,
    status: Status,
    /// Shown after the save status, e.g. "Reading the text in the photo…".
    notice: Option<String>,
    /// The note that waits for the text of a photo.
    reading_photo: Option<Place>,
    close_requested: bool,
    /// True once there is a file of locked notes, so its password is chosen.
    has_vault: bool,
    /// The locked notes; `None` until the password is typed.
    vault: Option<Vault>,
    /// There are notes locked by version 0.1 to import.
    old_notes: bool,
    modal: Modal,
    after_unlock: Option<AfterUnlock>,
    settings: Settings,
    /// Where the settings are saved; `None` in tests.
    settings_file: Option<PathBuf>,
    downloading: bool,
    /// Inno Setup installed the app.
    installed: bool,
    /// The window has the size for the screen.
    fitted: bool,
}

#[derive(Debug, Clone)]
#[cfg_attr(not(feature = "ocr"), allow(dead_code))]
enum Message {
    ShowPart(Kind),
    Select(usize),
    NewNote,
    FocusSearch,
    SearchInput(String),
    /// Goes to the next words found in the open note.
    SearchNext,
    Edit(Action),
    Format(Tool),
    Undo,
    Redo,
    ShowPreview(bool),
    /// The photos of the note at this place are loaded.
    PhotosLoaded(Place, Vec<(String, Picture)>),
    ShowPhoto(String),
    RemovePhoto,
    LinkClicked(String),
    Autosave,
    /// The window is there, but nobody sees it yet.
    Opened(window::Id),
    /// The window is in front again: other programs may have changed the files.
    Focused,
    CloseRequested,
    /// With the place of the window, to keep it for the next time.
    Quit(Option<Frame>),
    /// A right click on the text: where in the window, and in the text.
    ShowTextMenu(Point, Point),
    /// The selected text is about to be copied: remembers how it looks.
    Remember,
    Copy,
    Paste,
    Pasted(Found),
    PastePlain,
    AddPhoto,
    PhotoPicked(Option<PathBuf>),
    /// A file dropped on the window.
    Dropped(PathBuf),
    InsertPhoto,
    ExtractText,
    ConfirmDownload,
    PhotoRead(Result<String, String>),
    ShowNoteMenu(usize),
    /// The menu of a note, now that its row of the list was found.
    NoteMenu(Place, Rectangle),
    TogglePin(Place),
    AskRename(Place),
    NameInput(String),
    Rename,
    AskDeleteNote(Place),
    DeleteNote,
    Export(Place),
    /// In a file with this extension.
    ExportAs(&'static str),
    ExportTo {
        note: Place,
        extension: &'static str,
        path: Option<PathBuf>,
    },
    ShowSettings,
    /// By its name in the list of languages.
    ChooseLanguage(String),
    /// By its name, like the language.
    ChooseTheme(String),
    ChooseLockAfter(String),
    /// Opens or closes the list of the fonts.
    ShowFonts,
    /// The font of plain notes, by its name; `None` for the app's.
    ChooseFont(Option<String>),
    ImportFont,
    /// Its name, or why it wasn't; `None` if the user changed idea.
    FontImported(Option<Result<String, String>>),
    KeyPressed(keyboard::Key),
    ChooseModel(OcrModel),
    DownloadModel,
    ModelDownloaded(Result<(), String>),
    DeleteModel,
    ToggleCaptions(bool),
    /// The caption of a photo, by its link.
    Described {
        locked: bool,
        link: String,
        caption: Result<Caption, String>,
    },
    DeleteCaptionModel,
    Backup,
    /// In a new folder in this one; `None` if the user changed idea.
    BackupTo(Option<PathBuf>),
    /// Where it is, or why it isn't.
    BackupMade(Result<PathBuf, String>),
    ToggleLock(Place),
    LockSession,
    /// Nobody has used the app for so many seconds.
    Idle(u64),
    ShowUnlock,
    ChangePassword,
    ImportOldNotes,
    CancelModal,
    PasswordInput(String),
    SecondPasswordInput(String),
    SubmitPassword,
    SubmitNewPassword,
    Unlocked(Result<Vault, OpenError>),
    OldNotesRead(Result<Vec<OldNote>, OpenError>),
    /// A new, empty vault with the password just chosen.
    PasswordReady(Result<Vault, String>),
    AskDeleteLocked,
    ConfirmInput(String),
    DeleteLocked,
}

/// On Linux the desktop can end before the app, and takes its window away.
impl Drop for App {
    fn drop(&mut self) {
        self.save();
    }
}

impl App {
    fn new() -> (Self, Task<Message>) {
        // The notes folder can be given as an argument.
        let (repair, folder): (Vec<_>, Vec<_>) =
            std::env::args_os().skip(1).partition(|a| a == REPAIR);
        let folder = folder
            .first()
            .map_or_else(storage::default_folder, PathBuf::from);
        let file = paths::settings_file();
        let settings = settings::load(&file);
        i18n::init(settings.language.as_deref());
        let (mut app, mut task) = Self::with_folder(folder, paths::vault_file());
        fonts::load(&app.fonts_folder());
        app.fitted = settings.frame.is_some();
        app.settings = settings;
        app.settings_file = Some(file);
        app.installed = paths::installed();
        task = Task::batch([task, app.describe_next()]);
        if !repair.is_empty() {
            task = Task::batch([task, app.update(Message::AskDeleteLocked)]);
        }
        (app, task)
    }

    /// The app on `folder`, with the locked notes in `vault_file` and default
    /// settings that aren't saved.
    fn with_folder(folder: PathBuf, vault_file: PathBuf) -> (Self, Task<Message>) {
        let mut app = Self {
            has_vault: vault_file.exists(),
            old_notes: !legacy::list(&folder).is_empty(),
            folder,
            vault_file,
            part: Kind::Plain,
            other_part: None,
            notes: Vec::new(),
            pins: BTreeSet::new(),
            current: None,
            content: text_editor::Content::new(),
            formatting: Formatting::default(),
            history: History::default(),
            copied: None,
            attached: Vec::new(),
            pictures: HashMap::new(),
            captions: Captions::new(),
            locked_captions: Captions::new(),
            describing: false,
            photos_left: 0,
            preview: None,
            on_disk: String::new(),
            file_text: None,
            search: String::new(),
            dirty: false,
            status: Status::Saved,
            notice: None,
            reading_photo: None,
            close_requested: false,
            vault: None,
            modal: Modal::None,
            after_unlock: None,
            settings: Settings::default(),
            settings_file: None,
            downloading: false,
            installed: false,
            fitted: true,
        };

        let listed =
            std::fs::create_dir_all(&app.folder).and_then(|()| storage::list_notes(&app.folder));
        match listed {
            Ok(paths) => {
                app.notes = paths
                    .into_iter()
                    .map(|path| {
                        let text = storage::read(&path).ok();
                        Note::new(Place::File(path), text.as_deref())
                    })
                    .collect();
                app.read_pins();
                app.tidy_captions();
            }
            Err(error) => app.status = Status::Error(error.to_string()),
        }
        // The note changed last, in its part.
        let mut task = Task::none();
        if let Some(note) = app.notes.first() {
            app.part = note.kind();
            let mut others = app.notes.iter().filter(|note| note.kind() != app.part);
            app.other_part = others.next().map(|note| note.place.clone());
            task = app.open(0);
        }
        (app, task)
    }

    fn title(&self) -> String {
        t("app-title")
    }

    fn theme(&self) -> Theme {
        style::theme(self.settings.light)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        let task = self.handle(message);
        self.save_pins();
        task
    }

    fn handle(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::ShowPart(part) => {
                if self.part == part || !self.save() {
                    return Task::none();
                }
                self.part = part;
                let current = self.current_place();
                let open = std::mem::replace(&mut self.other_part, current);
                self.close_note();
                if let Some(place) = open {
                    return self.open_place(&place);
                }
            }
            Message::Select(index) => {
                if self.current != Some(index)
                    && let Some(index) = self.saved(index)
                {
                    let task = self.open(index);
                    self.go_to_found(true);
                    return task;
                }
            }
            Message::FocusSearch => {
                if matches!(self.modal, Modal::None) {
                    let focus = operation::focus(SEARCH_FIELD);
                    return focus.chain(operation::select_all(SEARCH_FIELD));
                }
            }
            Message::SearchInput(words) => {
                self.search = words;
                self.search_again();
                self.go_to_found(true);
            }
            Message::SearchNext => self.go_to_found(false),
            Message::NewNote => {
                if self.save() {
                    // It doesn't have the words.
                    let _ = self.update(Message::SearchInput(String::new()));
                    let path = storage::new_note_path(&self.folder, &t("untitled"), self.part);
                    match storage::save(&path, "") {
                        Ok(()) => {
                            self.notes.insert(0, Note::new(Place::File(path), None));
                            // Everything moved down one place in the list.
                            if let Some(current) = self.current.as_mut() {
                                *current += 1;
                            }
                            return Task::batch([self.open(0), operation::focus(NOTE_FIELD)]);
                        }
                        Err(error) => self.status = Status::Error(error.to_string()),
                    }
                }
            }
            Message::Edit(action) => {
                let click = matches!(action, Action::Click(_));
                if let Some(index) = self.current
                    && self.perform(action)
                {
                    self.edited(index);
                }
                if click && CTRL.load(Ordering::Relaxed)
                    && let Some(address) = self.link_at_cursor()
                {
                    open_link(&address);
                }
            }
            Message::Format(tool) => {
                if let Some(index) = self.current
                    && self.preview.is_none()
                {
                    let before = self.moment();
                    let changed = match self.part {
                        Kind::Plain => self.formatting.apply(&mut self.content, tool),
                        Kind::Markdown => {
                            editor::apply(&mut self.content, tool);
                            true
                        }
                    };
                    if changed {
                        self.history.keep_alone(before);
                        self.edited(index);
                    }
                    // The click on the button took the cursor away.
                    return operation::focus(NOTE_FIELD);
                }
            }
            Message::Undo => return self.undo(true),
            Message::Redo => return self.undo(false),
            Message::ShowPreview(true) => {
                if self.preview.is_none() {
                    self.preview = Some(markdown::parse(&self.content.text()).collect());
                    return self.load_pictures();
                }
            }
            Message::ShowPreview(false) => self.preview = None,
            Message::PhotosLoaded(place, loaded) => {
                // Another note can have the same links to other photos.
                if self.current_place() == Some(place) {
                    self.pictures.extend(loaded);
                }
            }
            Message::ShowPhoto(link) => self.modal = Modal::Photo(link),
            Message::RemovePhoto => {
                if let Modal::Photo(link) = std::mem::replace(&mut self.modal, Modal::None)
                    && let Some(index) = self.current
                {
                    self.attached.retain(|other| *other != link);
                    self.edited(index);
                    // The photo itself only goes once the note is saved
                    // without it.
                    if self.save()
                        && let Err(error) = self.delete_photo(&link)
                    {
                        self.status = Status::Error(error);
                    }
                }
            }
            Message::LinkClicked(url) => open_link(&url),
            Message::Autosave => {
                self.save();
            }
            Message::Opened(id) => {
                let placed = match self.settings.frame {
                    Some(frame) => frame::put(id, frame),
                    None => fit(id),
                };
                return placed.chain(frame::show(id));
            }
            Message::Focused => {
                // On Wayland a window has no screen before it shows.
                let fitted = std::mem::replace(&mut self.fitted, true);
                let fit = if fitted { Task::none() } else { window::latest().and_then(fit) };
                return Task::batch([fit, self.look_again(), self.describe_next()]);
            }
            Message::CloseRequested => {
                // If saving fails, stay open so the error shows; closing again quits anyway.
                if self.save() || self.close_requested {
                    let before = self.settings.frame;
                    let seen = window::latest().and_then(move |id| frame::of(id, before));
                    let seen = seen.map(|frame| Message::Quit(Some(frame)));
                    // Without a window nobody says where it is.
                    return seen.chain(Task::done(Message::Quit(None)));
                }
                self.close_requested = true;
            }
            Message::Quit(frame) => {
                if let (Some(_), Some(file)) = (frame, &self.settings_file) {
                    // Only this one: another window of the app may have changed the others.
                    let settings = Settings { frame, ..settings::load(file) };
                    let _ = settings::save(file, &settings);
                }
                return iced::exit();
            }
            Message::AddPhoto => {
                let pick = |dialog| Task::perform(pick_photo(dialog), Message::PhotoPicked);
                return file_dialog().then(pick);
            }
            Message::PhotoPicked(None) => {}
            Message::PhotoPicked(Some(path)) => return self.add_photos(vec![Photo::File(path)]),
            Message::Dropped(path) if storage::is_note(&path) => return self.import_note(&path),
            Message::Dropped(path) => return self.update(Message::PhotoPicked(Some(path))),
            Message::ShowTextMenu(at, inside) => {
                if self.current.is_none() || !matches!(self.modal, Modal::None) {
                    return Task::none();
                }
                if !self.has_selection() {
                    // Not a click like the others: it doesn't tick a box.
                    self.content.perform(Action::Click(inside));
                    if self.part == Kind::Plain {
                        self.formatting.moved(&self.content);
                    }
                }
                self.modal = Modal::TextMenu(at);
            }
            Message::Remember => {
                self.copied = match self.part {
                    Kind::Plain => self.formatting.copy(&mut self.content),
                    Kind::Markdown => None,
                };
            }
            Message::Copy => {
                self.modal = Modal::None;
                let _ = self.update(Message::Remember);
                let text = self.content.selection().unwrap_or_default();
                let focus = operation::focus(NOTE_FIELD);
                return Task::batch([iced::clipboard::write(text), focus]);
            }
            Message::Paste => {
                self.modal = Modal::None;
                let focus = operation::focus(NOTE_FIELD);
                return Task::batch([clipboard::read().map(Message::Pasted), focus]);
            }
            Message::PastePlain => {
                self.modal = Modal::None;
                let paste = clipboard::read_text().and_then(|text| {
                    let paste = Edit::Paste(Arc::new(text));
                    Task::done(Message::Edit(Action::Edit(paste)))
                });
                return Task::batch([paste, operation::focus(NOTE_FIELD)]);
            }
            Message::Pasted(Found::Text(text)) => self.paste(text),
            Message::Pasted(Found::Photos(photos)) => return self.add_photos(photos),
            Message::Pasted(Found::Problem(why)) => {
                self.notice = Some(format!("{}: {why}", t("error")));
            }
            Message::InsertPhoto => {
                if let Modal::PhotoChoice(photos) = std::mem::replace(&mut self.modal, Modal::None)
                {
                    return self.insert_photos(&photos);
                }
            }
            Message::ExtractText => {
                if let Modal::PhotoChoice(photos) = std::mem::replace(&mut self.modal, Modal::None)
                {
                    return self.read_photos(photos);
                }
            }
            Message::ConfirmDownload => {
                if let Modal::ConfirmDownload(photos) =
                    std::mem::replace(&mut self.modal, Modal::None)
                {
                    return self.start_reading(photos);
                }
            }
            Message::PhotoRead(text) => {
                let Some(note) = self.reading_photo.take() else {
                    return Task::none();
                };
                match text {
                    Ok(text) if text.trim().is_empty() => {
                        self.notice = Some(t("no-text-found"));
                    }
                    Ok(text) => {
                        self.notice = None;
                        self.add_to_note(&note, &format!("{}\n", text.trim()));
                    }
                    Err(error) => self.notice = Some(format!("{}: {error}", t("error"))),
                }
            }
            Message::ShowNoteMenu(index) => {
                if let Some(index) = self.saved(index) {
                    let note = self.notes[index].place.clone();
                    return selector::find(row_id(index)).and_then(move |row| {
                        let show = |row| Task::done(Message::NoteMenu(note.clone(), row));
                        row.visible_bounds().map_or_else(Task::none, show)
                    });
                }
            }
            Message::NoteMenu(note, row) => self.modal = Modal::NoteMenu { note, row },
            Message::TogglePin(note) => {
                self.modal = Modal::None;
                if let Err(error) = self.toggle_pin(&note) {
                    self.status = Status::Error(error);
                }
            }
            Message::AskRename(note) => {
                let name = storage::given_name(note.path()).unwrap_or_default();
                self.modal = Modal::Rename { note, name };
                return operation::focus(NAME_FIELD).chain(operation::select_all(NAME_FIELD));
            }
            Message::NameInput(value) => {
                if let Modal::Rename { name, .. } = &mut self.modal {
                    *name = value;
                }
            }
            Message::Rename => {
                if let Modal::Rename { note, name } =
                    std::mem::replace(&mut self.modal, Modal::None)
                {
                    if let Err(error) = self.rename_note(&note, &name) {
                        self.status = Status::Error(error);
                    }
                    // Those on their way are for the old name.
                    return self.load_pictures();
                }
            }
            Message::AskDeleteNote(note) => self.modal = Modal::DeleteNote(note),
            Message::DeleteNote => {
                if let Modal::DeleteNote(note) = std::mem::replace(&mut self.modal, Modal::None) {
                    self.delete_note(&note);
                }
            }
            Message::Export(note) => {
                self.modal = Modal::None;
                let index = self.position(&note).and_then(|index| self.saved(index));
                if let Some(index) = index {
                    let note = self.notes[index].place.clone();
                    match self.read_note(&note) {
                        Ok(text) => {
                            let photos = match note.kind() {
                                Kind::Plain => storage::split_photos(&text, Kind::Plain).1,
                                Kind::Markdown => storage::photo_links(&text),
                            };
                            let photos = !photos.is_empty();
                            self.modal = Modal::Export { note, photos };
                        }
                        Err(error) => self.status = Status::Error(error),
                    }
                }
            }
            Message::ExportAs(extension) => {
                if let Modal::Export { note, .. } = std::mem::replace(&mut self.modal, Modal::None)
                    && let Some(index) = self.position(&note)
                {
                    let name = format!("{}.{extension}", self.notes[index].file_name());
                    let to = move |path| Message::ExportTo {
                        note,
                        extension,
                        path,
                    };
                    return file_dialog().then(move |dialog| {
                        Task::perform(pick_copy(dialog, name.clone(), extension), to.clone())
                    });
                }
            }
            Message::ExportTo { path: None, .. } => {}
            Message::ExportTo {
                note,
                extension,
                path: Some(path),
            } => match self.export(&note, extension, &path) {
                Ok(()) => {
                    let path = path.display().to_string();
                    self.notice = Some(t_with("exported", &[("path", path)]));
                }
                Err(error) => self.status = Status::Error(error),
            },
            Message::ShowSettings => {
                self.modal = Modal::Settings {
                    keys: String::new(),
                    fonts: false,
                    error: None,
                };
            }
            Message::ChooseLanguage(name) => {
                if let Some((language, _)) = i18n::languages().find(|(_, other)| *other == name) {
                    i18n::choose(language);
                    self.settings.language = Some(language.to_owned());
                    self.save_settings();
                }
            }
            Message::ChooseTheme(name) => {
                self.settings.light = name == t("theme-light");
                self.save_settings();
            }
            Message::ChooseLockAfter(name) => {
                let chosen = settings::LOCK_AFTER.into_iter().find(|m| minutes(*m) == name);
                self.settings.lock_after = chosen.unwrap_or(self.settings.lock_after);
                self.save_settings();
            }
            Message::ShowFonts => {
                if let Modal::Settings { fonts, .. } = &mut self.modal {
                    *fonts = !*fonts;
                }
            }
            Message::ChooseFont(name) => self.choose_font(name),
            Message::ImportFont => {
                let folder = self.fonts_folder();
                return file_dialog().then(move |dialog| {
                    Task::perform(import_font(dialog, folder.clone()), Message::FontImported)
                });
            }
            Message::FontImported(None) => {}
            Message::FontImported(Some(Ok(name))) => self.choose_font(Some(name)),
            Message::FontImported(Some(Err(why))) => {
                if let Modal::Settings { error, .. } = &mut self.modal {
                    *error = Some(why);
                }
            }
            Message::KeyPressed(key) => {
                if let Modal::Settings { keys, .. } = &mut self.modal {
                    keys.extend(secret_key(&key));
                }
            }
            Message::ChooseModel(model) => {
                self.settings.ocr_model = model;
                self.save_settings();
                return self.describe_next();
            }
            Message::DownloadModel => return self.download_model(),
            Message::ModelDownloaded(result) => {
                self.downloading = false;
                self.notice = Some(match result {
                    Ok(()) => t("model-downloaded"),
                    Err(error) => format!("{}: {error}", t("error")),
                });
                return self.describe_next();
            }
            Message::DeleteModel => self.delete_model(),
            Message::ToggleCaptions(on) => {
                self.settings.captions = on;
                self.save_settings();
                self.search_again();
                // Whatever went wrong, it can try again.
                self.describing = false;
                return self.download_for_captions();
            }
            Message::Described { locked, link, caption } => {
                let new = |caption| Captions::from([(link, caption)]);
                match caption.and_then(|caption| self.add_captions(locked, new(caption))) {
                    Ok(()) => {
                        self.describing = false;
                        self.search_again();
                        return self.describe_next();
                    }
                    Err(error) => self.notice = Some(format!("{}: {error}", t("error"))),
                }
            }
            Message::DeleteCaptionModel => self.delete_caption_model(),
            Message::Backup => {
                return file_dialog().then(|dialog| {
                    Task::perform(pick_backup_place(dialog), Message::BackupTo)
                });
            }
            Message::BackupTo(None) => {}
            Message::BackupTo(Some(place)) => {
                // The line under the note says how it goes.
                self.modal = Modal::None;
                if self.save() {
                    self.notice = Some(t("backup-working"));
                    let (notes, vault) = (self.folder.clone(), self.vault_file.clone());
                    let make = move || {
                        backup::make(&notes, &vault, &place).map_err(|error| error.to_string())
                    };
                    return Task::perform(blocking(make), Message::BackupMade);
                }
            }
            Message::BackupMade(result) => {
                self.notice = Some(match result {
                    Ok(path) => t_with("backup-done", &[("path", path.display().to_string())]),
                    Err(error) => format!("{}: {error}", t("backup-failed")),
                });
            }
            Message::ToggleLock(note) => {
                self.modal = Modal::None;
                let index = self.position(&note).and_then(|index| self.saved(index));
                let Some(index) = index else {
                    return Task::none();
                };
                match self.vault.clone() {
                    Some(vault) if self.notes[index].locked() => self.remove_lock(index, vault),
                    Some(vault) => self.lock(index, vault),
                    None => {
                        let note = self.notes[index].place.clone();
                        return self.open_vault_then(AfterUnlock::Lock(note));
                    }
                }
                return Task::batch([self.load_pictures(), self.describe_next()]);
            }
            Message::LockSession => {
                if self.save() {
                    self.close_vault();
                    // It could have the name of a locked note.
                    if self.reading_photo.is_none() {
                        self.notice = None;
                    }
                }
            }
            Message::Idle(seconds) => {
                let after = self.settings.lock_after;
                if self.vault.is_some() && after > 0 && seconds >= after * 60 {
                    // It could be about a locked note.
                    self.modal = Modal::None;
                    self.after_unlock = None;
                    let task = self.update(Message::LockSession);
                    if self.vault.is_none() && self.reading_photo.is_none() {
                        let time = [("time", minutes(after))];
                        self.notice = Some(t_with("locked-by-itself", &time));
                    }
                    return task;
                }
            }
            Message::ShowUnlock => return self.ask_password(false),
            Message::ChangePassword => return self.ask_new_password(),
            Message::ImportOldNotes => {
                if !self.save() {
                    return Task::none();
                }
                if self.vault.is_none() {
                    return self.open_vault_then(AfterUnlock::ImportOld);
                }
                return self.ask_password(true);
            }
            Message::CancelModal => {
                self.modal = Modal::None;
                self.after_unlock = None;
            }
            Message::PasswordInput(value) => match &mut self.modal {
                Modal::Password { input, error, .. }
                | Modal::NewPassword {
                    first: input,
                    error,
                    ..
                } => {
                    *input = value;
                    *error = None;
                }
                _ => {}
            },
            Message::SecondPasswordInput(value) => {
                if let Modal::NewPassword { second, error, .. } = &mut self.modal {
                    *second = value;
                    *error = None;
                }
            }
            Message::SubmitPassword => {
                if let Modal::Password {
                    input,
                    busy,
                    import,
                    ..
                } = &mut self.modal
                    && !*busy
                    && !input.is_empty()
                {
                    *busy = true;
                    let secret = input.clone();
                    if *import {
                        let folder = self.folder.clone();
                        return Task::perform(
                            blocking(move || legacy::read(&folder, &secret)),
                            Message::OldNotesRead,
                        );
                    }
                    let file = self.vault_file.clone();
                    return Task::perform(
                        blocking(move || Vault::open(&file, &secret)),
                        Message::Unlocked,
                    );
                }
            }
            // An answer that comes after "Cancel" doesn't count.
            Message::Unlocked(_) | Message::OldNotesRead(_) | Message::PasswordReady(_)
                if !self.waiting() => {}
            Message::Unlocked(Ok(vault)) => {
                self.vault = Some(vault);
                self.modal = Modal::None;
                self.list_locked(self.current_place());
                return Task::batch([self.run_after_unlock(), self.describe_next()]);
            }
            Message::OldNotesRead(Ok(notes)) => self.import_old(&notes),
            Message::Unlocked(Err(failure)) => {
                self.show_failure(match failure {
                    OpenError::WrongPassword => t("wrong-password"),
                    OpenError::Other(message) => message,
                });
                return operation::focus(PASSWORD_FIELD);
            }
            Message::OldNotesRead(Err(failure)) => {
                self.show_failure(match failure {
                    OpenError::WrongPassword => t("wrong-old-password"),
                    OpenError::Other(message) => message,
                });
                return operation::focus(PASSWORD_FIELD);
            }
            Message::SubmitNewPassword => {
                if let Modal::NewPassword {
                    first,
                    second,
                    error,
                    busy,
                } = &mut self.modal
                    && !*busy
                {
                    if first.chars().count() < MIN_PASSWORD_CHARS {
                        *error = Some(t("password-too-short"));
                        return Task::none();
                    }
                    if first != second {
                        *error = Some(t("passwords-differ"));
                        return Task::none();
                    }
                    *busy = true;
                    let (file, password) = (self.vault_file.clone(), first.clone());
                    return Task::perform(
                        blocking(move || Vault::create(&file, &password)),
                        Message::PasswordReady,
                    );
                }
            }
            Message::PasswordReady(Err(message)) => self.show_failure(message),
            Message::PasswordReady(Ok(fresh)) => {
                if let Some(vault) = &mut self.vault {
                    if let Err(message) = vault.set_password(&fresh) {
                        self.show_failure(message);
                        return Task::none();
                    }
                    self.has_vault = true;
                    self.notice = Some(t("password-saved"));
                } else {
                    self.vault = Some(fresh);
                }
                self.modal = Modal::None;
                return self.run_after_unlock();
            }
            Message::AskDeleteLocked => {
                self.modal = Modal::DeleteLocked {
                    typed: String::new(),
                    error: None,
                };
                return operation::focus(CONFIRM_FIELD);
            }
            Message::ConfirmInput(value) => {
                if let Modal::DeleteLocked { typed, error } = &mut self.modal {
                    *typed = value;
                    *error = None;
                }
            }
            Message::DeleteLocked => {
                if let Modal::DeleteLocked { typed, .. } = &self.modal
                    && confirmed(typed)
                {
                    let deleted = self.delete_locked();
                    if let Modal::DeleteLocked { error, .. } = &mut self.modal
                        && let Err(failure) = deleted
                    {
                        *error = Some(failure.to_string());
                    } else {
                        self.modal = Modal::None;
                        self.notice = Some(t("locked-deleted"));
                    }
                }
            }
        }
        Task::none()
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut active = vec![
            window::close_requests().map(|_| Message::CloseRequested),
            // The next window could be another program that opens the note.
            event::listen_with(|event, _, id| {
                if !matches!(event, Event::Window(_)) {
                    LAST_USE.store(now(), Ordering::Relaxed);
                }
                match event {
                    Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => {
                        CTRL.store(modifiers.command(), Ordering::Relaxed);
                        None
                    }
                    Event::Window(window::Event::Opened { .. }) => Some(Message::Opened(id)),
                    Event::Window(window::Event::Unfocused) => Some(Message::Autosave),
                    Event::Window(window::Event::Focused) => Some(Message::Focused),
                    Event::Window(window::Event::FileDropped(path)) => {
                        Some(Message::Dropped(path))
                    }
                    Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) => {
                        match key.as_ref() {
                            keyboard::Key::Character("f" | "F")
                                if modifiers.command() && !modifiers.alt() =>
                            {
                                Some(Message::FocusSearch)
                            }
                            keyboard::Key::Named(keyboard::key::Named::F3) => {
                                Some(Message::SearchNext)
                            }
                            _ => None,
                        }
                    }
                    _ => None,
                }
            }),
            shutdown::warnings(),
        ];
        if self.dirty {
            // It starts with the first change: an idle app does nothing.
            active.push(time::every(AUTOSAVE).map(|_| Message::Autosave));
        }
        if self.vault.is_some() && self.settings.lock_after > 0 {
            let idle = |_| Message::Idle(now().saturating_sub(LAST_USE.load(Ordering::Relaxed)));
            active.push(time::every(IDLE_CHECK).map(idle));
        }
        if matches!(self.modal, Modal::Settings { .. }) {
            active.push(keyboard::listen().filter_map(|event| match event {
                keyboard::Event::KeyPressed { key, .. } => Some(Message::KeyPressed(key)),
                _ => None,
            }));
        }
        Subscription::batch(active)
    }

    fn view(&self) -> Element<'_, Message> {
        let page = row![
            container(self.sidebar())
                .width(270)
                .height(Fill)
                .style(style::sidebar),
            container(space()).width(1).height(Fill).style(style::divider),
            self.note_area(),
        ];
        let mut layers = stack![page];
        if let Modal::NoteMenu { note, row } = &self.modal {
            layers = layers.push(self.note_menu(note, *row));
        } else if let Modal::TextMenu(at) = self.modal {
            layers = layers.push(self.text_menu(at));
        } else if let Some(form) = self.modal_view() {
            let form = container(form).padding([16, 24]);
            // A photo gets smaller to fit in the window, the rest scrolls.
            let (form, width): (Element<_>, _) = match self.modal {
                Modal::Photo(_) => (form.into(), 1000),
                _ => (scroll(form).into(), 480),
            };
            // This padding keeps the scrollbar off the round corners.
            let card = container(form)
                .padding([8, 0])
                .max_width(width)
                .style(style::card);
            layers = layers.push(opaque(
                container(card)
                    .center(Fill)
                    .padding(20)
                    .style(style::backdrop),
            ));
        }
        layers.into()
    }

    /// The two parts of the app and the notes of the open one, with the
    /// buttons for new and for locked notes.
    fn sidebar(&self) -> Element<'_, Message> {
        let new = button(icon(icons::PLUS))
            .style(style::primary)
            .padding([7, 9])
            .on_press(Message::NewNote);
        let new_hint = match self.part {
            Kind::Plain => "new-note",
            Kind::Markdown => "new-markdown",
        };
        let header = row![
            icon(icons::NOTEBOOK).size(18).style(style::accent_text),
            text(t("app-title"))
                .font(style::SEMIBOLD)
                .size(15)
                .width(Fill),
            hinted(new, t(new_hint)),
            icon_button(
                icon(icons::SETTINGS),
                t("settings"),
                Some(Message::ShowSettings)
            ),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        let part = |glyph, label, part| {
            let show = Message::ShowPart(part);
            segment(glyph, t(label), self.part == part, Fill, show)
        };
        let parts = container(row![
            part(icons::FILE_TEXT, "part-plain", Kind::Plain),
            part(icons::CODE, "part-markdown", Kind::Markdown),
        ])
        .padding(3)
        .style(style::switch);

        let mut list = column![].spacing(2);
        let listed = self.notes.iter().enumerate();
        let listed = listed.filter(|(_, note)| note.kind() == self.part && note.found);
        let mut any_pinned = false;
        for title in ["pinned-section", "others-section", "lock-section"] {
            let here = listed.clone().filter(|(_, note)| match title {
                "pinned-section" => note.pinned,
                "lock-section" => !note.pinned && note.locked(),
                _ => !note.pinned && !note.locked(),
            });
            for (nth, (index, note)) in here.enumerate() {
                any_pinned |= note.pinned;
                if nth == 0 && (any_pinned || note.locked()) {
                    let above = if note.pinned { 2 } else { 14 };
                    let title = text(t(title)).size(12).style(style::muted_text);
                    let title = container(title);
                    list = list.push(title.padding(iced::padding::top(above).bottom(4).left(12)));
                }
                list = list.push(note_row(index, note, self.current == Some(index)));
            }
        }

        if !self.searched().is_empty() {
            let found = |part| {
                let notes = self.notes.iter();
                notes.filter(|note| note.kind() == part && note.found).count()
            };
            let (here, there) = match self.part {
                Kind::Plain => (found(Kind::Plain), found(Kind::Markdown)),
                Kind::Markdown => (found(Kind::Markdown), found(Kind::Plain)),
            };
            let there = [("count", there.to_string())];
            let hint = match self.part {
                Kind::Plain => t_with("found-in-markdown", &there),
                Kind::Markdown => t_with("found-in-plain", &there),
            };
            let nothing = (here == 0).then(|| hint_text(t("nothing-found")));
            let there = (there[0].1 != "0").then(|| hint_text(hint));
            let hints = column![].push(nothing).push(there).spacing(6);
            list = list.push(container(hints).padding([8, 12]));
        }

        let mut sidebar = column![header, parts, self.search_field(), scroll(list).height(Fill)]
            .spacing(12)
            .padding(12);
        if self.old_notes {
            sidebar = sidebar.push(wide_button(
                icons::KEY,
                t("import-old"),
                Message::ImportOldNotes,
            ));
        }
        if self.vault.is_some() {
            sidebar = sidebar.push(
                row![
                    wide_button(icons::LOCK, t("lock-now"), Message::LockSession),
                    icon_button(
                        icon(icons::KEY),
                        t("change-password"),
                        Some(Message::ChangePassword)
                    ),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        } else if self.has_vault {
            sidebar = sidebar.push(wide_button(
                icons::LOCK_OPEN,
                t("unlock-notes"),
                Message::ShowUnlock,
            ));
        }
        sidebar.into()
    }

    /// Where to type what to look for, with a button to stop.
    fn search_field(&self) -> Element<'_, Message> {
        let field = text_input(&t("search"), &self.search)
            .id(SEARCH_FIELD)
            .on_input(Message::SearchInput)
            .on_submit(Message::SearchNext)
            .size(13)
            .padding([7, 10])
            .style(style::input);
        let stop = (!self.search.is_empty()).then(|| {
            let stop = Message::SearchInput(String::new());
            icon_button(text("×").size(16).line_height(1.0), t("stop-search"), Some(stop))
        });
        // As high with the button as without it.
        let row = row![field].push(stop).spacing(6);
        row.height(34).align_y(Alignment::Center).into()
    }

    /// The menu of the note in `row` of the list, under it.
    fn note_menu(&self, note: &Place, row: Rectangle) -> Element<'_, Message> {
        let usable = self.reading_photo.is_none();
        let item = |icon: Text<'static>, label, message| {
            let icon = icon.width(16).align_x(Alignment::Center);
            named_button(icon, t(label), usable.then_some(message)).width(Fill)
        };
        let (lock, lock_label) = match note {
            Place::File(_) => (icons::LOCK, "lock-note"),
            Place::Vault(_) => (icons::LOCK_OPEN, "remove-lock"),
        };
        let pinned = self.position(note).is_some_and(|index| self.notes[index].pinned);
        let (pin, pin_label) = if pinned { ("↓", "unpin") } else { ("↑", "pin") };
        // The icon font has no sign for "pin", "export" and "delete".
        let menu = container(column![
            item(text(pin).size(16), pin_label, Message::TogglePin(note.clone())),
            item(icon(icons::PENCIL), "rename", Message::AskRename(note.clone())),
            item(text("↗").size(16), "export", Message::Export(note.clone())),
            item(icon(lock), lock_label, Message::ToggleLock(note.clone())),
            item(text("×").size(16), "delete", Message::AskDeleteNote(note.clone()))
                .style(style::ghost_danger),
        ])
        .width(MENU.width)
        .padding(4)
        .style(style::tooltip);
        // The space above gives way if there isn't enough window under the row.
        let menu = container(column![space().height(Fill), menu])
            .max_height(row.y + row.height + MENU.height)
            .padding(iced::padding::left(row.x + row.width - MENU.width));
        opaque(stack![outside_menu(), menu])
    }

    /// The menu of the text of the open note.
    fn text_menu(&self, at: Point) -> Element<'_, Message> {
        let selected = self.has_selection();
        let menu = responsive(move |window| {
            let item = |label, message: Option<Message>| {
                button(text(t(label)).size(13))
                    .style(style::ghost)
                    .padding([7, 10])
                    .width(Fill)
                    .on_press_maybe(message)
            };
            let menu = container(column![
                item("copy", selected.then_some(Message::Copy)),
                item("paste", Some(Message::Paste)),
                item("paste-plain", Some(Message::PastePlain)),
            ])
            .width(TEXT_MENU.width)
            .padding(4)
            .style(style::tooltip);
            // Near the edges it moves to stay in the window.
            let left = at.x.min(window.width - TEXT_MENU.width).max(0.0);
            let top = at.y.min(window.height - TEXT_MENU.height).max(0.0);
            // A click on "Copy" with nothing to copy doesn't close it.
            container(opaque(menu)).padding(iced::padding::left(left).top(top)).into()
        });
        opaque(stack![outside_menu(), menu])
    }

    /// The open note with its buttons above and the save status below.
    fn note_area(&self) -> Element<'_, Message> {
        let line = || container(space()).width(Fill).height(1).style(style::divider);
        let mut area = column![];
        match self.current {
            Some(_) => {
                area = area
                    .push(self.toolbar())
                    .push(line())
                    .push(self.note_view())
                    .push(line());
            }
            None => {
                let hint = if self.notes.iter().any(|note| note.kind() == self.part) {
                    "no-note-open"
                } else {
                    match self.part {
                        Kind::Plain => "no-notes",
                        Kind::Markdown => "no-markdown",
                    }
                };
                area = area.push(
                    container(
                        column![
                            icon(icons::NOTEBOOK).size(40).style(style::faint_text),
                            text(t(hint)).style(style::muted_text),
                        ]
                        .spacing(16)
                        .align_x(Alignment::Center),
                    )
                    .center(Fill),
                );
            }
        }
        area.push(self.status_line()).into()
    }

    /// The buttons above the note: formatting and photo; for Markdown also the
    /// switch between text and preview.
    fn toolbar(&self) -> Element<'_, Message> {
        let markdown = self.part == Kind::Markdown;
        let editing = self.preview.is_none();
        let mut bar = row![].spacing(2).align_y(Alignment::Center);
        if editing {
            let heading = if markdown { "tool-heading" } else { "tool-title" };
            for (glyph, tool, hint, look) in [
                (icons::BOLD, Tool::Bold, "tool-bold", rich::BOLD),
                (icons::ITALIC, Tool::Italic, "tool-italic", rich::ITALIC),
                (icons::HEADING, Tool::Heading, heading, rich::TITLE),
                (icons::LIST, Tool::List, "tool-list", 0),
                (icons::CHECKLIST, Tool::Checklist, "tool-checklist", 0),
                (icons::CODE, Tool::Code, "tool-code", rich::CODE),
            ] {
                // In a plain note nothing else says that it's on.
                let on = self.formatting.typing & look != 0;
                let glyph = icon(glyph);
                let glyph = if on { glyph.style(style::accent_text) } else { glyph };
                bar = bar.push(icon_button(glyph, t(hint), Some(Message::Format(tool))));
            }
            bar = bar.push(space().width(8));
            for (glyph, back, hint, message) in [
                ("↺", true, "undo", Message::Undo),
                ("↻", false, "redo", Message::Redo),
            ] {
                // The icon font has no sign for them.
                let usable = self.history.can_go(back).then_some(message);
                bar = bar.push(icon_button(text(glyph).size(16), t(hint), usable));
            }
        }
        // A photo goes in the text, not in its preview.
        let usable = editing && self.reading_photo.is_none();
        let (glyph, add) = (icon(icons::PAPERCLIP), usable.then_some(Message::AddPhoto));
        bar = bar.push(space().width(Fill)).push(if markdown {
            icon_button(glyph, t("add-photo"), add)
        } else {
            named_button(glyph, t("add-photo"), add).into()
        });
        if markdown {
            let (edit, preview) = (Message::ShowPreview(false), Message::ShowPreview(true));
            bar = bar.push(space().width(8)).push(
                container(row![
                    segment(icons::PENCIL, t("edit"), editing, Shrink, edit),
                    segment(icons::EYE, t("preview"), !editing, Shrink, preview),
                ])
                .padding(3)
                .style(style::switch),
            );
        }
        // As high without the switch as with it.
        container(bar)
            .padding([0, 12])
            .center_y(52)
            .into()
    }

    /// The open note: its text (with the photos under it in a plain one), or
    /// the finished page of a Markdown note.
    fn note_view(&self) -> Element<'_, Message> {
        if let Some(preview) = &self.preview {
            let mut look = markdown::Style::from_palette(self.theme().palette());
            look.font = style::FONT;
            let colors = style::colors(&self.theme());
            look.inline_code_highlight.background = colors.surface.into();
            look.inline_code_color = colors.text;
            let settings = markdown::Settings {
                h1_size: 28.into(),
                h2_size: 22.into(),
                h3_size: 18.into(),
                h4_size: 16.into(),
                code_size: 14.into(),
                ..markdown::Settings::with_text_size(16, look)
            };
            let viewer = NoteViewer {
                photos: &self.pictures,
                app: self,
            };
            let page = container(markdown::view_with(preview, settings, &viewer))
                .padding([24, 32])
                .width(Fill);
            return scroll(page).height(Fill).into();
        }
        let text = responsive(move |size| self.text_field(size.height));
        let photos = (!self.attached.is_empty()).then(|| self.photo_row());
        column![text].push(photos).height(Fill).into()
    }

    /// The text of the open note, in a field of this height.
    fn text_field(&self, height: f32) -> Element<'_, Message> {
        let (font, size) = match self.part {
            Kind::Plain => (self.note_font(), 16.0),
            Kind::Markdown => (style::CODE, 15.0),
        };
        // Room for whole lines only: iced doesn't cut a line at the edge of the
        // field, and what sticks out stays there when the text scrolls. For the
        // same reason a long word goes on in the next line.
        let rest = (height - 24.0 - 12.0) % (size * 1.6);
        let mut editor = text_editor(&self.content)
            .id(NOTE_FIELD)
            .placeholder(t("placeholder"))
            .key_binding(shortcuts)
            .font(font)
            .size(size)
            .line_height(1.6)
            .wrapping(text::Wrapping::WordOrGlyph)
            .padding(iced::padding::horizontal(32).top(24).bottom(12.0 + rest))
            .height(Fill)
            .style(style::editor);
        // Under a screen the note doesn't take what is typed.
        if matches!(self.modal, Modal::None) {
            editor = editor.on_action(Message::Edit);
        }
        let looks = (self.formatting.looks.clone(), font, self.searched().to_owned());
        let editor = editor.highlight_with::<rich::Painter>(looks, rich::format);
        field::with_mouse(
            editor,
            |lines| Message::Edit(Action::Scroll { lines }),
            |at, inside| Message::ShowTextMenu(at, inside - Vector::new(32.0, 24.0)),
        )
    }

    /// The photos of a plain note, side by side; a click shows one big.
    fn photo_row(&self) -> Element<'_, Message> {
        let photos = self.attached.iter().map(|link| {
            let photo = match self.pictures.get(link) {
                Some(picture) => container(image(picture.small.clone()).height(PHOTO_HEIGHT)),
                None => container(hint_text(t("loading-photo"))).center_y(PHOTO_HEIGHT),
            };
            let words = self.searched();
            let caption = self.current_place().and_then(|place| self.caption(&place, link));
            let found = !words.is_empty() && caption.is_some_and(|caption| caption.has(words));
            button(photo)
                .style(if found { style::primary } else { style::ghost })
                .padding(4)
                .on_press(Message::ShowPhoto(link.clone()))
                .into()
        });
        let row = container(row(photos).spacing(4)).padding(iced::padding::bottom(10));
        container(scroll(row).direction(scrollable::Direction::Horizontal(thin_bar())))
            .padding(iced::padding::horizontal(28).bottom(4))
            .into()
    }

    fn status_line(&self) -> Element<'_, Message> {
        let line = match &self.status {
            Status::Error(error) => row![
                text(format!("{}: {error}", t("error")))
                    .size(12)
                    .style(style::danger_text)
            ],
            Status::Unsaved => row![text(t("unsaved")).size(12).style(style::muted_text)],
            Status::Saved if self.current.is_some() => row![
                icon(icons::CHECK).size(12).style(style::muted_text),
                text(t("saved")).size(12).style(style::muted_text),
            ],
            Status::Saved => row![],
        };
        let problem = || self.vault.as_ref()?.photos_problem();
        let notice = self
            .notice
            .clone()
            .or_else(problem)
            .map(|notice| text(notice).size(12).style(style::normal_text));
        container(
            line.push(notice)
                .spacing(8)
                .align_y(Alignment::Center)
                .wrap(),
        )
        // With the 15.6 pixels of a line of text it's 32 high: the thin line
        // above it stays sharp.
        .padding([8.2, 16.0])
        .into()
    }

    /// The screen shown over the note, if there is one.
    fn modal_view(&self) -> Option<Element<'_, Message>> {
        let form = match &self.modal {
            Modal::None | Modal::NoteMenu { .. } | Modal::TextMenu(_) => return None,
            Modal::Password {
                input,
                error,
                busy,
                import,
            } => {
                let (title, hint, submit) = if *import {
                    ("import-title", "import-hint", "import")
                } else {
                    ("unlock-title", "unlock-hint", "unlock")
                };
                form(title)
                    .push(hint_text(t(hint)))
                    .push(
                        password_input(PASSWORD_FIELD, "password", input)
                            .on_input(Message::PasswordInput)
                            .on_submit(Message::SubmitPassword),
                    )
                    .push(error_text(error))
                    .push(form_buttons(submit, *busy, Message::SubmitPassword))
            }
            Modal::NewPassword {
                first,
                second,
                error,
                busy,
            } => form(if self.vault.is_some() {
                "change-password-title"
            } else {
                "new-password-title"
            })
            .push(hint_text(t("new-password-hint")))
            .push(
                password_input(PASSWORD_FIELD, "password", first).on_input(Message::PasswordInput),
            )
            .push(
                password_input(REPEAT_FIELD, "repeat-password", second)
                    .on_input(Message::SecondPasswordInput)
                    .on_submit(Message::SubmitNewPassword),
            )
            .push(error_text(error))
            .push(form_buttons(
                "save-password",
                *busy,
                Message::SubmitNewPassword,
            )),
            Modal::Photo(link) => {
                let photo = match self.pictures.get(link) {
                    Some(picture) => image(picture.big.clone()).into(),
                    None => hint_text(t("loading-photo")),
                };
                let buttons = row![
                    text_button(t("close"), style::primary, Message::CancelModal),
                    text_button(t("remove-photo"), style::secondary, Message::RemovePhoto),
                ];
                let caption = self.caption_text(link).map(hint_text);
                // The photo comes last: it takes the height that is left.
                column![buttons.spacing(8)].push(caption).push(photo).spacing(14)
            }
            Modal::Rename { note, name } => {
                let index = self.position(note);
                let first_line = index.and_then(|index| self.notes[index].title.clone());
                form("rename-title")
                    .push(hint_text(t("rename-hint")))
                    .push(
                        text_input(&first_line.unwrap_or_else(|| t("untitled")), name)
                            .id(NAME_FIELD)
                            .on_input(Message::NameInput)
                            .on_submit(Message::Rename)
                            .padding(10)
                            .style(style::input),
                    )
                    .push(form_buttons("rename", false, Message::Rename))
            }
            Modal::DeleteNote(note) => {
                let title = self.position(note).map(|index| self.notes[index].label());
                let title = [("title", title.unwrap_or_default())];
                let hint = match note {
                    Place::File(_) => "delete-hint",
                    Place::Vault(_) => "delete-locked-note-hint",
                };
                form("delete-title")
                    .push(hint_text(t_with(hint, &title)))
                    .push(
                        row![
                            text_button(t("delete"), style::danger, Message::DeleteNote),
                            text_button(t("cancel"), style::secondary, Message::CancelModal),
                        ]
                        .spacing(8),
                    )
            }
            Modal::Export { note, photos } => {
                let locked = matches!(note, Place::Vault(_));
                form("export-title")
                    .push(locked.then(|| {
                        text(t("export-locked"))
                            .size(13)
                            .style(style::warning_text)
                    }))
                    .push(photos.then(|| hint_text(t("export-photos"))))
                    .push(
                        row![
                            text_button(
                                t("export-txt"),
                                style::primary,
                                (!photos).then_some(Message::ExportAs("txt")),
                            ),
                            text_button(t("export-md"), style::primary, Message::ExportAs("md")),
                            text_button(t("cancel"), style::secondary, Message::CancelModal),
                        ]
                        .spacing(8),
                    )
            }
            Modal::DeleteLocked { .. } if !self.has_vault && !self.old_notes => {
                form("delete-locked-title")
                    .push(hint_text(t("nothing-locked")))
                    .push(text_button(
                        t("close"),
                        style::primary,
                        Message::CancelModal,
                    ))
            }
            Modal::DeleteLocked { typed, error } => {
                let word = [("word", t("delete-word"))];
                form("delete-locked-title")
                    .push(hint_text(t("delete-locked-hint")))
                    .push(
                        text(t("delete-locked-warning"))
                            .size(13)
                            .style(style::warning_text),
                    )
                    .push(
                        text_input(&t_with("delete-locked-confirm", &word), typed)
                            .id(CONFIRM_FIELD)
                            .on_input(Message::ConfirmInput)
                            .padding(10)
                            .style(style::input),
                    )
                    .push(error_text(error))
                    .push(
                        row![
                            text_button(
                                t("delete-locked"),
                                style::danger,
                                confirmed(typed).then_some(Message::DeleteLocked),
                            ),
                            text_button(t("cancel"), style::secondary, Message::CancelModal),
                        ]
                        .spacing(8),
                    )
            }
            Modal::PhotoChoice(photos) => {
                let name = match &photos[..] {
                    [Photo::File(path)] => file_name(path),
                    [Photo::Copied(_)] => t("photo-pasted"),
                    _ => t_with("photos-chosen", &[("count", photos.len().to_string())]),
                };
                form("photo-choice-title")
                    .push(hint_text(name))
                    .push(
                        row![
                            text_button(t("insert-photo"), style::primary, Message::InsertPhoto),
                            text_button(t("extract-text"), style::primary, Message::ExtractText),
                            text_button(t("cancel"), style::secondary, Message::CancelModal),
                        ]
                        .spacing(8)
                        .wrap(),
                    )
            }
            Modal::ConfirmDownload(_) => {
                let model = self.settings.ocr_model;
                let hint = t_with(
                    "download-hint",
                    &[
                        ("model", model_title(model)),
                        ("mb", model.megabytes().to_string()),
                    ],
                );
                form("download-title")
                    .push(hint_text(hint))
                    .push(form_buttons("download", false, Message::ConfirmDownload))
            }
            Modal::Settings { keys, fonts, error } => self.settings_form(keys, *fonts, error),
        };
        Some(form.into())
    }

    /// The settings. Their admin part shows once `SECRET_KEYS` were pressed,
    /// unless the app is installed: then it's in the Control Panel.
    fn settings_form<'a>(
        &'a self,
        keys: &str,
        fonts: bool,
        error: &'a Option<String>,
    ) -> iced::widget::Column<'a, Message> {
        // With all of them the screen can scroll: the button is always in sight.
        let title = text(t("settings")).font(style::SEMIBOLD).size(18).width(Fill);
        let version = hint_text(format!("{} {}", t("app-title"), env!("CARGO_PKG_VERSION")));
        let close = text_button(t("close"), style::primary, Message::CancelModal);
        let title = row![title, version, close].spacing(14).align_y(Alignment::Center);
        let mut form = column![title].spacing(14);
        if !self.installed && keys.contains(SECRET_KEYS) {
            form = form
                .push(section(t("admin-section")))
                .push(hint_text(t("admin-hint")))
                .push(text_button(
                    t("delete-locked"),
                    style::danger,
                    Message::AskDeleteLocked,
                ));
        }
        // shortcut: iced draws the language half out of the list over the field.
        // Cut it there when they are enough to scroll, more than ten.
        let languages: Vec<_> = i18n::languages().map(|(_, name)| name).collect();
        let language = t("language-name");
        let themes = vec![t("theme-dark"), t("theme-light")];
        let theme = themes[usize::from(self.settings.light)].clone();
        let times = settings::LOCK_AFTER.map(minutes).to_vec();
        let time = minutes(self.settings.lock_after);
        form = form
            .push(choice_row("language-section", languages, language, Message::ChooseLanguage))
            .push(choice_row("theme-section", themes, theme, Message::ChooseTheme))
            .push(self.font_field())
            .push(error_text(error))
            .push(fonts.then(|| self.font_list()))
            .push(choice_row("lock-after-section", times, time, Message::ChooseLockAfter))
            .push(section(t("ocr-section")));
        #[cfg(not(feature = "ocr"))]
        {
            form = form.push(hint_text(t("ocr-not-included")));
        }
        #[cfg(feature = "ocr")]
        {
            let chosen = self.settings.ocr_model;
            for model in OcrModel::ALL {
                let state = t(if ocr::models_ready(model) {
                    "model-ready"
                } else {
                    "model-missing"
                });
                let label = format!("{} ({state})", t(&format!("model-{}", model.name())));
                form = form.push(
                    iced::widget::radio(label, model, Some(chosen), Message::ChooseModel)
                        .size(16)
                        .text_size(14),
                );
            }
            form = form.push(if ocr::models_ready(chosen) {
                text_button(t("delete-model"), style::secondary, Message::DeleteModel)
            } else {
                text_button(
                    t(if self.downloading {
                        "working"
                    } else {
                        "download"
                    }),
                    style::secondary,
                    (!self.downloading).then_some(Message::DownloadModel),
                )
            });
            let on = self.settings.captions;
            let switch = iced::widget::toggler(on).label(t("captions-switch"));
            let switch = switch.text_size(14).size(18);
            let switch = switch.on_toggle_maybe(
                (!self.downloading).then_some(Message::ToggleCaptions),
            );
            let state = match (on, vision::ready(), ocr::models_ready(chosen)) {
                (true, ..) if self.downloading => Some(t("working")),
                (true, true, true) if self.photos_left == 0 => Some(t("captions-done")),
                (true, true, true) => {
                    Some(t_with("captions-left", &[("count", self.photos_left.to_string())]))
                }
                (true, ..) => Some(t("captions-need-model")),
                (false, seen, read) if !seen || !read => {
                    let sizes = [(seen, vision::MEGABYTES), (read, chosen.megabytes())];
                    let mb: u32 = sizes.iter().filter(|(ready, _)| !ready).map(|(_, mb)| mb).sum();
                    Some(t_with("captions-download", &[("mb", mb.to_string())]))
                }
                _ => None,
            };
            let delete = (!on && vision::ready()).then(|| {
                let label = t("delete-captions-model");
                text_button(label, style::secondary, Message::DeleteCaptionModel)
            });
            form = form
                .push(section(t("captions-section")))
                .push(switch)
                .push(hint_text(t("captions-hint")))
                .push(state.map(hint_text))
                .push(delete);
        }
        let place =
            |label, path: &Path| hint_text(format!("{}: {}", t(label), path.display()));
        form = form
            .push(section(t("backup-section")))
            .push(hint_text(t("backup-hint")))
            .push(text_button(t("backup"), style::secondary, Message::Backup))
            .push(section(t("files-section")))
            .push(place("notes-folder", &self.folder))
            .push(place("lock-section", &self.vault_file))
            .push(place("locked-photos-folder", &vault::photos_folder(&self.vault_file)));
        #[cfg(feature = "ocr")]
        {
            form = form.push(place("models-folder", &ocr::models_home()));
        }
        let imported = self.fonts_folder();
        form.push(imported.exists().then(|| place("fonts-folder", &imported)))
    }

    /// The font of plain notes, that opens the list of the others; it looks
    /// like the field of the language.
    fn font_field(&self) -> Element<'_, Message> {
        let name = self.settings.font.map_or_else(|| t("default-font"), str::to_owned);
        let name = text(name).font(self.note_font()).size(14);
        let name = container(name.wrapping(text::Wrapping::None)).max_width(180).clip(true);
        row![
            text(t("font-section")).font(style::SEMIBOLD).size(14).width(Fill),
            text_button(t("import-font"), style::secondary, Message::ImportFont),
            button(row![name, icons::arrow().style(style::muted_text)].spacing(12))
                .style(style::secondary)
                .padding([7, 12])
                .on_press(Message::ShowFonts),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .into()
    }

    /// Not iced's drop-down list: it draws the names half out of it over what
    /// is next, when they are enough to scroll.
    fn font_list(&self) -> Element<'_, Message> {
        let line = |name: Option<String>| {
            let selected = name.as_deref() == self.settings.font;
            let label = name.clone().unwrap_or_else(|| t("default-font"));
            button(text(label).size(14))
                .width(Fill)
                .padding([6, 12])
                .style(style::note(selected))
                .on_press(Message::ChooseFont(name))
                .into()
        };
        let names = std::iter::once(None).chain(fonts::names().into_iter().map(Some));
        container(scroll(column(names.map(line))))
            .padding([8, 6])
            .max_height(230)
            .style(style::card)
            .into()
    }

    fn current_place(&self) -> Option<Place> {
        self.current.map(|index| self.notes[index].place.clone())
    }

    fn position(&self, place: &Place) -> Option<usize> {
        self.notes.iter().position(|note| note.place == *place)
    }

    /// Lists the locked notes again, after the files: all of them if they are
    /// open, otherwise none, so nothing says how many there are. `open`
    /// becomes the open note in the new list.
    fn list_locked(&mut self, open: Option<Place>) {
        self.notes.retain(|note| !note.locked());
        self.locked_captions = self.vault.as_ref().map(Vault::captions).unwrap_or_default();
        if let Some(vault) = &self.vault {
            for name in vault.note_names() {
                let text = vault.text(&name);
                let pinned = vault.is_pinned(&name);
                let mut note = Note::new(Place::Vault(name), text.as_deref());
                note.pinned = pinned;
                note.found = self.has_words(&note.place);
                self.notes.push(note);
            }
        }
        self.current = open.and_then(|place| self.position(&place));
    }

    fn open_place(&mut self, place: &Place) -> Task<Message> {
        match self.position(place) {
            Some(index) => self.open(index),
            None => Task::none(),
        }
    }

    /// The text of a note as it was last saved.
    fn read_note(&self, place: &Place) -> Result<String, String> {
        match place {
            Place::File(path) => storage::read(path).map_err(|error| error.to_string()),
            Place::Vault(name) => self
                .vault
                .as_ref()
                .and_then(|vault| vault.text(name))
                .ok_or_else(|| t("note-is-locked")),
        }
    }

    /// Loads note `index` into the editor.
    fn open(&mut self, index: usize) -> Task<Message> {
        let place = self.notes[index].place.clone();
        match self.read_note(&place) {
            Ok(text) => {
                self.close_note();
                self.current = Some(index);
                self.show_text(place.kind(), &text);
                self.notes[index].describe(&text);
                self.file_text = matches!(place, Place::File(_)).then_some(text);
                if self.reading_photo.is_none() {
                    self.notice = None;
                }
                self.load_pictures()
            }
            Err(error) => {
                self.status = Status::Error(error);
                Task::none()
            }
        }
    }

    /// Puts the text of a note in the editor; the photos of a plain one go
    /// under it.
    fn show_text(&mut self, kind: Kind, text: &str) {
        let (body, photos) = storage::split_photos(text, kind);
        if kind == Kind::Plain {
            let (body, looks) = rich::from_markdown(body);
            self.content = text_editor::Content::with_text(&body);
            self.formatting = Formatting::new(looks);
        } else {
            self.content = text_editor::Content::with_text(body);
            self.formatting = Formatting::default();
        }
        self.history = History::default();
        self.attached = photos;
        self.pictures.clear();
        self.preview = None;
        self.on_disk = self.note_text();
        self.file_text = None;
        self.dirty = false;
        self.status = Status::Saved;
    }

    /// Leaves no note open. Changes not saved yet are lost.
    fn close_note(&mut self) {
        self.current = None;
        self.show_text(Kind::Plain, "");
    }

    /// Forgets the password and the locked notes.
    fn close_vault(&mut self) {
        self.vault = None;
        // It could be from a locked note.
        self.copied = None;
        if self.current.is_some_and(|index| self.notes[index].locked()) {
            self.close_note();
        }
        self.list_locked(self.current_place());
    }

    /// The photos in the open note.
    fn photo_links(&self) -> Vec<String> {
        match self.part {
            Kind::Plain => self.attached.clone(),
            Kind::Markdown => storage::photo_links(&self.content.text()),
        }
    }

    /// The Markdown of the open note.
    fn note_text(&self) -> String {
        let text = self.content.text();
        match self.part {
            Kind::Plain => {
                let text = rich::to_markdown(&text, &self.formatting.looks);
                storage::join_photos(&text, &self.attached)
            }
            Kind::Markdown => text,
        }
    }

    /// Does what the text field asks. True if the text changed.
    fn perform(&mut self, action: Action) -> bool {
        let before = self.history.starts(&action).then(|| self.moment());
        let changed = match self.part {
            Kind::Plain => self.formatting.perform(&mut self.content, action),
            Kind::Markdown => {
                let is_edit = action.is_edit();
                self.content.perform(action);
                is_edit
            }
        };
        if let Some(before) = before.filter(|_| changed) {
            self.history.keep(before);
        }
        changed
    }

    fn has_selection(&self) -> bool {
        self.content.selection().is_some_and(|text| !text.is_empty())
    }

    /// Pastes `text` in the open note, looking as it did where it was copied
    /// if that was a plain note.
    fn paste(&mut self, text: String) {
        let Some(index) = self.current.filter(|_| !text.is_empty()) else {
            return;
        };
        let copied = self.copied.take_if(|copied| copied.is(&text));
        let markdown = match self.part {
            Kind::Plain => None,
            Kind::Markdown => copied.as_ref().and_then(rich::Copied::markdown),
        };
        let paste = Edit::Paste(Arc::new(markdown.unwrap_or(text)));
        self.perform(Action::Edit(paste));
        if let (Kind::Plain, Some(copied)) = (self.part, &copied) {
            self.formatting.paint(&self.content, copied);
        }
        // It can be pasted again.
        self.copied = copied.or(self.copied.take());
        self.edited(index);
    }

    fn moment(&self) -> Moment {
        Moment {
            text: self.content.text(),
            looks: self.formatting.looks.clone(),
            cursor: self.content.cursor(),
        }
    }

    /// Takes the open note one step back, or forward again.
    fn undo(&mut self, back: bool) -> Task<Message> {
        if let (Some(index), None) = (self.current, &self.preview)
            && let Some(then) = self.history.go(back, self.moment())
        {
            history::change(&mut self.content, &then.text);
            self.formatting.looks = then.looks;
            self.move_cursor(then.cursor);
            self.edited(index);
        }
        operation::focus(NOTE_FIELD)
    }

    /// Bookkeeping after the open note's text changed.
    fn edited(&mut self, index: usize) {
        // It would show the old text.
        self.preview = None;
        let text = self.note_text();
        self.notes[index].describe(&text);
        // What was typed and then deleted leaves nothing to write.
        self.dirty = text != self.on_disk;
        self.status = if self.dirty {
            Status::Unsaved
        } else {
            Status::Saved
        };
    }

    /// The words that are searched; empty if there are none.
    fn searched(&self) -> &str {
        self.search.trim()
    }

    /// Finds the notes that have the words.
    fn search_again(&mut self) {
        for index in 0..self.notes.len() {
            self.notes[index].found = self.has_words(&self.notes[index].place);
        }
    }

    /// True if a note has the words that are searched, in its name or in what
    /// it shows, its photos too.
    // shortcut: every letter typed in the field reads all the files again.
    // Keep their text in memory if somebody has thousands of notes.
    fn has_words(&self, place: &Place) -> bool {
        let words = self.searched();
        let has = |text: &str| !search::find(text, words).is_empty();
        let in_photos = |links: &[String]| {
            let mut captions = links.iter().filter_map(|link| self.caption(place, link));
            captions.any(|caption| caption.has(words))
        };
        if words.is_empty() || storage::given_name(place.path()).is_some_and(|name| has(&name)) {
            return true;
        }
        if self.current_place().as_ref() == Some(place) {
            return has(&self.content.text()) || in_photos(&self.photo_links());
        }
        self.read_note(place).is_ok_and(|text| match place.kind() {
            Kind::Plain => {
                let (text, photos) = storage::split_photos(&text, Kind::Plain);
                has(&rich::from_markdown(text).0) || in_photos(&photos)
            }
            Kind::Markdown => has(&text) || in_photos(&storage::photo_links(&text)),
        })
    }

    /// The caption of a photo of the note at `place`.
    fn caption(&self, place: &Place, link: &str) -> Option<&Caption> {
        let captions = match place {
            Place::File(_) => &self.captions,
            Place::Vault(_) => &self.locked_captions,
        };
        captions.get(link).filter(|_| self.settings.captions)
    }

    /// The caption of a photo of the open note, as the user reads it.
    fn caption_text(&self, link: &str) -> Option<String> {
        let caption = self.caption(&self.current_place()?, link)?;
        let things = caption.seen();
        let mut text: String = caption.text.chars().take(200).collect();
        if text.len() < caption.text.len() {
            text.push('…');
        }
        let lines = [("caption-things", "things", things), ("caption-text", "text", text)];
        let lines = lines.into_iter().filter(|(.., value)| !value.is_empty());
        let lines: Vec<_> = lines.map(|(id, name, value)| t_with(id, &[(name, value)])).collect();
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    /// The captions of locked notes only go in their encrypted file.
    fn add_captions(&mut self, locked: bool, new: Captions) -> Result<(), String> {
        if !locked {
            let captions = storage::change_captions(&self.folder, new);
            self.captions = captions.map_err(|error| error.to_string())?;
        } else if let Some(vault) = &mut self.vault {
            vault.add_captions(new);
            vault.save()?;
            self.locked_captions = vault.captions();
        }
        Ok(())
    }

    /// Takes away the captions of photos that are gone from the notes folder.
    fn tidy_captions(&mut self) {
        if let Err(error) = self.add_captions(false, Captions::new()) {
            self.status = Status::Error(error);
        }
    }

    /// The web address where the cursor is.
    fn link_at_cursor(&self) -> Option<String> {
        let at = self.content.cursor().position;
        let links = links::find(&editor::line_text(&self.content, at.line)).into_iter();
        let mut here = links.filter(|(place, _)| (place.start..=place.end).contains(&at.column));
        here.next().map(|(_, address)| address)
    }

    /// Puts the cursor after the first words found in the open note, or after
    /// the next ones; then from the start again.
    fn go_to_found(&mut self, first: bool) {
        if self.searched().is_empty() || self.current.is_none() {
            return;
        }
        let found = |line| {
            let ranges = search::find(&editor::line_text(&self.content, line), self.searched());
            ranges.into_iter().map(move |range| (line, range.end))
        };
        let cursor = self.content.cursor().position;
        let now = if first { (0, 0) } else { (cursor.line, cursor.column) };
        let lines = self.content.line_count();
        let next = (now.0..lines).flat_map(found).find(|place| *place > now);
        if let Some((line, column)) = next.or_else(|| (0..lines).flat_map(found).next()) {
            self.move_cursor(text_editor::Cursor {
                position: text_editor::Position { line, column },
                selection: None,
            });
        }
    }

    fn move_cursor(&mut self, cursor: text_editor::Cursor) {
        // Otherwise `move_to` goes on from the old selection.
        self.perform(Action::Move(text_editor::Motion::Home));
        self.content.move_to(cursor);
        if self.part == Kind::Plain {
            self.formatting.moved(&self.content);
        }
    }

    /// What the file of the open note has in it, if another program changed it
    /// since the app read or wrote it.
    fn changed_outside(&self) -> std::io::Result<Option<String>> {
        let (Some(Place::File(path)), Some(known)) = (self.current_place(), &self.file_text) else {
            return Ok(None);
        };
        match storage::read(&path) {
            Ok(text) => Ok((text != *known).then_some(text)),
            // Deleted or moved: what is in the app is all that is left.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Which files are pinned, as the disk says.
    fn read_pins(&mut self) {
        if let Ok(names) = storage::read_pinned(&self.folder) {
            for note in &mut self.notes {
                if let Place::File(path) = &note.place {
                    note.pinned = names.contains(&file_name(path));
                }
            }
            self.pins = self.pinned_files();
        }
    }

    fn pinned_files(&self) -> BTreeSet<String> {
        let pinned = self.notes.iter().filter(|note| note.pinned);
        let files = pinned.filter_map(|note| match &note.place {
            Place::File(path) => Some(file_name(path)),
            Place::Vault(_) => None,
        });
        files.collect()
    }

    /// Writes which files are pinned if that changed: a pinned note may have
    /// another name now, or be locked or gone.
    fn save_pins(&mut self) {
        let pins = self.pinned_files();
        if pins != self.pins {
            if let Err(error) = storage::save_pinned(&self.folder, &pins) {
                self.status = Status::Error(error.to_string());
            }
            self.pins = pins;
        }
    }

    fn toggle_pin(&mut self, note: &Place) -> Result<(), String> {
        let Some(index) = self.position(note) else {
            return Ok(());
        };
        let pinned = !self.notes[index].pinned;
        if let Place::Vault(name) = note {
            // On a copy: if this fails, the notes can still be saved.
            let mut vault = self.vault.clone().ok_or_else(|| t("note-is-locked"))?;
            vault.pin(name, pinned);
            vault.save()?;
            self.vault = Some(vault);
        }
        self.notes[index].pinned = pinned;
        Ok(())
    }

    /// Looks at the folder again: lists the files that other programs added,
    /// not those they took away, and shows the open note as it is now.
    fn look_again(&mut self) -> Task<Message> {
        let open = self.current_place();
        if let Ok(paths) = storage::list_notes(&self.folder) {
            let listed: HashSet<Place> = self.notes.iter().map(|note| note.place.clone()).collect();
            let there: HashSet<Place> = paths.iter().cloned().map(Place::File).collect();
            self.notes.retain(|note| {
                note.locked() || there.contains(&note.place) || Some(&note.place) == open.as_ref()
            });
            let new = paths.into_iter().map(Place::File).filter(|place| !listed.contains(place));
            // The one changed last goes first.
            for place in new.collect::<Vec<_>>().into_iter().rev() {
                let text = self.read_note(&place).ok();
                let mut note = Note::new(place, text.as_deref());
                note.found = self.has_words(&note.place);
                self.notes.insert(0, note);
            }
            self.current = open.and_then(|place| self.position(&place));
            self.read_pins();
            self.tidy_captions();
        }
        // With something to save, `save` takes care of both.
        if !self.dirty
            && let (Some(index), Ok(Some(text))) = (self.current, self.changed_outside())
        {
            let preview = self.preview.is_some();
            self.reload(&text);
            self.notes[index].describe(&text);
            self.file_text = Some(text);
            if self.reading_photo.is_none() {
                self.notice = Some(t("changed-outside"));
            }
            if preview {
                return self.update(Message::ShowPreview(true));
            }
        }
        self.load_pictures()
    }

    /// Another program changed the file of the open note while the user was
    /// writing in it: that file stays as it is, and the note goes on in a new
    /// one, so nobody loses anything.
    fn save_apart(&mut self, index: usize, text: String, theirs: &str) -> bool {
        let old = self.notes[index].place.clone();
        let base = storage::display_name(old.path());
        let path = storage::new_note_path(&self.folder, &base, old.kind());
        if let Err(error) = storage::save(&path, &text) {
            self.status = Status::Error(error.to_string());
            return false;
        }
        let new = Place::File(path);
        if self.reading_photo.as_ref() == Some(&old) {
            self.reading_photo = Some(new.clone());
        }
        self.notes[index].place = new;
        self.notes.insert(index + 1, Note::new(old, Some(theirs)));
        self.notice = Some(t("saved-apart"));
        self.written(text);
        true
    }

    /// The open note is on the disk with this text.
    fn written(&mut self, text: String) {
        let file = self.current_place().is_some_and(|place| matches!(place, Place::File(_)));
        self.file_text = file.then(|| text.clone());
        self.on_disk = text;
        self.dirty = false;
        self.close_requested = false;
        self.status = Status::Saved;
    }

    /// Writes the open note if it has unsaved changes; a locked note goes in
    /// the vault. False if that failed.
    fn save(&mut self) -> bool {
        let (true, Some(index)) = (self.dirty, self.current) else {
            return true;
        };
        let place = self.notes[index].place.clone();
        let text = self.note_text();
        let theirs = match self.changed_outside() {
            // Not text any more.
            Err(error) if error.kind() == std::io::ErrorKind::InvalidData => Some(String::new()),
            Err(error) => {
                self.status = Status::Error(error.to_string());
                return false;
            }
            Ok(theirs) => theirs.filter(|theirs| *theirs != text),
        };
        if let Some(theirs) = theirs {
            return self.save_apart(index, text, &theirs);
        }
        match self.write(&place, &text) {
            Ok(()) => {
                self.written(text);
                true
            }
            Err(error) => {
                self.status = Status::Error(error);
                false
            }
        }
    }

    /// Saves the open note. Returns where note `index` is then in the list,
    /// that can change; `None` if it can't save.
    fn saved(&mut self, index: usize) -> Option<usize> {
        let place = self.notes.get(index)?.place.clone();
        let open = self.current == Some(index);
        if !self.save() {
            None
        } else if open {
            self.current
        } else {
            self.position(&place)
        }
    }

    /// Writes `text` as the note at `place`.
    fn write(&mut self, place: &Place, text: &str) -> Result<(), String> {
        match place {
            Place::File(path) => {
                let path = storage::save_note(path, text).map_err(|error| error.to_string())?;
                // Another one if it was a `.txt`.
                let new = Place::File(path);
                if self.reading_photo.as_ref() == Some(place) {
                    self.reading_photo = Some(new.clone());
                }
                if let Some(index) = self.position(place) {
                    self.notes[index].place = new;
                }
                Ok(())
            }
            Place::Vault(name) => {
                let vault = self.vault.as_mut().ok_or_else(|| t("note-is-locked"))?;
                vault.put(name, text.as_bytes().to_vec());
                vault.save()?;
                // Notes added in another window of the app are in it now.
                self.list_locked(self.current_place());
                Ok(())
            }
        }
    }

    /// Where the imported fonts are, with the app's other files.
    fn fonts_folder(&self) -> PathBuf {
        self.vault_file.with_file_name("fonts")
    }

    fn note_font(&self) -> Font {
        self.settings.font.map_or(style::FONT, Font::with_name)
    }

    fn choose_font(&mut self, name: Option<String>) {
        self.settings.font = name.map(|name| &*name.leak());
        self.save_settings();
        if let Modal::Settings { fonts, error, .. } = &mut self.modal {
            (*fonts, *error) = (false, None);
        }
    }

    fn save_settings(&mut self) {
        if let Some(file) = &self.settings_file
            && let Err(error) = settings::save(file, &self.settings)
        {
            self.status = Status::Error(error.to_string());
        }
    }

    /// Replaces the editor's text with what was just written to disk (only
    /// photo links differ), keeping the cursor where it was.
    fn reload(&mut self, text: &str) {
        let mut cursor = self.content.cursor();
        self.show_text(self.part, text);
        // The cursor column is a byte offset: keep it inside the line and on
        // a character boundary, or the editor could panic later.
        let column = self.content.line(cursor.position.line).map(|line| {
            let mut column = cursor.position.column.min(line.text.len());
            while !line.text.is_char_boundary(column) {
                column -= 1;
            }
            column
        });
        match column {
            Some(column) => {
                cursor.position.column = column;
                cursor.selection = None;
                self.content.move_to(cursor);
            }
            None => self
                .content
                .perform(Action::Move(text_editor::Motion::DocumentEnd)),
        }
    }

    /// Note `index` is now at `place`, with this text. Returns the note to
    /// keep open: if it's that one, it shows the new text.
    fn moved(&mut self, index: usize, place: &Place, text: &str) -> Option<Place> {
        if self.current != Some(index) {
            return self.current_place();
        }
        self.reload(text);
        self.file_text = matches!(place, Place::File(_)).then(|| text.to_owned());
        Some(place.clone())
    }

    /// Moves a note, a file, among the locked ones with its photos. `vault` is
    /// a copy of `self.vault`, which stays as it was if this fails.
    fn lock(&mut self, index: usize, mut vault: Vault) {
        let note = &self.notes[index];
        let pinned = note.pinned;
        let path = note.place.path().to_path_buf();
        // Read from disk again: what gets deleted is what was encrypted.
        let read = storage::read(&path).and_then(|text| {
            let links = storage::photo_links(&text);
            let photos = storage::read_photos(&self.folder, &links)?;
            Ok((text, links, photos))
        });
        let saved = read
            .map_err(|error| error.to_string())
            .and_then(|(text, links, photos)| {
                let name = storage::display_name(&path);
                let name = vault.add_note(&name, note.kind(), &text, photos)?;
                vault.pin(&name, pinned);
                vault.save()?;
                Ok((name, links))
            });
        let (name, links) = match saved {
            Ok(saved) => saved,
            Err(error) => {
                self.status = Status::Error(error);
                return;
            }
        };
        // The encrypted copy is on disk: now the plain one can go.
        let removed = storage::remove_note(&self.folder, &path, &links);
        let text = vault.text(&name).unwrap_or_default();
        let open = self.moved(index, &Place::Vault(name), &text);
        self.notes.remove(index);
        self.has_vault = true;
        self.vault = Some(vault);
        self.list_locked(open);
        self.tidy_captions();
        match removed {
            Ok(()) => self.notice = Some(t("note-locked")),
            Err(error) => {
                self.status = Status::Error(format!("{} ({error})", t("plain-copy-left")));
            }
        }
    }

    /// Moves a locked note back to the notes folder with its photos. `vault`
    /// is a copy of `self.vault`, as in `lock`.
    fn remove_lock(&mut self, index: usize, mut vault: Vault) {
        let place = &self.notes[index].place;
        let pinned = self.notes[index].pinned;
        let name = place.path().to_string_lossy().into_owned();
        let base = storage::display_name(place.path());
        let path = storage::new_note_path(&self.folder, &base, place.kind());
        let text = vault.text(&name).unwrap_or_default();
        let photos = locked_photos(&vault, &storage::photo_links(&text));
        let moved = storage::save_with_photos(&path, &text, &photos)
            .map_err(|error| error.to_string())
            .and_then(|text| {
                vault.remove_note(&name);
                match vault.save() {
                    Ok(()) => Ok((path, text)),
                    Err(error) => {
                        // Still locked, so leave no plain copy around.
                        let links = storage::photo_links(&text);
                        let _ = storage::remove_note(&self.folder, &path, &links);
                        Err(error)
                    }
                }
            });
        match moved {
            Ok((path, text)) => {
                self.vault = Some(vault);
                let place = Place::File(path);
                let open = self.moved(index, &place, &text);
                self.notes.insert(0, Note::new(place, Some(&text)));
                self.notes[0].pinned = pinned;
                self.list_locked(open);
                self.notice = Some(t("note-unlocked"));
            }
            Err(error) => self.status = Status::Error(error),
        }
    }

    /// Gives a note a name, that is its file's. An empty one takes it away.
    fn rename_note(&mut self, note: &Place, name: &str) -> Result<(), String> {
        let name = storage::file_name_for(name).unwrap_or_else(|| t("untitled"));
        let renamed = match note {
            Place::File(path) => {
                let path = storage::rename_note(path, &name).map_err(|error| error.to_string())?;
                Place::File(path)
            }
            Place::Vault(old) => {
                let mut vault = self.vault.clone().ok_or_else(|| t("note-is-locked"))?;
                let name = vault.rename_note(old, &name)?;
                vault.save()?;
                self.vault = Some(vault);
                Place::Vault(name)
            }
        };
        if let Some(index) = self.position(note) {
            self.notes[index].place = renamed;
        }
        self.list_locked(self.current_place());
        Ok(())
    }

    /// Moves a `.md` or `.txt` file among the notes, and opens it.
    // winit doesn't say where in the window it was dropped: anywhere will do.
    fn import_note(&mut self, file: &Path) -> Task<Message> {
        if !matches!(self.modal, Modal::None) || !self.save() {
            return Task::none();
        }
        let (path, gone) = match storage::import_note(&self.folder, file, self.part) {
            Ok(imported) => imported,
            Err(error) => {
                let why = match error.kind() {
                    std::io::ErrorKind::InvalidData => t("not-text"),
                    _ => error.to_string(),
                };
                self.notice = Some(format!("{}: {why}", file_name(file)));
                return Task::none();
            }
        };
        let note = Place::File(path);
        // It may not have the words.
        let _ = self.update(Message::SearchInput(String::new()));
        let _ = self.update(Message::ShowPart(note.kind()));
        let _ = self.look_again();
        let open = self.open_place(&note);
        self.notice = Some(match gone {
            Ok(()) => t_with("note-moved", &[("folder", self.folder.display().to_string())]),
            Err(error) => t_with("note-copied", &[("error", error.to_string())]),
        });
        Task::batch([open, self.describe_next()])
    }

    /// Puts a note in the trash with its photos. A locked one is deleted: in
    /// the trash everybody could read it.
    fn delete_note(&mut self, note: &Place) {
        let deleted = match note {
            Place::File(path) => {
                let links = storage::photo_links(&self.read_note(note).unwrap_or_default());
                storage::trash_note(&self.folder, path, &links).map_err(|error| error.to_string())
            }
            Place::Vault(name) => self.vault.clone().map_or(Ok(()), |mut vault| {
                vault.remove_note(name);
                vault.save().map(|()| self.vault = Some(vault))
            }),
        };
        // If only a photo is left, the note is gone all the same.
        if !matches!(note, Place::File(path) if path.exists()) {
            let open = self.current_place().filter(|open| open != note);
            if open.is_none() {
                self.close_note();
            }
            self.notes.retain(|other| other.place != *note);
            self.list_locked(open);
            self.tidy_captions();
        }
        if let Err(error) = deleted {
            self.status = Status::Error(error);
        }
    }

    /// Puts the notes locked by version 0.1 among those of today, and deletes
    /// their files: the names of those can be read.
    fn import_old(&mut self, notes: &[OldNote]) {
        let Some(mut vault) = self.vault.clone() else {
            return;
        };
        let added = notes.iter().try_for_each(|note| {
            vault.add_note(&note.name, note.kind, &note.text, note.photos.clone()).map(drop)
        });
        if let Err(message) = added.and_then(|()| vault.save()) {
            return self.show_failure(message);
        }
        self.vault = Some(vault);
        self.has_vault = true;
        self.modal = Modal::None;
        self.list_locked(self.current_place());
        match legacy::delete_all(&self.folder) {
            Ok(()) => {
                let count = [("count", notes.len().to_string())];
                self.notice = Some(t_with("import-done", &count));
            }
            Err(error) => self.status = Status::Error(error.to_string()),
        }
        self.old_notes = !legacy::list(&self.folder).is_empty();
    }

    /// Deletes all locked notes, when the password is forgotten: the next one
    /// to lock starts again with a new password.
    fn delete_locked(&mut self) -> std::io::Result<()> {
        self.close_vault();
        let mut deleted = Ok(());
        if self.vault_file.exists() {
            // Also what a crash in the middle of a save may have left.
            deleted = storage::remove_note(&self.folder, &self.vault_file, &[]);
        }
        let deleted = deleted
            .and(vault::delete_photos(&self.vault_file))
            .and(legacy::delete_all(&self.folder));
        self.has_vault = self.vault_file.exists();
        self.old_notes = !legacy::list(&self.folder).is_empty();
        deleted
    }

    fn ask_password(&mut self, import: bool) -> Task<Message> {
        self.modal = Modal::Password {
            input: String::new(),
            error: None,
            busy: false,
            import,
        };
        operation::focus(PASSWORD_FIELD)
    }

    fn ask_new_password(&mut self) -> Task<Message> {
        self.modal = Modal::NewPassword {
            first: String::new(),
            second: String::new(),
            error: None,
            busy: false,
        };
        operation::focus(PASSWORD_FIELD)
    }

    /// Asks for the password of the locked notes, or for a first one if there
    /// are none yet.
    fn open_vault_then(&mut self, then: AfterUnlock) -> Task<Message> {
        self.after_unlock = Some(then);
        if self.has_vault {
            self.ask_password(false)
        } else {
            self.ask_new_password()
        }
    }

    /// True while a password screen waits for its background work.
    fn waiting(&self) -> bool {
        matches!(
            self.modal,
            Modal::Password { busy: true, .. } | Modal::NewPassword { busy: true, .. }
        )
    }

    /// Shows on the password screen why its work failed, to try again.
    fn show_failure(&mut self, message: String) {
        match &mut self.modal {
            Modal::Password {
                input, error, busy, ..
            } => {
                input.clear();
                *busy = false;
                *error = Some(message);
            }
            Modal::NewPassword { error, busy, .. } => {
                *busy = false;
                *error = Some(message);
            }
            _ => {}
        }
    }

    fn run_after_unlock(&mut self) -> Task<Message> {
        match self.after_unlock.take() {
            Some(AfterUnlock::Lock(note)) => self.update(Message::ToggleLock(note)),
            Some(AfterUnlock::ImportOld) => self.update(Message::ImportOldNotes),
            None => Task::none(),
        }
    }

    /// Loads in the background the photos that show now: under a plain note,
    /// or in the preview of a Markdown one.
    fn load_pictures(&self) -> Task<Message> {
        let Some(place) = self.current_place() else {
            return Task::none();
        };
        let mut links = self.photo_links();
        links.retain(|link| !self.pictures.contains_key(link));
        if links.is_empty() || (self.part == Kind::Markdown && self.preview.is_none()) {
            return Task::none();
        }
        let folder = self.folder.clone();
        // Those of a locked note are in memory already.
        let locked = match (&place, &self.vault) {
            (Place::Vault(_), Some(vault)) => Some(locked_photos(vault, &links)),
            _ => None,
        };
        Task::perform(
            blocking(move || {
                photos::load_for_display(locked.unwrap_or_else(|| {
                    let read = |link| storage::read_photos(&folder, std::slice::from_ref(link));
                    links.iter().filter_map(|link| read(link).ok()).flatten().collect()
                }))
            }),
            move |loaded| Message::PhotosLoaded(place, loaded),
        )
    }

    /// Photos picked, pasted or dropped: asks what to do with them. Those
    /// dropped together come one at a time.
    fn add_photos(&mut self, mut photos: Vec<Photo>) -> Task<Message> {
        if self.reading_photo.is_some()
            || !matches!(self.modal, Modal::None | Modal::PhotoChoice(_))
        {
            return Task::none();
        }
        photos.retain(|photo| {
            PHOTO_TYPES.contains(&storage::photo_extension(photo.path()).as_str())
        });
        if self.current.is_none() || photos.is_empty() {
            let why = if photos.is_empty() { "not-a-photo" } else { "no-note-open" };
            self.notice = Some(t(why));
            return Task::none();
        }
        self.notice = None;
        // They go in the text, not in its preview.
        self.preview = None;
        if cfg!(not(feature = "ocr")) {
            return self.insert_photos(&photos);
        }
        match &mut self.modal {
            Modal::PhotoChoice(others) => others.append(&mut photos),
            _ => self.modal = Modal::PhotoChoice(photos),
        }
        Task::none()
    }

    fn insert_photos(&mut self, photos: &[Photo]) -> Task<Message> {
        let Some(index) = self.current else {
            return Task::none();
        };
        let photos = photos.iter().map(|photo| self.insert_photo(index, photo));
        let inserted = Task::batch(photos.collect::<Vec<_>>());
        Task::batch([inserted, self.describe_next()])
    }

    /// Copies the photo next to the note (in the vault for a locked one) and
    /// puts it in the note: under a plain one, in Markdown at the cursor.
    fn insert_photo(&mut self, index: usize, photo: &Photo) -> Task<Message> {
        let imported = match (&self.notes[index].place, &mut self.vault) {
            (Place::File(_), _) => {
                storage::import_photo(&self.folder, photo).map_err(|error| error.to_string())
            }
            (Place::Vault(_), Some(vault)) => vault.add_photo(photo),
            (Place::Vault(_), None) => Err(t("note-is-locked")),
        };
        match imported {
            Ok(link) if self.part == Kind::Plain => {
                self.attached.push(link);
                self.edited(index);
                // A `.txt` changes place, and its photos must know it.
                self.save();
            }
            Ok(link) => self.insert_at_cursor(index, &format!("![]({link})\n")),
            Err(error) => self.notice = Some(format!("{}: {error}", t("error"))),
        }
        self.load_pictures()
    }

    /// Puts in the trash the photo just taken out of the open note, unless
    /// another note uses it; that of a locked note is deleted.
    fn delete_photo(&mut self, link: &str) -> Result<(), String> {
        match (self.current_place(), &self.vault) {
            (Some(Place::Vault(_)), Some(vault)) => {
                // On a copy: if this fails, the notes can still be saved.
                let mut vault = vault.clone();
                vault.remove_photo(link);
                vault.save()?;
                self.vault = Some(vault);
                Ok(())
            }
            (Some(Place::File(path)), _)
                if !storage::photo_used_elsewhere(&self.folder, link, &path) =>
            {
                let photo = self.folder.join(link);
                if photo.exists() {
                    trash::put(&[photo]).map_err(|error| error.to_string())?;
                }
                self.add_captions(false, Captions::new())
            }
            _ => Ok(()),
        }
    }

    /// Writes a copy of a note at `path`, with its photos next to it.
    fn export(&self, note: &Place, extension: &str, path: &Path) -> Result<(), String> {
        let mut text = self.read_note(note)?;
        if extension == "txt" && note.kind() == Kind::Plain {
            text = rich::from_markdown(&text).0;
        }
        let links = storage::photo_links(&text);
        let photos = match (note, &self.vault) {
            (Place::Vault(_), Some(vault)) => Ok(locked_photos(vault, &links)),
            _ => storage::read_photos(&self.folder, &links),
        };
        photos
            .and_then(|photos| storage::save_with_photos(path, &text, &photos))
            .map(drop)
            .map_err(|error| error.to_string())
    }

    /// Pastes `snippet` at the cursor, on a line of its own.
    fn insert_at_cursor(&mut self, index: usize, snippet: &str) {
        let snippet = if self.content.cursor().position.column > 0 {
            format!("\n{snippet}")
        } else {
            snippet.to_owned()
        };
        self.perform(Action::Edit(Edit::Paste(Arc::new(snippet))));
        self.edited(index);
    }

    /// Adds text to a note: at the cursor if it's the open note, otherwise at
    /// its end.
    fn add_to_note(&mut self, place: &Place, snippet: &str) {
        if let Some(index) = self.current.filter(|&i| self.notes[i].place == *place) {
            return self.insert_at_cursor(index, snippet);
        }
        let added = self.read_note(place).and_then(|text| {
            let (body, photos) = storage::split_photos(&text, place.kind());
            let body = match place.kind() {
                Kind::Plain => storage::appended(body, &rich::to_markdown(snippet, &[])),
                Kind::Markdown => storage::appended(body, snippet),
            };
            self.write(place, &storage::join_photos(&body, &photos))
        });
        if let Err(error) = added {
            self.status = Status::Error(error);
        }
    }

    /// Reads the text in the photos into the open note, asking first if the
    /// model still has to be downloaded.
    #[cfg(feature = "ocr")]
    fn read_photos(&mut self, photos: Vec<Photo>) -> Task<Message> {
        if !ocr::models_ready(self.settings.ocr_model) {
            self.modal = Modal::ConfirmDownload(photos);
            return Task::none();
        }
        self.start_reading(photos)
    }

    #[cfg(feature = "ocr")]
    fn start_reading(&mut self, photos: Vec<Photo>) -> Task<Message> {
        let Some(note) = self.current_place() else {
            return Task::none();
        };
        let model = self.settings.ocr_model;
        self.reading_photo = Some(note);
        self.notice = Some(if ocr::models_ready(model) {
            t("reading-photo")
        } else {
            t_with(
                "downloading-models",
                &[("mb", model.megabytes().to_string())],
            )
        });
        Task::perform(
            blocking(move || {
                let texts = photos.iter().map(|photo| ocr::read_text(photo, model));
                Ok(texts.collect::<Result<Vec<_>, _>>()?.join("\n"))
            }),
            Message::PhotoRead,
        )
    }

    #[cfg(feature = "ocr")]
    fn download_model(&mut self) -> Task<Message> {
        if self.downloading {
            return Task::none();
        }
        self.downloading = true;
        let model = self.settings.ocr_model;
        Task::perform(
            blocking(move || ocr::download(model)),
            Message::ModelDownloaded,
        )
    }

    #[cfg(feature = "ocr")]
    fn delete_model(&mut self) {
        self.notice = Some(match ocr::delete(self.settings.ocr_model) {
            Ok(()) => t("model-deleted"),
            Err(error) => format!("{}: {error}", t("error")),
        });
    }

    /// Downloads what the captions need, then makes them.
    #[cfg(feature = "ocr")]
    fn download_for_captions(&mut self) -> Task<Message> {
        let model = self.settings.ocr_model;
        if !self.settings.captions || vision::ready() && ocr::models_ready(model) {
            return self.describe_next();
        }
        self.downloading = true;
        let download = move || vision::download().and_then(|()| ocr::download(model));
        Task::perform(blocking(download), Message::ModelDownloaded)
    }

    /// Makes in the background the caption of a photo that has none, one at a
    /// time: `Described` goes on with the next.
    #[cfg(feature = "ocr")]
    fn describe_next(&mut self) -> Task<Message> {
        if !self.settings.captions || self.describing {
            return Task::none();
        }
        let new = |captions: &Captions, link: &str, stamp: &str| {
            PHOTO_TYPES.contains(&storage::photo_extension(Path::new(link)).as_str())
                && captions.get(link).is_none_or(|caption| caption.stamp != stamp)
        };
        let files = storage::list_photos(&self.folder).into_iter();
        let files = files.filter(|(link, stamp)| new(&self.captions, link, stamp));
        let locked = self.vault.iter().flat_map(Vault::photos);
        let locked = locked.map(|(link, size)| (link.to_owned(), size.to_string()));
        let locked = locked.filter(|(link, stamp)| new(&self.locked_captions, link, stamp));
        let photos = files.map(|photo| (false, photo)).chain(locked.map(|photo| (true, photo)));
        let photos: Vec<_> = photos.collect();
        self.photos_left = photos.len();

        let model = self.settings.ocr_model;
        let ready = vision::ready() && ocr::models_ready(model);
        let Some((locked, (link, stamp))) = photos.into_iter().next().filter(|_| ready) else {
            return Task::none();
        };
        let photo = match &self.vault {
            Some(vault) if locked => Photo::Copied(vault.get(&link).unwrap_or_default().into()),
            _ => Photo::File(self.folder.join(&link)),
        };
        self.describing = true;
        let describe = move || Ok(Caption { stamp, ..vision::describe(&photo, model)? });
        let described = move |caption| Message::Described { locked, link, caption };
        Task::perform(blocking(describe), described)
    }

    #[cfg(feature = "ocr")]
    fn delete_caption_model(&mut self) {
        self.notice = Some(match vision::delete() {
            Ok(()) => t("model-deleted"),
            Err(error) => format!("{}: {error}", t("error")),
        });
    }

    // Without the `ocr` feature there is nothing to read photos with.
    #[cfg(not(feature = "ocr"))]
    fn download_for_captions(&mut self) -> Task<Message> {
        Task::none()
    }

    #[cfg(not(feature = "ocr"))]
    fn describe_next(&mut self) -> Task<Message> {
        Task::none()
    }

    #[cfg(not(feature = "ocr"))]
    fn delete_caption_model(&mut self) {}

    #[cfg(not(feature = "ocr"))]
    fn read_photos(&mut self, _photos: Vec<Photo>) -> Task<Message> {
        Task::none()
    }

    #[cfg(not(feature = "ocr"))]
    fn start_reading(&mut self, _photos: Vec<Photo>) -> Task<Message> {
        Task::none()
    }

    #[cfg(not(feature = "ocr"))]
    fn download_model(&mut self) -> Task<Message> {
        Task::none()
    }

    #[cfg(not(feature = "ocr"))]
    fn delete_model(&mut self) {}
}

/// The photos of a locked note behind `links` (link and content).
fn locked_photos(vault: &Vault, links: &[String]) -> Vec<(String, Vec<u8>)> {
    let photo = |link: &String| Some((link.clone(), vault.get(link)?.to_vec()));
    links.iter().filter_map(photo).collect()
}

/// True if `typed` is the word that confirms the deletion of all locked notes.
fn confirmed(typed: &str) -> bool {
    typed.trim().to_lowercase() == t("delete-word").to_lowercase()
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// How the settings write a time; 0 is never.
fn minutes(count: u64) -> String {
    match count {
        0 => t("never"),
        _ => t_with("minutes", &[("count", count.to_string())]),
    }
}

/// How `SECRET_KEYS` writes a key.
fn secret_key(key: &keyboard::Key) -> Option<char> {
    use keyboard::key::Named;
    match key {
        keyboard::Key::Named(Named::ArrowUp) => Some('↑'),
        keyboard::Key::Named(Named::ArrowDown) => Some('↓'),
        keyboard::Key::Named(Named::ArrowLeft) => Some('←'),
        keyboard::Key::Named(Named::ArrowRight) => Some('→'),
        keyboard::Key::Character(letter) => letter.to_lowercase().chars().next(),
        _ => None,
    }
}

/// Gives the window a size for the screen it's on.
fn fit(id: window::Id) -> Task<Message> {
    let screen = window::monitor_size(id);
    screen.and_then(move |screen| window::resize(id, frame::first_size(screen)))
}

/// Draws the preview: the Markdown, with the note's photos in place. Their
/// caption shows when the pointer rests on them.
struct NoteViewer<'a> {
    photos: &'a HashMap<String, Picture>,
    app: &'a App,
}

impl<'a> markdown::Viewer<'a, Message> for NoteViewer<'a> {
    fn on_link_click(url: markdown::Uri) -> Message {
        Message::LinkClicked(url)
    }

    fn heading(
        &self,
        mut settings: markdown::Settings,
        level: &'a markdown::HeadingLevel,
        text: &'a markdown::Text,
        index: usize,
    ) -> Element<'a, Message> {
        settings.style.font = style::SEMIBOLD;
        markdown::heading(settings, level, text, index, Self::on_link_click)
    }

    fn code_block(
        &self,
        mut settings: markdown::Settings,
        _language: Option<&'a str>,
        _code: &'a str,
        lines: &'a [markdown::Text],
    ) -> Element<'a, Message> {
        settings.style.font = settings.style.code_block_font;
        markdown::code_block(settings, lines, Self::on_link_click)
    }

    fn image(
        &self,
        settings: markdown::Settings,
        url: &'a markdown::Uri,
        _title: &'a str,
        alt: &markdown::Text,
    ) -> Element<'a, Message> {
        let photo = match self.photos.get(url) {
            Some(photo) => image(photo.big.clone()).into(),
            None => hint_text(t("loading-photo")),
        };
        let photo = match self.app.caption_text(url) {
            Some(caption) => hint_over(photo, caption),
            None => photo,
        };
        // The parser puts here also the text before the photo, if there is no
        // empty line between them.
        if alt.spans(settings.style).is_empty() {
            return photo;
        }
        column![self.paragraph(settings, alt), photo]
            .spacing(settings.spacing)
            .into()
    }
}

/// "Small", "Medium"... for messages.
fn model_title(model: OcrModel) -> String {
    let name = model.name();
    format!("{}{}", name[..1].to_uppercase(), &name[1..])
}

/// Ctrl+B, Ctrl+I, Ctrl+E (code), Ctrl+Z, Ctrl+Y or Ctrl+Shift+Z (redo) and
/// Ctrl+V for photos while writing; every other key works as usual.
fn shortcuts(press: KeyPress) -> Option<Binding<Message>> {
    if press.modifiers.command()
        && let keyboard::Key::Character(c) = press.key.as_ref()
    {
        // In another field Ctrl+Z isn't about the note.
        let writing = matches!(press.status, FieldStatus::Focused { .. });
        let message = match c.to_lowercase().as_str() {
            "b" => Some(Message::Format(Tool::Bold)),
            "i" => Some(Message::Format(Tool::Italic)),
            "e" => Some(Message::Format(Tool::Code)),
            "z" if writing && press.modifiers.shift() => Some(Message::Redo),
            "z" if writing => Some(Message::Undo),
            "y" if writing => Some(Message::Redo),
            "v" if writing && !press.modifiers.alt() => Some(match press.modifiers.shift() {
                true => Message::PastePlain,
                false => Message::Paste,
            }),
            "c" | "x" if writing => {
                let copy = if c.eq_ignore_ascii_case("c") { Binding::Copy } else { Binding::Cut };
                let remember = Binding::Custom(Message::Remember);
                return Some(Binding::Sequence(vec![remember, copy]));
            }
            _ => None,
        };
        if let Some(message) = message {
            return Some(Binding::Custom(message));
        }
    }
    Binding::from_key_press(press)
}

/// Opens web links in the default browser; anything else is ignored.
fn open_link(url: &str) {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return;
    }
    #[cfg(windows)]
    let opener = "explorer";
    #[cfg(target_os = "macos")]
    let opener = "open";
    #[cfg(all(unix, not(target_os = "macos")))]
    let opener = "xdg-open";
    if let Ok(mut child) = std::process::Command::new(opener).arg(url).spawn() {
        // On Linux a program that has ended goes away when someone waits for it.
        std::thread::spawn(move || child.wait());
    }
}

fn row_id(index: usize) -> iced::widget::Id {
    format!("note-{index}").into()
}

/// A note in the list, with the button for its menu while the pointer is on
/// it. The right button opens the menu too.
fn note_row<'a>(index: usize, note: &Note, selected: bool) -> Element<'a, Message> {
    let mut title = row![].spacing(6).align_y(Alignment::Center);
    if note.locked() {
        title = title.push(icon(icons::LOCK).size(12).style(style::muted_text));
    }
    title = title.push(
        text(note.label())
            .size(14)
            .font(style::SEMIBOLD)
            .wrapping(text::Wrapping::None),
    );
    let mut lines = column![title].spacing(3);
    if let Some(line) = note.under_label() {
        lines = lines.push(
            text(line.clone())
                .size(12)
                .style(style::muted_text)
                .wrapping(text::Wrapping::None),
        );
    }
    let note = button(container(lines).width(Fill).clip(true))
        .style(style::note(selected))
        .padding([8, 12])
        .on_press(Message::Select(index));
    let dots = button(text("•••").size(9))
        .style(style::secondary)
        .padding([6, 8])
        .on_press(Message::ShowNoteMenu(index));
    let dots = container(dots).padding([0, 8]).align_right(Fill).center_y(Fill);
    let row = mouse_area(hover(note, dots)).on_right_press(Message::ShowNoteMenu(index));
    container(row).id(row_id(index)).into()
}

/// Under an open menu: a click outside closes it.
fn outside_menu<'a>() -> Element<'a, Message> {
    mouse_area(space().width(Fill).height(Fill))
        .on_press(Message::CancelModal)
        .on_right_press(Message::CancelModal)
        .into()
}

/// Scrolls `content`, with a thin bar that doesn't cover the text.
fn scroll<'a>(content: impl Into<Element<'a, Message>>) -> scrollable::Scrollable<'a, Message> {
    scrollable(content)
        .direction(scrollable::Direction::Vertical(thin_bar()))
        .style(style::scrollbar)
}

fn thin_bar() -> scrollable::Scrollbar {
    scrollable::Scrollbar::new()
        .width(6)
        .scroller_width(6)
        .margin(2)
}

/// A button with an icon and its name.
fn named_button<'a>(
    icon: Text<'a>,
    name: String,
    message: Option<Message>,
) -> button::Button<'a, Message> {
    button(
        row![icon, text(name).size(13)]
            .spacing(8)
            .align_y(Alignment::Center),
    )
    .style(style::ghost)
    .padding([7, 10])
    .on_press_maybe(message)
}

/// A button with only an icon; what it does shows when the pointer rests on it.
fn icon_button<'a>(
    icon: Text<'a>,
    hint: String,
    message: Option<Message>,
) -> Element<'a, Message> {
    let button = button(icon)
        .style(style::ghost)
        .padding(9)
        .on_press_maybe(message);
    hinted(button, hint)
}

/// `content` with its `hint` next to the pointer.
fn hint_over<'a>(content: Element<'a, Message>, hint: String) -> Element<'a, Message> {
    let hint = container(text(hint).size(12)).max_width(360).padding([5, 8]);
    tooltip(content, hint.style(style::tooltip), tooltip::Position::FollowCursor).into()
}

/// A button whose `hint` shows when the pointer rests on it.
fn hinted<'a>(button: button::Button<'a, Message>, hint: String) -> Element<'a, Message> {
    tooltip(
        button,
        container(text(hint).size(12))
            .padding([5, 8])
            .style(style::tooltip),
        tooltip::Position::Bottom,
    )
    .into()
}

/// A button as wide as the sidebar.
fn wide_button<'a>(glyph: char, label: String, message: Message) -> Element<'a, Message> {
    button(
        row![icon(glyph).size(14), text(label).size(13)]
            .spacing(8)
            .align_y(Alignment::Center),
    )
    .style(style::secondary)
    .padding([8, 12])
    .width(Fill)
    .on_press(message)
    .into()
}

/// One half of a switch.
fn segment<'a>(
    glyph: char,
    label: String,
    active: bool,
    width: Length,
    message: Message,
) -> Element<'a, Message> {
    let content = row![icon(glyph).size(14), text(label).size(13)]
        .spacing(6)
        .align_y(Alignment::Center);
    button(container(content).center_x(width))
        .style(style::segment(active))
        .padding([5, 10])
        .width(width)
        .on_press(message)
        .into()
}

/// The start of a screen: its title. The rest is pushed after it.
fn form<'a>(title: &str) -> iced::widget::Column<'a, Message> {
    column![text(t(title)).font(style::SEMIBOLD).size(18)].spacing(14)
}

/// A line of the settings, with the list of its values.
fn choice_row<'a>(
    title: &str,
    values: Vec<String>,
    chosen: String,
    message: fn(String) -> Message,
) -> Element<'a, Message> {
    let list = pick_list(values, Some(chosen), message)
        .text_size(14)
        .padding([7, 12])
        .style(style::choice)
        .menu_style(style::choices);
    row![text(t(title)).font(style::SEMIBOLD).size(14).width(Fill), list]
        .align_y(Alignment::Center)
        .into()
}

fn section<'a>(title: String) -> Element<'a, Message> {
    container(text(title).font(style::SEMIBOLD).size(14))
        .padding(iced::padding::top(6))
        .into()
}

fn hint_text<'a>(hint: String) -> Element<'a, Message> {
    text(hint)
        .size(13)
        .style(style::muted_text)
        .wrapping(text::Wrapping::WordOrGlyph)
        .into()
}

fn password_input<'a>(
    id: &'static str,
    placeholder: &str,
    value: &str,
) -> text_input::TextInput<'a, Message> {
    text_input(&t(placeholder), value)
        .id(id)
        .secure(true)
        .padding(10)
        .style(style::input)
}

fn text_button<'a>(
    label: String,
    style: fn(&Theme, button::Status) -> button::Style,
    message: impl Into<Option<Message>>,
) -> Element<'a, Message> {
    button(text(label).size(14))
        .style(style)
        .padding([8, 14])
        .on_press_maybe(message.into())
        .into()
}

fn form_buttons<'a>(submit: &str, busy: bool, message: Message) -> Element<'a, Message> {
    row![
        text_button(
            t(if busy { "working" } else { submit }),
            style::primary,
            (!busy).then_some(message),
        ),
        text_button(t("cancel"), style::secondary, Message::CancelModal),
    ]
    .spacing(8)
    .into()
}

fn error_text(error: &Option<String>) -> Option<Element<'_, Message>> {
    let error = error.as_ref()?;
    Some(text(error).size(13).style(style::danger_text).into())
}

/// A file dialog that belongs to the window of the app, and stays in front of it.
fn file_dialog() -> Task<rfd::AsyncFileDialog> {
    window::latest().and_then(|id| {
        window::run(id, |window| rfd::AsyncFileDialog::new().set_parent(window))
    })
}

/// Asks the user for a photo.
async fn pick_photo(dialog: rfd::AsyncFileDialog) -> Option<PathBuf> {
    dialog
        .add_filter(t("photos"), &in_capitals_too(&PHOTO_TYPES))
        .pick_file()
        .await
        .map(|file| file.path().to_path_buf())
}

/// Asks the user where to put a copy of all the notes.
async fn pick_backup_place(dialog: rfd::AsyncFileDialog) -> Option<PathBuf> {
    let folder = dialog.set_title(t("pick-backup-place")).pick_folder().await?;
    Some(folder.path().to_path_buf())
}

/// Asks the user for the files of a font, and copies them into `folder`.
async fn import_font(
    dialog: rfd::AsyncFileDialog,
    folder: PathBuf,
) -> Option<Result<String, String>> {
    let files = dialog
        .set_title(t("pick-font"))
        .add_filter("Font", &in_capitals_too(&fonts::TYPES))
        .pick_files()
        .await?;
    let files: Vec<_> = files.iter().map(|file| file.path().to_path_buf()).collect();
    Some(blocking(move || fonts::import(&files, &folder)).await)
}

/// On Linux a dialog that shows `.jpg` files hides the `.JPG` ones.
fn in_capitals_too(types: &[&str]) -> Vec<String> {
    let capitals = types.iter().map(|name| name.to_uppercase());
    let types = types.iter().map(|name| name.to_string());
    types.chain(capitals.filter(|_| cfg!(unix))).collect()
}

/// Asks the user where to put a copy of a note.
async fn pick_copy(
    dialog: rfd::AsyncFileDialog,
    name: String,
    extension: &'static str,
) -> Option<PathBuf> {
    dialog
        .add_filter(extension, &[extension])
        .set_file_name(name)
        .save_file()
        .await
        .map(|file| file.path().to_path_buf())
}

/// Runs slow work (making keys, OCR, decoding photos...) off the UI thread.
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(work)
        .await
        .expect("background work panicked")
}

#[cfg(test)]
mod tests;
