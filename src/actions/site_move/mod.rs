//! Choosing a server and holding the site while it moves.
//!
//! Call [`load`] with a site the caller can view. A refusal ends the check. Otherwise the owner
//! still has to say whether the site keeps uploads on this server. No saved value rules them out.
//!
//! The saved settings must confirm local PostgreSQL and be in use. Shared accounts, extra PHP
//! extensions and Redis changes keep the site where it is. A restored copy reserves both names
//! while a switch is in doubt.
//!
//! Both servers must be reachable. The destination must support its own settings and the incoming
//! site, with an agent at least as new as the current one. Its site folders and accounts
//! must leave the site's identity free. The port may be taken, because a move chooses a free one.
//!
//! When its server builds the site, the next push is built on the destination. So its agent must be able to
//! build the app, and its memory must be enough by the rules of the build settings. A server that is small for a
//! frontend is refused only when the current one is known to be large enough. The build itself installs
//! Composer and Node.js, and looks at the free disk space and memory of that moment.
//!
//! Each measured disk needs room for two copies of the database plus 2 GiB. The database size
//! must be at most two days old. The newest server reading supplies the least free space and
//! its time, even when too old to promise a fit. Among possible destinations, including those
//! that need PHP installed, the most free memory wins. Ties keep the first server in name order.

mod fit;
mod hold;
mod loader;
mod site;

#[cfg(test)]
mod destination_tests;
#[cfg(test)]
mod loader_tests;
#[cfg(test)]
mod query_tests;
#[cfg(test)]
mod source_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod work_tests;

use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::models::Provider;

pub use hold::{begin, call_off, finish, prepared, reason};
pub(crate) use hold::{check, check_server, check_sites, ensure_idle, server_reason};
pub use loader::load;

#[derive(Debug, Serialize)]
pub struct Answer {
    pub site: Eligibility,
    pub servers: Vec<Destination>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Eligibility {
    Refused { reason: String },
    AskOwner { question: String },
}

#[derive(Debug, Serialize)]
pub struct Destination {
    pub id: Uuid,
    pub name: String,
    pub provider: Provider,
    pub free_memory_bytes: Option<i64>,
    pub free_disk_bytes: Option<i64>,
    pub measured_at: Option<Timestamp>,
    pub state: State,
    pub installs: Vec<String>,
    pub reason: Option<String>,
    pub suggested: bool,
    pub has_installation: bool,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Fits,
    FitsAfterInstall,
    DoesNotFit,
    Unknown,
}

fn disk_needed(bytes: Option<i64>) -> Option<i64> {
    bytes.filter(|size| *size >= 0)?.checked_mul(2)?.checked_add(2 << 30)
}
