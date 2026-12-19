use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::time::{Dates, Timestamp};
use serde::Serialize;

use crate::http::resources::{DiaryEntry, ServerCard};
use crate::models::{
    AuditLog, Deployment, DeploymentStatus, HealthCheck, Server, ServerStatus, Site, SiteStatus, Team, User,
};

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
    let summary = summary(team.id).await?;
    let diary: Vec<DiaryEntry> = AuditLog::query()
        .filter(AuditLog::team_id.eq(team.id))
        .order_by(AuditLog::created_at.desc())
        .order_by(AuditLog::id.desc())
        .limit(DIARY_LENGTH)
        .get()
        .await?
        .into_iter()
        .map(DiaryEntry::from)
        .collect();

    head::merge(Head::new().title("Overview"));

    Ok(inertia::render("Overview", props! { summary, servers, diary }))
}

async fn summary(team_id: u64) -> laravel::Result<Summary> {
    let sites = Site::query().filter(Site::team_id.eq(team_id));
    let servers = Server::query().filter(Server::team_id.eq(team_id));
    let today = laravel::now().start_of_day()?.timestamp();
    let deployed_today = Deployment::query().filter(Deployment::team_id.eq(team_id) & Deployment::created_at.ge(today));

    let last_check: Option<Timestamp> = HealthCheck::query()
        .filter(HealthCheck::site_id.is_in(sites.clone().select_column(Site::id)))
        .max(HealthCheck::checked_at)
        .await?;

    Ok(Summary {
        sites_up: sites.clone().filter(Site::status.eq(SiteStatus::Up)).count().await?,
        sites_total: sites.count().await?,
        servers_total: servers.clone().count().await?,
        servers_provisioning: servers
            .filter(Server::status.eq(ServerStatus::Provisioning))
            .count()
            .await?,
        deploys_today: deployed_today.clone().count().await?,
        rollbacks_today: deployed_today
            .filter(Deployment::status.eq(DeploymentStatus::RolledBack))
            .count()
            .await?,
        last_check_seconds: last_check.map(|checked_at| checked_at.diff_in_seconds(&laravel::now().timestamp())),
    })
}
