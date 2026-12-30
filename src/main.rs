mod delivery;
mod document;

use cosmic::app::{Settings, Task};
use cosmic::dialog::file_chooser;
use cosmic::iced::clipboard::dnd::DndAction;
use cosmic::iced::widget::{column, container, row, scrollable};
use cosmic::iced::{Length, Size};
use cosmic::prelude::*;
use cosmic::widget::{self, button, text, text_input};
use cosmic::{Application, Core, Element};
use delivery::{Device, DeviceList, Outcome, Stage};
use document::{Document, dropped_paths};
use std::{
    collections::{HashSet, VecDeque},
    path::PathBuf,
};

struct Launch(Vec<String>);

impl cosmic::app::CosmicFlags for Launch {
    type SubCommand = &'static str;
    type Args = Vec<String>;

    fn action(&self) -> Option<&Self::SubCommand> {
        (!self.0.is_empty()).then_some(&"open")
    }

    fn args(&self) -> Vec<&str> {
        self.0.iter().map(String::as_str).collect()
    }
}

fn main() -> cosmic::iced::Result {
    let arguments = std::env::args_os()
        .skip(1)
        .filter_map(|argument| {
            if let Some(value) = argument.to_str()
                && (value.starts_with("sendtokindle://") || value.starts_with("file://"))
            {
                return Some(value.to_owned());
            }
            let path = std::path::absolute(PathBuf::from(argument)).ok()?;
            url::Url::from_file_path(path).ok().map(Into::into)
        })
        .collect();
    cosmic::app::run_single_instance::<App>(
        Settings::default()
            .size_limits(cosmic::iced::Limits::NONE.min_width(500.).min_height(420.))
            .size(Size::new(760.0, 720.0)),
        Launch(arguments),
    )
}

struct App {
    core: Core,
    prompt: Option<Prompt>,
    documents: Vec<Document>,
    errors: Vec<String>,
    devices: Vec<Device>,
    connected: bool,
    selected: HashSet<String>,
    verifier: Option<String>,
    activation_ready: bool,
    archive: bool,
    convert_pdf: bool,
    working: bool,
    outcomes: Vec<Option<Outcome>>,
    pending: VecDeque<usize>,
    confirm_retry: bool,
    active: Option<usize>,
    stage: Stage,
}

#[derive(Clone)]
enum Message {
    Noop,
    All(bool),
    Ask(Prompt),
    Clear,
    Clean,
    Dismiss,
    Browse,
    PortalDrop(String),
    SignIn,
    SignInReady(Result<String, &'static str>),
    Callback(String),

    Refresh,
    Devices(DeviceList),
    Disconnect,
    Disconnected(Result<(), &'static str>),
    Select(String, bool),
    Archive(bool),
    ConvertPdf(bool),
    Send,
    ConfirmRetry,
    CancelRetry,
    Sent(usize, Outcome),
    Stage(Stage),
    Add(Vec<PathBuf>),
    Error(String),
    Title(usize, String),
    Author(usize, String),
    Remove(usize),
}

impl std::fmt::Debug for Message {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Sign-in messages can contain a verifier or one-time authorization code.
        formatter
            .debug_tuple("Message")
            .field(&std::mem::discriminant(self))
            .finish()
    }
}

impl cosmic::Application for App {
    type Executor = cosmic::executor::Default;
    type Flags = Launch;
    type Message = Message;
    const APP_ID: &'static str = "io.github.gumbarros.SendToKindle";

    fn core(&self) -> &Core {
        &self.core
    }
    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(core: Core, launch: Self::Flags) -> (Self, Task<Message>) {
        let mut app = Self {
            core,
            prompt: None,
            documents: Vec::new(),
            errors: Vec::new(),
            devices: Vec::new(),
            connected: false,
            selected: HashSet::new(),
            verifier: None,
            activation_ready: false,
            archive: true,
            convert_pdf: false,
            working: true,
            outcomes: Vec::new(),
            pending: VecDeque::new(),
            confirm_retry: false,
            active: None,
            stage: Stage::Preparing,
        };
        app.set_header_title("Send to Kindle".into());
        let intake = app.open_arguments(launch.0);
        let title = app.core.main_window_id().map_or_else(Task::none, |id| {
            app.set_window_title("Send to Kindle for COSMIC".into(), id)
        });
        let devices = load_devices(delivery::devices);
        (app, Task::batch([intake, title, devices]))
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::SignIn if self.activation_ready && !self.working && !self.connected => {
                self.working = true;
                self.errors.clear();
                return background(delivery::begin_sign_in, Message::SignInReady);
            }
            Message::SignInReady(result) => {
                self.working = false;
                match result {
                    Ok(verifier) => self.verifier = Some(verifier),
                    Err(error) => self.errors.push(error.into()),
                }
            }
            Message::Callback(callback) => {
                if !self.working && self.verifier.is_some() {
                    match delivery::callback_code(&callback) {
                        Ok(code) => {
                            let verifier = self.verifier.take().expect("pending sign-in");
                            self.working = true;
                            self.errors.clear();
                            return load_devices(move || delivery::finish_sign_in(verifier, code));
                        }
                        Err(error) => self.errors.push(error.into()),
                    }
                }
            }
            Message::Refresh if !self.working => {
                self.working = true;
                self.errors.clear();
                return load_devices(delivery::devices);
            }
            Message::Devices(result) => {
                self.working = false;
                match result {
                    DeviceList::Registered(Ok(devices)) => {
                        self.selected.retain(|id| {
                            devices
                                .iter()
                                .any(|device| &device.device_serial_number == id)
                        });
                        self.connected = true;
                        self.devices = devices;
                    }
                    DeviceList::Registered(Err(error)) => {
                        self.connected = true;
                        self.devices.clear();
                        self.selected.clear();
                        self.errors.push(error);
                    }
                    DeviceList::SignedOut => {
                        self.connected = false;
                        self.devices.clear();
                        self.selected.clear();
                    }
                    DeviceList::Unavailable(error) => {
                        self.devices.clear();
                        self.selected.clear();
                        self.errors.push(error);
                    }
                }
            }
            Message::Disconnect if !self.working => {
                self.prompt = None;
                self.working = true;
                self.errors.clear();
                return background(delivery::disconnect, Message::Disconnected);
            }
            Message::Disconnected(result) => {
                self.working = false;
                self.devices.clear();
                self.selected.clear();
                match result {
                    Ok(()) => self.connected = false,
                    Err(error) => self.errors.push(error.into()),
                }
            }
            Message::Select(id, true) if !self.working => {
                self.selected.insert(id);
            }
            Message::Select(id, false) if !self.working => {
                self.selected.remove(&id);
            }
            Message::Archive(value) if !self.working => self.archive = value,
            Message::ConvertPdf(value) if !self.working => self.convert_pdf = value,
            Message::Send if self.can_send() => {
                if self
                    .outcomes
                    .iter()
                    .any(|outcome| matches!(outcome, Some(Outcome::Unknown)))
                {
                    self.confirm_retry = true;
                } else {
                    return self.start_send();
                }
            }
            Message::ConfirmRetry if self.confirm_retry && self.can_send() => {
                self.confirm_retry = false;
                return self.start_send();
            }
            Message::CancelRetry => {
                self.confirm_retry = false;
                self.prompt = None;
            }
            Message::Ask(p) if !self.working => self.prompt = Some(p),
            Message::Dismiss => self.errors.clear(),
            Message::Clear if !self.working => {
                self.prompt = None;
                self.documents.clear();
                self.outcomes.clear();
            }
            Message::Clean if !self.working => {
                let mut outcomes = self.outcomes.iter();
                self.documents
                    .retain(|_| !matches!(outcomes.next(), Some(Some(Outcome::Accepted))));
                self.outcomes
                    .retain(|o| !matches!(o, Some(Outcome::Accepted)));
            }
            Message::All(v) if !self.working => {
                self.selected.clear();
                if v {
                    self.selected
                        .extend(self.devices.iter().map(|d| d.device_serial_number.clone()));
                }
            }

            Message::Stage(stage) => self.stage = stage,
            Message::Sent(index, outcome) => {
                self.outcomes[index] = Some(outcome);
                return self.next_document();
            }
            Message::PortalDrop(key) => {
                return cosmic::command::file_transfer_receive(key).map(|result| {
                    cosmic::Action::App(match result {
                        Ok(paths) => Message::Add(paths.into_iter().map(PathBuf::from).collect()),
                        Err(_) => Message::Error(
                            "The file transfer portal could not open the dropped files.".into(),
                        ),
                    })
                });
            }
            Message::Browse => {
                return cosmic::task::future(async {
                    match file_chooser::open::Dialog::new()
                        .title("Add documents")
                        .open_files()
                        .await
                    {
                        Ok(response) => Message::Add(
                            response
                                .urls()
                                .iter()
                                .filter_map(|url| url.to_file_path().ok())
                                .collect(),
                        ),
                        Err(file_chooser::Error::Cancelled) => Message::Add(Vec::new()),
                        Err(_) => Message::Error("The file picker could not be opened.".into()),
                    }
                });
            }
            Message::Add(paths) if !paths.is_empty() => {
                self.errors.clear();
                for path in paths {
                    match Document::open(path.clone()) {
                        Ok(doc)
                            if !self
                                .documents
                                .iter()
                                .any(|existing| existing.path == doc.path) =>
                        {
                            self.documents.push(doc);
                            self.outcomes.push(None);
                        }
                        Ok(_) => self
                            .errors
                            .push(format!("Already in queue · {}", path.display())),
                        Err(reason) => self.errors.push(format!("{}: {reason}", path.display())),
                    }
                }
            }
            Message::Add(_) => {}
            Message::Error(error) => self.errors.push(error),
            Message::Title(index, value) if !self.working => {
                if let Some(doc) = self.documents.get_mut(index) {
                    doc.title = value;
                }
            }
            Message::Author(index, value) if !self.working => {
                if let Some(doc) = self.documents.get_mut(index) {
                    doc.author = value;
                }
            }
            Message::Remove(index) if !self.working && index < self.documents.len() => {
                self.documents.remove(index);
                self.outcomes.remove(index);
            }
            _ => {}
        }
        Task::none()
    }

    fn dbus_connection(&mut self, _: zbus::Connection) -> Task<Message> {
        self.activation_ready = true;
        Task::none()
    }

    fn dbus_activation(&mut self, message: cosmic::dbus_activation::Message) -> Task<Message> {
        use cosmic::dbus_activation::Details;
        match message.msg {
            Details::ActivateAction { action, args } if action == "open" => {
                self.open_arguments(args)
            }
            Details::Open { url } => self.open_arguments(url.into_iter().map(Into::into).collect()),
            _ => Task::none(),
        }
    }

    fn header_start(&self) -> Vec<Element<'_, Message>> {
        use widget::menu::{self, Item::*};
        let mut files = vec![Button("Add files…", None, Action::Add)];
        if !self.working && self.accepted() > 0 {
            files.push(Button("Remove accepted files", None, Action::Clean));
        }
        if !self.working && !self.documents.is_empty() {
            files.push(Button("Clear queue…", None, Action::Clear));
        }
        let mut roots = vec![("File", files)];
        if !self.working {
            let mut account = vec![Button("Refresh devices", None, Action::Refresh)];
            if self.connected || !self.errors.is_empty() {
                account.extend([Divider, Button("Disconnect…", None, Action::Disconnect)]);
            }
            roots.push(("Account", account));
        }
        vec![
            menu::bar(
                roots
                    .into_iter()
                    .map(|(name, items)| {
                        menu::Tree::with_children(
                            widget::RcElementWrapper::new(Element::from(menu::root(name))),
                            menu::items(&Default::default(), items),
                        )
                    })
                    .collect(),
            )
            .into(),
        ]
    }

    fn on_escape(&mut self) -> Task<Message> {
        self.update(Message::CancelRetry)
    }

    fn dialog(&self) -> Option<Element<'_, Message>> {
        let (title, body, action) = if self.confirm_retry {
            (
                "Send again?",
                "Amazon may already have accepted a document. Sending again could create a duplicate.",
                button::suggested("Send again").on_press(Message::ConfirmRetry),
            )
        } else {
            match self.prompt? {
                Prompt::Clear => (
                    "Clear queue?",
                    "This removes all documents and edits from the queue. Files on your computer are unchanged.",
                    button::destructive("Clear queue").on_press(Message::Clear),
                ),
                Prompt::Disconnect => (
                    "Disconnect Amazon?",
                    "You’ll need to sign in again to send documents. Your queue will stay here.",
                    button::destructive("Disconnect").on_press(Message::Disconnect),
                ),
            }
        };
        Some(
            widget::dialog()
                .title(title)
                .body(body)
                .primary_action(action)
                .secondary_action(button::standard("Cancel").on_press(Message::CancelRetry))
                .into(),
        )
    }

    fn view(&self) -> Element<'_, Message> {
        use cosmic::iced::Alignment::Center;
        let idle = !self.working;
        let mut content = column![].spacing(12).padding([16, 24]).width(Length::Fill);
        let status = if self.working && self.active.is_none() {
            "Updating account…"
        } else if self.connected {
            "Amazon connected"
        } else if self.verifier.is_some() {
            "Finish signing in in your browser and allow it to open Send to Kindle."
        } else if !self.activation_ready {
            "Waiting for the desktop session…"
        } else {
            "Connect Amazon to see your devices."
        };
        let mut account = row![
            symbol("avatar-default-symbolic"),
            text(status).width(Length::Fill)
        ]
        .spacing(12)
        .align_y(Center);
        if idle {
            account = account.push(if self.connected {
                button::text("Refresh devices").on_press(Message::Refresh)
            } else {
                button::suggested(if self.verifier.is_some() {
                    "Restart sign-in"
                } else {
                    "Sign in to Amazon"
                })
                .on_press_maybe(self.activation_ready.then_some(Message::SignIn))
            });
        }
        let mut destinations = column![account].spacing(12);
        if self.connected {
            destinations = destinations.push(widget::divider::horizontal::default());
            if self.devices.is_empty() {
                destinations = destinations.push(text("No devices listed. Refresh to try again."));
            } else {
                let all = self.selected.len() == self.devices.len();
                destinations = destinations.push(
                    row![
                        text::heading("Send to").width(Length::Fill),
                        button::text(if all { "Deselect all" } else { "Select all" })
                            .on_press_maybe(idle.then_some(Message::All(!all)))
                    ]
                    .align_y(Center),
                );
                for device in &self.devices {
                    let id = device.device_serial_number.clone();
                    let check = widget::checkbox(self.selected.contains(&id))
                        .label(device.device_name.as_str());
                    destinations = destinations.push(if idle {
                        check.on_toggle(move |v| Message::Select(id.clone(), v))
                    } else {
                        check
                    });
                }
            }
        }
        content = content.push(card(destinations));
        let empty = self.documents.is_empty();
        let picker = card(
            row![
                widget::icon::from_name("document-open-symbolic").size(32),
                column![
                    text::heading(if empty {
                        "Drop documents here".into()
                    } else {
                        format!("Documents ({})", self.documents.len())
                    }),
                    text::caption(if empty {
                        "EPUB, PDF, Word, text, HTML or images · Up to 200 MB each"
                    } else {
                        "Drop more files anywhere in the list"
                    })
                ]
                .spacing(4)
                .width(Length::Fill),
                button::standard("Add files…").on_press(Message::Browse)
            ]
            .align_y(Center)
            .spacing(16),
        );
        content = content.push(picker);
        for (i, doc) in self.documents.iter().enumerate() {
            let outcome = &self.outcomes[i];
            let accepted = matches!(outcome, Some(Outcome::Accepted));
            let (icon, label) = match outcome {
                Some(Outcome::Accepted) => ("emblem-ok-symbolic", "Accepted by Amazon"),
                Some(Outcome::Failed(reason)) => ("dialog-error-symbolic", reason.as_str()),
                Some(Outcome::Unknown) => (
                    "dialog-warning-symbolic",
                    "Unconfirmed. Check your Kindle before retrying.",
                ),
                None if self.active == Some(i) => ("send-to-symbolic", self.stage_label()),
                None if doc.title.trim().is_empty() => (
                    "dialog-warning-symbolic",
                    "Enter a title to include this file",
                ),
                None => ("document-text-symbolic", "Ready"),
            };
            let mut details = column![
                row![
                    text::heading(doc.path.file_name().unwrap_or_default().to_string_lossy())
                        .width(Length::Fill),
                    text::caption(file_size(doc.size)),
                    button::text("Remove").on_press_maybe(idle.then_some(Message::Remove(i)))
                ]
                .spacing(12)
                .align_y(Center),
                row![symbol(icon), text::body(label)]
                    .spacing(8)
                    .align_y(Center)
            ]
            .spacing(8);
            if !accepted {
                let title = text_input("Required", &doc.title);
                let author = text_input("Optional", &doc.author);
                details = details.push(
                    row![
                        column![
                            text::caption_heading("Title"),
                            if idle {
                                title.on_input(move |v| Message::Title(i, v))
                            } else {
                                title
                            }
                        ]
                        .spacing(4)
                        .width(Length::Fill),
                        column![
                            text::caption_heading("Author"),
                            if idle {
                                author.on_input(move |v| Message::Author(i, v))
                            } else {
                                author
                            }
                        ]
                        .spacing(4)
                        .width(Length::Fill)
                    ]
                    .spacing(12),
                );
            }
            content = content.push(card(details));
        }
        let archive = widget::checkbox(self.archive).label("Save a copy to my Kindle library");
        let mut options = column![
            text::heading("Delivery options"),
            if idle {
                archive.on_toggle(Message::Archive)
            } else {
                archive
            }
        ]
        .spacing(12);
        if self.documents.iter().any(|d| {
            d.path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
        }) {
            let pdf = widget::checkbox(self.convert_pdf).label("Convert PDFs to Kindle format");
            options = options.push(if idle {
                pdf.on_toggle(Message::ConvertPdf)
            } else {
                pdf
            });
        }
        content = content.push(card(options));
        let drop_zone = widget::dnd_destination::DndDestination::new(
            scrollable(content).height(Length::Fill),
            vec!["text/uri-list".into()],
        )
        .action(DndAction::Copy)
        .preferred_action(DndAction::Copy)
        .on_file_transfer(Message::PortalDrop)
        .on_finish(|_, bytes, _, _, _| {
            let paths = dropped_paths(&bytes);
            if paths.is_empty() {
                Message::Error("Drop local files from your computer.".into())
            } else {
                Message::Add(paths)
            }
        });
        let mut layout = column![drop_zone, widget::divider::horizontal::default()];
        if !self.errors.is_empty() {
            let messages = self
                .errors
                .iter()
                .fold(column![].spacing(6), |c, e| c.push(text(e.as_str())));
            layout = layout.push(
                container(
                    row![
                        symbol("dialog-warning-symbolic"),
                        container(scrollable(messages))
                            .max_height(90)
                            .width(Length::Fill),
                        button::text("Dismiss").on_press(Message::Dismiss)
                    ]
                    .spacing(12),
                )
                .padding([8, 24]),
            );
        }
        let accepted = self.accepted();
        let ready = self.sendable().count();
        let skipped = self.documents.len() - accepted - ready;
        let mut hint = if self.active.is_some() {
            format!(
                "{} · {} remaining",
                self.stage_label(),
                self.pending.len() + 1
            )
        } else if !idle {
            "Updating account…".into()
        } else if empty {
            "Add a document to get started".into()
        } else if accepted == self.documents.len() {
            format!("All {accepted} accepted by Amazon")
        } else if ready == 0 {
            "Enter a document title".into()
        } else if !self.connected {
            "Sign in to send documents".into()
        } else if self.selected.is_empty() {
            "Select at least one device".into()
        } else {
            format!(
                "To {} {}",
                self.selected.len(),
                if self.selected.len() == 1 {
                    "device"
                } else {
                    "devices"
                }
            )
        };
        if skipped > 0 {
            hint.push_str(&format!(" · {skipped} missing a title"));
        }
        let mut summary = column![text::heading(hint)].spacing(4).width(Length::Fill);
        let issues = self
            .outcomes
            .iter()
            .filter(|o| matches!(o, Some(Outcome::Failed(_) | Outcome::Unknown)))
            .count();
        if issues > 0 {
            summary=summary.push(text::caption(format!("{accepted} accepted · {issues} failed or unconfirmed. Review the list before retrying.")));
        } else if accepted > 0 && accepted < self.documents.len() {
            summary = summary.push(text::caption(format!("{accepted} accepted by Amazon")));
        }
        let action = if idle && !empty && accepted == self.documents.len() {
            button::standard("Remove accepted").on_press(Message::Clean)
        } else {
            button::suggested(if self.active.is_some() {
                "Sending…".into()
            } else if ready == 0 {
                "Send".into()
            } else {
                format!("Send {ready} {}", if ready == 1 { "file" } else { "files" })
            })
            .on_press_maybe(self.can_send().then_some(Message::Send))
        };
        layout
            .push(container(row![summary, action].spacing(16).align_y(Center)).padding([16, 24]))
            .into()
    }
}

fn symbol(name: &'static str) -> widget::Icon {
    widget::icon::from_name(name).size(18).into()
}
fn card<'a>(inner: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(inner)
        .width(Length::Fill)
        .padding(16)
        .class(cosmic::theme::Container::Card)
        .into()
}
fn file_size(n: u64) -> String {
    match n {
        0..=999 => format!("{n} B"),
        1000..=999999 => format!("{:.1} KB", n as f64 / 1000.),
        _ => format!("{:.1} MB", n as f64 / 1e6),
    }
}
#[derive(Clone, Copy)]
enum Prompt {
    Clear,
    Disconnect,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Action {
    Add,
    Clean,
    Clear,
    Disconnect,
    Refresh,
}
impl widget::menu::action::MenuAction for Action {
    type Message = Message;
    fn message(&self) -> Message {
        match self {
            Self::Add => Message::Browse,
            Self::Clean => Message::Clean,
            Self::Clear => Message::Ask(Prompt::Clear),
            Self::Disconnect => Message::Ask(Prompt::Disconnect),
            Self::Refresh => Message::Refresh,
        }
    }
}
impl App {
    fn stage_label(&self) -> &'static str {
        match self.stage {
            Stage::Preparing => "Preparing…",
            Stage::Uploading => "Uploading…",
            Stage::Submitting => "Submitting…",
        }
    }
    fn accepted(&self) -> usize {
        self.outcomes
            .iter()
            .filter(|o| matches!(o, Some(Outcome::Accepted)))
            .count()
    }
    fn open_arguments(&mut self, arguments: Vec<String>) -> Task<Message> {
        let mut tasks = Vec::new();
        let mut paths = Vec::new();
        for argument in arguments {
            if argument.starts_with("sendtokindle://") {
                tasks.push(self.update(Message::Callback(argument)));
            } else if let Ok(url) = url::Url::parse(&argument)
                && let Ok(path) = url.to_file_path()
            {
                paths.push(path);
            }
        }
        tasks.push(self.update(Message::Add(paths)));
        Task::batch(tasks)
    }

    fn can_send(&self) -> bool {
        !self.working && !self.selected.is_empty() && self.sendable().next().is_some()
    }
    fn start_send(&mut self) -> Task<Message> {
        self.pending = self.sendable().collect();
        self.next_document()
    }
    fn sendable(&self) -> impl Iterator<Item = usize> + '_ {
        self.documents
            .iter()
            .zip(&self.outcomes)
            .enumerate()
            .filter(|(_, (doc, outcome))| {
                !doc.title.trim().is_empty() && !matches!(outcome, Some(Outcome::Accepted))
            })
            .map(|(index, _)| index)
    }

    fn next_document(&mut self) -> Task<Message> {
        self.active = self.pending.pop_front();
        let Some(index) = self.active else {
            self.working = false;
            return Task::none();
        };
        self.working = true;
        self.outcomes[index] = None;
        let doc = self.documents[index].clone();
        let targets = self.selected.iter().cloned().collect();
        let archive = self.archive;
        let convert_pdf = self.convert_pdf;
        self.stage = Stage::Preparing;
        let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
        let stages = cosmic::task::stream(cosmic::iced::futures::stream::unfold(
            receiver,
            |mut rx| async { rx.recv().await.map(|message| (message, rx)) },
        ));
        let delivery = cosmic::task::future(async move {
            let result_sender = sender.clone();
            let outcome = tokio::task::spawn_blocking(move || {
                delivery::send(doc, targets, archive, convert_pdf, |stage| {
                    let _ = sender.send(Message::Stage(stage));
                })
            })
            .await
            .unwrap_or(Outcome::Unknown);
            let _ = result_sender.send(Message::Sent(index, outcome));
            Message::Noop
        });
        Task::batch([stages, delivery])
    }
}

fn load_devices(operation: impl FnOnce() -> DeviceList + Send + 'static) -> Task<Message> {
    cosmic::task::future(async move {
        Message::Devices(
            tokio::task::spawn_blocking(operation)
                .await
                .unwrap_or_else(|_| {
                    DeviceList::Unavailable("Could not complete the device lookup".into())
                }),
        )
    })
}

fn background<T: Send + 'static>(
    operation: impl FnOnce() -> Result<T, &'static str> + Send + 'static,
    message: impl FnOnce(Result<T, &'static str>) -> Message + Send + 'static,
) -> Task<Message> {
    cosmic::task::future(async move {
        message(
            tokio::task::spawn_blocking(operation)
                .await
                .unwrap_or(Err("Background operation failed")),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_list_failure_keeps_registration_visible() {
        let (mut app, _) = App::init(Core::default(), Launch(Vec::new()));
        let reason = "Kindle Docs device listing: Amazon refused authorization (HTTP 403)";
        let _ = app.update(Message::Devices(DeviceList::Registered(Err(reason.into()))));
        assert!(app.connected);
        assert!(!app.working);
        assert_eq!(app.errors, [reason]);
        assert!(!app.can_send());
    }

    #[test]
    fn activation_ignores_auth_callbacks_without_pending_sign_in() {
        let (mut app, _) = App::init(Core::default(), Launch(Vec::new()));
        let _ = app.update(Message::Devices(DeviceList::Registered(Ok(Vec::new()))));
        let _ = app.dbus_activation(cosmic::dbus_activation::Message {
            activation_token: None,
            desktop_startup_id: None,
            msg: cosmic::dbus_activation::Details::ActivateAction {
                action: "open".into(),
                args: vec!["sendtokindle://callback?openid.oa2.authorization_code=test".into()],
            },
        });
        assert!(!app.working);
        assert!(app.documents.is_empty());
        assert!(app.errors.is_empty());
    }

    #[test]
    fn accepted_documents_stay_out_of_retries_and_unknown_requires_confirmation() {
        let (mut app, _) = App::init(Core::default(), Launch(Vec::new()));
        let _ = app.update(Message::Devices(DeviceList::Registered(Ok(vec![Device {
            device_name: "Reader".into(),
            device_serial_number: "reader".into(),
        }]))));
        let _ = app.update(Message::Select("reader".into(), true));
        for name in ["accepted", "uncertain", "rejected"] {
            app.documents.push(Document {
                path: PathBuf::from(format!("{name}.epub")),
                size: 12,
                title: name.into(),
                author: String::new(),
            });
        }
        app.outcomes = vec![
            Some(Outcome::Accepted),
            Some(Outcome::Unknown),
            Some(Outcome::Failed("Rejected".into())),
        ];

        let _ = app.update(Message::Send);
        assert!(app.confirm_retry);
        assert!(app.active.is_none());
        let _ = app.update(Message::ConfirmRetry);
        assert_eq!(app.active, Some(1));
        assert_eq!(app.pending, [2]);
        let _ = app.update(Message::Sent(1, Outcome::Accepted));
        assert_eq!(app.active, Some(2));
        let _ = app.update(Message::Sent(2, Outcome::Failed("Rejected".into())));
        assert!(!app.working);
        assert!(app.can_send());
    }

    #[test]
    fn queue_cleanup_preserves_unsent_edits_and_results() {
        let (mut app, _) = App::init(Core::default(), Launch(vec![]));
        let _ = app.update(Message::Devices(DeviceList::Registered(Ok(vec![Device {
            device_name: "Reader".into(),
            device_serial_number: "id".into(),
        }]))));
        let _ = app.update(Message::All(true));
        for title in ["First", "Accepted", ""] {
            app.documents.push(Document {
                title: title.into(),
                path: "book.pdf".into(),
                author: "Author".into(),
                size: 1000,
            });
        }
        app.outcomes = vec![
            Some(Outcome::Failed("Retry".into())),
            Some(Outcome::Accepted),
            None,
        ];
        let _ = app.update(Message::Clean);
        assert_eq!(app.documents.len(), 2);
        assert_eq!(app.documents[0].title, "First");
        assert!(matches!(app.outcomes[..], [Some(Outcome::Failed(_)), None]));
        assert_eq!(app.sendable().collect::<Vec<_>>(), [0]);
        assert!(app.can_send());
        let _ = app.update(Message::All(false));
        assert!(!app.can_send());
        let _ = app.update(Message::Ask(Prompt::Clear));
        let _ = app.on_escape();
        assert!(app.prompt.is_none());
        assert_eq!(app.documents.len(), 2);
        let _ = app.update(Message::Ask(Prompt::Clear));
        let _ = app.update(Message::Clear);
        assert!(app.documents.is_empty() && app.outcomes.is_empty());
    }
}
