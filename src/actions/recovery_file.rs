//! The recovery file: with a copy of the panel it is all that a new server needs. It never holds the access key
//! of the storage, so whoever finds it cannot fetch a copy.

use std::fmt::Write;

use laravel::config::app::App;
use laravel::db;
use laravel::model::update;
use laravel::validation::invalid;
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::{backup_keys, panel_copies, panel_updates};
use crate::models::{AuditLog, BackupKey, PanelCopyPlan, StorageConnection, User};
use crate::services::own_settings::SettingsFile;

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
    /// Somebody added a setting to the panel's `.env`, changed one of the installer or took one away.
    Settings,
}

/// Fingerprints of what a file depends on. The keys are long and random, so nobody finds them from these.
struct Marks {
    /// The first half is of the keys. The second one goes on with it while there are no own settings, as in the
    /// marks from before the file named them, and is of their names otherwise.
    keys: String,
    place: String,
}

/// Of the letters of a fingerprint, 128 bits.
const HALF: usize = 32;

impl Marks {
    /// `own` has the names of the own settings, or `None` when nobody knows them.
    fn of(plan: &PanelCopyPlan, connection: &StorageConnection, own: Option<&[String]>) -> Self {
        let app = &laravel::config().app;
        let mut keys = vec![plan.public_key.as_str(), app.cipher.name()];
        keys.extend(app.key.as_deref());
        keys.extend(app.previous_keys.iter().map(String::as_str));
        let folder = connection.object_key("panel");
        let place = [&connection.endpoint, &connection.region, &connection.bucket, &folder];
        let mut keys = fingerprint(&keys);
        match own {
            Some([]) => {}
            Some(names) => {
                let names: Vec<_> = names.iter().map(String::as_str).collect();
                keys.replace_range(HALF.., &fingerprint(&names)[..HALF]);
            }
            None => keys.replace_range(HALF.., &"?".repeat(HALF)),
        }
        Self {
            keys,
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
pub fn outdated(plan: &PanelCopyPlan, connection: &StorageConnection, own: Option<&[String]>) -> Option<Outdated> {
    plan.downloaded_at?;
    let now = Marks::of(plan, connection, own);
    let file = plan.file_keys.as_deref().unwrap_or_default();
    if file.get(..HALF) != now.keys.get(..HALF) {
        Some(Outdated::Keys)
    } else if plan.file_place.as_ref() != Some(&now.place) {
        Some(Outdated::Place)
    } else if own.is_some() && file != now.keys {
        Some(Outdated::Settings)
    } else {
        None
    }
}

pub async fn own_settings() -> laravel::Result<Option<Vec<String>>> {
    Ok(laravel::resolve::<SettingsFile>().await?.own_names().await)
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
    let own = own_settings().await?;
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
            content: text(&name, &plan, &connection, &team_key, own.as_deref())?,
            receipt: Marks::of(&plan, &connection, own.as_deref()).receipt(&team_key),
            name,
        })
    })
    .await
}

/// Notes that the owner has the file, with the backup key in it. An answer that got lost on its way never comes
/// here, and neither does a file from before a change.
pub async fn saved(receipt: &str) -> laravel::Result<()> {
    let own = own_settings().await?;
    db::transaction(async |_| {
        let (team_key, mut plan, connection) = parts().await?;
        let marks = Marks::of(&plan, &connection, own.as_deref());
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

/// The settings that a new server does not have: the keys whole, and of the own ones the names.
fn settings(app: &App, own: Option<&[String]>) -> String {
    let app_key = app.key.as_deref().unwrap_or_default();
    let mut settings = format!("#   APP_KEY={app_key}\n#   APP_CIPHER={}\n", app.cipher.name());
    if !app.previous_keys.is_empty() {
        let _ = writeln!(settings, "#   APP_PREVIOUS_KEYS={}", app.previous_keys.join(","));
    }
    match own {
        Some(names) => added_settings(&mut settings, names),
        None => settings.push_str(
            "\
#
#    Sokmo could not read its settings when it made this file. If you added some on the old server, such as a
#    mail server, add them again too.
#    Leave out settings for the queue, sessions, the cache and Redis until the new panel works. An old queue
#    can hold jobs that would run again.
",
        ),
    }
    settings
}

fn added_settings(settings: &mut String, names: &[String]) {
    let mut put_back = String::new();
    let mut database = String::new();
    let mut queue = String::new();
    let mut address = String::new();
    for name in names {
        let group = match name.as_str() {
            "DB_CONNECTION"
            | "DB_READ_HOSTS"
            | "DB_WRITE_URL"
            | "DB_STICKY"
            | "SESSION_CONNECTION"
            | "DB_CACHE_CONNECTION"
            | "DB_CACHE_LOCK_CONNECTION"
            | "DB_FEATURE_CONNECTION"
            | "DB_QUEUE_CONNECTION"
            | "DB_QUEUE_FAILED_CONNECTION"
            | "DB_WORKFLOW_CONNECTION" => &mut database,
            "QUEUE_CONNECTION"
            | "REDIS_URL"
            | "REDIS_DB"
            | "REDIS_QUEUE_CONNECTION"
            | "REDIS_QUEUE"
            | "SQS_PREFIX"
            | "SQS_QUEUE"
            | "SQS_SUFFIX"
            | "AWS_ENDPOINT_URL_SQS"
            | "SQS_OVERFLOW_ENABLED"
            | "SQS_OVERFLOW_STORE"
            | "LARAVEL_CLOUD_MANAGED_QUEUES_CONFIG"
            | "CLOUD_QUEUE_OVERFLOW_ENABLED"
            | "CLOUD_QUEUE_OVERFLOW_STORE"
            | "CLOUD_QUEUE_OVERFLOW_ALWAYS"
            | "BROADCAST_QUEUE_CONNECTION"
            | "MAIL_QUEUE_CONNECTION"
            | "SMS_QUEUE_CONNECTION"
            | "DB_QUEUE_TABLE"
            | "SESSION_DRIVER"
            | "CACHE_STORE"
            | "REDIS_CACHE_CONNECTION"
            | "REDIS_CACHE_DB"
            | "REDIS_CACHE_LOCK_CONNECTION"
            | "BROADCAST_CONNECTION" => &mut queue,
            "SOKMO_PANEL_IP" => &mut address,
            _ => &mut put_back,
        };
        let _ = writeln!(group, "#      {name}");
    }
    if !put_back.is_empty() {
        settings.push_str(
            "\
#
#    You also changed or added these settings on the old server. Write each one there again with its value. If
#    its line is there already, change that line:
",
        );
        settings.push_str(&put_back);
        settings.push_str("#    Their values are not in this file. Keep them in a password manager.\n");
    }
    if !database.is_empty() {
        settings.push_str("#\n#    Leave these out because the copy goes into the database of the new server.\n");
        settings.push_str(&database);
    }
    if !queue.is_empty() {
        settings.push_str(
            "\
#
#    Leave these out at first. They can lead to old jobs that would run again, or to a Redis server that is not
#    ready. Set them again when the new panel works, that queue is empty and that server answers.
",
        );
        settings.push_str(&queue);
    }
    if !address.is_empty() {
        settings.push_str("#\n#    Use the address of the new server, or leave this out.\n");
        settings.push_str(&address);
    }
}

fn text(
    name: &str,
    plan: &PanelCopyPlan,
    connection: &StorageConnection,
    team_key: &BackupKey,
    own: Option<&[String]>,
) -> laravel::Result<String> {
    let app = &laravel::config().app;
    let settings = settings(app, own);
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
# Sites on other servers go on without Sokmo, so take your time. Sites on the server of the panel stopped with
# it. This file and the copy bring back Sokmo only. The databases of those sites come
# back from their own backups.
#
# 1. If the old server still runs, switch it off. Two panels must never work at the same time.
#    Do sites run on it too? They stop then. First save their databases, uploaded files and .env.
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
{settings}#
# 6. Bring the copy in:
#      bash /usr/local/lib/sokmo-update/current/restore.sh $copy
#    Work that ran or waited when the copy was made does not go on. Sokmo says so where it stopped.
#
# 7. Sign in with your usual password. A passkey works only at the old address of the panel. If you cannot get in
#    without it, run this on the new server, open the link that it prints and choose a new password:
#      sudo sokmo-rescue <email> --second-factor
#    This also removes your old passkeys and your authenticator app. Set up a new one after you sign in.
#    Then look at each server and site. What was added after the copy was made runs on, but Sokmo does not know
#    it: connect it again.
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
# Opens the backups of the sites of the first team. Public key: {}
{}
",
        plan.public_key, &**plan.private_key, team_key.public_key, &**team_key.private_key,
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
    use super::{App, name, settings};

    #[test]
    fn an_outside_queue_must_be_empty_before_it_is_used_again() {
        let names = [
            "MAIL_MAILER",
            "QUEUE_CONNECTION",
            "REDIS_URL",
            "REDIS_DB",
            "REDIS_QUEUE_CONNECTION",
            "REDIS_QUEUE",
            "SQS_PREFIX",
            "SQS_QUEUE",
            "SQS_SUFFIX",
            "AWS_ENDPOINT_URL_SQS",
            "LARAVEL_CLOUD_MANAGED_QUEUES_CONFIG",
            "DB_QUEUE_TABLE",
            "SESSION_DRIVER",
            "CACHE_STORE",
        ]
        .map(String::from);
        let text = settings(&App::default(), Some(&names));
        let (put_back, queue) = text.split_once("Leave these out at first.").unwrap();
        assert!(put_back.contains("#      MAIL_MAILER\n"));
        for name in &names[1..] {
            let line = format!("#      {name}\n");
            assert!(!put_back.contains(&line) && queue.contains(&line), "{name}");
        }
    }

    #[test]
    fn the_old_database_connections_stay_out() {
        let names = [
            "SESSION_CONNECTION",
            "DB_QUEUE_CONNECTION",
            "DB_QUEUE_FAILED_CONNECTION",
            "DB_CACHE_CONNECTION",
            "DB_CACHE_LOCK_CONNECTION",
            "DB_FEATURE_CONNECTION",
            "DB_WORKFLOW_CONNECTION",
        ]
        .map(String::from);
        let text = settings(&App::default(), Some(&names));
        assert!(!text.contains("Write each one"));
        let (_, database) = text.split_once("the database of the new server.\n").unwrap();
        for name in names {
            assert!(database.contains(&format!("#      {name}\n")));
        }
    }

    #[test]
    fn the_copy_goes_to_the_new_servers_database() {
        let names = ["DB_CONNECTION", "DB_READ_HOSTS", "DB_STICKY", "DB_WRITE_URL"].map(String::from);
        let text = settings(&App::default(), Some(&names));
        assert!(!text.contains("Write each one"));
        assert!(text.contains("Leave these out because the copy goes into the database of the new server."));
        for name in names {
            assert!(text.contains(&format!("#      {name}\n")));
        }
    }

    #[test]
    fn the_old_address_stays_out_of_the_settings_to_put_back() {
        let names = ["DB_MAX_CONNECTIONS", "SOKMO_PANEL_IP"].map(String::from);
        let text = settings(&App::default(), Some(&names));
        let (put_back, address) = text
            .split_once("Use the address of the new server, or leave this out.")
            .unwrap();
        assert!(put_back.contains("DB_MAX_CONNECTIONS"));
        assert!(!put_back.contains("SOKMO_PANEL_IP"));
        assert!(address.contains("#      SOKMO_PANEL_IP\n"));
    }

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
