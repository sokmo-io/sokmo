//! An app server and a database server made in one step: ordering them, and how far they are.

use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;
use sokmo_engine::database::DatabaseKind;

use crate::actions::droplets::STALLED_MINUTES;
use crate::actions::server_pairs::{self, NewHalf, NewPair};
use crate::http::resources::{MetricsSnapshot, ServerReading};
use crate::models::{
    ConnectToken, DigitaloceanAccountPolicy, Droplet, DropletProblem, DropletState, PairNetwork, PairProblem,
    PairState, ProgramState, Project, ProvisionStep, Server, ServerDatabase, ServerPair, ServerPairPolicy,
    ServerStatus, Site, StepStatus, User, WebServer,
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
    #[serde(default)]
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
    /// DigitalOcean's code of its place, such as `fra1`.
    region: Option<String>,
    steps: Vec<MakingStep>,
    /// Why it stopped. The other server goes on.
    failure: Option<Failure>,
    /// It waits for a person, who has to look at its page.
    waits_for_you: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    reading: Option<ServerReading>,
}

#[derive(Serialize)]
struct MakingStep {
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
    fn message(self) -> &'static str {
        match self {
            Self::Database => "The database program could not be installed.",
            Self::Agent => {
                "The agent on the database server can’t test this yet. The first site you make tests the connection."
            }
            Self::Server => "Sokmo could not sign in to one of the servers.",
            Self::Firewall => "The database server did not open its firewall for the app server.",
            Self::Unreachable => {
                "The app server could not reach the database server, neither over the private network nor over the internet. Look for a firewall at DigitalOcean that covers these droplets."
            }
            Self::Panel => "Whoever started this may not manage servers any more. Try again to go on in your own name.",
        }
    }
}

/// The pairs of a project that are not connected yet, or that wait for their first site.
pub async fn making(project: &Project) -> laravel::Result<Vec<MakingPair>> {
    let servers = Server::query()
        .filter(Server::project_id.eq(project.id) & Server::team_id.eq(project.team_id))
        .select_column(Server::id);
    let pairs = ServerPair::query()
        .filter(ServerPair::team_id.eq(project.team_id) & ServerPair::app_server_id.is_in(servers))
        .order_by(ServerPair::id)
        .get()
        .await?;
    if pairs.is_empty() {
        return Ok(Vec::new());
    }
    let has_sites = Site::query().filter(Site::project_id.eq(project.id)).exists().await?;
    let mut shown = Vec::new();
    for pair in pairs {
        if (has_sites && pair.state == PairState::Connected)
            || server_pairs::in_use(pair.app_server_id, pair.database_server_id).await?
        {
            continue;
        }
        shown.push(MakingPair::of(pair).await?);
    }
    Ok(shown)
}

impl MakingPair {
    async fn of(pair: ServerPair) -> laravel::Result<Self> {
        let kind = pair.program();
        let added = ServerDatabase::on(pair.database_server_id).await?;
        let (app, app_network) = MakingServer::of(pair.app_server_id).await?;
        let (mut database, database_network) = MakingServer::of(pair.database_server_id).await?;
        if kind != DatabaseKind::Postgresql {
            let state = added
                .as_ref()
                .filter(|added| added.program() == kind)
                .map(|added| added.state);
            database.steps.push(MakingStep {
                label: format!("Install {} {}", kind.name(), pair.database_version),
                status: match state {
                    Some(ProgramState::Ready) => StepStatus::Ok,
                    Some(ProgramState::Installing) => StepStatus::Running,
                    Some(ProgramState::Failed) => StepStatus::Failed,
                    None => StepStatus::Pending,
                },
                started_at: added.as_ref().and_then(|added| added.sent_at),
                duration_ms: added
                    .as_ref()
                    .and_then(|added| lasted(added.sent_at, added.finished_at)),
            });
        }
        Ok(Self {
            id: pair.public_id,
            state: pair.state,
            problem: pair.problem,
            message: pair.problem.map(PairProblem::message),
            detail: pair.detail,
            network: pair.network,
            shares_network: server_pairs::shares_network(&app_network, &database_network),
            open: pair.opening.is_some(),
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
    async fn of(id: u64) -> laravel::Result<(Self, Option<String>)> {
        let server = Server::find_or_fail(id).await?;
        let droplet = Droplet::for_server(id).await?;
        let rows = ProvisionStep::query()
            .filter(ProvisionStep::server_id.eq(id))
            .order_by(ProvisionStep::position)
            .get()
            .await?;
        let reported = ConnectToken::for_server(id)
            .await?
            .is_some_and(|token| token.report.is_some());
        let waiting = server.status == ServerStatus::Waiting;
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
        let reading = match server.status {
            ServerStatus::Ready => MetricsSnapshot::latest(id).await?.as_ref().map(ServerReading::from),
            _ => None,
        };
        let network = droplet.as_ref().and_then(|droplet| droplet.joined_network_id.clone());
        let region = droplet.as_ref().map(|droplet| droplet.region.clone());
        let server = Self {
            region,
            failure: Failure::of(&server, droplet),
            waits_for_you: waiting && (reported || stalled),
            id: server.public_id,
            name: server.name,
            status: server.status,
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
        DropletState::Failed => {
            usize::from(droplet.droplet_id.is_some() || droplet.problem == Some(DropletProblem::Gone))
        }
    };
    let made = droplet.made_at.or(droplet.active_at);
    [
        ("Create the droplet", droplet.sent_at, made),
        ("Start the droplet", made, droplet.active_at),
        ("Check the droplet", droplet.active_at, began),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (label, from, to))| {
        let status = match index.cmp(&current) {
            std::cmp::Ordering::Less => StepStatus::Ok,
            std::cmp::Ordering::Greater => StepStatus::Pending,
            std::cmp::Ordering::Equal if droplet.state == DropletState::Failed => StepStatus::Failed,
            std::cmp::Ordering::Equal => StepStatus::Running,
        };
        MakingStep {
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
    let role = server.role.provisioning();
    if rows.is_empty() {
        let status = match server.status {
            ServerStatus::Ready => StepStatus::Ok,
            _ => StepStatus::Pending,
        };
        return role
            .steps(server.web_server.engine())
            .into_iter()
            .filter(|(key, _)| role.needs(key))
            .map(|(_, label)| MakingStep {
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
            label: row.label,
            started_at: row.started_at.filter(|_| row.status == StepStatus::Running),
            duration_ms: row.duration_ms.map(i64::from),
            status: row.status,
        })
        .collect()
}

impl Failure {
    fn of(server: &Server, droplet: Option<Droplet>) -> Option<Self> {
        let url = droplet.as_ref().map(Droplet::url);
        if server.status == ServerStatus::Failed {
            return Some(Self {
                part: FailedPart::Setup,
                message: "The setup of this server stopped.".to_owned(),
                detail: server.provision_error.clone(),
                may_still_run: true,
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
            detail: droplet.detail,
            url,
            scopes: problem.needs_token().then_some(SCOPES),
        })
    }
}
