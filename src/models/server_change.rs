use laravel::db::Json;
use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use sokmo_engine::updates::changes::ProgramChange;

use crate::models::Server;

/// Packages that a server installed, or its restart, and how its sites took it. See
/// [`crate::actions::server_changes`].
#[model]
pub struct ServerChange {
    pub id: u64,
    pub server_id: u64,
    /// The agent's number for it.
    pub record: u64,
    /// When the first package was unpacked, or when the server started. By the panel's clock.
    pub happened_at: Timestamp,
    pub checked_at: Timestamp,
    pub checked_by_server: u64,
    pub restarted: bool,
    /// The daily updates of the server did it, not a person.
    pub automatic: bool,
    /// With what sites need most first.
    pub programs: Json<Vec<ProgramChange>>,
    pub more_programs: i32,
    /// How many sites answered before it.
    pub sites: i32,
    pub stopped: Json<Vec<StoppedSite>>,
    pub more_stopped: i32,
    #[default]
    pub unchecked: i32,
    pub services: Json<Vec<LostService>>,
    /// The units of `services` that a message has named. More can join the record after a message. `None` in a
    /// row that only a panel from before this column wrote: then `told_at` counts for all of them.
    pub told_services: Option<Json<Vec<String>>>,
    /// The sites that the panel's own checks found down next to it. The agent asks a site behind the
    /// web server, so it can miss them.
    pub told_sites: Json<Vec<StoppedSite>>,
    /// When the team last got a message about it.
    pub told_at: Option<Timestamp>,
    /// When it got its line in the Diary.
    pub logged_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub server: BelongsTo<Server>,
}

/// A site that answered before and not after. The name stays when the site goes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoppedSite {
    pub id: u64,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LostService {
    pub unit: String,
    /// The site it belongs to.
    pub site: Option<StoppedSite>,
}
