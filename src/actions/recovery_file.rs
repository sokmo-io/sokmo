//! The recovery file: with a copy of the panel it is all that a new server needs. It never holds the access key
//! of the storage, so whoever finds it cannot fetch a copy.

use std::fmt::Write;

use laravel::db;
use laravel::model::update;
use laravel::validation::invalid;
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::{backup_keys, panel_copies, panel_updates};
use crate::models::{AuditLog, BackupKey, PanelCopyPlan, StorageConnection, User};

/// Which panel it brings back, and from which day it is: somebody can have the files of several panels.
fn name(url: &str, day: &str) -> String {
    let address = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = address.split('/').next().unwrap_or_default().to_ascii_lowercase();
    let host = host.replace(|one: char| !one.is_ascii_alphanumeric() && one != '.', "-");
    // A file system takes 255 bytes, and only ASCII is left here.
    let host = &host[..host.len().min(200)];
    format!("sokmo-recovery-file-{}-{day}.txt", host.trim_matches(['-', '.']))
}

/// Why the file that the owner has does not bring this panel back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outdated {
    /// The panel locks its secrets with other keys now.
    Keys,
    /// The copies go to another place.
    Place,
}

/// Fingerprints of what a file depends on. The keys are long and random, so nobody finds them from these.
struct Marks {
    keys: String,
    place: String,
}

impl Marks {
    fn of(plan: &PanelCopyPlan, connection: &StorageConnection) -> Self {
        let app = &laravel::config().app;
        let mut keys = vec![plan.public_key.as_str(), app.cipher.name()];
        keys.extend(app.key.as_deref());
        keys.extend(app.previous_keys.iter().map(String::as_str));
        let folder = connection.object_key("panel");
        let place = [&connection.endpoint, &connection.region, &connection.bucket, &folder];
        Self {
            keys: fingerprint(&keys),
            place: fingerprint(&place.map(String::as_str)),
        }
    }

    /// What the browser gives back once it has the whole file with these marks.
    fn receipt(&self, team_key: &BackupKey) -> String {
        fingerprint(&[&self.keys, &self.place, &team_key.public_key])
    }
}

fn fingerprint(parts: &[&str]) -> String {
    let mut sum = Sha256::new();
    for part in parts {
        sum.update(part.len().to_be_bytes());
        sum.update(part);
    }
    hex::encode(sum.finalize())
}

/// Whether the owner needs a new file. `None` too while there is no file yet.
pub fn outdated(plan: &PanelCopyPlan, connection: &StorageConnection) -> Option<Outdated> {
    plan.downloaded_at?;
    let now = Marks::of(plan, connection);
    if plan.file_keys.as_ref() != Some(&now.keys) {
        Some(Outdated::Keys)
    } else if plan.file_place.as_ref() != Some(&now.place) {
        Some(Outdated::Place)
    } else {
        None
    }
}

/// The file, and the receipt that [`saved`] wants.
pub struct File {
    pub name: String,
    pub content: String,
    pub receipt: String,
}

/// Call it in a transaction. The backup key locks the team, and the plan comes after that everywhere.
async fn parts() -> laravel::Result<(BackupKey, PanelCopyPlan, StorageConnection)> {
    let team_key = backup_keys::of(&panel_copies::first_team().await?).await?;
    let Some(plan) = PanelCopyPlan::query().lock_for_update().first().await? else {
        invalid!(file => "Turn on the nightly copy of Sokmo first.");
    };
    let connection = StorageConnection::query()
        .find(plan.storage_connection_id.unwrap_or_default())
        .await?;
    let Some(connection) = connection else {
        invalid!(file => "Choose a storage for the copy of Sokmo first.");
    };
    Ok((team_key, plan, connection))
}

/// Makes the file. All but the two keys are comments, so `age` reads the file as it is.
pub async fn download(user: &User) -> laravel::Result<File> {
    db::transaction(async |_| {
        let (team_key, plan, connection) = parts().await?;
        AuditLog::for_team(
            user,
            team_key.team_id,
            "recovery_file.download",
            "Sokmo",
            "succeeded",
            None,
        )
        .await?;
        let name = name(
            &laravel::config().app.url,
            &laravel::now().strftime("%Y%m%d").to_string(),
        );
        Ok(File {
            content: text(&name, &plan, &connection, &team_key.public_key, &team_key.private_key)?,
            receipt: Marks::of(&plan, &connection).receipt(&team_key),
            name,
        })
    })
    .await
}

/// Notes that the owner has the file, with the backup key in it. An answer that got lost on its way never comes
/// here, and neither does a file from before a change.
pub async fn saved(receipt: &str) -> laravel::Result<()> {
    db::transaction(async |_| {
        let (team_key, mut plan, connection) = parts().await?;
        let marks = Marks::of(&plan, &connection);
        if marks.receipt(&team_key) != receipt {
            invalid!(receipt => "Something in this file changed in the meantime. Download it again.");
        }
        update!(plan {
            downloaded_at: Some(laravel::now().timestamp()),
            file_keys: Some(marks.keys),
            file_place: Some(marks.place),
        })
        .await?;
        backup_keys::note_saved(team_key).await
    })
    .await
}

fn text(
    name: &str,
    plan: &PanelCopyPlan,
    connection: &StorageConnection,
    team_public_key: &str,
    team_key: &str,
) -> laravel::Result<String> {
    let app = &laravel::config().app;
    let app_key = app.key.as_deref().unwrap_or_default();
    let mut settings = format!("#   APP_KEY={app_key}\n#   APP_CIPHER={}\n", app.cipher.name());
    if !app.previous_keys.is_empty() {
        let _ = writeln!(settings, "#   APP_PREVIOUS_KEYS={}", app.previous_keys.join(","));
    }
    let folder = connection.object_key("panel");
    let made = laravel::now().strftime("%Y-%m-%d %H:%M UTC");
    let release = panel_updates::running_version();
    let panel = one_line(&app.url);
    let storage = one_line(&connection.name);
    let endpoint = one_line(&connection.endpoint);
    let (region, bucket) = (one_line(&connection.region), one_line(&connection.bucket));
    Ok(format!(
        "\
# Sokmo recovery file
#
# With this file and one copy from your storage, Sokmo comes back on a new server. This file opens every copy
# and every secret in it. Keep it private, and keep it away from the bucket.
#
# Panel:    {panel}
# Made:     {made}, with Sokmo {release}
# Storage:  {storage}
# Endpoint: {endpoint}
# Region:   {region}
# Bucket:   {bucket}
# Folder:   {folder}/
#
# The access key of the storage is not in this file. Sign in at your storage service to get to the bucket.
#
#
# HOW TO COME BACK
#
# Your sites go on without Sokmo, so take your time.
#
# 1. If the old server still runs, switch it off. Two panels must never work at the same time.
#
# 2. In the bucket, open the folder above and download the newest copy. Its name says when it was made (UTC)
#    and with which version: sokmo-20260102T031000Z-v0.2.0.dump.1a2b3c4d.age
#
# 3. On a new server with Ubuntu 24.04 or 26.04, install that version of Sokmo:
#      curl -fsSL https://sokmo.io/install.sh | sudo bash -s -- --version v0.2.0
#    The address of the panel can be the old one: point its DNS at the new server first.
#
# 4. Put the copy and this file on the new server, in /root. Then open the copy there, as root. The first line
#    has the name of your copy:
#      file=sokmo-20260102T031000Z-v0.2.0.dump.1a2b3c4d.age
#      copy=${{file%.*.age}}
#      apt-get install -y age
#      install -d -m 700 /var/backups/sokmo
#      age --decrypt -i /root/{name} -o /var/backups/sokmo/$copy /root/$file
#    If age reports an error, the copy is damaged. Take the one before it, and begin again with step 2.
#
# 5. Open /home/sokmo-panel/panel/shared/.env. Remove each line there that begins with APP_KEY, APP_CIPHER or
#    APP_PREVIOUS_KEYS, and add these. Without them no saved secret opens, also not the way to your servers:
{settings}#    Other settings that you added there on the old server, such as a mail server, belong there again too.
#
# 6. Bring the copy in:
#      bash /usr/local/lib/sokmo-update/current/restore.sh $copy
#    Work that ran or waited when the copy was made does not go on. Sokmo says so where it stopped.
#
# 7. Sign in with your usual password. Look at each server and site. What was added after the copy was made
#    runs on, but Sokmo does not know it: connect it again.
#
# 8. For each team that uses GitHub, open Connections > GitHub. Check where pushes go. Only if this panel
#    replaces the old one, choose Send pushes here and confirm. Never do this to test a backup.
#
# 9. Remove this file, the copy and the opened copy from the new server:
#      rm /root/{name} /root/$file /var/backups/sokmo/$copy
#
#
# THE KEYS
#
# Opens the copies of Sokmo. Public key: {}
{}
#
# Opens the backups of the sites of the first team. Public key: {team_public_key}
{team_key}
",
        plan.public_key, &**plan.private_key,
    ))
}

/// A line that somebody typed must not end its comment.
fn one_line(text: &str) -> String {
    text.chars()
        .map(|one| if one.is_control() { ' ' } else { one })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::name;

    #[test]
    fn the_name_says_which_panel_and_day() {
        assert!(name(&format!("https://{}com", "a-long-label.".repeat(18)), "20261227").len() < 255);
        for (url, expected) in [
            ("https://panel.example.com", "panel.example.com"),
            ("https://Panel.example.com/", "panel.example.com"),
            ("http://127.0.0.1:8000/x", "127.0.0.1-8000"),
            ("http://[::1]:8000", "1--8000"),
            ("https://../a b;$(x)", ""),
        ] {
            assert_eq!(
                name(url, "20261227"),
                format!("sokmo-recovery-file-{expected}-20261227.txt")
            );
        }
    }
}
