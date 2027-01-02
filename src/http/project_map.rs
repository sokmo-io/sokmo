//! The picture on a project's page: its servers with their sites and databases, and the line from each app
//! server to the database servers its sites use. Everything comes from what the panel knows already.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};

use laravel::db;
use laravel::str::Uuid;
use laravel::task;
use laravel::time::{Dates, Timestamp};
use serde::Serialize;
use sokmo_engine::database::DatabaseKind;

use crate::actions::health::Unchecked;
use crate::actions::{database_answers, server_pairs};
use crate::http::resources::{METRICS_FRESH_SECONDS, show_unchecked};
use crate::models::{
    PairNetwork, PairState, ProgramState, Project, Provider, Runtime, Server, ServerDatabaseReport, ServerPair,
    ServerProgram, ServerRole, ServerStatus, Site, SiteStatus,
};

/// What a server said about its database programs counts this long: six missed answers.
const REPORT_FRESH_SECONDS: i64 = 30 * 60;
/// Up to this many app servers with one database server have a card for each, with their sites.
const APPS_IN_DETAIL: usize = 3;
/// Other servers have cards with sites while the page stays short.
const SERVERS_IN_DETAIL: usize = 4;
const SITES_IN_DETAIL: i64 = 12;
/// The biggest databases of a server that does not list them all.
const LARGEST: i64 = 3;

#[derive(Serialize)]
pub struct ProjectMap {
    pub servers: Vec<MapServer>,
    /// For each app server the database server that most of its sites use comes first.
    pub links: Vec<Link>,
    /// The sites that have a row, problems first. None when the page only counts them.
    pub sites: Option<Vec<MapSite>>,
}

#[derive(Serialize)]
pub struct MapServer {
    id: Uuid,
    name: String,
    role: ServerRole,
    status: ServerStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    new_sites: Option<bool>,
    provider: Provider,
    region: Option<String>,
    unreachable_since: Option<Timestamp>,
    reached_at: Option<Timestamp>,
    open_alerts: Vec<&'static str>,
    /// How many of the project's sites run on it, and how many of those are down.
    sites: i64,
    sites_down: i64,
    /// Used and total bytes, from the last measurement.
    memory: Option<(i64, i64)>,
    storage: Option<(i64, i64)>,
    /// The databases it keeps for the project's sites, and its programs that keep none yet.
    databases: Vec<Kept>,
    /// Database programs that do not run, by its own last answer.
    stopped: Vec<DatabaseKind>,
    /// How many of the project's sites keep their data in those, and how many of these are down.
    #[serde(skip_serializing_if = "Option::is_none")]
    stopped_for: Option<(i64, i64)>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    largest: Vec<Largest>,
    /// Its own project, when that is another one.
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<String>,
}

#[derive(Serialize)]
struct Kept {
    kind: DatabaseKind,
    version: Option<String>,
    count: i64,
    /// Only when the size of every one of them is known.
    bytes: Option<i64>,
}

#[derive(Serialize)]
struct Largest {
    name: String,
    bytes: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkState {
    /// The database server answers, no program that these sites use is known to be stopped, and at least
    /// one of the sites is up.
    Works,
    /// The database server does not answer, or it says that the program does not run.
    Broken,
    /// Nothing is connected yet.
    Waiting,
    /// The two are connected, and no site uses that yet.
    Ready,
    /// None of the sites is up, but nothing says that the database is why.
    Unknown,
}

#[derive(Serialize)]
pub struct Link {
    server_id: Uuid,
    database_server_id: Uuid,
    state: LinkState,
    /// How most of the sites reach it: `private` or `public`.
    network: Option<String>,
    sites: i64,
    up: i64,
    down: i64,
    /// Both servers are ready, and nobody has connected them.
    can_connect: bool,
    /// The two as a pair, when another test may find a private network by now.
    #[serde(skip_serializing_if = "Option::is_none")]
    test_again: Option<Uuid>,
}

#[derive(Serialize)]
pub struct MapSite {
    id: Uuid,
    name: String,
    domain: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    favicon_url: Option<String>,
    runtime: Runtime,
    status: SiteStatus,
    server_id: Uuid,
    database: Option<MapDatabase>,
}

#[derive(Serialize)]
struct MapDatabase {
    server_id: Uuid,
    name: String,
    kind: DatabaseKind,
    /// The last known size, and when that was.
    bytes: Option<i64>,
    measured_at: Option<Timestamp>,
}

/// The project's sites with the same place for the app and for the data.
#[derive(Default, db::FromRow)]
struct Group {
    server_id: i64,
    /// Where the data is. None for sites without a database.
    keeper_id: Option<i64>,
    remote: bool,
    kind: String,
    network: Option<String>,
    sites: i64,
    up: i64,
    down: i64,
    databases: i64,
    sized: i64,
    bytes: i64,
}

impl Group {
    fn program(&self) -> DatabaseKind {
        DatabaseKind::from_key(&self.kind).unwrap_or_default()
    }
}

impl ProjectMap {
    pub async fn load(project: &Project) -> laravel::Result<Self> {
        let (groups, servers) = task::try_join!(groups(project), Box::pin(servers(project)))?;
        let (programs, stopped, pairs) = task::try_join!(
            Server::programs_of(&servers),
            stopped(&servers, &groups),
            pairs(&servers)
        )?;
        let links = links(&servers, &groups, &stopped, &pairs);
        let total = groups.iter().map(|group| group.sites).sum();
        let (sites, largest) = if in_detail(&servers, &links, total) {
            let most = if total <= SITES_IN_DETAIL {
                SITES_IN_DETAIL
            } else {
                match servers.len() {
                    1 => SITES_IN_DETAIL,
                    2 => 8,
                    _ => 5,
                }
            };
            (Some(Box::pin(sites(project, &servers, most)).await?), HashMap::new())
        } else {
            (None, largest(project).await?)
        };
        Ok(Self {
            servers: cards(project, servers, &groups, programs, stopped, largest),
            links,
            sites,
        })
    }
}

async fn groups(project: &Project) -> laravel::Result<Vec<Group>> {
    let project_id = i64::try_from(project.id)?;
    let unchecked = Unchecked::of_team(project.team_id).await?.ids();
    db::query!(
        "SELECT s.server_id,
            CASE s.database WHEN 'server' THEN s.database_server_id WHEN 'local' THEN s.server_id END AS keeper_id,
            s.database = 'server' AS remote, s.database_kind AS kind, s.database_network AS network,
            count(*) AS sites,
            count(*) FILTER (WHERE s.status = 'up' AND NOT s.id = ANY({unchecked}::bigint[])) AS up,
            count(*) FILTER (WHERE s.status = 'down') AS down,
            count(d.id) AS databases, count(d.bytes) AS sized, coalesce(sum(d.bytes), 0)::bigint AS bytes
         FROM sites s LEFT JOIN site_databases d ON d.site_id = s.id
         WHERE s.project_id = {project_id} GROUP BY 1, 2, 3, 4, 5"
    )
    .select_as::<Group>()
    .await
}

/// The project's servers, and those of other projects that run its sites or keep their data.
async fn servers(project: &Project) -> laravel::Result<Vec<Server>> {
    let mine = || Site::in_project(project.team_id, Some(project.id));
    let mut servers = Server::query()
        .filter(Server::team_id.eq(project.team_id))
        .filter(
            Server::project_id.eq(project.id)
                | Server::id.is_in(mine().select_column(Site::server_id))
                | Server::id.is_in(
                    mine()
                        .filter(Site::database_server_id.is_not_null())
                        .select_column(Site::database_server_id),
                ),
        )
        .with(Server::project)
        .order_by(Server::name)
        .order_by(Server::id)
        .get()
        .await?;
    Server::load_latest_metric(&mut servers).await?;
    Ok(servers)
}

/// The database programs that do not run, by the ID of the server. Those that sites use are asked every
/// minute; of the others only the last reading says it, as it does for an older agent.
async fn stopped(servers: &[Server], groups: &[Group]) -> laravel::Result<HashMap<u64, Vec<DatabaseKind>>> {
    let ids: Vec<u64> = servers.iter().map(|server| server.id).collect();
    let now = laravel::now().timestamp();
    let reports = ServerDatabaseReport::query()
        .filter(ServerDatabaseReport::server_id.is_in(ids))
        .get()
        .await?;
    let mut stopped = database_answers::stopped_kinds(servers).await?;
    let asked: HashSet<u64> = servers
        .iter()
        .filter(|server| database_answers::supported(server))
        .map(|server| server.id)
        .collect();
    let used: HashSet<(Option<i64>, DatabaseKind)> =
        groups.iter().map(|group| (group.keeper_id, group.program())).collect();
    for report in reports {
        if report.answered_at.diff_in_seconds(&now) > REPORT_FRESH_SECONDS {
            continue;
        }
        let here = stopped.entry(report.server_id).or_default();
        let id = Some(report.server_id.cast_signed());
        for program in report.programs.0.iter().filter(|program| !program.running) {
            let known = asked.contains(&report.server_id) && used.contains(&(id, program.kind));
            if !known && !here.contains(&program.kind) {
                here.push(program.kind);
            }
        }
    }
    Ok(stopped)
}

async fn pairs(servers: &[Server]) -> laravel::Result<Vec<ServerPair>> {
    if !servers.iter().any(|server| server.role == ServerRole::Database) {
        return Ok(Vec::new());
    }
    ServerPair::query()
        .filter(ServerPair::app_server_id.is_in(servers.iter().map(|server| server.id)))
        .get()
        .await
}

fn links(
    servers: &[Server],
    groups: &[Group],
    stopped: &HashMap<u64, Vec<DatabaseKind>>,
    pairs: &[ServerPair],
) -> Vec<Link> {
    let by_id: HashMap<i64, &Server> = servers.iter().map(|server| (server.id.cast_signed(), server)).collect();
    let mut used: BTreeMap<(i64, i64), Vec<&Group>> = BTreeMap::new();
    for group in groups.iter().filter(|group| group.remote) {
        if let Some(keeper) = group.keeper_id {
            used.entry((group.server_id, keeper)).or_default().push(group);
        }
    }
    let mut links: Vec<(&str, &str, Link)> = used
        .into_iter()
        .filter_map(|((app, keeper), groups)| {
            let (app, keeper) = (*by_id.get(&app)?, *by_id.get(&keeper)?);
            let off = stopped.get(&keeper.id).map_or(&[][..], Vec::as_slice);
            Some((app.name.as_str(), keeper.name.as_str(), link(app, keeper, off, &groups)))
        })
        .collect();

    for pair in pairs {
        let ids = (pair.app_server_id.cast_signed(), pair.database_server_id.cast_signed());
        let (Some(app), Some(keeper)) = (by_id.get(&ids.0), by_id.get(&ids.1)) else {
            continue;
        };
        let is_theirs = |link: &Link| (link.server_id, link.database_server_id) == (app.public_id, keeper.public_id);
        if !links.iter().any(|(_, _, link)| is_theirs(link)) {
            let mut link = link(app, keeper, &[], &[]);
            if !pair.known() {
                link.state = LinkState::Unknown;
            } else if pair.state == PairState::Connected {
                link.network = pair.network.and_then(|network| match network {
                    PairNetwork::Private => Some("private".to_owned()),
                    PairNetwork::Encrypted => Some("public".to_owned()),
                    PairNetwork::Unknown => None,
                });
                if link.state == LinkState::Waiting {
                    link.state = LinkState::Ready;
                }
                link.test_again = server_pairs::can_test_again(pair, false).then_some(pair.public_id);
            }
            links.push((app.name.as_str(), keeper.name.as_str(), link));
        }
    }

    // A new app server belongs to the project's database server, when there is no doubt which one.
    let mut keepers = servers.iter().filter(|server| server.role == ServerRole::Database);
    if let (Some(keeper), None) = (keepers.next(), keepers.next()) {
        let linked: HashSet<Uuid> = links.iter().map(|(_, _, link)| link.server_id).collect();
        let alone = servers
            .iter()
            .filter(|server| server.role == ServerRole::App && !linked.contains(&server.public_id));
        let taken = pairs.iter().any(|pair| pair.database_server_id == keeper.id)
            || groups
                .iter()
                .any(|group| group.remote && group.keeper_id == Some(keeper.id.cast_signed()));
        let new: Vec<_> = alone
            .map(|app| {
                let mut link = link(app, keeper, &[], &[]);
                link.can_connect = !taken
                    && app.project_id == keeper.project_id
                    && app.known_status() == ServerStatus::Ready
                    && keeper.known_status() == ServerStatus::Ready
                    && !pairs.iter().any(|pair| pair.app_server_id == app.id);
                (app.name.as_str(), keeper.name.as_str(), link)
            })
            .collect();
        links.extend(new);
    }
    links.sort_by_key(|(app, keeper, link)| (*app, link.server_id, Reverse(link.sites), *keeper));
    links.into_iter().map(|(_, _, link)| link).collect()
}

/// `off` are the programs of the database server that do not run.
fn link(app: &Server, keeper: &Server, off: &[DatabaseKind], groups: &[&Group]) -> Link {
    let sum = |count: fn(&Group) -> i64| groups.iter().map(|group| count(group)).sum::<i64>();
    let up = sum(|group| group.up);
    let mut networks: BTreeMap<&str, i64> = BTreeMap::new();
    for group in groups {
        if let Some(network) = &group.network {
            *networks.entry(network).or_default() += group.sites;
        }
    }
    let network = networks.into_iter().max_by_key(|(_, sites)| *sites);
    let state = if keeper.unreachable_since().is_some() || groups.iter().any(|group| off.contains(&group.program())) {
        LinkState::Broken
    } else if network.is_none()
        || app.known_status() != ServerStatus::Ready
        || keeper.known_status() != ServerStatus::Ready
    {
        LinkState::Waiting
    } else if up > 0 && app.unreachable_since().is_none() {
        LinkState::Works
    } else {
        LinkState::Unknown
    };
    Link {
        server_id: app.public_id,
        database_server_id: keeper.public_id,
        state,
        network: network.map(|(network, _)| network.to_owned()),
        sites: sum(|group| group.sites),
        up,
        down: sum(|group| group.down),
        can_connect: false,
        test_again: None,
    }
}

/// Whether the sites have rows, or the servers only say how many they have.
fn in_detail(servers: &[Server], links: &[Link], sites: i64) -> bool {
    let apps: HashSet<Uuid> = links.iter().map(|link| link.server_id).collect();
    let keepers: HashSet<Uuid> = links.iter().map(|link| link.database_server_id).collect();
    let one_group = keepers.len() == 1 && apps.len() <= APPS_IN_DETAIL && servers.len() == apps.len() + 1;
    servers.len() <= 1 || one_group || (servers.len() <= SERVERS_IN_DETAIL && sites <= SITES_IN_DETAIL)
}

/// Problems first, then by name, at most `most` of each server.
async fn sites(project: &Project, servers: &[Server], most: i64) -> laravel::Result<Vec<MapSite>> {
    let public: HashMap<u64, Uuid> = servers.iter().map(|server| (server.id, server.public_id)).collect();
    let project_id = i64::try_from(project.id)?;
    let ids: Vec<i64> = db::query!(
        "SELECT id FROM (
            SELECT id, row_number() OVER (PARTITION BY server_id ORDER BY
                array_position(ARRAY['down', 'deploying', 'waiting', 'up'], status::text), name, id) AS place
            FROM sites WHERE project_id = {project_id}
         ) AS placed WHERE place <= {most}"
    )
    .select_as()
    .await?;
    let ids: Vec<u64> = ids.into_iter().map(i64::cast_unsigned).collect();
    let mut sites = Site::query()
        .filter(Site::id.is_in(ids))
        .order_by(db::raw!(
            "array_position(ARRAY['down', 'deploying', 'waiting', 'up'], status::text)"
        ))
        .order_by(Site::name)
        .order_by(Site::id)
        .with((Site::favicon_version, Site::databases))
        .get()
        .await?;
    show_unchecked(&mut sites).await?;
    Ok(sites
        .into_iter()
        .filter_map(|site| {
            let keeper = match site.database.as_str() {
                "local" => Some(site.server_id),
                "server" => site.database_server_id,
                _ => None,
            };
            let known = site.databases.first();
            let database = keeper.and_then(|keeper| {
                Some(MapDatabase {
                    server_id: *public.get(&keeper)?,
                    name: known.map_or_else(|| site.database_name(), |database| database.name.clone()),
                    kind: site.database_program(),
                    bytes: known.and_then(|database| database.bytes),
                    measured_at: known.and_then(|database| database.measured_at),
                })
            });
            Some(MapSite {
                id: site.public_id,
                favicon_url: site.favicon_url(),
                runtime: site.runtime,
                status: site.status,
                server_id: *public.get(&site.server_id)?,
                database,
                name: site.name,
                domain: site.domain,
            })
        })
        .collect())
}

/// The biggest databases of each database server, by its ID.
async fn largest(project: &Project) -> laravel::Result<HashMap<i64, Vec<Largest>>> {
    let project_id = i64::try_from(project.id)?;
    let rows: Vec<(i64, String, i64)> = db::query!(
        "SELECT server_id, name, bytes FROM (
            SELECT s.database_server_id AS server_id, s.name, d.bytes,
                row_number() OVER (PARTITION BY s.database_server_id ORDER BY d.bytes DESC, s.name) AS place
            FROM sites s JOIN site_databases d ON d.site_id = s.id
            WHERE s.project_id = {project_id} AND s.database = 'server' AND d.bytes IS NOT NULL
         ) AS placed WHERE place <= {LARGEST} ORDER BY server_id, place"
    )
    .select_as()
    .await?;
    let mut largest: HashMap<i64, Vec<Largest>> = HashMap::new();
    for (server_id, name, bytes) in rows {
        largest.entry(server_id).or_default().push(Largest { name, bytes });
    }
    Ok(largest)
}

/// What a server keeps for these sites, by program. A program without a database is left out on a server
/// that also runs sites: every one of those has PostgreSQL.
fn kept(server: &Server, groups: &[Group], programs: &[ServerProgram]) -> Vec<Kept> {
    let version = |kind| {
        let ready = |program: &&ServerProgram| program.kind == kind && program.state == ProgramState::Ready;
        programs.iter().find(ready).map(|program| program.version.clone())
    };
    DatabaseKind::ALL
        .into_iter()
        .filter_map(|kind| {
            let mine = groups
                .iter()
                .filter(|group| group.keeper_id == Some(server.id.cast_signed()) && group.program() == kind);
            let (count, sized, bytes) = mine.fold((0, 0, 0), |(count, sized, bytes), group| {
                (count + group.databases, sized + group.sized, bytes + group.bytes)
            });
            let version = version(kind);
            let idle = server.role == ServerRole::Database && version.is_some();
            (count > 0 || idle).then_some(Kept {
                kind,
                version,
                count,
                bytes: (count > 0 && sized == count).then_some(bytes),
            })
        })
        .collect()
}

fn cards(
    project: &Project,
    servers: Vec<Server>,
    groups: &[Group],
    mut programs: HashMap<u64, Vec<ServerProgram>>,
    mut stopped: HashMap<u64, Vec<DatabaseKind>>,
    mut largest: HashMap<i64, Vec<Largest>>,
) -> Vec<MapServer> {
    let now = laravel::now().timestamp();
    servers
        .into_iter()
        .map(|server| {
            let id = server.id.cast_signed();
            let here = || groups.iter().filter(|group| group.server_id == id);
            let unreachable_since = server.unreachable_since();
            // The last one still says something about a server that stopped answering.
            let reading = server.latest_metric.as_ref().filter(|metric| {
                unreachable_since.is_some() || metric.captured_at.diff_in_seconds(&now) <= METRICS_FRESH_SECONDS
            });
            let stopped = stopped.remove(&server.id).unwrap_or_default();
            let hit = groups
                .iter()
                .filter(|group| group.keeper_id == Some(id) && stopped.contains(&group.program()))
                .fold((0, 0), |(sites, down), group| (sites + group.sites, down + group.down));
            MapServer {
                id: server.public_id,
                role: server.role,
                status: server.known_status(),
                new_sites: server.runs_panel.then_some(server.new_site_refusal().is_none()),
                provider: server.provider.clone(),
                unreachable_since,
                reached_at: server.reached_at,
                open_alerts: server.metric_alerts.open(),
                sites: here().map(|group| group.sites).sum(),
                sites_down: here().map(|group| group.down).sum(),
                memory: reading.and_then(|metric| metric.mem_used_bytes.zip(metric.mem_total_bytes)),
                storage: reading.and_then(|metric| metric.disk_bytes()),
                databases: kept(&server, groups, &programs.remove(&server.id).unwrap_or_default()),
                stopped_for: (!stopped.is_empty()).then_some(hit),
                stopped,
                largest: largest.remove(&id).unwrap_or_default(),
                project: (server.project_id != project.id).then(|| server.project.name.clone()),
                region: server.region,
                name: server.name,
            }
        })
        .collect()
}
