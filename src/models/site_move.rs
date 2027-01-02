use laravel::db::{self, Builder};
use laravel::model::model;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum MoveState {
    Open,
    Done,
    CalledOff,
    #[serde(other)]
    Unknown,
}

#[model]
pub struct SiteMove {
    pub id: u64,
    pub team_id: u64,
    pub site_id: u64,
    pub from_server_id: Option<u64>,
    pub to_server_id: Option<u64>,
    pub user_id: Option<u64>,
    pub state: MoveState,
    pub started_at: Timestamp,
    pub finished_at: Option<Timestamp>,
    pub reason: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl SiteMove {
    pub(crate) fn open() -> Builder<Self> {
        // Keep the predicate of the partial index even in a prepared plan.
        Self::query().filter(db::raw!("site_moves.state NOT IN ('done', 'called_off')"))
    }

    pub(crate) fn involving(ids: &[u64]) -> db::Condition {
        Self::from_server_id.is_in(ids) | Self::to_server_id.is_in(ids)
    }

    pub(crate) fn sites() -> Builder {
        Self::open().select_column(Self::site_id)
    }
}
