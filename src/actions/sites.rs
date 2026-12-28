//! Site creation, unit restarts and journals.

mod units;

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use laravel::db::Json;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::str::Uuid;
use laravel::validation::{InvalidInput, Rule, Rules, invalid};
use laravel::{cache, db};
use sokmo_engine::agent::{SHORT_QUEUE_NAME, agent_for_queues, parse_version};
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::php::{PhpState, PhpVersion};
use sokmo_engine::{RemoteCommand, Runner, www_counterpart};

use crate::actions::build_settings;
use crate::actions::database_programs::{self, Asked, Standing};
use crate::actions::server_removal::LoginElsewhere;
use crate::actions::server_visitors::{Checked, Wish};
use crate::actions::{
    database_copies, kept_databases, metrics, open_logins, php_versions, restores, server_builds, server_removal,
    site_changes, site_redis,
};
use crate::jobs::{RemoveSite, SetUpSite};
use crate::models::{
    AuditLog, BuildsOn, Daemon, DaemonKind, DaemonStatus, PHP_PROGRAM, ProgramState, Project, Runtime, Server,
    ServerDatabase, ServerStatus, SetupStatus, Site, SitePolicy, StatusPage, Team, User, VisitorAnswer,
};
use crate::services::commands::{self, Captured};
use crate::services::dns::Resolver;
use crate::services::remote::Connection;
use crate::services::remote::Remote;
use crate::support::redact::Redactor;
use crate::support::site_name;
use crate::support::writes::boxed_transaction;

/// Restarts a person may ask for in a minute, in the panel and through an agent together.
const RESTARTS_PER_MINUTE: u32 = 20;

/// A program of a site, and its state after the restart or why it failed.
type Restarted = (DaemonKind, laravel::Result<String>);

/// Counts a restart that a person asks for, or says that there were too many.
pub async fn may_restart(user: &User) -> laravel::Result<bool> {
    let limit = Limit::per_minute(RESTARTS_PER_MINUTE);
    Ok(rate_limit::attempt(&format!("site:restarts:{}", user.id), limit)
        .await?
        .is_ok())
}

/// The restarts that a person or an agent asks for, in this order. The first that fails is the last.
pub async fn restart_for(
    user: &User,
    remote: &dyn Remote,
    site: &Site,
    kinds: &[DaemonKind],
) -> laravel::Result<Vec<Restarted>> {
    if !may_restart(user).await? {
        return Err(laravel::Error::msg("too many restarts. Try again in a minute."));
    }
    restart_alone(remote, site, kinds, false).await
}

/// Another restart holds the turn of this site, or one whose end nobody saw.
#[derive(Debug, thiserror::Error)]
#[error("another restart of this site may still run. Try again in a few minutes.")]
pub(crate) struct RestartBusy;

/// The connection ended first, and the server goes on with what it was told.
#[derive(Debug, thiserror::Error)]
#[error("the connection to the server ended before it answered. The restart may still run.")]
struct NoAnswer;

/// The turn to restart a site. While one restart runs, no other is sent into it.
pub(crate) struct Turn {
    lock: cache::Lock,
    lost: bool,
    lost_write: bool,
}

impl Turn {
    /// Longer than the longest command, and the time a worker then still has to stop.
    const MINUTES: i64 = 8;
    /// What a job waits for the restart of somebody else.
    const WAIT: Duration = Duration::from_secs(4 * 60);
    /// A write of `.env` without an answer waits up to 50 seconds for another one, and is done a moment later. Shorter
    /// than `WAIT`, so that the next job gets its turn.
    const AFTER_LOST_WRITE: i64 = 90;

    // Not `Lock::get`: it gives the lock back when the request ends early, and the server is still busy then.
    async fn take(site: &Site) -> laravel::Result<Self> {
        let lock = cache::lock(&format!("site:restart:{}", site.id), Self::MINUTES.minutes())?;
        if !lock.acquire().await? {
            return Err(RestartBusy.into());
        }
        Ok(Self {
            lock,
            lost: false,
            lost_write: false,
        })
    }

    /// For a job, which has the time to wait.
    pub(crate) async fn wait(site: &Site) -> laravel::Result<Self> {
        let started = Instant::now();
        loop {
            match Self::take(site).await {
                Err(error) if error.is::<RestartBusy>() && started.elapsed() < Self::WAIT => {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                taken => return taken,
            }
        }
    }

    /// Before each further restart in the same turn. `false`: it is over, and may be with somebody else.
    pub(crate) async fn keep(&self) -> bool {
        self.lock.refresh_for(Self::MINUTES.minutes()).await.unwrap_or(false)
    }

    /// Surely over. A cache that does not answer says nothing, and this turn lasts for minutes.
    pub(crate) async fn is_over(&self) -> bool {
        matches!(self.lock.refresh_for(Self::MINUTES.minutes()).await, Ok(false))
    }

    pub(crate) async fn run(&mut self, runner: &dyn Runner, command: &RemoteCommand) -> laravel::Result<Captured> {
        let answer = commands::capture(runner, command).await;
        self.ended(answer)
    }

    /// For a restart that answers with a state. The other one also takes long lines of an app, which nobody reads.
    async fn run_for_state(&mut self, runner: &dyn Runner, command: &RemoteCommand) -> laravel::Result<Captured> {
        let answer = commands::capture_data(runner, command).await;
        self.ended(answer)
    }

    fn ended(&mut self, answer: laravel::Result<Captured>) -> laravel::Result<Captured> {
        match answer {
            Ok(answer) if !answer.disconnected && !answer.timed_out => Ok(answer),
            Err(error) if commands::never_ran(&error) => Err(error),
            _ => {
                self.lost = true;
                Err(NoAnswer.into())
            }
        }
    }

    /// `.env` can still change on the server, so nothing restarts for a moment.
    pub(crate) fn lose_write(&mut self) {
        self.lost_write = true;
    }

    /// The last restart ended without an answer, or an earlier one of this turn did.
    pub(crate) fn lost(&self) -> bool {
        self.lost
    }

    /// Without an answer, the turn ends by itself. What was done counts, also when the lock stays.
    pub(crate) async fn give_back(self) {
        if self.lost {
            return;
        }
        if self.lost_write && self.lock.refresh_for(Self::AFTER_LOST_WRITE.seconds()).await.is_ok() {
            return;
        }
        if let Err(error) = self.lock.release().await {
            tracing::warn!(lock = self.lock.name(), %error, "could not give back the turn to restart a site");
        }
    }
}

/// `go_on`: also after one that failed.
pub(crate) async fn restart_alone(
    remote: &dyn Remote,
    site: &Site,
    kinds: &[DaemonKind],
    go_on: bool,
) -> laravel::Result<Vec<Restarted>> {
    let mut turn = Turn::take(site).await?;
    let mut done = Vec::new();
    for kind in kinds {
        let state = if done.is_empty() || turn.keep().await {
            Box::pin(restart(remote, site, *kind, &mut turn)).await
        } else {
            Err(RestartBusy.into())
        };
        let failed = state.is_err();
        done.push((*kind, state));
        if failed && !go_on {
            break;
        }
    }
    turn.give_back().await;
    Ok(done)
}

/// Restarts one of the site's systemd units and returns its state afterwards, as `systemctl
/// is-active` prints it. The unit's daemon row keeps that state.
async fn restart(remote: &dyn Remote, site: &Site, kind: DaemonKind, turn: &mut Turn) -> laravel::Result<String> {
    if !site.may_be_running() {
        return Err(laravel::Error::msg(
            "this site has no release, so there is nothing to restart yet. Deploy it first.",
        ));
    }
    if site.environment_pending_at.is_some() {
        return Err(laravel::Error::msg("Wait for the environment update to finish."));
    }
    let target = site.target()?;
    let server = Server::find_or_fail(site.server_id).await?;
    let connection = remote.connect(&server).await?.of_site(None, site);

    let command = commands::restart_unit(&target, kind, connection.agent())?;
    let restarted = turn.run_for_state(&*connection.runner, &command).await?;
    if !restarted.succeeded {
        return Err(laravel::Error::msg(format!(
            "systemctl restart failed with {}: {}",
            restarted.exit,
            Redactor::for_site(site).redact(restarted.last_line().trim())
        )));
    }

    let state = units::restart_state(&restarted)?;
    if let Some(mut daemon) = Daemon::query()
        .filter(Daemon::site_id.eq(site.id) & Daemon::kind.eq(kind))
        .first()
        .await?
    {
        update!(daemon {
            status: units::state_of(state)
        })
        .await?;
    }
    // Without a release, systemd starts nothing and does not call that a failure.
    if site.release_unknown() && state == "inactive" {
        return Err(laravel::Error::msg(
            "the server has no release of this site, so nothing started. Deploy it first.",
        ));
    }
    if site.running_release.is_some() {
        super::releases::refresh_running(remote, site).await?;
    }

    Ok(state.to_owned())
}

/// The web unit, worker instances in order, then the scheduler timer.
pub(super) async fn unit_states(connection: &Connection, site: &Site) -> laravel::Result<Vec<DaemonStatus>> {
    let target = site.target()?;
    let workers = target.app_units().len().saturating_sub(1);
    let command = commands::unit_states(&target, connection.agent());
    units::read(&*connection.runner, &command, workers + 2, |line| {
        Redactor::for_site(site).redact(line)
    })
    .await
}

pub async fn refresh_units(connection: &Connection, site: &Site) -> laravel::Result<()> {
    let states = unit_states(connection, site).await?;
    save_units(site, &states).await
}

/// How many sites one command asks for, so that it never gets too long.
const UNITS_OF_SITES: usize = 50;

/// After this time no other command starts. One can take [`commands::all_unit_states`]'s limit more.
const UNITS_SECONDS: i64 = 45;

/// [`refresh_units`] for all sites of a server. A site whose answer is not whole keeps what it had, and so
/// does one whose setup did not end well: the server can have another number of workers than the panel.
/// The next run goes on after the sites that this one reached.
pub async fn refresh_all_units(connection: &Connection, mut sites: Vec<Site>) {
    sites.retain(|site| site.setup_status == SetupStatus::Ok);
    let Some(server_id) = sites.first().map(|site| site.server_id) else {
        return;
    };
    let key = format!("server:{server_id}:units-of-site");
    metrics::begin_after_last(&key, &mut sites).await;
    let until = laravel::now().plus(UNITS_SECONDS.seconds());
    for sites in sites.chunks(UNITS_OF_SITES) {
        if until.is_past() {
            tracing::warn!(
                server_id = sites[0].server_id,
                "no time left to read the other unit states"
            );
            break;
        }
        metrics::reached(&key, &sites[sites.len() - 1]).await;
        if let Err(error) = Box::pin(refresh_units_of(connection, sites)).await {
            tracing::warn!(server_id = sites[0].server_id, %error, "could not read unit states");
        }
    }
}

async fn refresh_units_of(connection: &Connection, sites: &[Site]) -> laravel::Result<()> {
    let mut asked = Vec::with_capacity(sites.len());
    for site in sites {
        match site.target() {
            Ok(target) => asked.push((site, target)),
            Err(error) => tracing::warn!(site_id = site.id, %error, "could not name the units"),
        }
    }
    if asked.is_empty() {
        return Ok(());
    }
    let command = commands::all_unit_states(asked.iter().map(|(_, target)| target));
    let read = commands::capture_data(&*connection.runner, &command).await?;
    if !read.succeeded {
        return Err(laravel::Error::msg(format!(
            "systemctl show failed ({}): {}",
            read.exit,
            read.last_line()
        )));
    }
    let states: HashMap<_, _> = read
        .lines
        .split(|line| line.is_empty())
        .filter_map(|block| {
            let field = |name| block.iter().find_map(|line| line.strip_prefix(name));
            Some((field("Id=")?, units::state_of(field("ActiveState=")?)))
        })
        .collect();
    for (site, target) in &asked {
        let units = target.app_units().into_iter().chain([target.scheduler_timer()]);
        let known: Option<Vec<_>> = units.map(|unit| states.get(unit.as_str()).copied()).collect();
        let saved = match known {
            Some(known) => Box::pin(save_units(site, &known)).await,
            None => Err(laravel::Error::msg("the answer is not whole")),
        };
        if let Err(error) = saved {
            tracing::warn!(site_id = site.id, %error, "could not save unit states");
        }
    }
    Ok(())
}

/// `lines` as [`unit_states`] gives them. The worker daemon aggregates all its instances on Overview.
async fn save_units(site: &Site, lines: &[DaemonStatus]) -> laravel::Result<()> {
    let workers = lines.len() - 2;
    let (web, rest) = lines.split_at(1);
    let (worker_lines, scheduler) = rest.split_at(workers);
    let states = [
        (DaemonKind::Web, status_of(web)),
        (DaemonKind::Worker, status_of(worker_lines)),
        (DaemonKind::Scheduler, status_of(scheduler)),
    ];

    for (kind, status) in states {
        update!(Daemon::query().filter(Daemon::site_id.eq(site.id) & Daemon::kind.eq(kind)) { status }).await?;
    }

    Ok(())
}

/// `Active` when every line is `active`, `Failed` when any is `failed`, otherwise `Inactive`.
/// No lines at all (a site without workers) is `Inactive`.
fn status_of(lines: &[DaemonStatus]) -> DaemonStatus {
    if lines.contains(&DaemonStatus::Failed) {
        DaemonStatus::Failed
    } else if !lines.is_empty() && lines.iter().all(|line| *line == DaemonStatus::Active) {
        DaemonStatus::Active
    } else {
        DaemonStatus::Inactive
    }
}

#[laravel::input(fills = Site)]
#[validate(authorize(SitePolicy::create), rules = Self::rules)]
pub struct NewSite {
    /// The server's public ID, as the form's select sends it.
    #[fill(skip)]
    pub server_id: Uuid,
    /// The project the site is for. Without one, the server's.
    #[fill(skip)]
    pub project_id: Option<Uuid>,
    /// Where its data is: `local`, `server`, `file` or `none`.
    #[fill(skip)]
    pub database: Option<String>,
    #[fill(skip)]
    pub database_server_id: Option<Uuid>,
    /// `postgresql`, `mysql` or `sqlite`. Without one, PostgreSQL.
    #[fill(skip)]
    #[validate(max_length(16))]
    pub database_kind: Option<String>,
    /// Only for a program that its server does not have yet, such as `9.7`.
    #[fill(skip)]
    #[validate(max_length(16))]
    pub database_version: Option<String>,
    #[fill(skip)]
    pub user_name: Option<String>,
    /// The name of the database and of its user. Without one, the name of the site.
    #[fill(skip)]
    pub database_user: Option<String>,
    #[fill(skip)]
    pub share_with: Option<Uuid>,
    /// It gets a Redis of its own after its setup, with the limit in MiB that the form showed.
    #[fill(skip)]
    pub redis: Option<u32>,
    #[validate(required)]
    pub name: String,
    #[transform(lowercase)]
    #[validate(
        required,
        max_length(253),
        regex(r"\A([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}\z")
            .message("Enter a domain without https:// or a path, like shop.example.com.")
    )]
    pub domain: String,
    #[validate(required, max_length(200), regex(r"\A[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+\z").message("Enter the repository as owner/name, like acme/shop."))]
    pub repository: String,
    #[validate(required, max_length(200), regex(r"\A[A-Za-z0-9._/-]+\z").message("Enter a branch name, like main."))]
    pub branch: String,
    pub runtime: Runtime,
    /// The program that the build makes. A Laravel PHP app has none.
    #[fill(skip)]
    #[validate(max_length(64), regex(r"\A[A-Za-z0-9_][A-Za-z0-9_-]*\z").message("Use letters, digits, dashes and underscores. Start with a letter, digit or underscore."))]
    pub binary_name: Option<String>,
    /// Such as `8.5`, and only for Laravel PHP.
    #[fill(skip)]
    pub php_version: Option<String>,
    /// `server` or `github`. Without one, GitHub Actions.
    #[fill(skip)]
    pub builds_on: Option<BuildsOn>,
    /// The local port the app listens on. Without one, the server's next free port is taken...
    #[fill(skip)]
    #[validate(between(1024, 65535))]
    pub port: Option<i32>,
    #[fill(skip)]
    #[validate(max_length(200), regex(r"\A/[A-Za-z0-9/_.-]*\z").message("Enter a path that starts with /, like /up."))]
    pub health_path: Option<String>,
    /// Other domains that serve the same app, such as `shop.example.net`. No wildcards...
    #[serde(default)]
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
    pub aliases: Vec<String>,
    /// Redirect `www.<domain>` to the domain (or the apex to a `www.` domain)...
    #[serde(default)]
    pub www_redirect: bool,
    /// How many queue worker processes run...
    #[serde(default = "one_worker")]
    #[validate(between(1, 8))]
    pub workers: i16,
    /// The queues the workers take jobs from, in priority order (`--queue=high,default`)...
    #[serde(default)]
    #[validate(
        max_items(10),
        distinct,
        each(
            max_length(80),
            regex(r"\A[A-Za-z0-9][A-Za-z0-9._-]*\z")
                .message("Use letters, digits, dots, dashes and underscores, like high or emails.")
        )
    )]
    pub queues: Vec<String>,
}

pub(crate) fn one_worker() -> i16 {
    1
}

impl NewSite {
    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let user: User = request.user().await?.or_abort(401)?;
        let server_id = Server::query()
            .filter(Server::public_id.eq(self.server_id) & Server::team_id.eq(user.current_team_id))
            .value(Server::id)
            .await?
            .unwrap_or_default();

        Ok(rules
            .field(
                "server_id",
                [Rule::exists(Server::public_id).filter(Server::team_id.eq(user.current_team_id))],
            )
            .field("port", [Rule::unique(Site::port).filter(Site::server_id.eq(server_id))])
            .field(
                "binary_name",
                [Rule::required_unless("runtime", "php").message("Enter the name of the program your build makes.")],
            )
            .field(
                "php_version",
                [
                    Rule::required_if("runtime", "php").message("Choose the PHP version this site runs on."),
                    Rule::one_of(PhpVersion::ALL.map(PhpVersion::as_str)).message("Choose PHP 8.3, 8.4, 8.5 or 8.6."),
                ],
            ))
    }
}

pub(crate) fn can_share(server: &Server, site: &Site) -> bool {
    server.ssh_user == sokmo_engine::agent::USER
        && site.team_id == server.team_id
        && site.server_id == server.id
        && !site.removing()
        && site.setup_status == crate::models::SetupStatus::Ok
}

pub(crate) fn reserved_on_server(sites: &[Site]) -> Vec<String> {
    let mut names: Vec<_> = sites
        .iter()
        .flat_map(|site| [site.unix_user(), site.database_name()])
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Saved in the transaction of the changes. A setup that runs, or still holds its lock, keeps the next one
/// from being queued, and then this brings the changes to the server: the end of that setup or
/// [`super::recovery`] sends it again.
pub(crate) async fn changes_wait(site: &mut Site) -> laravel::Result<()> {
    // From now on a setup can bring it to the server, also one that fails later.
    if site.horizon && !site.horizon_there {
        update!(site { horizon_there: true }).await?;
    }
    if site.setup_status != SetupStatus::Pending && site.setup_waiting_at.is_none() {
        update!(site {
            setup_waiting_at: laravel::now()
        })
        .await?;
    }
    Ok(())
}

const FIRST_PORT: i32 = 8001;

pub async fn retry_setup(user: &User, site: Site) -> laravel::Result<()> {
    if site.environment_pending_at.is_some() {
        invalid!(setup => "Wait for the environment update to finish.");
    }
    if site.setup_status == SetupStatus::Running {
        invalid!(setup => "The setup is already running.");
    }

    let domain = site.domain.clone();
    match database_programs::standing(&site).await? {
        Standing::Ready => {}
        Standing::Installing => {
            let name = site.database_program().name();
            invalid!(setup => format!("{name} is being installed. The setup starts by itself when it is there."));
        }
        Standing::Missing(_) => {
            Box::pin(install_again(user, &site)).await?;
            AuditLog::user(user, "site.setup", &domain, "queued", None).await?;
            return Ok(());
        }
    }
    if (SetUpSite { site }).dispatch().await?.is_none() {
        invalid!(setup => "A setup of this site is queued already. If it does not start, try again in an hour.");
    }
    AuditLog::user(user, "site.setup", &domain, "queued", None).await?;

    Ok(())
}

/// Tries once more to give the server of the site's database its program. The setup follows by itself.
async fn install_again(user: &User, site: &Site) -> laravel::Result<()> {
    let queued = db::transaction(async |_| {
        let server = Server::query()
            .filter(Server::id.eq(site.database_server_id.unwrap_or(site.server_id)))
            .lock_for_update()
            .first_or_fail()
            .await?;
        // A person asks, so it goes on with the others that wait for the program.
        update!(Site::query().filter(Site::id.eq(site.id)) { setup_held: false }).await?;
        let kind = site.database_program();
        if server.id != site.server_id
            && let Some(reason) = database_programs::too_old(&Server::find_or_fail(site.server_id).await?, kind)
        {
            invalid!(setup => reason);
        }
        let last = ServerDatabase::on(server.id).await?.map(|added| added.version);
        let offered = |version: &String| kind.offered(php_versions::today()).any(|one| one == version);
        let version = database_programs::usual_version(server.id, kind, last.filter(offered)).await?;
        let asked = Asked {
            kind: "setup",
            version: "setup",
        };
        database_programs::begin(user, &server, kind.key(), &version, &asked).await
    })
    .await?;
    if let Some(id) = queued {
        database_programs::dispatch(id).await;
    }
    Ok(())
}

/// Why `path` cannot be a site's health path.
pub fn health_path_problem(path: &str) -> Option<&'static str> {
    sokmo_engine::target::validate_health_path(path).err()?;
    Some(if path.split('/').any(|part| part == "..") {
        "Leave out the “..” and enter the whole path, like /up."
    } else {
        "Enter a path that starts with /, like /up."
    })
}

/// Saves the site and queues its setup. When the server of its database lacks the program, that is
/// installed first and the setup waits for it.
pub async fn create(user: &User, team_id: u64, input: NewSite) -> laravel::Result<(Site, Server)> {
    let path = input.health_path.as_deref().unwrap_or("/up");
    if let Some(problem) = health_path_problem(path) {
        invalid!(health_path => problem);
    }
    let (site, server, installation) = Box::pin(save(user, team_id, input)).await?;
    if let Some(id) = installation {
        database_programs::dispatch(id).await;
    }
    Ok((site, server))
}

/// Why the server cannot run workers for these queues. The setup would only say so after the site was saved.
pub(crate) fn queues_refusal(server: &Server, queues: &[String]) -> Option<String> {
    // Over root the panel writes the files itself.
    let needed = agent_for_queues(queues).filter(|_| server.on_agent())?;
    let what = format!("Queue names over {SHORT_QUEUE_NAME} characters need");
    php_versions::agent_refusal(server, &what, needed).or_else(|| {
        let known = server.agent_version.as_deref();
        let known = known.and_then(|version| parse_version(&format!("sokmo-agent {version}")));
        let (major, minor, patch) = needed;
        known.is_none().then(|| {
            format!(
                "{what} sokmo-agent {major}.{minor}.{patch} or later, and Sokmo does not know yet which sokmo-agent \
                 {} has. Try again in a few minutes.",
                server.name
            )
        })
    })
}

/// What most apps of this kind use. The form suggests the same: `suggestedDatabase` in `databaseChoice.ts`.
pub const fn usual_database(runtime: Runtime) -> DatabaseKind {
    match runtime {
        Runtime::Php => DatabaseKind::Mysql,
        Runtime::Rust | Runtime::Go => DatabaseKind::Postgresql,
    }
}

/// The program of a new site, and where its data is.
fn chosen_database(input: &NewSite, combined: bool) -> laravel::Result<(&str, DatabaseKind)> {
    let sqlite = input.database_kind.as_deref() == Some("sqlite");
    let place = match input.database.as_deref() {
        Some(place) => place,
        None if sqlite => "file",
        None if combined => "local",
        None => "server",
    };
    let kind = match (place, input.database_kind.as_deref()) {
        ("file", None | Some("sqlite")) | ("none", None) => DatabaseKind::Postgresql,
        (_, None) => usual_database(input.runtime),
        ("file", _) | (_, Some("sqlite")) => {
            invalid!(database_kind => "Only SQLite is a file in the folder of the site.");
        }
        ("none", _) => invalid!(database_kind => "Leave this out for a site without a database."),
        (_, Some(key)) => match DatabaseKind::from_key(key) {
            Some(kind) => kind,
            None => invalid!(database_kind => "Choose MySQL, MariaDB, PostgreSQL or SQLite."),
        },
    };
    if input.database_version.is_some() && matches!(place, "file" | "none") {
        invalid!(database_version => "Only MySQL, MariaDB and PostgreSQL have a version to choose.");
    }
    Ok((place, kind))
}

/// Makes sure that the server has the program of a new site, or is getting it. Returns whether the setup
/// has to wait, and the installation to queue.
async fn give_program(
    user: &User,
    server: &Server,
    kind: DatabaseKind,
    version: Option<&str>,
) -> laravel::Result<(bool, Option<u64>)> {
    // An installation that ends now has to see the site that waits for it.
    ServerDatabase::query()
        .filter(ServerDatabase::server_id.eq(server.id))
        .lock_for_update()
        .first()
        .await?;
    let programs = server.programs().await?;
    let there = programs
        .iter()
        .find(|program| program.kind == kind && program.state != ProgramState::Failed);
    let Some(there) = there else {
        let version = match version {
            Some(version) => version.to_owned(),
            None => database_programs::usual_version(server.id, kind, None).await?,
        };
        let asked = Asked {
            kind: "database_kind",
            version: "database_version",
        };
        let queued = database_programs::begin(user, server, kind.key(), &version, &asked).await?;
        return Ok((true, queued));
    };
    if version.is_some_and(|version| version != there.version) {
        let (server, name, version) = (&server.name, kind.name(), &there.version);
        invalid!(database_version => format!("{server} has {name} {version}, one for all its sites. Choose that one."));
    }
    Ok((there.state == ProgramState::Installing, None))
}

async fn save(user: &User, team_id: u64, input: NewSite) -> laravel::Result<(Site, Server, Option<u64>)> {
    boxed_transaction(async || {
        // Even reversed or invalid pairs must take the same locks in the same order.
        let ids = [input.server_id, input.database_server_id.unwrap_or(input.server_id)];
        let mut servers = Server::query()
            .filter(Server::public_id.is_in(ids) & Server::team_id.eq(team_id))
            .order_by(Server::id)
            .lock_for_update()
            .get()
            .await?;
        let index = servers.iter().position(|s| s.public_id == input.server_id).or_abort(404)?;
        let server = servers.swap_remove(index);

        if !server.role.can_create_site() {
            invalid!(server_id => "Choose an App or App + database server.");
        }
        if server.status == ServerStatus::Waiting {
            invalid!(server_id => "Connect this server first.");
        }
        if server.switching_agent {
            invalid!(server_id => "Wait for the server to finish switching to the agent.");
        }
        let php = match (input.runtime, input.php_version.as_deref()) {
            (Runtime::Php, Some(version)) => {
                if let Some(reason) = php_versions::cannot_host(&server) {
                    invalid!(server_id => reason);
                }
                let ended = |version: PhpVersion| version.state(php_versions::today()) == PhpState::Ended;
                match version.parse() {
                    Ok(version) if ended(version) => {
                        invalid!(php_version => format!("PHP {version} gets no security fixes any more. Choose a newer one."))
                    }
                    Ok(version) => Some(version),
                    Err(_) => invalid!(php_version => "Choose PHP 8.3, 8.4, 8.5 or 8.6."),
                }
            }
            (Runtime::Php, None) => invalid!(php_version => "Choose the PHP version this site runs on."),
            (_, Some(_)) => invalid!(php_version => "Only a Laravel PHP site has a PHP version."),
            _ => None,
        };
        if let Some(reason) = queues_refusal(&server, &input.queues) {
            invalid!(queues => reason);
        }
        let builds_on = input.builds_on.unwrap_or_default();
        if builds_on == BuildsOn::Server
            && let Some(reason) = build_settings::refusal(&server, input.runtime, false)
        {
            invalid!(builds_on => reason);
        }
        let binary_name = match (php, input.binary_name.as_deref()) {
            // PHP-FPM listens on a socket. The site keeps a port, for Octane later.
            (Some(_), _) if input.port.is_some() => invalid!(port => "A Laravel PHP site has no port."),
            (Some(_), _) => PHP_PROGRAM,
            (None, Some(name)) => name,
            (None, None) => invalid!(binary_name => "Enter the name of the program your build makes."),
        };
        let combined = server.role == crate::models::ServerRole::AppDatabase;
        let (database, kind) = chosen_database(&input, combined)?;
        let host = match database {
            "server" => {
                let Some(id) = input.database_server_id else {
                    invalid!(database_server_id => "Choose a ready database server.");
                };
                let Some(host) = servers.iter().find(|host| host.public_id == id
                    && host.role == crate::models::ServerRole::Database && host.status == ServerStatus::Ready)
                else {
                    invalid!(database_server_id => "Choose a ready database server.");
                };
                if host.project_id != server.project_id {
                    invalid!(database_server_id => "Choose a database server in the same project.");
                }
                Some(host)
            }
            "local" if !combined => invalid!(database => format!("This server has no local {}.", kind.name())),
            "local" | "file" | "none" if input.database_server_id.is_none() => None,
            "local" | "file" | "none" => invalid!(database_server_id => "Only specify a host for a remote database."),
            _ => invalid!(database => "Choose local, server, file or none."),
        };
        let keeper = host.or((database == "local").then_some(&server));
        // Both agents work on it: the one opens the database, and the other gives the site its address.
        if kind != DatabaseKind::Postgresql
            && let Some(keeper) = keeper
            && let Some(reason) = [&server, keeper]
                .into_iter()
                .find_map(|server| database_programs::too_old(server, kind))
        {
            invalid!(database_kind => reason);
        }
        let (waits, installation) = match keeper {
            Some(keeper) => Box::pin(give_program(user, keeper, kind, input.database_version.as_deref())).await?,
            None => (false, None),
        };
        let database_server_id = host.map(|host| host.id);
        Team::lock(team_id).await?;
        let project_id = match input.project_id {
            None => server.project_id,
            id => match Project::chosen(team_id, id).await? {
                Some(project) => project.id,
                None => invalid!(project_id => "Choose one of your projects."),
            },
        };
        let existing = server.sites().get().await?;
        check_name(team_id, None, &input.name, &existing).await?;
        check_hostnames(
            None,
            server.id,
            team_id,
            &input.domain,
            &input.aliases,
            &[],
            input.www_redirect,
        )
        .await?;

        let port = match input.port {
            Some(port) => port,
            None => match first_free_port(&existing) {
                Some(port) => port,
                None => invalid!(server_id => "This server has no free port left for another site."),
            },
        };

        check_port(port)?;
        if input.port.is_some()
            && Site::query()
                .filter(Site::server_id.eq(server.id) & Site::port.eq(port))
                .exists()
                .await?
        {
            invalid!(port => "Another site on this server uses this port. Pick another.");
        }

        // Keep the two namespaces disjoint across sites because PostgreSQL supports peer login.
        let mut taken = kept_databases::taken_on(server.id, &existing).await?;
        let user_name = if let Some(id) = input.share_with {
            let Some(source) = existing.iter().find(|site| site.public_id == id && can_share(&server, site)) else {
                invalid!(share_with => "Choose a Linux user of this server, or make a new one.");
            };
            if input.user_name.is_some() {
                invalid!(user_name => "Choose a new user or an existing one, not both.");
            }
            source.unix_user()
        } else {
            let name = input.user_name.clone().unwrap_or_else(|| sokmo_engine::target::suggest_name(&input.name, &taken, ""));
            if !sokmo_engine::target::is_friendly_name(&name) {
                invalid!(user_name => "Use 3–32 lowercase letters, digits, dashes or underscores. Start with a letter and avoid reserved names.");
            }
            if taken.contains(&name) {
                invalid!(user_name => "That name is already in use on this server.");
            }
            name
        };
        if let Some(id) = database_server_id {
            taken.extend(kept_databases::taken_on_host(id).await?);
        }
        let database_role = match input.database_user.clone() {
            Some(_) if matches!(database, "file" | "none") => {
                invalid!(database_user => "Only a database in MySQL, MariaDB or PostgreSQL has a user.")
            }
            Some(name) if !sokmo_engine::target::is_friendly_name(&name) => {
                invalid!(database_user => "Use 3–32 lowercase letters, digits, dashes or underscores. Start with a letter and avoid reserved names.")
            }
            Some(name) if taken.contains(&name) => {
                invalid!(database_user => "That name is already in use on this server.")
            }
            Some(name) => name,
            None => sokmo_engine::target::suggest_name(&input.name, &taken, "_"),
        };
        let site = create!(Site {
            slug: &input.name,
            user_name: Some(user_name),
            shared_with: input.share_with,
            database_role: Some(database_role),
            database,
            database_server_id,
            database_kind: if database == "file" { "sqlite" } else { kind.key() },
            team_id: team_id,
            server_id: server.id,
            project_id,
            port,
            binary_name,
            php_version: php.map(PhpVersion::as_str),
            builds_on,
            health_path: input.health_path.as_deref().unwrap_or("/up"),
            ..&input
        })
        .await?;

        for kind in DaemonKind::ALL {
            create!(site.daemons() { kind, unit_name: kind.unit_name(&site.slug) }).await?;
        }

        if let Some(limit) = input.redis {
            Box::pin(site_redis::plan(user, &site, &server, limit)).await?;
        }
        // Dispatched inside the transaction, it is pushed once the site is committed. The end of an
        // installation sends it for a site that waits for one.
        if !waits {
            SetUpSite { site: site.clone() }.dispatch().await?;
        }

        Ok((site, server, installation))
    })
    .await
}

/// Only creation claims a server slug. Renames only claim a workspace name.
pub(crate) async fn check_name(
    team_id: u64,
    site_id: Option<u64>,
    name: &str,
    server_sites: &[Site],
) -> laravel::Result<()> {
    if !site_name::valid_format(name) {
        invalid!(name => "Use 2–40 lowercase letters, digits or single hyphens. Start with a letter and end with a letter or digit.");
    }

    let mut others = Site::query().filter(Site::team_id.eq(team_id));
    if let Some(id) = site_id {
        others = others.filter(Site::id.ne(id));
    }
    let names = others.pluck(Site::name).await?;
    let reason = if site_name::RESERVED.contains(&name) {
        "This site name is reserved."
    } else if names.iter().any(|other| other == name) {
        "This name is already taken in this workspace."
    } else if server_sites.iter().any(|site| site.slug == name) {
        "Another site on this server still uses this folder and unit name."
    } else {
        return Ok(());
    };
    let mut taken: HashSet<_> = names.into_iter().collect();
    taken.extend(server_sites.iter().map(|site| site.slug.clone()));
    let suggestion = site_name::suggest(name, &taken);
    invalid!(name => format!("{reason} Try {suggestion}."));
}

/// Refuses host names a site cannot have: an alias that repeats the domain or the `www` redirect,
/// a redirect with no valid counterpart, or a name another site already answers on, on the same
/// server (its web server can answer a name only once) or in the same team.
pub(crate) async fn check_hostnames(
    site_id: Option<u64>,
    server_id: u64,
    team_id: u64,
    domain: &str,
    aliases: &[String],
    redirects: &[String],
    www_redirect: bool,
) -> laravel::Result<()> {
    if let Some(index) = aliases.iter().position(|alias| alias == domain) {
        invalid!(format!("aliases.{index}") => "This is the site's own domain.");
    }
    let redirect = www_redirect.then(|| www_counterpart(domain));
    if let Some(from) = &redirect {
        if sokmo_engine::target::validate_domain(from).is_err() {
            invalid!(www_redirect => format!("{domain} has no www counterpart to redirect."));
        }
        if aliases.contains(from) {
            invalid!(www_redirect => format!("{from} is an alias, so it cannot also redirect."));
        }
        if redirects.contains(from) {
            invalid!(www_redirect => format!("{from} redirects already."));
        }
    }
    if let Some(index) = aliases.iter().position(|alias| redirects.contains(alias)) {
        invalid!(format!("aliases.{index}") => "This domain redirects. Change what it does in the list of domains.");
    }
    if aliases.len() + redirects.len() > sokmo_engine::target::MAX_ALIASES {
        invalid!(aliases => "A site can have 20 domains besides the main one.");
    }

    let mut names = vec![domain.to_owned()];
    names.extend(aliases.iter().cloned());
    names.extend(redirect.clone());
    let used = taken_names(site_id, server_id, team_id, &names).await?;

    if site_id.is_none() && used.iter().any(|name| name == domain) {
        invalid!(domain => "This domain is already in use. Choose another one.");
    }
    if let Some(index) = aliases.iter().position(|alias| used.contains(alias)) {
        invalid!(format!("aliases.{index}") => "This domain is already in use. Choose another one.");
    }
    if let Some(from) = redirect.filter(|from| used.contains(from)) {
        invalid!(www_redirect => format!("{from} is already in use. Choose another domain, or turn this redirect off."));
    }

    Ok(())
}

/// Which of these names the panel, any status page, or another site on the same server or in the same
/// team has.
pub(super) async fn taken_names(
    site_id: Option<u64>,
    server_id: u64,
    team_id: u64,
    names: &[String],
) -> laravel::Result<Vec<String>> {
    let mut others = Site::query().filter(Site::server_id.eq(server_id) | Site::team_id.eq(team_id));
    if let Some(id) = site_id {
        others = others.filter(Site::id.ne(id));
    }
    let mut used: Vec<String> = others.get().await?.iter().flat_map(Site::hostnames).collect();
    // A status page's own domain leads to the panel, so no site can answer there.
    let pages = StatusPage::query()
        .filter(StatusPage::domain.is_in(names.to_vec()))
        .get()
        .await?;
    used.extend(pages.into_iter().filter_map(|page| page.domain));
    used.extend(super::status_domains::panel_host());
    used.retain(|name| names.contains(name));
    Ok(used)
}

pub(crate) fn check_port(port: i32) -> laravel::Result<()> {
    let Ok(port) = u16::try_from(port) else {
        invalid!(port => "Pick a port between 1024 and 65535.");
    };
    if let Err(error) = sokmo_engine::agent::validate_port(port) {
        invalid!(port => format!("{error}. Pick another port."));
    }
    Ok(())
}

fn first_free_port(existing: &[Site]) -> Option<i32> {
    let used: HashSet<i32> = existing.iter().map(|site| site.port).collect();
    (FIRST_PORT..=i32::from(u16::MAX)).find(|port| !used.contains(port) && check_port(*port).is_ok())
}

/// Whether a job is working on any of these sites.
pub(crate) async fn busy(sites: &[Site]) -> laravel::Result<bool> {
    use crate::models::{Deployment, DeploymentStatus};
    for site in sites {
        if site_held(site).await? {
            return Ok(true);
        }
    }
    Deployment::query()
        .filter(Deployment::site_id.is_in(sites.iter().map(|site| site.id)))
        .filter(Deployment::status.is_in([DeploymentStatus::Queued, DeploymentStatus::Running]))
        .exists()
        .await
}

/// Whether something else than a deploy works on the site.
async fn site_held(site: &Site) -> laravel::Result<bool> {
    let held = site.removing()
        || site.revoking_database()
        || site.environment_pending_at.is_some()
        || site.setup_status == crate::models::SetupStatus::Running;
    Ok(held || site_changes::running(site.id).await?)
}

pub enum Removal {
    /// A job removes the site from its server first.
    Queued,
    /// Its server does not answer, so only the panel's record went.
    Forgotten,
}

/// What the dialog said about the servers.
#[derive(Clone, Copy, Default)]
pub struct Said<'a> {
    /// The site's server does not answer, so only the panel's record goes.
    pub forget: bool,
    /// The logins on database servers that go too. A page from before an update names none.
    pub logins: Option<&'a [LoginElsewhere]>,
    /// Every copy of the database that it showed, each with the job that made it.
    pub copies: Option<&'a [sokmo_engine::copies::AgreedCopy]>,
}

/// What visitors without a site get after this one is gone.
async fn takes_its_place(site: &Site, wish: Wish) -> laravel::Result<Checked> {
    let server = Server::find_or_fail(site.server_id).await?;
    let dns = laravel::resolve::<dyn Resolver>().await?;
    match wish.check(&server, &*dns).await? {
        Ok(answer) if answer.is_site(site) => {
            invalid!("instead.site" => "Choose another site. This one goes.");
        }
        Ok(answer) => Ok(answer),
        Err((field, why)) => {
            let mut errors = InvalidInput::new();
            errors.add(format!("instead.{field}"), why);
            Err(errors.into())
        }
    }
}

/// `instead` takes the place of a site that visitors without a site get, see [`server_visitors`].
/// `copy` names the second database that the person saw: a restore keeps one, and it goes with the first.
pub async fn remove(
    user: &User,
    site: &Site,
    confirmation: &str,
    drop_database: bool,
    copy: Option<&str>,
    instead: Option<Wish>,
    Said { forget, logins, copies }: Said<'_>,
) -> laravel::Result<Removal> {
    use sokmo_engine::agent;
    use sokmo_engine::copies::{MOST_COPIES, valid_copies};
    let instead = match instead {
        Some(wish) => Some(Box::pin(takes_its_place(site, wish)).await?),
        None => None,
    };
    let removal_id = laravel::str::uuid();
    let begin = async || -> laravel::Result<(Removal, Vec<u64>)> {
        let ids = [site.server_id, site.database_server_id.unwrap_or(site.server_id)];
        let servers = Server::query()
            .filter(Server::id.is_in(ids) & Server::team_id.eq(site.team_id))
            .order_by(Server::id)
            .lock_for_update()
            .get()
            .await?;
        let app = servers
            .iter()
            .find(|server| server.id == site.server_id)
            .or_abort(404)?;
        let mut site = Site::query()
            .filter(Site::id.eq(site.id) & Site::team_id.eq(app.team_id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        if confirmation != site.name {
            invalid!(confirmation => "Enter the site name to confirm.");
        }
        if drop_database
            && !matches!(
                (site.database.as_str(), site.database_server_id),
                ("local", None) | ("server", Some(_))
            )
        {
            invalid!(drop_database => "This site has no managed database to delete.");
        }
        if site.removing() {
            invalid!(confirmation => "This site is already being removed.");
        }
        // The job ends a build that runs. The rest has to end first.
        let holds = site_held(&site).await? || !server_builds::only_building(&site).await?;
        if app.switching_agent || holds {
            invalid!(confirmation => "Wait for setup and deployments to finish.");
        }
        let gone = app.unreachable_since().is_some();
        if forget && !gone {
            invalid!(forget => format!("{} answers again, so this would delete the files too. Look at the dialog once more.", app.name));
        }
        if gone && !forget {
            invalid!(forget => format!("{} does not answer now, so the files would stay there. Look at the dialog once more.", app.name));
        }
        if drop_database && let Some(gone) = servers.iter().find(|server| server.unreachable_since().is_some()) {
            invalid!(drop_database => format!("{} does not answer, so Sokmo cannot delete the database.", gone.name));
        }
        // The job stops a restore that has no database yet, when the databases stay.
        if !gone
            && let Some(restore) = restores::before_removal(&site, drop_database).await?
            && (drop_database || !restores::can_stop(&restore))
        {
            let why = restores::removal_waits(&restore);
            if drop_database {
                invalid!(drop_database => why);
            }
            invalid!(confirmation => why);
        }
        // A switch locks the site first, so the copy is the same until this is saved.
        if drop_database
            && let Some(name) = restores::with_copy(&site).await?.map(|restore| restore.copies_named())
            && copy != Some(&*name)
        {
            invalid!(drop_database => format!("This site also has the database {name}. Look again at what goes with it."));
        }
        let copies = copies.filter(|_| drop_database);
        if copies.is_some_and(|copies| copies.len() > MOST_COPIES) {
            invalid!(drop_database => database_copies::TOO_MANY);
        }
        if copies.is_some_and(|copies| !valid_copies(copies, &site.database_name())) {
            invalid!(drop_database => "One of these names is not a copy of this database. Look again at what goes with it.");
        }
        if gone {
            let open = Box::pin(server_removal::forget(user, &servers, vec![site], logins)).await?;
            return Ok((Removal::Forgotten, open));
        }
        if app.ssh_user != agent::USER {
            invalid!(confirmation => "Switch the server to the Sokmo agent before removing this site.");
        }
        server_removal::check_logins(&servers, std::slice::from_ref(&site), logins)?;
        if instead.is_none() && !VisitorAnswer::by_site(site.id).await?.is_empty() {
            invalid!("instead.answer" => "Visitors without a site see this one. Choose what they see instead.");
        }
        update!(site {
            removing_at: laravel::now(),
            removal_id,
            removal_claimed: false,
            drop_database,
            drop_copies: copies.map(|copies| Json(copies.to_vec())),
            removal_error: None::<String>,
        })
        .await?;
        crate::models::AuditLog::for_team(
            user,
            site.team_id,
            "site.delete",
            &site.domain,
            "started",
            Some(serde_json::json!({"drop_database": drop_database})),
        )
        .await?;
        RemoveSite {
            site_id: site.id,
            removal_id,
            instead: instead.clone(),
        }
        .dispatch()
        .await?;
        Ok((Removal::Queued, Vec::new()))
    };
    let result = boxed_transaction(begin).await;

    if let Err(error) = &result
        && error.is::<db::AfterCommitError>()
    {
        let job = RemoveSite {
            site_id: site.id,
            removal_id,
            instead: None,
        };
        let reason = "Could not queue the removal. Check the queue and retry.";
        Box::pin(job.dispatch_failed(reason)).await?;
        invalid!(confirmation => reason);
    }
    let (removal, open) = result?;
    Box::pin(open_logins::close(open)).await;
    Ok(removal)
}
