use std::collections::{BTreeSet, HashMap};
use std::slice::from_mut;
use std::sync::Arc;

use laravel::db;
use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::model::update;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::validation::{Sometimes, invalid};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::OnceCell;

use crate::actions::browser_values;
use crate::actions::database_answers::SiteDatabaseStopped;
use crate::actions::database_programs::{NewProgram, Refusals, guest_refusals};
use crate::actions::environments::PlainSettings;
use crate::actions::health::Unchecked;
use crate::actions::horizon::{self, HorizonChoice, HorizonNow};
use crate::actions::log_channels::AppOutput;
use crate::actions::php_extensions::SiteExtensions;
use crate::actions::php_settings::PhpValues;
use crate::actions::php_usage::PhpLimit;
use crate::actions::server_removal::{self, LoginElsewhere};
use crate::actions::server_visitors::{self, Wish};
use crate::actions::site_arrival::SiteArrival;
use crate::actions::site_data::Seen;
use crate::actions::site_domains::refuse_busy;
use crate::actions::site_look::WhereItStops;
use crate::actions::site_redis::Offer;
pub use crate::actions::sites::NewSite;
use crate::actions::sites::{check_hostnames, check_name, check_port};
use crate::actions::what_changed::WhatChanged;
use crate::actions::{
    app_readings, build_memory, deploy_changes, failed_builds, php_versions, projects, restores, server_builds,
    server_composers, site_changes, site_data, site_protection, sites, status_pages,
};
use crate::http::answers::{AnswerTimes, Range};
use crate::http::changes::Changes;
use crate::http::checks::{self, PulseStrip};
use crate::http::daily;
use crate::http::first_deploy::BeforeFirstDeploy;
use crate::http::fleet_map::went_down_after_deploy;
use crate::http::handlers::deployments::step_timeline;
use crate::http::handlers::projects::ProjectFilter;
use crate::http::handlers::server_visitors::SiteOption;
use crate::http::handlers::site_backups::SiteBackups;
use crate::http::handlers::site_builds::{BuildComposer, SiteBuildSettings};
use crate::http::handlers::site_database_passwords::PasswordChange;
use crate::http::handlers::site_database_people::DatabaseLogins;
use crate::http::handlers::site_domains::SiteDomains;
use crate::http::handlers::site_php::SitePhp;
use crate::http::handlers::site_redis::{RedisChangeRow, RedisNow, SiteRedisPage};
use crate::http::handlers::site_ssh_keys::SshAccess;
use crate::http::outages::OutageRow;
use crate::http::php_sites::{PhpChoices, PhpFilter, PhpQuery};
use crate::http::resources::{DatabaseCopy, METRICS_FRESH_SECONDS, OtherCopies, ProjectRef, PulseCheck, SiteDetail};
use crate::http::server_programs::{DatabaseHost, SetupDatabase};
use crate::http::site_protection::SiteProtection;
use crate::jobs::SetUpSite;
use crate::models::{
    AuditLog, Daemon, DaemonKind, Deployment, DeploymentStatus, DeploymentStep, GitHubApp, HealthCheck, KeptDatabase,
    OUT_OF_REACH, PULSE_LENGTH, Project, Runtime, Server, ServerComposer, ServerMetric, ServerPair, ServerStatus,
    SetupStatus, Site, SiteDatabaseLogin, SitePolicy, SiteStatus, StorageOption, Team, TeamRole, Trigger, User,
    VisitorAnswer, short_sha, shown_teams,
};
use crate::support::writes::boxed_transaction;

const DEPLOYMENTS_SHOWN: u64 = 20;

/// The name, domains, workers and queues of a site that exists (`PUT /sites/{site}`)...
#[laravel::input(fills = Site)]
#[validate(authorize(SitePolicy::update, route))]
pub struct SiteSettings {
    #[validate(required)]
    pub name: Sometimes<String>,
    #[fill(skip)]
    #[validate(between(1024, 65535))]
    pub port: Option<i32>,
    #[fill(skip)]
    pub project_id: Option<Uuid>,
    /// Other domains that serve the same app, such as `shop.example.net`. No wildcards...
    #[transform(lowercase)]
    #[validate(
        max_items(20),
        distinct,
        each(
            max_length(253),
            regex(r"\A([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}\z")
                .message("Enter each alias as a domain without https:// or a path, like shop.example.net.")
        )
    )]
    pub aliases: Sometimes<Vec<String>>,
    /// Redirect `www.<domain>` to the domain (or the apex to a `www.` domain)...
    pub www_redirect: Sometimes<bool>,
    /// How many queue worker processes run...
    #[validate(between(1, 8))]
    pub workers: Sometimes<i16>,
    /// The queues the workers take jobs from, in priority order (`--queue=high,default`)...
    #[validate(
        max_items(10),
        distinct,
        each(
            max_length(80),
            regex(r"\A[A-Za-z0-9][A-Za-z0-9._-]*\z")
                .message("Use letters, digits, dots, dashes and underscores, like high or emails.")
        )
    )]
    pub queues: Sometimes<Vec<String>>,
    /// Laravel Horizon in the place of the workers. See [`horizon`].
    pub horizon: Sometimes<bool>,
}

#[derive(Serialize)]
pub(crate) struct SiteRow {
    id: Uuid,
    name: String,
    domain: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    favicon_url: Option<String>,
    runtime: Runtime,
    project_id: Uuid,
    server_name: String,
    server_id: Uuid,
    repository: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    release_message: Option<String>,
    status: SiteStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    down_since: Option<Timestamp>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    after_deploy: bool,
    setup_failed: bool,
    /// It works on an older release: its last deploy failed or went back.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    deploy_failed: bool,
    /// Its queue workers stopped by themselves.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    worker_failed: bool,
    removing: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    removal_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    release_sha: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_deploy_at: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    response_ms: Option<i32>,
    /// The last check of a site that is not checked any more.
    #[serde(skip_serializing_if = "Option::is_none")]
    checked_at: Option<Timestamp>,
    /// Left out before the first health check.
    #[serde(skip_serializing_if = "Option::is_none")]
    pulse: Option<PulseStrip>,
    /// Which PHP values somebody changed. Only in a list of those sites.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    php_changed: Vec<String>,
    /// Visitors without a site see it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    default_site: bool,
}

/// A server that does not answer explains what is wrong with all of its sites.
#[derive(Serialize)]
struct UnreachableServer {
    id: Uuid,
    name: String,
    since: Timestamp,
}

#[derive(Serialize)]
struct SharedUser {
    /// A site that can lend it.
    id: Uuid,
    user: String,
    sites: Vec<SharingSite>,
}

#[derive(Serialize)]
struct SharingSite {
    name: String,
    domain: String,
}

#[derive(Serialize)]
struct ServerOption {
    databases: DatabaseHost,
    #[serde(skip_serializing_if = "Refusals::is_empty")]
    guest_refusals: Refusals,
    project_id: Uuid,
    role: crate::models::ServerRole,
    web_server: crate::models::WebServer,
    private_ip_address: Option<std::net::IpAddr>,
    /// The one it is connected to, or else the one that its newest site uses.
    #[serde(skip_serializing_if = "Option::is_none")]
    database_server_id: Option<Uuid>,
    taken_names: BTreeSet<String>,
    taken_slugs: Vec<String>,
    site_users: Vec<SharedUser>,
    /// Why a new site cannot have a user that is there already.
    #[serde(skip_serializing_if = "Option::is_none")]
    users_refusal: Option<String>,
    ip_address: std::net::IpAddr,
    id: Uuid,
    name: String,
    /// `provisioning`, `ready` or `failed`: a site on a server that is not ready waits for it...
    status: ServerStatus,
    sites: usize,
    unreachable: bool,
    /// When the newest reading was taken, also an old one.
    read_at: Option<Timestamp>,
    /// Only from a fresh reading: an old one says nothing about the room there is now.
    room: Option<Room>,
    /// Why it cannot run Laravel PHP sites now.
    #[serde(skip_serializing_if = "Option::is_none")]
    php_problem: Option<String>,
    /// It has as many Laravel PHP sites as its memory holds. One more is still allowed.
    #[serde(skip_serializing_if = "Option::is_none")]
    php_full: Option<String>,
    /// The PHP versions that its sites run already.
    php_versions: BTreeSet<String>,
    redis: Option<Offer>,
    /// Why it cannot build an app now.
    #[serde(skip_serializing_if = "Option::is_none")]
    build_problem: Option<String>,
    /// The same for an app with a frontend, which needs a newer agent.
    #[serde(skip_serializing_if = "Option::is_none")]
    frontend_refusal: Option<String>,
    /// It can build a frontend, and has too little memory for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    too_small: Option<String>,
    /// The same for Vue and Svelte, whose builds need more.
    #[serde(skip_serializing_if = "Option::is_none")]
    too_small_for_heavy: Option<String>,
    composer: Option<BuildComposer>,
}

#[derive(Serialize)]
struct Room {
    memory: Option<Free>,
    disk: Option<Free>,
}

#[derive(Serialize)]
struct Free {
    free_bytes: i64,
    used_percent: i16,
}

impl Room {
    fn of(metric: &ServerMetric) -> Self {
        let free = |bytes: Option<i64>, percent: Option<i16>| {
            let (free_bytes, used_percent) = bytes.zip(percent)?;
            Some(Free {
                free_bytes,
                used_percent,
            })
        };
        Self {
            memory: free(metric.mem_available_bytes, metric.mem_used_percent),
            disk: free(metric.disk_free_bytes(), metric.disk_used_percent()),
        }
    }
}

#[derive(Serialize)]
struct DeploymentRow {
    release_id: u64,
    id: Uuid,
    sha: String,
    message: String,
    trigger: Trigger,
    actor: String,
    status: DeploymentStatus,
    cause: Option<String>,
    findings: Option<laravel::db::Json<Vec<sokmo_engine::Finding>>>,
    restored_healthy: Option<bool>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    reached: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    build_stopped: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<i64>,
    /// When its release went live. Only on a deploy that worked.
    #[serde(skip_serializing_if = "Option::is_none")]
    live_at: Option<Timestamp>,
    created_at: Timestamp,
}

#[derive(Serialize)]
struct DaemonRow {
    kind: DaemonKind,
    unit_name: String,
    status: crate::models::DaemonStatus,
    last_run_at: Option<Timestamp>,
    last_run_failed: Option<bool>,
    checked_at: Option<Timestamp>,
    stopped_at: Option<Timestamp>,
}

fn watch_removal(session: &Session, site: &Site) {
    let key = format!("removing_sites_{}", site.team_id);
    let mut pending = session.get::<Vec<Uuid>>(&key).unwrap_or_default();
    if !pending.contains(&site.public_id) {
        pending.push(site.public_id);
        session.put(&key, pending);
    }
}

/// What a row of the list says that is not on the site itself, read together for all rows.
#[derive(db::FromRow)]
struct RowDetails {
    id: i64,
    project_id: Uuid,
    favicon_version: Option<String>,
    release_sha: Option<String>,
    release_message: Option<String>,
    /// Only the deploy that made the current release live.
    last_deploy_at: Option<Timestamp>,
    down_since: Option<Timestamp>,
    deploying: bool,
    deploy_failed: bool,
    worker_failed: bool,
    default_site: bool,
}

async fn row_details(sites: &[i64]) -> laravel::Result<HashMap<i64, RowDetails>> {
    if sites.is_empty() {
        return Ok(HashMap::new());
    }
    let rows: Vec<RowDetails> = db::query!(
        "SELECT sites.id, projects.public_id AS project_id, site_favicons.version AS favicon_version,
            releases.sha AS release_sha, releases.message AS release_message,
            live.created_at AS last_deploy_at, site_monitors.down_since,
            EXISTS (
                SELECT 1 FROM deployments
                WHERE deployments.site_id = sites.id AND deployments.status IN ('queued', 'running')
            ) AS deploying,
            COALESCE((
                SELECT status IN ('failed', 'rolled_back') AND NOT build_stopped
                    AND cause IS DISTINCT FROM {OUT_OF_REACH} FROM deployments
                WHERE site_id = sites.id ORDER BY created_at DESC, id DESC LIMIT 1
            ), false) AS deploy_failed,
            EXISTS (
                SELECT 1 FROM daemons WHERE site_id = sites.id AND kind = 'worker' AND status = 'failed'
            ) AS worker_failed,
            EXISTS (
                SELECT 1 FROM visitor_answers WHERE site_id = sites.id AND answer = 'site'
            ) AS default_site
         FROM sites
         JOIN projects ON projects.id = sites.project_id
         LEFT JOIN site_favicons ON site_favicons.site_id = sites.id
         LEFT JOIN releases ON releases.id = sites.current_release_id
         LEFT JOIN site_monitors ON site_monitors.site_id = sites.id AND sites.status = 'down'
         LEFT JOIN LATERAL (
            SELECT created_at FROM deployments
            WHERE release_id = sites.current_release_id AND status = 'succeeded'
            ORDER BY id DESC LIMIT 1
         ) AS live ON true
         WHERE sites.id IN ({...sites})"
    )
    .select_as()
    .await?;
    Ok(rows.into_iter().map(|row| (row.id, row)).collect())
}

/// The rows of these sites. A list of any length takes the same few queries.
pub(crate) async fn site_rows(sites: Vec<Site>, servers: &HashMap<u64, Server>) -> laravel::Result<Vec<SiteRow>> {
    let ids: Vec<i64> = sites.iter().map(|site| site.id.cast_signed()).collect();
    let mut details = row_details(&ids).await?;
    let mut strips = checks::strips(&ids).await?;
    let unchecked = match sites.first() {
        Some(site) => Unchecked::of_team(site.team_id).await?,
        None => Unchecked::default(),
    };
    // A site that was deleted since the first query has no details, and no row.
    Ok(sites
        .into_iter()
        .filter_map(|site| {
            let details = details.remove(&site.id.cast_signed())?;
            let server = servers.get(&site.server_id)?;
            let pulse = strips.remove(&site.id.cast_signed());
            let status = unchecked.status(site.id, site.status);
            Some(SiteRow {
                favicon_url: details.favicon_version.map(|version| site.favicon_path(&version)),
                id: site.public_id,
                project_id: details.project_id,
                removing: site.removing(),
                removal_error: site.removal_error,
                setup_failed: site.setup_status == SetupStatus::Failed,
                deploy_failed: details.deploy_failed,
                worker_failed: details.worker_failed,
                default_site: details.default_site,
                after_deploy: went_down_after_deploy(details.last_deploy_at, details.down_since),
                down_since: details.down_since,
                response_ms: pulse
                    .as_ref()
                    .and_then(PulseStrip::last_response_ms)
                    .filter(|_| status != SiteStatus::Unchecked),
                checked_at: unchecked.last_check(site.id, status),
                pulse,
                release_sha: details.release_sha.map(|sha| short_sha(&sha).to_owned()),
                release_message: details.release_message,
                server_id: server.public_id,
                server_name: server.name.clone(),
                repository: site.repository,
                last_deploy_at: details.last_deploy_at,
                name: site.name,
                domain: site.domain,
                runtime: site.runtime,
                status: status.with_deploy(details.deploying),
                php_changed: Vec::new(),
            })
        })
        .collect())
}

/// Whether to suggest projects: this many sites in the project every team starts with is a long list.
const MANY_SITES: i64 = 10;

/// For people who may move sites, until they close it.
async fn projects_hint(user: &User) -> laravel::Result<bool> {
    let (user_id, team_id) = (i64::try_from(user.id)?, i64::try_from(user.current_team_id)?);
    Ok(db::query!(
        "SELECT projects.id FROM team_user JOIN projects ON projects.team_id = team_user.team_id
         WHERE team_user.user_id = {user_id} AND team_user.team_id = {team_id}
            AND team_user.role IN ('owner', 'admin') AND team_user.projects_hint_hidden_at IS NULL
            AND projects.name = 'Default'
            AND (SELECT count(*) FROM sites WHERE sites.project_id = projects.id) > {MANY_SITES}"
    )
    .scalar::<i64>()
    .await?
    .is_some())
}

pub async fn index(
    Authenticated(user): Authenticated<User>,
    Query(filter): Query<ProjectFilter>,
    Query(php): Query<PhpQuery>,
    session: Session,
    request: Request,
) -> laravel::Result<Page> {
    let team = Team::current(&user).await?;
    let project = Project::chosen(team.id, filter.project).await?;
    let project_id = project.as_ref().map(|project| project.id);
    let php = PhpFilter::asked_by(&php);
    let listed = || {
        let sites = Site::in_project(team.id, project_id);
        php.map_or(sites.clone(), |php| php.of(sites))
    };
    let changes = Changes::asked_by(&request);

    let sites = changes.of(team.id, listed()).await?;
    let sites = sites.order_by(Site::domain).get().await?;
    let whole = php.is_none() && !changes.is_partial();
    let php_choices = whole.then(|| PhpChoices::of(&sites));
    let mut php_changed = php.map(|php| php.changed(&sites)).unwrap_or_default();
    let servers = Server::in_project(team.id, None).order_by(Server::name).get().await?;
    let unreachable_servers: Vec<_> = servers
        .iter()
        .filter_map(|server| {
            Some(UnreachableServer {
                since: server.unreachable_since()?,
                id: server.public_id,
                name: server.name.clone(),
            })
        })
        .collect();
    let servers = servers.into_iter().map(|server| (server.id, server)).collect();
    let mut sites = site_rows(sites, &servers).await?;
    for site in &mut sites {
        site.php_changed = php_changed.remove(&site.id).unwrap_or_default();
    }

    head::merge(Head::new().title("Sites"));

    let key = format!("removing_sites_{}", team.id);
    let pending = session.pull::<Vec<Uuid>>(&key).unwrap_or_default();
    let left = if pending.is_empty() {
        Vec::new()
    } else {
        Site::query()
            .filter(Site::team_id.eq(team.id) & Site::public_id.is_in(pending.clone()))
            .get()
            .await?
    };
    let removed = left.len() < pending.len();
    let removing: BTreeSet<_> = left
        .iter()
        .filter(|site| site.removing())
        .map(|site| site.public_id)
        .chain(sites.iter().filter(|site| site.removing).map(|site| site.id))
        .collect();
    if !removing.is_empty() {
        session.put(&key, removing);
    }
    let projects_hint = project.is_none() && php.is_none() && projects_hint(&user).await?;
    let sites_total = if changes.is_partial() {
        listed().count().await?
    } else {
        sites.len() as u64
    };
    let page = inertia::render(
        "Sites/Index",
        props! {
            projects_hint,
            project => project.as_ref().map(ProjectRef::from),
            php_filter => php,
            php_choices => inertia::lazy(async move || match php_choices {
                Some(choices) => Ok(choices),
                None => PhpChoices::load(team.id, project_id).await,
            }),
            sites => changes.prop(sites),
            sites_total,
            unreachable_servers,
            read_at => changes.read_at,
        },
    );
    Ok(if removed {
        page.flash("success", "Site removed.")
    } else {
        page
    })
}

pub async fn create(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    user.authorize(SitePolicy::create, ()).await?;

    let now = laravel::now().timestamp();
    let mut servers = Vec::new();
    let mut has_database_servers = false;
    let mut database_servers = Vec::new();
    let site_names = Site::query()
        .filter(Site::team_id.eq(user.current_team_id))
        .order_by(Site::domain)
        .pluck(Site::name)
        .await?;
    let mut team_servers = Server::in_project(user.current_team_id, None)
        .with(Server::project)
        .order_by(Server::name)
        .with(Server::sites.query(|sites| sites.order_by(Site::domain)))
        .get()
        .await?;
    Server::load_latest_metric(&mut team_servers).await?;
    let programs = Server::programs_of(&team_servers).await?;
    let mut databases = DatabaseHost::of_all(&team_servers, &programs).await?;
    let public_ids: HashMap<u64, Uuid> = team_servers
        .iter()
        .map(|server| (server.id, server.public_id))
        .collect();
    let pairs: HashMap<u64, u64> = ServerPair::query()
        .filter(ServerPair::team_id.eq(user.current_team_id))
        .get()
        .await?
        .into_iter()
        .map(|pair| (pair.app_server_id, pair.database_server_id))
        .collect();
    let kept = KeptDatabase::query()
        .filter(KeptDatabase::server_id.is_in(public_ids.keys().copied().collect::<Vec<_>>()))
        .get()
        .await?;
    let mut taken = names_in_use(&team_servers, kept).await?;
    let composers = ServerComposer::query()
        .filter(ServerComposer::server_id.is_in(public_ids.keys().copied().collect::<Vec<_>>()))
        .get()
        .await?;
    let newest_composer = server_composers::newest().await;
    let mut redis = Offer::of_all(&team_servers).await?;
    for server in team_servers {
        let databases = databases.remove(&server.id).unwrap_or_default();
        let taken_names = taken.remove(&server.id).unwrap_or_default();
        if !server.role.can_create_site() {
            has_database_servers |= server.role == crate::models::ServerRole::Database;
            if server.status == ServerStatus::Ready {
                database_servers.push(
                    json!({"project_id":server.project.public_id,"id": server.public_id, "name":server.name,"private_ip_address":server.private_ip_address,"databases":databases,"taken_names":taken_names}),
                );
            }
            continue;
        }
        let sites = &server.sites;
        let used = || {
            let newest = sites
                .iter()
                .filter(|site| site.database_server_id.is_some())
                .max_by_key(|site| site.id)?;
            newest.database_server_id
        };
        let database_server = pairs.get(&server.id).copied().or_else(used);
        let unreachable = server.unreachable_since().is_some();
        let reading = server.latest_metric.as_ref();
        let fresh =
            reading.filter(|metric| !unreachable && metric.captured_at.diff_in_seconds(&now) <= METRICS_FRESH_SECONDS);
        let memory = reading.map(build_memory::Memory::read).unwrap_or_default();
        let build_problem = server_builds::cannot_build(&server, false);
        let composer = composers.iter().find(|composer| composer.server_id == server.id);
        let second = programs
            .get(&server.id)
            .and_then(|programs| crate::models::second(programs));
        let php_full = |redis| {
            let memory = reading.and_then(|metric| metric.mem_total_bytes);
            php_versions::full(&server, sites, memory, second, redis)
        };
        let mut offer = redis.remove(&server.id);
        if let Some(offer) = &mut offer {
            offer.php_full = php_full(offer.kept_with_this());
        }
        servers.push(ServerOption {
            composer: build_problem
                .is_none()
                .then(|| BuildComposer::of(composer, newest_composer.as_deref())),
            frontend_refusal: server_builds::cannot_build(&server, true),
            too_small: build_memory::too_small(&server, memory, None),
            too_small_for_heavy: build_memory::too_small(&server, memory, Some(build_memory::HEAVY[0])),
            build_problem,
            databases,
            guest_refusals: guest_refusals(&server),
            sites: sites.len(),
            unreachable,
            read_at: reading.map(|metric| metric.captured_at),
            room: fresh.map(Room::of),
            php_problem: php_versions::cannot_host(&server),
            php_full: php_full(offer.as_ref().map_or(0, |offer| offer.kept_free)),
            redis: offer,
            php_versions: sites
                .iter()
                .filter(|site| site.setup_status == SetupStatus::Ok)
                .filter_map(|site| site.php_version.clone())
                .collect(),
            project_id: server.project.public_id,
            role: server.role,
            web_server: server.web_server,
            private_ip_address: server.private_ip_address,
            database_server_id: database_server.and_then(|id| public_ids.get(&id).copied()),
            site_users: shared_users(&server),
            users_refusal: users_refusal(&server),
            taken_slugs: sites.iter().map(|site| site.slug.clone()).collect(),
            taken_names,
            ip_address: server.ip_address,
            id: server.public_id,
            name: server.name,
            status: server.status,
        });
    }

    head::merge(Head::new().title("New site"));

    let github_connected = GitHubApp::connected(user.current_team_id).await?;
    Ok(inertia::render(
        "Sites/Create",
        props! {
            servers, has_database_servers, database_servers, github_connected, site_names,
            php => php_versions::choices(),
            new_programs => NewProgram::all(),
            reserved_slugs => crate::support::site_name::RESERVED,
            reserved_names => sokmo_engine::target::reserved_names()
        },
    ))
}

/// Why no site of this server can share its Linux user.
fn users_refusal(server: &Server) -> Option<String> {
    (server.ssh_user != sokmo_engine::agent::USER).then(|| {
        format!(
            "Sokmo still works over root on {}. Switch it on its server page first.",
            server.name
        )
    })
}

/// The Linux users that a new site can share, with the sites that use each of them.
fn shared_users(server: &Server) -> Vec<SharedUser> {
    let mut site_users: Vec<SharedUser> = Vec::new();
    for site in server
        .sites
        .iter()
        .filter(|site| crate::actions::sites::can_share(server, site))
    {
        let user = site.unix_user();
        if site_users.iter().all(|known| known.user != user) {
            site_users.push(SharedUser {
                id: site.public_id,
                user,
                sites: Vec::new(),
            });
        }
    }
    // Also a site whose last setup failed has its files and SSH keys there.
    for site in &server.sites {
        let user = site.unix_user();
        if let Some(shared) = site_users.iter_mut().find(|known| known.user == user) {
            shared.sites.push(SharingSite {
                name: site.name.clone(),
                domain: site.domain.clone(),
            });
        }
    }
    site_users
}

/// The names of Linux users, databases and their logins, for each server. The same that `create` refuses.
async fn names_in_use(servers: &[Server], kept: Vec<KeptDatabase>) -> laravel::Result<HashMap<u64, BTreeSet<String>>> {
    let sites: Vec<&Site> = servers.iter().flat_map(|server| server.sites.iter()).collect();
    let mut logins: HashMap<u64, Vec<String>> = HashMap::new();
    for login in SiteDatabaseLogin::query()
        .filter(SiteDatabaseLogin::site_id.is_in(sites.iter().map(|site| site.id).collect::<Vec<_>>()))
        .get()
        .await?
    {
        logins.entry(login.site_id).or_default().push(login.username);
    }
    let mut names: HashMap<u64, BTreeSet<String>> = HashMap::new();
    for site in sites {
        let mut of_database = logins.remove(&site.id).unwrap_or_default();
        of_database.push(site.database_name());
        if let Some(host) = site.database_server_id {
            names.entry(host).or_default().extend(of_database.iter().cloned());
        }
        let here = names.entry(site.server_id).or_default();
        here.extend(of_database);
        here.insert(site.unix_user());
    }
    for database in kept {
        names.entry(database.server_id).or_default().insert(database.name);
    }
    Ok(names)
}

/// Records the site and its three units, then queues the setup that puts them, the web server's file,
/// the timer and the database on the server...
pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<NewSite>,
) -> laravel::Result<Redirect> {
    let (site, server) = Box::pin(crate::actions::sites::create(&user, user.current_team_id, input)).await?;

    AuditLog::user(
        &user,
        "site.create",
        &site.domain,
        "succeeded",
        Some(match &site.php_version {
            Some(version) => json!({ "runtime": site.runtime, "php": version }),
            None => json!({ "runtime": site.runtime }),
        }),
    )
    .await?;

    // A site on a server that is still provisioning is set up when provisioning ends.
    if server.status == ServerStatus::Ready {
        inertia::flash(
            "started",
            format!("Setting up {}. This page shows each step.", site.domain),
        )?;
    } else {
        inertia::flash(
            "success",
            format!(
                "{} is saved. Its setup starts once {} is ready.",
                site.domain, server.name
            ),
        )?;
    }

    Ok(redirect!(show, &site))
}

/// A part of the site page with an address of its own. The page itself is the overview.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SiteTab {
    #[serde(skip_deserializing)]
    Overview,
    Deployments,
    Logs,
    Environment,
    Database,
    Backups,
    Queue,
    Php,
    Redis,
    Protection,
    Settings,
    /// A page of the settings. Only a Laravel PHP site has it.
    Build,
}

impl SiteTab {
    fn title(self, site: &str) -> String {
        let part = match self {
            Self::Overview => return site.to_owned(),
            Self::Deployments => "Deployments",
            Self::Logs => "Logs",
            Self::Environment => "Environment",
            Self::Database => "Database",
            Self::Backups => "Backups",
            Self::Queue => "Queue",
            Self::Php => "PHP",
            Self::Redis => "Redis",
            Self::Protection => "Protection",
            Self::Settings => "Settings",
            Self::Build => "Build",
        };
        format!("{part} of {site}")
    }
}

#[derive(Deserialize)]
pub struct SiteAddress {
    site: String,
    tab: Option<SiteTab>,
}

/// Where a link from before the tabs had addresses goes: `?tab=logs&source=web` is `/logs?source=web`.
fn moved(site: Uuid, request: &Request) -> Option<Redirect> {
    let mut query: Vec<(String, String)> = url::form_urlencoded::parse(request.uri().query()?.as_bytes())
        .into_owned()
        .collect();
    let at = query.iter().position(|(name, _)| name == "tab")?;
    let (_, tab) = query.remove(at);
    let known = serde_json::from_value::<SiteTab>(json!(tab)).is_ok();
    let mut to = format!("/sites/{site}");
    if known {
        to.push('/');
        to.push_str(&tab);
    }
    if !query.is_empty() {
        let query = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(query)
            .finish();
        to.push('?');
        to.push_str(&query);
    }
    Some(Redirect::to(to))
}

pub async fn show(
    Authenticated(user): Authenticated<User>,
    Params(address): Params<SiteAddress>,
    session: Session,
    request: Request,
) -> laravel::Result<Response> {
    // A poll can arrive after the worker has deleted the route model.
    let id = address.site.parse::<Uuid>().map_err(|_| laravel::abort(404))?;
    let Some(site) = Site::query().filter(Site::public_id.eq(id)).first().await? else {
        let key = format!("removing_sites_{}", user.current_team_id);
        if session.get::<Vec<Uuid>>(&key).is_some_and(|ids| ids.contains(&id)) {
            return Ok(redirect!(index).into_response());
        }
        return Err(laravel::abort(404));
    };
    user.authorize(SitePolicy::view, &site).await?;
    if address.tab.is_none()
        && let Some(moved) = moved(id, &request)
    {
        return Ok(moved.into_response());
    }
    if site.removing() {
        watch_removal(&session, &site);
    }

    let tab = address.tab.unwrap_or(SiteTab::Overview);
    if matches!(tab, SiteTab::Php | SiteTab::Build) && site.runtime != Runtime::Php {
        return Err(laravel::abort(404));
    }
    if matches!(tab, SiteTab::Protection) {
        let server = Server::find_or_fail(site.server_id).await?;
        site_protection::shown_mode(&site, &server).or_abort(404)?;
    }
    head::merge(Head::new().title(tab.title(&site.name)));

    let site_id = site.id;
    let team_id = site.team_id;
    let runtime = site.runtime;
    let refresh = request.header("x-sokmo-refresh") == Some("database");
    let page = Arc::new(SitePage {
        site,
        user,
        with_server: OnceCell::new(),
        role: OnceCell::new(),
    });

    Ok(inertia::render(
        "Sites/Show",
        props! {
            tab,
            site => inertia::lazy(page.callback(async |page| {
                let mut site = page.with_server().await?.clone();
                site.load_missing(SiteDetail::relations()).await?;
                Site::load_latest_check(from_mut(&mut site)).await?;
                SiteDetail::load(&site).await
            })),
            deployments => inertia::lazy(async move || {
                let recent = recent_deployments(site_id).await?;
                let switched = live_times(&recent, runtime).await?;
                let rows = recent.iter().map(|deployment| {
                    let mut row = DeploymentRow::from(deployment);
                    if deployment.has_worked() {
                        // A deploy from before the steps were kept has only its end.
                        row.live_at = switched.get(&deployment.id).copied().or(deployment.finished_at);
                    }
                    row
                });
                Ok::<_, laravel::Error>(rows.collect::<Vec<_>>())
            }),
            latest_steps => inertia::lazy(async move || {
                match recent_deployments(site_id).await?.first() {
                    Some(latest) => step_timeline(latest).await,
                    None => Ok(Vec::new()),
                }
            }),
            app_news => inertia::lazy(page.callback(async move |page| {
                if !matches!(tab, SiteTab::Overview) {
                    return Ok(None);
                }
                let recent = recent_deployments(page.site.id).await?;
                app_readings::news(&page.site, recent.first().map(|newest| newest.release_id)).await
            })),
            php_limit => inertia::lazy(page.callback(async move |page| {
                if !matches!(tab, SiteTab::Overview) {
                    return Ok(None);
                }
                PhpLimit::load(&page.site).await
            })),
            daemons => inertia::lazy(async move || daemons(site_id).await),
            live_logs => inertia::lazy(page.callback(async |page| {
                Ok::<_, laravel::Error>(crate::actions::log_sources::follows_sites(&page.with_server().await?.server))
            })),
            app_output => inertia::lazy(page.callback(async move |page| {
                if !matches!(tab, SiteTab::Logs) {
                    return Ok(None);
                }
                AppOutput::load(&page.site).await
            })),
            pulse => inertia::lazy(async move || pulse(site_id).await),
            answers_day => inertia::lazy(async move || AnswerTimes::load(site_id, Range::Day).await),
            answers_week => inertia::optional(async move || AnswerTimes::load(site_id, Range::Week).await),
            answers_month => inertia::optional(async move || AnswerTimes::load(site_id, Range::Month).await),
            outage => inertia::lazy(async move || OutageRow::for_site(team_id, site_id).await),
            database_stopped => inertia::lazy(page.callback(async |page| SiteDatabaseStopped::of(&page.site).await)),
            what_changed => inertia::lazy(page.callback(async move |page| {
                if !matches!(tab, SiteTab::Overview) {
                    return Ok(None);
                }
                WhatChanged::load(&page.site).await
            })),
            // It asks the server, which can take seconds, so the page asks for it by itself, after it is shown.
            where_it_stops => inertia::optional(page.callback(async move |page| {
                if !matches!(tab, SiteTab::Overview) {
                    return Ok(None);
                }
                WhereItStops::load(&page.site).await
            })),
            failed_build => inertia::lazy(async move || {
                Ok::<_, laravel::Error>(failed_builds::open(team_id, None, Some(site_id)).await?.into_iter().next())
            }),
            releases_kept => inertia::lazy(page.callback(async |page| {
                Ok::<_, laravel::Error>(crate::actions::releases::kept_on_page(page.site.id).await?.len())
            })),
            rollback_target => inertia::lazy(page.callback(async |page| {
                let target = crate::actions::deployments::rollback_on_page(&page.site).await?;
                Ok::<_, laravel::Error>(target.map(|r| json!({
                    "release_id": r.id, "sha": r.sha, "message": r.message, "built_with": r.built_with,
                    "live_id": page.site.current_release_id
                })))
            })),
            can_manage => inertia::lazy(page.callback(async |page| page.can_manage().await)),
            can_deploy => inertia::lazy(page.callback(async |page| page.can_deploy().await)),
            uptime_days => inertia::lazy(async move || daily::uptime_days(site_id).await),
            status_page => inertia::lazy(async move || status_pages::of_site(site_id).await),
            // The page where this person can tell visitors about the outage.
            incident_page => inertia::lazy(page.callback(async |page| {
                if !page.can_deploy().await? {
                    return Ok(None);
                }
                status_pages::public_page_of_site(page.site.id).await
            })),
            setup_stage => inertia::lazy(page.callback(async |page| SetUpSite::stage(&page.site).await)),
            setup_database => inertia::lazy(page.callback(async |page| SetupDatabase::load(&page.site).await)),
            setup_php => inertia::lazy(page.callback(async |page| php_versions::install_output(&page.site).await)),
            php => inertia::lazy(page.callback(async |page| SitePhp::load(page.with_server().await?).await)),
            php_values => inertia::lazy(page.callback(async move |page| {
                if !matches!(tab, SiteTab::Php) {
                    return Ok(None);
                }
                PhpValues::load(page.with_server().await?).await
            })),
            php_extensions => inertia::lazy(page.callback(async move |page| {
                if !matches!(tab, SiteTab::Php) {
                    return Ok(None);
                }
                SiteExtensions::load(page.with_server().await?).await
            })),
            redis => inertia::lazy(page.callback(async move |page| page.redis(tab).await)),
            redis_change => inertia::lazy(async move || match tab {
                SiteTab::Redis => RedisChangeRow::load(site_id).await,
                _ => Ok(None),
            }),
            horizon => inertia::lazy(page.callback(async move |page| page.horizon(tab).await)),
            horizon_now => inertia::optional(page.callback(async |page| HorizonNow::load(page.with_server().await?).await)),
            redis_now => inertia::optional(page.callback(async |page| RedisNow::load(page.with_server().await?).await)),
            build => inertia::lazy(page.callback(async move |page| {
                if !matches!(tab, SiteTab::Build) {
                    return Ok(None);
                }
                let site = page.with_server().await?;
                SiteBuildSettings::load(site, &site.server, page.can_manage().await?).await
            })),
            ssh_access => inertia::lazy(page.callback(async |page| {
                let (site, can_manage) = laravel::task::try_join!(page.with_server(), page.can_manage())?;
                SshAccess::load(site, &page.user, can_manage).await
            })),
            // Who removes the site that visitors without a site see chooses another answer first.
            instead_sites => inertia::lazy(page.callback(async move |page| {
                if !matches!(tab, SiteTab::Settings) || VisitorAnswer::by_site(site_id).await?.is_empty() {
                    return Ok(None);
                }
                let others = server_visitors::sites(page.site.server_id).await?;
                let others = others.into_iter().filter(|other| other.id != site_id);
                Ok::<_, laravel::Error>(Some(others.map(SiteOption::from).collect::<Vec<_>>()))
            })),
            database_host => inertia::lazy(page.callback(async |page| database_host(&page.site).await)),
            database_choice => &page.site.database,
            // Who deletes the database sees that this one goes too.
            database_copy => inertia::lazy(page.callback(async move |page| {
                if !matches!(tab, SiteTab::Settings) && page.site.removal_error.is_none() {
                    return Ok(None);
                }
                let restore = restores::with_copy(&page.site).await?;
                Ok::<_, laravel::Error>(restore.as_ref().map(DatabaseCopy::from))
            })),
            // The dialog asks for this when it opens, because only the server knows it.
            database_copies => inertia::optional(page.callback(async move |page| {
                if !page.can_manage().await? {
                    return Ok(None);
                }
                OtherCopies::load(&page.site).await
            })),
            database_logins => inertia::lazy(page.callback(async move |page| {
                if !matches!(tab, SiteTab::Database) {
                    return Ok(DatabaseLogins::later(&page.site));
                }
                DatabaseLogins::load(&page.site).await
            })),
            database_login_change => inertia::lazy(async move || PasswordChange::load(site_id).await),
            storage_connections => inertia::lazy(page.callback(async move |page| {
                if matches!(tab, SiteTab::Environment) && page.can_manage().await? {
                    StorageOption::for_site(page.site.team_id).await
                } else {
                    Ok(Vec::new())
                }
            })),
            backups => inertia::lazy(page.callback(async move |page| {
                if !matches!(tab, SiteTab::Backups) {
                    return Ok(None);
                }
                let Some(role) = page.role().await? else {
                    return Ok(None);
                };
                SiteBackups::load(page.with_server().await?, role).await.map(Some)
            })),
            domains => inertia::lazy(page.callback(async |page| SiteDomains::load(page.with_server().await?).await)),
            arrival => inertia::lazy(page.callback(async |page| {
                Ok::<_, laravel::Error>(SiteArrival::of(page.with_server().await?))
            })),
            protection => inertia::lazy(page.callback(async move |page| {
                if !matches!(tab, SiteTab::Protection) {
                    return Ok(None);
                }
                let may_manage = page.can_manage().await?;
                SiteProtection::load(page.with_server().await?, may_manage).await
            })),
            first_deploy => inertia::lazy(page.callback(async |page| BeforeFirstDeploy::load(&page.site).await)),
            env_plain => inertia::lazy(page.callback(async |page| {
                Ok::<_, laravel::Error>(if page.can_manage().await? {
                    crate::actions::environments::plain_settings(&page.site)
                } else {
                    PlainSettings::default()
                })
            })),
            env_next_build => inertia::lazy(page.callback(async move |page| {
                if matches!(tab, SiteTab::Environment) && page.can_manage().await? {
                    deploy_changes::after_the_build(&page.site).await
                } else {
                    Ok(Vec::new())
                }
            })),
            env_keys => inertia::lazy(page.callback(async |page| crate::actions::environments::keys(&page.site))),
            env_left_out => inertia::lazy(page.callback(async |page| browser_values::left_out(&page.site))),
            database => inertia::optional(page.callback(async move |page| {
                Ok::<_, laravel::Error>(Seen::of(site_data::database(page.with_server().await?, refresh).await))
            })),
            database_disk => inertia::optional(page.callback(async |page| {
                database_disk(page.site.database_server_id.unwrap_or(page.site.server_id)).await
            })),
            worker_states => inertia::optional(page.callback(async |page| {
                Ok::<_, laravel::Error>(site_data::workers(page.with_server().await?).await.ok())
            })),
            queue => crate::actions::environments::queue(&page.site),
            queue_status => inertia::optional(page.callback(async |page| {
                Ok::<_, laravel::Error>(Seen::of(site_data::queue(page.with_server().await?).await))
            })),
        },
    )
    .into_response())
}

/// Inertia resolves requested callbacks concurrently. Share their common queries within this request.
struct SitePage {
    site: Site,
    user: User,
    with_server: OnceCell<Site>,
    role: OnceCell<Option<TeamRole>>,
}

impl SitePage {
    fn callback<F, Fut>(self: &Arc<Self>, load: F) -> impl FnOnce() -> Fut + use<F, Fut>
    where
        F: FnOnce(Arc<Self>) -> Fut,
    {
        let page = self.clone();
        move || load(page)
    }

    async fn with_server(&self) -> laravel::Result<&Site> {
        self.with_server
            .get_or_try_init(async || {
                let mut site = self.site.clone();
                site.load(Site::server).await?;
                Ok(site)
            })
            .await
    }

    async fn redis(&self, tab: SiteTab) -> laravel::Result<Option<SiteRedisPage>> {
        match tab {
            SiteTab::Redis => SiteRedisPage::load(self.with_server().await?).await.map(Some),
            _ => Ok(None),
        }
    }

    async fn horizon(&self, tab: SiteTab) -> laravel::Result<Option<HorizonChoice>> {
        match tab {
            SiteTab::Settings | SiteTab::Queue => HorizonChoice::load(self.with_server().await?).await,
            _ => Ok(None),
        }
    }

    /// Which buttons the page shows comes from one look at the role. Each action asks its policy again.
    async fn role(&self) -> laravel::Result<Option<TeamRole>> {
        self.role
            .get_or_try_init(async || {
                let teams = shown_teams(self.user.id).await?;
                Ok(teams
                    .iter()
                    .find(|team| team.team_id == self.site.team_id)
                    .map(|team| team.role))
            })
            .await
            .copied()
    }

    async fn can_manage(&self) -> laravel::Result<bool> {
        Ok(self.role().await?.is_some_and(TeamRole::can_manage))
    }

    async fn can_deploy(&self) -> laravel::Result<bool> {
        Ok(self.role().await?.is_some_and(TeamRole::can_deploy))
    }
}

#[laravel::once]
async fn recent_deployments(site_id: u64) -> laravel::Result<Arc<Vec<Deployment>>> {
    let recent = Deployment::query()
        .filter(Deployment::site_id.eq(site_id))
        .with(Deployment::release)
        .order_by(Deployment::created_at.desc())
        .order_by(Deployment::id.desc())
        .limit(DEPLOYMENTS_SHOWN)
        .get()
        .await?;
    Ok(Arc::new(recent))
}

/// When visitors got each release, by the ID of the deploy. PHP reads the new files after the switch. A
/// compiled program of the old release answers until its restart.
async fn live_times(deployments: &[Deployment], runtime: Runtime) -> laravel::Result<HashMap<u64, Timestamp>> {
    let step = if runtime == Runtime::Php {
        sokmo_engine::deploy::keys::SWITCH
    } else {
        sokmo_engine::deploy::keys::RESTART
    };
    let ids: Vec<u64> = deployments.iter().map(|deployment| deployment.id).collect();
    let steps = DeploymentStep::query()
        .filter(DeploymentStep::deployment_id.is_in(ids))
        .filter(DeploymentStep::key.eq(step))
        .filter(DeploymentStep::finished_at.is_not_null())
        .get()
        .await?;
    Ok(steps
        .into_iter()
        .filter_map(|step| Some((step.deployment_id, step.finished_at?)))
        .collect())
}

async fn daemons(site_id: u64) -> laravel::Result<Vec<DaemonRow>> {
    let daemons: Vec<DaemonRow> = Daemon::query()
        .filter(Daemon::site_id.eq(site_id))
        .order_by(Daemon::id)
        .get()
        .await?
        .into_iter()
        .map(|daemon| DaemonRow {
            kind: daemon.kind,
            unit_name: daemon.unit_name,
            status: daemon.status,
            last_run_at: daemon.last_run_at,
            last_run_failed: daemon.last_run_failed,
            checked_at: daemon.checked_at,
            stopped_at: daemon.stopped_at,
        })
        .collect();
    Ok(daemons)
}

async fn pulse(site_id: u64) -> laravel::Result<Vec<PulseCheck>> {
    let pulse: Vec<PulseCheck> = HealthCheck::query()
        .filter(HealthCheck::site_id.eq(site_id))
        .order_by(HealthCheck::checked_at.desc())
        .order_by(HealthCheck::id.desc())
        .limit(PULSE_LENGTH)
        .get()
        .await?
        .iter()
        .rev()
        .map(PulseCheck::from)
        .collect();
    Ok(pulse)
}

/// Used and total bytes of the disk that PostgreSQL keeps its files on, when the server told them lately.
async fn database_disk(server_id: u64) -> laravel::Result<Option<(i64, i64)>> {
    let lately = laravel::now().timestamp().minus(METRICS_FRESH_SECONDS.seconds());
    Ok(ServerMetric::query()
        .filter(ServerMetric::server_id.eq(server_id) & ServerMetric::captured_at.ge(lately))
        .order_by(ServerMetric::captured_at.desc())
        .first()
        .await?
        .and_then(|metric| metric.root_used_bytes.zip(metric.root_total_bytes)))
}

async fn database_host(site: &Site) -> laravel::Result<Option<serde_json::Value>> {
    let database_host = if site.database_server_id.is_some() {
        let host = crate::actions::databases::host(site).await?;
        Some(json!({
            "name": host.name,
            "id": host.public_id,
            "network": site.database_network,
            "database": site.database_name(),
            "restart_required": crate::actions::databases::needs_restart(site, &host),
            "may_be_open": site.database_login_unsure,
            "needs_setup": site.login_missing(),
            "unreachable": host.unreachable_since().is_some(),
        }))
    } else {
        None
    };
    Ok(database_host)
}

/// Who does the jobs, and for which queues.
async fn refuse_workers(input: &SiteSettings, site: &Site, server: &Server) -> laravel::Result<()> {
    if let Some(queues) = input.queues.present().filter(|queues| *queues != &site.queues.0)
        && let Some(reason) = sites::queues_refusal(server, queues)
    {
        invalid!(queues => reason);
    }
    if input.horizon.present().is_some_and(|on| *on && !site.horizon)
        && let Some(reason) = horizon::refusal(site, server).await?
    {
        invalid!(horizon => reason);
    }
    Ok(())
}

/// Only changes to the server configuration need another setup run.
pub async fn update(
    Authenticated(user): Authenticated<User>,
    mut site: Site,
    Valid(input): Valid<SiteSettings>,
) -> laravel::Result<Redirect> {
    let reconfigure = boxed_transaction(async || {
        let server = Server::query().lock_for_update().find_or_fail(site.server_id).await?;
        site = Site::query().lock_for_update().find_or_fail(site.id).await?;
        Team::lock(site.team_id).await?;

        // A Laravel PHP site listens on a socket.
        let port = input.port.filter(|_| site.runtime != Runtime::Php).unwrap_or(site.port);
        let aliases = input.aliases.present().unwrap_or(&site.aliases.0);
        let www_redirect = input.www_redirect.present().copied().unwrap_or(site.www_redirect);
        let reconfigure = port != site.port
            || aliases != &site.aliases.0
            || www_redirect != site.www_redirect
            || input.workers.present().is_some_and(|workers| *workers != site.workers)
            || input.queues.present().is_some_and(|queues| queues != &site.queues.0)
            || input.horizon.present().is_some_and(|horizon| *horizon != site.horizon);

        if reconfigure || input.port.is_some() {
            check_port(port)?;
        }
        refuse_workers(&input, &site, &server).await?;
        if reconfigure {
            check_hostnames(
                Some(site.id),
                site.server_id,
                site.team_id,
                &site.domain,
                aliases,
                &site.redirects.0,
                www_redirect,
            )
            .await?;
            if site_changes::running(site.id).await? {
                invalid!(domain => "Wait for the current change of this site to finish.");
            }
            refuse_busy(&server, &site).await?;
            if Site::query()
                .filter(Site::server_id.eq(server.id) & Site::id.ne(site.id) & Site::port.eq(port))
                .exists()
                .await?
            {
                invalid!(port => "Another site on this server uses this port. Pick another.");
            }
        }
        let old_name = site.name.clone();
        if let Some(name) = input.name.present() {
            check_name(site.team_id, Some(site.id), name, &[]).await?;
        }
        if reconfigure {
            update!(site { port, ..&input }).await?;
            sites::changes_wait(&mut site).await?;
            AuditLog::user(
                &user,
                "site.update",
                &site.domain,
                "succeeded",
                Some(json!({
                    "port": site.port,
                    "aliases": site.aliases,
                    "www_redirect": site.www_redirect,
                    "workers": site.workers,
                    "queues": site.queues,
                    "horizon": site.horizon,
                })),
            )
            .await?;
        } else if let Some(name) = input.name.present().filter(|name| **name != old_name) {
            update!(site { name }).await?;
        }

        if let Some(id) = input.project_id {
            projects::assign_site(&user, &mut site, id).await?;
        }

        if site.name != old_name {
            AuditLog::user(
                &user,
                "site.rename",
                &site.domain,
                "succeeded",
                Some(json!({ "from": old_name, "to": site.name })),
            )
            .await?;
        }
        Ok(reconfigure)
    })
    .await?;

    if !reconfigure {
        inertia::flash("success", "Site settings saved.")?;
        return Ok(redirect!(show, &site, "settings"));
    }

    let started = site.setup_status != SetupStatus::Pending;
    if started {
        SetUpSite { site: site.clone() }.dispatch().await?;
    }

    if started {
        inertia::flash(
            "started",
            format!(
                "Saved. Updating {} on its server. This page shows when it is done.",
                site.domain
            ),
        )?;
    } else {
        inertia::flash("success", "Site settings saved. Its setup uses them.")?;
    }

    Ok(redirect!(show, &site, "settings"))
}

impl From<&Deployment> for DeploymentRow {
    fn from(deployment: &Deployment) -> Self {
        Self {
            release_id: deployment.release_id,
            id: deployment.public_id,
            duration_ms: deployment.duration_ms(),
            sha: deployment.release.short_sha().to_owned(),
            message: deployment.release.message.clone(),
            trigger: deployment.trigger,
            actor: deployment.actor.clone(),
            status: deployment.status,
            cause: deployment.cause.clone(),
            findings: deployment.findings.clone(),
            restored_healthy: deployment.restored_healthy,
            reached: deployment.reached_at.is_some(),
            build_stopped: deployment.build_stopped,
            live_at: None,
            created_at: deployment.created_at,
        }
    }
}

/// One copy in the dialog that deletes a site.
#[laravel::input]
pub struct SeenCopy {
    name: String,
    job: String,
}

#[laravel::input]
#[validate(authorize(SitePolicy::update, route))]
pub struct DeleteSite {
    #[validate(required)]
    pub confirmation: String,
    #[serde(default)]
    pub drop_database: bool,
    /// The database of a restore that the person saw beside the site's own. It goes with it.
    pub database_copy: Option<String>,
    /// Every copy that this dialog showed, each with the job that made it.
    pub database_copies: Option<Vec<SeenCopy>>,
    /// What visitors without a site get instead, when this site is what they see now.
    pub instead: Option<Wish>,
    /// Whether the dialog said that the files stay, because the server does not answer. A page from
    /// before an update leaves it out.
    pub forget: Option<bool>,
    /// The logins on database servers that this dialog named. A page from before an update leaves it out.
    pub logins: Option<Vec<LoginElsewhere>>,
}

pub async fn destroy(
    site: Site,
    Authenticated(user): Authenticated<User>,
    session: Session,
    Valid(input): Valid<DeleteSite>,
) -> laravel::Result<Redirect> {
    let Some(forget) = input.forget else {
        invalid!(confirmation => server_removal::OLD_PAGE);
    };
    let copies: Option<Vec<_>> = input.database_copies.map(|copies| {
        let agreed = |SeenCopy { name, job }| sokmo_engine::copies::AgreedCopy { name, job };
        copies.into_iter().map(agreed).collect()
    });
    let removal = Box::pin(sites::remove(
        &user,
        &site,
        &input.confirmation,
        input.drop_database,
        input.database_copy.as_deref(),
        input.instead,
        sites::Said {
            forget,
            logins: input.logins.as_deref(),
            copies: copies.as_deref(),
        },
    ))
    .await?;
    if matches!(removal, sites::Removal::Forgotten) {
        inertia::flash("success", format!("{} is off the panel.", site.name))?;
        return Ok(redirect!(index));
    }
    watch_removal(&session, &site);
    inertia::flash(
        "started",
        format!("Removing {}. This page shows when it is done.", site.name),
    )?;
    Ok(redirect!(show, &site))
}
