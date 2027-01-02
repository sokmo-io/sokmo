//! The servers and choices for a new site.

use std::collections::{BTreeSet, HashMap};

use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::json;

use crate::actions::database_programs::{NewProgram, Refusals, guest_refusals};
use crate::actions::site_redis::Offer;
use crate::actions::{build_memory, php_versions, server_builds, server_composers};
use crate::http::handlers::site_builds::BuildComposer;
use crate::http::handlers::{local_server, servers::setup};
use crate::http::resources::METRICS_FRESH_SECONDS;
use crate::http::server_programs::DatabaseHost;
use crate::models::{
    GitHubApp, Installation, KeptDatabase, Server, ServerComposer, ServerMetric, ServerPair, ServerProgram,
    ServerStatus, SetupStatus, Site, SiteDatabaseLogin, SiteMove, SitePolicy, User,
};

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
struct LocalSetup {
    steps: Vec<setup::ProvisionStepRow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
struct ServerOption {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    runs_panel: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    local_setup: Option<LocalSetup>,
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
        .filter(Server::known_names())
        .with(Server::project)
        .order_by(Server::name)
        .with(Server::sites.query(|sites| sites.order_by(Site::domain)))
        .get()
        .await?;
    let empty = team_servers.is_empty();
    let mut choices = Choices::load(user.current_team_id, &mut team_servers, now).await?;
    let closed_panel_server = team_servers
        .iter()
        .position(|server| server.new_site_refusal().is_some())
        .map(|index| team_servers.remove(index).public_id);
    let only_server = team_servers
        .iter()
        .filter(|server| server.role.can_create_site())
        .count()
        == 1;
    for server in team_servers {
        let databases = choices.databases.remove(&server.id).unwrap_or_default();
        let taken_names = choices.taken.remove(&server.id).unwrap_or_default();
        if !server.role.can_create_site() {
            has_database_servers |= server.role == crate::models::ServerRole::Database;
            if server.known_status() == ServerStatus::Ready {
                database_servers.push(
                    json!({"project_id":server.project.public_id,"id": server.public_id, "name":server.name,
                        "unreachable":server.unreachable_since().is_some(), "private_ip_address":server.private_ip_address,
                        "databases":databases,"taken_names":taken_names}),
                );
            }
            continue;
        }
        let mut option = choices.app_server(&server, databases, taken_names);
        if only_server && server.runs_panel && server.known_status() != ServerStatus::Ready {
            option.local_setup = Some(LocalSetup {
                steps: setup::steps(&server, false).await?,
                error: server.provision_error,
            });
        }
        servers.push(option);
    }

    head::merge(Head::new().title("Create a site"));

    let github_connected = GitHubApp::connected(user.current_team_id).await?;
    let mut props = props! {
        servers, closed_panel_server, has_database_servers, database_servers, github_connected, site_names,
        php => php_versions::choices(),
        new_programs => NewProgram::all(),
        reserved_slugs => crate::support::site_name::RESERVED,
        reserved_names => sokmo_engine::target::reserved_names()
    };
    if empty {
        local_server::add_choice(&mut props, &user).await?;
    }
    Ok(inertia::render("Sites/Create", props))
}

struct Choices {
    now: Timestamp,
    programs: HashMap<u64, Vec<ServerProgram>>,
    databases: HashMap<u64, DatabaseHost>,
    public_ids: HashMap<u64, Uuid>,
    pairs: HashMap<u64, u64>,
    taken: HashMap<u64, BTreeSet<String>>,
    installations: HashMap<u64, Vec<Installation>>,
    composers: Vec<ServerComposer>,
    newest_composer: Option<String>,
    redis: HashMap<u64, Offer>,
}

impl Choices {
    async fn load(team_id: u64, team_servers: &mut [Server], now: Timestamp) -> laravel::Result<Self> {
        Server::load_latest_metric(team_servers).await?;
        let programs = Server::programs_of(team_servers).await?;
        let databases = DatabaseHost::of_all(team_servers, &programs).await?;
        let public_ids: HashMap<u64, Uuid> = team_servers
            .iter()
            .map(|server| (server.id, server.public_id))
            .collect();
        let pairs: HashMap<u64, u64> = ServerPair::query()
            .filter(ServerPair::team_id.eq(team_id))
            .get()
            .await?
            .into_iter()
            .filter(ServerPair::known)
            .map(|pair| (pair.app_server_id, pair.database_server_id))
            .collect();
        let kept = KeptDatabase::query()
            .filter(KeptDatabase::server_id.is_in(public_ids.keys().copied().collect::<Vec<_>>()))
            .get()
            .await?;
        let mut taken = names_in_use(team_servers, kept).await?;
        let installations = SiteMove::installations(&public_ids.keys().copied().collect::<Vec<_>>()).await?;
        for (&id, copies) in &installations {
            taken
                .entry(id)
                .or_default()
                .extend(copies.iter().flat_map(Installation::names));
        }
        let composers = ServerComposer::query()
            .filter(ServerComposer::server_id.is_in(public_ids.keys().copied().collect::<Vec<_>>()))
            .get()
            .await?;
        let newest_composer = server_composers::newest().await;
        let redis = Offer::of_all(team_servers).await?;
        Ok(Self {
            now,
            programs,
            databases,
            public_ids,
            pairs,
            taken,
            installations,
            composers,
            newest_composer,
            redis,
        })
    }

    fn app_server(&mut self, server: &Server, databases: DatabaseHost, taken_names: BTreeSet<String>) -> ServerOption {
        let sites = &server.sites;
        let used = || {
            let newest = sites
                .iter()
                .filter(|site| site.database_server_id.is_some())
                .max_by_key(|site| site.id)?;
            newest.database_server_id
        };
        let database_server = self.pairs.get(&server.id).copied().or_else(used);
        let unreachable = server.unreachable_since().is_some();
        let reading = server.latest_metric.as_ref();
        let fresh = reading
            .filter(|metric| !unreachable && metric.captured_at.diff_in_seconds(&self.now) <= METRICS_FRESH_SECONDS);
        let memory = reading.map(build_memory::Memory::read).unwrap_or_default();
        let build_problem = server_builds::cannot_build(server, false);
        let composer = self.composers.iter().find(|composer| composer.server_id == server.id);
        let second = self
            .programs
            .get(&server.id)
            .and_then(|programs| crate::models::second(programs));
        let php_full = |redis| {
            let memory = reading.and_then(|metric| metric.mem_total_bytes);
            php_versions::full(server, sites, memory, second, redis)
        };
        let mut offer = self.redis.remove(&server.id);
        if let Some(offer) = &mut offer {
            offer.php_full = php_full(offer.kept_with_this());
        }
        let copies = self.installations.remove(&server.id).unwrap_or_default();
        ServerOption {
            runs_panel: server.runs_panel,
            local_setup: None,
            composer: build_problem
                .is_none()
                .then(|| BuildComposer::of(composer, self.newest_composer.as_deref())),
            frontend_refusal: server_builds::cannot_build(server, true),
            too_small: build_memory::too_small(server, memory, None),
            too_small_for_heavy: build_memory::too_small(server, memory, Some(build_memory::HEAVY[0])),
            build_problem,
            databases,
            guest_refusals: guest_refusals(server),
            sites: sites.len(),
            unreachable,
            read_at: reading.map(|metric| metric.captured_at),
            room: fresh.map(Room::of),
            php_problem: php_versions::cannot_host(server),
            php_full: php_full(offer.as_ref().map_or(0, |offer| offer.kept_free)),
            redis: offer,
            php_versions: sites
                .iter()
                .filter(|site| site.setup_status == SetupStatus::Ok)
                .filter_map(|site| site.php_version.clone())
                .chain(copies.iter().filter_map(Installation::installed_php))
                .collect(),
            project_id: server.project.public_id,
            role: server.role,
            web_server: server.web_server,
            private_ip_address: server.private_ip_address,
            database_server_id: database_server.and_then(|id| self.public_ids.get(&id).copied()),
            site_users: shared_users(server),
            users_refusal: users_refusal(server),
            taken_slugs: sites
                .iter()
                .map(|site| site.slug.clone())
                .chain(copies.into_iter().map(|copy| copy.slug))
                .collect(),
            taken_names,
            ip_address: server.ip_address,
            id: server.public_id,
            status: server.known_status(),
            name: server.name.clone(),
        }
    }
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
