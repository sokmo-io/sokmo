use std::net::IpAddr;

use laravel::auth::{Access, policy};
use laravel::db::{self, Json};
use laravel::model::model;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use sokmo_engine::database::DatabaseKind;

use crate::models::{TeamRole, User, team_access};

/// An app server and a database server that belong together, and whether the one reaches the other. Both
/// keep their own steps and retries, as droplets or as servers that somebody had already.
#[model(route_key = "public_id")]
pub struct ServerPair {
    pub id: u64,
    #[default]
    pub public_id: Uuid,
    pub team_id: u64,
    pub user_id: Option<u64>,
    /// The form this came from: pressing twice finds the first pair.
    pub attempt: Uuid,
    pub app_server_id: u64,
    pub database_server_id: u64,
    /// The key of a [`DatabaseKind`]. Read it with [`ServerPair::program`].
    pub database_kind: String,
    pub database_version: String,
    #[default]
    pub state: PairState,
    pub problem: Option<PairProblem>,
    /// The reason in the words of the part that failed.
    pub detail: Option<String>,
    pub network: Option<PairNetwork>,
    /// Saved before the firewall opens, and cleared once the server says that it is closed.
    pub opening: Option<Json<Opening>>,
    pub tested_at: Option<Timestamp>,
    /// Someone works on the connection until then.
    pub claimed_until: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum PairState {
    /// The servers or the database program are not ready yet.
    #[default]
    Making,
    Testing,
    Connected,
    Failed,
    #[serde(other)]
    Unknown,
}

impl PairState {
    pub const OPEN: [Self; 2] = [Self::Making, Self::Testing];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum PairNetwork {
    Private,
    /// Over the internet, where every connection is encrypted.
    Encrypted,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum PairProblem {
    /// The database program could not be installed.
    Database,
    /// The agent of the database server does not know the question yet.
    Agent,
    /// The agent of the app server does not know the database program yet, or did not say its version.
    AppAgent,
    /// One of the two servers did not let Sokmo in.
    Server,
    /// The database server did not open its firewall.
    Firewall,
    /// It is open, and the app server still does not get through.
    Unreachable,
    /// Whoever started this may not do it any more.
    Panel,
    #[serde(other)]
    Unknown,
}

/// Who may come through the firewall of the database server, and to which of its addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Opening {
    pub source: IpAddr,
    pub address: IpAddr,
    pub public: bool,
}

impl ServerPair {
    pub fn known(&self) -> bool {
        self.state != PairState::Unknown
            && self.network != Some(PairNetwork::Unknown)
            && self.problem != Some(PairProblem::Unknown)
    }

    pub(crate) fn known_names() -> db::Condition {
        let states = PairState::VARIANTS
            .iter()
            .copied()
            .filter(|state| *state != PairState::Unknown);
        let networks = PairNetwork::VARIANTS
            .iter()
            .copied()
            .filter(|network| *network != PairNetwork::Unknown);
        let problems = PairProblem::VARIANTS
            .iter()
            .copied()
            .filter(|problem| *problem != PairProblem::Unknown);
        Self::state.is_in(states)
            & (Self::network.is_null() | Self::network.is_in(networks))
            & (Self::problem.is_null() | Self::problem.is_in(problems))
    }

    pub(crate) fn needs_test(&self) -> bool {
        self.known() && PairState::OPEN.contains(&self.state)
    }

    /// The pair that a server is part of.
    pub async fn of(server_id: u64) -> laravel::Result<Option<Self>> {
        Self::first_where(Self::app_server_id.eq(server_id) | Self::database_server_id.eq(server_id)).await
    }

    /// The other server of the two.
    pub fn partner_of(&self, server_id: u64) -> u64 {
        if server_id == self.app_server_id {
            self.database_server_id
        } else {
            self.app_server_id
        }
    }

    pub fn program(&self) -> DatabaseKind {
        DatabaseKind::from_key(&self.database_kind).unwrap_or_default()
    }

    /// Somebody talks to its servers now.
    pub fn at_work(&self) -> bool {
        self.claimed_until
            .is_some_and(|until| until > laravel::now().timestamp())
    }
}

pub struct ServerPairPolicy;

#[policy]
impl ServerPairPolicy {
    /// Both servers are of the same team, so one answers for both.
    pub async fn connect(user: &User, pair: &ServerPair) -> laravel::Result<Access> {
        team_access(user, pair.team_id, TeamRole::can_manage).await
    }
}
