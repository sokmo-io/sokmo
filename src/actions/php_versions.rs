//! PHP versions of Laravel PHP sites: installing one for a new site, and changing the version, the settings
//! or the extensions of a live one. See `docs/decisions/0026-php-sites.md`.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use laravel::cache;
use laravel::db::{self, Json};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::validation::invalid;
use serde_json::json;
use sokmo_engine::agent::{PHP_AGENT, parse_version};
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::job::{
    CHANGE_PHP_AGENT, JobAnswer, JobProblem, JobState, JobStatus, JobStep, OldPhp, PHP_SETTINGS_AGENT,
};
use sokmo_engine::php::extensions::{Extension, ExtensionChoice};
use sokmo_engine::php::room::PhpRoom;
use sokmo_engine::php::settings::PhpSettings;
use sokmo_engine::php::{self, Day, PhpState, PhpStatus, PhpVersion, SiteExtensions};

use super::php_extensions::{self, Ask};
pub use super::php_leftovers::installed;
use super::{
    agent_updates, backups, database_programs, deployments, php_leftovers, php_settings, restore_tests, restores,
    site_changes, sites,
};
use crate::jobs::ChangeSitePhp;
use crate::models::{
    ActorType, AuditLog, ChosenExtensions, LineTone, PhpChangeState, PhpLeftover, PhpLine, Release, Runtime, Server,
    ServerStatus, SetupStatus, Site, SiteDomainChange, SitePhpChange, User,
};
use crate::services::commands;
use crate::services::jobs::{self, Next, Start};
use crate::services::remote::{Connection, Remote};
use crate::support::counted;
use crate::support::writes::{boxed_transaction, won};

/// Longer than the job itself may take. After so long without an answer the panel no longer waits for one.
pub(super) const GIVE_UP_MINUTES: i64 = 120;

/// How long a change waits for the last deploy of the site. The agent keeps others away for up to two
/// minutes after a command of a deploy, also when the panel knows that it is over.
const DEPLOY_MINUTES: i64 = 4;

type AgentVersion = (u64, u64, u64);

pub fn today() -> Day {
    let now = laravel::now().timestamp().in_tz("UTC");
    let now = now.map(|now| now.date()).unwrap_or_default();
    (
        now.year().unsigned_abs(),
        now.month().unsigned_abs(),
        now.day().unsigned_abs(),
    )
}

/// The versions of the create page for an app that Sokmo could not read.
pub fn choices() -> serde_json::Value {
    let choices: Vec<_> = PhpVersion::ALL
        .into_iter()
        .rev()
        .map(|version| {
            let dates = version.dates();
            json!({ "version": version, "state": version.state(today()), "all_until": dates.all_until, "until": dates.until })
        })
        .collect();
    json!({ "suggested": PhpVersion::SUGGESTED, "choices": choices })
}

/// How an agent that is too old gets newer, for the end of the sentence that says so. The nightly updates of the
/// server bring it. Its Updates page says when something stops them, and has the command.
pub(super) fn how_the_agent_comes(server: &Server) -> &'static str {
    if server.on_agent() {
        "Servers install a new agent by themselves within a day of its release. If this one did not, see Updates on \
         its server page."
    } else if server.known_status() == ServerStatus::Ready {
        "It still works over root. Switch it to the Sokmo agent on its server page first."
    } else {
        "It gets the newest agent while Sokmo sets it up."
    }
}

/// Why this server cannot run what needs `minimum` of its agent. `what` begins the sentence.
pub(super) fn agent_refusal(server: &Server, what: &str, minimum: AgentVersion) -> Option<String> {
    let name = &server.name;
    let (major, minor, patch) = minimum;
    if !server.on_agent() {
        // A server that is still being set up gets the newest agent.
        return (server.known_status() == ServerStatus::Ready).then(|| {
            format!("{what} the Sokmo agent, and {name} still works over root. Switch it on its server page first.")
        });
    }
    if let Some(newer) = server.newer_agent() {
        return Some(newer);
    }
    let has = parse_version(&format!("sokmo-agent {}", server.agent_version.as_deref()?))?;
    (has < minimum).then(|| {
        format!(
            "{what} sokmo-agent {major}.{minor}.{patch} or later, and {name} has {}.{}.{}. {}",
            has.0,
            has.1,
            has.2,
            how_the_agent_comes(server)
        )
    })
}

/// Why a Laravel PHP site cannot be created on this server now.
pub fn cannot_host(server: &Server) -> Option<String> {
    agent_refusal(server, "Laravel PHP sites need", PHP_AGENT)
}

/// What to say before one more Laravel PHP site, when the memory of the server holds no more of them.
/// `memory` comes from its newest reading, `other` is a database program beside PostgreSQL, and `redis` is what the
/// Redis of its sites need, in MiB.
pub fn full(
    server: &Server,
    sites: &[Site],
    memory: Option<i64>,
    other: Option<DatabaseKind>,
    redis: u64,
) -> Option<String> {
    const MIB: u64 = 1024 * 1024;
    let memory = u64::try_from(memory?).ok()? / MIB;
    let sites = sites
        .iter()
        .filter(|site| site.runtime == Runtime::Php && !site.removing())
        .count() as u64;
    let room = PhpRoom::beside_redis(memory, other, redis, server.runs_panel).sites;
    (sites >= room).then(|| {
        format!(
            "{} has {}, and its memory holds about {room}. One more can slow all of them down. Choose another server, or \
             give this one more memory first.",
            server.name,
            counted(sites, "Laravel PHP site"),
        )
    })
}

/// Why the version of this site cannot change now, apart from work that is running.
pub fn cannot_change(server: &Server, site: &Site) -> Option<String> {
    agent_refusal(server, "Changing the PHP version needs", CHANGE_PHP_AGENT).or_else(|| {
        site.current_release_id
            .is_none()
            .then(|| "Deploy the site first. Sokmo tries another version with the live release.".to_owned())
    })
}

/// Why the PHP settings of this site cannot change now, apart from work that is running.
pub fn cannot_choose(server: &Server, site: &Site) -> Option<String> {
    agent_refusal(server, "Changing PHP settings needs", PHP_SETTINGS_AGENT).or_else(|| {
        site.current_release_id
            .is_none()
            .then(|| "Deploy the site first. Sokmo tries new values with the live release.".to_owned())
    })
}

/// Why no PHP extension can be added now, apart from work that is running. A site needs no release for
/// it, because its first deploy can need one.
pub fn cannot_extend(server: &Server) -> Option<String> {
    agent_refusal(server, "Adding PHP extensions needs", PHP_SETTINGS_AGENT)
}

/// Why a version cannot be removed from this server now.
pub(super) fn cannot_remove(server: &Server) -> Option<String> {
    agent_refusal(server, "Removing a PHP version needs", CHANGE_PHP_AGENT)
}

/// The version the live release was built with, such as `8.5`.
pub async fn built_with(site: &Site) -> laravel::Result<Option<String>> {
    let Some(release) = site.current_release_id else {
        return Ok(None);
    };
    let built: Option<Option<String>> = Release::query()
        .filter(Release::id.eq(release))
        .value(Release::built_with)
        .await?;
    // Such as `PHP 8.5.14`.
    Ok(built.flatten().and_then(|built| {
        let mut parts = built.strip_prefix("PHP ")?.split('.');
        Some(format!("{}.{}", parts.next()?, parts.next()?))
    }))
}

fn step(text: impl Into<String>) -> PhpLine {
    PhpLine::new(LineTone::Step, text)
}

/// How much of the server's own output a log keeps. An installation prints about 50 lines.
const MOST_OUTPUT: usize = 200;

/// Adds what the job printed after its first `seen` lines, and returns how many there are now.
pub(super) fn hear(log: &mut Vec<PhpLine>, job: &JobStatus, seen: u32) -> u32 {
    let (lines, seen) = job.output.after(seen);
    log.extend(lines.into_iter().map(|line| PhpLine::new(LineTone::Output, line)));
    let output = log.iter().filter(|line| line.tone == LineTone::Output).count();
    let mut old = output.saturating_sub(MOST_OUTPUT);
    log.retain(|line| {
        let drop = old > 0 && line.tone == LineTone::Output;
        old -= usize::from(drop);
        !drop
    });
    seen
}

pub(super) async fn status(connection: &Connection) -> laravel::Result<PhpStatus> {
    let read = commands::capture_data(&*connection.runner, &php::status()).await?;
    PhpStatus::parse(&read.lines.join("\n"))
        .filter(|_| read.succeeded)
        .ok_or_else(|| laravel::Error::msg("The server did not say which PHP versions it has. Try again."))
}

/// The exact release, such as `8.5.14`, when all of the version is installed.
fn ready(status: &PhpStatus, version: PhpVersion) -> Option<String> {
    let installed = status.versions.iter().find(|one| one.version == version)?;
    installed
        .ready
        .then(|| installed.release.clone().unwrap_or_else(|| version.to_string()))
}

/// A person watches it, so it asks often.
const PAUSE: Duration = Duration::from_secs(2);
/// An installation takes about 40 seconds. Another job on the server can come first.
const INSTALL_WAIT: Duration = Duration::from_secs(15 * 60);
/// The connection can break for a moment while the server goes on.
const LOST_ANSWERS: usize = 15;

fn output_key(site: &Site) -> String {
    format!("site-setup-php:{}", site.public_id)
}

/// The output is only for the person who watches, so the setup goes on without it.
async fn show(key: &str, lines: &[PhpLine]) {
    let _ = cache::put(key, lines, 60.minutes()).await;
}

/// What the installation for this site said, while the setup runs and after it failed.
pub async fn install_output(site: &Site) -> Vec<PhpLine> {
    let shown = matches!(site.setup_status, SetupStatus::Running | SetupStatus::Failed);
    if !shown || site.php_version.is_none() {
        return Vec::new();
    }
    cache::get(&output_key(site)).await.ok().flatten().unwrap_or_default()
}

/// Installs a version for a site that is being set up, unless the server has it.
pub async fn install(connection: &Connection, server: &str, site: &Site, version: PhpVersion) -> laravel::Result<()> {
    let key = output_key(site);
    let mut lines = Vec::new();
    show(&key, &lines).await;
    if let Some(release) = ready(&status(connection).await?, version) {
        lines.push(PhpLine::new(
            LineTone::Good,
            format!("PHP {release} is on {server} already."),
        ));
        show(&key, &lines).await;
        return Ok(());
    }
    lines.push(step(format!("{server} does not have PHP {version} yet.")));
    show(&key, &lines).await;

    let failed = |reason: String| laravel::Error::msg(format!("Could not install PHP {version}. {reason}"));
    let begun = wait_for_install(connection, server, version, &key, &mut lines)
        .await
        .map_err(failed)?;
    let Some(release) = ready(&status(connection).await?, version) else {
        return Err(failed("The server still lacks a part of it. Try again.".into()));
    };
    lines.push(PhpLine::new(
        LineTone::Good,
        format!(
            "PHP {release} is ready after {} seconds.",
            begun.elapsed().as_secs().max(1)
        ),
    ));
    show(&key, &lines).await;
    Ok(())
}

async fn wait_for_install(
    connection: &Connection,
    server: &str,
    version: PhpVersion,
    key: &str,
    lines: &mut Vec<PhpLine>,
) -> Result<std::time::Instant, String> {
    let request = jobs::install_php(version);
    let begun = std::time::Instant::now();
    let mut lost = 0;
    let mut seen = 0;
    let mut sent = false;
    // Since when the server may still write it down: its answer to the start was unknown.
    let mut arrives = None;
    loop {
        let answer = if sent {
            jobs::status(connection, &request.id).await
        } else {
            // The same ID never starts a second job, so a lost answer is safe to ask for again.
            jobs::start(connection, &request).await
        };
        match answer {
            Ok(JobAnswer::Job(job)) => {
                if !sent {
                    lines.push(step(format!(
                        "Installing PHP {version} and the extensions Laravel needs, about 40 MB"
                    )));
                    show(key, lines).await;
                }
                (sent, lost, arrives) = (true, 0, None);
                let before = seen;
                seen = hear(lines, &job, seen);
                if seen != before {
                    show(key, lines).await;
                }
                if job.state == JobState::Succeeded {
                    break;
                }
                if job.state != JobState::Running && (job.finished_at.is_some() || job.state != JobState::Unknown) {
                    let reason = match job.state {
                        JobState::Stopped => "It was stopped on the server.".to_owned(),
                        _ => explain(&job),
                    };
                    return Err(reason);
                }
            }
            Ok(JobAnswer::Busy { .. }) => {
                lost = 0;
                let text = format!("{server} is busy with another job. PHP comes after it.");
                if lines.last().is_none_or(|last| last.text != text) {
                    lines.push(step(text));
                    show(key, lines).await;
                }
            }
            Ok(JobAnswer::Unknown)
                if arrives.is_some_and(|since: Timestamp| {
                    since > laravel::now().minus(jobs::ARRIVAL_MINUTES.minutes()).timestamp()
                }) =>
            {
                lost = 0;
            }
            Ok(JobAnswer::Unknown) if sent && arrives.is_none() => {
                return Err("The server no longer knows the job. Try again.".into());
            }
            Ok(JobAnswer::Unknown) => return Err("The server did not accept the job. Try again.".into()),
            Err(error) if jobs::newer(&error) => {
                arrives = (!sent).then(|| laravel::now().timestamp());
                (sent, lost) = (true, 0);
                let text = jobs::newer_note(server);
                if lines.last().is_none_or(|last| last.text != text) {
                    lines.push(step(text));
                    show(key, lines).await;
                }
            }
            Err(error) => {
                lost += 1;
                if !sent && !jobs::lost_answer(&error) {
                    return Err(error.to_string());
                }
                if lost >= LOST_ANSWERS {
                    tracing::warn!(server, %error, "no answer about the PHP installation");
                    return Err(format!(
                        "{server} did not answer. PHP may still be installing there. Check the server, then try the setup again."
                    ));
                }
            }
        }
        if begun.elapsed() > INSTALL_WAIT {
            let newer = jobs::newer_note(server);
            return Err(if lines.last().is_some_and(|last| last.text == newer) {
                format!("{newer} Then try the setup again.")
            } else {
                format!("{server} was not done after 15 minutes. Try the setup again later.")
            });
        }
        tokio::time::sleep(PAUSE).await;
    }
    Ok(begun)
}

pub(super) fn explain(job: &JobStatus) -> String {
    let Some(problem) = job.problem else {
        return "It failed on the server.".to_owned();
    };
    let mut text = problem.message().to_owned();
    if !job.missing.is_empty() {
        text = format!("{text} Missing: {}.", job.missing.join(", "));
    }
    if problem == JobProblem::TrialFailed
        && let Some(answer) = job.health
    {
        text = format!("{text} It answered {answer}.");
    }
    text
}

/// The messages of the agent speak of a version.
fn explain_change(job: &JobStatus, change: &SitePhpChange) -> String {
    let answered = job
        .health
        .map(|answer| format!(" It answered {answer}."))
        .unwrap_or_default();
    if let Some((added, removed)) = change.extensions() {
        if !change.again().is_empty() {
            return explain_retry(job, change, &answered);
        }
        return explain_extensions(job, change, &answered, php_extensions::called(added.and(removed)));
    }
    match job.problem.filter(|_| change.to_settings.is_some()) {
        Some(JobProblem::PhpUndone) if change.only_jobs() => {
            "The workers did not start with the new limit, so they have the old one again.".into()
        }
        Some(JobProblem::PhpNotRestored) if change.only_jobs() => {
            "The workers did not start with the new limit, and going back did not work either. Look at their log."
                .into()
        }
        Some(JobProblem::SiteUnhealthy) => {
            "The site does not answer on its health page now. Repair it first, then change its PHP values.".into()
        }
        Some(JobProblem::TrialFailed) => format!(
            "In a trial with the new values, the health page did not answer 200. The live site was not \
             touched.{answered}"
        ),
        Some(JobProblem::PhpUndone) => {
            "The site did not work with the new values, so it has the old ones again.".into()
        }
        Some(JobProblem::PhpNotRestored) => {
            "The site did not work with the new values, and going back did not work either. Check the site now.".into()
        }
        _ => explain(job),
    }
}

/// `changed` names the ones that came or went.
fn explain_extensions(job: &JobStatus, change: &SitePhpChange, answered: &str, changed: String) -> String {
    // The agent names some of them as in the list, and Composer has another word for a few.
    let named = |name: &String| Extension::by_id(name).map_or_else(|| name.clone(), |one| one.called().to_owned());
    let names: Vec<_> = job.missing.iter().map(named).collect();
    let failing = match names.is_empty() {
        true => changed.clone(),
        false => php_extensions::listed(names.iter().map(String::as_str)),
    };
    let version = &change.to_version;
    match job.problem {
        Some(JobProblem::ExtensionsUnavailable) => {
            format!("The server cannot install {failing} for PHP {version}. Nothing was changed.")
        }
        Some(JobProblem::ExtensionsNotLoaded) => {
            format!("In a trial, PHP started without {failing}. The live site was not touched.")
        }
        Some(JobProblem::MissingExtensions) => {
            format!("The live release needs {failing}, so nothing was changed.")
        }
        Some(JobProblem::SiteUnhealthy) => {
            "The site does not answer on its health page now. Repair it first, then change its PHP extensions.".into()
        }
        Some(JobProblem::TrialFailed) => format!(
            "In a trial with the change of {changed}, the health page did not answer 200. The live site was not \
             touched.{answered}"
        ),
        Some(JobProblem::PhpUndone) => {
            format!("The site did not work after the change of {changed}, so it has its old extensions again.")
        }
        Some(JobProblem::PhpNotRestored) => format!(
            "The site did not work after the change of {changed}, and going back did not work either. Check the site \
             now."
        ),
        _ => explain(job),
    }
}

/// After each of these the site is as it was: PHP runs without them.
fn explain_retry(job: &JobStatus, change: &SitePhpChange, answered: &str) -> String {
    let all = php_extensions::called(change.again());
    let version = &change.to_version;
    match job.problem {
        Some(JobProblem::ExtensionsUnavailable) => format!(
            "The server cannot install {all} for PHP {version}: the package source has no package that fits. The \
             site is as it was."
        ),
        Some(JobProblem::ExtensionsNotLoaded) => format!(
            "PHP {version} does not load the newest {all} either, so the package does not work on this server. \
             Remove it, or try again after its next update. The site is as it was."
        ),
        Some(JobProblem::TrialFailed) => format!(
            "PHP loads {all} again, but in a trial with it the health page got worse, so the live site was not \
             touched.{answered}"
        ),
        Some(JobProblem::PhpUndone) => {
            format!("The site got worse with {all}, so it runs without it again, as before.{answered}")
        }
        Some(JobProblem::PhpNotRestored) => {
            format!("The site got worse with {all}, and going back did not work either. Check the site now.")
        }
        _ => explain(job),
    }
}

/// Whether a version is being removed from the server, which runs one job at a time.
pub async fn removing(server_id: u64) -> laravel::Result<bool> {
    SitePhpChange::on_server(server_id)
        .filter(SitePhpChange::removal_in_progress())
        .exists()
        .await
}

/// Why nothing can start on the server now.
pub(super) fn away(server: &Server) -> Option<String> {
    if server.known_status() != ServerStatus::Ready || server.switch_holds_work() {
        return Some(format!("Wait until {} is ready.", server.name));
    }
    server.unreachable_refusal()
}

/// What has to end first, on the site or on its server.
pub(super) async fn at_work(server: &Server, site: &Site) -> laravel::Result<Option<String>> {
    if let Some(reason) = super::site_move::reason(site).await? {
        return Ok(Some(reason));
    }
    if site_at_work(site).await? {
        return Ok(Some(
            "A deploy or another change of this site is running. Try again when it is done.".into(),
        ));
    }
    server_at_work(server).await
}

pub(super) async fn site_at_work(site: &Site) -> laravel::Result<bool> {
    let moves = SiteDomainChange::latest(site.id)
        .await?
        .is_some_and(|change| change.unfinished());
    Ok(moves || sites::busy(std::slice::from_ref(site)).await?)
}

pub(super) async fn server_at_work(server: &Server) -> laravel::Result<Option<String>> {
    let what = if backups::busy(server.id).await? || restores::busy_for_a_person(server.id, None).await? {
        "is busy with a backup"
    } else if removing(server.id).await? {
        "is removing a PHP version"
    } else if database_programs::installing(server.id).await? {
        "is installing a database"
    } else {
        return Ok(None);
    };
    Ok(Some(format!("{} {what}. Try again when it is done.", server.name)))
}

#[derive(Clone, Copy)]
enum Want<'a> {
    Version(&'a str),
    Settings(PhpSettings),
    Extensions(&'a Ask),
}

/// Queues a change. The site keeps its version until the server says that the new one works.
pub async fn change(user: &User, site: &Site, wanted: &str) -> laravel::Result<SitePhpChange> {
    ask_for(user, site, Want::Version(wanted)).await
}

/// Queues other settings. The site keeps the ones it has until the server says that these work.
pub async fn choose(user: &User, site: &Site, settings: PhpSettings) -> laravel::Result<SitePhpChange> {
    ask_for(user, site, Want::Settings(settings)).await
}

/// Queues other extensions. The site keeps the ones it has until the server says that these load.
pub async fn extend(user: &User, site: &Site, ask: &Ask) -> laravel::Result<SitePhpChange> {
    ask_for(user, site, Want::Extensions(ask)).await
}

async fn ask_for(user: &User, site: &Site, want: Want<'_>) -> laravel::Result<SitePhpChange> {
    let change = boxed_transaction(async || {
        let server = Server::query()
            .filter(Server::id.eq(site.server_id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        let site = site.lock_for_work(server.team_id).await?;
        if site.server_id != server.id {
            invalid!(server => "The site moved to another server. Reload the page and try again.");
        }
        let (from, to) = match possible(&server, &site, want).await? {
            Ok(versions) => versions,
            Err(reason) => match want {
                Want::Version(_) => invalid!(version => reason),
                Want::Settings(_) => invalid!(settings => reason),
                Want::Extensions(_) => invalid!(extensions => reason),
            },
        };
        let mut extensions = None;
        let (settings, words, action, meta) = match want {
            Want::Version(_) => {
                let meta = json!({ "from": from, "to": to });
                (None, format!("asked for PHP {to}"), "site.php", meta)
            }
            Want::Extensions(ask) => {
                let choice = match ask.choice(&server, &site).await? {
                    Ok(choice) => choice,
                    Err(reason) => invalid!(extensions => reason),
                };
                let has = site.chosen_extensions();
                extensions = Some((has, choice));
                let (added, removed) = (choice.on.without(has.on), has.on.without(choice.on));
                let words = if !choice.again.is_empty() {
                    vec![format!("to try {} again", php_extensions::called(choice.again))]
                } else if added.is_empty() && removed.is_empty() {
                    let temporary = choice.on.without(choice.on.lasting());
                    vec![format!(
                        "to keep {} from now",
                        php_extensions::told(temporary, choice.minutes)
                    )]
                } else {
                    [("add", added), ("remove", removed)]
                        .into_iter()
                        .filter(|(_, some)| !some.is_empty())
                        .map(|(verb, some)| format!("to {verb} {}", php_extensions::told(some, choice.minutes)))
                        .collect()
                };
                let meta = extension_meta(has, choice);
                (
                    None,
                    format!("asked {}", words.join(" and ")),
                    "site.php_extensions",
                    meta,
                )
            }
            Want::Settings(settings) => {
                let changed = php_settings::changed(site.chosen_php(), settings);
                let words = format!("asked for other PHP settings: {}", changed.join(", "));
                (
                    Some(settings),
                    words,
                    "site.php_settings",
                    json!({ "changed": changed }),
                )
            }
        };
        let change = create!(SitePhpChange {
            site_id: site.id,
            server_id: site.server_id,
            actor: &user.name,
            from_version: from.as_str(),
            to_version: to.as_str(),
            from_settings: settings.map(|_| Json(site.chosen_php())),
            to_settings: settings.map(Json),
            from_extensions: extensions.map(|(has, _)| Json(has)),
            to_extensions: extensions.map(|(_, choice)| Json(choice)),
            log: Json(vec![step(format!("{} {words}", user.name))]),
        })
        .await?;
        AuditLog::for_team(user, site.team_id, action, &site.domain, "started", Some(meta)).await?;
        Ok(change)
    })
    .await?;
    dispatch(change.id).await;
    Ok(change)
}

/// The old and the new ones, for the Diary. When these are the same, what else happened to them.
fn extension_meta(has: ChosenExtensions, choice: ExtensionChoice) -> serde_json::Value {
    if !choice.again.is_empty() {
        return json!({ "again": php_extensions::called(choice.again) });
    }
    if has.on == choice.on {
        let temporary = choice.on.without(choice.on.lasting());
        return json!({ "longer": php_extensions::told(temporary, choice.minutes) });
    }
    json!({
        "from": php_extensions::told(has.on, None),
        "to": php_extensions::told(choice.on, choice.minutes),
    })
}

/// The version before and after the change, or why it cannot begin.
async fn possible(
    server: &Server,
    site: &Site,
    want: Want<'_>,
) -> laravel::Result<Result<(PhpVersion, PhpVersion), String>> {
    let Some(from) = site.php().filter(|_| site.runtime == Runtime::Php) else {
        return Ok(Err(match want {
            Want::Version(_) => "Only a Laravel PHP site has a PHP version.".into(),
            Want::Settings(_) => "Only a Laravel PHP site has PHP settings.".into(),
            Want::Extensions(_) => "Only a Laravel PHP site has PHP extensions.".into(),
        }));
    };
    let (to, refusal) = match want {
        Want::Version(wanted) => {
            let Ok(to) = wanted.parse::<PhpVersion>() else {
                return Ok(Err("Choose PHP 8.3, 8.4, 8.5 or 8.6.".into()));
            };
            if to == from {
                return Ok(Err(format!("{} runs PHP {from} already.", site.name)));
            }
            if to.state(today()) == PhpState::Ended {
                return Ok(Err(format!(
                    "PHP {to} gets no security fixes any more. Choose a newer one."
                )));
            }
            let lacking = match site.chosen_extensions().on {
                none if none.is_empty() => Vec::new(),
                on => php_extensions::report(server.id).await?.lacking(on, to),
            };
            let refusal = cannot_change(server, site).or_else(|| php_extensions::lacks(server, &lacking, to));
            (to, refusal)
        }
        Want::Extensions(_) => (from, cannot_extend(server)),
        Want::Settings(settings) => {
            if settings == site.chosen_php() {
                return Ok(Err(format!("{} has these values already.", site.name)));
            }
            if let Some(reason) = php_settings::refused(site.chosen_php(), settings, from) {
                return Ok(Err(reason));
            }
            (from, cannot_choose(server, site))
        }
    };
    if let Some(reason) = refusal.or_else(|| away(server)) {
        return Ok(Err(reason));
    }
    if let Some(reason) = site.finish_removal() {
        return Ok(Err(reason.into()));
    }
    if site.setup_status != SetupStatus::Ok {
        return Ok(Err("Finish the setup of this site first.".into()));
    }
    if SitePhpChange::waiting_on(server.id).await? {
        return Ok(Err(format!(
            "{} is busy with a PHP change. Try again later.",
            server.name
        )));
    }
    Ok(match at_work(server, site).await? {
        Some(reason) => Err(reason),
        None => Ok((from, to)),
    })
}

/// The minute's check sends it too, so a queue that is down only delays it.
pub(super) async fn dispatch(change_id: u64) {
    if let Err(error) = (ChangeSitePhp { change_id }).dispatch().await {
        tracing::warn!(change_id, %error, "could not queue the change of the PHP version");
    }
}

/// Every minute: goes on with the changes that a worker left.
pub async fn move_along() -> laravel::Result<()> {
    let open = SitePhpChange::for_worker().pluck(SitePhpChange::id).await?;
    for change_id in open {
        (ChangeSitePhp { change_id }).dispatch().await?;
    }
    Ok(())
}

/// Sends the change to the server, or asks how it is going.
pub async fn advance(remote: &dyn Remote, id: u64) -> laravel::Result<Next> {
    let Some(change) = SitePhpChange::for_worker().find(id).await? else {
        return Ok(Next::Over);
    };
    if change.removing() {
        return Box::pin(php_leftovers::advance(remote, change)).await;
    }
    let Some(site) = Site::for_job(change.site_id).await? else {
        return Ok(Next::Over);
    };
    if change.changed_on(site.server_id) != site.server_id {
        let reason = "The site moved to another server. Check its PHP settings and try again.";
        Box::pin(settle(id, End::failed(reason.into()))).await?;
        return Ok(Next::Over);
    }
    let server = Server::find_or_fail(site.server_id).await?;
    if change.job_id.is_some() {
        return Box::pin(follow(remote, change, &site, &server)).await;
    }
    if SitePhpChange::waiting_on(server.id).await? {
        return Ok(Next::Later);
    }
    match Box::pin(send(remote, &change, &site, server)).await {
        Ok(next) => Ok(next),
        Err(reason) => {
            Box::pin(settle(id, End::failed(reason))).await?;
            Ok(Next::Over)
        }
    }
}

/// An error is the reason a person reads. Nothing was changed then.
async fn send(remote: &dyn Remote, change: &SitePhpChange, site: &Site, mut server: Server) -> Result<Next, String> {
    let id = change.id;
    let unexpected = |error: laravel::Error| {
        tracing::error!(change_id = id, %error, "could not start a change of the PHP version");
        "The panel could not start the change. Try again.".to_owned()
    };
    let version: PhpVersion = change
        .to_version
        .parse()
        .map_err(|_| "This Sokmo does not know the PHP version.".to_owned())?;
    let connection = remote.connect(&server).await.map_err(|error| {
        tracing::warn!(change_id = id, %error, "could not connect for a change of the PHP version");
        format!("Could not connect to {}. Check the server and try again.", server.name)
    })?;
    let settings = change.to_settings.as_ref().map(|settings| settings.0);
    let extensions = change.to_extensions.as_ref().map(|choice| choice.0);
    // The change of a version that brings extensions along names none of them.
    let needs = match change.moves_version() {
        true => CHANGE_PHP_AGENT,
        false => PHP_SETTINGS_AGENT,
    };
    let has = Box::pin(agent_updates::keep_current_now(&connection, &mut server, needs))
        .await
        .map_err(unexpected)?;
    if has.is_none_or(|has| has < needs) {
        let reason = match (settings, extensions) {
            (Some(_), _) => cannot_choose(&server, site),
            (_, Some(_)) => cannot_extend(&server),
            _ => cannot_change(&server, site),
        };
        return Err(reason.unwrap_or_else(|| format!("{} did not say which agent it has. Try again.", server.name)));
    }
    Box::pin(restore_tests::make_way_for(remote, site)).await;
    let status = status(&connection).await;
    if let Ok(status) = &status
        && has >= Some(PHP_SETTINGS_AGENT)
    {
        php_extensions::remember(server.id, status).await.map_err(unexpected)?;
        let on = extensions.map_or(site.chosen_extensions().on, |choice| choice.on);
        let report = php_extensions::report(server.id).await.map_err(unexpected)?;
        if let Some(reason) = php_extensions::lacks(&server, &report.lacking(on, version), version) {
            return Err(format!("{reason} Nothing was changed."));
        }
    }
    // Only for the offer to remove it after a failed try, so the change goes on without an answer.
    let brought = match status {
        Ok(_) if !change.moves_version() => Some(false),
        Ok(status) => {
            let has = status.versions.iter().any(|one| one.version == version);
            Some(!has || php_leftovers::left(server.id, version).await.map_err(unexpected)?)
        }
        Err(_) => None,
    };
    // Saved before it is sent: after a lost connection, the ID is how the panel finds the job.
    let job: Uuid = laravel::str::uuid7();
    let waiting = SitePhpChange::known().filter(
        SitePhpChange::id.eq(id) & SitePhpChange::state.eq(PhpChangeState::Queued) & SitePhpChange::job_id.is_null(),
    );
    let saved = update!(waiting {
        state: PhpChangeState::Running,
        job_id: Some(job),
        sent_at: Some(laravel::now().timestamp()),
        brought,
    })
    .await
    .map_err(unexpected)?;
    if !won(
        saved,
        SitePhpChange::known().filter(SitePhpChange::id.eq(id) & SitePhpChange::job_id.eq(job)),
    )
    .await
    .map_err(unexpected)?
    {
        return Ok(Next::Ask);
    }
    match jobs::start_and_check(
        &connection,
        &jobs::change_php(&job.to_string(), site, version, settings, extensions),
    )
    .await
    {
        Start::Known | Start::Arriving => Ok(Next::Ask),
        Start::Busy => Err(format!(
            "{} is busy with another job. Nothing was changed. Try again when it is done.",
            server.name
        )),
        Start::Unknown => Err(format!("{} did not accept the job. Nothing was changed.", server.name)),
        Start::Silent => Ok(Next::Silent),
        Start::Refused(error) if matches!(error.downcast_ref(), Some(JobProblem::SiteBusy)) => {
            wait_for_deploy(change, &server).await.map(|()| Next::Ask)
        }
        Start::Refused(error) => refused(&connection, change, site, error.to_string())
            .await
            .map(|()| Next::Ask),
    }
}

/// The server also refuses what the site has already, such as after a try whose end the panel never heard of.
async fn refused(connection: &Connection, change: &SitePhpChange, site: &Site, reason: String) -> Result<(), String> {
    let has = status(connection).await;
    if !has.is_ok_and(|has| reached(change, site, &has)) {
        return Err(reason);
    }
    let end = End::Done {
        old: None,
        answers: None,
    };
    Box::pin(settle(change.id, end)).await.map_err(|error| {
        tracing::error!(change_id = change.id, %error, "could not save a change that the site has already");
        reason
    })
}

/// Puts the change back in the queue, so that the next look sends it again.
async fn wait_for_deploy(change: &SitePhpChange, server: &Server) -> Result<(), String> {
    let words = format!("Waiting for {} to finish the last deploy of this site", server.name);
    let mut log = change.log.0.clone();
    let since = log.iter().find(|line| line.text == words).map(|line| line.at);
    let long_ago = laravel::now().minus(DEPLOY_MINUTES.minutes()).timestamp();
    if since.is_some_and(|since| since < long_ago) {
        return Err(format!(
            "A deploy or another command of this site still runs on {}. Nothing was changed. Try again when it is done.",
            server.name
        ));
    }
    if since.is_none() {
        log.push(step(words));
    }
    let sent = SitePhpChange::known()
        .filter(SitePhpChange::id.eq(change.id) & SitePhpChange::state.eq(PhpChangeState::Running));
    update!(sent {
        state: PhpChangeState::Queued,
        job_id: None::<Uuid>,
        sent_at: None::<Timestamp>,
        log: Json(log),
    })
    .await
    .map_err(|error| {
        tracing::error!(change_id = change.id, %error, "could not put a change of the PHP version back");
        "The panel could not start the change. Try again.".to_owned()
    })?;
    Ok(())
}

async fn follow(remote: &dyn Remote, change: SitePhpChange, site: &Site, server: &Server) -> laravel::Result<Next> {
    let id = change.id;
    let Some(job) = change.job_id else {
        return Ok(Next::Over);
    };
    let sent = change.sent_at.unwrap_or(change.updated_at);
    let silent = silent_since(server, change.error.as_deref(), change.updated_at);
    let (connection, news) = Box::pin(ask(remote, server, job, sent, silent)).await;
    let status = match news {
        News::Job(status) => status,
        News::NotYet => return Ok(Next::Ask),
        News::NeverStarted(reason) => {
            Box::pin(ended(connection.as_ref(), &change, site, reason)).await?;
            return Ok(Next::Over);
        }
        News::Lost => {
            let reason = format!(
                "Sokmo could not reach {} for two hours, so it does not know how this ended. It looks again when the \
                 server answers.",
                server.name
            );
            Box::pin(settle(id, End::failed(reason))).await?;
            return Ok(Next::Over);
        }
        News::Silent(note) | News::Newer(note) => {
            if change.error.as_ref() != Some(&note) {
                update!(running(&change) { error: Some(note) }).await?;
            }
            return Ok(Next::Silent);
        }
    };
    let mut log = change.log.0.clone();
    let words = words(status.step, &change)
        .filter(|words| status.finished_at.is_none() && !log.iter().any(|line| line.text == *words))
        .map(step);
    // apt speaks only in the first step, and its last words can come together with the next one.
    let first = status.step == JobStep::Installing;
    log.extend(words.clone().filter(|_| first));
    let seen = hear(&mut log, &status, output_seen(&change));
    log.extend(words.filter(|_| !first));
    if log != change.log.0 || change.error.is_some() {
        update!(running(&change) {
            log: Json(log),
            output_seen: i32::try_from(seen).ok(),
            error: None::<String>,
        })
        .await?;
    }
    match status.state {
        JobState::Running => {}
        JobState::Unknown if status.finished_at.is_none() => {}
        JobState::Succeeded => {
            if !change.again().is_empty() {
                loaded(connection.as_ref(), server.id).await;
            }
            let end = End::Done {
                old: status.old_php,
                answers: status.health,
            };
            Box::pin(settle(id, end)).await?;
            return Ok(Next::Over);
        }
        JobState::Stopped => {
            Box::pin(ended(
                connection.as_ref(),
                &change,
                site,
                "It was stopped on the server.".into(),
            ))
            .await?;
            return Ok(Next::Over);
        }
        JobState::Failed | JobState::Unknown => {
            let reason = if status.problem == Some(JobProblem::Interrupted) {
                let keeps = match (&change.to_settings, &change.to_extensions) {
                    (Some(_), _) => "its values".to_owned(),
                    (_, Some(_)) => "its extensions".to_owned(),
                    _ => format!("PHP {}", change.from_version),
                };
                format!("The change was cut off, for example by a server restart. The site keeps {keeps}. Try again.")
            } else {
                explain_change(&status, &change)
            };
            Box::pin(ended(connection.as_ref(), &change, site, reason)).await?;
            return Ok(Next::Over);
        }
    }
    Ok(Next::Ask)
}

/// Otherwise the page shows for some minutes that PHP does not load what it loads now.
async fn loaded(connection: Option<&Connection>, server_id: u64) {
    let Some(connection) = connection else { return };
    let known = match status(connection).await {
        Ok(status) => php_extensions::remember(server_id, &status).await,
        Err(error) => Err(error),
    };
    if let Err(error) = known {
        tracing::warn!(server_id, %error, "could not read which PHP extensions there are after a retry");
    }
}

/// The panel stops counting where the column ends, long after the last line that anyone reads.
pub(super) fn output_seen(change: &SitePhpChange) -> u32 {
    change.output_seen.and_then(|seen| seen.try_into().ok()).unwrap_or(0)
}

/// What a server says about a job that it was sent.
pub(super) enum News {
    Job(Box<JobStatus>),
    /// It was sent a moment ago, and can still arrive.
    NotYet,
    NeverStarted(String),
    /// The server cannot be reached now.
    Silent(String),
    /// The server answers in a way that only a newer panel knows. That says nothing about the job, so the panel goes
    /// on asking, however long it takes.
    Newer(String),
    /// It could not be reached for so long that the panel stops asking.
    Lost,
}

/// `silent` is when the server began to be silent, if it did not answer the last question either. The time
/// that the panel itself was off says nothing about the server.
pub(super) async fn ask(
    remote: &dyn Remote,
    server: &Server,
    job: Uuid,
    sent: Timestamp,
    silent: Option<Timestamp>,
) -> (Option<Connection>, News) {
    ask_with(remote, server, job, sent, silent, false).await
}

/// The same about a build or a change of Composer.
pub(super) async fn ask_build(
    remote: &dyn Remote,
    server: &Server,
    job: Uuid,
    sent: Timestamp,
    silent: Option<Timestamp>,
) -> (Option<Connection>, News) {
    ask_with(remote, server, job, sent, silent, true).await
}

async fn ask_with(
    remote: &dyn Remote,
    server: &Server,
    job: Uuid,
    sent: Timestamp,
    silent: Option<Timestamp>,
    build: bool,
) -> (Option<Connection>, News) {
    let ago = |minutes: i64| laravel::now().minus(minutes.minutes()).timestamp();
    let (connection, answer) = match remote.connect_for_poll(server).await {
        Ok(connection) => {
            let id = job.to_string();
            let answer = if build {
                jobs::build_status(&connection, &id).await
            } else {
                jobs::status(&connection, &id).await
            };
            (Some(connection), answer)
        }
        Err(error) => (None, Err(error)),
    };
    let name = &server.name;
    let news = match answer {
        Ok(JobAnswer::Job(status)) => News::Job(Box::new(status)),
        Ok(_) if sent > ago(jobs::ARRIVAL_MINUTES) => News::NotYet,
        Ok(_) => News::NeverStarted(format!("{name} does not know this job. It never started there.")),
        Err(error) => {
            tracing::warn!(%job, %error, "could not read a job");
            if jobs::newer(&error) {
                News::Newer(jobs::newer_note(name))
            } else if silent.is_some_and(|since| since <= ago(GIVE_UP_MINUTES)) {
                News::Lost
            } else {
                News::Silent(silent_note(name))
            }
        }
    };
    (connection, news)
}

pub(super) fn silent_note(server: &str) -> String {
    format!("Sokmo cannot reach {server} right now. The work goes on there, and Sokmo keeps asking.")
}

/// Since when a server is silent, by the note on the work, which was the last thing that changed then. Another note
/// says that the server answered.
pub(super) fn silent_since(server: &Server, note: Option<&str>, changed: Timestamp) -> Option<Timestamp> {
    (note == Some(silent_note(&server.name).as_str())).then_some(changed)
}

fn running(change: &SitePhpChange) -> db::Builder<SitePhpChange> {
    SitePhpChange::known().filter(SitePhpChange::id.eq(change.id) & SitePhpChange::state.eq(PhpChangeState::Running))
}

/// What a step looks like in the output.
fn words(step: JobStep, change: &SitePhpChange) -> Option<String> {
    if change.only_jobs() {
        let words = match step {
            JobStep::Changing => "Giving the limit to the workers and the scheduler",
            JobStep::RestartingWorkers => "Restarting the workers. They finish their jobs first",
            JobStep::Restoring => "Going back to the limit of before",
            _ => return None,
        };
        return Some(words.to_owned());
    }
    if change.to_settings.is_some() {
        let words = match step {
            JobStep::Checking => "Checking that the site answers",
            JobStep::Trying => "Trying the new values beside the running site",
            JobStep::Changing => "The trial worked. Giving the values to the site",
            JobStep::RestartingWorkers => "The site answers. Restarting the workers",
            JobStep::Restoring => "Going back to the values of before",
            _ => return None,
        };
        return Some(words.to_owned());
    }
    let (from, to) = (&change.from_version, &change.to_version);
    if !change.longer().is_empty() {
        return None;
    }
    if !change.again().is_empty() {
        let all = php_extensions::called(change.again());
        return Some(match step {
            JobStep::Installing => format!("Installing the newest {all} for PHP {to}"),
            JobStep::Checking => "Looking at how the site answers now".to_owned(),
            JobStep::Trying => format!("Trying PHP with {all} beside the running site"),
            JobStep::Changing => "The trial worked. Giving it to the site".to_owned(),
            JobStep::RestartingWorkers => "The site answers. Restarting the workers".to_owned(),
            JobStep::Restoring => format!("Going back to PHP without {all}"),
            _ => return None,
        });
    }
    if let Some((added, removed)) = change.extensions() {
        // Removing one installs nothing.
        let all = php_extensions::called(added);
        let with = match (added.is_empty(), removed.is_empty()) {
            (false, true) => format!("with {all}"),
            (true, _) => format!("without {}", php_extensions::called(removed)),
            (false, false) => format!("with {all}, without {}", php_extensions::called(removed)),
        };
        return Some(match step {
            JobStep::Installing if !added.is_empty() => {
                format!("Installing {all} for PHP {to}, unless the server has it")
            }
            JobStep::Checking => format!("Checking the live release {with}"),
            JobStep::Trying => format!("Trying PHP {with} beside the running site"),
            JobStep::Changing => "The trial worked. Giving the change to the site".to_owned(),
            JobStep::RestartingWorkers => "The site answers. Restarting the workers".to_owned(),
            JobStep::Restoring => "Going back to the extensions of before".to_owned(),
            _ => return None,
        });
    }
    Some(match step {
        JobStep::Installing => format!("Installing PHP {to}, unless the server has it"),
        JobStep::Checking => format!("Checking the live release with PHP {to}"),
        JobStep::Trying => format!("Trying PHP {to} beside the running site"),
        JobStep::Changing => format!("The trial worked. Moving the site to PHP {to}"),
        JobStep::RestartingWorkers => format!("The site answers on PHP {to}. Restarting the workers"),
        JobStep::Restoring => format!("Going back to PHP {from}"),
        _ => return None,
    })
}

/// A job that was cut off can still have moved the site: the server's own record decides.
async fn ended(
    connection: Option<&Connection>,
    change: &SitePhpChange,
    site: &Site,
    reason: String,
) -> laravel::Result<()> {
    let status = match connection {
        Some(connection) => status(connection).await.ok(),
        None => None,
    };
    if let Some(status) = status.as_ref().filter(|_| !change.again().is_empty()) {
        php_extensions::remember(site.server_id, status).await?;
    }
    let version: Option<PhpVersion> = change.to_version.parse().ok();
    let installed = status
        .as_ref()
        .and_then(|status| status.versions.iter().find(|one| Some(one.version) == version));
    let end = if status.as_ref().is_some_and(|status| reached(change, site, status)) {
        End::Done {
            old: None,
            answers: None,
        }
    } else {
        let unused = installed.is_some_and(|php| php.sites.is_empty() && !php.in_use);
        End::Failed {
            reason,
            leftover: status
                .as_ref()
                .map(|status| unused && status.terminal != version && change.brought == Some(true)),
        }
    };
    settle(change.id, end).await
}

/// Whether the site has what the change asked for.
fn reached(change: &SitePhpChange, site: &Site, status: &PhpStatus) -> bool {
    match (&change.to_settings, &change.to_extensions) {
        (Some(wanted), _) => settings_of(status, site.id) == Some(wanted.0),
        (_, Some(wanted)) => {
            let Some(has) = extensions_of(status, site.id) else {
                return false;
            };
            let until = |chosen: &ChosenExtensions| chosen.until.map(|until| until.as_second().unsigned_abs());
            has.map(|one| one.on).unwrap_or_default() == wanted.on
                && has.is_none_or(|one| !wanted.again.iter().any(|again| one.failing.iter().any(|id| id == again.id)))
                // A new time alone leaves the same extensions.
                && (change.longer().is_empty()
                    || has.and_then(|one| one.until) > change.from_extensions.as_ref().and_then(|from| until(from)))
        }
        _ => {
            let mut versions = status.versions.iter();
            versions.any(|php| php.version.as_str() == change.to_version && php.sites.contains(&site.id))
        }
    }
}

/// The version that the server names for a site. `None` when it does not have the site, and when it does not say
/// it for certain: in the middle of a change, a site can be under two versions.
fn version_of(status: &PhpStatus, site: u64) -> Option<PhpVersion> {
    let mut on = status.versions.iter().filter(|php| php.sites.contains(&site));
    on.next().filter(|_| on.next().is_none()).map(|php| php.version)
}

/// The values that the server names for a site. `None` when it does not say them for certain.
fn settings_of(status: &PhpStatus, site: u64) -> Option<PhpSettings> {
    match status.settings.iter().find(|one| one.site == site) {
        Some(one) => Some(one.settings),
        // Without an entry it has the defaults, unless this Sokmo could not read it.
        None if status.settings.hides(site) => None,
        None => version_of(status, site).map(|_| PhpSettings::default()),
    }
}

/// The extensions that the server names for a site, with `Some(None)` for a site without any. `None` when it
/// does not say them for certain.
pub(super) fn extensions_of(status: &PhpStatus, site: u64) -> Option<Option<&SiteExtensions>> {
    match status.site_extensions.iter().find(|one| one.site == site) {
        Some(one) => Some(Some(one)),
        None if status.site_extensions.hides(site) => None,
        None => version_of(status, site).map(|_| None),
    }
}

/// What the server says about the jobs of changes that the panel gave up.
#[derive(Default)]
pub(super) struct AskedJobs {
    /// When those ended that worked, by the ID of the change.
    finished: HashMap<u64, Timestamp>,
    /// The changes whose jobs still run, or got no answer.
    open: HashSet<u64>,
}

/// The changes of these sites that failed after a time.
pub(super) async fn given_up(sites: Vec<u64>, after: Timestamp) -> laravel::Result<Vec<SitePhpChange>> {
    let failed = SitePhpChange::state.eq(PhpChangeState::Failed) & SitePhpChange::finished_at.gt(after);
    let changes = SitePhpChange::known().filter(SitePhpChange::site_id.is_in(sites) & failed);
    changes.get().await
}

/// Asks the server how their jobs ended. One that failed, or that it does not know any more, is left out.
pub(super) async fn asked(connection: &Connection, changes: &[SitePhpChange]) -> AskedJobs {
    let mut jobs = AskedJobs::default();
    let mut silent = false;
    for change in changes {
        let (Some(job), Some(sent)) = (change.job_id, change.sent_at) else {
            continue;
        };
        if silent {
            jobs.open.insert(change.id);
            continue;
        }
        match jobs::status(connection, &job.to_string()).await {
            Ok(JobAnswer::Job(job)) if job.state == JobState::Succeeded => {
                // The clock of the server can be another one, so only the time that the job took counts.
                let took = job.finished_at.unwrap_or(job.updated_at).saturating_sub(job.started_at);
                let ended = sent.plus(i64::try_from(took).unwrap_or(0).seconds());
                jobs.finished.insert(change.id, ended);
            }
            Ok(JobAnswer::Job(job))
                if job.state == JobState::Running || (job.state == JobState::Unknown && job.finished_at.is_none()) =>
            {
                jobs.open.insert(change.id);
            }
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(change_id = change.id, %error, "could not read the job of a change that was given up");
                jobs.open.insert(change.id);
                silent = !error.is::<jobs::UnreadableJob>();
            }
        }
    }
    jobs
}

const NOT_HEARD: &str = "The server had it already, and Sokmo had not heard of it.";

/// The server decides when the two differ, such as after a change whose end the panel never heard of.
pub(super) async fn correct(
    server_id: u64,
    status: &PhpStatus,
    asked_at: Timestamp,
    jobs: &AskedJobs,
) -> laravel::Result<bool> {
    let differs = |site: &Site| {
        let version = version_of(status, site.id).filter(|has| Some(*has) != site.php());
        let settings = settings_of(status, site.id).filter(|has| *has != site.chosen_php());
        (version.is_some() || settings.is_some()).then_some((version, settings))
    };
    let own = Site::server_id.eq(server_id) & Site::runtime.eq(Runtime::Php);
    let settled = Site::setup_status.eq(SetupStatus::Ok) & Site::removing_at.is_null();
    let sites = Site::query().filter(own & settled).get().await?;
    let mut all = true;
    for id in sites.iter().filter(|site| differs(site).is_some()).map(|site| site.id) {
        all &= db::transaction(async |_| {
            let Some(mut site) = php_extensions::for_correction(server_id, id).await? else {
                return Ok(false);
            };
            let Some((version, settings)) = differs(&site) else {
                return Ok(true);
            };
            if site.setup_status != SetupStatus::Ok || site.removing() || known_better(id, asked_at).await? {
                return Ok(true);
            }
            let note = async |action: &str, meta: serde_json::Value| {
                create!(AuditLog {
                    team_id: site.team_id,
                    actor_type: ActorType::Sokmo,
                    actor_name: "Sokmo",
                    action,
                    target: &site.domain,
                    result: "succeeded",
                    meta: Some(meta),
                })
                .await
            };
            if let Some(version) = version {
                let meta = json!({ "from": site.php_version, "to": version, "reason": NOT_HEARD });
                note("site.php", meta).await?;
            }
            if let Some(settings) = settings {
                let changed = php_settings::changed(site.chosen_php(), settings);
                note("site.php_settings", json!({ "changed": changed, "reason": NOT_HEARD })).await?;
            }
            let version = version.map(|version| version.as_str().to_owned());
            let settings = settings.unwrap_or(site.chosen_php());
            update!(site {
                php_version: version.or(site.php_version.clone()),
                php_settings: (!settings.is_default()).then_some(Json(settings)),
            })
            .await?;
            worked_after_all(&site, status, jobs).await?;
            Ok(true)
        })
        .await?;
    }
    Ok(all)
}

/// Whether a change of the site runs, or ran since the server was asked. It knows better than that answer.
pub(super) async fn known_better(site_id: u64, asked_at: Timestamp) -> laravel::Result<bool> {
    let newer = SitePhpChange::busy() | SitePhpChange::updated_at.ge(asked_at);
    SitePhpChange::query()
        .filter(SitePhpChange::site_id.eq(site_id) & newer)
        .exists()
        .await
}

/// The same for changes whose job ended after an earlier look corrected the site, and for those after which it has
/// what it had before, such as another try of an extension. Only the end of the job tells there: an update of the
/// server can repair the extension too. A job that worked counts also when a newer change came or the site lost it
/// again since, but the site then stays as it is. `false` when the server has to be asked again.
pub(super) async fn settle_ended(
    server_id: u64,
    changes: &[SitePhpChange],
    status: &PhpStatus,
    jobs: &AskedJobs,
) -> laravel::Result<bool> {
    let mut all = jobs.open.is_empty();
    for change in changes.iter().filter(|change| !jobs.open.contains(&change.id)) {
        all &= db::transaction(async |_| {
            let Some(mut site) = php_extensions::for_correction(server_id, change.site_id).await? else {
                return Ok(false);
            };
            let change = SitePhpChange::query().lock_for_update().find_or_fail(change.id).await?;
            if !change.readable() || change.state != PhpChangeState::Failed {
                return Ok(true);
            }
            let worked = jobs.finished.contains_key(&change.id);
            let latest = SitePhpChange::latest(site.id).await?;
            if latest.is_none_or(|latest| latest.id != change.id) {
                if worked {
                    settle_worked(&site, change, jobs).await?;
                }
                return Ok(true);
            }
            if !worked && !corrected(&change, &site) {
                return Ok(true);
            }
            if !says(&change, &site, status) {
                return Ok(false);
            }
            let has_it = reached(&change, &site, status);
            // A few minutes more look like another clock everywhere else. This job set them.
            if !change.longer().is_empty() && has_it {
                let has = extensions_of(status, site.id).flatten().map(php_extensions::reported);
                update!(site {
                    php_extensions: has.map(Json)
                })
                .await?;
            }
            if worked || has_it {
                settle_worked(&site, change, jobs).await?;
            }
            Ok(true)
        })
        .await?;
    }
    Ok(all)
}

/// Whether the panel knows the site otherwise than before the change, although it gave the change up.
fn corrected(change: &SitePhpChange, site: &Site) -> bool {
    match (&change.from_settings, &change.from_extensions) {
        (Some(from), _) => from.0 != site.chosen_php(),
        (_, Some(from)) => from.0 != site.chosen_extensions(),
        _ => site.php_version.as_ref() != Some(&change.from_version),
    }
}

/// Whether the server says for certain what the site has of the kind that the change is about.
fn says(change: &SitePhpChange, site: &Site, status: &PhpStatus) -> bool {
    match (&change.to_settings, &change.to_extensions) {
        (Some(_), _) => settings_of(status, site.id).is_some(),
        (_, Some(_)) => extensions_of(status, site.id).is_some(),
        _ => version_of(status, site.id).is_some(),
    }
}

/// The last change of a site that was just corrected is not a failed one when the server has it. While its job is
/// open, only the site is right: the end of the job has the time.
pub(super) async fn worked_after_all(site: &Site, status: &PhpStatus, jobs: &AskedJobs) -> laravel::Result<()> {
    let latest = SitePhpChange::latest(site.id).await?;
    let given_up = |change: &SitePhpChange| {
        change.state == PhpChangeState::Failed && !jobs.open.contains(&change.id) && reached(change, site, status)
    };
    match latest.filter(SitePhpChange::readable).filter(given_up) {
        Some(change) => settle_worked(site, change, jobs).await,
        None => Ok(()),
    }
}

/// Only the row of the change: the site can have something else by now.
async fn settle_worked(site: &Site, mut change: SitePhpChange, jobs: &AskedJobs) -> laravel::Result<()> {
    if let Some(choice) = change.to_extensions.as_ref().map(|choice| choice.0) {
        let had = change.from_extensions.as_ref().map(|had| had.0).unwrap_or_default();
        let mut meta = extension_meta(had, choice);
        meta["reason"] = NOT_HEARD.into();
        create!(AuditLog {
            team_id: site.team_id,
            actor_type: ActorType::Sokmo,
            actor_name: "Sokmo",
            action: "site.php_extensions",
            target: &site.domain,
            result: "succeeded",
            meta: Some(meta),
        })
        .await?;
    }
    // Requests that ran into a limit are counted from here, so it is not the time when the panel gave up.
    let finished_at = jobs
        .finished
        .get(&change.id)
        .copied()
        .or(change.sent_at)
        .or(change.finished_at);
    let mut log = change.log.0.clone();
    log.push(PhpLine::new(
        LineTone::Good,
        "The server answers again. It had finished the change",
    ));
    // A removal that somebody asked for goes on.
    let leftover = change.leftover.filter(|_| change.removing());
    update!(change {
        state: PhpChangeState::Done,
        error: None::<String>,
        log: Json(log),
        finished_at,
        leftover,
    })
    .await
}

enum End {
    Done {
        old: Option<OldPhp>,
        /// What the health page still answers after a retry, when that is not 200.
        answers: Option<u16>,
    },
    Failed {
        reason: String,
        /// Whether the try brought the version and nothing uses it. `None` when the server did not say.
        leftover: Option<bool>,
    },
}

impl End {
    fn failed(reason: String) -> Self {
        Self::Failed { reason, leftover: None }
    }
}

/// Saves how a change ended, once. Only here does the site get another version.
async fn settle(id: u64, end: End) -> laravel::Result<()> {
    db::transaction(async |_| {
        let known = SitePhpChange::find_or_fail(id).await?;
        let mut site = Site::query().lock_for_update().find_or_fail(known.site_id).await?;
        let mut change = SitePhpChange::query().lock_for_update().find_or_fail(id).await?;
        if !change.readable() || !change.moving() {
            return Ok(());
        }
        let mut log = change.log.0.clone();
        let settings = change.to_settings.as_ref().map(|settings| settings.0);
        let extensions = change.to_extensions.as_ref().map(|choice| choice.0);
        let (action, mut meta) = match settings {
            _ if let Some(choice) = extensions => {
                let has = change.from_extensions.as_ref().map(|has| has.0).unwrap_or_default();
                ("site.php_extensions", extension_meta(has, choice))
            }
            Some(settings) => {
                let changed = php_settings::changed(site.chosen_php(), settings);
                ("site.php_settings", json!({ "changed": changed }))
            }
            None => (
                "site.php",
                json!({ "from": change.from_version, "to": change.to_version }),
            ),
        };
        let mut left = None;
        let (state, error) = match end {
            End::Done { .. } if let Some(settings) = settings => {
                let chosen = (!settings.is_default()).then_some(Json(settings));
                update!(site { php_settings: chosen }).await?;
                log.push(PhpLine::new(LineTone::Good, "The site has the new values"));
                (PhpChangeState::Done, None)
            }
            End::Done { answers, .. } if let Some(choice) = extensions => {
                if let Some(ended) = php_extensions::ended(&site, choice.on) {
                    php_extensions::note_end(&site, ended).await?;
                }
                let sent = change.sent_at.unwrap_or(change.updated_at);
                let chosen = php_extensions::chosen(&site, choice, sent).map(Json);
                update!(site { php_extensions: chosen }).await?;
                log.push(PhpLine::new(LineTone::Good, "The site has the change"));
                if let Some(status) = answers {
                    let path = &site.health_path;
                    let all = php_extensions::called(change.again());
                    let words = format!(
                        "PHP loads {all} again, but {path} still answers {status}. The site has another problem too."
                    );
                    log.push(PhpLine::new(LineTone::Bad, &*words));
                    meta["reason"] = words.into();
                }
                (PhpChangeState::Done, None)
            }
            End::Done { old, .. } => {
                update!(site {
                    php_version: Some(change.to_version.as_str())
                })
                .await?;
                log.push(PhpLine::new(
                    LineTone::Good,
                    format!("The site runs PHP {}", change.to_version),
                ));
                if let Some(rest) = old.and_then(|old| still_old(old, &change.from_version)) {
                    log.push(step(rest));
                }
                (PhpChangeState::Done, None)
            }
            End::Failed { reason, leftover } => {
                // The offer of an earlier try stays when this one did not get as far as the server.
                let still = match leftover {
                    _ if !change.moves_version() => false,
                    Some(leftover) => leftover,
                    None => match change.to_version.parse() {
                        Ok(version) => php_leftovers::left(change.changed_on(site.server_id), version).await?,
                        Err(_) => false,
                    },
                };
                left = still.then_some(PhpLeftover::Offered);
                log.push(PhpLine::new(LineTone::Bad, &*reason));
                meta["reason"] = reason.as_str().into();
                (PhpChangeState::Failed, Some(reason))
            }
        };
        update!(change {
            state,
            error,
            log: Json(log),
            finished_at: Some(laravel::now().timestamp()),
            leftover: left,
        })
        .await?;
        create!(AuditLog {
            team_id: site.team_id,
            actor_type: ActorType::Sokmo,
            actor_name: "Sokmo",
            action,
            target: &site.domain,
            result: if state == PhpChangeState::Done {
                "succeeded"
            } else {
                "failed"
            },
            meta: Some(meta),
        })
        .await?;
        Ok(())
    })
    .await
}

/// None of these is wrong: they finish what they do, and whatever starts next is on the new version.
fn still_old(old: OldPhp, from: &str) -> Option<String> {
    let parts: Vec<String> = [
        (old.workers, "worker"),
        (old.scheduler, "scheduled task"),
        (old.web + old.other, "other process"),
    ]
    .into_iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, what)| match (count, what) {
        (1, what) => format!("1 {what}"),
        (count, "other process") => format!("{count} other processes"),
        (count, what) => counted(count.into(), what),
    })
    .collect();
    (!parts.is_empty()).then(|| format!("Still finishing on PHP {from}: {}", parts.join(", ")))
}

/// Whether a deploy or a change of version works on the site.
pub async fn site_busy(site: &Site) -> laravel::Result<bool> {
    Ok(deployments::active(site).await? || site_changes::running(site.id).await?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::agent;
    use sokmo_engine::{FakeResponse, FakeRunner};

    #[laravel::test(app = crate::testing::in_memory)]
    async fn setup_follows_the_repeated_start_until_php_is_installed(_app: laravel::Application) {
        use std::sync::atomic::{AtomicBool, Ordering};

        tokio::time::pause();
        let runner = FakeRunner::new();
        let first = AtomicBool::new(true);
        runner.on(
            move |cmd| cmd.key == "job.start" && first.swap(false, Ordering::Relaxed),
            FakeResponse::exit(255),
        );
        for (key, state) in [("job.start", "running"), ("job.status", "succeeded")] {
            let answer = json!({
                "answer": "job", "id": "x", "kind": "install_php", "state": state, "step": "installing",
                "started_at": 1, "updated_at": 9, "finished_at": (state == "succeeded").then_some(9),
                "bytes": 0, "problem": null
            });
            runner.on_key(key, FakeResponse::ok().stdout(answer.to_string()));
        }
        wait_for_install(&agent(&runner), "web", PhpVersion::V8_4, "setup", &mut Vec::new())
            .await
            .unwrap();
        assert_eq!(runner.keys(), ["job.start", "job.start", "job.status"]);
        let history = runner.history();
        assert!(history[0].stdin == history[1].stdin);
    }

    #[tokio::test(start_paused = true)]
    async fn setup_repeats_only_lost_starts_and_stops_at_the_limit() {
        for (exit, attempts) in [(1, 1), (255, LOST_ANSWERS), (124, LOST_ANSWERS)] {
            let runner = FakeRunner::new();
            runner.on_key("job.start", FakeResponse::exit(exit));
            let result = wait_for_install(&agent(&runner), "web", PhpVersion::V8_4, "setup", &mut Vec::new()).await;
            let told = result.unwrap_err().contains("PHP may still be installing there");
            assert_eq!(told, attempts > 1, "exit {exit}");
            let history = runner.history();
            assert_eq!(history.len(), attempts, "exit {exit}");
            assert!(
                history
                    .iter()
                    .all(|cmd| cmd.key == "job.start" && cmd.stdin == history[0].stdin)
            );
        }
    }
}
