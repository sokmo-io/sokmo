//! How the sites of a server reach their own PostgreSQL: over the network of the machine, or directly over
//! its socket. One press changes all sites that are certain, one after the other, and one press later goes
//! back. See `docs/decisions/0035-tuning.md`.
//!
//! Until a site answered with its new address, the panel keeps the one from before. Whatever stops a run
//! halfway, the way out is always the same: what the panel has goes back to the server.

use std::time::Duration;

use laravel::db::{self, Builder};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::validation::invalid;
use serde::Serialize;
use serde_json::json;
use sokmo_engine::agent::ENVIRONMENT_AGENT;
use sokmo_engine::agent::{SITE_ANSWER_AGENT, site_answer};
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::look::LoginLook;
use sokmo_engine::{DeployOptions, RunnerError, SiteTarget};
use sokmo_mcp::AppCommand;

use super::environments::NoAppKey;
use super::php_versions::{agent_refusal, away, server_at_work, site_at_work};
use super::{agent_updates, databases, environments, health, sites};
use crate::jobs::TuneServer;
use crate::models::{
    ActorType, AuditLog, Runtime, Server, ServerRole, ServerTuning, ServerTuningSite, SetupStatus, Site, SiteStatus,
    TunedState, TuningDirection, TuningState, User, environment_key,
};
use crate::notifications::{self, notify};
use crate::services::remote::{Connection, Remote};
use crate::services::{commands, dns, site_data};

/// How often a worker says that it is alive, also in the middle of a long command, and how long a silent one
/// keeps its claim.
const SIGN_OF_LIFE: Duration = Duration::from_secs(10);
const SILENT_SECONDS: i64 = 45;

/// After so long without a way to go on, the sites that are left stay as they are.
const WAIT_SECONDS: i64 = 60 * 60;

/// The length of the passwords that Sokmo makes.
const PASSWORD_LENGTH: usize = 32;

const REMOVED: &str = "The site was removed.";
const STOPPED: &str = "Sokmo stopped while it checked this site.";
const NO_ANSWER: &str = "The server did not answer while Sokmo changed the address.";
const NOT_OURS: &str = "Its .env on the server is not the one that Sokmo saved, so nothing was changed.";
const STILL_WAITS: &str = "Sokmo still has to put the database address of this site back. Wait until that is done. \
                           The page Tuning of its server shows it.";

/// How a site gets to its own PostgreSQL.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Network,
    Socket,
}

impl TuningDirection {
    fn from(self) -> Way {
        match self {
            Self::Use => Way::Network,
            Self::Back => Way::Socket,
        }
    }

    fn to(self) -> Way {
        match self {
            Self::Use => Way::Socket,
            Self::Back => Way::Network,
        }
    }

    /// What a site has while it is tried.
    fn with(self) -> &'static str {
        match self {
            Self::Use => "With the new address",
            Self::Back => "With the address over the network",
        }
    }

    /// What it gets when that did not work.
    fn returned(self) -> &'static str {
        match self {
            Self::Use => "old address is back",
            Self::Back => "direct address is back",
        }
    }
}

/// Why a site is not in the plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stay {
    /// The address is not letter for letter one that Sokmo writes.
    OwnAddress,
    /// `DB_HOST` and the like can say something else than the address.
    OwnSettings,
    /// Another line is made of the address, and would change with it.
    Derived,
    OtherServer,
    Mysql,
    Mariadb,
    Sqlite,
    NotDeployed,
    Down,
    /// Only a newer panel knows the status of the site.
    Unknown,
    /// `current` moved on, but the app did not. Our restart would start a release that has not worked yet.
    OldRelease,
    /// Our restart would put these into use as well.
    Unsaved,
    Busy,
}

impl Stay {
    /// For a reader who has no page beside it.
    pub fn words(self) -> &'static str {
        match self {
            Self::OwnAddress => "keeps its own address",
            Self::OwnSettings => "uses DB_HOST or another DB_ setting",
            Self::Derived => "another setting is made from its address",
            Self::OtherServer => "database on another server",
            Self::Mysql => "MySQL",
            Self::Mariadb => "MariaDB",
            Self::Sqlite => "SQLite",
            Self::NotDeployed => "not deployed yet",
            Self::Down => "does not answer now",
            Self::Unknown => "its status is unknown",
            Self::OldRelease => "still runs an older release",
            Self::Unsaved => "has settings that are not in use yet",
            Self::Busy => "a deploy or another change is running",
        }
    }

    /// For a site that was in the plan when somebody pressed.
    fn meanwhile(self) -> &'static str {
        match self {
            Self::NotDeployed | Self::Down => "The site did not answer any more.",
            Self::Unknown => "Its status is unknown.",
            Self::OldRelease => "It still runs an older release, and a restart would start another one.",
            Self::Unsaved => "It has settings that are not in use yet.",
            Self::Busy => "A deploy or another change was running.",
            _ => "Its address was changed meanwhile.",
        }
    }
}

/// The login of the app, when its address is letter for letter one that Sokmo writes.
fn written(site: &Site) -> Option<(Way, String)> {
    if site.database != "local" || site.database_program() != DatabaseKind::Postgresql {
        return None;
    }
    let mut lines = environments::contents(site)
        .lines()
        .filter(|line| environment_key(line) == Some("DATABASE_URL"));
    let line = lines.next().filter(|_| lines.next().is_none())?;
    let address = line.strip_prefix("DATABASE_URL=")?;
    let name = site.database_name();
    let (_, rest) = address.split_once(&format!("://{name}:"))?;
    let (password, _) = rest.split_once('@')?;
    let ours = password.len() == PASSWORD_LENGTH && password.bytes().all(|byte| byte.is_ascii_alphanumeric());
    let password = password.to_owned();
    [Way::Network, Way::Socket]
        .into_iter()
        .find(|way| ours && address == address_for(*way, &name, &password))
        .map(|way| (way, password))
}

fn address_for(way: Way, name: &str, password: &str) -> String {
    let network = std::net::Ipv4Addr::LOCALHOST.into();
    match way {
        Way::Network => databases::url(DatabaseKind::Postgresql, name, password, network),
        Way::Socket => databases::socket_url(name, password),
    }
}

/// How the site gets to its database, if that is certain.
pub fn way(site: &Site) -> Option<Way> {
    written(site).map(|(way, _)| way)
}

/// The environment of the site with the other way in it.
fn turned(site: &Site, to: Way) -> Option<String> {
    let (_, password) = written(site)?;
    let address = address_for(to, &site.database_name(), &password);
    Some(environments::with_key(
        environments::contents(site),
        "DATABASE_URL",
        &address,
    ))
}

/// Why the address of this site stays, whatever is running. `None` when it is certain what the app reads.
fn uncertain(site: &Site) -> Option<Stay> {
    if written(site).is_none() {
        return Some(Stay::OwnAddress);
    }
    let environment = environments::contents(site);
    let value = |key: &str| environments::value_in(environment, key, site.runtime);
    let given = |key: &str| value(key).is_some_and(|value| value.as_deref() != Some(""));
    const OTHERS: [&str; 6] = [
        "DB_HOST",
        "DB_PORT",
        "DB_DATABASE",
        "DB_USERNAME",
        "DB_PASSWORD",
        "DB_SOCKET",
    ];
    if OTHERS.iter().any(|key| given(key)) {
        return Some(Stay::OwnSettings);
    }
    let php = site.runtime == Runtime::Php;
    let made_from = |line: &str, key: &str| line.contains(&format!("${{{key}}}")) || line.contains(&format!("${key}"));
    let mut follows = false;
    for line in environment.lines() {
        let Some(key) = environment_key(line) else { continue };
        if php && key == "DB_URL" {
            // Another address than ours, or the same one written a second time.
            if follows || line != environments::PHP_ADDRESS_LINE {
                return Some(Stay::OwnAddress);
            }
            follows = true;
        } else if made_from(line, "DATABASE_URL") || (php && made_from(line, "DB_URL")) {
            return Some(Stay::Derived);
        }
    }
    // Without these, the config of the app says which database it uses.
    if php && (!follows || value("DB_CONNECTION").flatten().as_deref() != Some("pgsql")) {
        return Some(Stay::OwnSettings);
    }
    None
}

/// Whether the app can still have another address than the saved one, because nobody restarted it since.
fn address_waits_for_restart(site: &Site) -> bool {
    let waits = |key: &String| key == "DATABASE_URL" || key.starts_with("DB_");
    site.environment_pending_at.is_some()
        || site.environment_error.is_some()
        || site.environment_changes.0.iter().any(waits)
}

/// Why this site cannot change now. `None` for one that has no database, too: see [`Plan::of`].
fn stays(site: &Site) -> Option<Stay> {
    match (site.database.as_str(), site.database_program()) {
        ("file", _) => return Some(Stay::Sqlite),
        (_, DatabaseKind::Mysql) => return Some(Stay::Mysql),
        (_, DatabaseKind::Mariadb) => return Some(Stay::Mariadb),
        ("local", _) => {}
        _ => return Some(Stay::OtherServer),
    }
    if let Some(stay) = uncertain(site) {
        return Some(stay);
    }
    if site.removing()
        || site.environment_pending_at.is_some()
        || site.setup_status.is_busy()
        || site.status == SiteStatus::Deploying
    {
        return Some(Stay::Busy);
    }
    if site.current_release_id.is_none() || site.setup_status != SetupStatus::Ok {
        return Some(Stay::NotDeployed);
    }
    if site.running_release.is_some() {
        return Some(Stay::OldRelease);
    }
    if site.environment_error.is_some() || !site.environment_changes.0.is_empty() {
        return Some(Stay::Unsaved);
    }
    match site.status {
        SiteStatus::Up => None,
        SiteStatus::Unknown => Some(Stay::Unknown),
        _ => Some(Stay::Down),
    }
}

/// The sites of a server, by what can happen to each.
#[derive(Default)]
pub struct Plan {
    /// They come over the network, and it is certain that they can come over the socket.
    pub certain: Vec<Site>,
    pub stay: Vec<(Site, Stay)>,
    /// They come over the socket.
    pub direct: Vec<Site>,
    /// Those of `direct` that a run brought there and that can change now, so that "Go back" is for them.
    pub back: Vec<Site>,
    /// A run brought them there too, and since then somebody changed the address. They are in `stay` as well.
    pub changed_since: Vec<Site>,
}

impl Plan {
    /// Two questions, however many sites there are.
    pub async fn of(server: &Server) -> laravel::Result<Self> {
        let sites = Site::query()
            .filter(Site::server_id.eq(server.id) & Site::database.ne("none"))
            .order_by(Site::name)
            .order_by(Site::id)
            .get()
            .await?;
        Self::sort(server.id, sites).await
    }

    async fn sort(server_id: u64, sites: Vec<Site>) -> laravel::Result<Self> {
        let tuned = tuned(server_id).await?;
        let mut plan = Self::default();
        for site in sites {
            let changed = tuned.contains(&site.id);
            let ours = way(&site) == Some(Way::Socket) && uncertain(&site).is_none();
            let direct = ours && !address_waits_for_restart(&site);
            let stay = stays(&site);
            if direct {
                plan.direct.push(site.clone());
            }
            match stay {
                Some(_) if direct && !changed => {}
                Some(stay) => {
                    if changed && !ours {
                        plan.changed_since.push(site.clone());
                    }
                    plan.stay.push((site, stay));
                }
                None if !ours => plan.certain.push(site),
                None if changed => plan.back.push(site),
                None => {}
            }
        }
        Ok(plan)
    }
}

/// The sites whose last change by a run was the one to the socket.
async fn tuned(server_id: u64) -> laravel::Result<Vec<u64>> {
    let server = i64::try_from(server_id)?;
    let rows: Vec<(i64, String)> = db::query!(
        "SELECT DISTINCT ON (site.site_id) site.site_id, run.direction
         FROM server_tuning_sites site JOIN server_tunings run ON run.id = site.tuning_id
         WHERE run.server_id = {server} AND site.site_id IS NOT NULL AND site.state = 'done'
         ORDER BY site.site_id, site.id DESC"
    )
    .select_as()
    .await?;
    Ok(rows
        .into_iter()
        .filter(|(_, direction)| direction == "use")
        .map(|(id, _)| id.cast_unsigned())
        .collect())
}

/// Why nothing can change on this server at all, or not now.
pub fn refusal(server: &Server) -> Option<String> {
    match server.role {
        ServerRole::AppDatabase => {}
        ServerRole::Database => {
            return Some("This server has databases and no sites, so there is nothing to change here.".into());
        }
        _ => return Some("There is no PostgreSQL on this server, so there is nothing to change here.".into()),
    }
    agent_refusal(server, "This needs", ENVIRONMENT_AGENT).or_else(|| away(server))
}

/// Saves the run with its sites. A worker takes one site after the other. `shown` are the sites that the person
/// saw in the plan: one that became certain after that is not touched.
pub async fn start(
    user: &User,
    server: &Server,
    direction: TuningDirection,
    shown: Option<&[Uuid]>,
) -> laravel::Result<ServerTuning> {
    rate_limit::attempt(&format!("server:tuning:{}", server.id), Limit::per_minute(6)).await??;
    let run = db::transaction(async |_| {
        let server = Server::query()
            .filter(Server::id.eq(server.id) & Server::team_id.eq(server.team_id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        if ServerTuning::open()
            .filter(ServerTuning::server_id.eq(server.id))
            .exists()
            .await?
        {
            invalid!(tuning => "Sokmo is already changing the sites of this server.");
        }
        if let Some(reason) = refusal(&server) {
            invalid!(tuning => reason);
        }
        if let Some(reason) = Box::pin(server_at_work(&server)).await? {
            invalid!(tuning => reason);
        }
        let plan = Box::pin(Plan::of(&server)).await?;
        let (mut sites, others) = match direction {
            TuningDirection::Use => (plan.certain, Vec::new()),
            TuningDirection::Back => (plan.back, plan.changed_since),
        };
        sites.retain(|site| shown.is_none_or(|ids| ids.contains(&site.public_id)));
        let mut left = plan.stay;
        left.retain(|(site, _)| {
            others.iter().any(|other| other.id == site.id) || shown.is_some_and(|ids| ids.contains(&site.public_id))
        });
        if sites.is_empty() {
            invalid!(tuning => "There is nothing to change any more. Reload the page.");
        }
        let run = create!(ServerTuning {
            server_id: server.id,
            direction,
            actor: &user.name,
        })
        .await?;
        for site in &sites {
            create!(ServerTuningSite {
                tuning_id: run.id,
                site_id: Some(site.id),
                name: &site.name,
            })
            .await?;
        }
        for (site, stay) in &left {
            create!(ServerTuningSite {
                tuning_id: run.id,
                site_id: Some(site.id),
                name: &site.name,
                state: TunedState::Left,
                reason: Some(stay.meanwhile()),
                finished_at: laravel::now(),
            })
            .await?;
        }
        AuditLog::on_server(
            user,
            &server,
            "server.tuning",
            "started",
            Some(json!({ "direction": direction, "sites": sites.len() })),
        )
        .await?;
        Ok(run)
    })
    .await?;
    dispatch(run.id).await;
    Ok(run)
}

/// The minute's check sends it too, so a queue that is down only delays it.
async fn dispatch(tuning_id: u64) {
    if let Err(error) = (TuneServer { tuning_id }).dispatch().await {
        tracing::warn!(tuning_id, %error, "could not queue the next site of a tuning");
    }
}

/// Every minute: takes up what a worker left, tries a server again that was away, and tells what could not
/// be told.
pub async fn move_along() -> laravel::Result<()> {
    let untold = ServerTuningSite::query()
        .filter(ServerTuningSite::to_tell.eq(true))
        .pluck(ServerTuningSite::id)
        .await?;
    for id in untold {
        Box::pin(tell(id)).await;
    }
    for run in ServerTuning::open()
        .filter(ServerTuning::server_id.is_in(Server::known_ids()))
        .get()
        .await?
    {
        if due(&run) {
            dispatch(run.id).await;
        }
    }
    Ok(())
}

/// The sites that a run keeps for itself. It frees them by itself, so nobody else may.
pub(super) fn held() -> Builder<ServerTuningSite> {
    ServerTuningSite::query().filter(ServerTuningSite::holds_site.eq(true))
}

/// Why nothing else may write the `.env` of this site now: the way back brings all of it into use.
pub(super) async fn address_waits(site_id: u64) -> laravel::Result<Option<&'static str>> {
    let waits = ServerTuningSite::query()
        .filter(ServerTuningSite::site_id.eq(site_id) & ServerTuningSite::state.eq(TunedState::Undoing))
        .filter(ServerTuningSite::finished_at.is_null())
        .exists()
        .await?;
    Ok(waits.then_some(STILL_WAITS))
}

fn due(run: &ServerTuning) -> bool {
    let Some(seen) = run.seen_at else {
        return true;
    };
    let now = laravel::now().timestamp().as_second();
    let quiet = now - seen.as_second();
    if run.claim_id.is_some() {
        return quiet >= SILENT_SECONDS;
    }
    // A server that is away for days is not asked every minute.
    let waits = run.waits_since.map_or(0, |since| now - since.as_second());
    quiet >= (waits / 10).clamp(SILENT_SECONDS, 30 * 60)
}

/// The alert about a site that is not as it was before. It never touches the site again.
async fn tell(id: u64) {
    let told = db::transaction(async |_| {
        let row = ServerTuningSite::query().lock_for_update().find(id).await?;
        let Some(mut row) = row.filter(|row| row.to_tell) else {
            return Ok(());
        };
        if let Some(site_id) = row.site_id
            && let Some(site) = Site::find(site_id).await?
        {
            let mut reason = row.reason.clone().unwrap_or_default();
            if row.finished_at.is_none() {
                reason.push_str(
                    " Sokmo could not put its address from before back yet, so the app may be without its database. It \
                     tries again by itself.",
                );
            }
            Box::pin(notify(notifications::environment_failure(&site, &reason))).await?;
        }
        update!(row {
            to_tell: false,
            told_at: laravel::now(),
        })
        .await?;
        Ok(())
    })
    .await;
    if let Err(error) = told {
        tracing::error!(id, %error, "could not tell about a site that was tuned");
    }
}

/// One worker of a run. It lost its claim when another one took over.
struct Run {
    id: u64,
    claim_id: Uuid,
    direction: TuningDirection,
    server: Server,
}

/// A site in the hands of this worker, with the lock of its environment.
struct Held {
    row_id: u64,
    site: Site,
}

enum Turn {
    Try(Box<Held>),
    /// The site may have either address. `String` says why it goes back.
    Undo(Box<Held>, String),
    /// Nothing had to be done for this one.
    Next,
    Wait(String),
    Over,
    Lost,
}

enum After {
    Next,
    /// Nothing can happen now. The minute's check tries again.
    Wait(String),
    Over,
}

/// What became of a site.
enum End {
    Done,
    Left(String),
    /// Its address from before is back, and the run stops here.
    Kept {
        reason: String,
        alarm: bool,
        /// Whether the server said that the app has it.
        in_use: bool,
    },
    /// Somebody changed its `.env` on the server before the way back. Nobody knows what is right, so the run
    /// stops here too.
    Changed(String),
}

/// What the server said to a command. A connection that broke is not a "no".
enum Answer {
    Yes,
    No,
    Nothing,
}

/// How Sokmo can know whether the app answers.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asks {
    /// On its own server, and then at the public address.
    App,
    /// Only at the public address, which leads to this server.
    Public,
    /// Another server can answer at the public address, and the agent is too old to ask the app.
    Nobody,
}

/// A site on its server, ready for commands.
struct Place {
    app: Connection,
    target: SiteTarget,
    asks: Asks,
}

/// What the app says after a restart.
enum Seen {
    Up,
    /// Where it did not answer with 200.
    Down(&'static str),
    /// The connection to its server broke.
    NoAnswer,
    /// See [`Asks::Nobody`].
    Unknown,
}

/// Why a site is not tried.
enum Not {
    Now(String),
    AtAll(String),
}

/// Why the new address does not stay.
enum Failed {
    /// Nothing was written.
    Before(Not),
    /// Something was written.
    Back(String),
    /// Nobody knows what the server did, or still does.
    NoAnswer,
    /// Another worker has the run.
    Lost,
}

/// Takes the next site of a run, unless another worker is at it.
pub async fn advance(
    remote: &dyn Remote,
    dns: &dyn dns::Resolver,
    options: &DeployOptions,
    tuning_id: u64,
) -> laravel::Result<()> {
    let Some(run) = Box::pin(claim(tuning_id)).await? else {
        return Ok(());
    };
    let after = tokio::select! {
        after = Box::pin(run.work(remote, dns, options)) => after?,
        // The other worker puts the address from before back, so this one must not touch anything any more.
        () = run.stay_alive() => {
            tracing::warn!(tuning_id, "another worker took over a tuning");
            return Ok(());
        }
    };
    let goes_on = matches!(after, After::Next);
    Box::pin(run.leave(after)).await?;
    if goes_on {
        dispatch(tuning_id).await;
    }
    Ok(())
}

fn mine(id: u64, claim_id: Uuid) -> Builder<ServerTuning> {
    ServerTuning::open().filter(ServerTuning::id.eq(id) & ServerTuning::claim_id.eq(claim_id))
}

async fn claim(id: u64) -> laravel::Result<Option<Run>> {
    let claim_id = laravel::str::uuid();
    db::transaction(async |_| {
        let run = ServerTuning::query()
            .filter(ServerTuning::server_id.is_in(Server::known_ids()))
            .lock_for_update()
            .find(id)
            .await?;
        let Some(mut run) = run.filter(|run| run.finished_at.is_none() && due(run)) else {
            return Ok(None);
        };
        update!(run {
            claim_id: Some(claim_id),
            seen_at: laravel::now(),
        })
        .await?;
        Ok(Some(Run {
            id,
            claim_id,
            direction: run.direction,
            server: Server::find_or_fail(run.server_id).await?,
        }))
    })
    .await
}

async fn hold(site: &mut Site, holds: bool) -> laravel::Result<()> {
    update!(site {
        environment_pending_at: holds.then(|| laravel::now().timestamp()),
        environment_claimed: holds,
    })
    .await?;
    Ok(())
}

impl Run {
    /// Ends only when this worker is no longer the one that has the run.
    async fn stay_alive(&self) {
        loop {
            tokio::time::sleep(SIGN_OF_LIFE).await;
            let seen = update!(mine(self.id, self.claim_id) { seen_at: laravel::now() }).await;
            if matches!(seen, Ok(0)) {
                return;
            }
        }
    }

    async fn is_mine(&self) -> bool {
        update!(mine(self.id, self.claim_id) { seen_at: laravel::now() })
            .await
            .is_ok_and(|rows| rows == 1)
    }

    async fn work(
        &self,
        remote: &dyn Remote,
        dns: &dyn dns::Resolver,
        options: &DeployOptions,
    ) -> laravel::Result<After> {
        loop {
            match Box::pin(self.take()).await? {
                Turn::Next => {}
                Turn::Try(held) => return Box::pin(self.change(remote, dns, options, &held)).await,
                Turn::Undo(held, reason) => return Box::pin(self.put_back(remote, dns, options, &held, &reason)).await,
                Turn::Wait(reason) => return Ok(After::Wait(reason)),
                Turn::Over => return Ok(After::Over),
                // `leave` finds the claim of the other worker and changes nothing.
                Turn::Lost => return Ok(After::Wait(String::new())),
            }
        }
    }

    /// Looks at the next site again, and takes the lock of its environment if it is still certain.
    async fn take(&self) -> laravel::Result<Turn> {
        db::transaction(async |_| {
            let rows = ServerTuningSite::query()
                .filter(ServerTuningSite::tuning_id.eq(self.id))
                .filter(ServerTuningSite::finished_at.is_null())
                .order_by(ServerTuningSite::id)
                .get()
                .await?;
            // One that a worker began comes first: it may have either address.
            let begun = rows.iter().find(|row| row.state != TunedState::Waiting);
            let Some(next) = begun.or(rows.first()) else {
                return Ok(Turn::Over);
            };
            let site = match next.site_id {
                Some(id) => Site::query().lock_for_update().find(id).await?,
                None => None,
            };
            if mine(self.id, self.claim_id).lock_for_update().first().await?.is_none() {
                return Ok(Turn::Lost);
            }
            let mut row = ServerTuningSite::query()
                .lock_for_update()
                .find_or_fail(next.id)
                .await?;
            let Some(mut site) = site else {
                if row.state == TunedState::Waiting {
                    leave_out(&mut row, REMOVED).await?;
                    return Ok(Turn::Next);
                }
                let reason = row.reason.clone().unwrap_or_else(|| STOPPED.into());
                leave_out(&mut row, &format!("{reason} {REMOVED}")).await?;
                let error = format!("{} was removed while Sokmo changed its address.", row.name);
                self.finish(TuningState::Stopped, Some(error)).await?;
                return Ok(Turn::Over);
            };
            if row.state == TunedState::Checking && !row.write_tried {
                // A worker stopped while it only looked.
                hold(&mut site, false).await?;
                update!(row {
                    state: TunedState::Waiting,
                    holds_site: false,
                })
                .await?;
            }
            if row.state != TunedState::Waiting {
                if !row.holds_site && Box::pin(site_at_work(&site)).await? {
                    return Ok(Turn::Wait(format!("Another change of {} is running.", site.name)));
                }
                // A deploy came while the address waited.
                if !row.holds_site && (site.running_release.is_some() || site.release_unknown()) {
                    return Ok(Turn::Wait(format!(
                        "{} still runs an older release, and a restart would start another one. Deploy it again, then \
                         its old address comes back.",
                        site.name
                    )));
                }
                hold(&mut site, true).await?;
                let reason = row.reason.clone().unwrap_or_else(|| STOPPED.into());
                // A worker that stopped with the site in its hands did not hear an answer either.
                let unanswered_at = if row.holds_site {
                    Some(laravel::now().timestamp())
                } else {
                    row.unanswered_at
                };
                update!(row {
                    state: TunedState::Undoing,
                    reason: Some(reason.as_str()),
                    holds_site: true,
                    unanswered_at,
                })
                .await?;
                return Ok(Turn::Undo(Box::new(Held { row_id: row.id, site }), reason));
            }
            let stay = match way(&site) {
                Some(way) if way == self.direction.from() => stays(&site),
                _ => Some(Stay::OwnAddress),
            };
            let stay = match stay {
                None if Box::pin(site_at_work(&site)).await? => Some(Stay::Busy),
                stay => stay,
            };
            if let Some(stay) = stay {
                leave_out(&mut row, stay.meanwhile()).await?;
                return Ok(Turn::Next);
            }
            if let Some(reason) = Box::pin(server_at_work(&self.server)).await? {
                return Ok(Turn::Wait(reason));
            }
            hold(&mut site, true).await?;
            update!(row {
                state: TunedState::Checking,
                holds_site: true,
            })
            .await?;
            Ok(Turn::Try(Box::new(Held { row_id: row.id, site })))
        })
        .await
    }

    /// One site, from the look at it to its new address or back.
    async fn change(
        &self,
        remote: &dyn Remote,
        dns: &dyn dns::Resolver,
        options: &DeployOptions,
        held: &Held,
    ) -> laravel::Result<After> {
        let reached = Box::pin(self.reach(remote, dns, &held.site)).await;
        let place = match reached {
            Ok(reached) => reached,
            Err(reason) => {
                self.set_down(held).await?;
                return Ok(After::Wait(reason));
            }
        };
        let opened = match Box::pin(self.look(remote, held, &place)).await {
            Ok(opened) => opened,
            Err(not) => return self.not_tried(held, not).await,
        };
        self.goes_on().await?;
        let tried = Box::pin(self.try_new(remote, options, held, &place, opened)).await;
        let lost = matches!(tried, Err(Failed::NoAnswer));
        let reason = match tried {
            Ok(()) => return self.end(held, End::Done).await,
            Err(Failed::Before(not)) => return self.not_tried(held, not).await,
            Err(Failed::Lost) => return Ok(After::Wait(String::new())),
            Err(Failed::Back(reason)) => reason,
            Err(Failed::NoAnswer) => NO_ANSWER.into(),
        };
        // Saved first, so that the page says it and a later worker knows why.
        self.turn_back(held, &reason, lost).await?;
        Box::pin(self.put_back(remote, dns, options, held, &reason)).await
    }

    async fn not_tried(&self, held: &Held, not: Not) -> laravel::Result<After> {
        match not {
            Not::AtAll(reason) => self.end(held, End::Left(reason)).await,
            Not::Now(reason) => {
                self.set_down(held).await?;
                Ok(After::Wait(reason))
            }
        }
    }

    /// For an error from before anything was written.
    fn unread(&self, error: &laravel::Error) -> Not {
        if error.is::<environments::NoAnswer>() {
            return Not::Now(self.away());
        }
        if error.is::<environments::EnvNotKnown>() {
            return Not::AtAll(NOT_OURS.into());
        }
        let said = environments::told(error);
        Not::AtAll(said.unwrap_or_else(|| "Sokmo could not read the environment on the server.".into()))
    }

    fn away(&self) -> String {
        format!(
            "Sokmo could not connect to {}. It tries again by itself.",
            self.server.name
        )
    }

    async fn reach(&self, remote: &dyn Remote, dns: &dyn dns::Resolver, site: &Site) -> Result<Place, String> {
        let away = || self.away();
        let mut server = Server::find_or_fail(self.server.id).await.map_err(|_| away())?;
        if let Some(reason) = refusal(&server) {
            return Err(reason);
        }
        let app = remote.connect(&server).await.map_err(|_| away())?;
        let version = match Box::pin(agent_updates::keep_current_now(&app, &mut server, ENVIRONMENT_AGENT)).await {
            Ok(Some(version)) if version >= ENVIRONMENT_AGENT => version,
            _ => return Err(server.newer_agent().unwrap_or_else(away)),
        };
        Box::pin(agent_updates::ready_for(&app, &mut server, site)).await?;
        let app = app.of_site(Some(version), site);
        let target = site
            .target()
            .map_err(|_| format!("The settings of {} are not complete.", site.name))?;
        let asks = if version >= SITE_ANSWER_AGENT {
            Asks::App
        } else {
            let found = dns::status(dns, &site.domain, &server.public_addresses()).await;
            if found.is_ok_and(|found| found.status == "matches") {
                Asks::Public
            } else {
                Asks::Nobody
            }
        };
        Ok(Place { app, target, asks })
    }

    /// Asks the app on its own server, until it answered with 200 often enough in a row or the time is over.
    async fn answers_here(&self, place: &Place, options: &DeployOptions) -> Answer {
        let Ok(command) = site_answer(place.target.id, &place.target.health_path) else {
            return Answer::No;
        };
        let started = std::time::Instant::now();
        let mut in_a_row = 0;
        loop {
            let answer = match commands::capture(&*place.app.runner, &command).await {
                Ok(out) if out.disconnected => Answer::Nothing,
                Ok(out) if out.succeeded && out.last_line().trim() == "200" => Answer::Yes,
                Ok(_) => Answer::No,
                Err(_) => Answer::Nothing,
            };
            if matches!(answer, Answer::Yes) {
                in_a_row += 1;
                if in_a_row >= options.health_passes {
                    return answer;
                }
            } else {
                in_a_row = 0;
                if started.elapsed() >= options.health_timeout {
                    return answer;
                }
            }
            tokio::time::sleep(options.health_interval).await;
        }
    }

    /// After a restart, as after a deploy.
    async fn answers(&self, remote: &dyn Remote, options: &DeployOptions, place: &Place) -> Seen {
        match place.asks {
            Asks::App => match self.answers_here(place, options).await {
                Answer::Yes => {}
                Answer::No => return Seen::Down(" on this server"),
                Answer::Nothing => return Seen::NoAnswer,
            },
            Asks::Public => {}
            Asks::Nobody => return Seen::Unknown,
        }
        if is_up(
            health::wait_for_app(&place.target, &*remote.health(), options)
                .await
                .result,
        ) {
            Seen::Up
        } else {
            Seen::Down("")
        }
    }

    /// Everything that can be known before something changes. Returns whether the app can say by itself that it
    /// reaches its database.
    async fn look(&self, remote: &dyn Remote, held: &Held, place: &Place) -> Result<bool, Not> {
        let Place { app, target, asks } = place;
        let not = |reason: &str| Not::AtAll(reason.to_owned());
        let now = || Not::Now(self.away());
        let mut site = held.site.clone();
        environments::take_app_key(app, &mut site)
            .await
            .map_err(|error| self.unread(&error))?;
        let down = |place: &str| {
            let path = &site.health_path;
            Not::AtAll(format!("{path} did not answer with 200{place} before the change."))
        };
        let once = DeployOptions {
            health_timeout: Duration::ZERO,
            health_passes: 1,
            ..DeployOptions::default()
        };
        match asks {
            Asks::App => match self.answers_here(place, &once).await {
                Answer::Yes => {}
                Answer::No => return Err(down(" on this server")),
                Answer::Nothing => return Err(now()),
            },
            Asks::Public => {}
            Asks::Nobody => {
                return Err(Not::AtAll(format!(
                    "The agent of this server cannot ask the app itself yet, and Sokmo cannot tell that {} leads to \
                     this server.",
                    site.domain
                )));
            }
        }
        if !is_up(remote.health().check(&target.health_url()).await) {
            return Err(down(""));
        }
        let (_, password) = written(&site).ok_or_else(|| not(Stay::OwnAddress.meanwhile()))?;
        let (host, refused) = match self.direction.to() {
            Way::Socket => (
                databases::SOCKET_FOLDERS[0],
                "PostgreSQL does not let this site in without the network.",
            ),
            // Over the socket nobody noticed a password that is wrong.
            Way::Network => (
                "127.0.0.1",
                "PostgreSQL does not take the password of this site over the network.",
            ),
        };
        match databases::ask_sign_in(app, target, host, &password).await {
            Some(LoginLook::Ok) => {}
            Some(_) => return Err(not(refused)),
            None => return Err(now()),
        }
        match Box::pin(self.opens(&site, app, target)).await {
            Answer::Yes => Ok(true),
            Answer::No => Ok(false),
            Answer::Nothing => Err(now()),
        }
    }

    /// `migrate:status` reads the database, which the health page of an app may not do. On a PHP site it takes
    /// the address from the cached configuration, which [`Self::restart`] writes from the `.env` just before.
    async fn opens(&self, site: &Site, app: &Connection, target: &SiteTarget) -> Answer {
        if site.runtime == Runtime::Go {
            return Answer::No;
        }
        let command = site_data::app_command(target, app.agent(), AppCommand::MigrateStatus);
        match commands::capture(&*app.runner, &command).await {
            Ok(out) if out.succeeded => Answer::Yes,
            Ok(out) if !out.disconnected => Answer::No,
            _ => Answer::Nothing,
        }
    }

    async fn try_new(
        &self,
        remote: &dyn Remote,
        options: &DeployOptions,
        held: &Held,
        place: &Place,
        opened: bool,
    ) -> Result<(), Failed> {
        let Place { app, target, .. } = place;
        let back = |reason: &str| Err(Failed::Back(reason.to_owned()));
        // The app key may have come from the server a moment ago.
        let Ok(site) = Site::find_or_fail(held.site.id).await else {
            return back("Sokmo could not read the environment.");
        };
        let Some(environment) = turned(&site, self.direction.to()) else {
            return back(Stay::OwnAddress.meanwhile());
        };
        // From the write on, a site that does not work needs a way back.
        let lines = environments::same_app_key(app, &site, &environment)
            .await
            .map_err(|error| Failed::Before(self.unread(&error)))?;
        let tried = self.with_rows(held, async |_, mut row| {
            update!(row { write_tried: true }).await?;
            Ok(())
        });
        // Another worker puts the address from before back, so nothing may come after it.
        if tried.await.is_err() || !self.is_mine().await {
            return Err(Failed::Lost);
        }
        let known = [environments::contents(&site)];
        if let Err(error) = environments::replace(app, &site, &environment, &known, Some(lines)).await {
            return if error.is::<environments::EnvNotKnown>() || error.is::<NoAppKey>() {
                Err(Failed::Before(self.unread(&error)))
            } else if error.is::<environments::NoAnswer>()
                || error.is::<environments::EnvCutOff>()
                || error.is::<RunnerError>()
            {
                Err(Failed::NoAnswer)
            } else {
                back("Sokmo could not write the environment on the server.")
            };
        }
        if !self.is_mine().await {
            return Err(Failed::Lost);
        }
        match Box::pin(self.restart(&site, app, target)).await {
            Answer::Yes => {}
            Answer::No => return back("The app did not restart."),
            Answer::Nothing => return Err(Failed::NoAnswer),
        }
        let with = self.direction.with();
        match Box::pin(self.answers(remote, options, place)).await {
            Seen::Up => {}
            Seen::Down(here) => {
                return back(&format!("{with}, {} did not answer with 200{here}.", site.health_path));
            }
            Seen::NoAnswer => return Err(Failed::NoAnswer),
            Seen::Unknown => return back("Sokmo could not ask the app itself."),
        }
        if opened {
            match Box::pin(self.opens(&site, app, target)).await {
                Answer::Yes => {}
                Answer::No => return back(&format!("{with}, the app could not open its database.")),
                Answer::Nothing => return Err(Failed::NoAnswer),
            }
        }
        Ok(())
    }

    /// Brings the `.env` that was just written into use.
    async fn restart(&self, site: &Site, app: &Connection, target: &SiteTarget) -> Answer {
        let command = commands::use_environment(target);
        let said = commands::capture(&*app.runner, &command).await;
        let says = |marker: &str| {
            let lines = said.as_ref().map_or(&[][..], |out| &out.lines);
            lines.iter().any(|line| line.trim() == marker)
        };
        let answer = if says(commands::APP_RESTARTED) {
            Answer::Yes
        } else if says(commands::APP_NOT_RESTARTED) {
            Answer::No
        } else {
            Answer::Nothing
        };
        if sites::refresh_units(app, site).await.is_err() {
            tracing::warn!(site_id = site.id, "could not refresh unit states after a tuning");
        }
        answer
    }

    /// Writes what the panel has, however far the change came.
    async fn put_back(
        &self,
        remote: &dyn Remote,
        dns: &dyn dns::Resolver,
        options: &DeployOptions,
        held: &Held,
        reason: &str,
    ) -> laravel::Result<After> {
        let Ok(place) = Box::pin(self.reach(remote, dns, &held.site)).await else {
            return self.park(held).await;
        };
        let Place { app, target, .. } = &place;
        let Ok(site) = Site::find_or_fail(held.site.id).await else {
            return self.park(held).await;
        };
        if !self.is_mine().await {
            return Ok(After::Wait(String::new()));
        }
        let old = environments::contents(&site);
        let new = turned(&site, self.direction.to());
        // Nobody knows which of the two is there.
        let known: Vec<&str> = std::iter::once(old).chain(new.as_deref()).collect();
        if let Err(error) = environments::replace(app, &site, old, &known, None).await {
            if error.is::<environments::EnvNotKnown>() {
                let reason =
                    format!("{reason} Somebody changed its .env on the server meanwhile, so Sokmo left it alone.");
                return self.end(held, End::Changed(reason)).await;
            }
            // Waiting for someone to fix the site user or the file could hold up the run forever.
            if let Some(line) = error.downcast_ref::<NoAppKey>()
                && !matches!(line, NoAppKey::Moves)
            {
                return self.end(held, End::Changed(format!("{reason} {line}"))).await;
            }
            return self.park(held).await;
        }
        if !self.is_mine().await {
            return Ok(After::Wait(String::new()));
        }
        let returned = self.direction.returned();
        let (said, alarm, in_use) = match Box::pin(self.restart(&site, app, target)).await {
            // The app can still have the address that did not work.
            Answer::Nothing => {
                self.unanswered(held).await?;
                return self.park(held).await;
            }
            Answer::No if self.can_still_run(held, target).await? => return self.park(held).await,
            Answer::No => (
                "in its settings, but the app did not restart with it. Look at its logs.",
                true,
                false,
            ),
            Answer::Yes => match Box::pin(self.answers(remote, options, &place)).await {
                Seen::Up => ("and the app answers again.", false, true),
                Seen::Down(_) => ("but the app does not answer. Look at its logs.", true, true),
                Seen::NoAnswer => return self.park(held).await,
                Seen::Unknown => ("but Sokmo could not ask the app itself. Look at the site.", true, true),
            },
        };
        let comma = if said.starts_with("in ") { "" } else { "," };
        let reason = format!("{reason} The {returned}{comma} {said}");
        self.end(held, End::Kept { reason, alarm, in_use }).await
    }

    async fn unanswered(&self, held: &Held) -> laravel::Result<()> {
        self.with_rows(held, async |_, mut row| {
            update!(row {
                unanswered_at: laravel::now()
            })
            .await?;
            Ok(())
        })
        .await
    }

    /// Whether a restart that nobody heard of may not be over. The server refuses a second one beside it, so a
    /// "no" says nothing about the app.
    async fn can_still_run(&self, held: &Held, target: &SiteTarget) -> laravel::Result<bool> {
        let row = ServerTuningSite::find_or_fail(held.row_id).await?;
        let longest = i64::try_from(commands::use_environment(target).timeout.as_secs())?;
        let now = laravel::now().timestamp().as_second();
        Ok(row.unanswered_at.is_some_and(|at| now - at.as_second() < longest))
    }

    /// `lost` when the server did not answer.
    async fn turn_back(&self, held: &Held, reason: &str, lost: bool) -> laravel::Result<()> {
        db::transaction(async |_| {
            if mine(self.id, self.claim_id).lock_for_update().first().await?.is_none() {
                return Ok(());
            }
            let mut row = ServerTuningSite::query()
                .lock_for_update()
                .find_or_fail(held.row_id)
                .await?;
            update!(row {
                state: TunedState::Undoing,
                reason: Some(reason),
                unanswered_at: lost.then(|| laravel::now().timestamp()),
            })
            .await?;
            Ok(())
        })
        .await
    }

    /// The server answers, so nothing waits any more.
    async fn goes_on(&self) -> laravel::Result<()> {
        update!(mine(self.id, self.claim_id) {
            error: None::<String>,
            waits_since: None::<Timestamp>,
        })
        .await?;
        Ok(())
    }

    /// Gives a site back that nothing was done to. It has its turn again.
    async fn set_down(&self, held: &Held) -> laravel::Result<()> {
        self.with_rows(held, async |site, mut row| {
            if let Some(mut site) = site {
                hold(&mut site, false).await?;
            }
            update!(row {
                state: TunedState::Waiting,
                holds_site: false,
            })
            .await?;
            Ok(())
        })
        .await
    }

    /// Nobody knows yet that the address from before is in use. The site is free meanwhile, so that it can be
    /// removed when the server never comes back. Only its settings wait, see [`address_waits`].
    async fn park(&self, held: &Held) -> laravel::Result<After> {
        self.with_rows(held, async |site, mut row| {
            if let Some(mut site) = site {
                hold(&mut site, false).await?;
            }
            let untold = row.told_at.is_none();
            update!(row {
                holds_site: false,
                to_tell: untold,
            })
            .await?;
            Ok(())
        })
        .await?;
        Box::pin(tell(held.row_id)).await;
        Ok(After::Wait(format!(
            "Sokmo could not put the address of {} back yet. It tries again by itself.",
            held.site.name
        )))
    }

    /// Ends a site, and with one that did not work the whole run.
    async fn end(&self, held: &Held, end: End) -> laravel::Result<After> {
        let stops = matches!(end, End::Kept { .. } | End::Changed(_));
        self.with_rows(held, async |site, mut row| {
            let to = match self.direction.to() {
                Way::Socket => "socket",
                Way::Network => "network",
            };
            if let Some(mut site) = site {
                if matches!(end, End::Done) {
                    // The site was held, so only its app key can have changed.
                    let environment = turned(&site, self.direction.to()).or_abort(409)?;
                    update!(site {
                        environment: environment.as_str()
                    })
                    .await?;
                }
                hold(&mut site, false).await?;
                let failed = match &end {
                    End::Done => None,
                    End::Left(reason) | End::Kept { reason, .. } | End::Changed(reason) => Some(reason),
                };
                if !matches!(end, End::Left(_)) {
                    create!(AuditLog {
                        team_id: site.team_id,
                        actor_type: ActorType::Sokmo,
                        actor_name: "Sokmo",
                        action: "site.database_way",
                        target: &site.domain,
                        result: if failed.is_some() { "failed" } else { "succeeded" },
                        meta: Some(json!({
                            "to": to,
                            "reason": failed,
                            "back": matches!(end, End::Kept { in_use: true, .. }),
                        })),
                    })
                    .await?;
                }
            }
            let (state, reason, alarm) = match &end {
                End::Done => (TunedState::Done, None, false),
                End::Left(reason) => (TunedState::Left, Some(reason.clone()), false),
                End::Kept { reason, alarm, .. } => (TunedState::Kept, Some(reason.clone()), *alarm),
                End::Changed(reason) => (TunedState::Left, Some(reason.clone()), true),
            };
            update!(row {
                state,
                reason,
                holds_site: false,
                to_tell: alarm,
                finished_at: laravel::now(),
            })
            .await?;
            if stops {
                let error = matches!(end, End::Changed(_)).then(|| {
                    format!(
                        "Somebody changed the .env of {} on the server meanwhile, so Sokmo left it alone. Compare its \
                         DATABASE_URL with the one on the Environment tab.",
                        held.site.name
                    )
                });
                self.finish(TuningState::Stopped, error).await?;
            }
            Ok(())
        })
        .await?;
        Box::pin(tell(held.row_id)).await;
        Ok(if stops { After::Over } else { After::Next })
    }

    /// Runs `write` with the site and its row, if this worker still has the run. The site can be gone.
    async fn with_rows(
        &self,
        held: &Held,
        write: impl AsyncFnOnce(Option<Site>, ServerTuningSite) -> laravel::Result<()>,
    ) -> laravel::Result<()> {
        Box::pin(db::transaction(async |_| {
            let site = Site::query().lock_for_update().find(held.site.id).await?;
            if mine(self.id, self.claim_id).lock_for_update().first().await?.is_none() {
                return Ok(());
            }
            let row = ServerTuningSite::query()
                .lock_for_update()
                .find_or_fail(held.row_id)
                .await?;
            write(site, row).await
        }))
        .await
    }

    /// Ends the run, in the transaction of the caller, who has its lock.
    async fn finish(&self, state: TuningState, error: Option<String>) -> laravel::Result<()> {
        update!(ServerTuningSite::query()
            .filter(ServerTuningSite::tuning_id.eq(self.id) & ServerTuningSite::finished_at.is_null()) {
            state: TunedState::Untouched,
            finished_at: laravel::now(),
        })
        .await?;
        let done = ServerTuningSite::query()
            .filter(ServerTuningSite::tuning_id.eq(self.id) & ServerTuningSite::state.eq(TunedState::Done))
            .count()
            .await?;
        create!(AuditLog {
            team_id: self.server.team_id,
            actor_type: ActorType::Sokmo,
            actor_name: "Sokmo",
            action: "server.tuning",
            target: &self.server.name,
            result: if state == TuningState::Done {
                "succeeded"
            } else {
                "failed"
            },
            meta: Some(
                json!({ "server_id": self.server.id, "direction": self.direction, "sites": done, "reason": error })
            ),
        })
        .await?;
        update!(mine(self.id, self.claim_id) {
            state,
            error,
            finished_at: laravel::now(),
        })
        .await?;
        Ok(())
    }

    /// Gives the run to the next worker, lets it wait, or ends it.
    async fn leave(&self, after: After) -> laravel::Result<()> {
        db::transaction(async |_| {
            let Some(mut run) = mine(self.id, self.claim_id).lock_for_update().first().await? else {
                return Ok(());
            };
            let (reason, waits_since) = match after {
                After::Over => return self.finish(TuningState::Done, None).await,
                After::Next => (None, None),
                After::Wait(reason) => (Some(reason), run.waits_since.or(Some(laravel::now().timestamp()))),
            };
            let waited = waits_since.map_or(0, |since| laravel::now().timestamp().as_second() - since.as_second());
            let undoing = ServerTuningSite::query()
                .filter(ServerTuningSite::tuning_id.eq(self.id) & ServerTuningSite::state.eq(TunedState::Undoing))
                .exists()
                .await?;
            // A site that may have either address is never given up.
            if waited >= WAIT_SECONDS && !undoing {
                let reason = reason.unwrap_or_default().replace(" It tries again by itself.", "");
                let error = format!("{reason} It tried for an hour, and the sites that are left keep their address.");
                return self.finish(TuningState::Stopped, Some(error)).await;
            }
            let seen_at = reason.is_some().then(|| laravel::now().timestamp());
            update!(run {
                error: reason,
                waits_since,
                claim_id: None::<Uuid>,
                seen_at,
            })
            .await?;
            Ok(())
        })
        .await
    }
}

async fn leave_out(row: &mut ServerTuningSite, reason: &str) -> laravel::Result<()> {
    update!(row {
        state: TunedState::Left,
        reason: Some(reason),
        holds_site: false,
        finished_at: laravel::now(),
    })
    .await?;
    Ok(())
}

fn is_up(answer: health::Answer) -> bool {
    answer.is_ok_and(|answer| answer.is_up())
}
