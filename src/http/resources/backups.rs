//! Backups and restores, as the pages show them.

use std::collections::HashMap;

use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;
use sokmo_engine::copies::AgreedCopy;
use sokmo_engine::database::DatabaseKind;

use crate::actions::backups::database_server;
use crate::actions::database_copies::{self, Others};
use crate::actions::updates::ServerUpdates;
use crate::models::{
    Backup, BackupPart, BackupRestore, BackupStatus, BackupTrigger, RestoreHelp, RestoreLine, RestoreStatus, Server,
    Site, StorageOption,
};
use crate::services::remote::Remote;

/// What the page says instead of offering a restore.
fn restore_by_hand(program: DatabaseKind) -> Option<&'static str> {
    match program {
        DatabaseKind::Postgresql => None,
        DatabaseKind::Mysql => Some("Sokmo cannot restore a backup of MySQL yet. Download it and restore it by hand."),
        DatabaseKind::Mariadb => {
            Some("Sokmo cannot restore a backup of MariaDB yet. Download it and restore it by hand.")
        }
    }
}

/// A backup in a list. It says where the file is, because a person may need it without the panel.
#[derive(Serialize)]
pub struct BackupRow {
    pub id: Uuid,
    /// The site's page, while the site exists.
    pub site_id: Option<Uuid>,
    pub site_name: String,
    pub domain: String,
    pub database: String,
    pub status: BackupStatus,
    pub error: Option<String>,
    pub actor: String,
    pub bytes: Option<i64>,
    pub postgres_version: Option<i16>,
    pub program: DatabaseKind,
    /// The version of MySQL that made it, such as `9.7.4`.
    pub release: Option<String>,
    /// Tables that may be a mix of before and after, because MySQL cannot hold them still.
    pub unsteady: Vec<String>,
    /// Why Sokmo cannot restore it.
    pub restore_off: Option<&'static str>,
    pub storage: Option<String>,
    pub bucket: Option<String>,
    pub object_key: Option<String>,
    pub file_name: String,
    pub trigger: BackupTrigger,
    /// The first one since the schedule was turned on, or a try for it.
    pub first: bool,
    /// The server read and sent everything, and storage puts it together.
    pub sent: bool,
    /// 2 for the second try.
    pub attempt: i16,
    /// Why the first one failed. Only on a second try.
    pub first_try: Option<FirstTryRow>,
    /// How often in a row a deploy stopped it.
    pub deploy_stops: i16,
    pub start_after: Option<Timestamp>,
    pub created_at: Timestamp,
    pub started_at: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
    /// When it was last restored, into a database that then had every table.
    pub tested_at: Option<Timestamp>,
    pub tested_tables: Option<i32>,
    pub tested_rows: Option<i64>,
    /// Where a failed one stopped, when its reason tells.
    pub stopped_at: Option<BackupPart>,
    /// About how much disk a restore needs. Only on the site's own page.
    pub room_needed: Option<i64>,
    /// The server that a restore needs, when it does not answer.
    pub silent_server: Option<String>,
}

#[derive(Serialize)]
pub struct FirstTryRow {
    pub error: Option<String>,
    pub stopped_at: Option<BackupPart>,
}

impl BackupRow {
    /// Needs the site and the storage connection of each.
    pub async fn list(backups: &[Backup]) -> laravel::Result<Vec<Self>> {
        let host = |backup: &Backup| backup.site.as_ref().map(database_server);
        let hosts: Vec<u64> = backups.iter().filter_map(host).collect();
        let servers = Server::query().filter(Server::id.is_in(hosts)).get().await?;
        let silent: HashMap<_, _> = servers.iter().map(|server| (server.id, server.silent_name())).collect();
        Self::rows(backups, |backup| {
            let site = backup.site.as_ref().map(|site| site.public_id);
            let storage = backup.storage_connection.as_ref().map(|c| (&c.name, &c.bucket));
            Self {
                silent_server: host(backup).and_then(|id| silent.get(&id).cloned().flatten()),
                ..Self::of(backup, site, storage)
            }
        })
        .await
    }

    pub async fn for_site(backups: &[Backup], site: &Site, storage: &[StorageOption]) -> laravel::Result<Vec<Self>> {
        let connections: HashMap<_, _> = storage.iter().map(|c| (c.key, (&c.name, &c.bucket))).collect();
        Self::rows(backups, |backup| {
            let storage = backup
                .storage_connection_id
                .and_then(|id| connections.get(&id).copied());
            Self::of(backup, Some(site.public_id), storage)
        })
        .await
    }

    async fn rows(backups: &[Backup], row: impl Fn(&Backup) -> Self) -> laravel::Result<Vec<Self>> {
        let tested: Vec<u64> = backups
            .iter()
            .filter(|backup| backup.restore_tested_at.is_some())
            .map(|backup| backup.id)
            .collect();
        let mut counts = HashMap::new();
        if !tested.is_empty() {
            let restores = BackupRestore::known()
                .filter(BackupRestore::backup_id.is_in(tested) & BackupRestore::tables.is_not_null())
                .order_by(BackupRestore::id)
                .get()
                .await?;
            for restore in restores {
                counts.insert(restore.backup_id, (restore.tables, restore.rows));
            }
        }
        Ok(backups
            .iter()
            .map(|backup| {
                let (tables, rows) = counts.get(&Some(backup.id)).copied().unwrap_or_default();
                Self {
                    tested_tables: tables,
                    tested_rows: rows,
                    ..row(backup)
                }
            })
            .collect())
    }

    fn of(backup: &Backup, site_id: Option<Uuid>, storage: Option<(&String, &String)>) -> Self {
        Self {
            id: backup.public_id,
            site_id,
            site_name: backup.site_name.clone(),
            domain: backup.domain.clone(),
            database: backup.database_name.clone(),
            status: backup.known_status(),
            error: backup.error.clone(),
            actor: backup.actor.clone(),
            bytes: backup.bytes,
            postgres_version: backup.postgres_version,
            program: backup.program(),
            release: backup.database_release.clone(),
            unsteady: backup.unsteady_tables.0.clone(),
            restore_off: restore_by_hand(backup.program()),
            storage: storage.map(|(name, _)| name.clone()),
            bucket: storage.map(|(_, bucket)| bucket.clone()),
            object_key: backup.object_key.clone(),
            file_name: backup.file_name(),
            trigger: backup.trigger,
            first: backup.first,
            sent: backup.job_ended_at.is_some(),
            attempt: backup.attempt,
            first_try: backup.first_try.as_ref().map(|first_try| FirstTryRow {
                error: first_try.0.error.clone(),
                stopped_at: first_try.0.stopped_at,
            }),
            deploy_stops: backup.deploy_stops,
            start_after: backup.start_after,
            created_at: backup.created_at,
            started_at: backup.started_at,
            finished_at: backup.finished_at,
            tested_at: backup.restore_tested_at,
            tested_tables: None,
            tested_rows: None,
            stopped_at: BackupPart::reached(backup),
            room_needed: None,
            silent_server: None,
        }
    }
}

#[derive(Serialize)]
struct AgentUpdate {
    name: String,
    ip: std::net::IpAddr,
    port: i32,
    updates: ServerUpdates,
}

/// Where a restore stands, for the site's Backups tab.
#[derive(Serialize)]
pub struct RestoreState {
    pub id: Uuid,
    pub status: RestoreStatus,
    pub can_preview: bool,
    pub can_recover: bool,
    pub without_previous: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    update_agent: Option<AgentUpdate>,
    pub actor: String,
    pub backup_id: Option<Uuid>,
    pub backup_at: Timestamp,
    pub backup_bytes: i64,
    pub database: String,
    pub restored_name: String,
    /// The site's own database, while it uses the restored one.
    pub kept_name: Option<String>,
    pub log: Vec<RestoreLine>,
    pub bytes: Option<i64>,
    pub tables: Option<i32>,
    pub rows: Option<i64>,
    pub restored_bytes: Option<i64>,
    pub live_tables: Option<i32>,
    pub live_bytes: Option<i64>,
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub help: Option<RestoreHelp>,
    /// The server has not got the current job yet.
    pub waiting: bool,
    /// Nobody knows how the last job ended: which database the site uses, or whether the copy is whole.
    pub unsure: bool,
    /// When the site was deployed after the backup.
    pub deploys: Vec<Timestamp>,
    /// The site went back to its own database, which has not had the migrations of the live release.
    pub deploy_again: bool,
    pub has_redis: bool,
    pub created_at: Timestamp,
    pub switched_at: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
}

impl RestoreState {
    /// Needs the backup.
    pub fn of(
        restore: &BackupRestore,
        site: &Site,
        server: &Server,
        deploys: Vec<Timestamp>,
        deploy_again: bool,
        has_redis: bool,
    ) -> Self {
        Self {
            id: restore.public_id,
            status: restore.status.phase(),
            can_preview: database_copies::can_preview(site, server, restore),
            can_recover: false,
            update_agent: None,
            without_previous: restore.status.without_previous(),
            actor: restore.actor.clone(),
            backup_id: restore
                .backup
                .as_ref()
                .filter(|backup| backup.known_status() == BackupStatus::Succeeded)
                .map(|backup| backup.public_id),
            backup_at: restore.backup_at,
            backup_bytes: restore.backup_bytes,
            database: restore.database_name.clone(),
            restored_name: restore.restored_name.clone(),
            kept_name: restore.kept_name.clone(),
            log: restore.log.0.clone(),
            bytes: restore.bytes,
            tables: restore.tables,
            rows: restore.rows,
            restored_bytes: restore.restored_bytes,
            live_tables: restore.live_tables,
            live_bytes: restore.live_bytes,
            error: restore.error.clone(),
            help: restore.help(),
            waiting: restore.job_id.is_none(),
            unsure: restore.unsure()
                || restore.unseen_switch()
                || crate::actions::restores::overdue_switch(restore)
                || crate::actions::restores::cleaning_up(restore),
            deploys,
            deploy_again,
            has_redis,
            created_at: restore.created_at,
            switched_at: restore.switched_at,
            finished_at: restore.finished_at,
        }
    }

    /// The agent may have been updated since the failure.
    pub(crate) async fn missing(&mut self, server: &Server, can_manage: bool) -> laravel::Result<()> {
        let (text, help) = crate::actions::restores::recovery_help(server);
        self.can_recover = crate::actions::restores::can_recover(server);
        if can_manage && !self.can_recover {
            self.update_agent = Some(AgentUpdate {
                name: server.name.clone(),
                ip: server.ip_address,
                port: server.ssh_port,
                updates: ServerUpdates::for_server(server).await?,
            });
        }
        if self
            .log
            .last()
            .is_some_and(|line| Some(&line.text) == self.error.as_ref())
        {
            self.log.pop();
        }
        self.error = Some(text);
        self.help = help;
        Ok(())
    }
}

/// The database of a restore that stands beside the one that the site uses.
#[derive(Serialize)]
pub struct DatabaseCopy {
    /// Both names that it can have, when Sokmo does not know which one the site uses.
    pub name: String,
    pub unsure: bool,
    pub backup_at: Timestamp,
    /// Since when it is the site's old one. Null for a restored one that the site does not use.
    pub switched_at: Option<Timestamp>,
    /// When the restore or the switch measured it.
    pub bytes: Option<i64>,
    /// What the dialog sends back: whoever agrees to the name agrees to the database of this job.
    pub made: Vec<AgreedCopy>,
}

impl From<&BackupRestore> for DatabaseCopy {
    fn from(restore: &BackupRestore) -> Self {
        let live = restore.resting() == RestoreStatus::Live;
        let unsure = restore.unsure_switch();
        Self {
            name: restore.copies_named(),
            unsure,
            backup_at: restore.backup_at,
            switched_at: restore.switched_at.filter(|_| live && !unsure),
            made: restore.made(),
            bytes: if unsure {
                None
            } else if live {
                restore.live_bytes
            } else {
                restore.restored_bytes
            },
        }
    }
}

/// The copies of a site's database as its server says them now.
#[derive(Serialize, Default)]
pub struct OtherCopies {
    /// Those that no [`DatabaseCopy`] describes. `None`: the server should know it, and did not say it. Or there are
    /// too many.
    pub copies: Option<Vec<OtherCopy>>,
    /// The one of [`DatabaseCopy`]. `None`: it is not there, and what has its name now is in `copies`.
    pub known: Option<KnownCopy>,
    /// Two of them are the ones that [`DatabaseCopy::unsure`] names as one.
    pub both: bool,
    /// More than one removal takes.
    pub too_many: bool,
}

#[derive(Serialize)]
pub struct OtherCopy {
    pub name: String,
    /// The job that made it, for [`DatabaseCopy::made`].
    pub job: String,
    pub bytes: Option<u64>,
}

#[derive(Serialize)]
pub struct KnownCopy {
    /// Its size now.
    pub bytes: Option<u64>,
}

impl OtherCopies {
    /// `None` when nobody can say it: an older agent, or a program without a mark on a copy.
    pub async fn load(site: &Site) -> laravel::Result<Option<Self>> {
        let remote = laravel::resolve::<dyn Remote>().await?;
        Ok(match Box::pin(database_copies::others(&*remote, site)).await? {
            Others::NotAsked => None,
            Others::Silent => Some(Self::default()),
            Others::TooMany => Some(Self {
                too_many: true,
                ..Self::default()
            }),
            Others::Known { copies, known, both } => Some(Self {
                both,
                known: known.map(|copy| KnownCopy { bytes: copy.bytes }),
                too_many: false,
                copies: Some(
                    copies
                        .into_iter()
                        .map(|copy| OtherCopy {
                            name: copy.name,
                            job: copy.job,
                            bytes: copy.bytes,
                        })
                        .collect(),
                ),
            }),
        })
    }
}
