//! An app server and a database server made in one step, and the proof that the one reaches the other.
//!
//! Both droplets ask for the same private network. DigitalOcean says afterwards which one each is in:
//! only the same one counts. Two servers that somebody had already show it by a word instead: see
//! [`super::pair_network`]. Without that the two talk over the internet, encrypted.
//!
//! The proof opens the firewall of the database server for the app server alone, connects once, and
//! closes it again unless a site uses it by then. The opening is saved before the server hears of it, so
//! a panel that stops in between still closes it.

use std::time::Duration;

use laravel::db::{self, Json};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::{Span, Timestamp};
use laravel::validation::{InvalidInput, invalid};
use serde::Serialize;
use serde_json::json;
use sokmo_engine::RemoteCommand;
use sokmo_engine::agent::{postgres_restart, private_pair};
use sokmo_engine::database::{DatabaseKind, postgres_offered, postgres_until};
use sokmo_engine::php::iso;
use sokmo_engine::php::room::database_fits;

use super::databases::probe;
use super::droplets::{Place, Wanted};
use super::pair_network::{self, Shared};
use super::php_versions::today;
use super::{agent_updates, connect, database_programs, droplets};
use crate::jobs::ConnectServerPair;
use crate::models::{
    ActorType, AuditLog, Droplet, Opening, POSTGRES_DEFAULT, PairNetwork, PairProblem, PairState, ProgramState,
    Project, Server, ServerDatabase, ServerPair, ServerPolicy, ServerRole, ServerStatus, Site, User, WebServer,
};
use crate::services::commands::{self, Captured};
use crate::services::digitalocean::{ApiError, DigitalOcean, RegionOption, SizeOption};
use crate::services::remote::{Connection, Remote};

const ACTION: &str = "server.pair.connect";
/// Longer than all ways together: looking for a private network, opening, connecting and closing.
pub const CLAIM_MINUTES: i64 = 12;
/// How long removing a server waits for a firewall that does not close.
const CLOSING_MINUTES: i64 = 10;

pub struct NewPair {
    pub attempt: Uuid,
    pub project_id: Option<Uuid>,
    pub region: String,
    pub image: String,
    pub web_server: WebServer,
    pub database_kind: String,
    pub database_version: String,
    pub app: NewHalf,
    pub database: NewHalf,
}

pub struct NewHalf {
    pub name: String,
    pub size: String,
    /// The price the person saw and agreed to.
    pub price_monthly: String,
}

/// Records both servers and both droplets, and queues both requests. The same attempt returns the same
/// pair. It returns the app server, which knows the project.
pub async fn create(user: &User, input: NewPair) -> laravel::Result<Server> {
    if let Some(server) = made_before(user, input.attempt).await? {
        return Ok(server);
    }
    if input.app.name == input.database.name {
        invalid!("database.name" => "Give the two servers different names.");
    }
    let kind = offered(&input.database_kind, &input.database_version)?;
    let place = Box::pin(Place::check(user, &input.region, &input.image)).await?;
    let app = place.size("app.size", &input.app.size, &input.app.price_monthly)?;
    let database = place.size("database.size", &input.database.size, &input.database.price_monthly)?;
    if !has_room(kind, u64::from(database.memory_mb)) {
        invalid!("database.size" => too_small(kind));
    }
    let network = match DigitalOcean::new(&place.account.token)
        .default_network(&place.region.slug)
        .await
    {
        Ok(network) => network,
        Err(ApiError::Scopes) => {
            invalid!(region => "The token may not read private networks. Replace it with one that has every scope in the list.")
        }
        Err(error) => invalid!(region => droplets::could_not_load(&error)),
    };

    db::transaction(async |_| {
        // A second press waits here until the first one is saved.
        connect::lock_user(user).await?;
        if let Some(server) = made_before(user, input.attempt).await? {
            return Ok(server);
        }
        let project = Project::resolve(user.current_team_id, input.project_id).await?;
        let half = |attempt, role, half: &'_ NewHalf, size| Wanted {
            attempt,
            name: half.name.clone(),
            role,
            web_server: input.web_server,
            postgres_version: postgres_version(kind, &input.database_version),
            size,
            network: network.clone(),
        };
        let app = half(input.attempt, ServerRole::App, &input.app, app);
        let app = Box::pin(droplets::record_order(user, &project, &place, &app)).await?;
        let database = half(laravel::str::uuid(), ServerRole::Database, &input.database, database);
        let database = Box::pin(droplets::record_order(user, &project, &place, &database)).await?;
        create!(ServerPair {
            team_id: user.current_team_id,
            user_id: Some(user.id),
            attempt: input.attempt,
            app_server_id: app.id,
            database_server_id: database.id,
            database_kind: kind.key(),
            database_version: &input.database_version,
        })
        .await?;
        Ok(app)
    })
    .await
}

async fn made_before(user: &User, attempt: Uuid) -> laravel::Result<Option<Server>> {
    let pair = ServerPair::query()
        .filter(ServerPair::team_id.eq(user.current_team_id) & ServerPair::attempt.eq(attempt))
        .first()
        .await?;
    if let Some(pair) = pair {
        return Server::find(pair.app_server_id).await;
    }
    if droplets::server_of_attempt(user, attempt).await?.is_some() {
        invalid!(region => "This form made a server already. Load the page again to make two more.");
    }
    Ok(None)
}

/// The database programs a new pair can have, at a version that still gets fixes.
pub(super) fn offered(key: &str, version: &str) -> laravel::Result<DatabaseKind> {
    let Some(kind) = DatabaseKind::from_key(key) else {
        invalid!(database_kind => "Choose MySQL, MariaDB or PostgreSQL.");
    };
    if !versions(kind).iter().any(|offered| offered.version == version) {
        invalid!(database_version => format!("Choose a version of {} from the list.", kind.name()));
    }
    Ok(kind)
}

/// The setup of a database server always brings PostgreSQL, so another program shares the memory with it.
fn has_room(kind: DatabaseKind, memory_mb: u64) -> bool {
    // A droplet shows a little less memory than its size says.
    kind == DatabaseKind::Postgresql || database_fits(memory_mb * 95 / 100, kind, true, false, false)
}

/// The smallest server it fits on, in MB.
fn least_memory(kind: DatabaseKind) -> u64 {
    let mut sizes = [1024, 2048, 4096].into_iter();
    sizes.find(|memory| has_room(kind, *memory)).unwrap_or(8192)
}

/// A database program for a new pair, for the form.
#[derive(Serialize)]
pub struct Choice {
    kind: DatabaseKind,
    suggested: String,
    versions: Vec<Version>,
    least_memory_mb: u64,
}

#[derive(Serialize)]
struct Version {
    version: String,
    /// The day of its last fixes, such as `2034-04-30`.
    until: String,
}

/// What the form offers, the suggested one first.
pub fn choices() -> Vec<Choice> {
    let choice = |kind: DatabaseKind, suggested: String| Choice {
        kind,
        suggested,
        versions: versions(kind),
        least_memory_mb: least_memory(kind),
    };
    let added = database_programs::OFFERED.into_iter();
    added
        .map(|kind| choice(kind, kind.suggested().to_owned()))
        .chain([choice(DatabaseKind::Postgresql, POSTGRES_DEFAULT.to_string())])
        .collect()
}

/// The versions that still get fixes.
fn versions(kind: DatabaseKind) -> Vec<Version> {
    if kind == DatabaseKind::Postgresql {
        let version = |version: i16| {
            Some(Version {
                version: version.to_string(),
                until: iso(postgres_until(version)?),
            })
        };
        return postgres_offered(today()).filter_map(version).collect();
    }
    let version = |version: &'static str| {
        Some(Version {
            version: version.to_owned(),
            until: iso(kind.until(version)?),
        })
    };
    kind.offered(today()).filter_map(version).collect()
}

fn too_small(kind: DatabaseKind) -> String {
    let least = least_memory(kind) / 1024;
    format!("{} needs a server with {least} GB of memory.", kind.name())
}

/// Why a server that just reported its memory cannot be the database server of its pair.
pub(super) async fn too_small_for(server: &Server, memory_mb: u32) -> laravel::Result<Option<String>> {
    if server.role != ServerRole::Database {
        return Ok(None);
    }
    let kind = ServerPair::of(server.id).await?.map(|pair| pair.program());
    Ok(kind
        .filter(|kind| *kind != DatabaseKind::Postgresql)
        .filter(|kind| !database_fits(memory_mb.into(), *kind, true, false, false))
        .map(|kind| format!("{} This one has {memory_mb} MB.", too_small(kind))))
}

pub(super) fn postgres_version(kind: DatabaseKind, version: &str) -> i16 {
    match kind {
        DatabaseKind::Postgresql => version.parse().unwrap_or(POSTGRES_DEFAULT),
        _ => POSTGRES_DEFAULT,
    }
}

/// The pair whose failed server is about to be replaced. The new one must fit the server that stays.
/// The caller has the transaction.
pub(super) async fn other_half(
    server: &Server,
    role: ServerRole,
    region: &RegionOption,
    size: &SizeOption,
) -> laravel::Result<Option<ServerPair>> {
    let Some(pair) = ServerPair::of(server.id).await? else {
        return Ok(None);
    };
    if role != server.role {
        invalid!(role => format!("{} is part of a pair, so its job stays the same.", server.name));
    }
    if server.region.as_ref() != Some(&region.slug) {
        invalid!(region => "The other server of this pair is in another region. A private network never leaves its region.");
    }
    if role == ServerRole::Database && !has_room(pair.program(), u64::from(size.memory_mb)) {
        invalid!(size => too_small(pair.program()));
    }
    Ok(Some(pair))
}

/// Puts a new server where a failed one was, before that one is deleted.
pub(super) async fn take_place(mut pair: ServerPair, server: &Server) -> laravel::Result<()> {
    if server.role == ServerRole::App {
        update!(pair {
            app_server_id: server.id
        })
        .await?;
        return Ok(());
    }
    let version = match pair.program() {
        DatabaseKind::Postgresql => server.postgres_version.to_string(),
        _ => pair.database_version.clone(),
    };
    update!(pair {
        database_server_id: server.id,
        database_version: version,
    })
    .await?;
    Ok(())
}

/// Whether another test can change something: after a failure, or while two servers without a common
/// private network could have one by now. A site that uses the connection keeps it as it is.
pub fn can_test_again(pair: &ServerPair, in_use: bool) -> bool {
    let encrypted = pair.state == PairState::Connected && pair.network == Some(PairNetwork::Encrypted);
    pair.known() && !in_use && (pair.state == PairState::Failed || encrypted)
}

/// Tries a connection again that failed, that could not be tested, or that could be a private one by now.
pub async fn retry(user: &User, pair: &ServerPair) -> laravel::Result<()> {
    if !pair.known() {
        return Ok(());
    }
    if pair.state != PairState::Failed
        && !can_test_again(pair, in_use(pair.app_server_id, pair.database_server_id).await?)
    {
        return Ok(());
    }
    let hosts = Server::query().filter(Server::id.is_in([pair.app_server_id, pair.database_server_id]));
    if hosts.filter(!Server::known_names()).exists().await? {
        invalid!(pair => Server::UNKNOWN);
    }
    if pair.problem == Some(PairProblem::Database) {
        let server = Server::find_or_fail(pair.database_server_id).await?;
        let added = ServerDatabase::on(server.id).await?;
        if added.as_ref().is_some_and(|added| added.state == ProgramState::Unknown) {
            invalid!(pair => ProgramState::UPDATE);
        }
        let other = added.as_ref().filter(|added| !added.failed());
        if let Some(other) = other.filter(|added| added.program() != pair.program()) {
            invalid!(pair => database_programs::other_program(other.program()));
        }
        // Someone may have installed it from the server's page.
        if added.is_none_or(|added| added.failed())
            && let Err(error) = install_for(user, pair, &server).await
        {
            invalid!(pair => words(error)?);
        }
    }
    // Nobody has started another test in the meantime.
    let same = ServerPair::query()
        .filter(ServerPair::id.eq(pair.id) & ServerPair::state.eq(pair.state))
        .filter(ServerPair::known_names());
    update!(same {
        state: PairState::Making,
        problem: None::<PairProblem>,
        detail: None::<String>,
        user_id: Some(user.id),
    })
    .await?;
    ConnectServerPair { pair_id: pair.id }.dispatch().await?;
    Ok(())
}

/// A server is ready, so its pair may go on. The minute's check comes too.
pub async fn server_ready(server_id: u64) {
    if let Err(error) = queue(server_id).await {
        tracing::warn!(server_id, %error, "could not queue the connection of a server pair");
    }
}

async fn queue(server_id: u64) -> laravel::Result<()> {
    if let Some(pair) = ServerPair::of(server_id).await?.filter(ServerPair::needs_test) {
        ConnectServerPair { pair_id: pair.id }.dispatch().await?;
    }
    Ok(())
}

/// Every minute: goes on with pairs that a worker left, and closes what is still open.
pub async fn follow_up() -> laravel::Result<()> {
    let left = ServerPair::query()
        .filter(ServerPair::app_server_id.is_in(Server::known_ids()))
        .filter(ServerPair::database_server_id.is_in(Server::known_ids()))
        .filter(
            (ServerPair::known_names() & ServerPair::state.is_in(PairState::OPEN)) | ServerPair::opening.is_not_null(),
        )
        .pluck(ServerPair::id)
        .await?;
    for pair_id in left {
        (ConnectServerPair { pair_id }).dispatch().await?;
    }
    Ok(())
}

/// Takes the next step, and returns when to look again. `None` when it waits for a server, or is done.
pub async fn advance(remote: &dyn Remote, id: u64) -> laravel::Result<Option<Span>> {
    let Some(pair) = ServerPair::query().find(id).await? else {
        return Ok(None);
    };
    if pair.at_work() {
        return Ok(None);
    }
    let mut app = Server::find_or_fail(pair.app_server_id).await?;
    let mut database = Server::find_or_fail(pair.database_server_id).await?;
    if !app.known() || !database.known() {
        return Ok(None);
    }
    let close_unused = async || {
        if pair.opening.is_some() && claim(&pair).await? {
            let closed = Box::pin(close(remote, id, &app, &database, pair.program())).await;
            release(id).await?;
            closed?;
        }
        Ok(None)
    };
    if !pair.needs_test() {
        return close_unused().await;
    }
    if [&app, &database]
        .iter()
        .any(|server| server.known_status() != ServerStatus::Ready || server.switch_holds_work())
    {
        return Ok(None);
    }
    if pair.program() != DatabaseKind::Postgresql {
        match ServerDatabase::on(database.id).await? {
            None => return Box::pin(install(&pair, &database)).await,
            Some(added) if added.state == ProgramState::Unknown => return close_unused().await,
            Some(added) if added.program() != pair.program() => {
                if added.failed() {
                    return Box::pin(install(&pair, &database)).await;
                }
                let reason = database_programs::other_program(added.program());
                return fail(&pair, &database, PairProblem::Database, Some(reason)).await;
            }
            Some(added) if added.installing() => return Ok(Some(5.seconds())),
            // The care of the server finds out how it ended, and the minute's check comes again.
            Some(added) if added.state == ProgramState::Unclear => return Ok(None),
            Some(added) if added.state == ProgramState::Failed => {
                return fail(&pair, &database, PairProblem::Database, added.error).await;
            }
            // Another version of it takes connections as well.
            Some(added) if added.version != pair.database_version => {
                update!(ServerPair::query().filter(ServerPair::id.eq(pair.id)) {
                    database_version: added.version,
                })
                .await?;
            }
            Some(_) => {}
        }
    }
    if !claim(&pair).await? {
        return Ok(None);
    }
    let result = Box::pin(test(remote, &pair, &mut app, &mut database)).await;
    let result = match result {
        Ok(Ok(network)) => connected(&pair, &database, network).await,
        Ok(Err((problem, detail))) => fail(&pair, &database, problem, detail).await,
        Err(error) => Err(error),
    };
    release(id).await?;
    result
}

/// Asks for the program of the pair, in the version that the server can get.
async fn install_for(user: &User, pair: &ServerPair, server: &Server) -> laravel::Result<()> {
    let last = Some(pair.database_version.clone());
    let version = database_programs::usual_version(server.id, pair.program(), last).await?;
    Box::pin(database_programs::install(user, server, &pair.database_kind, &version)).await
}

/// Asks for the program in the name of whoever made the pair.
async fn install(pair: &ServerPair, server: &Server) -> laravel::Result<Option<Span>> {
    let user = match pair.user_id {
        Some(id) => User::find(id).await?,
        None => None,
    };
    let Some(user) = user else {
        return fail(pair, server, PairProblem::Panel, None).await;
    };
    if !user.can(ServerPolicy::provision, server).await? {
        return fail(pair, server, PairProblem::Panel, None).await;
    }
    match install_for(&user, pair, server).await {
        Ok(()) => Ok(Some(5.seconds())),
        Err(error) => fail(pair, server, PairProblem::Database, Some(words(error)?)).await,
    }
}

/// What a person reads of a refused form. Any other error stays one.
fn words(error: laravel::Error) -> laravel::Result<String> {
    let Some(refused) = error.downcast_ref::<InvalidInput>() else {
        return Err(error);
    };
    let all: Vec<_> = refused.errors().values().flatten().cloned().collect();
    Ok(all.join(" "))
}

type Outcome = Result<PairNetwork, (PairProblem, Option<String>)>;

/// Tries the private network first, and then the internet.
async fn test(
    remote: &dyn Remote,
    pair: &ServerPair,
    app: &mut Server,
    database: &mut Server,
) -> laravel::Result<Outcome> {
    let mut connections = Vec::new();
    for server in [&*app, &*database] {
        match remote.connect(server).await {
            Ok(connection) => connections.push(connection),
            Err(error) => {
                tracing::warn!(server = server.id, %error, "could not connect to test a server pair");
                let detail = format!("Sokmo could not connect to {}.", server.name);
                return Ok(Err((PairProblem::Server, Some(detail))));
            }
        }
    }
    let [from, to] = &connections[..] else {
        return Ok(Err((PairProblem::Server, None)));
    };
    let kind = pair.program();
    // The two can reach each other without it, but no site could use the database.
    if kind != DatabaseKind::Postgresql
        && let Some(reason) = app_refusal(from, app, kind).await?
    {
        return Ok(Err((PairProblem::AppAgent, Some(reason))));
    }
    let private = match private_way([from, to], app, database).await? {
        Shared::Yes(way) => Some(way),
        Shared::No => None,
        Shared::OldAgent => return Ok(Err((PairProblem::Agent, None))),
    };
    let ways = private.into_iter().chain([Opening {
        source: app.ip_address,
        address: database.ip_address,
        public: true,
    }]);
    for way in ways {
        update!(ServerPair::query().filter(ServerPair::id.eq(pair.id)) {
            opening: Some(Json(way)),
        })
        .await?;
        let opened = Box::pin(open(to, database, kind, way)).await?;
        let answer = match opened {
            Ok(output) if output.succeeded => None,
            Ok(output) if unknown_request(&output) => {
                forget_opening(pair.id).await?;
                return Ok(Err((PairProblem::Agent, None)));
            }
            Ok(output) => Some(output.last_line().to_owned()),
            Err(error) => {
                tracing::warn!(pair = pair.id, %error, "a database server did not confirm its firewall");
                Some(format!("The connection to {} was lost.", database.name))
            }
        };
        if let Some(reason) = answer {
            // It may have opened before it failed.
            close_now(to, pair.id, app, database, kind).await?;
            return Ok(Err((PairProblem::Firewall, Some(reason))));
        }
        let reached = commands::capture(&*from.runner, &probe(kind, way.address)).await;
        close_now(to, pair.id, app, database, kind).await?;
        if reached.is_ok_and(|output| output.succeeded) {
            return Ok(Ok(if way.public {
                PairNetwork::Encrypted
            } else {
                PairNetwork::Private
            }));
        }
    }
    Ok(Err((PairProblem::Unreachable, None)))
}

/// Why the app server cannot use the program. A server that has just come has no version in the panel yet, so
/// it is asked.
async fn app_refusal(connection: &Connection, app: &mut Server, kind: DatabaseKind) -> laravel::Result<Option<String>> {
    if app.agent_version.is_none() {
        agent_updates::note_version(connection, app).await?;
    }
    Ok(database_programs::too_old(app, kind).or_else(|| {
        app.agent_version
            .is_none()
            .then(|| format!("{} did not say which agent it has. Try again.", app.name))
    }))
}

/// The private way between two servers, when there is one for certain: DigitalOcean says so, or a word does.
pub(super) async fn private_way(
    connections: [&Connection; 2],
    app: &mut Server,
    database: &mut Server,
) -> laravel::Result<Shared> {
    match same_network(app, database).await? {
        Network::Same(way) => Ok(Shared::Yes(way)),
        Network::Apart => Ok(Shared::No),
        Network::Unknown => Box::pin(pair_network::find(connections, app, database)).await,
    }
}

/// Whether DigitalOcean named the same network for both. Nothing while it has not named one of them.
pub fn shares_network(app: &Option<String>, database: &Option<String>) -> Option<bool> {
    Some(app.as_ref()? == database.as_ref()?)
}

/// What DigitalOcean says about the networks of the two.
enum Network {
    /// Both are in one, and these are their addresses in it.
    Same(Opening),
    Apart,
    /// Sokmo did not make both of them.
    Unknown,
}

/// Two networks of a region can use the same addresses, so the addresses alone prove nothing.
async fn same_network(app: &Server, database: &Server) -> laravel::Result<Network> {
    let mut networks = Vec::new();
    for server in [app, database] {
        let droplet = Droplet::for_server(server.id).await?;
        networks.push(droplet.and_then(|droplet| droplet.joined_network_id));
    }
    let addresses = app.private_ip_address.zip(database.private_ip_address);
    Ok(match (shares_network(&networks[0], &networks[1]), addresses) {
        (None, _) => Network::Unknown,
        (Some(true), Some((source, address))) if private_pair(source, address) => Network::Same(Opening {
            source,
            address,
            public: false,
        }),
        _ => Network::Apart,
    })
}

/// How an agent answers a request that it does not know.
const UNKNOWN_REQUEST: &str = "Invalid database request";

pub(super) fn unknown_request(output: &Captured) -> bool {
    output.lines.iter().any(|line| line.contains(UNKNOWN_REQUEST))
}

/// Opens the port. PostgreSQL takes a new address only with a restart, which nobody notices on a server
/// that keeps no database of a site yet. On any other one a person chooses the moment.
async fn open(
    connection: &Connection,
    server: &Server,
    kind: DatabaseKind,
    way: Opening,
) -> laravel::Result<laravel::Result<Captured>> {
    let command = firewall("open", kind, way)?;
    let first = commands::capture(&*connection.runner, &command).await;
    let waits = |output: &Captured| !output.succeeded && output.last_line().contains("Restart PostgreSQL");
    if !first.as_ref().is_ok_and(waits) || !is_unused(server).await? {
        return Ok(first);
    }
    let restarted = commands::require(connection, &postgres_restart()).await;
    if let Err(error) = restarted {
        tracing::warn!(server = server.id, %error, "could not restart PostgreSQL for a server pair");
        return Ok(first);
    }
    Ok(commands::capture(&*connection.runner, &command).await)
}

/// Whether no site has its database on a server.
async fn is_unused(server: &Server) -> laravel::Result<bool> {
    Ok(!Site::query()
        .filter(Site::database_server_id.eq(server.id))
        .exists()
        .await?)
}

/// Opens or closes the port of a database program for one address. An agent before 0.15.0 does not know
/// it, and refuses it before it changes anything.
fn firewall(operation: &str, kind: DatabaseKind, way: Opening) -> laravel::Result<RemoteCommand> {
    Ok(RemoteCommand {
        key: format!("database.{operation}"),
        display: format!("{operation} the firewall for the app server"),
        script: format!("{} db remote", sokmo_engine::agent::HELPER),
        stdin: Some(serde_json::to_vec(&json!({
            "operation": operation,
            "kind": kind.key(),
            "source": way.source,
            "address": way.address,
            "public": way.public,
        }))?),
        timeout: Duration::from_secs(60),
    })
}

/// Whether a site on the app server keeps its data on the database server.
pub async fn in_use(app: u64, database: u64) -> laravel::Result<bool> {
    Site::query()
        .filter(Site::server_id.eq(app) & Site::database_server_id.eq(database))
        .exists()
        .await
}

async fn close(
    remote: &dyn Remote,
    id: u64,
    app: &Server,
    database: &Server,
    kind: DatabaseKind,
) -> laravel::Result<()> {
    let connection = remote.connect(database).await?;
    close_now(&connection, id, app, database, kind).await
}

/// Closes what the test opened. A site that uses it by then keeps it. What does not close is tried again
/// every minute.
async fn close_now(
    connection: &Connection,
    id: u64,
    app: &Server,
    database: &Server,
    kind: DatabaseKind,
) -> laravel::Result<()> {
    let Some(way) = ServerPair::find_or_fail(id).await?.opening else {
        return Ok(());
    };
    if !in_use(app.id, database.id).await? {
        let closed = commands::capture(&*connection.runner, &firewall("close", kind, *way)?).await;
        if !closed.is_ok_and(|output| output.succeeded) {
            tracing::warn!(pair = id, "the firewall of a database server did not close");
            return Ok(());
        }
    }
    forget_opening(id).await
}

async fn forget_opening(id: u64) -> laravel::Result<()> {
    update!(ServerPair::query().filter(ServerPair::id.eq(id)) {
        opening: None::<Json<Opening>>,
    })
    .await?;
    Ok(())
}

async fn claim(expected: &ServerPair) -> laravel::Result<bool> {
    db::transaction(async |_| {
        let mut pair = ServerPair::query().lock_for_update().find_or_fail(expected.id).await?;
        if pair.at_work() || pair.needs_test() != expected.needs_test() {
            return Ok(false);
        }
        let claimed_until = Some(laravel::now().timestamp().plus(CLAIM_MINUTES.minutes()));
        if pair.needs_test() {
            update!(pair {
                state: PairState::Testing,
                claimed_until
            })
            .await?;
        } else {
            update!(pair { claimed_until }).await?;
        }
        Ok(true)
    })
    .await
}

async fn release(id: u64) -> laravel::Result<()> {
    update!(ServerPair::query().filter(ServerPair::id.eq(id)) {
        claimed_until: None::<Timestamp>,
    })
    .await?;
    Ok(())
}

async fn connected(pair: &ServerPair, database: &Server, network: PairNetwork) -> laravel::Result<Option<Span>> {
    db::transaction(async |_| {
        update!(ServerPair::query().filter(ServerPair::id.eq(pair.id)) {
            state: PairState::Connected,
            network: Some(network),
            problem: None::<PairProblem>,
            detail: None::<String>,
            tested_at: Some(laravel::now().timestamp()),
        })
        .await?;
        record(pair, database, "succeeded", json!({ "network": network })).await
    })
    .await?;
    Ok(None)
}

async fn fail(
    pair: &ServerPair,
    database: &Server,
    problem: PairProblem,
    detail: Option<String>,
) -> laravel::Result<Option<Span>> {
    db::transaction(async |_| {
        update!(ServerPair::query().filter(ServerPair::id.eq(pair.id)) {
            state: PairState::Failed,
            network: None::<PairNetwork>,
            problem: Some(problem),
            detail,
            tested_at: Some(laravel::now().timestamp()),
        })
        .await?;
        record(pair, database, "failed", json!({ "problem": problem })).await
    })
    .await?;
    Ok(None)
}

async fn record(
    pair: &ServerPair,
    database: &Server,
    result: &str,
    mut meta: serde_json::Value,
) -> laravel::Result<()> {
    meta["server_id"] = json!(database.id);
    create!(AuditLog {
        team_id: pair.team_id,
        actor_type: ActorType::Sokmo,
        actor_name: "Sokmo",
        action: ACTION,
        target: &database.name,
        result,
        meta: Some(meta),
    })
    .await?;
    Ok(())
}

/// Why a server of a pair cannot leave the panel yet. The panel is the only one that closes the firewall
/// again, so it does that first, but not for ever.
pub(super) async fn keeps(server: &Server) -> laravel::Result<Option<&'static str>> {
    let Some(pair) = ServerPair::of(server.id).await? else {
        return Ok(None);
    };
    if server.unreachable_since().is_some() {
        return Ok(None);
    }
    if pair.at_work() {
        return Ok(Some(
            "Sokmo is testing the connection of this server right now. Wait a minute, then remove it.",
        ));
    }
    let recent = laravel::now().minus(CLOSING_MINUTES.minutes()).timestamp();
    let closing = pair.opening.is_some() && pair.tested_at.is_some_and(|tested| tested > recent);
    Ok((closing && pair.app_server_id == server.id)
        .then_some("Sokmo is closing the firewall that it opened for this server. Wait a minute, then remove it."))
}
