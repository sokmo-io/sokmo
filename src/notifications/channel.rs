use std::ops::Deref;

use laravel::auth::{Access, policy};
use laravel::crypt::Encrypted;
use laravel::db;
use laravel::model::{BelongsTo, FillValue, HasMany, HasOne, model};
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Time;
use laravel::validation::InvalidInput;
use serde::{Deserialize, Serialize};
use url::{Host, Url};

use crate::models::{Team, TeamRole, User, team_access};
use crate::notifications::{Delivery, EventType, MinSeverity, transport};

/// Somewhere the team hears from Sokmo. The URL, token or address it needs lives in `secrets`,
/// encrypted; `target` is a harmless hint for the Notifications page, such as the webhook's host.
#[model(table = "notification_channels")]
pub struct Channel {
    pub id: u64,
    pub team_id: u64,
    pub kind: ChannelKind,
    pub name: String,
    pub target: String,
    #[serde(skip)]
    pub secrets: Encrypted<ChannelSecrets>,
    pub events: ChannelEvents,
    #[default]
    pub min_severity: MinSeverity,
    /// The zone of the times below, such as `Europe/Berlin`.
    #[default]
    pub time_zone: String,
    /// Quiet hours, when both are set. They may run over midnight.
    pub quiet_from: Option<Time>,
    pub quiet_until: Option<Time>,
    /// Whether even "a site is down" waits for the end of the quiet hours.
    #[default]
    pub quiet_holds_down: bool,
    /// When the daily summary comes, or `None` without one.
    pub digest_at: Option<Time>,
    pub next_digest_at: Option<Timestamp>,
    pub last_digest_at: Option<Timestamp>,
    /// Tell this channel when something is down this many minutes and nobody reacted.
    pub escalate_after: Option<i16>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub team: BelongsTo<Team>,
    #[has_many]
    pub deliveries: HasMany<Delivery>,
    #[has_one(latest_of_many)]
    pub latest_delivery: HasOne<Option<Delivery>>,
}

/// The events a channel subscribes to. After an update went back, the row can name one that only the newer
/// version knows: it is left out here and stays in the row.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, laravel::db::Json)]
#[serde(from = "Vec<EventName>", into = "Vec<EventName>")]
pub struct ChannelEvents {
    known: Vec<EventType>,
    unknown: Vec<String>,
}

/// The name saved on a channel or delivery, even after going back to an older panel.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum EventName {
    Known(EventType),
    Unknown(String),
}

impl EventName {
    pub fn known(&self) -> Option<EventType> {
        match self {
            Self::Known(event) => Some(*event),
            Self::Unknown(_) => None,
        }
    }
}

impl From<EventType> for EventName {
    fn from(event: EventType) -> Self {
        Self::Known(event)
    }
}

impl PartialEq<EventType> for EventName {
    fn eq(&self, other: &EventType) -> bool {
        self.known() == Some(*other)
    }
}

impl FillValue<EventName> for EventType {
    async fn fill(self) -> laravel::Result<EventName> {
        Ok(EventName::Known(self))
    }
}

impl db::Decode for EventName {
    fn decode(row: &db::Row, index: usize) -> laravel::Result<Self> {
        let name: String = row.try_get(index)?;
        Ok(serde_json::from_value(name.into())?)
    }
}

impl From<EventName> for db::Value<'_> {
    fn from(name: EventName) -> Self {
        match name {
            EventName::Known(event) => event.into(),
            EventName::Unknown(name) => name.into(),
        }
    }
}

impl From<&EventName> for db::Value<'_> {
    fn from(name: &EventName) -> Self {
        name.clone().into()
    }
}

impl ChannelEvents {
    /// These events in place of the known ones.
    pub fn with(&self, known: Vec<EventType>) -> Self {
        Self {
            known,
            unknown: self.unknown.clone(),
        }
    }
}

impl Deref for ChannelEvents {
    type Target = Vec<EventType>;

    fn deref(&self) -> &Vec<EventType> {
        &self.known
    }
}

impl From<Vec<EventName>> for ChannelEvents {
    fn from(names: Vec<EventName>) -> Self {
        let mut events = Self::default();
        for name in names {
            match name {
                EventName::Known(event) => events.known.push(event),
                EventName::Unknown(name) => events.unknown.push(name),
            }
        }
        events
    }
}

impl From<ChannelEvents> for Vec<EventName> {
    fn from(events: ChannelEvents) -> Self {
        let known = events.known.into_iter().map(EventName::Known);
        known
            .chain(events.unknown.into_iter().map(EventName::Unknown))
            .collect()
    }
}

impl FillValue<ChannelEvents> for Vec<EventType> {
    async fn fill(self) -> laravel::Result<ChannelEvents> {
        Ok(ChannelEvents::default().with(self))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ChannelKind {
    Webhook,
    Slack,
    Discord,
    Telegram,
    Email,
    /// A name from a newer panel. The page shows the channel, and nothing is sent to it.
    #[serde(other)]
    Unknown,
}

/// What a channel needs to send, stored encrypted as JSON.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, laravel::db::Json)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ChannelSecrets {
    /// A JSON `POST`, signed with `signing_secret` in `X-Sokmo-Signature-256`.
    Webhook {
        url: String,
        signing_secret: String,
    },
    Slack {
        url: String,
    },
    Discord {
        url: String,
    },
    Telegram {
        bot_token: String,
        chat_id: String,
    },
    Email {
        address: String,
    },
    /// Of a kind that only a newer panel knows. What it needs stays in the row: never save this one.
    #[serde(other)]
    Unknown,
}

impl Channel {
    /// The channels that this version can send to.
    pub fn known() -> db::Builder<Self> {
        Self::query().filter(Self::kind.is_in(ChannelKind::ALL))
    }

    pub fn subscribes_to(&self, event: EventType) -> bool {
        self.events.contains(&event)
    }

    /// Also for an event that only a newer panel knows. The channel keeps its name.
    pub(super) fn subscribes_to_name(&self, event: &EventName) -> bool {
        match event {
            EventName::Known(event) => self.subscribes_to(*event),
            EventName::Unknown(name) => self.events.unknown.contains(name),
        }
    }
}

impl ChannelKind {
    pub const ALL: [ChannelKind; 5] = [Self::Webhook, Self::Slack, Self::Discord, Self::Telegram, Self::Email];

    pub fn label(self) -> &'static str {
        match self {
            Self::Webhook => "Webhook",
            Self::Slack => "Slack",
            Self::Discord => "Discord",
            Self::Telegram => "Telegram",
            Self::Email => "Email",
            Self::Unknown => "Unknown",
        }
    }

    /// The form fields this kind of channel needs.
    pub fn fields(self) -> &'static [&'static str] {
        match self {
            Self::Webhook | Self::Slack | Self::Discord => &["url"],
            Self::Telegram => &["bot_token", "chat_id"],
            Self::Email => &["email"],
            Self::Unknown => &[],
        }
    }
}

/// The destination fields of the channel form, before they are checked against the channel's kind.
#[derive(Clone, Debug, Default)]
pub struct ChannelSettings {
    pub url: Option<String>,
    pub bot_token: Option<String>,
    pub chat_id: Option<String>,
    pub email: Option<String>,
}

const SLACK_HOSTS: [&str; 1] = ["hooks.slack.com"];
const DISCORD_HOSTS: [&str; 4] = ["discord.com", "discordapp.com", "ptb.discord.com", "canary.discord.com"];

impl ChannelSettings {
    /// Checks the fields `kind` needs and turns them into the channel's secrets and its `target`
    /// hint. A webhook keeps `signing_secret` when one is given, or gets a new one.
    pub fn into_secrets(
        self,
        kind: ChannelKind,
        signing_secret: Option<String>,
        allow_private_urls: bool,
    ) -> Result<(ChannelSecrets, String), InvalidInput> {
        let mut errors = InvalidInput::new();
        let required = |errors: &mut InvalidInput, field: &str, value: Option<String>| {
            let value = value
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty());
            if value.is_none() {
                errors.add(field, format!("The {} field is required.", field.replace('_', " ")));
            }
            value
        };

        let secrets = match kind {
            ChannelKind::Webhook | ChannelKind::Slack | ChannelKind::Discord => {
                let Some(raw) = required(&mut errors, "url", self.url) else {
                    return Err(errors);
                };
                let url = match kind {
                    ChannelKind::Slack => provider_url(&raw, &SLACK_HOSTS, "/services/", "a Slack incoming webhook"),
                    ChannelKind::Discord => provider_url(&raw, &DISCORD_HOSTS, "/api/webhooks/", "a Discord webhook"),
                    _ => webhook_url(&raw, allow_private_urls),
                };
                let url = match url {
                    Ok(url) => url,
                    Err(message) => {
                        errors.add("url", message);
                        return Err(errors);
                    }
                };
                let target = target_for_url(&url, kind);
                let url = url.to_string();
                let secrets = match kind {
                    ChannelKind::Slack => ChannelSecrets::Slack { url },
                    ChannelKind::Discord => ChannelSecrets::Discord { url },
                    _ => ChannelSecrets::Webhook {
                        url,
                        signing_secret: signing_secret.unwrap_or_else(new_signing_secret),
                    },
                };
                return Ok((secrets, target));
            }
            ChannelKind::Telegram => {
                let bot_token = required(&mut errors, "bot_token", self.bot_token);
                let chat_id = required(&mut errors, "chat_id", self.chat_id);
                if bot_token.as_deref().is_some_and(|token| !is_telegram_token(token)) {
                    errors.add(
                        "bot_token",
                        "That doesn't look like a bot token from @BotFather (123456:ABC…).",
                    );
                }
                if chat_id.as_deref().is_some_and(|chat| !is_telegram_chat(chat)) {
                    errors.add(
                        "chat_id",
                        "Use the chat's number (like -1001234567890) or its @username.",
                    );
                }
                match (bot_token, chat_id) {
                    (Some(bot_token), Some(chat_id)) if errors.is_empty() => {
                        ChannelSecrets::Telegram { bot_token, chat_id }
                    }
                    _ => return Err(errors),
                }
            }
            ChannelKind::Email => {
                let Some(address) = required(&mut errors, "email", self.email) else {
                    return Err(errors);
                };
                ChannelSecrets::Email { address }
            }
            ChannelKind::Unknown => {
                errors.add("type", "Choose one of the listed kinds of channel.");
                return Err(errors);
            }
        };

        let target = match &secrets {
            ChannelSecrets::Telegram { chat_id, .. } => format!("Telegram chat {chat_id}"),
            ChannelSecrets::Email { address } => address.clone(),
            _ => String::new(),
        };

        Ok((secrets, target))
    }
}

impl ChannelSecrets {
    /// The form fields these secrets came from, for an update that changes only some of them.
    pub fn settings(&self) -> ChannelSettings {
        let mut settings = ChannelSettings::default();
        match self {
            Self::Webhook { url, .. } | Self::Slack { url } | Self::Discord { url } => settings.url = Some(url.clone()),
            Self::Telegram { bot_token, chat_id } => {
                settings.bot_token = Some(bot_token.clone());
                settings.chat_id = Some(chat_id.clone());
            }
            Self::Email { address } => settings.email = Some(address.clone()),
            Self::Unknown => {}
        }
        settings
    }

    pub fn signing_secret(&self) -> Option<&str> {
        match self {
            Self::Webhook { signing_secret, .. } => Some(signing_secret),
            _ => None,
        }
    }
}

/// A new secret for signing webhook bodies, shown to the owner once.
pub fn new_signing_secret() -> String {
    format!("whsec_{}", laravel::str::random(40))
}

fn webhook_url(raw: &str, allow_private_urls: bool) -> Result<Url, String> {
    public_url(raw, allow_private_urls).map_err(|problem| {
        match problem {
            UrlProblem::Invalid => "Enter a full URL, like https://example.com/hooks/sokmo.",
            UrlProblem::Scheme => "The URL must start with https:// or http://.",
            UrlProblem::Credentials => {
                "Put credentials in the receiver's settings, not in the URL. Sokmo signs every request."
            }
            UrlProblem::Private => "Sokmo doesn't send webhooks to private or local addresses.",
        }
        .to_owned()
    })
}

pub(super) enum UrlProblem {
    Invalid,
    Scheme,
    Credentials,
    Private,
}

/// A URL anyone may run: `http` or `https`, no credentials, and not an address on the panel's own
/// network. Names are checked again when the request is sent, after they resolve.
pub(super) fn public_url(raw: &str, allow_private_urls: bool) -> Result<Url, UrlProblem> {
    let url = Url::parse(raw).map_err(|_| UrlProblem::Invalid)?;

    if !matches!(url.scheme(), "http" | "https") {
        return Err(UrlProblem::Scheme);
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(UrlProblem::Credentials);
    }
    if allow_private_urls {
        return Ok(url);
    }

    let is_private = match url.host() {
        Some(Host::Ipv4(ip)) => !transport::is_public_ip(ip.into()),
        Some(Host::Ipv6(ip)) => !transport::is_public_ip(ip.into()),
        Some(Host::Domain(name)) => transport::is_local_name(name),
        None => true,
    };
    if is_private {
        return Err(UrlProblem::Private);
    }

    Ok(url)
}

/// A URL on one of the provider's own hosts, over `https`, under its webhook path.
fn provider_url(raw: &str, hosts: &[&str], path: &str, what: &str) -> Result<Url, String> {
    let message = || format!("Paste {what} URL (https://{}{path}…).", hosts[0]);
    let url = Url::parse(raw).map_err(|_| message())?;

    let on_host = url.host_str().is_some_and(|host| hosts.contains(&host));
    let fits = url.scheme() == "https"
        && on_host
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.path().starts_with(path)
        && url.path().len() > path.len();

    if fits { Ok(url) } else { Err(message()) }
}

/// The part of a URL the Notifications page may show: the host, never the path that holds the token.
fn target_for_url(url: &Url, kind: ChannelKind) -> String {
    let host = url.host_str().unwrap_or_default();
    match kind {
        ChannelKind::Webhook => match url.port() {
            Some(port) => format!("{}://{host}:{port}/…", url.scheme()),
            None => format!("{}://{host}/…", url.scheme()),
        },
        _ => format!("{host}/…"),
    }
}

fn is_telegram_token(token: &str) -> bool {
    let Some((bot, key)) = token.split_once(':') else {
        return false;
    };

    (5..=15).contains(&bot.len())
        && bot.bytes().all(|byte| byte.is_ascii_digit())
        && (30..=60).contains(&key.len())
        && key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

fn is_telegram_chat(chat: &str) -> bool {
    if let Some(username) = chat.strip_prefix('@') {
        return (5..=32).contains(&username.len())
            && username
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
    }

    let digits = chat.strip_prefix('-').unwrap_or(chat);
    (1..=20).contains(&digits.len()) && digits.bytes().all(|byte| byte.is_ascii_digit())
}

pub struct ChannelPolicy;

#[policy]
impl ChannelPolicy {
    /// Every member may see where alerts go and how deliveries went.
    pub async fn view_any(user: &User) -> laravel::Result<Access> {
        team_access(user, user.current_team_id, TeamRole::can_view).await
    }

    pub async fn create(user: &User) -> laravel::Result<Access> {
        team_access(user, user.current_team_id, TeamRole::can_manage).await
    }

    /// Also for a test message. A channel of an unknown kind keeps what a newer panel saved.
    pub async fn update(user: &User, channel: &Channel) -> laravel::Result<Access> {
        if user.current_team_id == channel.team_id && channel.kind == ChannelKind::Unknown {
            return Ok(Access::deny(
                "This version of Sokmo does not know this kind of channel. Update Sokmo to use it.",
            ));
        }
        team_access(user, channel.team_id, TeamRole::can_manage).await
    }

    pub async fn delete(user: &User, channel: &Channel) -> laravel::Result<Access> {
        team_access(user, channel.team_id, TeamRole::can_manage).await
    }
}
