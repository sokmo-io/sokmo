//! An app server and a database server that belong together: ordering both, or connecting two that somebody
//! has already, and how far they are.

use std::net::IpAddr;

use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;
use sokmo_engine::database::DatabaseKind;

use crate::actions::droplets::STALLED_MINUTES;
use crate::actions::found_programs::{self, FoundRow};
use crate::actions::server_pairs::{self, NewHalf, NewPair};
use crate::actions::sokmo_before::BeforeDetail;
use crate::actions::{connect, own_pairs};
use crate::http::handlers::servers::SETUP_REASON_HIDDEN;
use crate::http::resources::{MetricsSnapshot, ServerReading};
use crate::models::{
    ConnectToken, DigitaloceanAccountPolicy, Droplet, DropletProblem, DropletState, POSTGRES_DEFAULT, PairNetwork,
    PairProblem, PairState, ProgramState, Project, Provider, ProvisionStep, Server, ServerDatabase, ServerPair,
    ServerPairPolicy, ServerPolicy, ServerRole, ServerStatus, Site, StepStatus, User, WebServer,
};
use crate::services::digitalocean::SCOPES;

#[laravel::input]
pub struct Half {
    #[validate(required, max_length(63), regex(r"\A[a-z0-9]([a-z0-9-]*[a-z0-9])?\z").message("Use lowercase letters, digits and dashes, like app-1."))]
    pub name: String,
    #[validate(required, max_length(100))]
    pub size: String,
    #[validate(required, max_length(30))]
    pub price_monthly: String,
}

impl From<Half> for NewHalf {
    fn from(half: Half) -> Self {
        Self {
            name: half.name,
            size: half.size,
            price_monthly: half.price_monthly,
        }
    }
}

#[laravel::input]
#[validate(authorize(DigitaloceanAccountPolicy::manage))]
pub struct PairOrder {
    pub attempt: Uuid,
    pub project_id: Option<Uuid>,
    #[validate(required, max_length(40))]
    pub region: String,
    #[validate(required, max_length(100))]
    pub image: String,
    #[validate(not_one_of([WebServer::Unknown]))]
    #[serde(default = "WebServer::suggested")]
    pub web_server: WebServer,
    #[validate(required, max_length(16))]
    pub database_kind: String,
    #[validate(required, max_length(16))]
    pub database_version: String,
    pub app: Half,
    pub database: Half,
}

/// Both servers show on the page of their project from now on.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<PairOrder>,
) -> laravel::Result<Redirect> {
    let server = Box::pin(server_pairs::create(
        &user,
        NewPair {
            attempt: input.attempt,
            project_id: input.project_id,
            region: input.region,
            image: input.image,
            web_server: input.web_server,
            database_kind: input.database_kind,
            database_version: input.database_version,
            app: input.app.into(),
            database: input.database.into(),
        },
    ))
    .await?;
    let project = Project::find_or_fail(server.project_id).await?;

    Ok(redirect!(super::projects::show, &project))
}

/// Two servers that somebody has already. Each new one has a name, and one in Sokmo its ID.
pub mod own {
    use laravel::validation::invalid;

    use super::*;
    use crate::actions::own_pairs::{self, NewOwnPair, OwnHalf};

    #[laravel::input]
    pub struct Half {
        #[validate(max_length(63), regex(r"\A[a-z0-9]([a-z0-9-]*[a-z0-9])?\z").message("Use lowercase letters, digits and dashes, like app-1."))]
        pub name: Option<String>,
        pub server_id: Option<Uuid>,
    }

    #[laravel::input]
    #[validate(authorize(ServerPolicy::create))]
    pub struct OwnPair {
        /// Only a form for new servers needs it: two that are in Sokmo already can be connected once.
        pub attempt: Option<Uuid>,
        pub project_id: Option<Uuid>,
        #[validate(not_one_of([WebServer::Unknown]))]
        #[serde(default = "WebServer::suggested")]
        pub web_server: WebServer,
        #[validate(max_length(16))]
        pub database_kind: Option<String>,
        #[validate(max_length(16))]
        pub database_version: Option<String>,
        pub app: Half,
        pub database: Half,
    }

    /// A server in Sokmo that can be half of a new pair.
    #[derive(Serialize)]
    pub struct Choice {
        id: Uuid,
        name: String,
        project_id: Uuid,
        /// It keeps databases and nothing else, so it is no app server.
        keeps: bool,
        provider: Provider,
        region: Option<String>,
        ip_address: IpAddr,
        /// Used and total bytes, from the last measurement.
        memory: Option<(i64, i64)>,
        storage: Option<(i64, i64)>,
        web_server: WebServer,
        sites: u64,
        program: DatabaseKind,
        version: String,
    }

    pub async fn choices(team_id: u64) -> laravel::Result<Vec<Choice>> {
        let servers = own_pairs::free(team_id).await?;
        let programs = Server::programs_of(&servers).await?;
        Ok(servers
            .into_iter()
            .map(|server| {
                let (program, version) = own_pairs::program_of(&server, programs.get(&server.id));
                let reading = server.latest_metric.as_ref();
                Choice {
                    memory: reading.and_then(|metric| metric.mem_used_bytes.zip(metric.mem_total_bytes)),
                    storage: reading.and_then(|metric| metric.disk_bytes()),
                    id: server.public_id,
                    project_id: server.project.public_id,
                    keeps: server.role == ServerRole::Database,
                    provider: server.provider.clone(),
                    ip_address: server.ip_address,
                    web_server: server.web_server,
                    sites: server.sites.count(),
                    region: server.region,
                    name: server.name,
                    program,
                    version,
                }
            })
            .collect())
    }

    #[derive(Serialize)]
    struct Made {
        project_id: Uuid,
        commands: Vec<connect::Command>,
    }

    /// Answers with the commands, which Sokmo never shows again. Without one the two are in Sokmo already,
    /// and the test between them starts now.
    pub async fn store(
        Authenticated(user): Authenticated<User>,
        Valid(input): Valid<OwnPair>,
    ) -> laravel::Result<Response> {
        let half = |half: Half| half.server_id.map(OwnHalf::InSokmo).or(half.name.map(OwnHalf::New));
        let Some(app) = half(input.app) else {
            invalid!("app.name" => "Give the server a name.");
        };
        let Some(database) = half(input.database) else {
            invalid!("database.name" => "Give the server a name.");
        };
        let made = Box::pin(own_pairs::create(
            &user,
            NewOwnPair {
                attempt: input.attempt.unwrap_or_else(laravel::str::uuid),
                project_id: input.project_id,
                web_server: input.web_server,
                program: input.database_kind.zip(input.database_version),
                app,
                database,
            },
        ))
        .await?;
        Ok(Json(Made {
            project_id: made.project,
            commands: made.commands,
        })
        .with_header("cache-control", "no-store"))
    }
}

pub mod connections {
    use super::*;

    /// Tries the connection between the two again.
    pub async fn store(Authenticated(user): Authenticated<User>, pair: ServerPair) -> laravel::Result<Redirect> {
        user.authorize(ServerPairPolicy::connect, &pair).await?;
        Box::pin(server_pairs::retry(&user, &pair)).await?;

        Ok(Redirect::back())
    }
}

/// Two servers on their way, for the page of their project.
#[derive(Serialize)]
pub struct MakingPair {
    id: Uuid,
    state: PairState,
    problem: Option<PairProblem>,
    /// What went wrong between the two, and what to do.
    message: Option<&'static str>,
    detail: Option<String>,
    network: Option<PairNetwork>,
    /// Whether DigitalOcean put both in one private network, once it has said so.
    shares_network: Option<bool>,
    /// The firewall is open for the test right now, or still.
    open: bool,
    /// Sokmo lost the database server during the installation, and waits for it.
    unclear: bool,
    /// Another test may find a private network by now.
    can_test_again: bool,
    kind: DatabaseKind,
    version: String,
    app: MakingServer,
    database: MakingServer,
}

#[derive(Serialize)]
struct MakingServer {
    id: Uuid,
    name: String,
    status: ServerStatus,
    web_server: WebServer,
    /// Its provider's code of its place, such as `fra1`.
    region: Option<String>,
    steps: Vec<MakingStep>,
    /// Why it stopped. The other server goes on.
    failure: Option<Failure>,
    /// It waits for a person, who has to look at its page.
    waits_for_you: bool,
    /// Sokmo ordered it at DigitalOcean.
    droplet: bool,
    provider: Provider,
    ip_address: IpAddr,
    ssh_port: i32,
    size_label: String,
    os_version: Option<String>,
    /// Sites that run on it, which stay as they are.
    sites: u64,
    /// Its command and what it answered, for a server that Sokmo did not order.
    #[serde(skip_serializing_if = "Option::is_none")]
    connection: Option<MakingConnection>,
    /// What ran there before Sokmo, when a person has to say what happens to it.
    #[serde(skip_serializing_if = "Option::is_none")]
    question: Option<Question>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reading: Option<ServerReading>,
}

#[derive(Serialize)]
struct MakingConnection {
    expires_at: Timestamp,
    /// It still works, and nobody ran it to the end.
    active: bool,
    /// The machine has answered.
    reported: bool,
    checks: Vec<(&'static str, StepStatus)>,
    failures: Vec<String>,
}

impl From<ConnectToken> for MakingConnection {
    fn from(token: ConnectToken) -> Self {
        Self {
            expires_at: token.expires_at,
            active: token.used_at.is_none() && token.expires_at > laravel::now().timestamp(),
            reported: token.report.is_some(),
            checks: token.checks(),
            failures: token.failures(),
        }
    }
}

#[derive(Serialize)]
struct Question {
    /// It was in Sokmo before. That is the first thing to answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    before: Option<BeforeDetail>,
    programs: Vec<FoundRow>,
    /// PostgreSQL takes the place of the MySQL that this server was to get.
    postgresql: Option<i16>,
    /// The port of an old database, which the app server can go on using.
    #[serde(skip_serializing_if = "Option::is_none")]
    keep: Option<Keep>,
}

#[derive(Serialize)]
struct Keep {
    ports: Vec<u16>,
    app: String,
    /// The firewall needs the address of the app server, which its command tells.
    known: bool,
}

impl Question {
    async fn of(server: &Server) -> laravel::Result<Self> {
        let programs = server.found_rows();
        let ports = found_programs::old_database_ports(&programs);
        let app = own_pairs::app_of(server).await?;
        Ok(Self {
            before: server.before().await?,
            postgresql: own_pairs::cannot_have_mysql(server).await?.map(|_| POSTGRES_DEFAULT),
            keep: app.filter(|_| !ports.is_empty()).map(|app| Keep {
                ports,
                known: !app.ip_address.is_unspecified(),
                app: app.name,
            }),
            programs,
        })
    }
}

#[derive(Serialize)]
struct MakingStep {
    key: String,
    label: String,
    status: StepStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    started_at: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<i64>,
}

#[derive(Serialize)]
struct Failure {
    /// What to try again.
    part: FailedPart,
    message: String,
    /// In the words of DigitalOcean or of the server.
    detail: Option<String>,
    /// DigitalOcean may bill for a droplet.
    may_still_run: bool,
    /// The number of the droplet at `url` that only looks like this server, so a person says what it is.
    similar: Option<i64>,
    url: Option<String>,
    /// What a new token needs, when only a new token helps.
    scopes: Option<[&'static str; SCOPES.len()]>,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum FailedPart {
    Droplet,
    Setup,
}

impl PairProblem {
    fn message(self, droplets: bool) -> &'static str {
        match self {
            Self::Database => "The database program could not be installed.",
            Self::Agent => {
                "The agent on the database server can’t test this yet. The first site you make tests the connection."
            }
            Self::AppAgent => "Check the agent on the app server first.",
            Self::Server => "Sokmo could not sign in to one of the servers.",
            Self::Firewall => "The database server did not open its firewall for the app server.",
            Self::Unreachable if !droplets => {
                "The app server could not reach the database server, neither over a private network nor over the internet. Look for a firewall at your provider that covers these servers."
            }
            Self::Unreachable => {
                "The app server could not reach the database server, neither over the private network nor over the internet. Look for a firewall at DigitalOcean that covers these droplets."
            }
            Self::Panel => "Whoever started this may not manage servers any more. Try again to go on in your own name.",
            Self::Unknown => "Sokmo cannot read what went wrong. Update Sokmo to check the connection.",
        }
    }
}

/// The pairs of a project that are not connected yet, or that wait for their first site.
pub async fn making(project: &Project, may_manage: bool) -> laravel::Result<Vec<MakingPair>> {
    let servers = Server::query()
        .filter(Server::project_id.eq(project.id) & Server::team_id.eq(project.team_id))
        .filter(Server::known_names())
        .select_column(Server::id);
    let pairs = ServerPair::query()
        .filter(ServerPair::team_id.eq(project.team_id) & ServerPair::app_server_id.is_in(servers))
        .filter(ServerPair::database_server_id.is_in(Server::known_ids()))
        .order_by(ServerPair::id)
        .get()
        .await?;
    if pairs.is_empty() {
        return Ok(Vec::new());
    }
    let has_sites = Site::query().filter(Site::project_id.eq(project.id)).exists().await?;
    let mut shown = Vec::new();
    for pair in pairs {
        if pair.known()
            && ((has_sites && pair.state == PairState::Connected)
                || server_pairs::in_use(pair.app_server_id, pair.database_server_id).await?)
        {
            continue;
        }
        shown.push(MakingPair::of(pair, may_manage).await?);
    }
    Ok(shown)
}

impl MakingPair {
    async fn of(pair: ServerPair, may_manage: bool) -> laravel::Result<Self> {
        let kind = pair.program();
        let added = ServerDatabase::on(pair.database_server_id).await?;
        let (app, app_network) = MakingServer::of(pair.app_server_id, may_manage).await?;
        let (mut database, database_network) = MakingServer::of(pair.database_server_id, may_manage).await?;
        let droplets = app.droplet && database.droplet;
        let unclear = added
            .as_ref()
            .is_some_and(|added| added.program() == kind && added.state == ProgramState::Unclear);
        if kind != DatabaseKind::Postgresql {
            let added = added.as_ref().filter(|added| added.program() == kind);
            let state = added.map(|added| added.state);
            database.steps.push(MakingStep {
                key: kind.key().to_owned(),
                label: format!("Install {} {}", kind.name(), pair.database_version),
                status: match state {
                    Some(ProgramState::Unknown) => StepStatus::Unknown,
                    Some(ProgramState::Ready) => StepStatus::Ok,
                    Some(ProgramState::Installing) => StepStatus::Running,
                    Some(ProgramState::Failed) => StepStatus::Failed,
                    // Nothing runs that the panel knows of.
                    Some(ProgramState::Unclear) | None => StepStatus::Pending,
                },
                started_at: added.filter(|_| !unclear).and_then(|added| added.sent_at),
                duration_ms: added.and_then(|added| lasted(added.sent_at, added.finished_at)),
            });
        }
        Ok(Self {
            id: pair.public_id,
            state: pair.state,
            problem: pair.problem,
            message: pair.problem.map(|problem| problem.message(droplets)),
            can_test_again: server_pairs::can_test_again(&pair, false),
            detail: pair.detail,
            network: pair.network,
            shares_network: server_pairs::shares_network(&app_network, &database_network),
            open: pair.opening.is_some(),
            unclear,
            kind,
            version: pair.database_version,
            app,
            database,
        })
    }
}

fn lasted(from: Option<Timestamp>, to: Option<Timestamp>) -> Option<i64> {
    from.zip(to)
        .map(|(from, to)| (to.as_millisecond() - from.as_millisecond()).max(0))
}

impl MakingServer {
    /// The server, and the private network that its droplet is in.
    async fn of(id: u64, may_manage: bool) -> laravel::Result<(Self, Option<String>)> {
        let server = Server::find_or_fail(id).await?;
        let droplet = Droplet::for_server(id).await?;
        let rows = ProvisionStep::query()
            .filter(ProvisionStep::server_id.eq(id))
            .order_by(ProvisionStep::position)
            .get()
            .await?;
        let token = ConnectToken::for_server(id).await?;
        let reported = token.as_ref().is_some_and(|token| token.report.is_some());
        let question = if server.known_status() == ServerStatus::Waiting && server.needs_an_answer() {
            Some(Question::of(&server).await?)
        } else {
            None
        };
        let waiting = server.known_status() == ServerStatus::Waiting;
        let stalled = droplet.as_ref().is_some_and(|droplet| {
            let since = laravel::now().minus(STALLED_MINUTES.minutes()).timestamp();
            matches!(droplet.state, DropletState::Created | DropletState::Active)
                && droplet.sent_at.is_some_and(|sent| sent < since)
        });
        let began = rows.iter().filter_map(|row| row.started_at).min();
        let mut steps = droplet
            .as_ref()
            .map(|droplet| droplet_steps(droplet, !waiting, began))
            .unwrap_or_default();
        steps.extend(setup_steps(&server, rows));
        let reading = match server.known_status() {
            ServerStatus::Ready => MetricsSnapshot::latest(id).await?.as_ref().map(ServerReading::from),
            _ => None,
        };
        let network = droplet.as_ref().and_then(|droplet| droplet.joined_network_id.clone());
        let region = droplet
            .as_ref()
            .map(|droplet| droplet.region.clone())
            .or(server.region.clone());
        let server = Self {
            region,
            connection: token.filter(|_| droplet.is_none()).map(MakingConnection::from),
            droplet: droplet.is_some(),
            question,
            sites: Site::query().filter(Site::server_id.eq(id)).count().await?,
            status: server.known_status(),
            provider: server.provider.clone(),
            ip_address: server.ip_address,
            ssh_port: server.ssh_port,
            size_label: server.size_label.clone(),
            os_version: server.os_version.clone(),
            failure: Failure::of(&server, droplet, may_manage),
            waits_for_you: waiting && (reported || stalled),
            id: server.public_id,
            name: server.name,
            web_server: server.web_server,
            steps,
            reading,
        };
        Ok((server, network))
    }
}

/// The three steps before a droplet is a server like any other.
fn droplet_steps(droplet: &Droplet, connected: bool, began: Option<Timestamp>) -> Vec<MakingStep> {
    let current = match droplet.state {
        _ if connected => 3,
        DropletState::Queued | DropletState::Checking | DropletState::Asking => 0,
        DropletState::Created => 1,
        DropletState::Active => 2,
        DropletState::Failed => usize::from(droplet.is_named() || droplet.problem == Some(DropletProblem::Gone)),
    };
    let made = droplet.made_at.or(droplet.active_at);
    [
        ("create", "Create the droplet", droplet.sent_at, made),
        ("start", "Start the droplet", made, droplet.active_at),
        ("check", "Check the droplet", droplet.active_at, began),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (key, label, from, to))| {
        let status = match index.cmp(&current) {
            std::cmp::Ordering::Less => StepStatus::Ok,
            std::cmp::Ordering::Greater => StepStatus::Pending,
            std::cmp::Ordering::Equal if droplet.state == DropletState::Failed => StepStatus::Failed,
            std::cmp::Ordering::Equal => StepStatus::Running,
        };
        MakingStep {
            key: key.to_owned(),
            label: label.to_owned(),
            started_at: from.filter(|_| status == StepStatus::Running),
            duration_ms: lasted(from, to).filter(|_| status == StepStatus::Ok),
            status,
        }
    })
    .collect()
}

/// The steps of its own setup that count for its role.
fn setup_steps(server: &Server, rows: Vec<ProvisionStep>) -> Vec<MakingStep> {
    let (Ok(role), Ok(web)) = (server.role.provisioning(), server.web_server.engine()) else {
        return Vec::new();
    };
    if rows.is_empty() {
        let status = match server.known_status() {
            ServerStatus::Ready => StepStatus::Ok,
            _ => StepStatus::Pending,
        };
        return role
            .steps(web)
            .into_iter()
            .filter(|(key, _)| role.needs(key))
            .map(|(key, label)| MakingStep {
                key: key.to_owned(),
                label: label.to_owned(),
                status,
                started_at: None,
                duration_ms: None,
            })
            .collect();
    }
    rows.into_iter()
        .filter(|row| row.status != StepStatus::Skipped)
        .map(|row| MakingStep {
            key: row.key,
            label: row.label,
            started_at: row.started_at.filter(|_| row.status == StepStatus::Running),
            duration_ms: row.duration_ms.map(i64::from),
            status: row.status,
        })
        .collect()
}

impl Failure {
    fn of(server: &Server, droplet: Option<Droplet>, may_manage: bool) -> Option<Self> {
        let hidden = |reason: String| {
            if may_manage {
                reason
            } else {
                SETUP_REASON_HIDDEN.to_owned()
            }
        };
        let url = droplet.as_ref().map(Droplet::url);
        if server.known_status() == ServerStatus::Failed {
            return Some(Self {
                part: FailedPart::Setup,
                message: "The setup of this server stopped.".to_owned(),
                detail: server.provision_error.clone().map(hidden),
                may_still_run: true,
                similar: None,
                url,
                scopes: None,
            });
        }
        let droplet = droplet.filter(|droplet| droplet.state == DropletState::Failed)?;
        let problem = droplet.problem?;
        Some(Self {
            part: FailedPart::Droplet,
            message: problem.message().to_owned(),
            may_still_run: droplet.may_still_run(),
            similar: droplet.similar(),
            detail: droplet.detail,
            url,
            scopes: problem.needs_token().then_some(SCOPES),
        })
    }
}
