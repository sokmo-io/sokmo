//! "I am on it": somebody looks into an outage, so Sokmo does not tell a second channel.

use laravel::db;
use laravel::inertia;
use laravel::prelude::*;
use serde_json::json;

use crate::models::{AuditLog, User};
use crate::notifications::{Outage, OutagePolicy};

pub async fn store(Authenticated(user): Authenticated<User>, mut outage: Outage) -> laravel::Result<Redirect> {
    user.authorize(OutagePolicy::react, &outage).await?;
    outage.load((Outage::site, Outage::server)).await?;

    let taken = db::transaction(async |_| {
        let taken = outage.react(&user).await?;
        if taken {
            record(&user, &outage, "outage.react").await?;
        }
        Ok(taken)
    })
    .await?;
    if taken {
        inertia::flash("success", "You are on it. Sokmo tells nobody else about this outage.")?;
    } else {
        inertia::flash("error", "Somebody is on it already, or it is over.")?;
    }
    Ok(Redirect::back())
}

pub async fn destroy(Authenticated(user): Authenticated<User>, mut outage: Outage) -> laravel::Result<Redirect> {
    user.authorize(OutagePolicy::react, &outage).await?;
    outage.load((Outage::site, Outage::server)).await?;

    let withdrawn = db::transaction(async |_| {
        let withdrawn = outage.withdraw().await?;
        if withdrawn {
            record(&user, &outage, "outage.withdraw").await?;
        }
        Ok(withdrawn)
    })
    .await?;
    if withdrawn {
        inertia::flash("success", "Nobody is on it now. Sokmo may tell the next channel.")?;
    } else {
        inertia::flash("error", "Nobody was on it, or it is over.")?;
    }
    Ok(Redirect::back())
}

async fn record(user: &User, outage: &Outage, action: &str) -> laravel::Result<()> {
    let target = match (outage.site_id, outage.server_id, &outage.database_kind) {
        (Some(id), _, _) => format!("site:{id}"),
        (None, Some(id), Some(kind)) => format!("server:{id}:{kind}"),
        (None, Some(id), None) => format!("server:{id}"),
        (None, None, _) => return Ok(()),
    };
    AuditLog::user(
        user,
        action,
        &outage.name(),
        "succeeded",
        Some(json!({ "target": target })),
    )
    .await?;
    Ok(())
}
