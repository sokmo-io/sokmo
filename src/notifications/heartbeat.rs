//! The scheduler sends a sign of life only while the panel and its workers answer.

use laravel::cache;
use laravel::crypt::Encrypted;
use laravel::foundation::Host;
use laravel::http::client::{self, reqwest};
use laravel::model::{model, update};
use laravel::task::Ticks;
use laravel::time::{Timestamp, ToSpan};
use laravel::validation::InvalidInput;
use tokio::time::Instant;
use url::Url;

use crate::notifications::channel::{UrlProblem, public_url};
use crate::notifications::{NotificationSettings, truncate};
use crate::services::public_http::{ResolveError, Resolver};

const DEPLOY_WORKER: &str = "sokmo-worker";

/// The panel's workers, each with a queue that only it takes. `ops/install.sh` starts them.
const WORKERS: [(&str, &str); 3] = [
    (DEPLOY_WORKER, "high"),
    ("sokmo-background", "background"),
    ("sokmo-maintenance", "maintenance"),
];

fn takes(host: &Host, queue: &str) -> bool {
    matches!(host, Host::Worker { queues, .. } if queues.iter().any(|taken| taken == queue))
}

fn sign(service: &str) -> String {
    format!("panel:alive:{service}")
}

pub(crate) async fn deploy_worker_sign() -> laravel::Result<Option<bool>> {
    cache::get(&sign(DEPLOY_WORKER)).await
}

/// A timer in the worker keeps running even when every slot has a long job.
pub(crate) fn worker_signs(ticks: &mut Ticks) {
    for (service, queue) in WORKERS {
        ticks
            .every(20.seconds(), move || async move {
                cache::put(&sign(service), true, 2.minutes()).await
            })
            .name(service)
            .when(move |host| takes(host, queue))
            .immediately();
    }
}

/// Where the panel sends its sign of life, and how it went. The table has exactly one row.
#[model]
pub struct PanelHeartbeat {
    pub id: u64,
    /// The path often holds the token of the service, so only `host` is ever shown.
    #[serde(skip)]
    pub url: Option<Encrypted<String>>,
    pub host: Option<String>,
    pub last_ok_at: Option<Timestamp>,
    /// When pings first failed or were held back, until the next success.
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

async fn check_panel() -> Result<(), String> {
    let port = laravel::config().server.port;
    let answer = client::get(format!("http://127.0.0.1:{port}/up"))
        .timeout(2.seconds())
        .configure_transport(|transport| transport.no_proxy().redirect(reqwest::redirect::Policy::none()))
        .stream()
        .await;
    if !answer.is_ok_and(|response| response.status().as_u16() == 200) {
        return Err(held_back("the panel's pages do not open", "sokmo-web"));
    }

    let signs = cache::many::<bool>(WORKERS.map(|(service, _)| sign(service)))
        .await
        .map_err(|_| "Sokmo could not see whether its workers run. Check the panel’s database.")?;
    for ((service, _), alive) in WORKERS.into_iter().zip(signs) {
        if alive != Some(true) {
            return Err(held_back(&format!("{service} does not run"), service));
        }
    }
    Ok(())
}

fn held_back(reason: &str, service: &str) -> String {
    format!(
        "Sokmo held back the ping because {reason}. See why on the panel server with: \
         sudo journalctl -u {service} -n 50"
    )
}

/// Calls the address once. The reason of a failure never holds the URL.
async fn call(raw: &str, resolver: &Resolver, settings: &NotificationSettings) -> Result<(), String> {
    check_panel().await?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use laravel::Application;
    use laravel::time::ToSpan;

    const UP: &str = "http://127.0.0.1:8000/up";
    const PING: &str = "https://ping.example.com/check";
    const WORKERS: [&str; 3] = ["sokmo-worker", "sokmo-background", "sokmo-maintenance"];

    async fn ping() -> Result<(), String> {
        let resolver = Resolver::fake(vec![[203, 0, 113, 8].into()]);
        call(PING, &resolver, &NotificationSettings::current()).await
    }

    /// A test's `tick` skips the condition, so this holds it against the services of the installer.
    #[test]
    fn each_service_signs_for_itself_only() {
        let installer = include_str!("../../ops/install.sh");
        let mut signs = Vec::new();
        for line in installer.lines().filter(|line| line.contains("queue:work --queue=")) {
            let service = line.trim().strip_prefix("write_unit ").unwrap();
            let queues = line.split_once("--queue=").unwrap().1;
            let host = Host::Worker {
                connection: "database".into(),
                queues: queues
                    .split(' ')
                    .next()
                    .unwrap()
                    .split(',')
                    .map(str::to_owned)
                    .collect(),
            };
            let signed = super::WORKERS
                .iter()
                .filter(|(_, queue)| takes(&host, queue))
                .map(|(name, _)| *name);
            signs.push((service.split(' ').next().unwrap(), signed.collect::<Vec<_>>()));
        }
        let own = |name| (name, vec![name]);
        assert_eq!(
            signs,
            [own("sokmo-worker"), own("sokmo-maintenance"), own("sokmo-background")]
        );
    }

    #[laravel::test(app = crate::testing::in_memory)]
    async fn no_ping_without_worker_signs() {
        let http = client::fake().with(UP, 200).with(PING, 200);
        let result = ping().await;
        http.assert_not_sent(|request| request.url() == PING);
        assert!(result.unwrap_err().contains("sokmo-worker"));
    }

    #[laravel::test(app = crate::testing::in_memory)]
    async fn the_ping_does_not_wait_behind_a_long_queue(app: Application) -> laravel::Result<()> {
        use crate::jobs::NoteDeployChanges;

        let queue = laravel::queue::fake();
        for deployment_id in 1..=400 {
            NoteDeployChanges { deployment_id }.dispatch().await?;
        }
        let http = client::fake().with(UP, 200).with(PING, 200);
        for _ in 0..4 {
            app.travel(1.minute());
            for worker in WORKERS {
                app.tick(worker).await?;
            }
            ping().await.unwrap();
        }
        queue.assert_pushed_times::<NoteDeployChanges>(400);
        http.assert_sent_count(8);
        for [up, ping] in http.sent().as_chunks::<2>().0 {
            assert_eq!(up.url(), UP);
            assert_eq!(ping.url(), PING);
        }
        Ok(())
    }

    #[laravel::test(app = crate::testing::in_memory)]
    async fn no_ping_when_the_web_service_does_not_answer(app: Application) -> laravel::Result<()> {
        for worker in WORKERS {
            app.tick(worker).await?;
        }
        let http = client::fake().with(UP, client::failed_connection()).with(PING, 200);
        let result = ping().await;
        http.assert_not_sent(|request| request.url() == PING);
        assert!(result.unwrap_err().contains("sokmo-web"));
        for status in [204, 302, 503] {
            let http = client::fake().with(UP, status).with(PING, 200);
            assert!(ping().await.unwrap_err().contains("sokmo-web"));
            http.assert_not_sent(|request| request.url() == PING);
        }
        Ok(())
    }

    #[laravel::test(app = crate::testing::in_memory)]
    async fn each_worker_can_restart_but_cannot_stay_silent(app: Application) -> laravel::Result<()> {
        app.freeze_time();
        for stopped in WORKERS {
            for worker in WORKERS {
                app.tick(worker).await?;
            }
            app.travel(90.seconds());
            let http = client::fake().with(UP, 200).with(PING, 200);
            ping().await.unwrap();
            http.assert_sent(|request| request.url() == PING);

            app.travel(31.seconds());
            for worker in WORKERS {
                if worker != stopped {
                    app.tick(worker).await?;
                }
            }
            let http = client::fake().with(UP, 200).with(PING, 200);
            assert!(ping().await.unwrap_err().contains(stopped));
            http.assert_not_sent(|request| request.url() == PING);
            app.tick(stopped).await?;
            ping().await.unwrap();
            http.assert_sent(|request| request.url() == PING);
        }
        Ok(())
    }
}
