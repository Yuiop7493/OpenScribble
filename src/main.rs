//! OpenScribble: a local-first notes app. Plain Markdown files in one folder, a native UI
//! (iced, no web view), autosave, text recognition in photos that runs on
//! this computer, and notes you can lock with a password. Google Drive comes
//! later.

// Release builds on Windows open no console window next to the app.
#![cfg_attr(all(not(debug_assertions), not(test)), windows_subsystem = "windows")]

mod crypto;
mod i18n;
mod ocr;
mod storage;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crypto::{MasterKey, UnlockError};
use i18n::t;
use iced::widget::text_editor::{Action, Edit, Motion};
use iced::widget::{
    button, column, container, operation, row, scrollable, text, text_editor, text_input,
};
use iced::{
    Alignment, Element, Fill, Font, Size, Subscription, Task, Theme, highlighter, time, window,
};

/// How long typing has to pause before the open note is written to disk.
const AUTOSAVE_DELAY: Duration = Duration::from_secs(1);

/// Photo formats offered by "Add photo".
const PHOTO_TYPES: [&str; 7] = ["jpg", "jpeg", "png", "webp", "bmp", "tif", "tiff"];

/// Shortest password accepted for locked notes.
const MIN_PASSWORD_CHARS: usize = 8;

/// The first field of the password screens, to put the cursor in it.
const PASSWORD_FIELD: &str = "password";
const REPEAT_FIELD: &str = "password-repeat";

fn main() -> iced::Result {
    ocr::use_app_folder_for_models();
    i18n::init();
    iced::application(App::new, App::update, App::view)
        .title(App::title)
        .theme(Theme::CatppuccinMocha)
        .subscription(App::subscription)
        .exit_on_close_request(false)
        .window_size(Size::new(1000.0, 700.0))
        .run()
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
}

enum Status {
    Saved,
    Unsaved,
    Error(String),
}

/// A screen shown in place of the editor.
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
}

#[derive(Debug, Clone)]
enum Message {
    Select(usize),
    NewNote,
    Edit(Action),
    AutosaveTick,
    CloseRequested,
    AddPhoto,
    PhotoPicked(Option<PathBuf>),
    PhotoRead {
        note: PathBuf,
        text: Result<String, String>,
    },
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
        Self::with_folder(folder)
    }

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
            Message::NewNote => {
                if self.save() {
                    self.close_modal();
                    let path = storage::new_note_path(&self.folder, &t("untitled"));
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
                if let Some(index) = self.current {
                    return self.add_photo(index, &source);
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
                        self.append_to(&note, &format!("{}\n", text.trim()));
                    }
                    Err(error) => self.notice = Some(format!("{}: {error}", t("error"))),
                }
            }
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
                    let title = match (&note.title, note.locked()) {
                        (Some(title), true) => format!("🔒 {title}"),
                        (Some(title), false) => title.clone(),
                        (None, true) => format!("🔒 {}", t("locked-note")),
                        (None, false) => t("untitled"),
                    };
                    let style: fn(&Theme, button::Status) -> button::Style =
                        if self.current == Some(index) {
                            button::secondary
                        } else {
                            button::text
                        };
                    list.push(
                        button(text(title).size(14).wrapping(text::Wrapping::WordOrGlyph))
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
            (None, true) => small_button(t("unlock"), Some(Message::ShowUnlock)).into(),
            (None, false) => column![].into(),
        };

        let sidebar = column![
            button(text(t("new-note")))
                .width(Fill)
                .on_press(Message::NewNote),
            scrollable(list).height(Fill),
            key_buttons,
            text(format!("{}: {}", t("folder"), self.folder.display()))
                .size(11)
                .wrapping(text::Wrapping::WordOrGlyph),
        ]
        .spacing(10)
        .padding(10)
        .width(240);

        let main: Element<'_, Message> = if let Some(form) = self.modal_view() {
            form
        } else if self.current.is_some() {
            text_editor(&self.content)
                .placeholder(t("placeholder"))
                .on_action(Message::Edit)
                .highlight("md", highlighter::Theme::Base16Mocha)
                .size(16)
                .padding(16)
                .height(Fill)
                .into()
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
        let note_open = self.current.is_some() && matches!(self.modal, Modal::None);
        let locked = self.current.is_some_and(|index| self.notes[index].locked());
        let lock_label = t(if locked { "remove-lock" } else { "lock-note" });
        let note_tools = row![
            text(status).size(12).width(Fill),
            small_button(
                lock_label,
                (note_open && !self.reading_photo).then_some(Message::ToggleLock)
            ),
            small_button(
                t("add-photo"),
                (note_open && !self.reading_photo).then_some(Message::AddPhoto)
            ),
        ]
        .spacing(10)
        .align_y(Alignment::Center);

        row![
            container(sidebar).style(|theme: &Theme| {
                container::Style::default()
                    .background(theme.extended_palette().background.weak.color)
            }),
            column![main, note_tools].spacing(6).padding(10),
        ]
        .into()
    }

    /// The password screens, if one is showing.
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
        };
        Some(
            container(form.spacing(14).max_width(460))
                .center(Fill)
                .into(),
        )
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
            None => self.content.perform(Action::Move(Motion::DocumentEnd)),
        }
        self.dirty = false;
        self.status = Status::Saved;
    }

    fn lock(&mut self, index: usize, key: &MasterKey) {
        let text = self.content.text();
        match crypto::lock_note(&self.folder, &self.notes[index].path, &text, key) {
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
        let base_name = self.notes[index]
            .title
            .as_deref()
            .and_then(storage::file_name_for)
            .unwrap_or_else(|| t("untitled"));
        match crypto::unlock_note(
            &self.folder,
            &self.notes[index].path,
            &text,
            key,
            &base_name,
        ) {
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

    /// Copies the photo into the notes folder (encrypted for a locked note),
    /// links it at the end of note `index` and starts reading its text in the
    /// background.
    fn add_photo(&mut self, index: usize, source: &Path) -> Task<Message> {
        let note = self.notes[index].path.clone();
        let imported = match &self.key {
            Some(key) if self.notes[index].locked() => {
                crypto::import_photo(&self.folder, source, key)
            }
            _ => storage::import_photo(&self.folder, source).map_err(|error| error.to_string()),
        };
        match imported {
            Ok(link) => {
                self.append_to(&note, &format!("![]({link})\n"));
                self.reading_photo = true;
                let notice = if ocr::models_ready() {
                    "reading-photo"
                } else {
                    "downloading-models"
                };
                self.notice = Some(t(notice));
                Task::perform(read_text(source.to_path_buf()), move |text| {
                    Message::PhotoRead { note, text }
                })
            }
            Err(error) => {
                self.notice = Some(format!("{}: {error}", t("error")));
                Task::none()
            }
        }
    }

    /// Adds `snippet` at the end of a note: through the editor if it's the
    /// open note, otherwise straight to its file.
    fn append_to(&mut self, note: &Path, snippet: &str) {
        match self.current.filter(|&index| self.notes[index].path == note) {
            Some(index) => {
                let separator = storage::separator(&self.content.text());
                self.content.perform(Action::Move(Motion::DocumentEnd));
                self.content
                    .perform(Action::Edit(Edit::Paste(Arc::new(format!(
                        "{separator}{snippet}"
                    )))));
                self.edited(index);
            }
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
}

fn small_button<'a>(label: String, message: Option<Message>) -> Element<'a, Message> {
    button(text(label).size(13))
        .style(button::secondary)
        .on_press_maybe(message)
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

/// Runs the OCR on a worker thread so the window stays responsive.
async fn read_text(photo: PathBuf) -> Result<String, String> {
    tokio::task::spawn_blocking(move || ocr::read_text(&photo))
        .await
        .map_err(|error| error.to_string())?
}

/// Runs slow work (scrypt takes about a second) off the UI thread.
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(work)
        .await
        .expect("background work panicked")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_folder(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("notes-app-test-{name}-{}", std::process::id()));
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

    #[test]
    fn autosave_waits_for_a_pause_then_writes() {
        i18n::init();
        let folder = test_folder("autosave");
        let mut app = App::with_folder(folder.clone());
        let _ = app.update(Message::NewNote);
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
    fn photo_is_copied_and_linked_then_its_text_added() {
        i18n::init();
        let folder = test_folder("photo");
        let mut app = App::with_folder(folder.clone());
        let _ = app.update(Message::NewNote);
        type_text(&mut app, "# Receipts");
        let note = app.notes[0].path.clone();
        let source = folder.join("My Photo (1).JPG");
        std::fs::write(&source, b"not really a photo").unwrap();

        let _ = app.update(Message::PhotoPicked(Some(source)));
        assert!(folder.join("photos").join("My-Photo--1-.jpg").exists());
        assert!(app.reading_photo);

        let text = Ok("Totale 12,50".to_owned());
        let _ = app.update(Message::PhotoRead { note, text });
        assert_eq!(
            app.content.text(),
            "# Receipts\n\n![](photos/My-Photo--1-.jpg)\n\nTotale 12,50\n"
        );
        assert_eq!(app.notes[0].title.as_deref(), Some("Receipts"));
        assert!(!app.reading_photo);

        std::fs::remove_dir_all(&folder).unwrap();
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
            let picture = ui.snapshot(&Theme::CatppuccinMocha).unwrap();
            let _ = std::fs::remove_file(PathBuf::from(&folder).join(format!("{name}.png")));
            picture
                .matches_image(PathBuf::from(folder).join(name))
                .unwrap();
        }
    }

    /// Clicks and types through the real lock screens with iced's headless
    /// simulator. Only the slow scrypt step is run directly.
    #[test]
    fn lock_screens_work_when_clicked() {
        i18n::init();
        let folder = test_folder("ui");
        let mut app = App::with_folder(folder.clone());
        let _ = app.update(Message::NewNote);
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
        click(&mut app, &format!("🔒 {}", t("locked-note")));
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

        std::fs::remove_dir_all(&folder).unwrap();
    }

    /// The whole lock story: first password, recovery code, locking a note
    /// with a photo, autosave, locking the session, unlocking with the
    /// password, forgetting it, and removing the lock again. The slow
    /// background steps (scrypt) are run directly, as the tasks would.
    #[test]
    fn locked_note_leaves_nothing_in_plain_sight() {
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
        let _ = app.update(Message::NewNote);
        type_text(&mut app, "# Bank PINs\nsecret 4821");
        let source = std::env::temp_dir().join(format!("card-{}.jpg", std::process::id()));
        std::fs::write(&source, b"PHOTO-BYTES-7730").unwrap();
        let _ = app.update(Message::PhotoPicked(Some(source.clone())));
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
        assert_eq!(app.notes[0].title, None);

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
}
