//! OpenScribble: a local-first notes app in two parts, plain notes for
//! everybody and a Markdown editor. Files in one folder, a native UI (iced, no
//! web view), autosave, photos, text recognition in photos that runs on this
//! computer (optional), and notes you can lock with a password.

// Release builds on Windows open no console window next to the app.
#![cfg_attr(all(not(debug_assertions), not(test)), windows_subsystem = "windows")]

mod editor;
mod i18n;
mod icons;
mod legacy;
#[cfg(feature = "ocr")]
mod ocr;
mod paths;
mod photos;
mod settings;
mod storage;
mod style;
mod vault;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use editor::Tool;
use i18n::{t, t_with};
use iced::widget::text_editor::{Action, Binding, Edit, KeyPress};
use iced::widget::{
    Text, button, column, container, image, markdown, opaque, operation, row, scrollable, space,
    stack, text, text_editor, text_input, tooltip,
};
use iced::{
    Alignment, Element, Fill, Length, Shrink, Size, Subscription, Task, Theme, keyboard, time,
    window,
};
use icons::icon;
use legacy::OldNote;
use photos::Picture;
use settings::{OcrModel, Settings};
use storage::Kind;
use vault::{OpenError, Vault};

/// How long typing has to pause before the open note is written to disk.
const AUTOSAVE_DELAY: Duration = Duration::from_secs(1);

/// Photo formats offered by "Add photo".
const PHOTO_TYPES: [&str; 7] = ["jpg", "jpeg", "png", "webp", "bmp", "tif", "tiff"];

/// Shortest password accepted for locked notes.
const MIN_PASSWORD_CHARS: usize = 12;

/// The text of the open note, to put the cursor in it.
const NOTE_FIELD: &str = "note";
/// The first field of the password screens, likewise.
const PASSWORD_FIELD: &str = "password";
const REPEAT_FIELD: &str = "password-repeat";
/// Where to type the word that confirms the deletion of all locked notes.
const CONFIRM_FIELD: &str = "confirm";

/// Starts the app on the screen that deletes all locked notes. The installer
/// gives it to the Control Panel, for the button "Change".
const REPAIR: &str = "--repair";

/// Typed in the settings, shows their admin part: an app built from source
/// has no button in the Control Panel.
const SECRET_KEYS: &str = "↑↑↓↓←→←→ba";

/// Widest a line of a note gets, so it stays easy to read in a big window.
const PAGE_WIDTH: f32 = 820.0;

/// Height of the photos under a plain note.
const PHOTO_HEIGHT: f32 = 140.0;

fn main() -> iced::Result {
    #[cfg(feature = "ocr")]
    ocr::use_app_folder_for_models();
    i18n::init();
    iced::application(App::new, App::update, App::view)
        .title(App::title)
        .theme(|_: &App| style::THEME.clone())
        .settings(app_settings())
        .subscription(App::subscription)
        .exit_on_close_request(false)
        .window(window_settings())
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

/// Size and icon of the window; on Linux also the application id, which the
/// desktop matches with `openscribble.desktop` (taskbar icon and name).
fn window_settings() -> window::Settings {
    let icon = ::image::load_from_memory(include_bytes!("../assets/openscribble.png"))
        .ok()
        .and_then(|png| {
            let rgba = png.to_rgba8();
            let (width, height) = rgba.dimensions();
            window::icon::from_rgba(rgba.into_raw(), width, height).ok()
        });
    window::Settings {
        size: Size::new(1000.0, 700.0),
        // Narrower than this, the toolbar's buttons don't fit.
        min_size: Some(Size::new(840.0, 450.0)),
        icon,
        #[cfg(target_os = "linux")]
        platform_specific: window::settings::PlatformSpecific {
            application_id: "openscribble".to_owned(),
            ..Default::default()
        },
        ..window::Settings::default()
    }
}

/// Where a note is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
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
}

impl Note {
    fn new(place: Place, text: Option<&str>) -> Self {
        let mut note = Self {
            place,
            title: None,
            excerpt: None,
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

    /// What the list of notes shows.
    fn label(&self) -> String {
        self.title.clone().unwrap_or_else(|| t("untitled"))
    }

    /// A name for a copy of it, without extension.
    fn file_name(&self) -> String {
        self.title
            .as_deref()
            .and_then(storage::file_name_for)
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
    /// A photo was picked: put it in the note, or read its text?
    PhotoChoice(PathBuf),
    /// Reading the photo needs a model that isn't downloaded yet.
    ConfirmDownload(PathBuf),
    /// A photo of a plain note (its link), big.
    Photo(String),
    /// Asks for the format to export the open note in.
    Export,
    /// Asks before deleting all locked notes; `typed` is the answer so far.
    DeleteLocked {
        typed: String,
        error: Option<String>,
    },
    /// With the keys pressed since it opened, as `SECRET_KEYS` writes them.
    Settings { keys: String },
}

/// What to do once the locked notes are open.
#[derive(Debug, Clone)]
enum AfterUnlock {
    LockCurrent,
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
    current: Option<usize>,
    content: text_editor::Content,
    /// The photos of the open note if it's a plain one (their links).
    attached: Vec<String>,
    /// The photos of the open note loaded so far, by link.
    pictures: HashMap<String, Picture>,
    /// The finished page of the open Markdown note, shown instead of the text.
    preview: Option<Vec<markdown::Item>>,
    dirty: bool,
    /// The last change, or the last try to save it.
    last_edit: Instant,
    status: Status,
    /// Shown after the save status, e.g. "Reading the text in the photo…".
    notice: Option<String>,
    reading_photo: bool,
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
}

#[derive(Debug, Clone)]
#[cfg_attr(not(feature = "ocr"), allow(dead_code))]
enum Message {
    ShowPart(Kind),
    Select(usize),
    NewNote,
    Edit(Action),
    Format(Tool),
    ShowPreview(bool),
    /// The photos of the note at this place are loaded.
    PhotosLoaded(Place, Vec<(String, Picture)>),
    ShowPhoto(String),
    RemovePhoto,
    LinkClicked(String),
    AutosaveTick,
    CloseRequested,
    AddPhoto,
    PhotoPicked(Option<PathBuf>),
    InsertPhoto,
    ExtractText,
    ConfirmDownload,
    PhotoRead {
        note: Place,
        text: Result<String, String>,
    },
    Export,
    /// In a file with this extension.
    ExportAs(&'static str),
    ExportTo {
        note: Place,
        extension: &'static str,
        path: Option<PathBuf>,
    },
    ShowSettings,
    KeyPressed(keyboard::Key),
    ChooseModel(OcrModel),
    DownloadModel,
    ModelDownloaded(Result<(), String>),
    DeleteModel,
    ToggleLock,
    LockSession,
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

impl App {
    fn new() -> (Self, Task<Message>) {
        // The notes folder can be given as an argument.
        let (repair, folder): (Vec<_>, Vec<_>) =
            std::env::args_os().skip(1).partition(|a| a == REPAIR);
        let folder = folder
            .first()
            .map_or_else(storage::default_folder, PathBuf::from);
        let (mut app, mut task) = Self::with_folder(folder, paths::vault_file());
        let file = paths::settings_file();
        app.settings = settings::load(&file);
        app.settings_file = Some(file);
        app.installed = paths::installed();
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
            current: None,
            content: text_editor::Content::new(),
            attached: Vec::new(),
            pictures: HashMap::new(),
            preview: None,
            dirty: false,
            last_edit: Instant::now(),
            status: Status::Saved,
            notice: None,
            reading_photo: false,
            close_requested: false,
            vault: None,
            modal: Modal::None,
            after_unlock: None,
            settings: Settings::default(),
            settings_file: None,
            downloading: false,
            installed: false,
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

    fn update(&mut self, message: Message) -> Task<Message> {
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
                // Saving can change the list, so remember the note itself.
                let Some(place) = self.notes.get(index).map(|note| note.place.clone()) else {
                    return Task::none();
                };
                if self.current != Some(index) && self.save() {
                    return self.open_place(&place);
                }
            }
            Message::NewNote => {
                if self.save() {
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
                let is_edit = action.is_edit();
                self.content.perform(action);
                if is_edit && let Some(index) = self.current {
                    self.edited(index);
                }
            }
            Message::Format(tool) => {
                if let Some(index) = self.current
                    && self.notes[index].kind() == Kind::Markdown
                    && self.preview.is_none()
                {
                    editor::apply(&mut self.content, tool);
                    self.edited(index);
                    // The click on the button took the cursor away.
                    return operation::focus(NOTE_FIELD);
                }
            }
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
            Message::AutosaveTick => {
                if self.last_edit.elapsed() >= AUTOSAVE_DELAY {
                    self.save();
                }
            }
            Message::CloseRequested => {
                // If saving fails, stay open so the error shows; closing again quits anyway.
                if self.save() || self.close_requested {
                    return iced::exit();
                }
                self.close_requested = true;
            }
            Message::AddPhoto => {
                return Task::perform(pick_photo(t("photos")), Message::PhotoPicked);
            }
            Message::PhotoPicked(None) => {}
            Message::PhotoPicked(Some(source)) => {
                if cfg!(feature = "ocr") {
                    self.modal = Modal::PhotoChoice(source);
                } else if let Some(index) = self.current {
                    return self.insert_photo(index, &source);
                }
            }
            Message::InsertPhoto => {
                if let Modal::PhotoChoice(source) = std::mem::replace(&mut self.modal, Modal::None)
                    && let Some(index) = self.current
                {
                    return self.insert_photo(index, &source);
                }
            }
            Message::ExtractText => {
                if let Modal::PhotoChoice(source) = std::mem::replace(&mut self.modal, Modal::None)
                {
                    return self.read_photo(source);
                }
            }
            Message::ConfirmDownload => {
                if let Modal::ConfirmDownload(source) =
                    std::mem::replace(&mut self.modal, Modal::None)
                {
                    return self.start_reading(source);
                }
            }
            Message::PhotoRead { note, text } => {
                self.reading_photo = false;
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
            Message::Export => {
                if self.current.is_some() && self.save() {
                    self.modal = Modal::Export;
                }
            }
            Message::ExportAs(extension) => {
                self.modal = Modal::None;
                let Some(index) = self.current else {
                    return Task::none();
                };
                let name = format!("{}.{extension}", self.notes[index].file_name());
                let note = self.notes[index].place.clone();
                return Task::perform(pick_copy(name, extension), move |path| Message::ExportTo {
                    note,
                    extension,
                    path,
                });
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
                };
            }
            Message::KeyPressed(key) => {
                if let Modal::Settings { keys } = &mut self.modal {
                    keys.extend(secret_key(&key));
                }
            }
            Message::ChooseModel(model) => {
                self.settings.ocr_model = model;
                self.save_settings();
            }
            Message::DownloadModel => return self.download_model(),
            Message::ModelDownloaded(result) => {
                self.downloading = false;
                self.notice = Some(match result {
                    Ok(()) => t("model-downloaded"),
                    Err(error) => format!("{}: {error}", t("error")),
                });
            }
            Message::DeleteModel => self.delete_model(),
            Message::ToggleLock => {
                if !self.save() {
                    return Task::none();
                }
                let Some(index) = self.current else {
                    return Task::none();
                };
                match self.vault.clone() {
                    Some(vault) if self.notes[index].locked() => self.remove_lock(index, vault),
                    Some(vault) => self.lock(index, vault),
                    None => return self.open_vault_then(AfterUnlock::LockCurrent),
                }
                return self.load_pictures();
            }
            Message::LockSession => {
                if self.save() {
                    self.close_vault();
                    // It could have the name of a locked note.
                    if !self.reading_photo {
                        self.notice = None;
                    }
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
                return self.run_after_unlock();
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
        let mut active = vec![window::close_requests().map(|_| Message::CloseRequested)];
        if self.dirty {
            // Ticks only while there is something to save, so an idle app uses no CPU.
            active.push(time::every(Duration::from_millis(250)).map(|_| Message::AutosaveTick));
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
        if let Some(form) = self.modal_view() {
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
        let header = row![
            icon(icons::NOTEBOOK).size(18).color(style::ACCENT),
            text(t("app-title"))
                .font(style::SEMIBOLD)
                .size(15)
                .width(Fill),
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
        let new = button(
            row![
                icon(icons::PLUS),
                text(t(match self.part {
                    Kind::Plain => "new-note",
                    Kind::Markdown => "new-markdown",
                }))
                .font(style::SEMIBOLD)
                .size(14)
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .style(style::primary)
        .padding([8, 12])
        .width(Fill)
        .on_press(Message::NewNote);

        let mut list = column![].spacing(2);
        let mut any_locked = false;
        for (index, note) in self.notes.iter().enumerate() {
            if note.kind() != self.part {
                continue;
            }
            if note.locked() && !any_locked {
                any_locked = true;
                list = list.push(
                    container(text(t("lock-section")).size(12).color(style::MUTED))
                        .padding(iced::padding::top(14).bottom(4).left(12)),
                );
            }
            list = list.push(note_button(index, note, self.current == Some(index)));
        }

        let mut sidebar = column![header, parts, new, scroll(list).height(Fill)]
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

    /// The open note with its buttons above and the save status below.
    fn note_area(&self) -> Element<'_, Message> {
        let mut area = column![];
        match self.current {
            Some(index) => {
                area = area
                    .push(self.toolbar(index))
                    .push(container(space()).width(Fill).height(1).style(style::divider))
                    .push(self.note_view());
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
                            icon(icons::NOTEBOOK).size(40).color(style::LINE),
                            text(t(hint)).color(style::MUTED),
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

    /// The buttons above the note: photo, export and lock; for Markdown also
    /// formatting, and the switch between text and preview.
    fn toolbar(&self, index: usize) -> Element<'_, Message> {
        let note = &self.notes[index];
        let markdown = note.kind() == Kind::Markdown;
        let editing = self.preview.is_none();
        let mut bar = row![].spacing(2).align_y(Alignment::Center);
        if markdown && editing {
            for (glyph, tool, hint) in [
                (icons::BOLD, Tool::Bold, "tool-bold"),
                (icons::ITALIC, Tool::Italic, "tool-italic"),
                (icons::HEADING, Tool::Heading, "tool-heading"),
                (icons::LIST, Tool::List, "tool-list"),
                (icons::CHECKLIST, Tool::Checklist, "tool-checklist"),
                (icons::CODE, Tool::Code, "tool-code"),
            ] {
                let message = Some(Message::Format(tool));
                bar = bar.push(icon_button(icon(glyph), t(hint), message));
            }
        }
        bar = bar.push(space().width(Fill));

        // Photo and lock work on the text, not on its preview.
        let usable = editing && !self.reading_photo;
        let (lock, lock_hint) = if note.locked() {
            (icons::LOCK_OPEN, "remove-lock")
        } else {
            (icons::LOCK, "lock-note")
        };
        for (glyph, hint, message) in [
            (
                icon(icons::PAPERCLIP),
                "add-photo",
                usable.then_some(Message::AddPhoto),
            ),
            // The icon font has no sign for this.
            (
                text("↗").size(16),
                "export",
                (!self.reading_photo).then_some(Message::Export),
            ),
            (
                icon(lock),
                lock_hint,
                usable.then_some(Message::ToggleLock),
            ),
        ] {
            bar = bar.push(if markdown {
                icon_button(glyph, t(hint), message)
            } else {
                named_button(glyph, t(hint), message)
            });
        }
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
        let margins = iced::padding::horizontal(32).vertical(24);
        if let Some(preview) = &self.preview {
            let mut look = markdown::Style::from_palette(style::THEME.palette());
            look.font = style::FONT;
            look.inline_code_highlight.background = style::SURFACE.into();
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
            };
            let page = container(markdown::view_with(preview, settings, &viewer))
                .padding(margins)
                .width(Fill)
                .max_width(PAGE_WIDTH);
            return scroll(container(page).center_x(Fill)).height(Fill).into();
        }
        let mut editor = text_editor(&self.content)
            .id(NOTE_FIELD)
            .placeholder(t("placeholder"))
            .key_binding(shortcuts)
            .size(16)
            .line_height(1.6)
            .padding(margins)
            .height(Fill)
            .style(style::editor);
        // Under a screen the note doesn't take what is typed.
        if matches!(self.modal, Modal::None) {
            editor = editor.on_action(Message::Edit);
        }
        if self.part == Kind::Markdown {
            editor = editor.font(style::CODE).size(15);
        }
        let photos = (!self.attached.is_empty()).then(|| self.photo_row());
        container(column![editor].push(photos).max_width(PAGE_WIDTH))
            .center_x(Fill)
            .height(Fill)
            .into()
    }

    /// The photos of a plain note, side by side; a click shows one big.
    fn photo_row(&self) -> Element<'_, Message> {
        let photos = self.attached.iter().map(|link| {
            let photo = match self.pictures.get(link) {
                Some(picture) => container(image(picture.small.clone()).height(PHOTO_HEIGHT)),
                None => container(hint_text(t("loading-photo"))).center_y(PHOTO_HEIGHT),
            };
            button(photo)
                .style(style::ghost)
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
                    .color(style::DANGER)
            ],
            Status::Unsaved => row![text(t("unsaved")).size(12).color(style::MUTED)],
            Status::Saved if self.current.is_some() => row![
                icon(icons::CHECK).size(12).color(style::MUTED),
                text(t("saved")).size(12).color(style::MUTED),
            ],
            Status::Saved => row![],
        };
        let notice = self
            .notice
            .as_ref()
            .map(|notice| text(notice).size(12).color(style::TEXT));
        container(
            line.push(notice)
                .spacing(8)
                .align_y(Alignment::Center)
                .wrap(),
        )
        .padding([8, 16])
        .into()
    }

    /// The screen shown over the note, if there is one.
    fn modal_view(&self) -> Option<Element<'_, Message>> {
        let form = match &self.modal {
            Modal::None => return None,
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
                // The photo comes last: it takes the height that is left.
                column![buttons.spacing(8), photo].spacing(14)
            }
            Modal::Export => {
                let photos = !self.photo_links().is_empty();
                let locked = self.current.is_some_and(|index| self.notes[index].locked());
                form("export-title")
                    .push(locked.then(|| {
                        text(t("export-locked"))
                            .size(13)
                            .color(style::WARNING)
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
                            .color(style::WARNING),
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
            Modal::PhotoChoice(source) => {
                let name = source.file_name().unwrap_or_default().to_string_lossy();
                form("photo-choice-title")
                    .push(hint_text(name.into_owned()))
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
            Modal::Settings { keys } => self.settings_form(keys),
        };
        Some(form.into())
    }

    /// The settings. Their admin part shows once `SECRET_KEYS` were pressed,
    /// unless the app is installed: then it's in the Control Panel.
    fn settings_form(&self, keys: &str) -> iced::widget::Column<'_, Message> {
        let mut form = form("settings");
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
        form = form.push(section(t("ocr-section")));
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
        }
        form.push(section(t("files-section")))
            .push(hint_text(format!(
                "{}: {}",
                t("notes-folder"),
                self.folder.display()
            )))
            .push(hint_text(format!(
                "{}: {}",
                t("lock-section"),
                self.vault_file.display()
            )))
            .push(text_button(
                t("close"),
                style::primary,
                Message::CancelModal,
            ))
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
        if let Some(vault) = &self.vault {
            for name in vault.note_names() {
                let text = vault.text(&name);
                self.notes
                    .push(Note::new(Place::Vault(name), text.as_deref()));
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
                if !self.reading_photo {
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
        self.content = text_editor::Content::with_text(body);
        self.attached = photos;
        self.pictures.clear();
        self.preview = None;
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

    /// Bookkeeping after the open note's text changed.
    fn edited(&mut self, index: usize) {
        // It would show the old text.
        self.preview = None;
        self.dirty = true;
        self.last_edit = Instant::now();
        self.status = Status::Unsaved;
        self.notes[index].describe(&self.content.text());
    }

    /// Writes the open note if it has unsaved changes; a locked note goes in
    /// the vault. False if that failed.
    fn save(&mut self) -> bool {
        let (true, Some(index)) = (self.dirty, self.current) else {
            return true;
        };
        let place = self.notes[index].place.clone();
        let text = storage::join_photos(&self.content.text(), &self.attached);
        match self.write(&place, &text) {
            Ok(()) => {
                self.dirty = false;
                self.close_requested = false;
                self.status = Status::Saved;
                true
            }
            Err(error) => {
                self.last_edit = Instant::now();
                self.status = Status::Error(error);
                false
            }
        }
    }

    /// Writes `text` as the note at `place`.
    fn write(&mut self, place: &Place, text: &str) -> Result<(), String> {
        match place {
            Place::File(path) => storage::save(path, text).map_err(|error| error.to_string()),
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

    /// Moves the open note, a file, among the locked ones with its photos.
    /// `vault` is a copy of `self.vault`, which stays as it was if this fails.
    fn lock(&mut self, index: usize, mut vault: Vault) {
        let note = &self.notes[index];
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
                let name = vault.add_note(&note.file_name(), note.kind(), &text, photos);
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
        self.notes.remove(index);
        self.has_vault = true;
        self.reload(&vault.text(&name).unwrap_or_default());
        self.vault = Some(vault);
        self.list_locked(Some(Place::Vault(name)));
        match removed {
            Ok(()) => self.notice = Some(t("note-locked")),
            Err(error) => {
                self.status = Status::Error(format!("{} ({error})", t("plain-copy-left")));
            }
        }
    }

    /// Moves the open note, a locked one, back to the notes folder with its
    /// photos. `vault` is a copy of `self.vault`, as in `lock`.
    fn remove_lock(&mut self, index: usize, mut vault: Vault) {
        let place = &self.notes[index].place;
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
                self.reload(&text);
                let place = Place::File(path);
                self.notes.insert(0, Note::new(place.clone(), Some(&text)));
                self.list_locked(Some(place));
                self.notice = Some(t("note-unlocked"));
            }
            Err(error) => self.status = Status::Error(error),
        }
    }

    /// Puts the notes locked by version 0.1 among those of today, and deletes
    /// their files: the names of those can be read.
    fn import_old(&mut self, notes: &[OldNote]) {
        let Some(mut vault) = self.vault.clone() else {
            return;
        };
        for note in notes {
            vault.add_note(&note.name, note.kind, &note.text, note.photos.clone());
        }
        if let Err(message) = vault.save() {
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
        let deleted = deleted.and(legacy::delete_all(&self.folder));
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
            Some(AfterUnlock::LockCurrent) => self.update(Message::ToggleLock),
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

    /// Copies the photo next to the note (in the vault for a locked one) and
    /// puts it in the note: under a plain one, in Markdown at the cursor.
    fn insert_photo(&mut self, index: usize, source: &Path) -> Task<Message> {
        // A plain note of version 0.1, a `.txt`, has no place for photos.
        if let Place::File(path) = &self.notes[index].place
            && path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("txt"))
        {
            let base = storage::display_name(path);
            let new = storage::new_note_path(&self.folder, &base, Kind::Plain);
            if let Err(error) = std::fs::rename(path, &new) {
                self.status = Status::Error(error.to_string());
                return Task::none();
            }
            self.notes[index].place = Place::File(new);
        }
        let imported = match (&self.notes[index].place, &mut self.vault) {
            (Place::File(_), _) => {
                storage::import_photo(&self.folder, source).map_err(|error| error.to_string())
            }
            (Place::Vault(_), Some(vault)) => std::fs::read(source)
                .map(|bytes| {
                    let name = vault.unused_photo_name(source);
                    vault.put(&name, bytes);
                    name
                })
                .map_err(|error| error.to_string()),
            (Place::Vault(_), None) => Err(t("note-is-locked")),
        };
        match imported {
            Ok(link) if self.part == Kind::Plain => {
                self.attached.push(link);
                self.edited(index);
            }
            Ok(link) => self.insert_at_cursor(index, &format!("![]({link})\n")),
            Err(error) => self.notice = Some(format!("{}: {error}", t("error"))),
        }
        self.load_pictures()
    }

    /// Deletes the photo just taken out of the open note, unless another note
    /// uses it.
    fn delete_photo(&mut self, link: &str) -> Result<(), String> {
        match (self.current_place(), &mut self.vault) {
            (Some(Place::Vault(_)), Some(vault)) => {
                vault.remove_photo(link);
                vault.save()
            }
            (Some(Place::File(path)), _)
                if !storage::photo_used_elsewhere(&self.folder, link, &path) =>
            {
                let photo = self.folder.join(link);
                if photo.exists() {
                    storage::delete(&photo).map_err(|error| error.to_string())?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Writes a copy of a note at `path`, with its photos next to it.
    fn export(&self, note: &Place, extension: &str, path: &Path) -> Result<(), String> {
        let mut text = self.read_note(note)?;
        if extension == "md" && note.kind() == Kind::Plain {
            let (body, photos) = storage::split_photos(&text, Kind::Plain);
            text = storage::join_photos(&storage::to_markdown(body), &photos);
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
        self.content
            .perform(Action::Edit(Edit::Paste(Arc::new(snippet))));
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
            let body = storage::appended(body, snippet);
            self.write(place, &storage::join_photos(&body, &photos))
        });
        if let Err(error) = added {
            self.status = Status::Error(error);
        }
    }

    /// Reads the text in a photo into the open note, asking first if the
    /// model still has to be downloaded.
    #[cfg(feature = "ocr")]
    fn read_photo(&mut self, source: PathBuf) -> Task<Message> {
        if !ocr::models_ready(self.settings.ocr_model) {
            self.modal = Modal::ConfirmDownload(source);
            return Task::none();
        }
        self.start_reading(source)
    }

    #[cfg(feature = "ocr")]
    fn start_reading(&mut self, source: PathBuf) -> Task<Message> {
        let Some(note) = self.current_place() else {
            return Task::none();
        };
        let model = self.settings.ocr_model;
        self.reading_photo = true;
        self.notice = Some(if ocr::models_ready(model) {
            t("reading-photo")
        } else {
            t_with(
                "downloading-models",
                &[("mb", model.megabytes().to_string())],
            )
        });
        Task::perform(
            blocking(move || ocr::read_text(&source, model)),
            move |text| Message::PhotoRead {
                note: note.clone(),
                text,
            },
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

    // Without the `ocr` feature there is nothing to read photos with.
    #[cfg(not(feature = "ocr"))]
    fn read_photo(&mut self, _source: PathBuf) -> Task<Message> {
        Task::none()
    }

    #[cfg(not(feature = "ocr"))]
    fn start_reading(&mut self, _source: PathBuf) -> Task<Message> {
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

/// Draws the preview: the Markdown, with the note's photos in place.
struct NoteViewer<'a> {
    photos: &'a HashMap<String, Picture>,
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

/// Ctrl+B, Ctrl+I and Ctrl+E (code) while writing; every other key works as
/// usual.
fn shortcuts(press: KeyPress) -> Option<Binding<Message>> {
    if press.modifiers.command()
        && let keyboard::Key::Character(c) = press.key.as_ref()
    {
        let tool = match c.to_lowercase().as_str() {
            "b" => Some(Tool::Bold),
            "i" => Some(Tool::Italic),
            "e" => Some(Tool::Code),
            _ => None,
        };
        if let Some(tool) = tool {
            return Some(Binding::Custom(Message::Format(tool)));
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
    let _ = std::process::Command::new(opener).arg(url).spawn();
}

/// A note in the list: its title and the line after it.
fn note_button<'a>(index: usize, note: &Note, selected: bool) -> Element<'a, Message> {
    let mut title = row![].spacing(6).align_y(Alignment::Center);
    if note.locked() {
        title = title.push(icon(icons::LOCK).size(12).color(style::MUTED));
    }
    title = title.push(
        text(note.label())
            .size(14)
            .font(style::SEMIBOLD)
            .wrapping(text::Wrapping::None),
    );
    let mut lines = column![title].spacing(3);
    if let Some(excerpt) = &note.excerpt {
        lines = lines.push(
            text(excerpt.clone())
                .size(12)
                .color(style::MUTED)
                .wrapping(text::Wrapping::None),
        );
    }
    button(container(lines).width(Fill).clip(true))
        .style(style::note(selected))
        .padding([8, 12])
        .on_press(Message::Select(index))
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
) -> Element<'a, Message> {
    button(
        row![icon, text(name).size(13)]
            .spacing(8)
            .align_y(Alignment::Center),
    )
    .style(style::ghost)
    .padding([7, 10])
    .on_press_maybe(message)
    .into()
}

/// A button with only an icon; what it does shows when the pointer rests on it.
fn icon_button<'a>(
    icon: Text<'a>,
    hint: String,
    message: Option<Message>,
) -> Element<'a, Message> {
    tooltip(
        button(icon)
            .style(style::ghost)
            .padding(9)
            .on_press_maybe(message),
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

fn section<'a>(title: String) -> Element<'a, Message> {
    container(text(title).font(style::SEMIBOLD).size(14))
        .padding(iced::padding::top(6))
        .into()
}

fn hint_text<'a>(hint: String) -> Element<'a, Message> {
    text(hint)
        .size(13)
        .color(style::MUTED)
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
    Some(text(error).size(13).color(style::DANGER).into())
}

/// Asks the user for a photo.
async fn pick_photo(filter_name: String) -> Option<PathBuf> {
    rfd::AsyncFileDialog::new()
        .add_filter(filter_name, &PHOTO_TYPES)
        .pick_file()
        .await
        .map(|file| file.path().to_path_buf())
}

/// Asks the user where to put a copy of a note.
async fn pick_copy(name: String, extension: &'static str) -> Option<PathBuf> {
    rfd::AsyncFileDialog::new()
        .add_filter(extension, &[extension])
        .set_file_name(name)
        .save_file()
        .await
        .map(|file| file.path().to_path_buf())
}

/// Runs slow work (making keys, OCR, decoding photos) off the UI thread.
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(work)
        .await
        .expect("background work panicked")
}

#[cfg(test)]
mod tests;
