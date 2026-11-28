use std::collections::HashMap;
use std::fmt;
use std::time::Duration;

use serde::Deserialize;
use tokio::process::Command;

use crate::bluez::Device;

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Card {
    pub name: String,
    properties: HashMap<String, String>,
    pub active_profile: Option<String>,
    #[serde(deserialize_with = "parse_profiles")]
    pub profiles: Vec<Profile>,
}

impl Card {
    pub fn for_device<'a>(cards: &'a [Self], device: &Device) -> Option<&'a Self> {
        cards.iter().find(|card| {
            if let Some(path) = card.properties.get("api.bluez5.path") {
                return path == device.path.as_str();
            }
            let address = device.address.replace(':', "_");
            card.name
                .strip_prefix("bluez_card.")
                .is_some_and(|name| name.eq_ignore_ascii_case(&address))
        })
    }

    pub fn active(&self) -> Option<&Profile> {
        let name = self.active_profile.as_ref()?;
        self.profiles.iter().find(|profile| &profile.name == name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Profile {
    pub name: String,
    pub description: String,
    pub available: bool,
    pub sinks: u32,
    pub sources: u32,
}

impl fmt::Display for Profile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.available {
            f.write_str(&self.description)
        } else {
            write!(f, "{} (unavailable)", self.description)
        }
    }
}

#[derive(Deserialize)]
struct ProfileData {
    description: String,
    available: bool,
    sinks: u32,
    sources: u32,
    priority: u32,
}

fn parse_profiles<'de, D>(deserializer: D) -> Result<Vec<Profile>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let mut profiles: Vec<_> = HashMap::<String, ProfileData>::deserialize(deserializer)?
        .into_iter()
        .collect();
    profiles.sort_unstable_by(|(a_name, a), (b_name, b)| {
        b.priority.cmp(&a.priority).then_with(|| a_name.cmp(b_name))
    });
    Ok(profiles
        .into_iter()
        .map(|(name, p)| Profile {
            name,
            description: p.description,
            available: p.available,
            sinks: p.sinks,
            sources: p.sources,
        })
        .collect())
}

pub(crate) async fn cards() -> Result<Vec<Card>, String> {
    let output = pactl(&["--format=json", "list", "cards"]).await?;
    let cards: Vec<Card> = serde_json::from_slice(&output)
        .map_err(|error| format!("Could not read audio profiles: {error}"))?;
    Ok(cards
        .into_iter()
        .filter(|card| {
            card.name.starts_with("bluez_card.") || card.properties.contains_key("api.bluez5.path")
        })
        .collect())
}

pub(crate) async fn set_profile(card: String, profile: String) -> Result<(), String> {
    pactl(&["set-card-profile", &card, &profile])
        .await
        .map(|_| ())
}

async fn pactl(args: &[&str]) -> Result<Vec<u8>, String> {
    let output = tokio::time::timeout(
        Duration::from_secs(4),
        Command::new("pactl")
            .args(args)
            .env("LC_ALL", "C")
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| "The audio server did not respond in time.".to_owned())?
    .map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            "Install pactl to manage audio profiles.".to_owned()
        } else {
            format!("Could not run pactl: {err}")
        }
    })?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(format!(
            "pactl: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}
