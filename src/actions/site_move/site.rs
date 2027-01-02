use sokmo_engine::database::DatabaseKind;

use super::Eligibility;
use crate::actions::database_logins::OwnDatabase;
use crate::actions::deployments::{SiteBusy, check_build_place};
use crate::actions::environments::AppKeyPlace;
use crate::actions::{database_passwords, environments, php_versions, restore_tests, restores, tuning};
use crate::models::{Backup, PasswordChangeState, Runtime, Server, SetupStatus, Site, SitePasswordChange};

pub(super) async fn database_problem(site: &Site, source: &Server) -> laravel::Result<Option<String>> {
    let environment = environments::contents(site);
    let parts = ["DB_HOST", "DB_PORT", "DB_DATABASE"];
    let value = |key| environments::last_value(environment, key).flatten();
    // A missing reference to DATABASE_URL can look like an absent key and fall back to the parts.
    let unresolved = ["DB_URL", "DATABASE_URL", "DB_CONNECTION"]
        .into_iter()
        .chain(parts)
        .any(|key| environments::raw_value(environment, key, site.runtime).is_some() && value(key).is_none());
    // Laravel before 11 ignores DB_URL. Sokmo sets DB_CONNECTION alongside DATABASE_URL.
    let given = |key| value(key).is_some_and(|v| !v.is_empty());
    let separate = parts.into_iter().any(given) || given("DB_CONNECTION") && !given("DATABASE_URL");
    let conflict = site.runtime == Runtime::Php
        && given("DB_URL")
        && separate
        && !OwnDatabase::on(site, source).is_in_parts(&environments::without_key(environment, "DB_URL"), true);
    if !unresolved && !conflict && environments::writes_to_own_database(site, environment).await? == Some(true) {
        return Ok(None);
    }
    Ok(Some(format!(
        "{} may use another database. Please check the database settings first.",
        site.name
    )))
}

pub(super) enum Account {
    Own,
    Shared,
    SetUpToShare,
}

impl Account {
    pub fn of(site: &Site, sites: &[Site]) -> Self {
        let user = site.unix_user();
        if sites
            .iter()
            .any(|other| other.id != site.id && other.unix_user() == user)
        {
            Self::Shared
        } else if site.shared_with.is_some() {
            Self::SetUpToShare
        } else {
            Self::Own
        }
    }
}

pub(super) async fn unfinished(site: &Site, server: &str) -> laravel::Result<Option<String>> {
    if let Some(reason) = super::reason(site).await? {
        return Ok(Some(reason));
    }
    if let Some(reason) = site.finish_removal() {
        return Ok(Some(reason.into()));
    }
    let name = &site.name;
    if site.removal_error.is_some() && site.removal_begun.is_none() {
        return Ok(Some(format!(
            "Sokmo cannot tell whether deletion of {name} started. Check the site on {server} first."
        )));
    }
    if site.environment_error.is_some() {
        return Ok(Some(format!(
            "The last change to the settings for {name} failed. Check the Environment page."
        )));
    }
    if site.is_unfamiliar() || check_build_place(site).is_err() {
        return Ok(Some(format!(
            "Update the panel to check the state of {name} on {server}."
        )));
    }
    if site.setup_waiting_at.is_some() {
        return Ok(Some(format!("Wait for {server} to finish setup for {name}.")));
    }
    if let Some(reason) = tuning::address_waits(site.id).await? {
        return Ok(Some(reason.into()));
    }
    if !site.environment_changes.is_empty() && site.environment_pending_at.is_none() {
        if site.setup_status != SetupStatus::Ok {
            return Ok(Some(format!("Finish setup for {name} on {server} first.")));
        }
        if site.current_release_id.is_some() {
            return Ok(Some(format!(
                "Some settings for {name} are waiting for a restart. Restart the app on the Environment page."
            )));
        }
    }
    if let Some(change) = SitePasswordChange::open()
        .filter(SitePasswordChange::site_id.eq(site.id))
        .first()
        .await?
    {
        if change.state == PasswordChangeState::Unknown {
            return Ok(Some(format!(
                "Update the panel to check the database password change for {name}."
            )));
        }
        let repair = database_passwords::repair(&change);
        return Ok(Some(repair.unwrap_or_else(|| {
            format!("Wait for the database password change for {name} to finish.")
        })));
    }
    if let Some(hold) = restores::held_by_switch(site).await? {
        return Ok(Some(match hold {
            SiteBusy::RestoreUnknown => format!("Update the panel to check the unfinished restore for {name}."),
            _ => hold.to_string(),
        }));
    }
    if restores::current(site).await?.is_some() || restore_tests::open(site).await? {
        return Ok(Some(format!(
            "Finish the restore for {name} on the Backups page first."
        )));
    }
    if Backup::busy_on(site).exists().await? {
        return Ok(Some(format!(
            "Check the unfinished backup of {name} on the Backups page."
        )));
    }
    Ok(php_versions::site_at_work(site)
        .await?
        .then(|| format!("Wait for {server} to finish work on {name}.")))
}

/// Without the same key on the new server, the app could not read what it encrypted here.
///
/// The panel can be wrong: after its own restore, or after a change by hand on the server. So a move also has to
/// compare the key with the one on the old server before the switch.
pub(super) fn app_key_problem(site: &Site, server: &str) -> Option<String> {
    let name = &site.name;
    match environments::app_key_place(site)? {
        AppKeyPlace::Saved | AppKeyPlace::Kept => None,
        AppKeyPlace::Changing | AppKeyPlace::Waiting => Some(format!(
            "Wait until {name} uses its new app key, or restart the app on the Environment page."
        )),
        AppKeyPlace::Unclear => Some(format!(
            "Sokmo cannot tell which app key {name} uses. Write the key itself on the Environment page."
        )),
        AppKeyPlace::Server => Some(format!(
            "The app key of {name} is only on {server}. Save it on the Backups page first."
        )),
    }
}

pub(super) struct Facts<'a> {
    pub name: &'a str,
    pub server: &'a str,
    pub runtime: Runtime,
    pub database: &'a str,
    pub program: Option<DatabaseKind>,
    pub remote: bool,
    pub database_problem: Option<String>,
    pub redis: bool,
    pub horizon: bool,
    pub account: Account,
    pub extensions: bool,
    pub logins: bool,
    pub live: bool,
    pub unfinished: Option<String>,
    pub app_key_problem: Option<String>,
}

impl Facts<'_> {
    pub fn eligibility(self) -> Eligibility {
        let (site, server) = (self.name, self.server);
        let reason = match self.database {
            _ if self.runtime != Runtime::Php => {
                format!("Keep {site} on {server} because only PHP sites can move.")
            }
            "file" => format!("Keep {site} on {server} because Sokmo cannot move a database file yet."),
            "none" => format!("Keep {site} on {server} because it has no database managed by Sokmo."),
            place if place == "server" || self.remote => {
                format!("Keep {site} on {server} because its database is on another server.")
            }
            place if place != "local" || self.program != Some(DatabaseKind::Postgresql) => {
                format!("Keep {site} on {server} because only sites with PostgreSQL can move.")
            }
            _ if let Some(reason) = self.database_problem => reason,
            _ if self.horizon => format!("Keep {site} on {server} because Sokmo cannot move Horizon yet."),
            _ if self.redis => format!("Keep {site} on {server} because Sokmo cannot move Redis yet."),
            _ if self.extensions => {
                format!("Keep {site} on {server} because Sokmo cannot move extra PHP extensions yet.")
            }
            _ if matches!(self.account, Account::Shared) => {
                format!("Keep {site} on {server} because it shares a user account with another site.")
            }
            _ if matches!(self.account, Account::SetUpToShare) => {
                format!("Keep {site} on {server} because it was set up with a shared account.")
            }
            _ if self.logins => format!("Remove personal database logins before moving {site} from {server}."),
            _ if let Some(reason) = self.unfinished => reason,
            _ if self.live
                && let Some(reason) = self.app_key_problem =>
            {
                reason
            }
            _ if !self.live => format!("Deploy {site} on {server} first so it has a live release."),
            _ => {
                return Eligibility::AskOwner {
                    question: format!("Does {site} keep any uploaded files on {server}?"),
                };
            }
        };
        Eligibility::Refused { reason }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shop() -> Facts<'static> {
        Facts {
            name: "shop",
            server: "web-1",
            runtime: Runtime::Php,
            database: "local",
            program: Some(DatabaseKind::Postgresql),
            remote: false,
            database_problem: None,
            redis: false,
            horizon: false,
            account: Account::Own,
            extensions: false,
            logins: false,
            live: true,
            unfinished: None,
            app_key_problem: None,
        }
    }

    #[test]
    fn uploads_always_need_an_answer_from_the_owner() {
        let Eligibility::AskOwner { question } = shop().eligibility() else {
            panic!("Only the owner can say whether there are uploads");
        };
        assert!(question.contains("shop") && question.contains("web-1"));
        assert!(question.contains("upload") && question.ends_with('?'));
    }

    fn refused(site: Facts<'_>, why: &str) {
        let Eligibility::Refused { reason } = site.eligibility() else {
            panic!("Expected a refusal about {why}");
        };
        assert!(
            reason.contains("shop") && reason.contains("web-1") && reason.contains(why),
            "{reason}"
        );
        assert!(reason.chars().count() <= 90);
    }

    #[test]
    fn only_php_with_local_postgres_can_move() {
        for runtime in [Runtime::Rust, Runtime::Go, Runtime::Unknown] {
            refused(Facts { runtime, ..shop() }, "PHP");
        }
        for program in [Some(DatabaseKind::Mysql), Some(DatabaseKind::Mariadb), None] {
            refused(Facts { program, ..shop() }, "PostgreSQL");
        }
        for (database, why) in [
            ("file", "file"),
            ("none", "no database managed by Sokmo"),
            ("server", "another server"),
            ("other", "PostgreSQL"),
        ] {
            refused(Facts { database, ..shop() }, why);
        }
        refused(Facts { remote: true, ..shop() }, "another server");
    }

    #[test]
    fn dependencies_and_unfinished_work_block_a_move_in_that_order() {
        refused(Facts { redis: true, ..shop() }, "Redis");
        refused(
            Facts {
                horizon: true,
                ..shop()
            },
            "Horizon",
        );
        refused(
            Facts {
                account: Account::Shared,
                ..shop()
            },
            "shares",
        );
        refused(
            Facts {
                account: Account::SetUpToShare,
                ..shop()
            },
            "shared account",
        );
        refused(
            Facts {
                extensions: true,
                ..shop()
            },
            "PHP extensions",
        );
        refused(Facts { logins: true, ..shop() }, "login");
        refused(Facts { live: false, ..shop() }, "live release");
        refused(
            Facts {
                unfinished: Some("Wait for web-1 to finish work on shop.".into()),
                ..shop()
            },
            "finish",
        );
        refused(
            Facts {
                unfinished: Some("Wait for web-1 to finish work on shop.".into()),
                logins: true,
                ..shop()
            },
            "login",
        );
    }
}
