mod audio;
mod bluez;
mod pairing;
mod tray;
mod view;
mod zoom;

use std::sync::Arc;
use std::time::Duration;

use iced::futures::SinkExt;
use iced::{Size, Subscription, Task, window};
use iced_themer::ThemeConfig;
use tokio::sync::{mpsc, oneshot};
use zbus::zvariant::OwnedObjectPath;

const REFRESH_INTERVAL: Duration = Duration::from_secs(4);
const THEME: &str = include_str!("../theme.toml");

fn main() -> iced::Result {
    if std::env::var_os("WGPU_POWER_PREF").is_none() {
        // SAFETY: this runs before starting the UI and its worker threads.
        unsafe { std::env::set_var("WGPU_POWER_PREF", "low") };
    }

    let theme = Arc::new(THEME.parse::<ThemeConfig>().expect("valid embedded theme"));
    let font = theme.font();
    let app = iced::daemon(move || boot(Arc::clone(&theme)), update, view::view)
        .title("Bluetooth Manager")
        .theme(|state: &State, _| state.theme.theme())
        .subscription(subscription)
        .scale_factor(|state, _| state.zoom.scale_factor());

    match font {
        Some(font) => app.default_font(font).run(),
        None => app.run(),
    }
}

struct State {
    theme: Arc<ThemeConfig>,
    zoom: zoom::Zoom,
    window: Option<window::Id>,
    tray_available: bool,
    bluetooth: Option<Result<bluez::Snapshot, String>>,
    audio: Result<Vec<audio::Card>, String>,
    selected_adapter: Option<OwnedObjectPath>,
    scan: Option<bluez::Scan>,
    refreshing: bool,
    refresh_again: bool,
    busy: Option<Operation>,
    pairing: Option<Pairing>,
    error: Option<String>,
    removal: Option<bluez::Device>,
}

enum Operation {
    Running(&'static str),
    Refreshing,
}

impl Operation {
    fn label(&self) -> &'static str {
        match self {
            Self::Running(label) => label,
            Self::Refreshing => "Updating",
        }
    }
}

struct Pairing {
    device_name: String,
    cancel: Option<oneshot::Sender<()>>,
    prompt: Option<pairing::Prompt>,
    input: String,
}

impl State {
    fn snapshot(&self) -> Option<&bluez::Snapshot> {
        self.bluetooth.as_ref()?.as_ref().ok()
    }

    fn adapter(&self) -> Option<&bluez::Adapter> {
        let adapters = &self.snapshot()?.adapters;
        self.selected_adapter
            .as_ref()
            .and_then(|path| adapters.iter().find(|adapter| &adapter.path == path))
            .or_else(|| adapters.first())
    }

    fn idle(&self) -> bool {
        self.busy.is_none() && self.removal.is_none() && !self.refresh_again
    }
}

#[derive(Debug, Clone)]
enum Message {
    Tray(tray::Event),
    CloseRequested(window::Id),
    Refresh,
    Refreshed(
        Result<bluez::Snapshot, String>,
        Result<Vec<audio::Card>, String>,
    ),
    SelectAdapter(bluez::Adapter),
    Bluetooth(bluez::Action),
    ChangeProfile(String, audio::Profile),
    Complete(Result<Option<bluez::Scan>, String>),
    ConfirmRemove(bluez::Device),
    DismissRemove,
    Remove,
    Pair(bluez::Device),
    PairingEvent(pairing::Event),
    PairingInput(String),
    AcceptPairing,
    CancelPairing,
    DismissError,
    Zoom(zoom::Action),
}

fn boot(theme: Arc<ThemeConfig>) -> (State, Task<Message>) {
    let mut state = State {
        theme,
        zoom: zoom::Zoom::default(),
        window: None,
        tray_available: false,
        bluetooth: None,
        audio: Ok(Vec::new()),
        selected_adapter: None,
        scan: None,
        refreshing: false,
        refresh_again: false,
        busy: None,
        pairing: None,
        error: None,
        removal: None,
    };
    let open = open_window(&mut state);
    (state, open)
}

fn subscription(state: &State) -> Subscription<Message> {
    Subscription::batch([
        Subscription::run(tray::events).map(Message::Tray),
        window::close_requests().map(Message::CloseRequested),
        if state.window.is_some() {
            iced::time::every(REFRESH_INTERVAL).map(|_| Message::Refresh)
        } else {
            Subscription::none()
        },
        iced::event::listen_with(|event, _, _| match event {
            iced::Event::Keyboard(iced::keyboard::Event::KeyPressed { key, modifiers, .. }) => {
                zoom::shortcut(&key, modifiers).map(Message::Zoom)
            }
            _ => None,
        }),
    ])
}

fn open_window(state: &mut State) -> Task<Message> {
    if let Some(id) = state.window {
        return window::minimize(id, false).chain(window::gain_focus(id));
    }

    let (id, open) = window::open(window::Settings {
        size: Size::new(880.0, 740.0),
        min_size: Some(Size::new(500.0, 430.0)),
        exit_on_close_request: false,
        platform_specific: window::settings::PlatformSpecific {
            application_id: "btviewer".to_owned(),
            ..Default::default()
        },
        ..Default::default()
    });
    state.window = Some(id);
    Task::batch([open.discard(), refresh(state)])
}

fn refresh(state: &mut State) -> Task<Message> {
    if state.refreshing {
        return Task::none();
    }
    state.refreshing = true;
    Task::perform(
        async { tokio::join!(bluez::snapshot(), audio::cards()) },
        |(bluetooth, audio)| Message::Refreshed(bluetooth, audio),
    )
}

fn update(state: &mut State, message: Message) -> Task<Message> {
    match message {
        Message::Tray(tray::Event::Availability(available)) => {
            state.tray_available = available;
            if !available && state.window.is_none() {
                return open_window(state);
            }
        }
        Message::Tray(tray::Event::Open) => return open_window(state),
        Message::Tray(tray::Event::Quit) => return iced::exit(),
        Message::CloseRequested(id) if state.window == Some(id) => {
            if !state.tray_available {
                return iced::exit();
            }
            state.window = None;
            return window::close(id);
        }
        Message::Refresh => return refresh(state),
        Message::Refreshed(bluetooth, audio) => {
            state.refreshing = false;
            if std::mem::take(&mut state.refresh_again) {
                return refresh(state);
            }
            if let Ok(snapshot) = &bluetooth {
                if state.scan.as_ref().is_some_and(|scan| {
                    scan.owner != snapshot.owner
                        || !snapshot.adapters.iter().any(|adapter| {
                            adapter.path == scan.adapter && adapter.powered && adapter.discovering
                        })
                }) {
                    state.scan = None;
                }
                if state.removal.as_ref().is_some_and(|target| {
                    state
                        .snapshot()
                        .is_none_or(|previous| previous.owner != snapshot.owner)
                        || !snapshot
                            .devices
                            .iter()
                            .any(|device| device.path == target.path)
                }) {
                    state.removal = None;
                }
            } else {
                state.removal = None;
            }
            state.bluetooth = Some(bluetooth);
            state.audio = audio;
            if matches!(state.busy, Some(Operation::Refreshing)) {
                state.busy = None;
            }
        }
        Message::SelectAdapter(adapter) if state.idle() => {
            state.selected_adapter = Some(adapter.path);
        }
        Message::Bluetooth(action) if state.idle() => return start_action(state, action),
        Message::ConfirmRemove(device) if state.idle() => state.removal = Some(device),
        Message::DismissRemove => state.removal = None,
        Message::Remove => {
            if let Some(device) = state.removal.take() {
                return start_action(state, bluez::Action::Remove(device.adapter, device.path));
            }
        }
        Message::ChangeProfile(card, profile) if state.idle() && profile.available => {
            state.busy = Some(Operation::Running("Changing audio profile"));
            state.error = None;
            return Task::perform(audio::set_profile(card, profile.name), |result| {
                Message::Complete(result.map(|()| None))
            });
        }
        Message::Pair(device) if state.idle() => return start_pairing(state, device),
        Message::PairingEvent(event) => {
            if let Some(pairing) = &mut state.pairing
                && pairing.cancel.is_some()
            {
                pairing.input.clear();
                pairing.prompt = match event {
                    pairing::Event::Prompt(prompt) => Some(prompt),
                    pairing::Event::Clear => None,
                };
                if pairing
                    .prompt
                    .as_ref()
                    .is_some_and(|p| p.challenge.accepts_input())
                {
                    return iced::widget::operation::focus(view::PAIRING_INPUT);
                }
            }
        }
        Message::PairingInput(input) => {
            if let Some(pairing) = &mut state.pairing {
                pairing.input = input;
            }
        }
        Message::AcceptPairing => {
            if let Some(pairing) = &mut state.pairing
                && pairing
                    .prompt
                    .as_ref()
                    .is_some_and(|p| p.challenge.valid(&pairing.input))
                && let Some(prompt) = pairing.prompt.take()
            {
                prompt.respond(std::mem::take(&mut pairing.input));
            }
        }
        Message::CancelPairing => {
            if let Some(pairing) = &mut state.pairing
                && let Some(cancel) = pairing.cancel.take()
            {
                let _ = cancel.send(());
                pairing.prompt = None;
                pairing.input.clear();
                state.busy = Some(Operation::Running("Canceling pairing"));
            }
        }
        Message::Complete(result) => {
            state.pairing = None;
            state.busy = Some(Operation::Refreshing);
            match result {
                Ok(Some(scan)) => state.scan = Some(scan),
                Ok(None) => {}
                Err(error) => state.error = Some(error),
            }

            // Reads already in flight can describe the system before the operation.
            state.refresh_again = state.refreshing;
            return refresh(state);
        }
        Message::DismissError => state.error = None,
        Message::Zoom(action) => state.zoom.apply(action),
        _ => {}
    }
    Task::none()
}

fn start_action(state: &mut State, action: bluez::Action) -> Task<Message> {
    let Some(snapshot) = state.snapshot() else {
        return Task::none();
    };
    let owner = snapshot.owner.clone();
    state.busy = Some(Operation::Running(action.label()));
    state.error = None;
    if matches!(action, bluez::Action::StopScan(_)) {
        state.scan = None;
    }
    Task::perform(bluez::execute(action, owner), Message::Complete)
}

fn start_pairing(state: &mut State, device: bluez::Device) -> Task<Message> {
    let Some(snapshot) = state.snapshot() else {
        return Task::none();
    };
    let owner = snapshot.owner.clone();
    let (cancel, canceled) = oneshot::channel();
    state.busy = Some(Operation::Running("Pairing"));
    state.error = None;
    state.pairing = Some(Pairing {
        device_name: device.name,
        cancel: Some(cancel),
        prompt: None,
        input: String::new(),
    });

    let events = iced::stream::channel(4, async move |mut output| {
        let (send, mut receive) = mpsc::unbounded_channel();
        let operation = pairing::pair(device.path, owner, send, canceled);
        tokio::pin!(operation);
        loop {
            tokio::select! {
                result = &mut operation => {
                    let _ = output.send(Message::Complete(result.map(|()| None))).await;
                    break;
                }
                Some(event) = receive.recv() => {
                    if output.send(Message::PairingEvent(event)).await.is_err() {
                        break;
                    }
                }
            }
        }
    });

    Task::run(events, std::convert::identity)
}
