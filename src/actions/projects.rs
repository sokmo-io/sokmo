//! Moves servers and sites between projects.

use laravel::db;
use laravel::inertia;
use laravel::model::{create, update};
use laravel::str::Uuid;
use laravel::validation::invalid;
use serde::Serialize;
use serde_json::{Value, json};

use crate::actions::status_report::array;
use crate::models::{AuditLog, Project, Server, Site, Team, User};
use crate::support::counted;

/// Where servers or sites go: a project of the team, or the name of a new one.
pub struct Destination {
    pub project_id: Option<Uuid>,
    pub project_name: Option<String>,
}

pub struct Moved {
    pub project: Project,
    pub servers: u64,
    pub sites: u64,
}

impl Moved {
    pub fn message(&self) -> String {
        let name = &self.project.name;
        let what: Vec<_> = [(self.servers, "server"), (self.sites, "site")]
            .into_iter()
            .filter(|(count, _)| *count > 0)
            .map(|(count, word)| counted(count, word))
            .collect();
        if what.is_empty() {
            format!("Already in {name}.")
        } else {
            format!("Moved {} to {name}.", what.join(" and "))
        }
    }
}

/// A server that shares databases with the ones being moved, so it has to go along.
#[derive(db::FromRow, Serialize)]
struct Linked {
    id: Uuid,
    name: String,
}

impl Destination {
    /// Call it with the team locked: a new project is written here, with its diary entry.
    async fn resolve(self, user: &User) -> laravel::Result<Project> {
        let team_id = user.current_team_id;
        if self.project_id.is_some() {
            return match Project::chosen(team_id, self.project_id).await? {
                Some(project) => Ok(project),
                None => invalid!(project_id => "Choose one of your projects."),
            };
        }
        let name = self.project_name.unwrap_or_default();
        let name = name.trim();
        if let Some(problem) = name_problem(team_id, name, None).await? {
            invalid!(project_name => problem);
        }
        create_project(user, name).await
    }
}

pub async fn create_project(user: &User, name: &str) -> laravel::Result<Project> {
    let project = create!(Project {
        team_id: user.current_team_id,
        name
    })
    .await?;
    AuditLog::user(user, "project.created", name, "succeeded", None).await?;
    Ok(project)
}

/// Why a project of the team cannot have this name. `except` is the project being renamed.
pub async fn name_problem(team_id: u64, name: &str, except: Option<u64>) -> laravel::Result<Option<&'static str>> {
    if name.is_empty() {
        return Ok(Some("Give the project a name."));
    }
    let team_id = i64::try_from(team_id)?;
    let except = i64::try_from(except.unwrap_or_default())?;
    let taken = db::query!(
        "SELECT id FROM projects WHERE team_id = {team_id} AND lower(name) = lower({name}) AND id <> {except}"
    )
    .scalar::<i64>()
    .await?
    .is_some();
    Ok(taken.then_some("This project name is already in use."))
}

/// Moves servers, and their sites that are in the same project as their server. A site someone put
/// in another project stays there.
pub async fn move_servers(user: &User, mut ids: Vec<Uuid>, to: Destination) -> laravel::Result<Moved> {
    ids.sort_unstable();
    ids.dedup();
    db::transaction(async |_| {
        let team_id = user.current_team_id;
        let servers = Server::query()
            .filter(Server::team_id.eq(team_id) & Server::public_id.is_in(&ids))
            .order_by(Server::id)
            .lock_for_update()
            .get()
            .await?;
        if servers.len() != ids.len() {
            return Err(laravel::abort(404));
        }
        let server_ids: Vec<_> = servers.iter().map(|server| server.id).collect();
        if servers.iter().any(|server| !server.known()) { invalid!(servers => Server::UNKNOWN); }
        Site::query()
            .filter(Site::server_id.is_in(server_ids))
            .order_by(Site::id)
            .lock_for_update()
            .pluck(Site::id)
            .await?;
        Team::lock(team_id).await?;
        let project = to.resolve(user).await?;

        let moving: Vec<_> = servers.iter().filter(|server| server.project_id != project.id).collect();
        if moving.is_empty() {
            return Ok(Moved { project, servers: 0, sites: 0 });
        }
        let moving_ids = array(moving.iter().map(|server| server.id));
        let target = i64::try_from(project.id)?;
        check_links(&moving_ids, target).await?;

        let now = laravel::now().timestamp();
        let sites = db::query!(
            "UPDATE sites SET project_id = {target}, updated_at = {now} FROM servers
             WHERE servers.id = sites.server_id AND servers.id = ANY({moving_ids}::bigint[]) AND sites.project_id = servers.project_id"
        )
        .update()
        .await?;
        let servers = db::query!(
            "UPDATE servers SET project_id = {target}, updated_at = {now} WHERE id = ANY({moving_ids}::bigint[])"
        )
        .update()
        .await?;

        let names: Vec<_> = moving.iter().map(|server| server.name.as_str()).collect();
        let mut meta = json!({ "project": project.name, "sites": sites });
        if let [server] = moving.as_slice() {
            meta["server_id"] = json!(server.id);
        } else {
            meta["server_ids"] = json!(moving.iter().map(|server| server.id).collect::<Vec<_>>());
        }
        record(user, "server.moved", &names, "server", meta).await?;
        Ok(Moved { project, servers, sites })
    })
    .await
}

pub async fn move_sites(user: &User, mut ids: Vec<Uuid>, to: Destination) -> laravel::Result<Moved> {
    ids.sort_unstable();
    ids.dedup();
    db::transaction(async |_| {
        let team_id = user.current_team_id;
        let team = i64::try_from(team_id)?;
        let wanted = array(&ids);
        let sites: Vec<(i64, i64, String)> = db::query!(
            "SELECT id, project_id, domain FROM sites
             WHERE team_id = {team} AND public_id = ANY({wanted}::uuid[]) ORDER BY id FOR UPDATE"
        )
        .select_as()
        .await?;
        if sites.len() != ids.len() {
            return Err(laravel::abort(404));
        }
        let site_ids = sites
            .iter()
            .map(|(id, _, _)| u64::try_from(*id))
            .collect::<Result<Vec<_>, _>>()?;
        super::site_move::check_sites(&site_ids, "sites").await?;
        Team::lock(team_id).await?;
        let project = to.resolve(user).await?;

        let target = i64::try_from(project.id)?;
        let moving: Vec<_> = sites.iter().filter(|(_, current, _)| *current != target).collect();
        if moving.is_empty() {
            return Ok(Moved {
                project,
                servers: 0,
                sites: 0,
            });
        }
        let moving_ids = array(moving.iter().map(|(id, _, _)| id));
        let now = laravel::now().timestamp();
        let sites = db::query!(
            "UPDATE sites SET project_id = {target}, updated_at = {now} WHERE id = ANY({moving_ids}::bigint[])"
        )
        .update()
        .await?;

        let names: Vec<_> = moving.iter().map(|(_, _, domain)| domain.as_str()).collect();
        let meta = json!({ "project": project.name });
        record(user, "site.moved", &names, "site", meta).await?;
        Ok(Moved {
            project,
            servers: 0,
            sites,
        })
    })
    .await
}

/// Puts one site in another project, for its settings. Call it with the site and the team locked.
pub async fn assign_site(user: &User, site: &mut Site, project_id: Uuid) -> laravel::Result<()> {
    let Some(project) = Project::chosen(site.team_id, Some(project_id)).await? else {
        invalid!(project_id => "Choose one of your projects.");
    };
    if site.project_id != project.id {
        update!(site { project_id: project.id }).await?;
        record(
            user,
            "site.moved",
            &[&site.domain],
            "site",
            json!({ "project": project.name }),
        )
        .await?;
    }
    Ok(())
}

/// One line in the diary for one move. Several names are in `names`, where the diary's search finds them.
async fn record(user: &User, action: &str, names: &[&str], word: &str, mut meta: Value) -> laravel::Result<()> {
    let target = match names {
        [name] => (*name).to_owned(),
        _ => {
            meta["names"] = json!(names);
            counted(names.len() as u64, word)
        }
    };
    AuditLog::user(user, action, &target, "succeeded", Some(meta)).await?;
    Ok(())
}

/// A site's server and its database server must stay in one project. Names every server that is
/// missing from the move, also the ones linked through another, so one more press is enough.
async fn check_links(moving: &str, project: i64) -> laravel::Result<()> {
    let missing: Vec<Linked> = db::query!(
        "WITH RECURSIVE linked(id) AS (
            SELECT unnest({moving}::bigint[])
            UNION
            SELECT peer.id FROM linked
            JOIN sites ON sites.database_server_id IS NOT NULL
                AND linked.id IN (sites.server_id, sites.database_server_id)
            JOIN servers AS peer ON peer.id IN (sites.server_id, sites.database_server_id)
            WHERE peer.project_id <> {project}
         )
         SELECT servers.public_id AS id, servers.name FROM linked JOIN servers ON servers.id = linked.id
         WHERE servers.id <> ALL({moving}::bigint[]) ORDER BY servers.name, servers.id"
    )
    .select_as()
    .await?;
    if missing.is_empty() {
        return Ok(());
    }
    let names: Vec<_> = missing.iter().take(3).map(|server| server.name.as_str()).collect();
    let others = match missing.len() - names.len() {
        0 => String::new(),
        1 => " and 1 other".to_owned(),
        n => format!(" and {n} others"),
    };
    let names = names.join(", ");
    inertia::flash("linked_servers", &missing)?;
    invalid!(servers => format!(
        "Sites and their databases stay in one project. Move {names}{others} too."
    ));
}
