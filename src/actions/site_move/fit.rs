use laravel::str::Uuid;
use laravel::time::{Dates, Timestamp};
use sokmo_engine::php::PhpVersion;

use super::{Destination, State};
use crate::models::{METRICS_FRESH_SECONDS, Provider, ServerRole};

pub(super) struct Needs<'a> {
    pub site: &'a str,
    pub php: Option<PhpVersion>,
    pub postgres: Option<i16>,
    pub disk: Option<i64>,
}

pub(super) struct Host<'a> {
    pub id: Uuid,
    pub name: &'a str,
    pub provider: Provider,
    pub role: ServerRole,
    pub agent: Agent,
    pub conflict: Option<String>,
    pub away: Option<String>,
    pub postgres: Option<i16>,
    pub has_installation: bool,
    pub has_php: bool,
    pub reading: Option<Reading>,
}

pub(super) enum Agent {
    Ready,
    Missing,
    Old,
    Newer,
    Unknown,
}

pub(super) struct Reading {
    pub at: Timestamp,
    pub memory: Option<i64>,
    pub disk: Option<i64>,
    pub room_for_php: Option<bool>,
    /// Why a site that its server builds could not be built there.
    pub no_memory_to_build: Option<String>,
}

pub(super) fn destinations<'a>(
    needs: &Needs<'_>,
    hosts: impl IntoIterator<Item = Host<'a>>,
    now: Timestamp,
) -> Vec<Destination> {
    let mut rows: Vec<_> = hosts.into_iter().map(|host| host.check(needs, now)).collect();
    let best = rows
        .iter_mut()
        .rev()
        .filter(|row| matches!(row.state, State::Fits | State::FitsAfterInstall))
        .max_by_key(|row| row.free_memory_bytes);
    if let Some(best) = best {
        best.suggested = true;
    }
    rows
}

impl Host<'_> {
    fn check(self, needs: &Needs<'_>, now: Timestamp) -> Destination {
        let (state, reason, installs) = match self.fit(needs, now) {
            Err((state, reason)) => (state, Some(reason), vec![]),
            Ok(php) if !self.has_php => (State::FitsAfterInstall, None, vec![format!("PHP {php}")]),
            Ok(_) => (State::Fits, None, vec![]),
        };
        let reading = self.reading.as_ref();
        Destination {
            id: self.id,
            name: self.name.to_owned(),
            provider: self.provider,
            free_memory_bytes: reading.and_then(|read| read.memory),
            free_disk_bytes: reading.and_then(|read| read.disk),
            measured_at: reading.map(|read| read.at),
            state,
            reason,
            installs,
            suggested: false,
            has_installation: self.has_installation,
        }
    }

    fn fit(&self, needs: &Needs<'_>, now: Timestamp) -> Result<PhpVersion, (State, String)> {
        let (site, server) = (needs.site, self.name);
        if let Some(reason) = self.refusal(needs) {
            return Err((State::DoesNotFit, reason));
        }
        let wait = |what: &str| {
            (
                State::Unknown,
                format!("Wait for {what} before moving {site} to {server}."),
            )
        };
        if matches!(self.agent, Agent::Unknown) {
            return Err(wait("the agent version"));
        }
        if self.postgres.is_none() || needs.postgres.is_none() {
            return Err(wait("the PostgreSQL version"));
        }
        let php = needs.php.ok_or_else(|| wait("the PHP version"))?;
        let needed = needs.disk.ok_or_else(|| wait("the database size"))?;
        let fresh = self
            .reading
            .as_ref()
            .filter(|read| read.at.diff_in_seconds(&now) <= METRICS_FRESH_SECONDS);
        let Some(Reading {
            memory: Some(memory),
            disk: Some(disk),
            room_for_php: Some(room),
            no_memory_to_build,
            ..
        }) = fresh
        else {
            return Err(wait("a new disk and memory reading"));
        };
        if *disk < needed {
            return Err((
                State::DoesNotFit,
                format!("{server} needs more free disk space for {site}. Choose another server."),
            ));
        }
        // The trial reserves the memory of two PHP sites. Only one moves here.
        const SITE_BYTES: i64 = (sokmo_engine::php::room::TRIAL / 2) as i64 * 1024 * 1024;
        if !room || *memory < SITE_BYTES {
            return Err((
                State::DoesNotFit,
                format!("{server} needs more free memory for {site}. Choose another server."),
            ));
        }
        if let Some(reason) = no_memory_to_build {
            return Err((State::DoesNotFit, reason.clone()));
        }
        Ok(php)
    }

    fn refusal(&self, needs: &Needs<'_>) -> Option<String> {
        let (site, server) = (needs.site, self.name);
        match self.role {
            ServerRole::App => {
                return Some(format!(
                    "{server} cannot keep databases. Choose another server for {site}."
                ));
            }
            ServerRole::Database => {
                return Some(format!("{server} cannot run apps. Choose another server for {site}."));
            }
            ServerRole::Unknown => return Some(format!("Update the panel to check if {server} can run {site}.")),
            ServerRole::AppDatabase => {}
        }
        if let (Some(has), Some(wants)) = (self.postgres, needs.postgres)
            && has < wants
        {
            return Some(format!("{server} has PostgreSQL {has}. {site} needs {wants} or newer."));
        }
        if let Some(reason) = &self.conflict {
            return Some(reason.clone());
        }
        if let Some(away) = &self.away {
            return Some(format!("{site} cannot move yet. {away}"));
        }
        match self.agent {
            Agent::Missing => Some(format!(
                "For {site}, switch {server} to the Sokmo agent on its server page."
            )),
            Agent::Old => Some(format!(
                "The agent on {server} is too old for {site}. Wait for its update."
            )),
            Agent::Newer => Some(format!(
                "The agent on {server} is newer. Update the panel before moving {site}."
            )),
            Agent::Ready | Agent::Unknown => None,
        }
    }
}
