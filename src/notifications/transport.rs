//! Sending one delivery to its channel, in the format each service expects.

use laravel::http::client::{self, PendingRequest, reqwest};
use laravel::mail;
use laravel::stream::TryStreamExt;
use serde_json::{Value, json};
use tokio::time::{Instant, timeout};
use url::Url;

use crate::models::Team;
use crate::notifications::{
    AlertEmail, Channel, ChannelKind, ChannelSecrets, Delivery, Message, NotificationSettings, Severity, truncate,
};
use crate::services::public_http::{ResolveError, Resolver};
pub use crate::services::public_http::{is_local_name, is_public_ip};
use crate::support::mail::mail_is_set_up;

/// Why an email channel gets nothing on a panel that cannot send email.
pub const NO_MAIL_SERVER: &str = "Not sent: this panel has no mail server.";

/// Why an attempt failed, in words safe to show on the Notifications page: no URLs, tokens or bodies.
#[derive(Debug)]
pub struct Failure {
    pub status: Option<u16>,
    pub message: String,
    /// Whether another attempt may work: a timeout or a `5xx` may, a `404` or a blocked address won't.
    pub retryable: bool,
}

impl Failure {
    pub(super) fn permanent(message: impl Into<String>) -> Self {
        Self {
            status: None,
            message: message.into(),
            retryable: false,
        }
    }
}

/// A channel this panel has no way to reach, whatever the message is.
pub fn unreachable(channel: &Channel) -> Option<Failure> {
    (channel.kind == ChannelKind::Email && !mail_is_set_up()).then(|| Failure::permanent(NO_MAIL_SERVER))
}

const USER_AGENT: &str = "Sokmo-Notifications/1.0";

/// The reason in a refused message is one sentence.
const MOST_ANSWER: usize = 16 * 1024;

/// Sends the delivery and returns the channel's HTTP status, or `None` for email.
pub async fn send(
    channel: &Channel,
    delivery: &Delivery,
    settings: &NotificationSettings,
) -> Result<Option<u16>, Failure> {
    let message = &*delivery.message;

    match &*channel.secrets {
        ChannelSecrets::Webhook { url, signing_secret } => {
            let body = webhook_body(channel, delivery).to_string();
            let request = guarded_post(url, settings)
                .await?
                .header("x-sokmo-event", event_name(delivery))
                .header("x-sokmo-delivery", delivery.id.to_string())
                .header("x-sokmo-signature-256", signature(signing_secret, body.as_bytes()))
                .body(body, "application/json");
            post(request, settings).await
        }
        ChannelSecrets::Slack { url } => post(client::post(url).json(slack_body(message)), settings).await,
        ChannelSecrets::Discord { url } => post(client::post(url).json(discord_body(message)), settings).await,
        ChannelSecrets::Telegram { bot_token, chat_id } => {
            // The token is checked against Telegram's format when the channel is saved, so it holds no `/`.
            let request = client::post(format!("https://api.telegram.org/bot{bot_token}/sendMessage"))
                .json(telegram_body(chat_id, message));
            post(request, settings).await
        }
        ChannelSecrets::Unknown => Err(Failure::permanent(
            "This version of Sokmo does not know this kind of channel. Update Sokmo to use it.",
        )),
        ChannelSecrets::Email { address } => {
            let team = Team::query()
                .filter(Team::id.eq(channel.team_id))
                .value(Team::name)
                .await
                .ok()
                .flatten()
                .unwrap_or_default();
            let email = AlertEmail::new(channel, &team, delivery);
            match mail::to(address.as_str()).send(email).await {
                Ok(_) => Ok(None),
                Err(error) => Err(Failure {
                    status: None,
                    message: truncate(&format!("The mailer refused the email: {error}"), 500),
                    retryable: true,
                }),
            }
        }
    }
}

/// The `X-Sokmo-Signature-256` header for a body: `sha256=` and the hex HMAC-SHA256 of the raw
/// bytes with the channel's signing secret, the same scheme as GitHub's webhooks.
pub fn signature(secret: &str, body: &[u8]) -> String {
    sokmo_github::webhook::sign(secret.as_bytes(), body)
}

async fn post(request: PendingRequest, settings: &NotificationSettings) -> Result<Option<u16>, Failure> {
    let request = request
        .redact_url()
        .header("user-agent", USER_AGENT)
        .timeout(settings.timeout)
        .configure_transport(|transport| transport.redirect(reqwest::redirect::Policy::none()));

    // The streaming client's own timeout resets for each chunk.
    let answer = timeout(*settings.timeout, async {
        let response = request.stream().await?;
        let code = response.status().as_u16();
        // What stands in a good answer changes nothing, so nobody reads it.
        if response.successful() {
            return Ok((code, None));
        }
        let mut chunks = response.chunks();
        let mut body = Vec::new();
        while let Some(chunk) = chunks.try_next().await? {
            let room = MOST_ANSWER - body.len();
            body.extend_from_slice(&chunk[..chunk.len().min(room)]);
            if body.len() == MOST_ANSWER {
                break;
            }
        }
        Ok::<_, client::Error>((code, Some(body)))
    })
    .await
    .unwrap_or_else(|_| Ok((0, None)));

    match answer {
        Ok((0, _)) => Err(Failure {
            status: None,
            message: "The channel took too long to answer.".to_owned(),
            retryable: true,
        }),
        Ok((code, None)) => Ok(Some(code)),
        Ok((code, Some(body))) => {
            let detail = serde_json::from_slice::<Value>(&body)
                .ok()
                .and_then(|body| {
                    body["description"]
                        .as_str()
                        .map(|text| format!(": {}", truncate(text, 200)))
                })
                .unwrap_or_default();
            Err(Failure {
                status: Some(code),
                message: format!("The channel answered {code}{detail}."),
                retryable: code >= 500 || code == 408 || code == 429,
            })
        }
        Err(client::Error::Invalid(error)) => Err(Failure::permanent(truncate(&error.to_string(), 500))),
        Err(error) => Err(Failure {
            status: None,
            message: truncate(&error.to_string(), 500),
            retryable: true,
        }),
    }
}

/// A `POST` to a webhook URL that may only reach a public address: the name is resolved here,
/// every address it gives must be public, and the request is pinned to those that were checked so
/// a second lookup cannot swap in a private one. Redirects are never followed.
async fn guarded_post(raw: &str, settings: &NotificationSettings) -> Result<PendingRequest, Failure> {
    let url = Url::parse(raw).map_err(|_| Failure::permanent("The webhook URL is not valid."))?;
    if settings.allow_private_urls {
        return Ok(client::post(raw));
    }

    let host = Resolver::default().resolve(&url).await.map_err(|error| match error {
        ResolveError::Blocked => Failure::permanent("Sokmo doesn't send webhooks to private or local addresses."),
        ResolveError::Lookup => Failure::permanent("Sokmo could not look up the webhook's host."),
        ResolveError::Unresolved(name) => Failure {
            status: None,
            message: format!("Sokmo could not resolve {name}."),
            retryable: true,
        },
    })?;

    Ok(host.pin(client::post(raw), Instant::now() + *settings.timeout))
}

fn event_name(delivery: &Delivery) -> String {
    serde_json::to_value(&delivery.event)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn webhook_body(channel: &Channel, delivery: &Delivery) -> Value {
    let message = &*delivery.message;
    let facts: Vec<Value> = message
        .facts
        .iter()
        .map(|fact| json!({"label": fact.label, "value": fact.value}))
        .collect();

    json!({
        "id": delivery.id,
        "event": delivery.event,
        "team_id": channel.team_id,
        "channel_id": channel.id,
        "title": message.title,
        "text": message.text,
        "severity": message.severity,
        "url": message.url,
        "facts": facts,
        "created_at": delivery.created_at,
    })
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The title and the text for `room` characters. A text takes all of it when no facts follow: after quiet hours it is
/// the list of everything that waited.
fn opening(message: &Message, room: usize) -> (String, String) {
    let title = truncate(&message.title, 256);
    let most = if message.facts.iter().all(|fact| fact.data_only) {
        room - title.chars().count()
    } else {
        2000
    };
    (title, truncate(&message.text, most))
}

/// The facts for people that fit into `room` characters, and a last line that counts the others. An alert about
/// many outages comes once, so nobody may think that it names all of them when it does not.
fn fitting(message: &Message, most: usize, room: usize) -> Vec<(String, String)> {
    let facts: Vec<_> = message.facts.iter().filter(|fact| !fact.data_only).collect();
    let mut room = room.saturating_sub(60);
    let mut lines = Vec::new();
    for fact in &facts {
        let line = (truncate(&fact.label, 200), truncate(&fact.value, 1000));
        let length = line.0.chars().count() + line.1.chars().count() + 4;
        if length > room || (lines.len() + 1 == most && facts.len() > most) {
            lines.push((
                format!("And {} more", facts.len() - lines.len()),
                "Open Sokmo to see all of them.".to_owned(),
            ));
            break;
        }
        room -= length;
        lines.push(line);
    }
    lines
}

/// Slack cuts a message at 40,000 characters. Nobody reads that many in a chat.
const SLACK: usize = 8000;

fn slack_body(message: &Message) -> Value {
    let (title, body) = opening(message, SLACK);
    let mut text = format!("*{}*\n{}", escape(&title), escape(&body));
    for (label, value) in fitting(
        message,
        usize::MAX,
        SLACK - title.chars().count() - body.chars().count(),
    ) {
        text.push_str(&format!("\n• {}: {}", escape(&label), escape(&value)));
    }
    if let Some(url) = &message.url {
        text.push_str(&format!("\n<{url}|Open in Sokmo>"));
    }

    json!({ "text": text })
}

fn discord_body(message: &Message) -> Value {
    let color = match message.severity {
        Severity::Info => 0x5865f2,
        Severity::Success => 0x2ea043,
        Severity::Warning => 0xd29922,
        Severity::Danger => 0xda3633,
    };
    // Discord takes 25 fields, and 6,000 characters in one message.
    let (title, text) = opening(message, 4000);
    let fields: Vec<Value> = fitting(message, 25, 5900 - title.chars().count() - text.chars().count())
        .into_iter()
        .map(|(name, value)| json!({ "name": name, "value": value, "inline": true }))
        .collect();

    json!({
        "username": "Sokmo",
        // A reason quoted from a log must not ping anyone, even if it says @everyone.
        "allowed_mentions": { "parse": [] },
        "embeds": [{
            "title": title,
            "description": text,
            "url": message.url,
            "color": color,
            "fields": fields,
        }],
    })
}

/// Telegram takes 4,096 characters and refuses a message with half a tag. So the parts are cut, never the whole.
fn telegram_body(chat_id: &str, message: &Message) -> Value {
    let (title, body) = opening(message, 3900);
    let mut text = format!("<b>{}</b>\n\n{}", escape(&title), telegram_text(&body));
    let facts = fitting(message, usize::MAX, 3900 - title.chars().count() - body.chars().count());
    if !facts.is_empty() {
        text.push('\n');
    }
    for (label, value) in facts {
        text.push_str(&format!("\n{}: {}", escape(&label), telegram_text(&value)));
    }
    if let Some(url) = &message.url {
        let address = escape(url).replace('"', "&quot;");
        // Telegram drops a link to a name without a dot, such as `https://sokmo`. The address then stands in the text.
        let is_link = Url::parse(url).is_ok_and(|url| url.host_str().is_some_and(|host| host.contains(['.', ':'])));
        text.push_str(&if is_link {
            format!("\n\n<a href=\"{address}\">Open in Sokmo</a>")
        } else {
            format!("\n\nOpen in Sokmo: {address}")
        });
    }

    json!({
        "chat_id": chat_id,
        "parse_mode": "HTML",
        "text": text,
        "link_preview_options": { "is_disabled": true },
    })
}

/// Telegram makes a link of a word such as `/up` and sends it to the bot when somebody taps it. Code stays code.
fn telegram_text(text: &str) -> String {
    let words = text.split_inclusive(char::is_whitespace).map(|word| {
        let rest = word.trim_start_matches(['(', '[', '"', '\'']);
        let path = rest.trim_end_matches(|end: char| end.is_whitespace() || ".,:;)]\"'".contains(end));
        if path.len() > 1 && path.starts_with('/') {
            let (before, after) = (&word[..word.len() - rest.len()], &rest[path.len()..]);
            format!("{}<code>{}</code>{}", escape(before), escape(path), escape(after))
        } else {
            escape(word)
        }
    });
    words.collect()
}

pub(super) fn plain_text(message: &Message) -> String {
    let mut text = format!("{}\n\n{}", message.title, message.text);
    if message.facts.iter().any(|fact| !fact.data_only) {
        text.push('\n');
        for fact in message.facts.iter().filter(|fact| !fact.data_only) {
            text.push_str(&format!("\n{}: {}", fact.label, fact.value));
        }
    }
    if let Some(url) = &message.url {
        text.push_str(&format!("\n\n{url}"));
    }

    text
}
