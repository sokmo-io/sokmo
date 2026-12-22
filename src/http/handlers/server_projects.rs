use laravel::db;
use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::invalid;

use crate::http::handlers::servers;
use crate::models::{AuditLog, Project, ProjectPolicy, Server, Team, User};

#[laravel::input]
#[validate(authorize(ProjectPolicy::move_server, route))]
pub struct MoveServer {
    project_id: Uuid,
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    server: Server,
    Valid(input): Valid<MoveServer>,
) -> laravel::Result<Redirect> {
    Box::pin(db::transaction(async |_| {
        let mut current = Server::query()
            .filter(Server::id.eq(server.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        Team::lock(current.team_id).await?;
        let project = Project::resolve(current.team_id, Some(input.project_id)).await?;
        if current.project_id == project.id {
            return Ok(());
        }
        check_links(current.id, project.id).await?;
        update!(current { project_id: project.id }).await?;
        AuditLog::user(
            &user,
            "server.moved",
            &current.name,
            "succeeded",
            Some(serde_json::json!({"project":project.name})),
        )
        .await?;
        Ok(())
    }))
    .await?;
    inertia::flash("success", "Server moved.")?;
    Ok(redirect!(servers::show, &server))
}

async fn check_links(server: u64, project: u64) -> laravel::Result<()> {
    let (server, project) = (i64::try_from(server)?, i64::try_from(project)?);
    let rows: Vec<(String, i64)> = db::query!(
        "SELECT s.name, count(*) OVER () FROM sites s
         JOIN servers peer ON peer.id = CASE WHEN s.server_id = {server} THEN s.database_server_id ELSE s.server_id END
         WHERE (s.server_id = {server} OR s.database_server_id = {server}) AND peer.project_id <> {project}
         ORDER BY s.name, s.id LIMIT 3"
    )
    .select_as()
    .await?;
    if let Some((_, total)) = rows.first() {
        let names = rows
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let others = match total - 3 {
            1 => " and 1 other".to_owned(),
            n if n > 1 => format!(" and {n} others"),
            _ => String::new(),
        };
        invalid!(project_id => format!("This would separate {names}{others} from their database server."));
    }
    Ok(())
}
