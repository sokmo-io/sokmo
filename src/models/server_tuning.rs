use laravel::db::{self, Builder};
use laravel::model::model;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

/// Which way the sites of a run get to their database.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum TuningDirection {
    /// To the socket of PostgreSQL.
    Use,
    /// To the network again.
    Back,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum TuningState {
    Running,
    Done,
    /// A site did not work with its new address, or the server did not answer for too long.
    Stopped,
    #[serde(other)]
    Unknown,
}

/// One press on "Use the plan" or "Go back". It takes one site after the other.
#[model]
pub struct ServerTuning {
    pub id: u64,
    pub server_id: u64,
    pub direction: TuningDirection,
    #[default]
    pub state: TuningState,
    /// Why it ended early, or why it waits. Our own words.
    pub error: Option<String>,
    pub actor: String,
    /// The worker that is at it, and when that last said so.
    pub claim_id: Option<Uuid>,
    pub seen_at: Option<Timestamp>,
    /// Since when it cannot go on.
    pub waits_since: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl ServerTuning {
    /// Even a single site may already have another address. Leave the whole run to the newer panel.
    pub(crate) fn known() -> Builder<Self> {
        let states = TuningState::VARIANTS
            .iter()
            .copied()
            .filter(|state| *state != TuningState::Unknown);
        let sites = TunedState::VARIANTS
            .iter()
            .copied()
            .filter(|state| *state != TunedState::Unknown);
        // By the run, so that a worker never looks through the sites of every run before.
        let unfamiliar = ServerTuningSite::query()
            .filter(ServerTuningSite::tuning_id.eq(Self::id))
            .filter(ServerTuningSite::state.is_not_in(sites));
        Self::query()
            .filter(Self::direction.is_in([TuningDirection::Use, TuningDirection::Back]))
            .filter(Self::state.is_in(states))
            .filter(!db::exists(unfamiliar))
    }

    pub(crate) fn known_open() -> Builder<Self> {
        Self::known().filter(Self::finished_at.is_null())
    }

    pub fn open() -> Builder<Self> {
        Self::query().filter(Self::finished_at.is_null())
    }

    pub async fn latest(server_id: u64) -> laravel::Result<Option<Self>> {
        Self::query()
            .filter(Self::server_id.eq(server_id))
            .order_by(Self::id.desc())
            .first()
            .await
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum TunedState {
    Waiting,
    Checking,
    /// The address from before goes back, until it is there.
    Undoing,
    Done,
    /// It did not work, and the site has its address from before.
    Kept,
    /// Something about the site was not certain any more, so nothing was changed.
    Left,
    /// The run stopped before it.
    Untouched,
    #[serde(other)]
    Unknown,
}

/// A site in a run. Until it is `Done`, its environment in the panel holds the address from before. No
/// address stands here.
#[model]
pub struct ServerTuningSite {
    pub id: u64,
    pub tuning_id: u64,
    pub site_id: Option<u64>,
    pub name: String,
    #[default]
    pub state: TunedState,
    pub reason: Option<String>,
    /// Whether the run keeps deploys and other changes away from the site, through the lock of its environment.
    #[default]
    pub holds_site: bool,
    /// Saved just before the first write. Until then, whatever is on the server is not from this run.
    #[default]
    pub write_tried: bool,
    /// When the server last gave no answer to a command, which can still run there.
    pub unanswered_at: Option<Timestamp>,
    /// The team has to hear how it stands, and did not yet.
    #[default]
    pub to_tell: bool,
    pub told_at: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl ServerTuningSite {
    pub(crate) fn in_known_runs() -> Builder<Self> {
        Self::query().filter(Self::tuning_id.is_in(ServerTuning::known().select_column(ServerTuning::id)))
    }
}
