use std::time::Duration;

use tokio::sync::{mpsc, oneshot};
use zbus::message::Header;
use zbus::names::OwnedUniqueName;
use zbus::zvariant::{ObjectPath, OwnedObjectPath};
use zbus::{Connection, DBusError, interface};

use crate::bluez;

const AGENT_PATH: &str = "/io/github/btviewer/PairingAgent";

#[derive(Debug, Clone)]
pub(crate) enum Challenge {
    Pin,
    Passkey,
    Confirm(u32),
    Authorize,
    AuthorizeService(String),
    DisplayPin(String),
    DisplayPasskey { code: u32, entered: u16 },
}

impl Challenge {
    pub fn description(&self) -> String {
        match self {
            Self::Pin => "Enter the PIN shown on the device.".to_owned(),
            Self::Passkey => "Enter the six-digit passkey shown on the device.".to_owned(),
            Self::Confirm(code) => format!("Confirm that the device shows {code:06}."),
            Self::Authorize => "Allow this device to pair with this computer?".to_owned(),
            Self::AuthorizeService(uuid) => {
                format!("Allow the device to use Bluetooth service {uuid}?")
            }
            Self::DisplayPin(pin) => format!("Type {pin} on the device, then press Enter."),
            Self::DisplayPasskey { code, entered } => {
                format!(
                    "Type {code:06} on the device, then press Enter. Digits entered: {entered}/6."
                )
            }
        }
    }

    pub fn accepts_input(&self) -> bool {
        matches!(self, Self::Pin | Self::Passkey)
    }

    pub fn valid(&self, input: &str) -> bool {
        match self {
            Self::Pin => {
                (1..=16).contains(&input.len()) && input.bytes().all(|b| b.is_ascii_alphanumeric())
            }
            Self::Passkey => input.len() == 6 && input.bytes().all(|b| b.is_ascii_digit()),
            _ => true,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Prompt {
    pub challenge: Challenge,
    reply: Option<mpsc::Sender<String>>,
}

impl Prompt {
    pub fn needs_reply(&self) -> bool {
        self.reply.is_some()
    }

    pub fn respond(&self, response: String) {
        if let Some(reply) = &self.reply {
            let _ = reply.try_send(response);
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum Event {
    Prompt(Prompt),
    Clear,
}

#[derive(Debug, DBusError)]
#[zbus(prefix = "org.bluez.Error")]
enum AgentError {
    Rejected(String),
    Canceled(String),
    #[zbus(error)]
    ZBus(zbus::Error),
}

struct Agent {
    bluez: OwnedUniqueName,
    device: OwnedObjectPath,
    events: mpsc::UnboundedSender<Event>,
}

impl Agent {
    fn check(
        &self,
        header: &Header<'_>,
        device: Option<&ObjectPath<'_>>,
    ) -> Result<(), AgentError> {
        if header.sender() != Some(&*self.bluez)
            || device.is_some_and(|path| path.as_str() != self.device.as_str())
        {
            return Err(AgentError::Rejected(
                "Unexpected pairing request".to_owned(),
            ));
        }
        Ok(())
    }

    async fn ask(&self, challenge: Challenge) -> Result<String, AgentError> {
        let (reply, mut answer) = mpsc::channel(1);
        self.events
            .send(Event::Prompt(Prompt {
                challenge,
                reply: Some(reply),
            }))
            .map_err(|_| AgentError::Canceled("Pairing window closed".to_owned()))?;
        answer
            .recv()
            .await
            .ok_or_else(|| AgentError::Canceled("Pairing prompt closed".to_owned()))
    }

    fn display(&self, challenge: Challenge) {
        let _ = self.events.send(Event::Prompt(Prompt {
            challenge,
            reply: None,
        }));
    }

    fn clear(&self) {
        let _ = self.events.send(Event::Clear);
    }
}

#[interface(name = "org.bluez.Agent1")]
impl Agent {
    fn release(&self, #[zbus(header)] header: Header<'_>) -> Result<(), AgentError> {
        self.check(&header, None)?;
        self.clear();
        Ok(())
    }

    fn cancel(&self, #[zbus(header)] header: Header<'_>) -> Result<(), AgentError> {
        self.check(&header, None)?;
        self.clear();
        Ok(())
    }

    async fn request_pin_code(
        &self,
        device: ObjectPath<'_>,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<String, AgentError> {
        self.check(&header, Some(&device))?;
        self.ask(Challenge::Pin).await
    }

    fn display_pin_code(
        &self,
        device: ObjectPath<'_>,
        pin: String,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(), AgentError> {
        self.check(&header, Some(&device))?;
        self.display(Challenge::DisplayPin(pin));
        Ok(())
    }

    async fn request_passkey(
        &self,
        device: ObjectPath<'_>,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<u32, AgentError> {
        self.check(&header, Some(&device))?;
        self.ask(Challenge::Passkey)
            .await?
            .parse()
            .map_err(|_| AgentError::Rejected("Invalid passkey".to_owned()))
    }

    fn display_passkey(
        &self,
        device: ObjectPath<'_>,
        code: u32,
        entered: u16,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(), AgentError> {
        self.check(&header, Some(&device))?;
        self.display(Challenge::DisplayPasskey { code, entered });
        Ok(())
    }

    async fn request_confirmation(
        &self,
        device: ObjectPath<'_>,
        code: u32,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(), AgentError> {
        self.check(&header, Some(&device))?;
        self.ask(Challenge::Confirm(code)).await.map(drop)
    }

    async fn request_authorization(
        &self,
        device: ObjectPath<'_>,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(), AgentError> {
        self.check(&header, Some(&device))?;
        self.ask(Challenge::Authorize).await.map(drop)
    }

    async fn authorize_service(
        &self,
        device: ObjectPath<'_>,
        uuid: String,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(), AgentError> {
        self.check(&header, Some(&device))?;
        self.ask(Challenge::AuthorizeService(uuid)).await.map(drop)
    }
}

pub(crate) async fn pair(
    device: OwnedObjectPath,
    owner: OwnedUniqueName,
    events: mpsc::UnboundedSender<Event>,
    mut cancel: oneshot::Receiver<()>,
) -> Result<(), String> {
    let register = async {
        let conn = Connection::system().await?;
        conn.object_server()
            .at(
                AGENT_PATH,
                Agent {
                    bluez: owner.clone(),
                    device: device.clone(),
                    events,
                },
            )
            .await?;
        conn.call_method(
            Some(&owner),
            "/org/bluez",
            Some("org.bluez.AgentManager1"),
            "RegisterAgent",
            &(
                ObjectPath::from_static_str_unchecked(AGENT_PATH),
                "KeyboardDisplay",
            ),
        )
        .await?;
        Ok::<_, zbus::Error>(conn)
    };

    let conn = tokio::select! {
        _ = &mut cancel => return Ok(()),
        result = tokio::time::timeout(Duration::from_secs(8), register) => {
            result.map_err(|_| "Bluetooth pairing agent did not start in time.".to_owned())?
                .map_err(|error| format!("BlueZ pairing agent: {error}"))?
        }
    };

    let result = tokio::select! {
        biased;
        _ = &mut cancel => {
            cancel_pairing(&conn, &owner, &device).await;
            Ok(())
        }
        result = bluez::device_method(&conn, &owner, &device, "Pair") => {
            result.map_err(|error| format!("BlueZ pairing: {error}"))
        }
        _ = tokio::time::sleep(Duration::from_secs(90)) => {
            cancel_pairing(&conn, &owner, &device).await;
            Err("Bluetooth pairing timed out.".to_owned())
        }
    };

    let _ = conn.close().await;
    result
}

async fn cancel_pairing(conn: &Connection, owner: &OwnedUniqueName, device: &OwnedObjectPath) {
    let _ = tokio::time::timeout(
        Duration::from_secs(4),
        bluez::device_method(conn, owner, device, "CancelPairing"),
    )
    .await;
}
