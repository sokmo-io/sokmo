//! An app server and a database server that somebody has already, or gets elsewhere. Each new one has a
//! command of its own, and one of them, or both, can be in Sokmo already. From there on it is a pair like
//! any other: see [`super::server_pairs`].

use laravel::db::{self, exists};
use laravel::model::{create, update};
use laravel::str::Uuid;
use laravel::validation::invalid;
use sokmo_engine::agent::private_pair;
use sokmo_engine::database::DatabaseKind;

use super::connect::{self, Command};
use super::database_programs::too_old;
use super::server_pairs::{offered, postgres_version, take_place};
use crate::jobs::ConnectServerPair;
use crate::models::{
    AuditLog, ConnectToken, POSTGRES_DEFAULT, ProgramState, Project, Server, ServerPair, ServerProgram, ServerRole,
    ServerStatus, Site, User, WebServer,
};

pub struct NewOwnPair {
    pub attempt: Uuid,
    pub project_id: Option<Uuid>,
    pub web_server: WebServer,
    /// The database program and its version, for a database server that is new.
    pub program: Option<(String, String)>,
    pub app: OwnHalf,
    pub database: OwnHalf,
}

pub enum OwnHalf {
    New(String),
    InSokmo(Uuid),
}

pub struct Made {
    pub project: Uuid,
    /// One for each new server, that of the app server first. None when the same form came twice: Sokmo
    /// shows a command only once.
    pub commands: Vec<Command>,
}

/// Puts the two together. Nothing happens on a server before its command ran there.
pub async fn create(user: &User, input: NewOwnPair) -> laravel::Result<Made> {
    let new = [&input.app, &input.database]
        .iter()
        .any(|half| matches!(half, OwnHalf::New(_)));
    if new && connect::origin().is_err() {
        invalid!(panel => "Give this panel an HTTPS address first.");
    }
    let (made, pair) = Box::pin(db::transaction(async |_| {
        // A second press waits here until the first one is saved.
        connect::lock_user(user).await?;
        if let Some(project) = made_before(user, input.attempt).await? {
            let commands = Vec::new();
            return Ok((Made { project, commands }, None));
        }
        let known = known_servers(user, &input).await?;
        let project = match known.iter().flatten().next() {
            Some(server) => Project::find_or_fail(server.project_id).await?,
            None => Project::resolve(user.current_team_id, input.project_id).await?,
        };
        let (kind, version) = match (&known[1], &input.program) {
            (Some(database), _) => program_of(database, Some(&database.programs().await?)),
            (None, Some((kind, version))) => (offered(kind, version)?, version.clone()),
            (None, None) => invalid!(database_kind => "Choose MySQL, MariaDB or PostgreSQL."),
        };
        // A new server gets the newest agent.
        if kind != DatabaseKind::Postgresql
            && let Some(reason) = known[0].as_ref().and_then(|app| too_old(app, kind))
        {
            invalid!("app.server_id" => reason);
        }
        let names = [&input.app, &input.database];
        let name = |at: usize| match (&known[at], names[at]) {
            (Some(server), _) => server.name.clone(),
            (None, OwnHalf::New(name)) => name.clone(),
            (None, OwnHalf::InSokmo(_)) => String::new(),
        };
        if name(0) == name(1) {
            invalid!("database.name" => "Give the two servers different names.");
        }

        let mut commands = Vec::new();
        let mut ids = Vec::new();
        for (at, role) in [ServerRole::App, ServerRole::Database].into_iter().enumerate() {
            if let Some(server) = &known[at] {
                ids.push(server.id);
                continue;
            }
            let postgres = postgres_version(kind, &version);
            let server = connect::new_draft(user, &project, &name(at), role, input.web_server, postgres).await?;
            commands.push(connect::issue(user, &server, false, true).await?);
            ids.push(server.id);
        }
        let pair = create!(ServerPair {
            team_id: user.current_team_id,
            user_id: Some(user.id),
            attempt: input.attempt,
            app_server_id: ids[0],
            database_server_id: ids[1],
            database_kind: kind.key(),
            database_version: version,
        })
        .await?;
        let meta = serde_json::json!({ "server_id": pair.database_server_id, "app": name(0), "database": name(1) });
        AuditLog::user(user, "server.pair.create", &name(1), "succeeded", Some(meta)).await?;
        let project = project.public_id;
        Ok((Made { project, commands }, Some(pair.id)))
    }))
    .await?;
    // With two servers that are ready the test can begin.
    if let Some(pair_id) = pair.filter(|_| !new) {
        ConnectServerPair { pair_id }.dispatch().await?;
    }
    Ok(made)
}

async fn made_before(user: &User, attempt: Uuid) -> laravel::Result<Option<Uuid>> {
    let Some(pair) = ServerPair::query()
        .filter(ServerPair::team_id.eq(user.current_team_id) & ServerPair::attempt.eq(attempt))
        .first()
        .await?
    else {
        return Ok(None);
    };
    let server = Server::find_or_fail(pair.app_server_id).await?;
    Ok(Some(Project::find_or_fail(server.project_id).await?.public_id))
}

/// The servers of a team that can be half of a new pair, with what is on each.
pub async fn free(team_id: u64) -> laravel::Result<Vec<Server>> {
    let paired = ServerPair::query()
        .filter(ServerPair::app_server_id.eq(Server::id) | ServerPair::database_server_id.eq(Server::id));
    let keeps = Site::query().filter(Site::database_server_id.eq(Server::id));
    let mut servers = Server::query()
        .filter(Server::team_id.eq(team_id) & Server::with_status(ServerStatus::Ready))
        .filter(!exists(paired) & !exists(keeps))
        .with(Server::project)
        .with_count(Server::sites)
        .order_by(Server::name)
        .order_by(Server::id)
        .get()
        .await?;
    Server::load_latest_metric(&mut servers).await?;
    Ok(servers)
}

/// The servers of the form that are in Sokmo already, locked, the app server first.
async fn known_servers(user: &User, input: &NewOwnPair) -> laravel::Result<[Option<Server>; 2]> {
    let ids = [&input.app, &input.database].map(|half| match half {
        OwnHalf::InSokmo(id) => Some(*id),
        OwnHalf::New(_) => None,
    });
    let mut servers = Server::query()
        .filter(Server::team_id.eq(user.current_team_id) & Server::public_id.is_in(ids.iter().flatten().copied()))
        .order_by(Server::id)
        .lock_for_update()
        .get()
        .await?;
    let mut take = |id: Option<Uuid>| {
        let at = servers.iter().position(|server| Some(server.public_id) == id)?;
        Some(servers.remove(at))
    };
    let (app, database) = (take(ids[0]), take(ids[1]));
    if (ids[0].is_some() && app.is_none()) || app.as_ref().is_some_and(|server| !server.role.can_create_site()) {
        invalid!("app.server_id" => "Choose a server that runs sites.");
    }
    if (ids[1].is_some() && database.is_none())
        || database
            .as_ref()
            .is_some_and(|server| server.role != ServerRole::Database)
    {
        invalid!("database.server_id" => "Choose a server that only keeps databases.");
    }
    if let Some(reason) = refusal(app.as_ref()).await? {
        invalid!("app.server_id" => reason);
    }
    if let Some(reason) = refusal(database.as_ref()).await? {
        invalid!("database.server_id" => reason);
    }
    if let (Some(app), Some(database)) = (&app, &database)
        && app.project_id != database.project_id
    {
        invalid!("database.server_id" => "Choose two servers of the same project.");
    }
    if let Some(database) = &database
        && Site::query()
            .filter(Site::database_server_id.eq(database.id))
            .exists()
            .await?
    {
        invalid!("database.server_id" => format!("A site uses {} already, so its connection works.", database.name));
    }
    Ok([app, database])
}

/// Why a server that is in Sokmo already cannot be half of a new pair.
async fn refusal(server: Option<&Server>) -> laravel::Result<Option<String>> {
    let Some(server) = server else { return Ok(None) };
    if server.known_status() != ServerStatus::Ready {
        return Ok(Some(format!("{} is not ready yet.", server.name)));
    }
    let paired = ServerPair::of(server.id).await?.is_some();
    Ok(paired.then(|| format!("{} is connected to another server already.", server.name)))
}

/// What a database server that is ready keeps databases in: MySQL or MariaDB when somebody added it.
pub fn program_of(server: &Server, programs: Option<&Vec<ServerProgram>>) -> (DatabaseKind, String) {
    let added = programs
        .into_iter()
        .flatten()
        .find(|program| program.kind != DatabaseKind::Postgresql && program.state == ProgramState::Ready);
    match added {
        Some(program) => (program.kind, program.version.clone()),
        None => (DatabaseKind::Postgresql, server.postgres_version.to_string()),
    }
}

/// The pair that would get MySQL or MariaDB on a server where an old one of them runs. Two of them do not go
/// together, so PostgreSQL takes its place.
pub async fn cannot_have_mysql(server: &Server) -> laravel::Result<Option<ServerPair>> {
    let old = server.found_rows();
    if !old.iter().any(|row| matches!(row.name.as_str(), "mysql" | "mariadb")) {
        return Ok(None);
    }
    let pair = ServerPair::first_where(ServerPair::database_server_id.eq(server.id)).await?;
    Ok(pair.filter(|pair| pair.program() != DatabaseKind::Postgresql))
}

/// PostgreSQL beside the old one, for the server and for its pair.
pub async fn take_postgresql(server: &mut Server) -> laravel::Result<()> {
    let Some(mut pair) = cannot_have_mysql(server).await? else {
        return Ok(());
    };
    update!(pair {
        database_kind: DatabaseKind::Postgresql.key(),
        database_version: POSTGRES_DEFAULT.to_string(),
    })
    .await?;
    update!(server {
        postgres_version: POSTGRES_DEFAULT
    })
    .await
}

/// "Use another server" for one half: the pair waits for a new machine in its place, with the same name.
/// The caller has the transaction, and removes the old one afterwards.
pub async fn wait_for_another(user: &User, old: &Server) -> laravel::Result<bool> {
    let Some(pair) = ServerPair::of(old.id).await? else {
        return Ok(false);
    };
    let project = Project::find_or_fail(old.project_id).await?;
    let new = connect::new_draft(
        user,
        &project,
        &old.name,
        old.role,
        old.web_server,
        old.postgres_version,
    )
    .await?;
    // The page cannot show this command, so it offers a new one.
    connect::issue(user, &new, false, true).await?;
    update!(ConnectToken::query().filter(ConnectToken::server_id.eq(new.id)) {
        expires_at: laravel::now().timestamp(),
    })
    .await?;
    take_place(pair, &new).await?;
    Ok(true)
}

/// The ports of an old database that stay open for the app server of the pair, as step 6 of the setup
/// reads them: `3306@203.0.113.9`. Nothing while nobody knows where the app server is.
pub async fn kept_open(server: &Server) -> laravel::Result<Vec<String>> {
    let ports = server.found.as_ref().map_or(&[][..], |found| &found.keep);
    let Some(app) = app_of(server).await?.filter(|_| !ports.is_empty()) else {
        return Ok(Vec::new());
    };
    let private = app
        .private_ip_address
        .zip(server.private_ip_address)
        .filter(|(source, address)| private_pair(*source, *address))
        .map(|(source, _)| source);
    let addresses = [Some(app.ip_address), app.second_ip_address, private];
    let mut open = Vec::new();
    for port in ports {
        let known = addresses.iter().flatten().filter(|ip| !ip.is_unspecified());
        open.extend(known.map(|ip| format!("{port}@{ip}")));
    }
    Ok(open)
}

/// The app server that a database server is paired with.
pub async fn app_of(server: &Server) -> laravel::Result<Option<Server>> {
    let pair = ServerPair::first_where(ServerPair::database_server_id.eq(server.id)).await?;
    match pair {
        Some(pair) => Server::find(pair.app_server_id).await,
        None => Ok(None),
    }
}
