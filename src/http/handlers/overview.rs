use std::collections::HashMap;

use laravel::db;
use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::task;
use laravel::time::{Dates, Timestamp};
use serde::Serialize;

use crate::actions::team_members::role_of;
use crate::http::checks::AnswerTimes;
use crate::http::daily;
use crate::http::fleet_map::{FleetMap, ServerCounts, States};
use crate::http::handlers::projects::ProjectFilter;
use crate::http::handlers::sites::{SiteRow, site_rows};
use crate::http::resources::{DiaryEntry, ProjectRef, ServerCard};
use crate::models::{AuditLog, Project, Server, Site, Team, User};

const DIARY_LENGTH: u64 = 5;
/// Up to this many servers show their load, memory and disk.
const MEASURED_SERVERS: usize = 3;
/// How long the page says that a deploy went back.
const WENT_BACK_HOURS: i64 = 24;
/// A deploy ends long before this. It lets the index on the start find the few of the last day.
const LONGEST_DEPLOY_HOURS: i64 = 24;

#[derive(Serialize)]
struct Summary {
    sites: States,
    servers: ServerCounts,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_check_seconds: Option<i64>,
}

/// A deploy that failed, so that its site serves the release before it.
#[derive(db::FromRow, Serialize)]
struct WentBack {
    deployment_id: Uuid,
    site: String,
    at: Timestamp,
}

#[laravel::auth::page(home)]
pub async fn show(
    Authenticated(user): Authenticated<User>,
    Query(filter): Query<ProjectFilter>,
    request: Request,
) -> laravel::Result<Page> {
    let team = Team::current(&user).await?;
    let may_manage = role_of(&user, team.id).await?.can_manage();
    let project = Project::chosen(team.id, filter.project).await?;
    let project_id = project.as_ref().map(|project| project.id);
    let (team_id, now) = (team.id, daily::local_now(&request));

    let (fleet, entries, deploys_per_day) = task::try_join!(
        Box::pin(FleetMap::of(team_id, project_id)),
        AuditLog::query()
            .filter(AuditLog::team_id.eq(team_id))
            .order_by(AuditLog::created_at.desc())
            .order_by(AuditLog::id.desc())
            .limit(DIARY_LENGTH)
            .get(),
        daily::deploys_per_day(team_id, project_id, None, &now),
    )?;
    let measured = (1..=MEASURED_SERVERS).contains(&fleet.servers.total);
    let (diary, sites, servers, went_back) = task::try_join!(
        DiaryEntry::for_team(team_id, entries, may_manage),
        Box::pin(listed(team_id, &fleet.listed)),
        async {
            if measured {
                Box::pin(ServerCard::load(team_id, Server::serving_project(team_id, project_id))).await
            } else {
                Ok(Vec::new())
            }
        },
        async {
            if fleet.states.down == 0 {
                went_back(team_id, project_id).await
            } else {
                Ok(None)
            }
        },
    )?;
    let summary = Summary {
        sites: fleet.states,
        servers: fleet.servers,
        last_check_seconds: fleet
            .last_check
            .map(|checked_at| checked_at.diff_in_seconds(&laravel::now().timestamp())),
    };

    head::merge(Head::new().title("Overview"));

    Ok(inertia::render(
        "Overview",
        props! {
            project => project.as_ref().map(ProjectRef::from),
            summary, went_back, sites, servers, diary, deploys_per_day,
            troubles => fleet.troubles,
            troubles_total => fleet.troubles_total,
            map => fleet.map,
            // A few servers have their levels beside their names.
            usage => if measured { Vec::new() } else { fleet.usage },
            answer_times => inertia::lazy(async move || AnswerTimes::of(team_id, project_id, None).await),
        },
    ))
}

/// The rows of these sites, in this order.
async fn listed(team_id: u64, ids: &[u64]) -> laravel::Result<Vec<SiteRow>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut sites = Site::query()
        .filter(Site::team_id.eq(team_id) & Site::id.is_in(ids.to_vec()))
        .get()
        .await?;
    sites.sort_by_key(|site| ids.iter().position(|id| *id == site.id));
    let servers: HashMap<u64, Server> = Server::query()
        .filter(Server::id.is_in(sites.iter().map(|site| site.server_id).collect::<Vec<_>>()))
        .get()
        .await?
        .into_iter()
        .map(|server| (server.id, server))
        .collect();
    site_rows(sites, &servers).await
}

/// The newest one whose site had no deploy since.
async fn went_back(team_id: u64, project_id: Option<u64>) -> laravel::Result<Option<WentBack>> {
    let since = laravel::now().minus(WENT_BACK_HOURS.hours()).timestamp();
    let created_since = laravel::now()
        .minus((WENT_BACK_HOURS + LONGEST_DEPLOY_HOURS).hours())
        .timestamp();
    let (team_id, project) = (i64::try_from(team_id)?, project_id.map(i64::try_from).transpose()?);
    db::query!(
        "SELECT d.public_id AS deployment_id, s.name AS site, d.finished_at AS at
         FROM deployments d JOIN sites s ON s.id = d.site_id
         WHERE d.team_id = {team_id} AND d.created_at >= {created_since}
            AND d.status = 'rolled_back' AND d.finished_at >= {since}
            AND ({project}::bigint IS NULL OR s.project_id = {project})
            AND NOT EXISTS (SELECT 1 FROM deployments later WHERE later.site_id = s.id AND later.id > d.id)
         ORDER BY d.finished_at DESC LIMIT 1"
    )
    .select_one_as()
    .await
}
