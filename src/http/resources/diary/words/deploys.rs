//! Deploys, rollbacks and how a site is built.

use super::Told;
use crate::models::OUT_OF_REACH;
use sokmo_engine::deploy::keys::HEALTH_CHECK;

pub(super) fn words(told: &Told) -> Option<String> {
    let target = told.target;
    let sha = told.sha();
    let over_mcp = told.over_mcp;
    Some(match (told.action, told.result) {
        ("deploy", "waiting") => format!("is waiting to deploy {sha} to {target}."),
        ("deploy", "queued") => format!("started a deploy of {sha} to {target}{over_mcp}."),
        ("deploy", "succeeded") => format!("deployed {sha} to {target}."),
        ("deploy", "rolled_back") if told.is("step", HEALTH_CHECK) => {
            format!("saw {sha} fail its health check on {target} and rolled it back.")
        }
        ("deploy", "rolled_back") => format!("couldn't start {sha} on {target} and rolled it back."),
        ("deploy" | "rollback", "failed") if told.is("cause", OUT_OF_REACH) => {
            format!("put {sha} live on {target}, but visitors do not reach it. It stays live.")
        }
        ("deploy", _) => format!("couldn't deploy {sha} to {target}."),
        ("rollback", "queued") => format!("asked to roll {target} back to {sha}{over_mcp}."),
        ("rollback", "succeeded") => format!("rolled {target} back to {sha}."),
        ("rollback", "failed") if told.is("step", HEALTH_CHECK) => {
            format!("rolled {target} back to {sha}, but it did not pass its health check.")
        }
        ("rollback", _) => format!("couldn't roll {target} back to {sha}."),
        ("site.build" | "server.composer", _) => how_it_is_built(told),
        _ => return None,
    })
}

/// What somebody changed about the builds of a site or a server.
fn how_it_is_built(told: &Told) -> String {
    let target = told.target;
    let to = told.text("to");
    if told.action == "server.composer" {
        return match to {
            Some(version) => format!("asked for Composer {version} on {target}."),
            None => format!("asked for the newest Composer on {target}."),
        };
    }
    let changed = told.list("changed");
    let also = match changed.as_slice() {
        [] => String::new(),
        changed => format!(", and changed {}", changed.join(", ")),
    };
    match to {
        Some("server") => format!("chose to build {target} on its server{also}."),
        Some(_) => format!("chose to build {target} with GitHub Actions{also}."),
        None => format!("changed how {target} is built: {}.", changed.join(", ")),
    }
}
