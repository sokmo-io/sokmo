use std::collections::HashMap;

use laravel::prelude::*;
use laravel::time::{Dates, Timestamp, ToSpan};
use sokmo_engine::{agent, database::DatabaseKind};

use super::fit::{Agent, Host, Needs, Reading, destinations};
use super::site::{Account, Facts, app_key_problem, database_problem, unfinished};
use super::{Answer, Eligibility, disk_needed};
use crate::actions::build_memory::{Memory, too_small};
use crate::actions::server_builds::{builds_here, cannot_build};
use crate::actions::{
    agent_updates, build_frontends, build_settings, kept_databases, log_sources, php_versions, site_redis, sites,
};
use crate::models::{
    BackupRestore, ProgramState, RestoreStatus, Server, ServerMetric, ServerProgram, ServerRole, SetupStatus, Site,
    SiteDatabase, SiteDatabaseLogin, SiteRedis, SiteRedisChange, second,
};

/// The caller has already checked access to this site. Only its team's servers can appear.
pub async fn load(site: &Site) -> laravel::Result<Answer> {
    let mut servers = Server::in_project(site.team_id, None)
        .with(Server::sites)
        .order_by(Server::name)
        .order_by(Server::id)
        .get()
        .await?;
    let source = servers
        .iter()
        .find(|server| server.id == site.server_id)
        .ok_or_else(|| laravel::Error::msg("The site's server could not be found. Reload the site."))?;
    let site = source
        .sites
        .iter()
        .find(|row| row.id == site.id && row.public_id == site.public_id && row.team_id == site.team_id)
        .cloned()
        .ok_or_else(|| laravel::Error::msg("The site could not be found on this server. Reload the site."))?;
    let eligibility = facts(&site, source).await?.eligibility();
    if matches!(eligibility, Eligibility::Refused { .. }) {
        return Ok(Answer {
            site: eligibility,
            servers: vec![],
        });
    }

    let version = match source_agent(source, &site) {
        Ok(version) => version,
        Err(reason) => {
            return Ok(Answer {
                site: Eligibility::Refused { reason },
                servers: vec![],
            });
        }
    };
    Server::load_latest_metric(&mut servers).await?;
    let source = servers
        .iter()
        .find(|server| server.id == site.server_id)
        .or_abort(409)?;
    let programs = Server::programs_of(&servers).await?;
    let redis = site_redis::Offer::of_all(&servers).await?;
    let taken = reserved_names(&servers, site.public_id).await?;
    let now = laravel::now().timestamp();
    let size = site
        .databases()
        .order_by(SiteDatabase::id.desc())
        .first()
        .await?
        .filter(|db| recent_size(db.measured_at, now))
        .and_then(|db| db.bytes);
    let needs = Needs {
        site: &site.name,
        php: site.php(),
        postgres: postgres(&programs[&site.server_id]),
        disk: disk_needed(size),
    };
    let others = servers
        .iter()
        .filter(|server| server.id != site.server_id && server.new_site_refusal().is_none());
    let hosts = others.map(|server| {
        let programs = &programs[&server.id];
        let reserved = &taken[&server.id];
        Host {
            id: server.public_id,
            name: &server.name,
            provider: server.provider.clone(),
            role: if server.known() {
                server.role
            } else {
                ServerRole::Unknown
            },
            agent: agent(server, &site, version, programs),
            conflict: conflict(&site, server, reserved),
            away: away(server),
            postgres: postgres(programs),
            has_installation: reserved.has_installation,
            has_php: reserved.php.iter().any(|php| Some(php) == site.php_version.as_ref())
                || server
                    .sites
                    .iter()
                    .any(|other| other.setup_status == SetupStatus::Ok && other.php_version == site.php_version),
            reading: reading(&site, source, server, programs, redis[&server.id].kept_free),
        }
    });
    Ok(Answer {
        site: eligibility,
        servers: destinations(&needs, hosts, now),
    })
}

async fn facts<'a>(site: &'a Site, source: &'a Server) -> laravel::Result<Facts<'a>> {
    let app = site_redis::App::of(site, site_redis::AppNeeds::default());
    Ok(Facts {
        name: &site.name,
        server: &source.name,
        runtime: site.runtime,
        database: &site.database,
        program: DatabaseKind::from_key(&site.database_kind),
        remote: site.database_server_id.is_some(),
        database_problem: database_problem(site, source).await?,
        redis: SiteRedis::of(site.id).await?.is_some()
            || SiteRedisChange::open()
                .filter(SiteRedisChange::site_id.eq(site.id))
                .exists()
                .await?
            || app.is_connected()
            || app.has_own_redis()
            || app.places() != Default::default(),
        horizon: site.horizon || site.horizon_there,
        account: Account::of(site, &source.sites),
        extensions: !site.chosen_extensions().on.is_empty(),
        logins: SiteDatabaseLogin::query()
            .filter(SiteDatabaseLogin::site_id.eq(site.id))
            .exists()
            .await?,
        live: site.current_release_id.is_some(),
        unfinished: unfinished(site, &source.name).await?,
        app_key_problem: app_key_problem(site, &source.name),
    })
}

fn postgres(programs: &[ServerProgram]) -> Option<i16> {
    let program = programs
        .iter()
        .find(|p| p.kind == DatabaseKind::Postgresql && p.state == ProgramState::Ready)?;
    program.version.parse().ok().filter(|version| *version > 0)
}

type Version = (u64, u64, u64);

/// Access that somebody takes away during a move must still reach every site there. Nothing can be repaired or updated
/// until the move ends, so this has to be right before.
fn closed_to_keys(server: &Server) -> Option<String> {
    let name = &server.name;
    if server.host_key.is_none() {
        return Some(format!(
            "The host key of {name} is not confirmed. Check the connection to it first."
        ));
    }
    let unsettled = server.sites.iter().any(|site| site.setup_status != SetupStatus::Ok);
    let old = log_sources::agent_version(server).is_some_and(|version| version < agent::OWNER_AGENT);
    (unsettled && old).then(|| {
        format!("The setup of a site on {name} did not finish. Finish it or delete that site, then try again.")
    })
}

fn away(server: &Server) -> Option<String> {
    if let Some(reason) = closed_to_keys(server) {
        return Some(reason);
    }
    if server.metric_alerts.agent_silent() {
        return Some(format!(
            "The agent on {} is not answering. Check the Access tab.",
            server.name
        ));
    }
    if server.down_alerted_at.is_some() {
        return Some(format!("Wait for {} to recover before trying again.", server.name));
    }
    php_versions::away(server)
}

fn source_agent(server: &Server, site: &Site) -> Result<Version, String> {
    let (name, here) = (&site.name, &server.name);
    if !server.known() || !server.knows_agent_phase() || server.newer_agent().is_some() {
        return Err(format!("Update the panel before moving {name} from {here}."));
    }
    if let Some(reason) = away(server) {
        return Err(format!("{name} cannot move from {here} yet. {reason}"));
    }
    if let Some(reason) = php_versions::cannot_host(server) {
        return Err(reason);
    }
    log_sources::agent_version(server)
        .ok_or_else(|| format!("Wait for the agent version on {here} before moving {name}."))
}

fn agent(server: &Server, site: &Site, source: Version, programs: &[ServerProgram]) -> Agent {
    if !server.on_agent() {
        return Agent::Missing;
    }
    let Ok(web) = server.web_server.engine() else {
        return Agent::Unknown;
    };
    if server.newer_agent().is_some() {
        return Agent::Newer;
    }
    let Some(version) = log_sources::agent_version(server) else {
        return Agent::Unknown;
    };
    let added = programs.iter().find(|p| p.kind != DatabaseKind::Postgresql);
    let settings = server.agent_for_settings(added.map(|program| program.kind));
    let mut sites = server.sites.iter().chain([site]);
    let too_old =
        |site: &Site| agent_updates::site_requirement(web, true, site).is_some_and(|(_, need)| version < need);
    let too_old_to_build = builds_here(site) && cannot_build(server, build_frontends::has_one(site)).is_some();
    if version < source.max(settings) || sites.any(too_old) || too_old_to_build {
        Agent::Old
    } else {
        Agent::Ready
    }
}

async fn reserved_names(
    servers: &[Server],
    returning: laravel::str::Uuid,
) -> laravel::Result<HashMap<u64, kept_databases::Reservations>> {
    let mut names = kept_databases::taken_on_all(
        servers.iter().map(|server| (server.id, &server.sites[..])),
        Some(returning),
    )
    .await?;
    // A switch can end without telling us which name the copy has.
    let copies: Vec<(i64, String, Option<String>)> = BackupRestore::query()
        .filter(BackupRestore::server_id.is_in(names.keys().copied()))
        .filter(BackupRestore::finished_at.is_null() | BackupRestore::status.is_in(RestoreStatus::SWITCHES))
        .select_column(BackupRestore::server_id)
        .add_select(["restored_name", "kept_name"])
        .get()
        .await?;
    for (server, restored, kept) in copies {
        let taken = names.entry(server.cast_unsigned()).or_default();
        taken.names.push(restored);
        taken.names.extend(kept);
    }
    Ok(names)
}

fn conflict(site: &Site, server: &Server, taken: &kept_databases::Reservations) -> Option<String> {
    let user = site.unix_user();
    let database = site.database_name();
    let what = if taken.folders.contains(&site.slug) {
        format!("the folder name {}", site.slug)
    } else if taken.names.contains(&user) {
        format!("the system user {user}")
    } else if taken.names.contains(&database) {
        format!("the database name {database}")
    } else if sites::first_free_port(server.id, &server.sites, &taken.ports).is_none() {
        // The number of the old server does not matter. A move takes a free one.
        return Some(format!("{} has no free port left for another site.", server.name));
    } else {
        return None;
    };
    Some(format!(
        "{} may already use {what}. Choose another server for {}.",
        server.name, site.name
    ))
}

fn reading(site: &Site, source: &Server, server: &Server, programs: &[ServerProgram], redis: u64) -> Option<Reading> {
    let metric = server.latest_metric.as_ref()?;
    let total = metric.mem_total_bytes.filter(|bytes| *bytes > 0);
    let room_for_php =
        total.map(|_| php_versions::full(server, &server.sites, total, second(programs), redis).is_none());
    Some(Reading {
        at: metric.captured_at,
        memory: metric.mem_available_bytes.filter(|bytes| *bytes >= 0),
        disk: free_disk(metric.root_free_bytes, metric.home_free_bytes, metric.home_same_fs),
        room_for_php,
        no_memory_to_build: no_memory_to_build(site, source, server, metric),
    })
}

/// The next push is built on the new server, with the memory that a person chose or else the suggestion.
fn no_memory_to_build(site: &Site, source: &Server, server: &Server, metric: &ServerMetric) -> Option<String> {
    if !builds_here(site) {
        return None;
    }
    let (memory, name) = (Memory::read(metric), &site.name);
    if let Some(chosen) = site.build_memory_mib {
        let reason = build_settings::beyond(server, memory, chosen.try_into().ok()?)?;
        return Some(format!("{reason} Choose another server or less memory for {name}."));
    }
    let frontend = site.frontend_found.as_ref().filter(|found| found.builds)?;
    // The rule is advice. A site that is built on such a small server today can move to another one of that size, and
    // two of them never say the same number.
    let today = Memory::read(source.latest_metric.as_ref()?).total?;
    if memory.total? >= today - today / 10 {
        return None;
    }
    too_small(server, memory, frontend.library).map(|_| {
        format!(
            "{} needs more memory to build {name}. Choose another server or build with GitHub Actions.",
            server.name
        )
    })
}

fn recent_size(measured_at: Option<Timestamp>, now: Timestamp) -> bool {
    // Hourly checks give ten databases priority in turn. Two days allow 400 sites a turn with eight hours to spare.
    measured_at.is_some_and(|at| at >= now.minus(48.hours()))
}

fn free_disk(root: Option<i64>, home: Option<i64>, same: Option<bool>) -> Option<i64> {
    let root = root?;
    let free = match home {
        Some(home) => root.min(home),
        None if same == Some(false) => return None,
        None => root,
    };
    (free >= 0).then_some(free)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_days_is_the_last_usable_database_size() {
        let now: Timestamp = "2026-12-01T12:00:00Z".parse().unwrap();
        let boundary = now.minus(48.hours());
        assert!(recent_size(Some(boundary), now));
        assert!(!recent_size(Some(boundary.minus(1.seconds())), now));
        assert!(!recent_size(None, now));
    }

    #[test]
    fn separate_disks_need_both_readings() {
        assert_eq!(free_disk(Some(2), Some(100), Some(false)), Some(2));
        assert_eq!(free_disk(Some(100), Some(2), None), Some(2));
        assert_eq!(free_disk(Some(2), None, Some(true)), Some(2));
        assert_eq!(free_disk(Some(2), None, Some(false)), None);
        assert_eq!(free_disk(None, Some(2), Some(false)), None);
        assert_eq!(free_disk(Some(-1), Some(2), Some(false)), None);
    }
}
