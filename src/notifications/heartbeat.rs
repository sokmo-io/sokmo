//! A sign of life for the panel itself. Every minute it calls an address its owner chose. When the
//! panel's server is down the calls stop, and the service behind that address raises the alarm.

use laravel::crypt::Encrypted;
use laravel::http::client::{self, reqwest};
use laravel::model::{model, update};
use laravel::time::Timestamp;
use laravel::validation::InvalidInput;
use tokio::time::Instant;
use url::Url;

use crate::notifications::channel::{UrlProblem, public_url};
use crate::notifications::{NotificationSettings, truncate};
use crate::services::public_http::{ResolveError, Resolver};

/// Where the panel sends its sign of life, and how it went. The table has exactly one row.
#[model]
pub struct PanelHeartbeat {
    pub id: u64,
    /// The path often holds the token of the service, so only `host` is ever shown.
    #[serde(skip)]
    pub url: Option<Encrypted<String>>,
    pub host: Option<String>,
    pub last_ok_at: Option<Timestamp>,
    /// Since when the address fails, or `None` while it answers.
    pub failing_since: Option<Timestamp>,
    pub last_error: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl PanelHeartbeat {
    pub async fn current() -> laravel::Result<Self> {
        Self::query().first_or_fail().await
    }

    /// Saves a new address, or none, and forgets how the old one went.
    pub async fn point_at(url: Option<Url>) -> laravel::Result<()> {
        let mut heartbeat = Self::current().await?;
        let host = url.as_ref().and_then(Url::host_str).map(str::to_owned);
        update!(heartbeat {
            url: url.map(String::from),
            host,
            last_ok_at: None::<Timestamp>,
            failing_since: None::<Timestamp>,
            last_error: None::<String>,
        })
        .await?;
        Ok(())
    }
}

/// Checks an address the owner typed.
pub fn heartbeat_url(raw: &str, settings: &NotificationSettings) -> Result<Url, InvalidInput> {
    public_url(raw.trim(), settings.allow_private_urls).map_err(|problem| {
        let mut errors = InvalidInput::new();
        errors.add(
            "url",
            match problem {
                UrlProblem::Invalid => "Enter a full URL, like https://example.com/ping/panel.",
                UrlProblem::Scheme => "The URL must start with https:// or http://.",
                UrlProblem::Credentials => "Use an address without a user name and password.",
                UrlProblem::Private => "Use an address outside this server. Private and local addresses don't work.",
            },
        );
        errors
    })
}

/// Runs every minute, straight from the scheduler: a long queue must not look like a dead panel. A
/// failure is logged when it starts and when it ends, not every minute.
pub async fn send_heartbeat() -> laravel::Result<()> {
    let heartbeat = PanelHeartbeat::current().await?;
    let Some(url) = &heartbeat.url else {
        return Ok(());
    };
    let resolver = laravel::resolve::<Resolver>().await?;
    let outcome = call(url, &resolver, &NotificationSettings::current()).await;
    let now = laravel::now().timestamp();
    // Only while nobody changed the address during the call.
    let row = PanelHeartbeat::query()
        .filter(PanelHeartbeat::id.eq(heartbeat.id) & PanelHeartbeat::updated_at.eq(heartbeat.updated_at));

    match outcome {
        Ok(()) => {
            let saved = update!(row {
                last_ok_at: Some(now),
                failing_since: None::<Timestamp>,
                last_error: None::<String>,
            })
            .await?;
            if saved == 1 && heartbeat.failing_since.is_some() {
                tracing::info!("the panel's sign of life works again");
            }
        }
        Err(reason) => {
            let saved = update!(row {
                failing_since: Some(heartbeat.failing_since.unwrap_or(now)),
                last_error: Some(truncate(&reason, 250)),
            })
            .await?;
            if saved == 1 && heartbeat.failing_since.is_none() {
                tracing::warn!(%reason, "the panel's sign of life fails");
            }
        }
    }
    Ok(())
}

/// Calls the address once. The reason of a failure never holds the URL.
async fn call(raw: &str, resolver: &Resolver, settings: &NotificationSettings) -> Result<(), String> {
    let mut request = client::get(raw);
    if !settings.allow_private_urls {
        let url = Url::parse(raw).map_err(|_| "The address is not valid.".to_owned())?;
        // Pinned to the addresses that were checked, so a second lookup cannot swap in a private one.
        let host = resolver.resolve(&url).await.map_err(|error| match error {
            ResolveError::Blocked => "The address leads to a private or local network.".to_owned(),
            ResolveError::Lookup => "Sokmo could not look up the host.".to_owned(),
            ResolveError::Unresolved(name) => format!("Sokmo could not resolve {name}."),
        })?;
        request = host.pin(request, Instant::now() + *settings.timeout);
    }
    // Only the status counts, so the body is never read.
    let response = request
        .redact_url()
        .header("user-agent", "Sokmo-Heartbeat/1.0")
        .timeout(settings.timeout)
        .configure_transport(|transport| transport.redirect(reqwest::redirect::Policy::none()))
        .stream()
        .await
        .map_err(|error| {
            tracing::debug!(%error, "the sign of life got no answer");
            match error {
                client::Error::Connection(error) if error.is_timeout() => "The address took too long to answer.",
                _ => "Sokmo could not connect to the address.",
            }
            .to_owned()
        })?;
    if response.successful() {
        Ok(())
    } else {
        Err(format!("The address answered {}.", response.status().as_u16()))
    }
}
