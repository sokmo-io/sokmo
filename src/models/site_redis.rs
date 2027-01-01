use laravel::crypt::Encrypted;
use laravel::db::{Builder, Condition, Json};
use laravel::model::{BelongsTo, model};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::{MetricAlert, Site};

/// The Redis of a site, as the server last confirmed it, or one that may be there.
#[model(table = "site_redis")]
pub struct SiteRedis {
    pub id: u64,
    pub site_id: u64,
    /// What it may hold, in MiB.
    pub limit_mb: i32,
    /// The last change did not end well, and the server did not say yet what it has.
    #[default]
    pub unsure: bool,
    pub version: Option<String>,
    /// Whether the team was told that it is nearly full.
    #[serde(skip)]
    pub memory_alert: Option<MetricAlert>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl SiteRedis {
    pub async fn of(site_id: u64) -> laravel::Result<Option<Self>> {
        Self::query().filter(Self::site_id.eq(site_id)).first().await
    }

    /// Its version comes with the first answer. Without one the server was cut off before Redis ran, and the same
    /// request again ends that work.
    pub fn ever_ran(&self) -> bool {
        self.version.is_some()
    }
}

/// What a site keeps in Redis. The rest is where it would be without one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedisPlaces {
    pub cache: bool,
    pub queue: bool,
    pub sessions: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum RedisChangeKind {
    Add,
    Limit,
    /// The cache, the queue or the sessions move.
    Move,
    Remove,
    #[serde(other)]
    Unknown,
}

/// Where a change is. The step is saved before its work begins, so another worker can do it again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum RedisStep {
    /// Somebody chose it with a new site, which is set up first.
    Setup,
    /// A job on the server installs Redis, changes its limit, or removes it.
    Server,
    /// The site gets its new settings, and starts again with them.
    Environment,
    /// It did not work with them, so the old ones go back.
    Undo,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum RedisChangeState {
    Queued,
    Running,
    Done,
    Failed,
    #[serde(other)]
    Unknown,
}

/// Why something that was there gets another value, or why Sokmo sets a key that nobody asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// The address from Laravel's own example file. Nothing of this site is there.
    ExampleAddress,
    /// The login of that address. The socket has none, and the app would send it all the same.
    ExampleLogin,
    /// So that a new `APP_NAME` never hides what is in Redis.
    FixedPrefix,
    /// The time for a long job goes with the queue.
    LongJobs,
    /// The name of the queue goes along, so the workers find the jobs.
    SameQueue,
    /// A person chose this value, so somebody has to agree first.
    YourValue,
}

/// What a person has to know although a change worked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum RedisNote {
    /// Jobs came in while the queue moved, and they are in the old place.
    JobsLeft,
    /// Nobody could look for such jobs after the move.
    NotCounted,
    /// Nobody could be sure that the queue of a new site is empty, so it did not move.
    QueueStays,
    /// Somebody pasted another value before the setup of the site was over.
    KeptYours,
}

/// One line that a change wrote, with what stood there before.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wrote {
    pub key: String,
    pub was: Option<String>,
    /// A secret stood there, so `was` is empty.
    pub hidden: bool,
    /// `None` when the line was taken out.
    pub value: Option<String>,
    /// A secret stands there now, so `value` is empty.
    pub value_hidden: bool,
    pub why: Option<Why>,
}

/// One change of the Redis of a site.
#[model]
pub struct SiteRedisChange {
    pub id: u64,
    pub site_id: u64,
    /// Who asked for it.
    pub actor: String,
    pub kind: RedisChangeKind,
    pub limit_mb: Option<i32>,
    pub places: Json<RedisPlaces>,
    /// The settings that a person wrote, and that this change replaces because somebody said so.
    pub replaces: Json<Vec<String>>,
    pub step: RedisStep,
    #[default]
    pub state: RedisChangeState,
    /// The job on the server. Saved before it is sent, so a lost connection never loses it.
    pub job_id: Option<Uuid>,
    pub sent_at: Option<Timestamp>,
    /// The write of the environment that belongs to `step`. Saved together with the new environment.
    pub environment_id: Option<Uuid>,
    /// What it wrote, as the page shows it. A secret is only named.
    #[default]
    pub wrote: Json<Vec<Wrote>>,
    /// The environment before the change, with the keys that it is about. Nothing when the change is over.
    #[serde(skip)]
    pub before: Option<Encrypted<String>>,
    /// Whether the site answered before its environment changed.
    #[default]
    pub was_up: bool,
    /// Why it failed, or why the panel waits.
    pub error: Option<String>,
    /// What a person has to know although it worked.
    pub note: Option<String>,
    pub note_about: Option<RedisNote>,
    pub finished_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub site: BelongsTo<Site>,
}

impl SiteRedisChange {
    pub fn open() -> Builder<Self> {
        Self::query().filter(Self::finished_at.is_null())
    }

    fn known_names() -> Condition {
        let kinds = RedisChangeKind::VARIANTS
            .iter()
            .copied()
            .filter(|kind| *kind != RedisChangeKind::Unknown);
        let steps = RedisStep::VARIANTS
            .iter()
            .copied()
            .filter(|step| *step != RedisStep::Unknown);
        let states = RedisChangeState::VARIANTS
            .iter()
            .copied()
            .filter(|state| *state != RedisChangeState::Unknown);
        Self::kind.is_in(kinds) & Self::step.is_in(steps) & Self::state.is_in(states)
    }

    pub(crate) fn known() -> Builder<Self> {
        Self::query().filter(Self::known_names())
    }

    pub(crate) fn known_open() -> Builder<Self> {
        Self::open().filter(Self::known_names())
    }

    /// Only a sent job can keep other sites waiting for a change that this panel cannot finish.
    fn holds_server() -> Condition {
        let since = laravel::now().minus(2.hours()).timestamp();
        Self::known_names() | (Self::sent_at.is_not_null() & Self::sent_at.gt(since))
    }

    pub(crate) fn holding_server() -> Builder<Self> {
        Self::open().filter(Self::step.ne(RedisStep::Setup) & Self::holds_server())
    }

    /// Work queued behind one of these changes waits for its site and gives up its turn on the server.
    pub(crate) fn deferred_sites() -> laravel::db::Builder {
        Self::open()
            .filter(Self::step.ne(RedisStep::Setup) & !Self::holds_server())
            .select_column(Self::site_id)
    }

    pub async fn latest(site_id: u64) -> laravel::Result<Option<Self>> {
        Self::query()
            .filter(Self::site_id.eq(site_id))
            .order_by(Self::id.desc())
            .first()
            .await
    }
}
