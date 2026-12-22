use std::collections::HashMap;

use laravel::db;
use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::model::update;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::task;
use laravel::time::Timestamp;
use laravel::validation::invalid;
use serde::Serialize;

use crate::actions::projects;
use crate::http::handlers::backups::{Of, SiteCoverage, Summary};
use crate::http::resources::ProjectRef;
use crate::models::{
    AuditLog, Deployment, DeploymentStatus, Project, ProjectPolicy, Runtime, Server, ServerRole, ServerStatus, Site,
    SiteStatus, Team, User,
};
use crate::support::status::FleetCounts;

#[derive(db::FromRow, Serialize)]
struct ProjectRow {
    id: Uuid,
    name: String,
    sites: i64,
    sites_down: i64,
    databases: i64,
    /// The status page about this project: one that shows most of its sites.
    status_page: Option<Uuid>,
    servers: db::Json<serde_json::Value>,
}

pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    let team = Team::current(&user).await?;
    let team_id = i64::try_from(team.id)?;
    let rows = db::query!(
        "SELECT p.public_id AS id, p.name,
            (SELECT count(*) FROM sites s WHERE s.project_id = p.id) AS sites,
            (SELECT count(*) FROM sites s WHERE s.project_id = p.id AND s.status = 'down') AS sites_down,
            (SELECT count(*) FROM site_databases d JOIN sites s ON s.id = d.site_id WHERE s.project_id = p.id) AS databases,
            (SELECT sp.public_id FROM status_page_sites l JOIN status_pages sp ON sp.id = l.status_page_id
                JOIN sites s ON s.id = l.site_id
                WHERE s.project_id = p.id GROUP BY sp.id
                HAVING count(*) * 2 > (SELECT count(*) FROM sites s WHERE s.project_id = p.id)
                ORDER BY count(*) DESC, sp.id LIMIT 1) AS status_page,
            coalesce(jsonb_agg(jsonb_build_object('id', h.public_id, 'name', h.name, 'role', h.role) ORDER BY h.name, h.id)
                FILTER (WHERE h.id IS NOT NULL), '[]') AS servers
         FROM projects p LEFT JOIN servers h ON h.project_id = p.id
         WHERE p.team_id = {team_id} GROUP BY p.id ORDER BY lower(p.name), p.id"
    )
    .select_as::<ProjectRow>()
    .await?;
    let can_manage = user.can(ProjectPolicy::create, ()).await?;
    head::merge(Head::new().title("Projects"));
    Ok(inertia::render("Projects/Index", props! { rows, can_manage }))
}

/// How much of a project its page lists. The rest is one press away.
const SITES_SHOWN: u64 = 12;
const DEPLOYS_SHOWN: u64 = 5;
const PROBLEMS_SHOWN: i64 = 8;

/// A server that runs the project's sites or belongs to the project.
#[derive(Serialize)]
struct ProjectServer {
    id: Uuid,
    name: String,
    role: ServerRole,
    status: ServerStatus,
    unreachable_since: Option<Timestamp>,
    open_alerts: Vec<&'static str>,
    /// How many of the project's sites run on it.
    sites: i64,
    /// Its own project, when that is another one.
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<String>,
}

#[derive(Serialize)]
struct ProjectSite {
    id: Uuid,
    name: String,
    domain: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    favicon_url: Option<String>,
    runtime: Runtime,
    status: SiteStatus,
    server_id: Uuid,
    server_name: String,
    release_message: Option<String>,
}

#[derive(Serialize)]
struct ProjectDeploy {
    id: Uuid,
    site: String,
    sha: String,
    message: String,
    status: DeploymentStatus,
    created_at: Timestamp,
}

/// A site that is down or could not be set up, on a server that answers. The sites of a server that
/// does not answer are counted on the server instead.
#[derive(db::FromRow, Serialize)]
struct SiteProblem {
    id: Uuid,
    name: String,
    server: String,
    down: bool,
    since: Option<Timestamp>,
    #[serde(skip)]
    total: i64,
}

#[derive(db::FromRow, Serialize)]
struct ProjectStatusPage {
    id: Uuid,
    name: String,
    published: bool,
}

pub async fn show(Authenticated(user): Authenticated<User>, project: Project) -> laravel::Result<Page> {
    user.authorize(ProjectPolicy::view, &project).await?;
    let (team_id, project_id) = (project.team_id, Some(project.id));

    let (counts, servers, sites, deployments, problems, status_page, coverage) = task::try_join!(
        FleetCounts::for_project(team_id, project_id),
        Box::pin(project_servers(&project)),
        Box::pin(project_sites(&project)),
        Box::pin(project_deploys(&project)),
        site_problems(&project),
        status_page(&project),
        SiteCoverage::load(Of::Project(project.id)),
    )?;
    let site_problems_total = problems.first().map_or(0, |problem| problem.total);

    head::merge(Head::new().title(&project.name));
    Ok(inertia::render(
        "Projects/Show",
        props! {
            project => ProjectRef::from(&project),
            counts, servers, sites, deployments, status_page,
            site_problems => problems,
            site_problems_total,
            backups => Summary::of(&coverage, None),
        },
    ))
}

async fn project_servers(project: &Project) -> laravel::Result<Vec<ProjectServer>> {
    let project_id = i64::try_from(project.id)?;
    let sites: Vec<(i64, i64)> =
        db::query!("SELECT server_id, count(*) FROM sites WHERE project_id = {project_id} GROUP BY server_id")
            .select_as()
            .await?;
    let sites: HashMap<_, _> = sites.into_iter().collect();
    let servers = Server::serving_project(project.team_id, Some(project.id))
        .with(Server::project)
        .order_by(Server::name)
        .order_by(Server::id)
        .get()
        .await?;
    Ok(servers
        .into_iter()
        .map(|server| ProjectServer {
            id: server.public_id,
            role: server.role,
            status: server.status,
            unreachable_since: server.unreachable_since(),
            open_alerts: server.metric_alerts.open(),
            sites: sites.get(&server.id.cast_signed()).copied().unwrap_or_default(),
            project: (server.project_id != project.id).then(|| server.project.name.clone()),
            name: server.name,
        })
        .collect())
}

/// Problems first, then by name.
async fn project_sites(project: &Project) -> laravel::Result<Vec<ProjectSite>> {
    let sites = Site::in_project(project.team_id, Some(project.id))
        .order_by(db::raw!(
            "array_position(ARRAY['down', 'deploying', 'waiting', 'up'], status::text)"
        ))
        .order_by(Site::name)
        .limit(SITES_SHOWN)
        .with((Site::server, Site::favicon_version, Site::current_release))
        .get()
        .await?;
    Ok(sites
        .into_iter()
        .map(|site| ProjectSite {
            id: site.public_id,
            favicon_url: site.favicon_url(),
            runtime: site.runtime,
            status: site.status,
            server_id: site.server.public_id,
            server_name: site.server.name.clone(),
            release_message: site.current_release.as_ref().map(|release| release.message.clone()),
            name: site.name,
            domain: site.domain,
        })
        .collect())
}

async fn project_deploys(project: &Project) -> laravel::Result<Vec<ProjectDeploy>> {
    let deployments = Deployment::in_project(project.team_id, Some(project.id))
        .order_by(Deployment::created_at.desc())
        .order_by(Deployment::id.desc())
        .limit(DEPLOYS_SHOWN)
        .with((Deployment::site, Deployment::release))
        .get()
        .await?;
    Ok(deployments
        .into_iter()
        .map(|deployment| ProjectDeploy {
            id: deployment.public_id,
            site: deployment.site.name.clone(),
            sha: deployment.release.short_sha().to_owned(),
            message: deployment.release.message.lines().next().unwrap_or_default().to_owned(),
            status: deployment.status,
            created_at: deployment.created_at,
        })
        .collect())
}

async fn site_problems(project: &Project) -> laravel::Result<Vec<SiteProblem>> {
    let project_id = i64::try_from(project.id)?;
    db::query!(
        "SELECT s.public_id AS id, s.name, h.name AS server, s.status = 'down' AS down, m.down_since AS since,
            count(*) OVER () AS total
         FROM sites s JOIN servers h ON h.id = s.server_id LEFT JOIN site_monitors m ON m.site_id = s.id
         WHERE s.project_id = {project_id} AND s.removing_at IS NULL
            AND (s.status = 'down' OR s.setup_status = 'failed')
            AND NOT (h.status = 'ready' AND h.metrics_failures >= 2 AND h.metrics_failed_at IS NOT NULL)
         ORDER BY s.status = 'down' DESC, s.name LIMIT {PROBLEMS_SHOWN}"
    )
    .select_as::<SiteProblem>()
    .await
}

/// The status page about this project: one that shows most of its sites, as on the list of projects.
async fn status_page(project: &Project) -> laravel::Result<Option<ProjectStatusPage>> {
    let project_id = i64::try_from(project.id)?;
    db::query!(
        "SELECT p.public_id AS id, p.name, p.published
         FROM status_page_sites l JOIN status_pages p ON p.id = l.status_page_id JOIN sites s ON s.id = l.site_id
         WHERE s.project_id = {project_id} GROUP BY p.id
         HAVING count(*) * 2 > (SELECT count(*) FROM sites WHERE project_id = {project_id})
         ORDER BY count(*) DESC, p.id LIMIT 1"
    )
    .select_one_as::<ProjectStatusPage>()
    .await
}

/// `?project=` on the pages that list servers, sites or deploys.
#[laravel::query]
pub struct ProjectFilter {
    pub project: Option<Uuid>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct ProjectName {
    #[validate(required, max_length(60))]
    name: String,
}

async fn check_name(team_id: u64, name: &str, except: Option<u64>) -> laravel::Result<()> {
    if let Some(problem) = projects::name_problem(team_id, name, except).await? {
        invalid!(name => problem);
    }
    Ok(())
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<ProjectName>,
) -> laravel::Result<Redirect> {
    user.authorize(ProjectPolicy::create, ()).await?;
    let name = input.name.trim();
    let project = Box::pin(db::transaction(async |_| {
        Team::lock(user.current_team_id).await?;
        check_name(user.current_team_id, name, None).await?;
        projects::create_project(&user, name).await
    }))
    .await?;
    inertia::flash("success", "Project created.")?;
    Ok(redirect!(show, project))
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    project: Project,
    Valid(input): Valid<ProjectName>,
) -> laravel::Result<Redirect> {
    user.authorize(ProjectPolicy::manage, &project).await?;
    let name = input.name.trim();
    Box::pin(db::transaction(async |_| {
        Team::lock(project.team_id).await?;
        let mut current = Project::find_or_fail(project.id).await?;
        check_name(project.team_id, name, Some(project.id)).await?;
        if current.name != name {
            let old = current.name.clone();
            update!(current { name }).await?;
            AuditLog::user(
                &user,
                "project.renamed",
                name,
                "succeeded",
                Some(serde_json::json!({"from":old})),
            )
            .await?;
        }
        Ok(())
    }))
    .await?;
    inertia::flash("success", "Project renamed.")?;
    Ok(Redirect::back())
}

pub async fn destroy(Authenticated(user): Authenticated<User>, project: Project) -> laravel::Result<Redirect> {
    user.authorize(ProjectPolicy::manage, &project).await?;
    Box::pin(db::transaction(async |_| {
        Team::lock(project.team_id).await?;
        let current = Project::query()
            .filter(Project::id.eq(project.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        if Server::query()
            .filter(Server::project_id.eq(current.id))
            .exists()
            .await?
        {
            invalid!(project => "Move the servers out of this project first.");
        }
        if Site::in_project(current.team_id, Some(current.id)).exists().await? {
            invalid!(project => "Move the sites out of this project first.");
        }
        if Project::for_team(current.team_id).count().await? <= 1 {
            invalid!(project => "Keep at least one project.");
        }
        AuditLog::user(&user, "project.deleted", &current.name, "succeeded", None).await?;
        current.delete().await?;
        Ok(())
    }))
    .await?;
    inertia::flash("success", "Project deleted.")?;
    Ok(redirect!(index))
}
