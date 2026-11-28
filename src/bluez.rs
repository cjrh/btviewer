use std::collections::HashMap;
use std::time::Duration;

use zbus::Connection;
use zbus::fdo::ManagedObjects;
use zbus::names::OwnedUniqueName;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

pub(crate) const SERVICE: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";

type Properties = HashMap<String, OwnedValue>;

#[derive(Debug, Clone)]
pub(crate) struct Adapter {
    pub path: OwnedObjectPath,
    pub name: String,
    pub address: String,
    pub powered: bool,
    pub power_state: Option<String>,
    pub discovering: bool,
    pub discoverable: bool,
    pub pairable: bool,
}

impl std::fmt::Display for Adapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.name, self.address)
    }
}

impl PartialEq for Adapter {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Device {
    pub path: OwnedObjectPath,
    pub adapter: OwnedObjectPath,
    pub name: String,
    pub address: String,
    pub paired: bool,
    pub connected: bool,
    pub trusted: bool,
    pub blocked: bool,
    pub audio: bool,
    pub icon: Option<String>,
    pub rssi: Option<i16>,
    pub battery: Option<u8>,
}

#[derive(Debug, Clone)]
pub(crate) struct Snapshot {
    pub owner: OwnedUniqueName,
    pub adapters: Vec<Adapter>,
    pub devices: Vec<Device>,
}

pub(crate) async fn snapshot() -> Result<Snapshot, String> {
    tokio::time::timeout(Duration::from_secs(5), read_snapshot())
        .await
        .map_err(|_| "BlueZ did not respond in time.".to_owned())?
        .map_err(|error| format!("BlueZ: {error}"))
}

async fn read_snapshot() -> zbus::Result<Snapshot> {
    let conn = Connection::system().await?;
    let reply = conn
        .call_method(
            Some(SERVICE),
            "/",
            Some("org.freedesktop.DBus.ObjectManager"),
            "GetManagedObjects",
            &(),
        )
        .await?;
    let owner = reply
        .header()
        .sender()
        .ok_or_else(|| zbus::Error::InvalidReply)?
        .to_owned()
        .into();
    Ok(parse_snapshot(owner, reply.body().deserialize()?))
}

fn parse_snapshot(owner: OwnedUniqueName, objects: ManagedObjects) -> Snapshot {
    let mut adapters = Vec::new();
    let mut devices = Vec::new();

    for (path, interfaces) in objects {
        if let Some(p) = interfaces.get(ADAPTER)
            && let Some(address) = string(p, "Address")
        {
            adapters.push(Adapter {
                path: path.clone(),
                name: string(p, "Alias").unwrap_or_else(|| address.clone()),
                address,
                powered: flag(p, "Powered"),
                power_state: string(p, "PowerState"),
                discovering: flag(p, "Discovering"),
                discoverable: flag(p, "Discoverable"),
                pairable: flag(p, "Pairable"),
            });
        }

        if let Some(p) = interfaces.get(DEVICE)
            && let (Some(address), Some(adapter)) = (
                string(p, "Address"),
                p.get("Adapter")
                    .and_then(|value| <&zbus::zvariant::ObjectPath<'_>>::try_from(value).ok()),
            )
        {
            let icon = string(p, "Icon");
            let audio = icon
                .as_deref()
                .is_some_and(|icon| icon.starts_with("audio-"))
                || p.get("UUIDs")
                    .and_then(|value| value.try_clone().ok())
                    .and_then(|value| Vec::<String>::try_from(value).ok())
                    .is_some_and(|uuids| {
                        uuids.iter().any(|uuid| {
                            matches!(
                                uuid.get(..8),
                                Some(
                                    "00001108"
                                        | "0000110a"
                                        | "0000110b"
                                        | "0000111e"
                                        | "0000111f"
                                        | "0000184e"
                                        | "00001850"
                                )
                            )
                        })
                    });
            devices.push(Device {
                path,
                adapter: adapter.to_owned().into(),
                name: string(p, "Alias").unwrap_or_else(|| address.clone()),
                address,
                paired: flag(p, "Paired"),
                connected: flag(p, "Connected"),
                trusted: flag(p, "Trusted"),
                blocked: flag(p, "Blocked"),
                audio,
                icon,
                rssi: p.get("RSSI").and_then(|value| i16::try_from(value).ok()),
                battery: interfaces
                    .get("org.bluez.Battery1")
                    .and_then(|props| props.get("Percentage"))
                    .and_then(|value| u8::try_from(value).ok()),
            });
        }
    }

    adapters.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    devices.sort_unstable_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.path.cmp(&b.path))
    });
    Snapshot {
        owner,
        adapters,
        devices,
    }
}

fn string(p: &Properties, field: &str) -> Option<String> {
    let value = <&str>::try_from(p.get(field)?).ok()?;
    (!value.is_empty()).then(|| value.to_owned())
}

fn flag(p: &Properties, field: &str) -> bool {
    p.get(field)
        .and_then(|value| bool::try_from(value).ok())
        .unwrap_or_default()
}

#[derive(Debug, Clone)]
pub(crate) enum Action {
    Power(OwnedObjectPath, bool),
    Discoverable(OwnedObjectPath, bool),
    Connect(OwnedObjectPath),
    Disconnect(OwnedObjectPath),
    Remove(OwnedObjectPath, OwnedObjectPath),
    Trust(OwnedObjectPath, bool),
    StartScan(OwnedObjectPath),
    StopScan(Scan),
}

impl Action {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Power(_, true) => "Turning Bluetooth on",
            Self::Power(_, false) => "Turning Bluetooth off",
            Self::Discoverable(_, _) => "Updating discoverability",
            Self::Connect(_) => "Connecting",
            Self::Disconnect(_) => "Disconnecting",
            Self::Remove(_, _) => "Removing device",
            Self::Trust(_, _) => "Updating trust",
            Self::StartScan(_) => "Starting scan",
            Self::StopScan(_) => "Stopping scan",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Scan {
    pub adapter: OwnedObjectPath,
    pub owner: OwnedUniqueName,
    connection: Connection,
}

pub(crate) async fn execute(
    action: Action,
    owner: OwnedUniqueName,
) -> Result<Option<Scan>, String> {
    let wait = if matches!(action, Action::Connect(_)) {
        45
    } else {
        12
    };
    tokio::time::timeout(Duration::from_secs(wait), perform(action, owner))
        .await
        .map_err(|_| "BlueZ did not respond in time.".to_owned())?
        .map_err(|error| format!("BlueZ: {error}"))
}

async fn perform(action: Action, owner: OwnedUniqueName) -> zbus::Result<Option<Scan>> {
    if let Action::StopScan(scan) = action {
        let result = scan
            .connection
            .call_method(
                Some(&scan.owner),
                &scan.adapter,
                Some(ADAPTER),
                "StopDiscovery",
                &(),
            )
            .await;
        // The socket owns the discovery session, including when StopDiscovery fails.
        let _ = scan.connection.close().await;
        result?;
        return Ok(None);
    }

    let connection = Connection::system().await?;
    match action {
        Action::Power(path, powered) => {
            set_bool(&connection, &owner, &path, ADAPTER, "Powered", powered).await?;
        }
        Action::Discoverable(path, discoverable) => {
            set_bool(
                &connection,
                &owner,
                &path,
                ADAPTER,
                "Discoverable",
                discoverable,
            )
            .await?;
        }
        Action::Trust(path, trusted) => {
            set_bool(&connection, &owner, &path, DEVICE, "Trusted", trusted).await?;
        }
        Action::Connect(path) => {
            device_method(&connection, &owner, &path, "Connect").await?;
        }
        Action::Disconnect(path) => {
            device_method(&connection, &owner, &path, "Disconnect").await?;
        }
        Action::Remove(adapter, device) => {
            connection
                .call_method(
                    Some(&owner),
                    &adapter,
                    Some(ADAPTER),
                    "RemoveDevice",
                    &(device,),
                )
                .await?;
        }
        Action::StartScan(adapter) => {
            connection
                .call_method(Some(&owner), &adapter, Some(ADAPTER), "StartDiscovery", &())
                .await?;
            return Ok(Some(Scan {
                adapter,
                owner,
                connection,
            }));
        }
        Action::StopScan(_) => unreachable!(),
    }
    Ok(None)
}

async fn set_bool(
    connection: &Connection,
    owner: &OwnedUniqueName,
    path: &OwnedObjectPath,
    interface: &str,
    property: &str,
    value: bool,
) -> zbus::Result<()> {
    connection
        .call_method(
            Some(owner),
            path,
            Some("org.freedesktop.DBus.Properties"),
            "Set",
            &(interface, property, Value::Bool(value)),
        )
        .await?;
    Ok(())
}

pub(crate) async fn device_method(
    connection: &Connection,
    owner: &OwnedUniqueName,
    device: &OwnedObjectPath,
    method: &str,
) -> zbus::Result<()> {
    connection
        .call_method(Some(owner), device, Some(DEVICE), method, &())
        .await?;
    Ok(())
}
