//! Sending one delivery to its channel, in the format each service expects.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs};

use laravel::http::client::{self, PendingRequest, reqwest};
use laravel::mail::{self, Mailable, Message as Email};
use laravel::task;
use serde_json::{Value, json};
use url::{Host, Url};

use crate::notifications::{Channel, ChannelSecrets, Delivery, Message, NotificationSettings, Severity, truncate};

/// Why an attempt failed, in words safe to show on the settings page: no URLs, tokens or bodies.
#[derive(Debug)]
pub struct Failure {
    pub status: Option<u16>,
    pub message: String,
    /// Whether another attempt may work: a timeout or a `5xx` may, a `404` or a blocked address won't.
    pub retryable: bool,
}

impl Failure {
    fn permanent(message: impl Into<String>) -> Self {
        Self {
            status: None,
            message: message.into(),
            retryable: false,
        }
    }
}

const USER_AGENT: &str = "Sokmo-Notifications/1.0";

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
        ChannelSecrets::Email { address } => {
            let email = AlertEmail {
                subject: message.title.clone(),
                text: plain_text(message),
            };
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

    match request.await {
        Ok(response) if response.successful() => Ok(Some(response.status().as_u16())),
        Ok(response) => {
            let code = response.status().as_u16();
            let detail = response
                .json::<Value>()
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
/// every address it gives must be public, and the request is pinned to the one that was checked so
/// a second lookup cannot swap in a private one. Redirects are never followed.
async fn guarded_post(raw: &str, settings: &NotificationSettings) -> Result<PendingRequest, Failure> {
    let url = Url::parse(raw).map_err(|_| Failure::permanent("The webhook URL is not valid."))?;
    if settings.allow_private_urls {
        return Ok(client::post(raw));
    }

    let blocked = || Failure::permanent("Sokmo doesn't send webhooks to private or local addresses.");
    let port = url.port_or_known_default().unwrap_or(443);
    match url.host() {
        Some(Host::Ipv4(ip)) if is_public_ip(ip.into()) => Ok(client::post(raw)),
        Some(Host::Ipv6(ip)) if is_public_ip(ip.into()) => Ok(client::post(raw)),
        Some(Host::Domain(name)) if !is_local_name(name) => {
            let name = name.to_owned();
            let lookup = name.clone();
            let addresses: Vec<SocketAddr> = task::spawn_blocking(move || {
                (lookup.as_str(), port)
                    .to_socket_addrs()
                    .map(Iterator::collect)
                    .unwrap_or_default()
            })
            .await
            .map_err(|_| Failure::permanent("Sokmo could not look up the webhook's host."))?;

            let Some(first) = addresses.first().copied() else {
                return Err(Failure {
                    status: None,
                    message: format!("Sokmo could not resolve {name}."),
                    retryable: true,
                });
            };
            if addresses.iter().any(|address| !is_public_ip(address.ip())) {
                return Err(blocked());
            }

            Ok(client::post(raw).configure_transport(move |transport| transport.resolve(&name, first)))
        }
        _ => Err(blocked()),
    }
}

/// Whether an address is on the public internet, not loopback, private, link-local (cloud
/// metadata lives there), shared, multicast or reserved.
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_public_v4(ip),
        IpAddr::V6(ip) => {
            if let Some(v4) = ip.to_ipv4_mapped() {
                return is_public_v4(v4);
            }
            let segments = ip.segments();
            let embedded_v4 = |high: u16, low: u16| Ipv4Addr::from((u32::from(high) << 16) | u32::from(low));
            // NAT64 (64:ff9b::/96) and 6to4 (2002::/16) reach an IPv4 address.
            if segments[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
                return is_public_v4(embedded_v4(segments[6], segments[7]));
            }
            if segments[0] == 0x2002 {
                return is_public_v4(embedded_v4(segments[1], segments[2]));
            }

            !(ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_multicast()
                || (segments[0] & 0xfe00) == 0xfc00
                || (segments[0] & 0xffc0) == 0xfe80
                || (segments[0] & 0xffc0) == 0xfec0)
        }
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();

    !(a == 0
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_multicast()
        || (a == 100 && (64..128).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && (18..20).contains(&b))
        || a >= 240)
}

/// Names that point inside the network: `localhost`, single labels such as `redis`, and
/// suffixes such as `.internal` and `.local`.
pub fn is_local_name(name: &str) -> bool {
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    let local_suffixes = [
        ".localhost",
        ".local",
        ".internal",
        ".lan",
        ".home.arpa",
        ".localdomain",
    ];

    name == "localhost" || !name.contains('.') || local_suffixes.iter().any(|suffix| name.ends_with(suffix))
}

/// The email a channel of kind `email` receives: plain text, no template.
pub struct AlertEmail {
    pub subject: String,
    pub text: String,
}

impl Mailable for AlertEmail {
    fn build(&self) -> laravel::Result<Email> {
        Ok(Email::new().subject(&self.subject).text(&self.text))
    }
}

fn event_name(delivery: &Delivery) -> String {
    serde_json::to_value(delivery.event)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn webhook_body(channel: &Channel, delivery: &Delivery) -> Value {
    let message = &*delivery.message;

    json!({
        "id": delivery.id,
        "event": delivery.event,
        "team_id": channel.team_id,
        "channel_id": channel.id,
        "title": message.title,
        "text": message.text,
        "severity": message.severity,
        "url": message.url,
        "facts": message.facts,
        "created_at": delivery.created_at,
    })
}

fn slack_body(message: &Message) -> Value {
    let escape = |text: &str| text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let mut text = format!("*{}*\n{}", escape(&message.title), escape(&message.text));
    for fact in &message.facts {
        text.push_str(&format!("\n• {}: {}", escape(&fact.label), escape(&fact.value)));
    }
    if let Some(url) = &message.url {
        text.push_str(&format!("\n<{url}|Open in Sokmo>"));
    }

    json!({ "text": truncate(&text, 3000) })
}

fn discord_body(message: &Message) -> Value {
    let color = match message.severity {
        Severity::Info => 0x5865f2,
        Severity::Success => 0x2ea043,
        Severity::Warning => 0xd29922,
        Severity::Danger => 0xda3633,
    };
    let fields: Vec<Value> = message
        .facts
        .iter()
        .take(10)
        .map(|fact| json!({ "name": truncate(&fact.label, 256), "value": truncate(&fact.value, 1024), "inline": true }))
        .collect();

    json!({
        "username": "Sokmo",
        // A reason quoted from a log must not ping anyone, even if it says @everyone.
        "allowed_mentions": { "parse": [] },
        "embeds": [{
            "title": truncate(&message.title, 256),
            "description": truncate(&message.text, 4000),
            "url": message.url,
            "color": color,
            "fields": fields,
        }],
    })
}

fn telegram_body(chat_id: &str, message: &Message) -> Value {
    json!({
        "chat_id": chat_id,
        "text": truncate(&plain_text(message), 4000),
        "disable_web_page_preview": true,
    })
}

fn plain_text(message: &Message) -> String {
    let mut text = format!("{}\n\n{}", message.title, message.text);
    if !message.facts.is_empty() {
        text.push('\n');
        for fact in &message.facts {
            text.push_str(&format!("\n{}: {}", fact.label, fact.value));
        }
    }
    if let Some(url) = &message.url {
        text.push_str(&format!("\n\n{url}"));
    }

    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webhook_destinations_exclude_local_and_embedded_private_addresses() {
        for ip in [
            "::ffff:127.0.0.1",
            "64:ff9b::a9fe:a9fe",
            "2002:7f00::",
            "100.64.0.1",
            "0.0.0.0",
        ] {
            assert!(!is_public_ip(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["1.1.1.1", "2606:4700:4700::1111", "64:ff9b::808:808"] {
            assert!(is_public_ip(ip.parse().unwrap()), "{ip}");
        }
        for name in ["foo.internal", "localhost.", "Foo.INTERNAL."] {
            assert!(is_local_name(name), "{name}");
        }
        assert!(!is_local_name("hooks.example.com"));
    }
}
