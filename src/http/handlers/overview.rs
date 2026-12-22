use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::task;
use laravel::time::{Dates, Timestamp, ZonedDateTime};
use serde::Serialize;

use crate::http::changes::Changes;
use crate::http::resources::{DiaryEntry, ServerCard, SiteCard};
use crate::http::{checks, daily};
use crate::models::{AuditLog, Deployment, DeploymentStatus, HealthCheck, Site, Team, User};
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
pub async fn show(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Page> {
    let team = Team::current(&user).await?;
    let changes = Changes::asked_by(&request);

    let now = daily::local_now(&request);
    let (servers, sites, site_ids, counts, entries, deploys_per_day) = task::try_join!(
        Box::pin(ServerCard::for_team(team.id, user.current_project_id)),
        Box::pin(SiteCard::list(changes.of(user.visible_sites()))),
        user.visible_sites().pluck(Site::id),
        FleetCounts::for_user(&user),
        AuditLog::query()
            .filter(AuditLog::team_id.eq(team.id))
            .order_by(AuditLog::created_at.desc())
            .order_by(AuditLog::id.desc())
            .limit(DIARY_LENGTH)
            .get(),
        daily::deploys_per_day(team.id, user.current_project_id, &now),
    )?;
    let (summary, diary) = task::try_join!(
        Box::pin(summary(&user, &counts, &now)),
        DiaryEntry::for_team(team.id, entries)
    )?;

    let project_overall = if user.current_project_id.is_some() {
        Some(counts.overall_for(user.visible_deployments()).await?)
    } else {
        None
    };
    let sites_total = if changes.is_partial() {
        site_ids.len()
    } else {
        sites.len()
    };
    head::merge(Head::new().title("Overview"));

    Ok(inertia::render(
        "Overview",
        props! {
            summary, counts, project_overall, servers, diary, deploys_per_day,
            sites => changes.prop(sites),
            sites_total,
            read_at => changes.read_at,
            check_rounds => inertia::lazy(async move || checks::rounds(&site_ids).await),
        },
    ))
}

async fn summary(user: &User, counts: &FleetCounts, now: &ZonedDateTime) -> laravel::Result<Summary> {
    let sites = user.visible_sites();
    let servers = user.visible_servers();
    let today = now.start_of_day()?.timestamp();
    let tomorrow = now
        .date()
        .tomorrow()?
        .to_zoned_datetime(now.time_zone().clone())?
        .timestamp();
    let deployed_today = user
        .visible_deployments()
        .filter(Deployment::created_at.ge(today) & Deployment::created_at.lt(tomorrow));

    let (last_check, sites_total, servers_total, deploys_today, rollbacks_today) = task::try_join!(
        HealthCheck::query()
            .filter(HealthCheck::site_id.is_in(sites.clone().select_column(Site::id)))
            .max::<Timestamp>(HealthCheck::checked_at),
        sites.count(),
        servers.count(),
        deployed_today.clone().count(),
        deployed_today
            .filter(Deployment::status.eq(DeploymentStatus::RolledBack))
            .count(),
    )?;

    Ok(Summary {
        sites_up: counts.sites_up,
        sites_total,
        servers_total,
        servers_provisioning: counts.servers_provisioning,
        deploys_today,
        rollbacks_today,
        last_check_seconds: last_check.map(|checked_at| checked_at.diff_in_seconds(&laravel::now().timestamp())),
    })
}
