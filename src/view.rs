use std::hash::{DefaultHasher, Hash, Hasher};

use iced::theme::Palette;
use iced::widget::{
    Column, button, column, container, keyed_column, opaque, pick_list, responsive, row,
    scrollable, stack, text, text_input, toggler,
};
use iced::{Alignment, Border, Color, Element, Fill, Shrink, Theme};

use crate::{Message, Pairing, State, audio, bluez};

const TITLE: f32 = 32.0;
const HEADING: f32 = 19.0;
const BODY: f32 = 16.0;
const SMALL: f32 = 14.0;
const CAPTION: f32 = 13.0;
pub(crate) const PAIRING_INPUT: &str = "pairing-code";

pub(crate) fn view(state: &State) -> Element<'_, Message> {
    let palette = state.theme.theme().palette();
    let mut heading = row![text("Bluetooth").size(TITLE).width(Fill)]
        .spacing(16)
        .align_y(Alignment::Center);
    if let Some(operation) = &state.busy
        && state.pairing.is_none()
    {
        heading = heading.push(
            text(format!("{}…", operation.label()))
                .size(SMALL)
                .color(palette.primary),
        );
    }
    heading = heading.push(action("Refresh", secondary, Some(Message::Refresh)));

    let mut header = column![heading]
        .spacing(10)
        .padding([16, 24])
        .width(Fill)
        .max_width(1000);

    if let Some(error) = &state.error {
        header = header.push(notice(
            row![
                text(error).width(Fill),
                action("Dismiss", button::text, Some(Message::DismissError)),
            ]
            .align_y(Alignment::Center)
            .spacing(12),
            palette.danger,
        ));
    }

    let mut content = column![]
        .spacing(18)
        .padding(iced::padding::horizontal(24).bottom(22))
        .width(Fill)
        .max_width(1000);
    match &state.bluetooth {
        None => content = content.push(notice(text("Reading Bluetooth state…"), palette.primary)),
        Some(Err(error)) => content = content.push(notice(text(error), palette.danger)),
        Some(Ok(snapshot)) => {
            if let Some(adapter) = state.adapter() {
                content = content
                    .push(adapter_panel(state, adapter, snapshot, &palette))
                    .push(device_sections(state, adapter, snapshot, &palette));
            } else {
                content = content.push(notice(
                    text("BlueZ reports no Bluetooth controllers."),
                    palette.warning,
                ));
            }
        }
    }

    let main: Element<'_, Message> = column![
        container(header).center_x(Fill),
        scrollable(container(content).center_x(Fill)).height(Fill),
    ]
    .into();

    let dialog = if let Some(pairing) = &state.pairing {
        Some(pairing_panel(pairing))
    } else {
        state.removal.as_ref().map(|device| {
            column![
                text(format!("Remove {}?", device.name)).size(HEADING),
                text("BlueZ will forget this device and its pairing information.").size(SMALL),
                row![
                    action("Cancel", secondary, Some(Message::DismissRemove)),
                    action("Remove device", button::danger, Some(Message::Remove)),
                ]
                .spacing(8),
            ]
            .spacing(10)
        })
    };

    stack(std::iter::once(main).chain(dialog.map(|dialog| {
        opaque(
            container(scrollable(container(panel(state, dialog)).max_width(480)).height(Shrink))
                .center_x(Fill)
                .center_y(Fill)
                .padding(18)
                .style(move |_| container::Style {
                    background: Some(
                        Color {
                            a: 0.76,
                            ..palette.background
                        }
                        .into(),
                    ),
                    ..Default::default()
                }),
        )
    })))
    .into()
}

fn adapter_panel<'a>(
    state: &'a State,
    adapter: &'a bluez::Adapter,
    snapshot: &'a bluez::Snapshot,
    palette: &Palette,
) -> Element<'a, Message> {
    let idle = state.idle();
    let title: Element<'_, Message> = if snapshot.adapters.len() > 1 && idle {
        pick_list(
            &snapshot.adapters[..],
            Some(adapter),
            Message::SelectAdapter,
        )
        .text_size(BODY)
        .into()
    } else {
        text(&adapter.name).size(HEADING).into()
    };

    let controller = adapter.path.as_str().rsplit('/').next().unwrap_or("");
    let power_label = if adapter.powered {
        "Bluetooth on"
    } else {
        "Bluetooth off"
    };
    let mut power = toggler(adapter.powered).label(power_label).text_size(BODY);
    if idle {
        let path = adapter.path.clone();
        power = power.on_toggle(move |enabled| {
            Message::Bluetooth(bluez::Action::Power(path.clone(), enabled))
        });
    }

    let owning_scan = state
        .scan
        .as_ref()
        .filter(|scan| scan.adapter == adapter.path);
    let scan = if let Some(scan) = owning_scan {
        action(
            "Stop scan",
            secondary,
            idle.then(|| Message::Bluetooth(bluez::Action::StopScan(scan.clone()))),
        )
    } else {
        action(
            "Scan for devices",
            button::primary,
            (idle && adapter.powered && state.scan.is_none())
                .then(|| Message::Bluetooth(bluez::Action::StartScan(adapter.path.clone()))),
        )
    };

    let discoverable = if adapter.discoverable {
        "Hide this computer"
    } else {
        "Make discoverable"
    };
    let status = row![
        badge(
            if adapter.discovering {
                "Scanning"
            } else {
                "Scan idle"
            },
            if adapter.discovering {
                palette.primary
            } else {
                muted(palette.text)
            }
        ),
        badge(
            if adapter.discoverable {
                "Discoverable"
            } else {
                "Hidden"
            },
            if adapter.discoverable {
                palette.success
            } else {
                muted(palette.text)
            }
        ),
        badge(
            if adapter.pairable {
                "Pairable"
            } else {
                "Pairing disabled"
            },
            if adapter.pairable {
                muted(palette.text)
            } else {
                palette.warning
            }
        ),
    ]
    .spacing(7)
    .wrap();

    let mut identity = column![
        title,
        text(format!("{}  ·  {controller}", adapter.address))
            .size(SMALL)
            .color(muted(palette.text)),
    ]
    .spacing(5)
    .width(Fill);

    if let Some(power_state) = adapter.power_state.as_deref()
        && !matches!(power_state, "on" | "off")
    {
        identity = identity.push(
            text(format!("Controller power state: {power_state}"))
                .size(SMALL)
                .color(palette.warning),
        );
    }

    let mut controls = column![
        row![identity, power].align_y(Alignment::Center).spacing(14),
        status,
        row![
            scan,
            action(
                discoverable,
                secondary,
                (idle && adapter.powered).then(|| Message::Bluetooth(bluez::Action::Discoverable(
                    adapter.path.clone(),
                    !adapter.discoverable,
                ))),
            ),
        ]
        .spacing(8)
        .wrap(),
    ]
    .spacing(12);

    if adapter.discovering && owning_scan.is_none() {
        controls = controls.push(
            text("Another application is scanning.")
                .size(SMALL)
                .color(muted(palette.text)),
        );
    } else if !adapter.discovering
        && let Some(scan) = &state.scan
        && let Some(other) = snapshot
            .adapters
            .iter()
            .find(|item| item.path == scan.adapter)
    {
        controls = controls.push(
            text(format!("This app is scanning on {}.", other.name))
                .size(SMALL)
                .color(muted(palette.text)),
        );
    }

    panel(state, controls)
}

fn device_sections<'a>(
    state: &'a State,
    adapter: &'a bluez::Adapter,
    snapshot: &'a bluez::Snapshot,
    palette: &Palette,
) -> Element<'a, Message> {
    let mut connected = Vec::new();
    let mut paired = Vec::new();
    let mut other = Vec::new();
    for device in snapshot
        .devices
        .iter()
        .filter(|device| device.adapter == adapter.path)
    {
        if device.connected {
            connected.push(device);
        } else if device.paired {
            paired.push(device);
        } else {
            other.push(device);
        }
    }

    let sections = [
        ("Connected", "No devices connected.", connected),
        (
            "Paired, disconnected",
            "No disconnected paired devices.",
            paired,
        ),
        (
            "Other devices",
            if adapter.discovering {
                "Waiting for BlueZ to find devices…"
            } else if adapter.powered {
                "Scan to find devices in pairing mode."
            } else {
                "Turn on Bluetooth to scan for devices."
            },
            other,
        ),
    ];

    let palette = *palette;
    column(sections.into_iter().map(|(title, empty, devices)| {
        let heading = row![
            text(title).size(HEADING),
            text(devices.len().to_string())
                .size(SMALL)
                .color(muted(palette.text)),
        ]
        .align_y(Alignment::Center)
        .spacing(10);

        let mut section = column![heading].spacing(8);
        if devices.is_empty() {
            section = section.push(text(empty).size(SMALL).color(muted(palette.text)));
        } else {
            section = section.push(
                keyed_column(devices.into_iter().map(|device| {
                    let mut key = DefaultHasher::new();
                    device.path.hash(&mut key);
                    let card = responsive(move |size| {
                        device_panel(state, adapter, device, &palette, size.width)
                    })
                    .height(Shrink);
                    (key.finish(), card.into())
                }))
                .spacing(8),
            );
        }
        section.into()
    }))
    .spacing(19)
    .into()
}

fn device_panel<'a>(
    state: &'a State,
    adapter: &'a bluez::Adapter,
    device: &'a bluez::Device,
    palette: &Palette,
    width: f32,
) -> Element<'a, Message> {
    let idle = state.idle();
    let available = idle && adapter.powered && !device.blocked;
    let mut statuses = row![badge(
        if device.paired { "Paired" } else { "Unpaired" },
        muted(palette.text)
    ),]
    .spacing(7);

    if device.trusted {
        statuses = statuses.push(badge("Trusted", muted(palette.text)));
    }
    if device.blocked {
        statuses = statuses.push(badge("Blocked", palette.danger));
    }
    if let Some(battery) = device.battery {
        statuses = statuses.push(badge(format!("Battery {battery}%"), palette.success));
    }
    if let Some(rssi) = device.rssi {
        statuses = statuses.push(badge(format!("{rssi} dBm"), muted(palette.text)));
    }

    let connection = if device.connected {
        action(
            "Disconnect",
            secondary,
            (idle && adapter.powered)
                .then(|| Message::Bluetooth(bluez::Action::Disconnect(device.path.clone()))),
        )
    } else {
        action(
            "Connect",
            secondary,
            available.then(|| Message::Bluetooth(bluez::Action::Connect(device.path.clone()))),
        )
    };
    let mut actions = row![].spacing(7);
    if !device.paired {
        actions = actions.push(action(
            "Pair",
            button::primary,
            available.then(|| Message::Pair(device.clone())),
        ));
    }
    actions = actions.push(connection);
    if device.paired || device.trusted || device.connected {
        actions = actions.push(action(
            if device.trusted { "Untrust" } else { "Trust" },
            secondary,
            idle.then(|| {
                Message::Bluetooth(bluez::Action::Trust(device.path.clone(), !device.trusted))
            }),
        ));
    }
    actions = actions.push(action(
        "Remove…",
        button::text,
        idle.then(|| Message::ConfirmRemove(device.clone())),
    ));

    let detail = match device.icon.as_deref() {
        Some("audio-headset" | "audio-headphones") => format!("{}  ·  Headphones", device.address),
        Some("audio-card" | "audio-speakers" | "audio-speaker") => {
            format!("{}  ·  Audio", device.address)
        }
        Some("input-keyboard") => format!("{}  ·  Keyboard", device.address),
        Some("input-mouse") => format!("{}  ·  Mouse", device.address),
        _ => device.address.clone(),
    };

    let info = column![
        text(&device.name).size(BODY),
        text(detail).size(SMALL).color(muted(palette.text)),
        statuses.wrap(),
    ]
    .spacing(4);

    let mut body = if width >= 610.0 {
        column![
            row![info.width(Fill), actions.wrap()]
                .spacing(12)
                .align_y(Alignment::Center)
        ]
    } else {
        column![info, actions.wrap()]
    }
    .spacing(8);

    match &state.audio {
        Ok(cards) => {
            if let Some(card) = audio::Card::for_device(cards, device) {
                body = body.push(profile_panel(card, idle, palette));
            } else if device.audio && device.connected {
                body = body.push(
                    text("The audio server reports no profiles for this device.")
                        .size(SMALL)
                        .color(muted(palette.text)),
                );
            }
        }
        Err(error) if device.audio && device.connected => {
            body = body.push(text(error).size(SMALL).color(palette.warning));
        }
        Err(_) => {}
    }

    panel(state, body)
}

fn profile_panel<'a>(card: &'a audio::Card, idle: bool, palette: &Palette) -> Element<'a, Message> {
    let active = card.active();
    let current_name = active
        .map(|profile| profile.to_string())
        .or_else(|| card.active_profile.clone())
        .unwrap_or_else(|| "None".to_owned());
    let picker: Element<'_, _> = if idle && !card.profiles.is_empty() {
        pick_list(&card.profiles[..], active, move |profile| {
            Message::ChangeProfile(card.name.clone(), profile)
        })
        .text_size(SMALL)
        .placeholder(current_name)
        .into()
    } else {
        text(current_name).size(SMALL).into()
    };

    let mut profile = column![
        row![text("Audio profile").size(SMALL), picker]
            .align_y(Alignment::Center)
            .spacing(10)
            .wrap(),
    ]
    .spacing(6);

    if let Some(active) = active {
        let mode = match (active.sinks > 0, active.sources > 0) {
            (true, true) => "Playback and microphone",
            (true, false) => "Playback only",
            (false, true) => "Microphone only",
            (false, false) => "Audio disabled",
        };
        profile = profile.push(text(mode).size(CAPTION).color(muted(palette.text)));
    }
    profile.into()
}

fn pairing_panel(pairing: &Pairing) -> Column<'_, Message> {
    let mut body =
        column![text(format!("Pair with {}", pairing.device_name)).size(HEADING)].spacing(10);
    let mut buttons = row![action(
        "Cancel",
        secondary,
        pairing.cancel.is_some().then_some(Message::CancelPairing)
    )]
    .spacing(8);

    if let Some(prompt) = &pairing.prompt {
        body = body.push(text(prompt.challenge.description()).size(BODY));
        let valid = prompt.challenge.valid(&pairing.input);
        if prompt.challenge.accepts_input() {
            let mut input = text_input("Code", &pairing.input)
                .id(PAIRING_INPUT)
                .on_input(Message::PairingInput)
                .width(220);
            if valid {
                input = input.on_submit(Message::AcceptPairing);
            }
            body = body.push(input);
        }
        if prompt.needs_reply() {
            buttons = buttons.push(action(
                "Confirm",
                button::primary,
                valid.then_some(Message::AcceptPairing),
            ));
        }
    } else {
        let status = if pairing.cancel.is_some() {
            "Waiting for the device…"
        } else {
            "Canceling pairing…"
        };
        body = body.push(text(status).size(SMALL));
    }

    body.push(buttons)
}

fn panel<'a>(state: &'a State, content: Column<'a, Message>) -> Element<'a, Message> {
    use iced_themer::Themed;
    container(content)
        .padding([14, 16])
        .width(Fill)
        .themed(state.theme.container())
        .into()
}

fn notice<'a>(content: impl Into<Element<'a, Message>>, color: Color) -> Element<'a, Message> {
    container(content)
        .padding([10, 14])
        .width(Fill)
        .style(move |_| container::Style {
            background: Some(Color { a: 0.11, ..color }.into()),
            border: Border {
                color: Color { a: 0.38, ..color },
                width: 1.0,
                radius: 10.0.into(),
            },
            ..Default::default()
        })
        .into()
}

fn badge(label: impl Into<String>, color: Color) -> Element<'static, Message> {
    container(text(label.into()).size(CAPTION).color(color))
        .padding([3, 7])
        .style(move |_| container::Style {
            background: Some(Color { a: 0.09, ..color }.into()),
            border: Border {
                radius: 5.0.into(),
                ..Default::default()
            },
            ..Default::default()
        })
        .into()
}

fn action<'a>(
    label: &'a str,
    style: impl Fn(&iced::Theme, button::Status) -> button::Style + 'a,
    message: Option<Message>,
) -> Element<'a, Message> {
    button(text(label).size(SMALL))
        .padding([7, 11])
        .style(move |theme, status| {
            let mut style = style(theme, status);
            style.border.radius = 7.0.into();
            style
        })
        .on_press_maybe(message)
        .into()
}

fn secondary(theme: &Theme, status: button::Status) -> button::Style {
    let palette = theme.palette();
    let (background, border, foreground) = match status {
        button::Status::Active => (0.08, 0.24, 1.0),
        button::Status::Hovered => (0.17, 0.45, 1.0),
        button::Status::Pressed => (0.24, 0.58, 1.0),
        button::Status::Disabled => (0.03, 0.12, 0.42),
    };

    button::Style {
        background: Some(
            Color {
                a: background,
                ..palette.primary
            }
            .into(),
        ),
        border: Border {
            width: 1.0,
            color: Color {
                a: border,
                ..palette.primary
            },
            ..Default::default()
        },
        text_color: Color {
            a: foreground,
            ..palette.text
        },
        ..Default::default()
    }
}

fn muted(color: Color) -> Color {
    Color { a: 0.72, ..color }
}
