use laravel::db;
use laravel::model::update;
use sokmo_engine::agent;

use super::{end_placement, lock_placement, revoke};
use crate::actions::kept_databases;
use crate::models::{Server, Site};
use crate::services::{commands, remote::Connection};

#[derive(Clone, Copy)]
pub(super) enum Grant {
    Made,
    Silent,
    Refused,
    Unfinished,
}

impl Grant {
    pub(super) fn failed(output: Option<&commands::Captured>) -> Self {
        let Some(out) = output else { return Self::Silent };
        if kept_databases::refused(out.last_line()) {
            Self::Refused
        } else if out.lines.iter().any(|line| line.contains(agent::DATABASE_LEFT)) {
            Self::Made
        } else if out.disconnected || out.timed_out {
            Self::Silent
        } else {
            Self::Unfinished
        }
    }

    pub(super) fn error(self, server: &Server, site: &Site) -> laravel::Error {
        let (name, kind) = (&server.name, site.database_program().name());
        laravel::Error::msg(match self {
            Grant::Refused => return super::NameRefused(name.clone(), site.database_name()).into(),
            Grant::Made => format!(
                "{name} made the database, but could not open it for this site. Check the firewall of {name}, \
                 then retry setup."
            ),
            Grant::Silent => {
                format!("{name} did not say whether it made the database. Check that it is online, then retry setup.")
            }
            // An agent before 0.15.0 never says that the database is there.
            Grant::Unfinished => format!(
                "{name} did not finish setting up the database. Check on its page that {kind} is running, then \
                 retry setup."
            ),
        })
    }

    fn reserves_name(self, unsure_before: bool) -> bool {
        match self {
            Self::Made | Self::Silent => true,
            Self::Refused => false,
            Self::Unfinished => unsure_before,
        }
    }
}

/// The login can close without settling whether the database was made.
pub(super) struct Attempt {
    unsure_before: bool,
    pub(super) open: bool,
    answer: Option<Grant>,
}

impl Attempt {
    pub(super) fn new(unsure_before: bool) -> Self {
        Self {
            unsure_before,
            open: unsure_before,
            answer: None,
        }
    }

    /// The server named and closed a login of an earlier setup, so that one can have made the database too.
    pub(super) fn closed_an_earlier_one(&mut self) {
        self.open = false;
        self.unsure_before = true;
    }

    pub(super) async fn clean_up(&mut self, db: &Connection, site: &Site, grant: Grant, in_use: bool) {
        // A name of somebody else opens nothing.
        self.open |= !matches!(grant, Grant::Refused);
        if in_use {
            return;
        }
        // An early failure at the public address says nothing about a grant at the private one.
        if self.answer.is_none() || !matches!(grant, Grant::Unfinished) {
            self.answer = Some(grant);
        }
        match revoke(db, site.database_identity()).await {
            Ok(()) => self.open = false,
            Err(error) => tracing::warn!(site_id = site.id, %error, "could not close the database login"),
        }
    }

    pub(super) async fn save_failure(self, server: &Server, db: &Connection, site: &mut Site) -> laravel::Result<()> {
        if self.open && self.answer.is_none() {
            return Ok(());
        }
        // The old login can have closed before the second grant even ran.
        let grant = self.answer.unwrap_or(Grant::Unfinished);
        let reserve = grant.reserves_name(self.unsure_before);
        let missing = if matches!(grant, Grant::Refused) {
            kept_databases::Missing {
                names: vec![site.database_name()],
                ..Default::default()
            }
        } else if !self.open && self.unsure_before && reserve {
            kept_databases::missing(server, &*db.runner, site).await
        } else if matches!(grant, Grant::Made) {
            kept_databases::Missing {
                present: vec![site.database_name()],
                ..Default::default()
            }
        } else {
            kept_databases::Missing::default()
        };

        *site = db::transaction(async |_| {
            let server_id = kept_databases::lock_server(site).await?;
            let mut latest = lock_placement(site).await?;
            let started = |site: &Site| site.setup_started_at.map(|at| at.as_microsecond());
            if !latest.database_login_unsure
                || latest.database_server_id != Some(server_id)
                || latest.database_identity() != site.database_identity()
                || started(&latest) != started(site)
            {
                return Ok(latest);
            }
            if !self.open && latest.database_network.is_some() {
                end_placement(server_id, &mut latest, &missing).await?;
                Box::pin(crate::actions::site_keys::placement_changed(&mut latest)).await?;
                return Ok(latest);
            }
            if !missing.names.is_empty() {
                kept_databases::forget_names(server_id, &latest, &missing.names).await?;
            }
            let name = latest.database_name();
            if reserve && !missing.names.contains(&name) {
                let confirmed = missing.present.contains(&name);
                kept_databases::remember_name(server_id, &latest, name, confirmed).await?;
            }
            if !self.open {
                update!(latest {
                    database_login_unsure: false
                })
                .await?;
            }
            Ok(latest)
        })
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_a_login_after_an_early_failure_keeps_the_previous_setups_database() {
        for (grant, first, retry) in [
            (Grant::Made, true, true),
            (Grant::Silent, true, true),
            (Grant::Refused, false, false),
            (Grant::Unfinished, false, true),
        ] {
            assert_eq!(grant.reserves_name(false), first);
            assert_eq!(grant.reserves_name(true), retry);
        }
    }

    #[tokio::test]
    async fn a_lost_grant_reserves_the_name_unless_the_server_refused_it() {
        use sokmo_engine::{FakeResponse, FakeRunner};

        let taken = "A PostgreSQL role already exists for another site.";
        for (exit, said, reserve) in [
            (1, agent::DATABASE_LEFT, true),
            (1, "No firewall", false),
            (255, taken, false),
            (255, "", true),
            (124, "", true),
        ] {
            let runner = FakeRunner::new();
            let command = agent::version();
            runner.on_key(&command.key, FakeResponse::exit(exit).stderr(said));
            let output = commands::capture_data(&runner, &command).await.unwrap();
            assert_eq!(
                Grant::failed(Some(&output)).reserves_name(false),
                reserve,
                "{exit}: {said}"
            );
        }
        assert!(Grant::failed(None).reserves_name(false));
    }
}
