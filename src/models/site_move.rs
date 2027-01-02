use std::collections::HashMap;

use laravel::db::{self, Builder};
use laravel::model::model;
use laravel::prelude::*;
use laravel::str::Uuid;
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

impl MoveState {
    fn installation_servers(self, from: Option<u64>, to: Option<u64>) -> [Option<u64>; 2] {
        match self {
            Self::Done => [from, None],
            Self::Open | Self::CalledOff => [to, None],
            Self::Unknown => [from, to],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, db::Json)]
pub struct Installation {
    pub owner: Uuid,
    pub user: String,
    pub slug: String,
    pub database: String,
    pub php: Option<String>,
    pub port: i32,
    pub hostnames: Vec<String>,
    /// The site ran from it. Otherwise only some of it may be there.
    pub complete: bool,
}

impl Installation {
    pub(crate) fn of(site: &super::Site) -> Self {
        Self {
            port: site.port,
            hostnames: site.hostnames(),
            complete: true,
            owner: site.public_id,
            user: site.unix_user(),
            slug: site.slug.clone(),
            database: site.database_name(),
            php: site.php_version.clone(),
        }
    }

    /// The PHP version that the server has for sure.
    pub(crate) fn installed_php(&self) -> Option<String> {
        self.php.clone().filter(|_| self.complete)
    }

    pub(crate) fn names(&self) -> [String; 2] {
        [self.user.clone(), self.database.clone()]
    }
}

/// What a move left, read beside something else in one question.
#[derive(Serialize, Deserialize, db::Json)]
pub struct SiteMoveLeft {
    state: MoveState,
    from: Option<u64>,
    to: Option<u64>,
    installation: Installation,
}

impl SiteMoveLeft {
    pub(crate) fn installed_php(&self, server_id: u64) -> Option<String> {
        let servers = self.state.installation_servers(self.from, self.to);
        self.installation
            .installed_php()
            .filter(|_| servers.contains(&Some(server_id)))
    }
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
    pub installation: Option<Installation>,
    pub removed_at: Option<Timestamp>,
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

    /// An ended move that left the installation on this server.
    pub(crate) fn left_behind_on(server_id: u64) -> db::Condition {
        (Self::state.eq(MoveState::Done) & Self::from_server_id.eq(server_id))
            | (Self::state.eq(MoveState::CalledOff) & Self::to_server_id.eq(server_id))
    }

    pub(crate) async fn installations(ids: &[u64]) -> laravel::Result<HashMap<u64, Vec<Installation>>> {
        let rows = Self::query()
            .filter(Self::involving(ids) & Self::installation.is_not_null() & Self::removed_at.is_null())
            .get()
            .await?;
        let mut by_server = HashMap::new();
        for row in rows {
            let Some(copy) = row.installation else { continue };
            let servers = row.state.installation_servers(row.from_server_id, row.to_server_id);
            for id in servers.into_iter().flatten().filter(|id| ids.contains(id)) {
                by_server.entry(id).or_insert_with(Vec::new).push(copy.clone());
            }
        }
        Ok(by_server)
    }

    pub(crate) async fn left_on(server_id: u64) -> laravel::Result<Vec<Installation>> {
        Ok(Self::installations(&[server_id])
            .await?
            .remove(&server_id)
            .unwrap_or_default())
    }

    /// What sites other than this one left on the server. The agent refuses their ports and domains there.
    pub(crate) async fn left_by_others(server_id: u64, site_id: Option<u64>) -> laravel::Result<Vec<Installation>> {
        let owner = match site_id {
            Some(id) => {
                super::Site::query()
                    .filter(super::Site::id.eq(id))
                    .value(super::Site::public_id)
                    .await?
            }
            None => None,
        };
        let mut left = Self::left_on(server_id).await?;
        left.retain(|copy| Some(copy.owner) != owner);
        Ok(left)
    }

    pub(crate) fn sites() -> Builder {
        Self::open().select_column(Self::site_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_move_state_protects_the_installation_on_either_server() {
        let from = Some(1);
        let to = Some(2);
        let newer: MoveState = serde_json::from_str(r#""cleaning""#).unwrap();
        assert_eq!(newer.installation_servers(from, to), [from, to]);
        assert_eq!(MoveState::Done.installation_servers(from, to), [from, None]);
        assert_eq!(MoveState::CalledOff.installation_servers(from, to), [to, None]);
        assert_eq!(MoveState::Done.installation_servers(None, to), [None, None]);
    }
}
