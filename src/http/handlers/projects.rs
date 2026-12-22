use laravel::db;
use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::invalid;
use serde::Serialize;

use crate::models::{AuditLog, Project, ProjectPolicy, Server, Team, User};

#[derive(db::FromRow, Serialize)]
struct ProjectRow {
    id: Uuid,
    name: String,
    sites: i64,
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
            (SELECT count(*) FROM sites s JOIN servers h ON h.id = s.server_id WHERE h.project_id = p.id) AS sites,
            (SELECT count(*) FROM site_databases d JOIN sites s ON s.id = d.site_id
                JOIN servers h ON h.id = s.server_id WHERE h.project_id = p.id) AS databases,
            (SELECT sp.public_id FROM status_page_sites l JOIN status_pages sp ON sp.id = l.status_page_id
                JOIN sites s ON s.id = l.site_id JOIN servers h ON h.id = s.server_id
                WHERE h.project_id = p.id GROUP BY sp.id
                HAVING count(*) * 2 > (SELECT count(*) FROM sites s JOIN servers h ON h.id = s.server_id
                    WHERE h.project_id = p.id)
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

#[laravel::input]
#[validate(authenticated)]
pub struct ProjectName {
    #[validate(required, max_length(60))]
    name: String,
}

async fn check_name(team_id: u64, name: &str, except: Option<u64>) -> laravel::Result<()> {
    if name.is_empty() {
        invalid!(name => "Give the project a name.");
    }
    let team_id = i64::try_from(team_id)?;
    let except = i64::try_from(except.unwrap_or_default())?;
    if db::query!(
        "SELECT id FROM projects WHERE team_id = {team_id} AND lower(name) = lower({name}) AND id <> {except}"
    )
    .scalar::<i64>()
    .await?
    .is_some()
    {
        invalid!(name => "This project name is already in use.");
    }
    Ok(())
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<ProjectName>,
) -> laravel::Result<Redirect> {
    user.authorize(ProjectPolicy::create, ()).await?;
    let name = input.name.trim();
    Box::pin(db::transaction(async |_| {
        Team::lock(user.current_team_id).await?;
        check_name(user.current_team_id, name, None).await?;
        create!(Project {
            team_id: user.current_team_id,
            name
        })
        .await?;
        AuditLog::user(&user, "project.created", name, "succeeded", None).await?;
        Ok(())
    }))
    .await?;
    inertia::flash("success", "Project created.")?;
    Ok(redirect!(index))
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
    Ok(redirect!(index))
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
