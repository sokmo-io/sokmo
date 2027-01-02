use laravel::auth::{Access, policy};
use laravel::db::{Builder, Condition, Json};
use laravel::model::{BelongsTo, model};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use sokmo_engine::copies::AgreedCopy;

use crate::models::{Backup, Server, Site, StopCause, Team, TeamRole, User, team_access};

/// A backup that was restored beside the site's database. A person's copy stays until they remove
/// it, and the site has at most one. That of a test is gone before the test ends.
#[model(route_key = "public_id")]
pub struct BackupRestore {
    pub id: u64,
    #[default]
    pub public_id: Uuid,
    pub team_id: u64,
    pub backup_id: Option<u64>,
    pub site_id: Option<u64>,
    /// The server the database is on.
    pub server_id: Option<u64>,
    pub site_name: String,
    pub domain: String,
    pub database_name: String,
    /// Who asked for it.
    pub actor: String,
    #[default]
    pub purpose: RestorePurpose,
    /// A test that PostgreSQL refused runs a second time before it counts.
    #[default]
    pub attempt: i16,
    pub status: RestoreStatus,
    /// When the backup began. What the app wrote later is not in it.
    pub backup_at: Timestamp,
    pub backup_bytes: i64,
    /// The name of the restored database while the site does not use it.
    pub restored_name: String,
    /// The name of the site's own database while it uses the restored one.
    pub kept_name: Option<String>,
    /// The job on the server for the current status.
    pub job_id: Option<Uuid>,
    /// The job that may have made the copy, when nobody heard how it ended. Only that copy is removed then.
    pub made_by: Option<Uuid>,
    /// Its removal waits until the server has an agent that compares that job. Nothing else waits for this.
    #[default]
    pub waits_for_agent: bool,
    /// The agent that made the copy lets personal logins read it.
    #[default]
    pub opens_to_people: bool,
    /// The job that gave [`Self::copy`] its name, which the server says too. Empty: from before Sokmo kept it.
    pub copy_job: Option<Uuid>,
    /// What happened, for the page. Only our own words.
    #[default]
    pub log: Json<Vec<RestoreLine>>,
    /// How much of the backup the server has read.
    pub bytes: Option<i64>,
    pub tables: Option<i32>,
    pub rows: Option<i64>,
    pub restored_bytes: Option<i64>,
    /// How long the server took to make the copy and count it.
    pub seconds: Option<i32>,
    /// The site's own database when the restore began.
    pub live_tables: Option<i32>,
    pub live_bytes: Option<i64>,
    /// Why the last thing did not work, in words safe to show.
    pub error: Option<String>,
    /// When the schedule wanted this weekly test. Empty: a person asked, or it is from before.
    pub planned_at: Option<Timestamp>,
    /// When this test last made way for other work. It has as long to start again from then on.
    #[serde(skip)]
    pub made_way_at: Option<Timestamp>,
    /// When a person asked for the switch that waits or runs. Empty for all other work.
    #[serde(skip)]
    pub switch_asked_at: Option<Timestamp>,
    /// A worker is sending the job since then.
    pub claimed_at: Option<Timestamp>,
    /// When the current job was sent.
    pub sent_at: Option<Timestamp>,
    /// Who asked the server to stop the current job of a test. Saved first, because the panel can hear that it
    /// stopped before the one who asked does.
    #[serde(skip)]
    pub stopping: Option<StopCause>,
    /// The current job is over since then, and neither the server nor the names of the databases say how.
    pub unsure_since: Option<Timestamp>,
    pub ready_at: Option<Timestamp>,
    pub switched_at: Option<Timestamp>,
    /// After going back: between which moments the site used the restored database. Its own one has none
    /// of the migrations that ran then.
    pub away_from: Option<Timestamp>,
    pub away_until: Option<Timestamp>,
    /// Set when it is over, and only then.
    pub finished_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub team: BelongsTo<Team>,
    #[belongs_to]
    pub backup: BelongsTo<Option<Backup>>,
    #[belongs_to]
    pub site: BelongsTo<Option<Site>>,
    #[belongs_to]
    pub server: BelongsTo<Option<Server>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreLine {
    pub at: Timestamp,
    pub tone: LineTone,
    pub text: String,
    /// Which part of the work begins here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<RestoreStep>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<RestoreHelp>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestoreHelp {
    Server(Uuid),
    ByHand,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestoreStep {
    Check,
    Read,
    Index,
    Count,
    Switch,
    Remove,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineTone {
    Step,
    Good,
    Bad,
    /// What a program on the server printed, not our words.
    Output,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum RestorePurpose {
    /// A person wants the copy.
    #[default]
    Keep,
    /// The schedule tests whether the newest backup restores.
    WeeklyTest,
    /// A person asked for that test.
    TestNow,
}

impl RestorePurpose {
    pub fn is_test(self) -> bool {
        self != Self::Keep
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum RestoreStatus {
    /// It waits for another job on the server, or it is about to start.
    Queued,
    /// The server makes the new database.
    Restoring,
    /// The restored database is there, and the site uses its own.
    Ready,
    /// The two change their names.
    Switching,
    /// The site uses the restored database, and its own is kept.
    Live,
    /// The two change their names back.
    Returning,
    /// The copy that the site does not use is being removed.
    Removing,
    /// Only the database the site uses is left.
    Removed,
    /// A person can try the restore again without a live database.
    Missing,
    /// Keep these steps distinct so an older panel cannot turn a recovery into a swap.
    RecoveryQueued,
    Recovering,
    Recovered,
    Promoting,
    Promoted,
    Discarding,
    /// For a test: the backup is bad.
    Failed,
    Stopped,
    // How else a test ends.
    /// Every table was there. The copy is gone again.
    Passed,
    /// There was no room for a second database.
    Skipped,
    /// It says nothing about the backup: a server was away, or the test was cut off.
    NotRun,
}

impl RestoreStatus {
    /// A server works for it, or will.
    pub const MOVING: [Self; 9] = [
        Self::RecoveryQueued,
        Self::Recovering,
        Self::Promoting,
        Self::Discarding,
        Self::Queued,
        Self::Restoring,
        Self::Switching,
        Self::Returning,
        Self::Removing,
    ];
    /// For some seconds the site's database can be away.
    pub const SWITCHES: [Self; 3] = [Self::Switching, Self::Returning, Self::Promoting];
    /// Only these states are known to have no further use for the backup file.
    const DONE_READING: [Self; 16] = [
        Self::Missing,
        Self::Recovered,
        Self::Promoting,
        Self::Promoted,
        Self::Discarding,
        Self::Ready,
        Self::Switching,
        Self::Live,
        Self::Returning,
        Self::Removing,
        Self::Removed,
        Self::Failed,
        Self::Stopped,
        Self::Passed,
        Self::Skipped,
        Self::NotRun,
    ];

    /// The same progress and controls as a normal restore, except for the missing database.
    pub fn phase(self) -> Self {
        match self {
            Self::Missing => Self::Failed,
            Self::RecoveryQueued => Self::Queued,
            Self::Recovering => Self::Restoring,
            Self::Recovered => Self::Ready,
            Self::Promoting => Self::Switching,
            Self::Promoted => Self::Live,
            Self::Discarding => Self::Removing,
            other => other,
        }
    }

    pub fn without_previous(self) -> bool {
        self != Self::Missing && self != self.phase()
    }

    pub(crate) fn started(self) -> Self {
        match self {
            Self::Queued => Self::Restoring,
            Self::RecoveryQueued => Self::Recovering,
            other => other,
        }
    }
}

impl BackupRestore {
    const READING: [RestoreStatus; 4] = [
        RestoreStatus::Queued,
        RestoreStatus::Restoring,
        RestoreStatus::RecoveryQueued,
        RestoreStatus::Recovering,
    ];

    pub fn help(&self) -> Option<RestoreHelp> {
        let last = self.log.last()?;
        last.help.filter(|_| self.error.as_ref() == Some(&last.text))
    }

    fn known_purpose() -> Condition {
        Self::purpose.is_in([
            RestorePurpose::Keep,
            RestorePurpose::WeeklyTest,
            RestorePurpose::TestNow,
        ])
    }

    pub(crate) fn known_names() -> Condition {
        Self::status.is_in(Self::READING.into_iter().chain(RestoreStatus::DONE_READING))
            & Self::known_purpose()
            & (Self::stopping.is_null() | Self::stopping.is_in([StopCause::Deploy, StopCause::Person]))
    }

    pub(crate) fn known() -> Builder<Self> {
        Self::query().filter(Self::known_names())
    }

    pub(crate) fn unknown() -> Builder<Self> {
        Self::query().filter(Self::finished_at.is_null() & !Self::known_names())
    }

    pub(crate) fn unknown_on(site: &Site) -> Builder<Self> {
        Self::unknown().filter(Self::site_id.eq(site.id))
    }

    /// Only a test with known names can make way for a person.
    pub(crate) fn working(since: Timestamp, lost: Timestamp, person: bool) -> Builder<Self> {
        let running = Self::job_id.is_not_null() & Self::sent_at.gt(since) & Self::unsure_since.is_null();
        let moving = Self::status.is_in(RestoreStatus::MOVING) | !Self::known_names();
        let working = Self::query().filter(moving & (running | Self::claimed_at.gt(lost)));
        if person {
            return working.filter(Self::purpose.eq(RestorePurpose::Keep) | !Self::known_names());
        }
        working
    }

    /// Until it ends, a restore with a name from a newer panel may still need the file.
    pub(crate) fn reading() -> Builder<Self> {
        Self::query().filter(Self::status.is_in(Self::READING) | (Self::finished_at.is_null() & !Self::known_names()))
    }

    /// What it was before the current job, and is again when that job fails.
    pub fn resting(&self) -> RestoreStatus {
        if self.status.without_previous() {
            RestoreStatus::Recovered
        } else if self.kept_name.is_some() && self.switched_at.is_some() {
            RestoreStatus::Live
        } else {
            RestoreStatus::Ready
        }
    }

    /// The copy beside the site's database.
    pub fn copy(&self) -> &str {
        match (&self.kept_name, self.switched_at) {
            (Some(kept), Some(_)) => kept,
            _ => &self.restored_name,
        }
    }

    /// Nobody heard whether this restore made the database that is removed now, so the server compares the job.
    pub fn compares_job(&self) -> bool {
        self.made_by.is_some() || self.job_unknown()
    }

    /// The same, and Sokmo did not remember the job then.
    pub fn job_unknown(&self) -> bool {
        self.made_by.is_none() && self.ready_at.is_none()
    }

    /// Nobody knows which of the two databases the site uses.
    pub fn unsure_switch(&self) -> bool {
        self.unsure_since.is_some() && RestoreStatus::SWITCHES.contains(&self.status)
    }

    /// The last look at a switch did not say which of the two databases the site uses. It can still be said soon,
    /// and until then the job may work: [`Self::unsure_switch`] is the one after which nothing does.
    pub fn unseen_switch(&self) -> bool {
        self.error.is_some() && RestoreStatus::SWITCHES.contains(&self.status)
    }

    /// Nobody knows how the last job ended, or whether the restored database is whole.
    pub fn unsure(&self) -> bool {
        self.unsure_since.is_some() || (self.status.phase() == RestoreStatus::Ready && self.ready_at.is_none())
    }

    /// The names that the database beside the site's own can have.
    pub fn copies(&self) -> Vec<&str> {
        if self.status == RestoreStatus::Promoted {
            return Vec::new();
        }
        match &self.kept_name {
            Some(kept) if self.unsure_switch() => vec![&self.restored_name, kept],
            _ => vec![self.copy()],
        }
    }

    /// Each of these names with the job that gave it to the database, as far as it is known. Another database can
    /// have the name by now.
    pub fn made(&self) -> Vec<AgreedCopy> {
        let one = |name: &str, job: Option<Uuid>| {
            let (name, job) = (name.to_owned(), job?.to_string());
            Some(AgreedCopy { name, job })
        };
        let list = match (&self.kept_name, self.status) {
            (Some(kept), RestoreStatus::Switching) if self.unsure_switch() => {
                vec![one(&self.restored_name, self.copy_job), one(kept, self.job_id)]
            }
            (Some(kept), _) if self.unsure_switch() => {
                vec![one(kept, self.copy_job), one(&self.restored_name, self.job_id)]
            }
            _ => vec![one(self.copy(), self.copy_job.or(self.made_by))],
        };
        list.into_iter().flatten().collect()
    }

    /// These names for a person, who sends them back to say that they were seen.
    pub fn copies_named(&self) -> String {
        self.copies().join(" or ")
    }
}

pub struct BackupRestorePolicy;

#[policy]
impl BackupRestorePolicy {
    /// It changes which data the site has, so it is for those who may also delete the site.
    pub async fn change(user: &User, restore: &BackupRestore) -> laravel::Result<Access> {
        team_access(user, restore.team_id, TeamRole::can_manage).await
    }

    /// Whoever may start a test may stop it.
    pub async fn stop(user: &User, restore: &BackupRestore) -> laravel::Result<Access> {
        let role = if restore.purpose.is_test() {
            TeamRole::can_deploy
        } else {
            TeamRole::can_manage
        };
        team_access(user, restore.team_id, role).await
    }
}
