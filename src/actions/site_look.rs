//! Where the way from a visitor to the database stops, for a site that is down: what its server says
//! right now, next to what the panel knows by itself. It says what is. Only when the way to the server is broken, it
//! names the likely cause: `domain_way.rs` finds it.

use laravel::cache;
use laravel::str::Uuid;
use laravel::time::{Dates, Timestamp, ToSpan};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sokmo_engine::WebServer;
use sokmo_engine::agent::{self, SITE_LOOK_AGENT, SOCKET_LOOK_AGENT};
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::look::{LoginLook, SiteLook, UnitLook, UnitState};

use super::database_logins;
use super::domain_way::{Told, Way};
use super::log_sources::has_agent;
use crate::models::{HealthCheck, Runtime, Server, ServerMetric, Site, SiteStatus};
use crate::notifications::SiteMonitor;
use crate::services::commands::capture_data;
use crate::services::dns;
use crate::services::remote::Remote;
use crate::support::redact::Redactor;

/// So that ten open pages ask the server once.
const KEPT_SECONDS: i64 = 25;
/// The checks come every minute. The first error can be older than the first failed check.
const BEFORE_FIRST_CHECK: i64 = 60;
const LOG_HOURS: i64 = 24;
/// An older check says nothing about now.
const FRESH_CHECK_MINUTES: i64 = 3;
const LINE: usize = 400;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PartKind {
    Visitors,
    WebServer,
    App,
    Database,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Ok,
    Bad,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Part {
    pub kind: PartKind,
    pub state: State,
    /// What is known about it, without the full stop: the page can put a time behind it.
    pub fact: String,
    pub since: Option<Timestamp>,
    /// The line that comes to it from the part before it.
    pub line: State,
    /// What stops there, in a few words, when the line is broken.
    pub cut: Option<String>,
}

/// Where it stops, in one sentence.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Reason {
    pub part: PartKind,
    pub text: String,
    /// What to do, when it is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repair: Option<String>,
}

/// Where a part lives.
#[derive(Debug, Serialize)]
pub struct Place {
    pub id: Uuid,
    pub name: String,
}

#[derive(Debug, Serialize)]
pub struct Room {
    pub cpu_percent: Option<f32>,
    pub mem_used_percent: Option<i16>,
    pub disk_used_percent: Option<i16>,
    pub at: Timestamp,
}

/// The newest error in the app's own log, without secrets.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AppSaid {
    pub line: String,
    pub count: u32,
    /// There are more than were counted.
    pub more: bool,
    /// `None` when there can be older ones that were not read.
    pub first: Option<Timestamp>,
    pub last: Timestamp,
}

/// Why the server gave no facts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Silence {
    OldAgent,
    NoAnswer,
}

#[derive(Debug, Serialize)]
pub struct WhereItStops {
    /// When the server was asked.
    pub asked_at: Option<Timestamp>,
    pub silence: Option<Silence>,
    pub web_server: &'static str,
    pub parts: Vec<Part>,
    pub reason: Option<Reason>,
    pub server: Place,
    pub room: Option<Room>,
    /// Set when the database lives on another server.
    pub database_server: Option<Place>,
    /// The database is one that Sokmo did not make, so it does not know where it lives.
    pub database_elsewhere: bool,
    pub log_read: bool,
    /// It was read back to the moment the site went down, and not only the last [`LOG_HOURS`].
    pub log_whole: bool,
    /// The search stopped before it was through, so an older error can be missing.
    pub log_cut: bool,
    pub said: Option<AppSaid>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Asked {
    at: Timestamp,
    look: Option<SiteLook>,
}

impl WhereItStops {
    /// `None` for a site that is not down.
    pub async fn load(site: &Site) -> laravel::Result<Option<Self>> {
        if site.runtime == Runtime::Unknown || site.status != SiteStatus::Down || site.removing() {
            return Ok(None);
        }
        let since = SiteMonitor::query()
            .filter(SiteMonitor::site_id.eq(site.id))
            .value(SiteMonitor::failing_since)
            .await?
            .flatten();
        let Some(since) = since else { return Ok(None) };
        let server = Server::find_or_fail(site.server_id).await?;
        if !server.known() {
            return Ok(None);
        }
        let web = server.web_server.engine()?;
        let now = laravel::now().timestamp();
        let oldest = now.minus(LOG_HOURS.hours());
        let from = since.minus(BEFORE_FIRST_CHECK.seconds()).max(oldest);

        let asked = if has_agent(&server, SITE_LOOK_AGENT) {
            Some(ask(site, &server, from).await?)
        } else {
            None
        };
        let look = asked.as_ref().and_then(|asked| asked.look.as_ref());
        let check = HealthCheck::query()
            .filter(HealthCheck::site_id.eq(site.id))
            .filter(HealthCheck::checked_at.ge(now.minus(FRESH_CHECK_MINUTES.minutes())))
            .order_by(HealthCheck::checked_at.desc())
            .order_by(HealthCheck::id.desc())
            .first()
            .await?;
        let database_server = match site.database_server_id {
            Some(_) => Some(super::databases::host(site).await?),
            None => None,
        };
        let login = look.and_then(|look| look.login);
        let elsewhere = site.database == "none" && login.is_some();
        let check = check.as_ref().map(|check| (check.status_code, check.checked_at));
        let answers = look.and_then(|look| look.answer) == Some(200);
        let way = match check {
            Some((code, _)) if way_is_in_question(code, answers) => broken_way(site, &server).await?,
            _ => None,
        };
        let known = Known {
            way,
            web_server: web,
            health_path: &site.health_path,
            check,
            look,
            database: if site.database == "local" {
                Database::Here
            } else if database_server.is_some() || elsewhere {
                Database::Elsewhere
            } else {
                Database::None
            },
            program: (!elsewhere).then(|| site.database_program()),
        };
        let parts = known.parts();
        let reason = known.reason(&parts);
        let room = ServerMetric::query()
            .filter(ServerMetric::server_id.eq(server.id))
            .order_by(ServerMetric::captured_at.desc())
            .order_by(ServerMetric::id.desc())
            .first()
            .await?;
        Ok(Some(Self {
            asked_at: asked.as_ref().filter(|_| look.is_some()).map(|asked| asked.at),
            silence: match (&asked, look) {
                (_, Some(_)) => None,
                (None, _) => Some(Silence::OldAgent),
                (Some(_), None) => Some(Silence::NoAnswer),
            },
            web_server: web.name(),
            reason,
            parts,
            room: room.map(|metric| Room {
                cpu_percent: metric.cpu_percent(),
                mem_used_percent: metric.mem_used_percent,
                disk_used_percent: metric.disk_used_percent(),
                at: metric.captured_at,
            }),
            database_server: database_server.map(|host| Place {
                id: host.public_id,
                name: host.name,
            }),
            database_elsewhere: elsewhere,
            log_read: look.is_some_and(|look| look.log_read),
            log_whole: since >= oldest,
            log_cut: look.is_some_and(|look| look.log_cut),
            said: look.and_then(|look| said(look, from == oldest)),
            server: Place {
                id: server.public_id,
                name: server.name,
            },
        }))
    }
}

fn said(look: &SiteLook, only_a_day: bool) -> Option<AppSaid> {
    let error = look.error.as_ref()?;
    Some(AppSaid {
        line: error.line.clone(),
        count: error.count,
        more: error.more,
        first: (!only_a_day && !error.more)
            .then(|| Timestamp::from_second(error.first).ok())
            .flatten(),
        last: Timestamp::from_second(error.last).ok()?,
    })
}

/// Whether the last check can have failed on its way to the server. A redirect and Cloudflare's errors about a
/// certificate say so themselves. Every other answer comes from the app, unless the app is fine.
fn way_is_in_question(code: i32, app_answers: bool) -> bool {
    match code {
        200 => false,
        301 | 302 | 303 | 307 | 308 | 525 | 526 => true,
        _ => app_answers,
    }
}

/// What is wrong on the way, at most 25 seconds old.
async fn broken_way(site: &Site, server: &Server) -> laravel::Result<Option<Told>> {
    // Another address is another question, and a long domain does not fit into a key.
    let digest = hex::encode(Sha256::digest(format!("{}{}", site.domain, site.health_path)));
    let key = format!("site:way:{}:{digest}", site.public_id);
    if let Some(told) = cache::get(&key).await? {
        return Ok(told);
    }
    let dns = laravel::resolve::<dyn dns::Resolver>().await?;
    let way = Way::look(site, &server.public_addresses(), &*dns).await?;
    let told = way.map(|way| way.told());
    cache::put(&key, &told, KEPT_SECONDS.seconds()).await?;
    Ok(told)
}

/// The server's answer, at most 25 seconds old. Without one it is not asked again before that either.
async fn ask(site: &Site, server: &Server, since: Timestamp) -> laravel::Result<Asked> {
    let key = format!("site:look:{}", site.public_id);
    if let Some(asked) = cache::get(&key).await? {
        return Ok(asked);
    }
    let fresh = cache::lock(&format!("{key}:asks"), 20.seconds())?
        .block(12.seconds())
        .get(async || {
            if let Some(asked) = cache::get(&key).await? {
                return Ok(asked);
            }
            let look = match answer(site, server, since).await {
                Ok(look) => Some(look),
                Err(error) => {
                    tracing::info!(site = site.id, %error, "the server did not say where the site stops");
                    None
                }
            };
            let asked = Asked {
                at: laravel::now().timestamp(),
                look,
            };
            cache::put(&key, &asked, KEPT_SECONDS.seconds()).await?;
            Ok::<Asked, laravel::Error>(asked)
        })
        .await;
    Ok(fresh.unwrap_or_else(|_| Asked {
        at: laravel::now().timestamp(),
        look: None,
    }))
}

async fn answer(site: &Site, server: &Server, since: Timestamp) -> laravel::Result<SiteLook> {
    let command = agent::site_look(site.id, &site.health_path, since.as_second())?;
    let remote = laravel::resolve::<dyn Remote>().await?;
    let connection = remote.connect_for_poll(server).await?;
    let result = capture_data(&*connection.runner, &command).await?;
    if !result.succeeded {
        return Err(laravel::Error::msg(format!(
            "{} failed ({})",
            command.display, result.exit
        )));
    }
    let mut look: SiteLook = serde_json::from_str(&result.lines.concat())?;
    if let Some(login) = &mut look.login
        && !has_agent(server, SOCKET_LOOK_AGENT)
        && database_logins::has_socket_address(site)
    {
        *login = LoginLook::Unknown;
    }
    if let Some(error) = &mut look.error {
        // Cut after the secrets are gone: half of one would not be found.
        error.line = Redactor::for_site(site).redact(&error.line);
        if error.line.len() > LINE {
            error.line.truncate(error.line.floor_char_boundary(LINE));
            error.line.push('…');
        }
    }
    Ok(look)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Database {
    None,
    Here,
    Elsewhere,
}

struct Known<'a> {
    /// What keeps visitors from the server.
    way: Option<Told>,
    web_server: WebServer,
    health_path: &'a str,
    /// The last check from outside, when it is fresh. `0` is no answer.
    check: Option<(i32, Timestamp)>,
    look: Option<&'a SiteLook>,
    database: Database,
    /// `None` when Sokmo did not make the database.
    program: Option<DatabaseKind>,
}

/// PostgreSQL or MySQL on the server of the site.
struct Program {
    /// With its version, such as `MySQL 9.7`.
    name: String,
    runs: bool,
    connections: Option<(u32, u32)>,
}

impl Known<'_> {
    fn parts(&self) -> Vec<Part> {
        let mut web_server = self.web_server();
        let mut app = self.app();
        if self.way.is_none() && app.state == State::Ok && web_server.state == State::Ok {
            // The server is fine and a visitor still gets no page, so it stops on the way there.
            match self.code() {
                Some(0) => (web_server.line, web_server.cut) = (State::Bad, Some("No answer".into())),
                Some(code) if code != 200 => {
                    (app.line, app.cut) = (State::Bad, Some(format!("Visitors got {code}")));
                }
                _ => {}
            }
        }
        if let Some(way) = &self.way {
            (web_server.line, web_server.cut) = (State::Bad, Some(way.cut().into()));
            (app.line, app.cut) = (State::Ok, None);
        }
        let mut parts = vec![self.visitors(), web_server, app];
        parts.extend(self.database());
        parts
    }

    fn code(&self) -> Option<i32> {
        self.check.map(|(code, _)| code)
    }

    /// Whether the app gave the visitor's request an answer, through the web server.
    fn app_answered(&self) -> bool {
        self.code().is_some_and(|code| !matches!(code, 0 | 502..=504))
    }

    fn visitors(&self) -> Part {
        if let Some(way) = &self.way {
            return part(PartKind::Visitors, State::Unknown, way.visitors());
        }
        let (state, fact) = match self.code() {
            Some(0) => (State::Unknown, "The last check got no answer"),
            Some(_) => (State::Ok, "The domain and HTTPS work"),
            None => (State::Unknown, "Not checked in the last minutes"),
        };
        part(PartKind::Visitors, state, fact)
    }

    fn web_server(&self) -> Part {
        let name = self.web_server.name();
        let unit = self.look.and_then(|look| look.web_server);
        let answered = self.code().is_some_and(|code| code != 0);
        let mut part = match unit {
            Some(unit) if unit.state != UnitState::Running => stopped(PartKind::WebServer, unit, name),
            Some(_) if answered => part(
                PartKind::WebServer,
                State::Ok,
                format!("{name} runs and answers visitors"),
            ),
            Some(_) => part(PartKind::WebServer, State::Ok, format!("{name} runs")),
            None if answered => part(
                PartKind::WebServer,
                State::Ok,
                format!("{name} answered the last check"),
            ),
            None => part(PartKind::WebServer, State::Unknown, "Not known"),
        };
        if answered {
            part.line = State::Ok;
        }
        part
    }

    fn app(&self) -> Part {
        let kind = PartKind::App;
        let unit = self.look.and_then(|look| look.app);
        let mut part = match (unit, self.look.and_then(|look| look.answer)) {
            (Some(unit), _) if unit.state != UnitState::Running => stopped(kind, unit, "It"),
            (_, Some(0)) => part(kind, State::Bad, "It runs, but gives no answer"),
            (_, Some(200)) => part(kind, State::Ok, "It answers on the server"),
            (_, Some(status)) => part(
                kind,
                State::Bad,
                format!("It {}", answers(status.into(), self.health_path)),
            ),
            (_, None) => match self.code() {
                Some(502 | 504) => part(
                    kind,
                    State::Bad,
                    format!("{} gets no answer from it", self.web_server.name()),
                ),
                Some(code) if !matches!(code, 0 | 200) => part(kind, State::Bad, format!("Visitors get {code}")),
                _ => part(kind, State::Unknown, "Not known"),
            },
        };
        if self.app_answered() {
            part.line = State::Ok;
        }
        part
    }

    fn login(&self) -> Option<LoginLook> {
        self.look?.login
    }

    /// What the server said about the program that keeps this site's database, and about no other.
    fn program(&self) -> Option<Program> {
        let look = self.look.filter(|_| self.database == Database::Here)?;
        let kind = self.program?;
        if kind == DatabaseKind::Postgresql {
            return look.postgres.map(|look| Program {
                name: format!("{} {}", kind.name(), look.version),
                runs: look.runs,
                connections: look.connections,
            });
        }
        let look = look.database.as_ref().filter(|look| look.kind == kind)?;
        Some(Program {
            name: format!("{} {}", kind.name(), look.version),
            runs: look.runs,
            connections: look.connections,
        })
    }

    fn program_name(&self) -> &'static str {
        self.program.map_or("The database", DatabaseKind::name)
    }

    fn database(&self) -> Option<Part> {
        let kind = PartKind::Database;
        let login = self.login();
        let answers = matches!(
            login,
            Some(LoginLook::Ok | LoginLook::RefusedPassword | LoginLook::DoesNotExist)
        );
        let mut part = match (self.database, self.program()) {
            (Database::None, _) => return None,
            (_, Some(Program { name, runs: false, .. })) => part(kind, State::Bad, format!("{name} does not run")),
            _ if login == Some(LoginLook::TooManyConnections) => part(kind, State::Bad, "Every connection is in use"),
            (
                _,
                Some(Program {
                    name,
                    connections: Some((used, most)),
                    ..
                }),
            ) => part(
                kind,
                State::Ok,
                format!("{name} runs. {used} of {most} connections are used"),
            ),
            (_, Some(Program { name, .. })) => part(kind, State::Ok, format!("{name} runs")),
            _ if answers => part(kind, State::Ok, format!("{} answers", self.program_name())),
            _ => part(kind, State::Unknown, "Not known"),
        };
        let cut = match login {
            Some(LoginLook::Ok) => {
                part.line = State::Ok;
                None
            }
            Some(LoginLook::RefusedPassword) => Some("Login refused"),
            Some(LoginLook::DoesNotExist) => Some("Not found"),
            Some(LoginLook::NotReachable) if part.state != State::Bad => Some("No connection"),
            _ => None,
        };
        if let Some(cut) = cut {
            (part.line, part.cut) = (State::Bad, Some(cut.into()));
        }
        Some(part)
    }

    fn reason(&self, parts: &[Part]) -> Option<Reason> {
        let name = self.web_server.name();
        let [_, web_server, app, rest @ ..] = parts else {
            return None;
        };
        let because = |part, text: String| {
            Some(Reason {
                part,
                text,
                repair: None,
            })
        };
        if web_server.state == State::Bad {
            return because(PartKind::WebServer, format!("{name} does not run on its server."));
        }
        if let Some(way) = &self.way {
            return Some(Reason {
                part: PartKind::Visitors,
                text: way.reason(app.state == State::Ok),
                repair: Some(way.repair.clone()),
            });
        }
        if web_server.cut.is_some() {
            return because(
                PartKind::WebServer,
                format!("{name} and the app work on the server, but the last check from outside got no answer."),
            );
        }
        if let (Some(_), Some(code)) = (&app.cut, self.code()) {
            return because(
                PartKind::App,
                format!("The app answers on the server, but the last check got {code}."),
            );
        }
        if app.state == State::Ok {
            return None;
        }
        if !rest.is_empty()
            && let Some(text) = self.database_trouble()
        {
            return because(PartKind::Database, text);
        }
        let look = self.look?;
        let text = match (look.app, look.answer?) {
            (Some(unit), _) if unit.state != UnitState::Running => match unit.state {
                UnitState::Restarting => "The app is not up yet: its server is starting it.".into(),
                UnitState::Failed => "The app stopped by itself.".into(),
                _ => "The app does not run.".into(),
            },
            (_, 0) => "The app runs, but gives no answer.".into(),
            (_, status) => format!("The app {}.", answers(status.into(), self.health_path)),
        };
        because(PartKind::App, text)
    }

    fn database_trouble(&self) -> Option<String> {
        let name = self.program_name();
        if self.program().is_some_and(|program| !program.runs) {
            return Some(format!("{name} does not run on its server."));
        }
        let text = match self.login()? {
            LoginLook::RefusedPassword => "The database refuses the login of the app.",
            LoginLook::DoesNotExist => {
                return Some(format!("{name} does not know the database or the login of the app."));
            }
            LoginLook::NotReachable => "The database does not answer the server of the app.",
            LoginLook::TooManyConnections => "The database has no free connection for the app.",
            LoginLook::Ok | LoginLook::Unknown => return None,
        };
        Some(text.into())
    }
}

fn part(kind: PartKind, state: State, fact: impl Into<String>) -> Part {
    Part {
        kind,
        state,
        fact: fact.into(),
        since: None,
        line: State::Unknown,
        cut: None,
    }
}

fn stopped(kind: PartKind, unit: UnitLook, name: &str) -> Part {
    let fact = match unit.state {
        UnitState::Restarting => "The server is starting it".to_owned(),
        UnitState::Failed => format!("{name} stopped by itself"),
        _ => format!("{name} does not run"),
    };
    Part {
        // While it starts again and again, this is only the last time.
        since: unit
            .since
            .filter(|_| unit.state != UnitState::Restarting)
            .and_then(|since| Timestamp::from_second(since).ok()),
        ..part(kind, State::Bad, fact)
    }
}

fn answers(status: i32, path: &str) -> String {
    if status >= 500 {
        format!("answers with error {status}")
    } else {
        format!("answers {path} with {status}")
    }
}

#[cfg(test)]
mod tests;
