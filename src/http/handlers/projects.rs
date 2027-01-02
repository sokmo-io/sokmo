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

use crate::actions::backup_coverage::{Of, SiteCoverage};
use crate::actions::projects;
use crate::http::handlers::backups::Summary;
use crate::http::handlers::{server_pairs, status};
use crate::http::project_map::ProjectMap;
use crate::http::resources::ProjectRef;
use crate::models::{
    AuditLog, Deployment, DeploymentStatus, Project, ProjectPolicy, Server, ServerPolicy, Site, StatusPage, Team, User,
};
use crate::support::status::FleetCounts;

use super::deployments::serving_deployments;

#[derive(db::FromRow, Serialize)]
struct ProjectRow {
    id: Uuid,
    name: String,
    sites: i64,
    sites_down: i64,
    databases: i64,
    /// The status page about this project: one that shows most of its sites.
    status_page: Option<Uuid>,
    servers: db::Json<Vec<ProjectServer>>,
}

#[derive(serde::Deserialize, Serialize)]
struct ProjectServer {
    id: Uuid,
    name: String,
    role: crate::models::ServerRole,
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

/// As many as fit beside the servers. The page hides those that have no room.
const DEPLOYS_SHOWN: u64 = 20;
const PROBLEMS_SHOWN: i64 = 8;

#[derive(Serialize)]
struct ProjectDeploy {
    id: Uuid,
    site: String,
    repository: String,
    sha: String,
    message: String,
    status: DeploymentStatus,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    build_stopped: bool,
    /// The release that its site serves now.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    serving: bool,
    created_at: Timestamp,
}

/// A site that is down or could not be set up. Those of a server that does not answer are counted on that
/// server instead, and so are the sites that are down while the server of their database does not answer.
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

#[derive(Serialize)]
struct ProjectStatusPage {
    id: Uuid,
    name: String,
    published: bool,
    /// Where visitors find it, without `https://`.
    address: String,
}

pub async fn show(Authenticated(user): Authenticated<User>, project: Project) -> laravel::Result<Page> {
    user.authorize(ProjectPolicy::view, &project).await?;
    let (team_id, project_id) = (project.team_id, Some(project.id));
    let may_manage = user.can(ServerPolicy::create, ()).await?;

    let (counts, map, deployments, problems, status_page, coverage, making) = task::try_join!(
        FleetCounts::for_project(team_id, project_id),
        Box::pin(ProjectMap::load(&project)),
        Box::pin(project_deploys(&project)),
        site_problems(&project),
        status_page(&project),
        SiteCoverage::load(Of::Project(project.id)),
        Box::pin(server_pairs::making(&project, may_manage)),
    )?;
    let site_problems_total = problems.first().map_or(0, |problem| problem.total);

    head::merge(Head::new().title(&project.name));
    Ok(inertia::render(
        "Projects/Show",
        props! {
            project => ProjectRef::from(&project),
            counts,
            servers => map.servers,
            links => map.links,
            sites => map.sites,
            deployments, status_page, making,
            site_problems => problems,
            site_problems_total,
            backups => Summary::of(&coverage, None),
        },
    ))
}

async fn project_deploys(project: &Project) -> laravel::Result<Vec<ProjectDeploy>> {
    let deployments = Deployment::in_project(project.team_id, Some(project.id))
        .order_by(Deployment::created_at.desc())
        .order_by(Deployment::id.desc())
        .limit(DEPLOYS_SHOWN)
        .with((Deployment::site, Deployment::release))
        .get()
        .await?;
    let serving = serving_deployments(&deployments).await?;
    Ok(deployments
        .into_iter()
        .map(|deployment| ProjectDeploy {
            id: deployment.public_id,
            site: deployment.site.name.clone(),
            repository: deployment.site.repository.clone(),
            sha: deployment.release.sha.clone(),
            message: deployment.release.message.lines().next().unwrap_or_default().to_owned(),
            status: deployment.status,
            build_stopped: deployment.build_stopped,
            serving: serving.contains(&deployment.id),
            created_at: deployment.created_at,
        })
        .collect())
}

async fn site_problems(project: &Project) -> laravel::Result<Vec<SiteProblem>> {
    let project_id = i64::try_from(project.id)?;
    db::query!(
        "SELECT s.public_id AS id, s.name, h.name AS server, s.status = 'down' AS down, m.down_since AS since,
            count(*) OVER () AS total
         FROM sites s JOIN servers h ON h.id = s.server_id LEFT JOIN site_monitors m ON m.site_id = s.id AND s.status = 'down'
         WHERE s.project_id = {project_id} AND s.removing_at IS NULL
            AND (s.status = 'down' OR s.setup_status = 'failed')
            AND NOT EXISTS (SELECT 1 FROM servers silent
                WHERE silent.id IN (s.server_id, CASE WHEN s.database = 'server' AND s.status = 'down' THEN s.database_server_id END)
                    AND silent.status = 'ready' AND silent.metrics_failures >= 2
                    AND silent.role IN ('app', 'app_database', 'database') AND silent.web_server IN ('caddy', 'nginx')
                    AND silent.metrics_failed_at IS NOT NULL)
         ORDER BY s.status = 'down' DESC, s.name LIMIT {PROBLEMS_SHOWN}"
    )
    .select_as::<SiteProblem>()
    .await
}

/// The status page about this project: one that shows most of its sites, as on the list of projects.
async fn status_page(project: &Project) -> laravel::Result<Option<ProjectStatusPage>> {
    let project_id = i64::try_from(project.id)?;
    let id = db::query!(
        "SELECT l.status_page_id FROM status_page_sites l JOIN sites s ON s.id = l.site_id
         WHERE s.project_id = {project_id} GROUP BY l.status_page_id
         HAVING count(*) * 2 > (SELECT count(*) FROM sites WHERE project_id = {project_id})
         ORDER BY count(*) DESC, l.status_page_id LIMIT 1"
    )
    .select_one_as::<i64>()
    .await?;
    let Some(page) = StatusPage::find(id.unwrap_or_default().cast_unsigned()).await? else {
        return Ok(None);
    };
    let address = match page.own_address() {
        Some(address) => address,
        None => route!(status::show, &page.slug)?,
    };
    Ok(Some(ProjectStatusPage {
        id: page.public_id,
        name: page.name,
        published: page.published,
        address: address.split_once("://").map_or(&*address, |(_, rest)| rest).to_owned(),
    }))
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
