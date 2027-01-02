use std::time::Instant;

use laravel::config::Section;
use laravel::container::Inject;
use laravel::db;
use laravel::model::{create, update};
use laravel::queue::{Queueable, job};
use laravel::time::{Timestamp, ToSpan};
use serde_json::json;
use sokmo_engine::{DeployOptions, HealthChecker};

use crate::actions::log_sources::agent_version;
use crate::actions::site_domains::{self, Domains};
use crate::actions::{agent_updates, environments, sites};
use crate::config::sokmo::Sokmo;
use crate::models::{
    ActorType, AuditLog, DomainChangeState, Runtime, Server, ServerStatus, SetupStatus, Site, SiteDomainChange,
};
use crate::services::remote::{Connection, Remote};
use crate::services::{commands, dns, public_http};
use crate::support::redact::Redactor;

/// An app may still be starting. One that answers but refuses the name will not change its mind.
const REFUSING: usize = 3;

const BUSY: &str = "Could not get a turn to restart the app. Try again in a few minutes.";
const STOPPED: &str = "The change stopped halfway. Retry the setup to put the server in order.";

/// Gives a site another main domain: new `.env`, then the web server and a restart, then a visit to
/// the new name. The panel's copy changes last, so when anything fails the server gets its old
/// configuration back and nothing else has to be undone.
#[derive(Queueable)]
pub struct ChangeMainDomain {
    pub change_id: u64,
}

#[job(name = "sites.change_main_domain", queue = "high", tries = 1, timeout = 20.minutes())]
impl ChangeMainDomain {
    async fn handle(
        self,
        remote: Inject<dyn Remote>,
        dns: Inject<dyn dns::Resolver>,
        http: Inject<public_http::Resolver>,
        config: Section<Sokmo>,
    ) -> laravel::Result<()> {
        let (change, site) = match Box::pin(self.claim()).await? {
            Claim::Taken(taken) => *taken,
            Claim::Wait => {
                self.dispatch().delay(1.minutes()).await?;
                return Ok(());
            }
            Claim::Refused(reason) => return self.give_up(reason).await,
            Claim::Gone => return Ok(()),
        };
        let outcome = match Box::pin(still_leads_here(&*remote, &*dns, &http, &change, &site)).await {
            Ok(()) => Box::pin(change_over(&*remote, &config.deploy_options(), &change, &site)).await,
            Err(reason) => Outcome::Kept(format!("{reason} {} is still the main domain.", site.domain)),
        };
        Box::pin(self.finish(outcome)).await
    }

    async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        Box::pin(self.finish(Outcome::Broken(STOPPED.into()))).await?;
        self.give_up("The change stopped before it began. Try again.").await
    }
}

enum Claim {
    Wait,
    Taken(Box<(SiteDomainChange, Site)>),
    Refused(&'static str),
    Gone,
}

enum Outcome {
    Changed,
    /// The server still has, or has again, its old configuration.
    Kept(String),
    /// The server could not be put back.
    Broken(String),
}

impl ChangeMainDomain {
    async fn claim(&self) -> laravel::Result<Claim> {
        db::transaction(async |_| {
            let Some(change) = SiteDomainChange::find(self.change_id).await? else {
                return Ok(Claim::Gone);
            };
            let Some(site) = Site::find(change.site_id).await? else {
                return Ok(Claim::Gone);
            };
            let server = Server::query().lock_for_update().find_or_fail(site.server_id).await?;
            let Some(mut site) = Site::for_work().lock_for_update().find(site.id).await? else {
                return Ok(Claim::Gone);
            };
            let mut change = SiteDomainChange::query()
                .lock_for_update()
                .find_or_fail(change.id)
                .await?;
            if !server.known() || !change.readable() || change.state != DomainChangeState::Queued {
                return Ok(Claim::Gone);
            }
            if !change.unfinished() {
                return Ok(Claim::Refused(SiteDomainChange::TOO_LATE));
            }
            if site.server_id != server.id || crate::actions::site_move::reason(&site).await?.is_some() {
                update!(change {
                    updated_at: laravel::now()
                })
                .await?;
                return Ok(Claim::Wait);
            }
            if site.domain != change.from_domain || Domains::of(&site).role(&change.to_domain).is_none() {
                return Ok(Claim::Refused("The domains of this site changed in the meantime."));
            }
            if server.switch_holds_work()
                || server.known_status() != ServerStatus::Ready
                || site.setup_status != SetupStatus::Ok
                || sites::busy(std::slice::from_ref(&site)).await?
            {
                return Ok(Claim::Refused(
                    "Something else started on this site first. Try again when it is done.",
                ));
            }
            update!(change {
                state: DomainChangeState::Running
            })
            .await?;
            update!(site {
                setup_status: SetupStatus::Running,
                setup_held: false,
                setup_started_at: laravel::now(),
                setup_error: None::<String>,
                setup_error_code: None::<String>,
            })
            .await?;
            Ok(Claim::Taken(Box::new((change, site))))
        })
        .await
    }

    /// Ends a change that never reached the server.
    pub(crate) async fn give_up(&self, reason: &str) -> laravel::Result<()> {
        db::transaction(async |_| {
            let Some(mut change) = SiteDomainChange::query().lock_for_update().find(self.change_id).await? else {
                return Ok(());
            };
            if !change.readable() || change.state != DomainChangeState::Queued {
                return Ok(());
            }
            let Some(site) = Site::for_job(change.site_id).await? else {
                return Ok(());
            };
            fail(&mut change, &site, reason).await
        })
        .await
    }

    async fn finish(&self, outcome: Outcome) -> laravel::Result<()> {
        db::transaction(async |_| {
            let Some(change) = SiteDomainChange::find(self.change_id).await? else {
                return Ok(());
            };
            let Some(mut site) = Site::for_work().lock_for_update().find(change.site_id).await? else {
                return Ok(());
            };
            let mut change = SiteDomainChange::query()
                .lock_for_update()
                .find_or_fail(change.id)
                .await?;
            if !change.readable() || change.state != DomainChangeState::Running {
                return Ok(());
            }
            let (setup_status, setup_error) = match &outcome {
                Outcome::Broken(reason) => (SetupStatus::Failed, Some(reason.clone())),
                _ => (SetupStatus::Ok, None),
            };
            update!(site {
                setup_status,
                setup_error,
                setup_error_code: None::<String>,
                setup_started_at: None::<Timestamp>,
            })
            .await?;
            if let Outcome::Kept(reason) | Outcome::Broken(reason) = &outcome {
                return fail(&mut change, &site, reason).await;
            }

            let mut domains = Domains::of(&site);
            domains.make_main(&change.to_domain, change.old_role);
            if change.app_url {
                let environment = environments::with_app_url_host(&site, &change.to_domain);
                update!(site {
                    environment: environment.as_str()
                })
                .await?;
            }
            domains.save(&mut site).await?;
            update!(change {
                state: DomainChangeState::Done,
                error: None::<String>,
            })
            .await?;
            record(&change, &site, "succeeded").await
        })
        .await
    }
}

async fn fail(change: &mut SiteDomainChange, site: &Site, reason: &str) -> laravel::Result<()> {
    update!(change {
        state: DomainChangeState::Failed,
        error: Some(reason),
    })
    .await?;
    record(change, site, "failed").await
}

async fn record(change: &SiteDomainChange, site: &Site, result: &str) -> laravel::Result<()> {
    create!(AuditLog {
        team_id: site.team_id,
        actor_type: ActorType::Sokmo,
        actor_name: "Sokmo",
        action: "site.main_domain",
        target: &site.domain,
        result,
        meta: json!({ "from": change.from_domain, "to": change.to_domain, "app_url": change.app_url }),
    })
    .await?;
    Ok(())
}

/// The domain can have gone somewhere else while the change waited.
async fn still_leads_here(
    remote: &dyn Remote,
    dns: &dyn dns::Resolver,
    http: &public_http::Resolver,
    change: &SiteDomainChange,
    site: &Site,
) -> Result<(), String> {
    let look = async {
        let server = Server::find_or_fail(site.server_id).await?.public_addresses();
        let names = vec![change.to_domain.clone()];
        site_domains::check_all(site, names, &server, dns, http, remote).await
    };
    let seen = look
        .await
        .map_err(|error| Redactor::for_site(site).redact(&error.to_string()))?;
    seen.first().and_then(|check| check.not_ready()).map_or(Ok(()), Err)
}

async fn change_over(remote: &dyn Remote, options: &DeployOptions, change: &SiteDomainChange, site: &Site) -> Outcome {
    let clean = |error: laravel::Error| Redactor::for_site(site).redact(&error.to_string());
    let Ready {
        connection,
        before,
        after,
    } = match Box::pin(prepare(remote, change, site)).await {
        Ok(ready) => ready,
        Err(error) => return Outcome::Kept(clean(error)),
    };
    let Ok(mut turn) = sites::Turn::wait(site).await else {
        return Outcome::Kept(BUSY.into());
    };
    let tried = match Box::pin(put(&connection, &after, change.app_url, &mut turn)).await {
        Ok(()) => visit(&*remote.health(), options, &after.site).await,
        failed => failed,
    };
    let outcome = match tried.map_err(|reason| sentence(&reason)) {
        Ok(()) => Outcome::Changed,
        Err(reason) => match Box::pin(put(&connection, &before, change.app_url, &mut turn)).await {
            Ok(()) => Outcome::Kept(format!("{reason} {} is still the main domain.", site.domain)),
            Err(error) => Outcome::Broken(format!(
                "{reason} Sokmo could not put the old configuration back: {error}"
            )),
        },
    };
    turn.give_back().await;
    outcome
}

/// The last line of a program can end without a full stop, and another sentence follows here.
fn sentence(reason: &str) -> String {
    let reason = reason.trim_end();
    let stop = if reason.ends_with(['.', '!', '?']) { "" } else { "." };
    format!("{reason}{stop}")
}

/// What the server gets.
struct Version {
    site: Site,
    /// The site as it was, with the environment that this version comes from.
    old: Site,
    /// The host in its `APP_URL`, when that changes.
    host: Option<String>,
    agent: Option<(u64, u64, u64)>,
}

struct Ready {
    connection: Connection,
    before: Version,
    after: Version,
}

async fn prepare(remote: &dyn Remote, change: &SiteDomainChange, site: &Site) -> laravel::Result<Ready> {
    let mut server = Server::find_or_fail(site.server_id).await?;
    let connection = remote.connect(&server).await?;
    let mut before = site.clone();
    Box::pin(environments::take_app_key(&connection, &mut before)).await?;

    let mut after = before.clone();
    let mut domains = Domains::of(&before);
    domains.make_main(&change.to_domain, change.old_role);
    domains.apply(&mut after);
    Box::pin(agent_updates::ready_for(&connection, &mut server, &after))
        .await
        .map_err(laravel::Error::msg)?;
    let agent = agent_version(&server);
    Ok(Ready {
        connection: connection.of_site(None, site),
        after: Version {
            site: after,
            old: before.clone(),
            host: change.app_url.then(|| change.to_domain.clone()),
            agent,
        },
        before: Version {
            old: before.clone(),
            site: before,
            host: None,
            agent,
        },
    })
}

/// The restart is part of `apply`, so the new `.env` has to be there first. PHP reads it only after
/// its configuration was cached again. What a failed write prints can hold `.env`, so it is dropped.
async fn put(connection: &Connection, version: &Version, app_url: bool, turn: &mut sites::Turn) -> Result<(), String> {
    let site = &version.site;
    // Nothing runs before the first deploy, and the folder may not be there.
    let live = site.current_release_id.is_some();
    if app_url && live {
        let text = |old: &Site| match &version.host {
            Some(host) => environments::on_server(old, &environments::with_app_url_host(old, host)),
            None => environments::whole(old),
        };
        turn.keep_or_wait(site).await.map_err(|_| BUSY)?;
        Box::pin(turn.put(connection, &mut version.old.clone(), None, text))
            .await
            .map_err(|failure| {
                environments::told(&failure.into_error()).unwrap_or_else(|| "Could not write shared/.env.".to_owned())
            })?;
    }
    let clean = |error: laravel::Error| Redactor::for_site(site).redact(&error.to_string());
    let target = site.target().map_err(|error| error.to_string())?;
    let apply = sokmo_engine::agent::apply(
        site.shared_with.map(|id| id.to_string()),
        site.public_id.to_string(),
        &target,
        connection.target.web_server,
        version.agent,
    )
    .map_err(|error| error.to_string())?;
    turn.keep_or_wait(site).await.map_err(|_| BUSY)?;
    turn.require(connection, &apply).await.map_err(clean)?;
    if app_url && live && target.php.is_some() {
        turn.keep_or_wait(site).await.map_err(|_| BUSY)?;
        turn.require(connection, &commands::restart_environment(&target, true))
            .await
            .map_err(|_| "Could not restart the app with the new APP_URL.")?;
    }
    Ok(())
}

async fn visit(health: &dyn HealthChecker, options: &DeployOptions, site: &Site) -> Result<(), String> {
    if site.current_release_id.is_none() {
        return Ok(());
    }
    let url = format!("https://{}{}", site.domain, site.health_path);
    let (started, mut refused) = (Instant::now(), 0);
    loop {
        let answer = health.check(&url).await;
        match &answer {
            Ok(answer) if answer.is_up() => return Ok(()),
            Ok(answer) if answer.status < 500 => refused += 1,
            _ => {}
        }
        if started.elapsed() >= options.health_timeout || refused >= REFUSING {
            return Err(match answer {
                Ok(answer) if answer.status == 400 && site.runtime != Runtime::Php => format!(
                    "The app refuses {} (HTTP 400). It answers only the domain in APP_URL, so change APP_URL too.",
                    site.domain
                ),
                Ok(answer) => format!("{}{} answered HTTP {}.", site.domain, site.health_path, answer.status),
                Err(_) => format!("{}{} did not answer.", site.domain, site.health_path),
            });
        }
        tokio::time::sleep(options.health_interval).await;
    }
}
