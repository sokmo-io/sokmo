//! What the overview says of a team of any size: how its sites are, what is wrong with one line for each
//! cause, and the servers that have something to see.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};

use laravel::db;
use laravel::str::Uuid;
use laravel::task;
use laravel::time::{Dates, Timestamp, ToSpan};
use serde::Serialize;
use sokmo_engine::database::DatabaseKind;

use crate::actions::database_answers;
use crate::actions::health::Unchecked;
use crate::http::resources::METRICS_FRESH_SECONDS;
use crate::models::{Server, ServerMetric, ServerRole, ServerStatus, SiteStatus};

/// A site that answers slower than this is slow. The pages have the same number in `ServerRack.tsx`.
pub const SLOW_MS: i32 = 500;
/// From this many failing sites on one server, the server is the line.
const FOLD_FROM: usize = 3;
/// More servers with the same problem than this are one line.
const SERVERS_TO: usize = 3;
/// The page gets this many lines, and the total.
const TROUBLES: usize = 20;
/// A line names this many sites or servers.
const NAMES: usize = 4;
/// At most this many servers have a line of their own.
const SERVERS: usize = 6;
/// Every site that is not up has a mark, and this many that are.
const GOOD_MARKS: usize = 300;
/// The sites have a list of their own up to this many, or when they are all on one server.
pub const LISTED_SITES: usize = 10;

/// A site that went down this soon after its last deploy began went down after a deploy.
const AFTER_DEPLOY_MINUTES: i64 = 15;

pub fn went_down_after_deploy(deployed_at: Option<Timestamp>, down_since: Option<Timestamp>) -> bool {
    deployed_at.zip(down_since).is_some_and(|(deployed_at, down_since)| {
        deployed_at <= down_since && down_since <= deployed_at.plus(AFTER_DEPLOY_MINUTES.minutes())
    })
}

pub struct FleetMap {
    pub states: States,
    pub last_check: Option<Timestamp>,
    pub troubles: Vec<Trouble>,
    pub troubles_total: usize,
    pub servers: ServerCounts,
    pub map: ServerMap,
    /// How full each server is that was measured lately.
    pub usage: Vec<ServerUsage>,
    /// The sites of the short list, by ID.
    pub listed: Vec<u64>,
}

#[derive(Clone, Copy, Default, Serialize)]
pub struct States {
    pub down: usize,
    pub slow: usize,
    pub deploying: usize,
    pub unchecked: usize,
    pub waiting: usize,
    pub up: usize,
}

impl States {
    pub fn total(&self) -> usize {
        self.down + self.slow + self.deploying + self.waiting + self.unchecked + self.up
    }

    fn of<'a>(sites: impl IntoIterator<Item = &'a FoundSite>) -> Self {
        let mut states = Self::default();
        for site in sites {
            *match site.state() {
                State::Down => &mut states.down,
                State::Slow => &mut states.slow,
                State::Deploying => &mut states.deploying,
                State::Waiting => &mut states.waiting,
                State::Unchecked => &mut states.unchecked,
                State::Up => &mut states.up,
            } += 1;
        }
        states
    }

    fn unsettled(&self) -> bool {
        self.total() > self.up
    }
}

#[derive(Default, Serialize)]
pub struct ServerCounts {
    pub total: usize,
    pub waiting: usize,
    pub unreachable: usize,
    pub failed: usize,
    /// Those with a database program that takes no connections.
    pub stopped: usize,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Trouble {
    AfterDeploy {
        sites: usize,
        names: Vec<String>,
        /// When the last of them went down.
        since: Option<Timestamp>,
    },
    /// Several sites that are down with the same answer.
    SameAnswer {
        /// 0 when there was none.
        status_code: i32,
        sites: usize,
        names: Vec<String>,
        /// When the last of them went down.
        since: Option<Timestamp>,
    },
    /// Several failing sites on one server that answers.
    Sites {
        server_id: Uuid,
        server_name: String,
        sites: usize,
        down: usize,
        since: Option<Timestamp>,
    },
    Site {
        id: Uuid,
        name: String,
        server_name: String,
        problem: Problem,
        since: Option<Timestamp>,
        after_deploy: bool,
        /// Of its last check; 0 when there was no answer.
        status_code: Option<i32>,
    },
    Unreachable {
        server_id: Uuid,
        server_name: String,
        since: Option<Timestamp>,
        sites: usize,
        down: usize,
    },
    SetupFailed {
        server_id: Uuid,
        server_name: String,
        step: i16,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        runs_panel: bool,
    },
    /// The database programs of a server that take no connections.
    Database {
        server_id: Uuid,
        server_name: String,
        programs: Vec<DatabaseKind>,
        since: Option<Timestamp>,
        /// How many sites use them, on any server, and how many of those are down.
        sites: i64,
        down: i64,
    },
    Alerts {
        server_id: Uuid,
        server_name: String,
        alerts: Vec<&'static str>,
        /// While the last measurement is fresh.
        #[serde(skip_serializing_if = "Option::is_none")]
        levels: Option<Levels>,
    },
    /// Many servers with the same problem.
    Servers {
        problem: ServerProblem,
        servers: usize,
        names: Vec<String>,
    },
    Slow {
        sites: usize,
        /// The slowest first.
        slowest: Vec<SlowSite>,
    },
    Restart {
        servers: usize,
        names: Vec<String>,
        /// The only one.
        #[serde(skip_serializing_if = "Option::is_none")]
        server_id: Option<Uuid>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerProblem {
    Unreachable,
    Failed,
    Database,
    Alerts,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    Down,
    SetupFailed,
    RemovalFailed,
}

#[derive(Serialize)]
pub struct Levels {
    cpu: Option<f32>,
    memory: Option<i16>,
    disk: Option<i16>,
    disk_bytes: Option<(i64, i64)>,
}

#[derive(Serialize)]
pub struct ServerUsage {
    id: Uuid,
    name: String,
    cpu: Option<f32>,
    memory: Option<i16>,
    disk: Option<i16>,
}

#[derive(Serialize)]
pub struct SlowSite {
    id: Uuid,
    name: String,
    response_ms: i32,
}

#[derive(Serialize)]
pub struct ServerMap {
    /// The worst first, then by name.
    servers: Vec<MapServer>,
    /// The servers without a line.
    rest: Option<Rest>,
}

#[derive(Serialize)]
struct Rest {
    servers: usize,
    states: States,
    /// Some have something to see.
    unsettled: bool,
}

#[derive(Serialize)]
struct MapServer {
    id: Uuid,
    name: String,
    role: ServerRole,
    status: ServerStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    unreachable_since: Option<Timestamp>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    open_alerts: Vec<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    stopped: Vec<DatabaseKind>,
    states: States,
    /// Sites that are down, or that could not be set up or deleted.
    failing: usize,
    /// The worst first, then by name.
    sites: Vec<MapSite>,
}

#[derive(Serialize)]
struct MapSite {
    id: Uuid,
    name: String,
    state: State,
}

/// How a site is, the worst first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
enum State {
    Down,
    Slow,
    Deploying,
    Unchecked,
    Waiting,
    Up,
}

#[derive(db::FromRow)]
struct FoundSite {
    id: i64,
    public_id: Uuid,
    server_id: i64,
    name: String,
    status: SiteStatus,
    deploying: bool,
    setup_failed: bool,
    removal_failed: bool,
    down_since: Option<Timestamp>,
    deployed_at: Option<Timestamp>,
    status_code: Option<i32>,
    response_ms: Option<i32>,
    checked_at: Option<Timestamp>,
}

impl FoundSite {
    fn state(&self) -> State {
        match self.status.with_deploy(self.deploying) {
            SiteStatus::Down => State::Down,
            SiteStatus::Deploying => State::Deploying,
            SiteStatus::Waiting => State::Waiting,
            SiteStatus::Unchecked | SiteStatus::Unknown => State::Unchecked,
            SiteStatus::Up if self.response_ms.is_some_and(|ms| ms >= SLOW_MS) => State::Slow,
            SiteStatus::Up => State::Up,
        }
    }

    fn problem(&self) -> Option<Problem> {
        if self.status == SiteStatus::Down {
            Some(Problem::Down)
        } else if self.removal_failed {
            Some(Problem::RemovalFailed)
        } else {
            self.setup_failed.then_some(Problem::SetupFailed)
        }
    }

    /// The answer of a site that is down; 0 when there was none.
    fn failed_answer(&self) -> Option<i32> {
        self.status_code
            .filter(|code| self.status == SiteStatus::Down && *code != 200)
    }

    fn after_deploy(&self) -> bool {
        went_down_after_deploy(self.deployed_at, self.down_since)
    }
}

struct Host {
    server: Server,
    stopped: Option<StoppedPrograms>,
    sites: Vec<FoundSite>,
}

impl Host {
    fn count(&self, matches: impl Fn(&FoundSite) -> bool) -> usize {
        self.sites.iter().filter(|site| matches(site)).count()
    }

    /// Its failing sites, without those of the line about a deploy.
    fn own(&self, deploy_line: bool) -> Vec<&FoundSite> {
        self.sites
            .iter()
            .filter(|site| site.problem().is_some() && !(deploy_line && site.after_deploy()))
            .collect()
    }

    /// The same, while they are too few to be a line about this server.
    fn alone(&self, deploy_line: bool) -> Vec<&FoundSite> {
        let own = self.own(deploy_line);
        if own.len() < FOLD_FROM { own } else { Vec::new() }
    }

    fn down(&self) -> usize {
        self.count(|site| site.status == SiteStatus::Down)
    }

    fn failing(&self) -> usize {
        self.count(|site| site.problem().is_some())
    }

    fn metric(&self) -> Option<&ServerMetric> {
        let now = laravel::now().timestamp();
        self.server.latest_metric.as_ref().filter(|metric| {
            self.server.unreachable_since().is_none()
                && metric.captured_at.diff_in_seconds(&now) <= METRICS_FRESH_SECONDS
        })
    }

    /// The lowest is the worst; `None` with nothing to see.
    fn rank(&self) -> Option<(u8, Reverse<usize>)> {
        let states = States::of(&self.sites);
        let failing = self.failing();
        let (rank, sites) = if self.server.unreachable_since().is_some() {
            (0, states.down)
        } else if self.server.known_status() == ServerStatus::Failed {
            (1, 0)
        } else if self.stopped.is_some() {
            (2, states.down)
        } else if states.down > 0 {
            (3, states.down)
        } else if failing > 0 {
            (4, failing)
        } else if !self.server.metric_alerts.open().is_empty() {
            (5, 0)
        } else if states.slow > 0 {
            (6, states.slow)
        } else if self.server.known_status() != ServerStatus::Ready {
            (7, 0)
        } else if states.unsettled() {
            (8, states.deploying)
        } else {
            return None;
        };
        Some((rank, Reverse(sites)))
    }
}

#[derive(Clone, Default)]
struct StoppedPrograms {
    programs: Vec<DatabaseKind>,
    since: Option<Timestamp>,
    sites: i64,
    down: i64,
}

impl StoppedPrograms {
    /// By the ID of the server.
    async fn on(servers: &[Server]) -> laravel::Result<HashMap<u64, Self>> {
        let ids: Vec<u64> = servers.iter().map(|server| server.id).collect();
        let mut found = HashMap::new();
        for (id, monitors) in database_answers::stopped_on(&ids).await? {
            let mut here = Self {
                since: monitors.iter().map(|monitor| monitor.failing_since).min(),
                ..Self::default()
            };
            for monitor in &monitors {
                let (sites, down) = database_answers::uses(id, monitor.program()).await?;
                here.programs.push(monitor.program());
                here.sites += sites;
                here.down += down;
            }
            found.insert(id, here);
        }
        Ok(found)
    }
}

impl FleetMap {
    pub async fn of(team_id: u64, project_id: Option<u64>) -> laravel::Result<Self> {
        let (found, mut servers) = task::try_join!(
            sites(team_id, project_id),
            Server::serving_project(team_id, project_id)
                .order_by(Server::name)
                .order_by(Server::id)
                .get(),
        )?;
        Server::load_latest_metric(&mut servers).await?;
        let mut stopped = StoppedPrograms::on(&servers).await?;
        let states = States::of(&found);
        let last_check = found.iter().filter_map(|site| site.checked_at).max();

        let mut by_server: HashMap<i64, Vec<FoundSite>> = HashMap::new();
        for site in found {
            by_server.entry(site.server_id).or_default().push(site);
        }
        let mut hosts: Vec<Host> = servers
            .into_iter()
            .map(|server| Host {
                sites: by_server.remove(&server.id.cast_signed()).unwrap_or_default(),
                stopped: stopped.remove(&server.id),
                server,
            })
            .collect();
        hosts.sort_by_cached_key(|host| host.rank().unwrap_or((u8::MAX, Reverse(0))));
        for host in &mut hosts {
            host.sites.sort_by_key(FoundSite::state);
        }

        let with_status = |status| hosts.iter().filter(|host| host.server.known_status() == status).count();
        let servers = ServerCounts {
            total: hosts.len(),
            waiting: with_status(ServerStatus::Waiting),
            failed: with_status(ServerStatus::Failed),
            unreachable: hosts
                .iter()
                .filter(|host| host.server.unreachable_since().is_some())
                .count(),
            stopped: stopped_hosts(&hosts).len(),
        };
        let mut troubles = troubles(&hosts);
        let troubles_total = troubles.len();
        troubles.truncate(TROUBLES);
        Ok(Self {
            listed: listed(&hosts, states.total()),
            states,
            last_check,
            troubles,
            troubles_total,
            servers,
            usage: hosts
                .iter()
                .filter_map(|host| {
                    let metric = host.metric()?;
                    Some(ServerUsage {
                        id: host.server.public_id,
                        name: host.server.name.clone(),
                        cpu: metric.cpu_percent(),
                        memory: metric.mem_used_percent,
                        disk: metric.disk_used_percent(),
                    })
                })
                .collect(),
            map: ServerMap::new(hosts, troubles_total),
        })
    }
}

async fn sites(team_id: u64, project_id: Option<u64>) -> laravel::Result<Vec<FoundSite>> {
    let unchecked = Unchecked::of_team(team_id).await?;
    let (team_id, project) = (i64::try_from(team_id)?, project_id.map(i64::try_from).transpose()?);
    let mut sites: Vec<FoundSite> = db::query!(
        "SELECT s.id, s.public_id, s.server_id, s.name, s.status, m.down_since,
            EXISTS (
                SELECT 1 FROM deployments d WHERE d.site_id = s.id AND d.status NOT IN ('succeeded', 'failed', 'rolled_back')
                    AND (d.finished_at IS NULL OR d.status IN ('queued', 'running'))
            ) AS deploying,
            s.setup_status = 'failed' AS setup_failed, s.removal_error IS NOT NULL AS removal_failed,
            live.created_at AS deployed_at, c.status_code, c.response_ms, c.checked_at
         FROM sites s
         LEFT JOIN site_monitors m ON m.site_id = s.id AND s.status = 'down'
         LEFT JOIN LATERAL (
            SELECT status_code, response_ms, checked_at FROM health_checks
            WHERE site_id = s.id ORDER BY checked_at DESC, id DESC LIMIT 1
         ) AS c ON true
         LEFT JOIN LATERAL (
            SELECT created_at FROM deployments
            WHERE s.status = 'down' AND release_id = s.current_release_id AND status = 'succeeded'
            ORDER BY id DESC LIMIT 1
         ) AS live ON true
         WHERE s.team_id = {team_id} AND ({project}::bigint IS NULL OR s.project_id = {project})
         ORDER BY s.name, s.id"
    )
    .select_as()
    .await?;
    for site in &mut sites {
        site.status = unchecked.status(site.id.cast_unsigned(), site.status);
    }
    Ok(sites)
}

fn listed(hosts: &[Host], sites: usize) -> Vec<u64> {
    let with_sites = hosts.iter().filter(|host| !host.sites.is_empty()).count();
    if sites > LISTED_SITES && with_sites > 1 {
        return Vec::new();
    }
    let mut all: Vec<&FoundSite> = hosts.iter().flat_map(|host| &host.sites).collect();
    all.sort_by(|a, b| a.state().cmp(&b.state()).then_with(|| a.name.cmp(&b.name)));
    all.iter()
        .take(LISTED_SITES)
        .map(|site| site.id.cast_unsigned())
        .collect()
}

fn names<'a>(names: impl Iterator<Item = &'a String>) -> Vec<String> {
    names.take(NAMES).cloned().collect()
}

/// One line for each cause: databases that stopped, what is down, with the most sites first, then servers, then what can wait.
fn troubles(hosts: &[Host]) -> Vec<Trouble> {
    let mut lines = stopped_databases(hosts);
    lines.extend(down(hosts));
    lines.extend(failed_servers(hosts));
    lines.extend(warnings(hosts));
    lines
}

fn down(hosts: &[Host]) -> Vec<Trouble> {
    let mut lines: Vec<((usize, Option<Timestamp>), Trouble)> = Vec::new();
    let mut unfinished = Vec::new();

    let after_deploy: Vec<&FoundSite> = hosts
        .iter()
        .flat_map(|host| &host.sites)
        .filter(|site| site.after_deploy())
        .collect();
    let together = after_deploy.len() > 1;
    if together {
        let since = after_deploy.iter().filter_map(|site| site.down_since).max();
        let line = Trouble::AfterDeploy {
            sites: after_deploy.len(),
            names: names(after_deploy.iter().map(|site| &site.name)),
            since,
        };
        lines.push(((after_deploy.len(), since), line));
    }

    let reachable = || hosts.iter().filter(|host| host.server.unreachable_since().is_none());
    let mut alone: BTreeMap<i32, usize> = BTreeMap::new();
    for site in reachable().flat_map(|host| host.alone(together)) {
        if let Some(code) = site.failed_answer() {
            *alone.entry(code).or_default() += 1;
        }
    }
    alone.retain(|_, sites| *sites >= FOLD_FROM);
    for code in alone.keys() {
        // The link shows all of them, so they all count.
        let same: Vec<&FoundSite> = hosts
            .iter()
            .flat_map(|host| &host.sites)
            .filter(|site| site.failed_answer() == Some(*code))
            .collect();
        let since = same.iter().filter_map(|site| site.down_since).max();
        let line = Trouble::SameAnswer {
            status_code: *code,
            sites: same.len(),
            names: names(same.iter().map(|site| &site.name)),
            since,
        };
        lines.push(((same.len(), since), line));
    }

    for host in reachable() {
        let Host { server, sites, .. } = host;
        if host.own(together).len() >= FOLD_FROM {
            // The link shows all of them, so they all count.
            let (down, failing) = (host.down(), host.failing());
            let since = sites.iter().filter_map(|site| site.down_since).min();
            let line = Trouble::Sites {
                server_id: server.public_id,
                server_name: server.name.clone(),
                sites: failing,
                down,
                since,
            };
            lines.push(((down, since), line));
            continue;
        }
        for site in host.alone(together) {
            if site.failed_answer().is_some_and(|code| alone.contains_key(&code)) {
                continue;
            }
            let Some(problem) = site.problem() else { continue };
            let line = Trouble::Site {
                id: site.public_id,
                name: site.name.clone(),
                server_name: server.name.clone(),
                problem,
                since: site.down_since,
                after_deploy: site.after_deploy(),
                status_code: site.status_code,
            };
            if site.status == SiteStatus::Down {
                lines.push(((1, site.down_since), line));
            } else {
                unfinished.push(line);
            }
        }
    }
    lines.sort_by_key(|(worst, _)| Reverse(*worst));
    lines.into_iter().map(|(_, line)| line).chain(unfinished).collect()
}

/// One line each, or one for them all.
fn fold(hosts: &[&Host], problem: ServerProblem, line: impl Fn(&Host) -> Trouble) -> Vec<Trouble> {
    if hosts.len() > SERVERS_TO {
        return vec![Trouble::Servers {
            problem,
            servers: hosts.len(),
            names: names(hosts.iter().map(|host| &host.server.name)),
        }];
    }
    hosts.iter().map(|host| line(host)).collect()
}

fn failed_servers(hosts: &[Host]) -> Vec<Trouble> {
    let unreachable: Vec<&Host> = hosts
        .iter()
        .filter(|host| host.server.unreachable_since().is_some())
        .collect();
    let failed: Vec<&Host> = hosts
        .iter()
        .filter(|host| host.server.known_status() == ServerStatus::Failed)
        .collect();
    let mut lines = fold(&unreachable, ServerProblem::Unreachable, |host| Trouble::Unreachable {
        server_id: host.server.public_id,
        server_name: host.server.name.clone(),
        since: host.server.unreachable_since(),
        sites: host.sites.len(),
        down: host.down(),
    });
    lines.extend(fold(&failed, ServerProblem::Failed, |host| Trouble::SetupFailed {
        server_id: host.server.public_id,
        server_name: host.server.name.clone(),
        step: host.server.provision_step,
        runs_panel: host.server.runs_panel,
    }));
    lines
}

fn stopped_hosts(hosts: &[Host]) -> Vec<&Host> {
    hosts
        .iter()
        .filter(|host| host.stopped.is_some() && host.server.unreachable_since().is_none())
        .collect()
}

/// Before the sites: it is why some of them are down.
fn stopped_databases(hosts: &[Host]) -> Vec<Trouble> {
    fold(&stopped_hosts(hosts), ServerProblem::Database, |host| {
        let stopped = host.stopped.clone().unwrap_or_default();
        Trouble::Database {
            server_id: host.server.public_id,
            server_name: host.server.name.clone(),
            programs: stopped.programs,
            since: stopped.since,
            sites: stopped.sites,
            down: stopped.down,
        }
    })
}

fn warnings(hosts: &[Host]) -> Vec<Trouble> {
    let alerts: Vec<&Host> = hosts
        .iter()
        .filter(|host| {
            host.server.known_status() == ServerStatus::Ready
                && host.server.unreachable_since().is_none()
                && !host.server.metric_alerts.open().is_empty()
        })
        .collect();
    let mut lines = fold(&alerts, ServerProblem::Alerts, |host| Trouble::Alerts {
        server_id: host.server.public_id,
        server_name: host.server.name.clone(),
        alerts: host.server.metric_alerts.open(),
        levels: host.metric().map(|metric| Levels {
            cpu: metric.cpu_percent(),
            memory: metric.mem_used_percent,
            disk: metric.disk_used_percent(),
            disk_bytes: metric.disk_bytes(),
        }),
    });

    let mut slow: Vec<(&FoundSite, i32)> = hosts
        .iter()
        .flat_map(|host| &host.sites)
        .filter(|site| site.state() == State::Slow)
        .filter_map(|site| Some((site, site.response_ms?)))
        .collect();
    if !slow.is_empty() {
        slow.sort_by_key(|(_, ms)| Reverse(*ms));
        lines.push(Trouble::Slow {
            sites: slow.len(),
            slowest: slow
                .iter()
                .take(NAMES)
                .map(|(site, response_ms)| SlowSite {
                    id: site.public_id,
                    name: site.name.clone(),
                    response_ms: *response_ms,
                })
                .collect(),
        });
    }

    let restart: Vec<&Server> = hosts
        .iter()
        .filter(|host| host.metric().is_some_and(|metric| metric.reboot_required == Some(true)))
        .map(|host| &host.server)
        .collect();
    if !restart.is_empty() {
        lines.push(Trouble::Restart {
            servers: restart.len(),
            names: names(restart.iter().map(|server| &server.name)),
            server_id: match restart[..] {
                [server] => Some(server.public_id),
                _ => None,
            },
        });
    }
    lines
}

impl ServerMap {
    /// Takes the servers with the worst first. Those that are fine only fill the room beside the lines.
    fn new(mut hosts: Vec<Host>, lines: usize) -> Self {
        let unsettled = hosts.iter().filter(|host| host.rank().is_some()).count();
        let shown = if lines == 0 {
            SERVERS
        } else {
            unsettled.max(lines + 1).min(SERVERS)
        };
        // One server gets its own line instead of a line that counts it.
        let shown = if hosts.len() == shown + 1 {
            hosts.len().min(SERVERS)
        } else {
            shown
        };
        let rest = hosts.split_off(shown.min(hosts.len()));
        Self {
            rest: (!rest.is_empty()).then(|| Rest {
                servers: rest.len(),
                states: States::of(rest.iter().flat_map(|host| &host.sites)),
                unsettled: rest.iter().any(|host| host.rank().is_some()),
            }),
            servers: hosts.into_iter().map(MapServer::from).collect(),
        }
    }
}

impl From<Host> for MapServer {
    fn from(host: Host) -> Self {
        let failing = host.failing();
        let Host { server, stopped, sites } = host;
        let states = States::of(&sites);
        Self {
            unreachable_since: server.unreachable_since(),
            open_alerts: server.metric_alerts.open(),
            stopped: stopped.map(|stopped| stopped.programs).unwrap_or_default(),
            id: server.public_id,
            status: server.known_status(),
            name: server.name,
            role: server.role,
            sites: sites
                .into_iter()
                .take(states.total() - states.up + GOOD_MARKS)
                .map(|site| MapSite {
                    state: site.state(),
                    id: site.public_id,
                    name: site.name,
                })
                .collect(),
            states,
            failing,
        }
    }
}
