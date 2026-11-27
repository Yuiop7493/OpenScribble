//! OpenScribble: a local-first notes app. Markdown or plain text files in one
//! folder, a native UI (iced, no web view), autosave, photos inside the text,
//! text recognition in photos that runs on this computer (optional), and
//! notes you can lock with a password.

// Release builds on Windows open no console window next to the app.
#![cfg_attr(all(not(debug_assertions), not(test)), windows_subsystem = "windows")]

mod crypto;
mod editor;
mod i18n;
#[cfg(feature = "ocr")]
mod ocr;
mod photos;
mod settings;
mod storage;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crypto::{MasterKey, UnlockError};
use editor::{MarkdownLook, Tool};
use i18n::{t, t_with};
use iced::widget::text_editor::{Action, Binding, Edit, KeyPress};
use iced::widget::{
    button, checkbox, column, container, image, markdown, operation, row, scrollable, text,
    text_editor, text_input, tooltip,
};
use iced::{
    Alignment, Element, Fill, Font, Size, Subscription, Task, Theme, font, keyboard, time, window,
};
use settings::{OcrModel, Settings};
use storage::Kind;

/// How long typing has to pause before the open note is written to disk.
const AUTOSAVE_DELAY: Duration = Duration::from_secs(1);

/// Photo formats offered by "Add photo".
const PHOTO_TYPES: [&str; 7] = ["jpg", "jpeg", "png", "webp", "bmp", "tif", "tiff"];

/// Shortest password accepted for locked notes.
const MIN_PASSWORD_CHARS: usize = 8;

/// The first field of the password screens, to put the cursor in it.
const PASSWORD_FIELD: &str = "password";
const REPEAT_FIELD: &str = "password-repeat";

const THEME: Theme = Theme::CatppuccinMocha;

fn main() -> iced::Result {
    #[cfg(feature = "ocr")]
    ocr::use_app_folder_for_models();
    i18n::init();
    iced::application(App::new, App::update, App::view)
        .title(App::title)
        .theme(THEME)
        .subscription(App::subscription)
        .exit_on_close_request(false)
        .window(window_settings())
        .run()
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
        icon,
        #[cfg(target_os = "linux")]
        platform_specific: window::settings::PlatformSpecific {
            application_id: "openscribble".to_owned(),
            ..Default::default()
        },
        ..window::Settings::default()
    }
}

struct Note {
    path: PathBuf,
    /// First line of the note; `None` while it's empty, or locked and the key
    /// isn't open.
    title: Option<String>,
}

impl Note {
    fn locked(&self) -> bool {
        storage::is_locked(&self.path)
    }

    fn kind(&self) -> Kind {
        storage::kind(&self.path)
    }

    /// What the list of notes shows.
    fn label(&self) -> String {
        match (&self.title, self.locked()) {
            (Some(title), true) => format!("🔒 {title}"),
            (Some(title), false) => title.clone(),
            (None, true) => {
                let name = storage::display_name(&self.path);
                if storage::is_random_name(&name) {
                    format!("🔒 {}", t("locked-note"))
                } else {
                    format!("🔒 {name}")
                }
            }
            (None, false) => t("untitled"),
        }
    }
}

enum Status {
    Saved,
    Unsaved,
    Error(String),
}

/// A screen shown in place of the note.
// Without OCR some screens and messages are never used.
#[cfg_attr(not(feature = "ocr"), allow(dead_code))]
enum Modal {
    None,
    /// Asks for the password, or the recovery code.
    Unlock {
        input: String,
        error: Option<String>,
        busy: bool,
    },
    /// Asks for a new password, twice.
    NewPassword {
        first: String,
        second: String,
        error: Option<String>,
        busy: bool,
        reason: NewPassword,
    },
    /// Shows the recovery code, once, right after the key is created.
    RecoveryCode(String),
    /// A photo was picked for a Markdown note: put it in, or read its text?
    PhotoChoice(PathBuf),
    /// Reading the photo needs a model that isn't downloaded yet.
    ConfirmDownload(PathBuf),
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum NewPassword {
    FirstTime,
    Change,
    AfterRecovery,
}

/// What to do once the key is open.
#[derive(Debug, Clone, Copy)]
enum AfterUnlock {
    LockCurrent,
    Open(usize),
}

/// The visual view of the open Markdown note, shown instead of the text.
struct Visual {
    items: Vec<markdown::Item>,
    photos: HashMap<String, image::Handle>,
}

struct App {
    folder: PathBuf,
    notes: Vec<Note>,
    current: Option<usize>,
    content: text_editor::Content,
    dirty: bool,
    last_edit: Instant,
    status: Status,
    /// Shown after the save status, e.g. "Reading the text in the photo…".
    notice: Option<String>,
    reading_photo: bool,
    close_requested: bool,
    /// True once a password has been chosen for this folder.
    has_key: bool,
    /// The open master key; `None` until the password is typed.
    key: Option<MasterKey>,
    modal: Modal,
    after_unlock: Option<AfterUnlock>,
    settings: Settings,
    /// Where the settings are saved; `None` in tests.
    settings_file: Option<PathBuf>,
    visual: Option<Visual>,
    downloading: bool,
}

#[derive(Debug, Clone)]
#[cfg_attr(not(feature = "ocr"), allow(dead_code))]
enum Message {
    Select(usize),
    NewNote(Kind),
    Edit(Action),
    Format(Tool),
    ToggleVisual,
    PhotosShown(Vec<(String, image::Handle)>),
    LinkClicked(String),
    AutosaveTick,
    CloseRequested,
    AddPhoto,
    PhotoPicked(Option<PathBuf>),
    InsertPhoto,
    ExtractText,
    ConfirmDownload,
    PhotoRead {
        note: PathBuf,
        text: Result<String, String>,
    },
    ShowSettings,
    ChooseModel(OcrModel),
    HideLockedNames(bool),
    DownloadModel,
    ModelDownloaded(Result<(), String>),
    DeleteModel,
    ToggleLock,
    LockSession,
    ShowUnlock,
    ChangePassword,
    CancelModal,
    UnlockInput(String),
    FirstPasswordInput(String),
    SecondPasswordInput(String),
    SubmitUnlock,
    SubmitNewPassword,
    Unlocked(Result<(MasterKey, bool), UnlockError>),
    KeyCreated(Result<(MasterKey, String), String>),
    PasswordSaved(Result<(), String>),
    RecoveryNoted,
}

impl App {
    fn new() -> Self {
        // The notes folder can be given as the first argument.
        let folder = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .unwrap_or_else(storage::default_folder);
        let mut app = Self::with_folder(folder);
        let file = settings::default_path();
        app.settings = settings::load(&file);
        app.settings_file = Some(file);
        app
    }

    /// The app on `folder`, with default settings that aren't saved.
    fn with_folder(folder: PathBuf) -> Self {
        let mut app = Self {
            has_key: crypto::has_key(&folder),
            folder,
            notes: Vec::new(),
            current: None,
            content: text_editor::Content::new(),
            dirty: false,
            last_edit: Instant::now(),
            status: Status::Saved,
            notice: None,
            reading_photo: false,
            close_requested: false,
            key: None,
            modal: Modal::None,
            after_unlock: None,
            settings: Settings::default(),
            settings_file: None,
            visual: None,
            downloading: false,
        };

        let listed =
            std::fs::create_dir_all(&app.folder).and_then(|()| storage::list_notes(&app.folder));
        match listed {
            Ok(paths) => {
                app.notes = paths
                    .into_iter()
                    .map(|path| {
                        let title = (!storage::is_locked(&path))
                            .then(|| storage::read(&path).ok())
                            .flatten()
                            .and_then(|text| storage::title_of(&text));
                        Note { path, title }
                    })
                    .collect();
                if let Some(first_plain) = app.notes.iter().position(|note| !note.locked()) {
                    app.open(first_plain);
                }
            }
            Err(error) => app.status = Status::Error(error.to_string()),
        }
        app
    }

    fn title(&self) -> String {
        t("app-title")
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Select(index) => {
                if self.current == Some(index) || !self.save() {
                    return Task::none();
                }
                self.close_modal();
                if self.notes[index].locked() && self.key.is_none() {
                    return self.ask_password(Some(AfterUnlock::Open(index)));
                }
                self.open(index);
            }
            Message::NewNote(kind) => {
                if self.save() {
                    self.close_modal();
                    let path = storage::new_note_path(&self.folder, &t("untitled"), kind);
                    match storage::save(&path, "") {
                        Ok(()) => {
                            self.notes.insert(0, Note { path, title: None });
                            // Everything moved down one place in the list.
                            if let Some(current) = self.current.as_mut() {
                                *current += 1;
                            }
                            self.open(0);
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
                    && self.visual.is_none()
                {
                    editor::apply(&mut self.content, tool);
                    self.edited(index);
                }
            }
            Message::ToggleVisual => {
                if self.visual.take().is_none() {
                    return self.show_visual();
                }
            }
            Message::PhotosShown(loaded) => {
                if let Some(visual) = &mut self.visual {
                    visual.photos.extend(loaded);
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
                let Some(index) = self.current else {
                    return Task::none();
                };
                match self.notes[index].kind() {
                    Kind::Text => return self.read_photo(source),
                    Kind::Markdown if cfg!(feature = "ocr") => {
                        self.modal = Modal::PhotoChoice(source);
                    }
                    Kind::Markdown => self.insert_photo(index, &source),
                }
            }
            Message::InsertPhoto => {
                if let Modal::PhotoChoice(source) = std::mem::replace(&mut self.modal, Modal::None)
                    && let Some(index) = self.current
                {
                    self.insert_photo(index, &source);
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
            Message::ShowSettings => {
                if self.save() {
                    self.close_modal();
                    self.modal = Modal::Settings;
                }
            }
            Message::ChooseModel(model) => {
                self.settings.ocr_model = model;
                self.save_settings();
            }
            Message::HideLockedNames(hide) => {
                self.settings.hide_locked_names = hide;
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
                let Some(index) = self.current else {
                    return Task::none();
                };
                if !self.save() {
                    return Task::none();
                }
                match self.key.clone() {
                    Some(key) if self.notes[index].locked() => self.remove_lock(index, &key),
                    Some(key) => self.lock(index, &key),
                    None if self.has_key => {
                        return self.ask_password(Some(AfterUnlock::LockCurrent));
                    }
                    None => {
                        self.after_unlock = Some(AfterUnlock::LockCurrent);
                        return self.ask_new_password(NewPassword::FirstTime);
                    }
                }
            }
            Message::LockSession => {
                if !self.save() {
                    return Task::none();
                }
                self.key = None;
                self.close_modal();
                if let Some(index) = self.current
                    && self.notes[index].locked()
                {
                    self.current = None;
                    self.visual = None;
                    self.content = text_editor::Content::new();
                }
                for note in self.notes.iter_mut().filter(|note| note.locked()) {
                    note.title = None;
                }
            }
            Message::ShowUnlock => return self.ask_password(None),
            Message::ChangePassword => return self.ask_new_password(NewPassword::Change),
            Message::CancelModal => self.close_modal(),
            Message::UnlockInput(value) => {
                if let Modal::Unlock { input, error, .. } = &mut self.modal {
                    *input = value;
                    *error = None;
                }
            }
            Message::FirstPasswordInput(value) => {
                if let Modal::NewPassword { first, error, .. } = &mut self.modal {
                    *first = value;
                    *error = None;
                }
            }
            Message::SecondPasswordInput(value) => {
                if let Modal::NewPassword { second, error, .. } = &mut self.modal {
                    *second = value;
                    *error = None;
                }
            }
            Message::SubmitUnlock => {
                if let Modal::Unlock { input, busy, .. } = &mut self.modal
                    && !*busy
                    && !input.is_empty()
                {
                    *busy = true;
                    let (folder, secret) = (self.folder.clone(), input.clone());
                    return Task::perform(
                        blocking(move || crypto::unlock(&folder, &secret)),
                        Message::Unlocked,
                    );
                }
            }
            Message::Unlocked(Ok((key, with_recovery_code))) => {
                self.load_locked_titles(&key);
                self.key = Some(key);
                self.modal = Modal::None;
                let after = self.run_after_unlock();
                if with_recovery_code {
                    // The password is forgotten: choose a new one right away.
                    return Task::batch([after, self.ask_new_password(NewPassword::AfterRecovery)]);
                }
                return after;
            }
            Message::Unlocked(Err(failure)) => {
                if let Modal::Unlock { input, error, busy } = &mut self.modal {
                    *busy = false;
                    input.clear();
                    *error = Some(match failure {
                        UnlockError::WrongSecret => t("wrong-password"),
                        UnlockError::Other(message) => message,
                    });
                }
                return operation::focus(PASSWORD_FIELD);
            }
            Message::SubmitNewPassword => {
                if let Modal::NewPassword {
                    first,
                    second,
                    error,
                    busy,
                    reason,
                } = &mut self.modal
                {
                    if *busy {
                        return Task::none();
                    }
                    if first.chars().count() < MIN_PASSWORD_CHARS {
                        *error = Some(t("password-too-short"));
                        return Task::none();
                    }
                    if first != second {
                        *error = Some(t("passwords-differ"));
                        return Task::none();
                    }
                    let (folder, password) = (self.folder.clone(), first.clone());
                    match (*reason, self.key.clone()) {
                        (NewPassword::FirstTime, _) => {
                            *busy = true;
                            return Task::perform(
                                blocking(move || crypto::create_key(&folder, &password)),
                                Message::KeyCreated,
                            );
                        }
                        (_, Some(key)) => {
                            *busy = true;
                            return Task::perform(
                                blocking(move || crypto::set_password(&folder, &key, &password)),
                                Message::PasswordSaved,
                            );
                        }
                        (_, None) => self.modal = Modal::None,
                    }
                }
            }
            Message::KeyCreated(Ok((key, code))) => {
                self.key = Some(key);
                self.has_key = true;
                self.modal = Modal::RecoveryCode(code);
            }
            Message::KeyCreated(Err(message)) | Message::PasswordSaved(Err(message)) => {
                if let Modal::NewPassword { error, busy, .. } = &mut self.modal {
                    *busy = false;
                    *error = Some(message);
                }
            }
            Message::PasswordSaved(Ok(())) => {
                self.modal = Modal::None;
                self.notice = Some(t("password-saved"));
            }
            Message::RecoveryNoted => {
                self.modal = Modal::None;
                return self.run_after_unlock();
            }
        }
        Task::none()
    }

    fn subscription(&self) -> Subscription<Message> {
        let close = window::close_requests().map(|_| Message::CloseRequested);
        if self.dirty {
            // Ticks only while there is something to save, so an idle app uses no CPU.
            let tick = time::every(Duration::from_millis(250)).map(|_| Message::AutosaveTick);
            Subscription::batch([close, tick])
        } else {
            close
        }
    }

    fn view(&self) -> Element<'_, Message> {
        let list =
            self.notes
                .iter()
                .enumerate()
                .fold(column![].spacing(2), |list, (index, note)| {
                    let style: fn(&Theme, button::Status) -> button::Style =
                        if self.current == Some(index) {
                            button::secondary
                        } else {
                            button::text
                        };
                    list.push(
                        button(
                            text(note.label())
                                .size(14)
                                .wrapping(text::Wrapping::WordOrGlyph),
                        )
                        .width(Fill)
                        .style(style)
                        .on_press(Message::Select(index)),
                    )
                });

        let key_buttons: Element<'_, Message> = match (&self.key, self.has_key) {
            (Some(_), _) => row![
                small_button(t("lock-now"), Some(Message::LockSession)),
                small_button(t("change-password"), Some(Message::ChangePassword)),
            ]
            .spacing(6)
            .into(),
            (None, true) => small_button(t("unlock"), Some(Message::ShowUnlock)),
            (None, false) => column![].into(),
        };

        let sidebar = column![
            row![
                button(text(t("new-note")))
                    .width(Fill)
                    .on_press(Message::NewNote(Kind::Markdown)),
                button(text(t("new-text")))
                    .style(button::secondary)
                    .on_press(Message::NewNote(Kind::Text)),
            ]
            .spacing(6),
            scrollable(list).height(Fill),
            key_buttons,
            small_button(t("settings"), Some(Message::ShowSettings)),
            text(format!("{}: {}", t("folder"), self.folder.display()))
                .size(11)
                .wrapping(text::Wrapping::WordOrGlyph),
        ]
        .spacing(10)
        .padding(10)
        .width(260);

        let main: Element<'_, Message> = if let Some(form) = self.modal_view() {
            form
        } else if let Some(index) = self.current {
            self.note_view(index)
        } else {
            container(text(t("no-notes"))).center(Fill).into()
        };

        let mut status = match &self.status {
            Status::Saved => t("saved"),
            Status::Unsaved => t("unsaved"),
            Status::Error(error) => format!("{}: {error}", t("error")),
        };
        if let Some(notice) = &self.notice {
            status = format!("{status} · {notice}");
        }
        // The note's buttons work in the text view, with no screen on top.
        let usable = self.current.filter(|_| {
            matches!(self.modal, Modal::None) && self.visual.is_none() && !self.reading_photo
        });
        let locked = self.current.is_some_and(|index| self.notes[index].locked());
        let text_note = self
            .current
            .is_some_and(|index| self.notes[index].kind() == Kind::Text);
        let photo_button = (!text_note || cfg!(feature = "ocr")).then(|| {
            small_button(
                t(if text_note { "read-photo" } else { "add-photo" }),
                usable.map(|_| Message::AddPhoto),
            )
        });
        let mut note_tools = row![
            text(status).size(12).width(Fill),
            small_button(
                t(if locked { "remove-lock" } else { "lock-note" }),
                usable.map(|_| Message::ToggleLock),
            ),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        if let Some(photo_button) = photo_button {
            note_tools = note_tools.push(photo_button);
        }

        row![
            container(sidebar).style(|theme: &Theme| {
                container::Style::default()
                    .background(theme.extended_palette().background.weak.color)
            }),
            column![main, note_tools].spacing(6).padding(10),
        ]
        .into()
    }

    /// The open note: its text, or the visual view of a Markdown note.
    fn note_view(&self, index: usize) -> Element<'_, Message> {
        if self.notes[index].kind() == Kind::Text {
            return text_editor(&self.content)
                .placeholder(t("placeholder"))
                .on_action(Message::Edit)
                .size(16)
                .padding(16)
                .height(Fill)
                .into();
        }
        let body: Element<'_, Message> = match &self.visual {
            Some(visual) => {
                let settings = markdown::Settings::with_text_size(
                    16,
                    markdown::Style::from_palette(THEME.palette()),
                );
                let viewer = NoteViewer {
                    photos: &visual.photos,
                };
                scrollable(
                    container(markdown::view_with(&visual.items, settings, &viewer)).padding(16),
                )
                .height(Fill)
                .into()
            }
            None => text_editor(&self.content)
                .highlight_with::<MarkdownLook>((), editor::format)
                .placeholder(t("placeholder"))
                .on_action(Message::Edit)
                .key_binding(shortcuts)
                .size(16)
                .padding(16)
                .height(Fill)
                .into(),
        };
        column![self.toolbar(), body].spacing(6).into()
    }

    /// The formatting buttons, and the switch between text and visual view.
    fn toolbar(&self) -> Element<'_, Message> {
        let visual = self.visual.is_some();
        let switch = small_button(
            t(if visual { "edit" } else { "preview" }),
            Some(Message::ToggleVisual),
        );
        if visual {
            return row![container(text("")).width(Fill), switch].into();
        }
        let bold = Font {
            weight: font::Weight::Bold,
            ..Font::DEFAULT
        };
        let italic = Font {
            style: font::Style::Italic,
            ..Font::DEFAULT
        };
        let tools = row![
            tool_button("B", bold, Tool::Bold, t("tool-bold")),
            tool_button("I", italic, Tool::Italic, t("tool-italic")),
            tool_button("H", bold, Tool::Heading, t("tool-heading")),
            tool_button("•", Font::DEFAULT, Tool::List, t("tool-list")),
            tool_button("☐", Font::DEFAULT, Tool::Checklist, t("tool-checklist")),
            tool_button("</>", Font::MONOSPACE, Tool::Code, t("tool-code")),
        ]
        .spacing(4);
        row![container(tools).width(Fill), switch]
            .align_y(Alignment::Center)
            .into()
    }

    /// The screens shown in place of the note, if one is showing.
    fn modal_view(&self) -> Option<Element<'_, Message>> {
        let form = match &self.modal {
            Modal::None => return None,
            Modal::Unlock { input, error, busy } => column![
                text(t("unlock-title")).size(20),
                text(t("unlock-hint")).size(13),
                text_input(&t("password"), input)
                    .id(PASSWORD_FIELD)
                    .secure(true)
                    .on_input(Message::UnlockInput)
                    .on_submit(Message::SubmitUnlock)
                    .padding(10),
                error_text(error),
                form_buttons(
                    t(if *busy { "working" } else { "unlock" }),
                    (!busy).then_some(Message::SubmitUnlock),
                ),
            ],
            Modal::NewPassword {
                first,
                second,
                error,
                busy,
                reason,
            } => {
                let title = match reason {
                    NewPassword::FirstTime => "new-password-title",
                    NewPassword::Change => "change-password-title",
                    NewPassword::AfterRecovery => "recovered-title",
                };
                column![
                    text(t(title)).size(20),
                    text(t("new-password-hint")).size(13),
                    text_input(&t("password"), first)
                        .id(PASSWORD_FIELD)
                        .secure(true)
                        .on_input(Message::FirstPasswordInput)
                        .padding(10),
                    text_input(&t("repeat-password"), second)
                        .id(REPEAT_FIELD)
                        .secure(true)
                        .on_input(Message::SecondPasswordInput)
                        .on_submit(Message::SubmitNewPassword)
                        .padding(10),
                    error_text(error),
                    form_buttons(
                        t(if *busy { "working" } else { "save-password" }),
                        (!busy).then_some(Message::SubmitNewPassword),
                    ),
                ]
            }
            Modal::RecoveryCode(code) => column![
                text(t("recovery-title")).size(20),
                text(t("recovery-hint")).size(13),
                container(text(code.clone()).size(24).font(Font::MONOSPACE))
                    .padding(16)
                    .style(container::rounded_box),
                button(text(t("recovery-done"))).on_press(Message::RecoveryNoted),
            ],
            Modal::PhotoChoice(source) => column![
                text(t("photo-choice-title")).size(20),
                text(
                    source
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                )
                .size(13),
                row![
                    button(text(t("insert-photo"))).on_press(Message::InsertPhoto),
                    button(text(t("extract-text"))).on_press(Message::ExtractText),
                    button(text(t("cancel")))
                        .style(button::secondary)
                        .on_press(Message::CancelModal),
                ]
                .spacing(10),
            ],
            Modal::ConfirmDownload(_) => {
                let model = self.settings.ocr_model;
                let hint = t_with(
                    "download-hint",
                    &[
                        ("model", model_title(model)),
                        ("mb", model.megabytes().to_string()),
                    ],
                );
                column![
                    text(t("download-title")).size(20),
                    text(hint).size(13),
                    form_buttons(t("download"), Some(Message::ConfirmDownload)),
                ]
            }
            Modal::Settings => self.settings_form(),
        };
        Some(
            container(form.spacing(14).max_width(520))
                .center(Fill)
                .into(),
        )
    }

    fn settings_form(&self) -> iced::widget::Column<'_, Message> {
        let mut form = column![text(t("settings")).size(20)];
        #[cfg(not(feature = "ocr"))]
        {
            form = form.push(
                column![
                    text(t("ocr-section")).size(16),
                    text(t("ocr-not-included")).size(13),
                ]
                .spacing(8),
            );
        }
        #[cfg(feature = "ocr")]
        {
            let chosen = self.settings.ocr_model;
            let mut models = column![text(t("ocr-section")).size(16)].spacing(8);
            for model in OcrModel::ALL {
                let state = t(if ocr::models_ready(model) {
                    "model-ready"
                } else {
                    "model-missing"
                });
                let label = format!("{} ({state})", t(&format!("model-{}", model.name())));
                models = models.push(iced::widget::radio(
                    label,
                    model,
                    Some(chosen),
                    Message::ChooseModel,
                ));
            }
            let action = if ocr::models_ready(chosen) {
                small_button(t("delete-model"), Some(Message::DeleteModel))
            } else {
                small_button(
                    t(if self.downloading {
                        "working"
                    } else {
                        "download"
                    }),
                    (!self.downloading).then_some(Message::DownloadModel),
                )
            };
            form = form.push(models).push(action);
        }
        form.push(text(t("lock-section")).size(16))
            .push(
                checkbox(self.settings.hide_locked_names)
                    .label(t("hide-names"))
                    .on_toggle(Message::HideLockedNames),
            )
            .push(text(t("hide-names-hint")).size(12))
            .push(button(text(t("close"))).on_press(Message::CancelModal))
    }

    /// Loads note `index` into the editor.
    fn open(&mut self, index: usize) {
        let note = &self.notes[index];
        let text = if note.locked() {
            match (&self.key, std::fs::read(&note.path)) {
                (Some(key), Ok(bytes)) => key.decrypt_text(&bytes),
                (None, _) => Err(t("note-is-locked")),
                (_, Err(error)) => Err(error.to_string()),
            }
        } else {
            storage::read(&note.path).map_err(|error| error.to_string())
        };
        match text {
            Ok(text) => {
                self.content = text_editor::Content::with_text(&text);
                self.current = Some(index);
                self.visual = None;
                self.dirty = false;
                self.status = Status::Saved;
                if !self.reading_photo {
                    self.notice = None;
                }
            }
            Err(error) => self.status = Status::Error(error),
        }
    }

    /// Bookkeeping after the open note's text changed.
    fn edited(&mut self, index: usize) {
        self.dirty = true;
        self.last_edit = Instant::now();
        self.status = Status::Unsaved;
        self.notes[index].title = storage::title_of(&self.content.text());
    }

    /// Writes the open note if it has unsaved changes; a locked note is
    /// encrypted before it touches the disk. False if that failed.
    fn save(&mut self) -> bool {
        let (true, Some(index)) = (self.dirty, self.current) else {
            return true;
        };
        let note = &self.notes[index];
        let text = self.content.text();
        let saved = if note.locked() {
            match &self.key {
                Some(key) => key.encrypt(text.as_bytes()).and_then(|bytes| {
                    storage::write_atomic(&note.path, &bytes).map_err(|error| error.to_string())
                }),
                None => Err(t("note-is-locked")),
            }
        } else {
            storage::save(&note.path, &text).map_err(|error| error.to_string())
        };
        match saved {
            Ok(()) => {
                self.dirty = false;
                self.status = Status::Saved;
                true
            }
            Err(error) => {
                self.status = Status::Error(error);
                false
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
        self.content = text_editor::Content::with_text(text);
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
        self.dirty = false;
        self.status = Status::Saved;
    }

    fn lock(&mut self, index: usize, key: &MasterKey) {
        let text = self.content.text();
        let note = &self.notes[index];
        let base_name = note
            .title
            .as_deref()
            .and_then(storage::file_name_for)
            .unwrap_or_else(|| storage::display_name(&note.path));
        let hide_names = self.settings.hide_locked_names;
        match crypto::lock_note(&self.folder, &note.path, &text, key, hide_names, &base_name) {
            Ok((path, text)) => {
                self.notes[index].path = path;
                self.reload(&text);
                self.notice = Some(t("note-locked"));
            }
            Err(error) => self.status = Status::Error(error),
        }
    }

    fn remove_lock(&mut self, index: usize, key: &MasterKey) {
        let text = self.content.text();
        let note = &self.notes[index];
        let name = storage::display_name(&note.path);
        let base_name = if storage::is_random_name(&name) {
            note.title
                .as_deref()
                .and_then(storage::file_name_for)
                .unwrap_or_else(|| t("untitled"))
        } else {
            name
        };
        match crypto::unlock_note(&self.folder, &note.path, &text, key, &base_name) {
            Ok((path, text)) => {
                self.notes[index].path = path;
                self.reload(&text);
                self.notice = Some(t("note-unlocked"));
            }
            Err(error) => self.status = Status::Error(error),
        }
    }

    fn ask_password(&mut self, then: Option<AfterUnlock>) -> Task<Message> {
        self.after_unlock = then;
        self.modal = Modal::Unlock {
            input: String::new(),
            error: None,
            busy: false,
        };
        operation::focus(PASSWORD_FIELD)
    }

    fn ask_new_password(&mut self, reason: NewPassword) -> Task<Message> {
        self.modal = Modal::NewPassword {
            first: String::new(),
            second: String::new(),
            error: None,
            busy: false,
            reason,
        };
        operation::focus(PASSWORD_FIELD)
    }

    fn close_modal(&mut self) {
        self.modal = Modal::None;
        self.after_unlock = None;
    }

    fn run_after_unlock(&mut self) -> Task<Message> {
        match self.after_unlock.take() {
            Some(AfterUnlock::Open(index)) => {
                self.open(index);
                Task::none()
            }
            Some(AfterUnlock::LockCurrent) => self.update(Message::ToggleLock),
            None => Task::none(),
        }
    }

    /// Locked notes show their titles only while the key is open.
    fn load_locked_titles(&mut self, key: &MasterKey) {
        for note in self.notes.iter_mut().filter(|note| note.locked()) {
            note.title = std::fs::read(&note.path)
                .ok()
                .and_then(|bytes| key.decrypt_text(&bytes).ok())
                .and_then(|text| storage::title_of(&text));
        }
    }

    /// Switches the open Markdown note to the visual view, loading its photos
    /// in the background.
    fn show_visual(&mut self) -> Task<Message> {
        let text = self.content.text();
        let links = storage::photo_links(&text);
        self.visual = Some(Visual {
            items: markdown::parse(&text).collect(),
            photos: HashMap::new(),
        });
        let (folder, key) = (self.folder.clone(), self.key.clone());
        Task::perform(
            blocking(move || photos::load_for_display(&folder, &links, key.as_ref())),
            Message::PhotosShown,
        )
    }

    /// Copies the photo into the notes folder (encrypted for a locked note)
    /// and puts it in the note at the cursor.
    fn insert_photo(&mut self, index: usize, source: &Path) {
        let imported = match &self.key {
            Some(key) if self.notes[index].locked() => {
                crypto::import_photo(&self.folder, source, key, self.settings.hide_locked_names)
            }
            _ => storage::import_photo(&self.folder, source).map_err(|error| error.to_string()),
        };
        match imported {
            Ok(link) => self.insert_at_cursor(index, &format!("![]({link})\n")),
            Err(error) => self.notice = Some(format!("{}: {error}", t("error"))),
        }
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
    /// the end of its file.
    fn add_to_note(&mut self, note: &Path, snippet: &str) {
        match self.current.filter(|&index| self.notes[index].path == note) {
            Some(index) => self.insert_at_cursor(index, snippet),
            None => {
                let appended = match &self.key {
                    _ if !storage::is_locked(note) => {
                        storage::append(note, snippet).map_err(|error| error.to_string())
                    }
                    Some(key) => crypto::append(note, snippet, key),
                    None => Err(t("note-is-locked")),
                };
                if let Err(error) = appended {
                    self.status = Status::Error(error);
                }
            }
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
        let Some(index) = self.current else {
            return Task::none();
        };
        let note = self.notes[index].path.clone();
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
            move |text| Message::PhotoRead { note, text },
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

/// Draws the visual view: the Markdown, with the note's photos in place.
struct NoteViewer<'a> {
    photos: &'a HashMap<String, image::Handle>,
}

impl<'a> markdown::Viewer<'a, Message> for NoteViewer<'a> {
    fn on_link_click(url: markdown::Uri) -> Message {
        Message::LinkClicked(url)
    }

    fn image(
        &self,
        _settings: markdown::Settings,
        url: &'a markdown::Uri,
        _title: &'a str,
        _alt: &markdown::Text,
    ) -> Element<'a, Message> {
        match self.photos.get(url) {
            Some(photo) => image(photo.clone()).into(),
            None => text(t("loading-photo")).size(13).into(),
        }
    }
}

/// "Small", "Medium"... for messages.
fn model_title(model: OcrModel) -> String {
    let name = model.name();
    format!("{}{}", name[..1].to_uppercase(), &name[1..])
}

/// Ctrl+B, Ctrl+I and Ctrl+E (code) in the Markdown text view; every other
/// key works as usual.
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

fn small_button<'a>(label: String, message: Option<Message>) -> Element<'a, Message> {
    button(text(label).size(13))
        .style(button::secondary)
        .on_press_maybe(message)
        .into()
}

fn tool_button<'a>(label: &'a str, font: Font, tool: Tool, hint: String) -> Element<'a, Message> {
    tooltip(
        button(text(label).font(font).size(14))
            .style(button::secondary)
            .padding([4, 10])
            .on_press(Message::Format(tool)),
        container(text(hint).size(12))
            .padding(6)
            .style(container::rounded_box),
        tooltip::Position::Bottom,
    )
    .into()
}

fn form_buttons<'a>(label: String, submit: Option<Message>) -> Element<'a, Message> {
    row![
        button(text(label)).on_press_maybe(submit),
        button(text(t("cancel")))
            .style(button::secondary)
            .on_press(Message::CancelModal),
    ]
    .spacing(10)
    .into()
}

fn error_text(error: &Option<String>) -> Element<'_, Message> {
    match error {
        Some(error) => text(error.clone())
            .size(13)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.palette().danger),
            })
            .into(),
        None => column![].into(),
    }
}

/// Asks the user for a photo.
async fn pick_photo(filter_name: String) -> Option<PathBuf> {
    rfd::AsyncFileDialog::new()
        .add_filter(filter_name, &PHOTO_TYPES)
        .pick_file()
        .await
        .map(|file| file.path().to_path_buf())
}

/// Runs slow work (scrypt, OCR, decoding photos) off the UI thread.
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(work)
        .await
        .expect("background work panicked")
}

#[cfg(test)]
mod tests;
