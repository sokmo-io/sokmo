use std::collections::HashMap;

use laravel::prelude::*;
use laravel::str::Uuid;
use serde::Serialize;

use crate::actions::health::Unchecked;
use crate::http::resources::release_sha;
use crate::http::server_contents::ServerLists;
use crate::http::server_marks::ServerMarks;
use crate::models::{
    Deployment, DeploymentStatus, Project, Provider, Runtime, Server, ServerRole, ServerStatus, Site, SiteStatus, Team,
    User,
};

/// Every site and server of the team, by name, for the search (Cmd+K) and the fields that pick a
/// site. The browser asks for it when one of them opens.
#[derive(Serialize)]
pub struct SearchIndex {
    /// The team it belongs to: another tab may have switched teams.
    team: Uuid,
    sites: Vec<FoundSite>,
    servers: Vec<FoundServer>,
}

#[derive(Serialize)]
struct FoundSite {
    #[serde(skip_serializing_if = "Option::is_none")]
    project_id: Option<Uuid>,
    id: Uuid,
    name: String,
    domain: String,
    runtime: Runtime,
    #[serde(skip_serializing_if = "Option::is_none")]
    favicon_url: Option<String>,
    status: SiteStatus,
    server_id: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    release_sha: Option<String>,
}

#[derive(Serialize)]
struct FoundServer {
    #[serde(skip_serializing_if = "Option::is_none")]
    project_id: Option<Uuid>,
    id: Uuid,
    name: String,
    provider: Provider,
    role: ServerRole,
    status: ServerStatus,
    unreachable: bool,
    open_alerts: Vec<&'static str>,
    /// The menu that switches servers shows each in the state of its own page.
    #[serde(skip_serializing_if = "Option::is_none")]
    marks: Option<ServerMarks>,
    /// The search and the switcher offer only the pages that it has.
    lists: ServerLists,
    ip_address: String,
    ssh_port: i32,
}

pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<SearchIndex>> {
    let team = Team::current(&user).await?;
    // Counted as in `FleetCounts`: a queued deploy says so before the site's own status does.
    let deploying = Deployment::query()
        .filter(Deployment::team_id.eq(team.id))
        .filter(Deployment::status.is_in([DeploymentStatus::Queued, DeploymentStatus::Running]))
        .pluck(Deployment::site_id)
        .await?;
    let projects: HashMap<_, _> = Project::for_team(team.id)
        .get()
        .await?
        .into_iter()
        .map(|project| (project.id, project.public_id))
        .collect();
    let unchecked = Unchecked::of_team(team.id).await?;
    let sites = Site::query()
        .filter(Site::team_id.eq(team.id))
        .with((Site::server, Site::favicon_version, Site::current_release))
        .order_by(Site::domain)
        .get()
        .await?
        .into_iter()
        .map(|site| FoundSite {
            project_id: projects.get(&site.project_id).copied(),
            favicon_url: site.favicon_url(),
            release_sha: release_sha(&site),
            server_id: site.server.public_id,
            status: unchecked
                .status(site.id, site.status)
                .with_deploy(deploying.contains(&site.id)),
            id: site.public_id,
            name: site.name,
            domain: site.domain,
            runtime: site.runtime,
        })
        .collect();
    let mut servers = Server::query()
        .filter(Server::team_id.eq(team.id))
        .order_by(Server::name)
        .get()
        .await?;
    Server::load_latest_metric(&mut servers).await?;
    let mut marks = Box::pin(ServerMarks::load(team.id, &servers)).await?;
    let mut lists = ServerLists::of_team(team.id).await?;
    let servers = servers
        .into_iter()
        .map(|server| FoundServer {
            project_id: projects.get(&server.project_id).copied(),
            unreachable: server.unreachable_since().is_some(),
            open_alerts: server.metric_alerts.open(),
            marks: marks.remove(&server.public_id),
            // Until it is set up and trusted, a server has one page.
            lists: lists
                .remove(&server.public_id)
                .filter(|_| server.settled())
                .unwrap_or_default(),
            provider: server.provider,
            role: server.role,
            id: server.public_id,
            name: server.name,
            status: server.status,
            ip_address: if server.ip_address.is_unspecified() {
                String::new()
            } else {
                server.ip_address.to_string()
            },
            ssh_port: server.ssh_port,
        })
        .collect();

    Ok(Json(SearchIndex {
        team: team.public_id,
        sites,
        servers,
    }))
}
