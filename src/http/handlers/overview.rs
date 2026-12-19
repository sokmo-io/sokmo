use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::time::{Dates, Timestamp};
use serde::Serialize;

use crate::http::daily;
use crate::http::resources::{DiaryEntry, ServerCard};
use crate::models::{AuditLog, Deployment, DeploymentStatus, HealthCheck, Server, Site, Team, User};
use crate::support::status::FleetCounts;

const DIARY_LENGTH: u64 = 15;

#[derive(Serialize)]
struct Summary {
    sites_up: u64,
    sites_total: u64,
    servers_total: u64,
    servers_provisioning: u64,
    deploys_today: u64,
    rollbacks_today: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_check_seconds: Option<i64>,
}

#[laravel::auth::page(home)]
pub async fn show(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    let team = Team::current(&user).await?;

    let servers = ServerCard::for_team(team.id).await?;
    let counts = FleetCounts::for_team(team.id).await?;
    let summary = summary(team.id, &counts).await?;
    let entries = AuditLog::query()
        .filter(AuditLog::team_id.eq(team.id))
        .order_by(AuditLog::created_at.desc())
        .order_by(AuditLog::id.desc())
        .limit(DIARY_LENGTH)
        .get()
        .await?;
    let diary = DiaryEntry::for_team(team.id, entries).await?;
    let deploys_per_day = daily::deploys_per_day(team.id).await?;

    head::merge(Head::new().title("Overview"));

    Ok(inertia::render(
        "Overview",
        props! { summary, counts, servers, diary, deploys_per_day },
    ))
}

/// `sites_up` and `servers_provisioning` come from the same counts as the `fleet` shared prop, so
/// the headline and the sidebar agree.
async fn summary(team_id: u64, counts: &FleetCounts) -> laravel::Result<Summary> {
    let sites = Site::query().filter(Site::team_id.eq(team_id));
    let servers = Server::query().filter(Server::team_id.eq(team_id));
    let today = laravel::now().start_of_day()?.timestamp();
    let deployed_today = Deployment::query().filter(Deployment::team_id.eq(team_id) & Deployment::created_at.ge(today));

    let last_check: Option<Timestamp> = HealthCheck::query()
        .filter(HealthCheck::site_id.is_in(sites.clone().select_column(Site::id)))
        .max(HealthCheck::checked_at)
        .await?;

    Ok(Summary {
        sites_up: counts.sites_up,
        sites_total: sites.count().await?,
        servers_total: servers.count().await?,
        servers_provisioning: counts.servers_provisioning,
        deploys_today: deployed_today.clone().count().await?,
        rollbacks_today: deployed_today
            .filter(Deployment::status.eq(DeploymentStatus::RolledBack))
            .count()
            .await?,
        last_check_seconds: last_check.map(|checked_at| checked_at.diff_in_seconds(&laravel::now().timestamp())),
    })
}
