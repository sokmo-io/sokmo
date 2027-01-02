use std::collections::HashMap;

use laravel::model::update;
use laravel::rate_limit::{self, Limit};
use laravel::time::{Dates, ToSpan};

use super::{RestartBusy, Turn, units};
use crate::actions::metrics;
use crate::models::{Daemon, DaemonKind, DaemonStatus, Server, SetupStatus, Site, User};
use crate::services::commands;
use crate::services::remote::{Connection, Remote};
use crate::support::redact::Redactor;

/// Restarts a person may ask for in a minute, in the panel and through an agent together.
const RESTARTS_PER_MINUTE: u32 = 20;

/// A program of a site, and its state after the restart or why it failed.
type Restarted = (DaemonKind, laravel::Result<String>);

/// Counts a restart that a person asks for, or says that there were too many.
pub async fn may_restart(user: &User) -> laravel::Result<bool> {
    let limit = Limit::per_minute(RESTARTS_PER_MINUTE);
    Ok(rate_limit::attempt(&format!("site:restarts:{}", user.id), limit)
        .await?
        .is_ok())
}

/// The restarts that a person or an agent asks for, in this order. The first that fails is the last.
pub async fn restart_for(
    user: &User,
    remote: &dyn Remote,
    site: &Site,
    kinds: &[DaemonKind],
) -> laravel::Result<Vec<Restarted>> {
    crate::actions::site_move::ensure_idle(site).await?;
    if !may_restart(user).await? {
        return Err(laravel::Error::msg("too many restarts. Try again in a minute."));
    }
    restart_alone(remote, site, kinds, false).await
}

/// `go_on`: also after one that failed.
pub(crate) async fn restart_alone(
    remote: &dyn Remote,
    site: &Site,
    kinds: &[DaemonKind],
    go_on: bool,
) -> laravel::Result<Vec<Restarted>> {
    let mut turn = Turn::take(site).await?;
    let result = restart_units(remote, site, kinds, go_on, &mut turn).await;
    turn.give_back().await;
    crate::actions::site_data::forget_workers(site).await;
    result
}

async fn restart_units(
    remote: &dyn Remote,
    site: &Site,
    kinds: &[DaemonKind],
    go_on: bool,
    turn: &mut Turn,
) -> laravel::Result<Vec<Restarted>> {
    let site = &Site::for_job(site.id).await?.ok_or_else(|| laravel::abort(404))?;
    crate::actions::site_move::ensure_idle(site).await?;
    let mut done = Vec::new();
    for kind in kinds {
        let state = if done.is_empty() || turn.keep().await.unwrap_or(false) {
            Box::pin(restart(remote, site, *kind, turn)).await
        } else {
            Err(RestartBusy.into())
        };
        let failed = state.is_err();
        done.push((*kind, state));
        if failed && !go_on {
            break;
        }
    }
    Ok(done)
}

/// Restarts one of the site's systemd units and returns its state afterwards, as `systemctl
/// is-active` prints it. The unit's daemon row keeps that state.
async fn restart(remote: &dyn Remote, site: &Site, kind: DaemonKind, turn: &mut Turn) -> laravel::Result<String> {
    if !site.may_be_running() {
        return Err(laravel::Error::msg(
            "this site has no release, so there is nothing to restart yet. Deploy it first.",
        ));
    }
    if site.environment_pending_at.is_some() {
        return Err(laravel::Error::msg("Wait for the environment update to finish."));
    }
    let target = site.target()?;
    let server = Server::find_or_fail(site.server_id).await?;
    let connection = remote.connect(&server).await?.of_site(None, site);

    let command = commands::restart_unit(&target, kind, connection.agent())?;
    let restarted = turn.run_for_state(&*connection.runner, &command).await?;
    if !restarted.succeeded {
        return Err(laravel::Error::msg(format!(
            "systemctl restart failed with {}: {}",
            restarted.exit,
            Redactor::for_site(site).redact(restarted.last_line().trim())
        )));
    }

    let state = units::restart_state(&restarted)?;
    if let Some(mut daemon) = Daemon::query()
        .filter(Daemon::site_id.eq(site.id) & Daemon::kind.eq(kind))
        .first()
        .await?
    {
        update!(daemon {
            status: units::state_of(state)
        })
        .await?;
    }
    // Without a release, systemd starts nothing and does not call that a failure.
    if site.release_unknown() && state == "inactive" {
        return Err(laravel::Error::msg(
            "the server has no release of this site, so nothing started. Deploy it first.",
        ));
    }
    if site.running_release.is_some() {
        crate::actions::releases::refresh_running(remote, site).await?;
    }

    Ok(state.to_owned())
}

/// The web unit, worker instances in order, then the scheduler timer.
pub(in super::super) async fn unit_states(connection: &Connection, site: &Site) -> laravel::Result<Vec<DaemonStatus>> {
    let target = site.target()?;
    let workers = target.app_units().len().saturating_sub(1);
    let command = commands::unit_states(&target, connection.agent());
    units::read(&*connection.runner, &command, workers + 2, |line| {
        Redactor::for_site(site).redact(line)
    })
    .await
}

pub async fn refresh_units(connection: &Connection, site: &Site) -> laravel::Result<()> {
    let states = unit_states(connection, site).await?;
    save_units(site, &states).await
}

/// How many sites one command asks for, so that it never gets too long.
const UNITS_OF_SITES: usize = 50;

/// After this time no other command starts. One can take [`commands::all_unit_states`]'s limit more.
const UNITS_SECONDS: i64 = 45;

/// [`refresh_units`] for all sites of a server. A site whose answer is not whole keeps what it had, and so
/// does one whose setup did not end well: the server can have another number of workers than the panel.
/// The next run goes on after the sites that this one reached.
pub async fn refresh_all_units(connection: &Connection, mut sites: Vec<Site>) {
    sites.retain(|site| site.setup_status == SetupStatus::Ok);
    let Some(server_id) = sites.first().map(|site| site.server_id) else {
        return;
    };
    let key = format!("server:{server_id}:units-of-site");
    metrics::begin_after_last(&key, &mut sites).await;
    let until = laravel::now().plus(UNITS_SECONDS.seconds());
    for sites in sites.chunks(UNITS_OF_SITES) {
        if until.is_past() {
            tracing::warn!(
                server_id = sites[0].server_id,
                "no time left to read the other unit states"
            );
            break;
        }
        metrics::reached(&key, &sites[sites.len() - 1]).await;
        if let Err(error) = Box::pin(refresh_units_of(connection, sites)).await {
            tracing::warn!(server_id = sites[0].server_id, %error, "could not read unit states");
        }
    }
}

async fn refresh_units_of(connection: &Connection, sites: &[Site]) -> laravel::Result<()> {
    let mut asked = Vec::with_capacity(sites.len());
    for site in sites {
        match site.target() {
            Ok(target) => asked.push((site, target)),
            Err(error) => tracing::warn!(site_id = site.id, %error, "could not name the units"),
        }
    }
    if asked.is_empty() {
        return Ok(());
    }
    let command = commands::all_unit_states(asked.iter().map(|(_, target)| target));
    let read = commands::capture_data(&*connection.runner, &command).await?;
    if !read.succeeded {
        return Err(laravel::Error::msg(format!(
            "systemctl show failed ({}): {}",
            read.exit,
            read.last_line()
        )));
    }
    let states: HashMap<_, _> = read
        .lines
        .split(|line| line.is_empty())
        .filter_map(|block| {
            let field = |name| block.iter().find_map(|line| line.strip_prefix(name));
            Some((field("Id=")?, units::state_of(field("ActiveState=")?)))
        })
        .collect();
    for (site, target) in &asked {
        let units = target.app_units().into_iter().chain([target.scheduler_timer()]);
        let known: Option<Vec<_>> = units.map(|unit| states.get(unit.as_str()).copied()).collect();
        let saved = match known {
            Some(known) => Box::pin(save_units(site, &known)).await,
            None => Err(laravel::Error::msg("the answer is not whole")),
        };
        if let Err(error) = saved {
            tracing::warn!(site_id = site.id, %error, "could not save unit states");
        }
    }
    Ok(())
}

/// `lines` as [`unit_states`] gives them. The worker daemon aggregates all its instances on Overview.
async fn save_units(site: &Site, lines: &[DaemonStatus]) -> laravel::Result<()> {
    let workers = lines.len() - 2;
    let (web, rest) = lines.split_at(1);
    let (worker_lines, scheduler) = rest.split_at(workers);
    let states = [
        (DaemonKind::Web, status_of(web)),
        (DaemonKind::Worker, status_of(worker_lines)),
        (DaemonKind::Scheduler, status_of(scheduler)),
    ];

    for (kind, status) in states {
        update!(Daemon::query().filter(Daemon::site_id.eq(site.id) & Daemon::kind.eq(kind)) { status }).await?;
    }

    Ok(())
}

/// `Active` when every line is `active`, `Failed` when any is `failed`, otherwise `Inactive`.
/// No lines at all (a site without workers) is `Inactive`.
fn status_of(lines: &[DaemonStatus]) -> DaemonStatus {
    if lines.contains(&DaemonStatus::Failed) {
        DaemonStatus::Failed
    } else if !lines.is_empty() && lines.iter().all(|line| *line == DaemonStatus::Active) {
        DaemonStatus::Active
    } else {
        DaemonStatus::Inactive
    }
}
