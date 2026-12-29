use laravel::Enum;
use laravel::model::{BelongsTo, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::Site;

/// A login of a person or a tool for the database of a site. The server knows its password, and the
/// panel does not.
#[model(route_key = "public_id")]
pub struct SiteDatabaseLogin {
    pub id: u64,
    /// The ID in URLs: a version 7 UUID the database assigns.
    #[default]
    pub public_id: Uuid,
    pub site_id: u64,
    /// Who or what it is for.
    pub label: String,
    /// Its PostgreSQL role.
    pub username: String,
    pub access: LoginAccess,
    /// The server said that it made the login. Until then nobody knows if it is there.
    pub ready_at: Option<Timestamp>,
    /// What setup or a manual check found after the database server’s answer was lost.
    pub problem: Option<LoginProblem>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub site: BelongsTo<Site>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum LoginProblem {
    Unconfirmed,
    Gone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum LoginAccess {
    Read,
    Write,
}

impl LoginAccess {
    pub fn engine(self) -> sokmo_engine::database::LoginAccess {
        match self {
            Self::Read => sokmo_engine::database::LoginAccess::Read,
            Self::Write => sokmo_engine::database::LoginAccess::Write,
        }
    }
}
