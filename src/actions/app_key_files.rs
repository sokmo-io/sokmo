//! The app key of a site as a file for the owner. A restored database has fields that only this key reads.

use std::fmt::Write as _;

use laravel::prelude::*;
use laravel::validation::invalid;

use super::environments::{self, AppKeyPlace};
use crate::models::{AuditLog, Site, User};

/// Two lines for `.env`, and comments that say what they are. The Diary gets a line without the key.
pub async fn download(user: &User, site: &Site) -> laravel::Result<String> {
    let file = contents(site)?;
    AuditLog::for_team(
        user,
        site.team_id,
        "site.app_key.download",
        &site.domain,
        "succeeded",
        None,
    )
    .await?;
    Ok(file)
}

fn contents(site: &Site) -> laravel::Result<String> {
    let which = match environments::app_key_place(site) {
        Some(AppKeyPlace::Saved) => Some(""),
        Some(AppKeyPlace::Kept) => {
            Some("# This is the key that was on the server, not the other one that was saved in Sokmo.\n")
        }
        Some(AppKeyPlace::Changing) => {
            Some("# These are the newest keys in Sokmo. The server may still have the old ones.\n")
        }
        Some(AppKeyPlace::Waiting) => {
            Some("# These are the newest keys in Sokmo. Until the app restarts, it may still use the old ones.\n")
        }
        Some(AppKeyPlace::Unclear | AppKeyPlace::Server) | None => None,
    };
    let key = match environments::whole_line(site, "APP_KEY") {
        Ok(key) => key,
        Err(why) => {
            invalid!(app_key => format!("The APP_KEY of this site {why}, so a file with it would not help. Write the key \
                that the app uses under Environment."));
        }
    };
    let (Some(which), Some(key)) = (which, key) else {
        invalid!(app_key => "Sokmo does not have the app key of this site. Save it in Sokmo first, or deploy the site.");
    };
    let mut file = format!(
        "# App key of {}, as Sokmo had it on {} (UTC).\n{which}\
         # A restored database needs it: without it, the app cannot read its encrypted data.\n\
         # For a site in Sokmo, save each line under Environment before the first deploy. Not only in shared/.env:\n\
         # Sokmo writes that file from Environment, and a line that is only there goes away.\n\
         # Without Sokmo, put the lines into .env before the app starts, in place of the ones there.\n\
         # Keep this file safe and private.\n{key}\n",
        site.domain,
        laravel::now().format("%Y-%m-%d"),
    );
    // A key of another length than the usual one works only with its cipher.
    for name in ["APP_PREVIOUS_KEYS", "APP_CIPHER"] {
        let _ = match environments::whole_line(site, name) {
            Ok(Some(line)) => writeln!(file, "{line}"),
            Ok(None) => Ok(()),
            Err(why) => writeln!(file, "# {name} is not in this file, because in .env it {why}."),
        };
    }
    Ok(file)
}
