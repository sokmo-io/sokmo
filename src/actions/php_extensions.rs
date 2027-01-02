//! The PHP extensions that somebody adds to a site, and what its PHP page shows about them. The change
//! itself is one of [`super::php_versions`]. See section 13 of `docs/decisions/0026-php-sites.md`.

use laravel::db::{self, Json};
use laravel::model::{create, row, update};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::json;
use sokmo_engine::php::extensions::{EXTENSIONS, Extension, ExtensionChoice, ExtensionKind, MINUTES, PhpExtensions};
use sokmo_engine::php::{PhpStatus, PhpVersion};

use super::php_versions::{self, AskedJobs};
use crate::models::{
    ActorType, AskedExtension, AskedExtensions, AuditLog, ChosenExtensions, Deployment, ExtensionReport, Release,
    Runtime, Server, ServerPhpReport, Site, SiteAppReading, short_sha,
};
use crate::services::recognise::BUILT_IN;
use crate::services::remote::Connection;

/// What a server can install changes a few times a year, and an extension breaks at most after the
/// updates of a night. Each change of a site asks again.
const FRESH_MINUTES: i64 = 60;
const EXTENDED_MINUTES: i64 = 10;
/// A server whose clock is ahead ends Xdebug a little before its time here.
const CLOCK_MINUTES: i64 = 5;
/// For so long a server keeps the end of a job.
const JOB_DAYS: i64 = 7;

/// Asks a server with PHP sites once an hour, and more often when a site has extensions of its own, because
/// an update can break one. It also asks when the time of Xdebug or PCOV is over, and keeps
/// its answer. An old agent is not asked.
pub async fn refresh(connection: &Connection, server: &Server) -> laravel::Result<()> {
    if php_versions::cannot_extend(server).is_some() {
        return Ok(());
    }
    let php = Site::server_id.eq(server.id) & Site::runtime.eq(Runtime::Php);
    let extended = Site::query().filter(php.clone() & Site::php_extensions.is_not_null());
    let extended = extended.get().await?;
    let over = extended.iter().any(|site| ending(site, 0).is_some());
    let fresh = if extended.is_empty() {
        FRESH_MINUTES
    } else {
        EXTENDED_MINUTES
    };
    let last: Option<Timestamp> = ServerPhpReport::query()
        .filter(ServerPhpReport::server_id.eq(server.id))
        .value(ServerPhpReport::answered_at)
        .await?;
    let old = laravel::now().minus(fresh.minutes()).timestamp();
    let asked_at = laravel::now().timestamp();
    let sites = Site::query().filter(php).pluck(Site::id).await?;
    let none = sites.is_empty();
    // The server can have finished a change that ended here without its answer.
    let known = laravel::now().minus(JOB_DAYS.days()).timestamp();
    let given_up = php_versions::given_up(sites, last.map_or(known, |last| last.max(known))).await?;
    let recent = last.is_some_and(|last| last > old);
    if !over && given_up.is_empty() && (recent || none) {
        return Ok(());
    }
    let status = php_versions::status(connection).await?;
    let jobs = php_versions::asked(connection, &given_up).await;
    remember(server.id, &status).await?;
    let versions = php_versions::correct(server.id, &status, asked_at, &jobs).await?;
    let extensions = follow(server.id, &status, asked_at, &jobs).await?;
    if !php_versions::settle_ended(server.id, &given_up, &status, &jobs).await? || !versions || !extensions {
        return Ok(());
    }
    // Last, so that the next look tries again what failed here.
    let report = ServerPhpReport::query().filter(ServerPhpReport::server_id.eq(server.id));
    update!(report { answered_at: asked_at }).await?;
    Ok(())
}

/// The temporary extensions of a site whose time is over in so many minutes, or since long ago. The site
/// keeps them until the server says that they are off.
fn ending(site: &Site, minutes: i64) -> Option<PhpExtensions> {
    let chosen = site.php_extensions.as_ref()?.0;
    let soon = laravel::now().plus(minutes.minutes()).timestamp();
    let temporary = chosen.on.without(chosen.on.lasting());
    (chosen.until? <= soon && !temporary.is_empty()).then_some(temporary)
}

/// Writes into the Diary that they ended. The caller replaces the site's choice in the same transaction,
/// so it stands there once.
pub(super) async fn note_end(site: &Site, ended: PhpExtensions) -> laravel::Result<()> {
    create!(AuditLog {
        team_id: site.team_id,
        actor_type: ActorType::Sokmo,
        actor_name: "Sokmo",
        action: "site.php_extensions",
        target: &site.domain,
        result: "succeeded",
        meta: Some(json!({ "ended": called(ended) })),
    })
    .await?;
    Ok(())
}

/// Those of a site whose time is over, when a change gives it other ones.
pub(super) fn ended(site: &Site, next: PhpExtensions) -> Option<PhpExtensions> {
    ending(site, 0)
        .map(|ended| ended.without(next))
        .filter(|ended| !ended.is_empty())
}

/// What the server says that a site has.
pub(super) fn reported(has: &sokmo_engine::php::SiteExtensions) -> ChosenExtensions {
    let until = has.until.and_then(|until| i64::try_from(until).ok());
    ChosenExtensions {
        on: has.on,
        until: until.and_then(|until| Timestamp::from_second(until).ok()),
    }
}

/// Recheck placement under the same site lock that starts a move.
pub(super) async fn for_correction(server_id: u64, id: u64) -> laravel::Result<Option<Site>> {
    let site = Site::query()
        .filter(Site::server_id.eq(server_id) & Site::runtime.eq(Runtime::Php))
        .lock_for_update()
        .find(id)
        .await?;
    if let Some(site) = &site
        && super::site_move::reason(site).await?.is_some()
    {
        return Ok(None);
    }
    Ok(site)
}

/// The server decides when the two differ, such as after a change whose end the panel never heard of.
async fn follow(server_id: u64, status: &PhpStatus, asked_at: Timestamp, jobs: &AskedJobs) -> laravel::Result<bool> {
    let has = |id: u64| {
        let known = php_versions::extensions_of(status, id).flatten();
        known.map(reported).unwrap_or_default()
    };
    let known: Vec<u64> = status.site_extensions.iter().map(|one| one.site).collect();
    let longer = |site: &Site| {
        let clock = site.chosen_extensions().until;
        let clock = clock.map(|until| until.plus(CLOCK_MINUTES.minutes()));
        clock.is_some_and(|until| has(site.id).until > Some(until))
    };
    let differs = |site: &Site| match ending(site, 0) {
        _ if php_versions::extensions_of(status, site.id).is_none() => false,
        // A deploy can keep one on for some minutes after its time. The next look asks again.
        Some(_) => has(site.id) == has(site.id).now(),
        None => site.chosen_extensions().on != has(site.id).now().on || longer(site),
    };
    let own = Site::server_id.eq(server_id) & Site::runtime.eq(Runtime::Php);
    let some = Site::query()
        .filter(own & (Site::php_extensions.is_not_null() | Site::id.is_in(known.clone())))
        .get()
        .await?;
    let mut all = true;
    for id in some.iter().filter(|site| differs(site)).map(|site| site.id) {
        all &= db::transaction(async |_| {
            let Some(mut site) = for_correction(server_id, id).await? else {
                return Ok(false);
            };
            if !differs(&site) || php_versions::known_better(id, asked_at).await? {
                return Ok(true);
            }
            let has = has(id).now();
            let ended = ending(&site, CLOCK_MINUTES).map(|ended| ended.without(has.on));
            match ended.filter(|ended| !ended.is_empty()) {
                Some(ended) => note_end(&site, ended).await?,
                None => tracing::warn!(site_id = id, "the server has other PHP extensions than the panel knew"),
            }
            update!(site {
                php_extensions: Some(has).filter(|has| !has.on.is_empty()).map(Json)
            })
            .await?;
            php_versions::worked_after_all(&site, status, jobs).await?;
            Ok(true)
        })
        .await?;
    }
    Ok(all)
}

/// Keeps what the server said last. Only [`refresh`] compares all of it with the sites, so only that counts as
/// the answer of the hour.
pub async fn remember(server_id: u64, status: &PhpStatus) -> laravel::Result<()> {
    ServerPhpReport::upsert(
        [row!(ServerPhpReport {
            server_id,
            extensions: Json(ExtensionReport {
                versions: status.extensions.clone(),
                sites: status.site_extensions.clone(),
            }),
            answered_at: Timestamp::UNIX_EPOCH,
        })],
        [ServerPhpReport::server_id],
        (ServerPhpReport::extensions,),
    )
    .await?;
    Ok(())
}

pub async fn report(server_id: u64) -> laravel::Result<ExtensionReport> {
    let last = ServerPhpReport::first_where(ServerPhpReport::server_id.eq(server_id)).await?;
    Ok(last.map(|last| last.extensions.0).unwrap_or_default())
}

/// Such as "imagick, gmp and soap".
pub fn listed<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    joined(names, "and")
}

fn joined<'a>(names: impl IntoIterator<Item = &'a str>, word: &str) -> String {
    let names: Vec<_> = names.into_iter().collect();
    match names.as_slice() {
        [] => "none".into(),
        [one] => (*one).into(),
        [first @ .., last] => format!("{} {word} {last}", first.join(", ")),
    }
}

pub fn called(extensions: PhpExtensions) -> String {
    listed(extensions.iter().map(Extension::called))
}

/// Why a version cannot run with these extensions on this server.
pub fn lacks(server: &Server, lacking: &[&'static Extension], version: PhpVersion) -> Option<String> {
    let names = joined(lacking.iter().map(|extension| extension.called()), "or");
    (!lacking.is_empty()).then(|| format!("{} has no {names} for PHP {version}.", server.name))
}

/// What the app asks for, from its last deploy.
struct Asked {
    release_id: u64,
    live: bool,
    extensions: AskedExtensions,
}

impl Asked {
    /// `None` while nothing is known, and when the reading is about an older release.
    async fn load(site: &Site) -> laravel::Result<Option<Self>> {
        let Some(reading) = SiteAppReading::first_where(SiteAppReading::site_id.eq(site.id)).await? else {
            return Ok(None);
        };
        let live = site.current_release_id == Some(reading.release_id);
        let newest: Option<u64> = Deployment::query()
            .filter(Deployment::site_id.eq(site.id))
            .order_by(Deployment::created_at.desc())
            .order_by(Deployment::id.desc())
            .value(Deployment::release_id)
            .await?;
        if !live && newest != Some(reading.release_id) {
            return Ok(None);
        }
        let extensions = reading.facts.0.php.and_then(|php| php.extensions);
        Ok(extensions.map(|extensions| Self {
            release_id: reading.release_id,
            live,
            extensions,
        }))
    }

    /// Who asks for an extension: the first few, and how many others.
    fn who(&self, extension: &Extension) -> Option<(Vec<String>, usize)> {
        who(&self.extensions, extension)
    }
}

fn who(asked: &AskedExtensions, extension: &Extension) -> Option<(Vec<String>, usize)> {
    let mut found = false;
    let (mut by, mut more) = (Vec::new(), 0);
    for asked in asked.list.iter().filter(|one| is(one, extension)) {
        found = true;
        // `ext-dom` and `ext-xml` are one package here, and the same library can ask for both.
        for name in &asked.by {
            if !by.contains(name) {
                by.push(name.clone());
            }
        }
        more = more.max(asked.more);
    }
    found.then(|| {
        let extra = by.len().saturating_sub(3);
        by.truncate(3);
        (by, more + extra)
    })
}

fn is(asked: &AskedExtension, extension: &Extension) -> bool {
    Extension::of_composer(&asked.name).is_some_and(|known| known.id == extension.id)
}

/// What a person asked to add and to remove.
pub struct Ask {
    pub add: Vec<String>,
    pub remove: Vec<String>,
    /// Those that PHP does not load, to install and try again.
    pub again: Vec<String>,
    /// For how long Xdebug and PCOV are on. Alone, a new time for the ones that are on.
    pub minutes: Option<u32>,
}

impl Ask {
    /// All the extensions of the site after the change, or why it cannot begin.
    pub(super) async fn choice(
        &self,
        server: &Server,
        site: &Site,
    ) -> laravel::Result<Result<ExtensionChoice, String>> {
        let Some(version) = site.php().filter(|_| site.runtime == Runtime::Php) else {
            return Ok(Err("Only a Laravel PHP site has PHP extensions.".into()));
        };
        let named = |names: &[String]| PhpExtensions::of(names.iter().map(String::as_str)).ok();
        let (Some(add), Some(remove), Some(again)) = (named(&self.add), named(&self.remove), named(&self.again)) else {
            return Ok(Err("Sokmo does not offer one of these extensions.".into()));
        };
        let alone = add.is_empty() && remove.is_empty();
        if !again.is_empty() {
            return Ok(match alone && self.minutes.is_none() {
                true => retry(server, site, again, version).await?,
                false => Err("Try an extension again first, and change the others after that.".into()),
            });
        }
        if let Some(minutes) = self.minutes.filter(|_| alone) {
            return Ok(longer(site, minutes));
        }
        let has = site.chosen_extensions().on;
        let on = has.and(add.with_needs()).without(remove);
        if on == has {
            return Ok(Err(match (add.is_empty(), remove.is_empty()) {
                (true, true) => "Choose an extension first.".into(),
                (false, _) => format!("{} has {} already.", site.name, called(add)),
                (true, false) => format!("{} does not have {}.", site.name, called(remove)),
            }));
        }
        for extension in on.iter() {
            if let Some(needed) = remove.iter().find(|one| extension.needs.contains(&one.id)) {
                let (name, needed) = (extension.called(), needed.called());
                return Ok(Err(format!("{name} needs {needed}, so it stays. Remove {name} first.")));
            }
        }
        let report = report(server.id).await?;
        if let Some(asked) = Asked::load(site).await? {
            // The temporary ones end by themselves, and the app runs without one that PHP does not load.
            let kept = remove.lasting().without(failing(&report, site));
            if let Some((extension, (by, _))) = kept.iter().find_map(|one| Some((one, asked.who(one)?))) {
                let who = by.first().map_or("A package of the app", String::as_str);
                return Ok(Err(format!("{who} needs {}, so it stays.", extension.called())));
            }
        }
        let new = on.without(has);
        if let Some(reason) = lacks(server, &report.lacking(new, version), version) {
            return Ok(Err(reason));
        }
        let minutes = self.minutes.filter(|_| new.temporary());
        if new.temporary() && !minutes.is_some_and(|minutes| MINUTES.contains(&minutes)) {
            return Ok(Err(TIMES.into()));
        }
        Ok(valid(ExtensionChoice {
            on,
            minutes,
            again: PhpExtensions::none(),
        }))
    }
}

fn valid(choice: ExtensionChoice) -> Result<ExtensionChoice, String> {
    choice.validate().map(|()| choice).map_err(|error| error.to_string())
}

async fn retry(
    server: &Server,
    site: &Site,
    again: PhpExtensions,
    version: PhpVersion,
) -> laravel::Result<Result<ExtensionChoice, String>> {
    let on = site.chosen_extensions().on;
    let absent = again.without(on);
    if !absent.is_empty() {
        return Ok(Err(format!("{} does not have {}.", site.name, called(absent))));
    }
    let report = report(server.id).await?;
    let works = again.without(failing(&report, site));
    if !works.is_empty() {
        return Ok(Err(format!("PHP loads {} on {} already.", called(works), site.name)));
    }
    Ok(match lacks(server, &report.lacking(again, version), version) {
        Some(reason) => Err(reason),
        None => valid(ExtensionChoice {
            on,
            minutes: None,
            again,
        }),
    })
}

fn failing(report: &ExtensionReport, site: &Site) -> PhpExtensions {
    PhpExtensions::of(report.failing(site).iter().map(String::as_str)).unwrap_or_default()
}

/// Another end for the temporary extensions that are on.
fn longer(site: &Site, minutes: u32) -> Result<ExtensionChoice, String> {
    let ChosenExtensions { on, until } = site.chosen_extensions();
    let Some(until) = until.filter(|_| on.temporary()) else {
        return Err("Choose an extension first.".into());
    };
    if !MINUTES.contains(&minutes) {
        return Err(TIMES.into());
    }
    if laravel::now().plus(i64::from(minutes).minutes()).timestamp() <= until {
        return Err("That ends before the time it has now. Choose a longer one.".into());
    }
    valid(ExtensionChoice {
        on,
        minutes: Some(minutes),
        again: PhpExtensions::none(),
    })
}

const TIMES: &str = "Choose a time from 5 minutes to 24 hours.";

/// For the Diary, such as "gmp and xdebug for 1 hour".
pub fn told(extensions: PhpExtensions, minutes: Option<u32>) -> String {
    listed(
        extensions
            .iter()
            .map(
                |extension| match minutes.filter(|_| extension.kind == ExtensionKind::Temporary) {
                    Some(minutes) => format!("{} for {}", extension.called(), lasting(minutes)),
                    None => extension.called().to_owned(),
                },
            )
            .collect::<Vec<_>>()
            .iter()
            .map(String::as_str),
    )
}

fn lasting(minutes: u32) -> String {
    match minutes {
        60 => "1 hour".into(),
        minutes if minutes % 60 == 0 => format!("{} hours", minutes / 60),
        minutes => format!("{minutes} minutes"),
    }
}

/// What a site has once a change is done. The time began when the server got the job.
pub(super) fn chosen(site: &Site, choice: ExtensionChoice, sent: Timestamp) -> Option<ChosenExtensions> {
    let until = match choice.minutes {
        Some(minutes) => Some(sent.plus(i64::from(minutes).minutes())),
        None => site.chosen_extensions().until,
    };
    (!choice.on.is_empty()).then_some(ChosenExtensions {
        on: choice.on,
        until: until.filter(|_| choice.on.temporary()),
    })
}

/// An extension that the app asks for and the site does not have.
#[derive(Serialize)]
pub struct Missing {
    /// `None` when Sokmo does not offer it.
    pub id: Option<&'static str>,
    /// As Composer calls it.
    pub name: String,
    pub by: Option<String>,
}

fn missing(asked: &AskedExtensions, on: PhpExtensions, report: &ExtensionReport, version: PhpVersion) -> Vec<Missing> {
    let everywhere = report
        .of(version)
        .map(|known| known.everywhere.as_slice())
        .unwrap_or_default();
    let mut missing: Vec<Missing> = Vec::new();
    for one in &asked.list {
        let known = Extension::of_composer(&one.name);
        let has = match known {
            Some(known) => {
                known.kind == ExtensionKind::Needed
                    || on.contains(known.id)
                    || everywhere.iter().any(|id| id == known.id)
            }
            None => BUILT_IN.contains(&one.name.as_str()),
        };
        let id = known.filter(|known| known.offered()).map(|known| known.id);
        // A package can hold two that an app asks for, such as `ext-odbc` and `ext-pdo_odbc`.
        if !has && (id.is_none() || missing.iter().all(|other| other.id != id)) {
            missing.push(Missing {
                id,
                name: known.map_or_else(|| one.name.clone(), |known| known.called().to_owned()),
                by: one.by.first().cloned(),
            });
        }
    }
    missing
}

/// What the app asks for and the site lacks, and what it asks for and PHP does not load, for the lines on
/// the site's page.
pub(super) async fn news(site: &Site, asked: &AskedExtensions) -> laravel::Result<(Vec<Missing>, Vec<Missing>)> {
    let Some(version) = site.php() else {
        return Ok((Vec::new(), Vec::new()));
    };
    let on = site.chosen_extensions().on;
    // Most apps need nothing special, and then the server's answer does not matter.
    if on.is_empty() && missing(asked, on, &ExtensionReport::default(), version).is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let report = report(site.server_id).await?;
    let failing = failing(&report, site)
        .iter()
        .filter_map(|extension| {
            let (by, _) = who(asked, extension)?;
            Some(Missing {
                id: Some(extension.id),
                name: extension.called().to_owned(),
                by: by.into_iter().next(),
            })
        })
        .collect();
    Ok((missing(asked, on, &report, version), failing))
}

/// The extensions of a site, for its PHP page.
#[derive(Serialize)]
pub struct SiteExtensions {
    /// In the order of the engine's list.
    list: Vec<Listed>,
    /// What PHP brings itself, so a search finds it.
    built_in: &'static [&'static str],
    /// When Xdebug and PCOV end.
    #[serde(skip_serializing_if = "Option::is_none")]
    until: Option<Timestamp>,
    /// `None` while Sokmo has not read the app of the newest release.
    app: Option<App>,
    /// Why nothing can change now.
    #[serde(skip_serializing_if = "Option::is_none")]
    problem: Option<String>,
}

#[derive(Serialize)]
struct Listed {
    #[serde(flatten)]
    about: &'static Extension,
    called: &'static str,
    /// The site has it.
    on: bool,
    /// Somebody turned it on for the whole server.
    everywhere: bool,
    /// The server can give it to the site's PHP version, or did not say yet.
    available: bool,
    /// The site has it, but PHP does not load it.
    failing: bool,
    /// The first few that need it, the app itself as `composer.json`.
    needed_by: Vec<String>,
    needed_more: usize,
    /// How many other sites on the server have it because somebody added it.
    others: usize,
}

#[derive(Serialize)]
struct App {
    sha: String,
    /// Whether that release is the live one.
    live: bool,
    /// Whether `composer.lock` told what the packages need.
    packages: bool,
    missing: Vec<Missing>,
}

impl SiteExtensions {
    /// `None` for a site that is not Laravel PHP.
    pub async fn load(site: &Site) -> laravel::Result<Option<Self>> {
        let Some(version) = site.php().filter(|_| site.runtime == Runtime::Php) else {
            return Ok(None);
        };
        let neighbours = Site::query().filter(
            Site::server_id.eq(site.server_id)
                & Site::id.ne(site.id)
                & Site::runtime.eq(Runtime::Php)
                & Site::php_extensions.is_not_null(),
        );
        let (report, asked, neighbours) = laravel::task::try_join!(
            report(site.server_id),
            Asked::load(site),
            neighbours.pluck(Site::php_extensions)
        )?;
        let neighbours: Vec<_> = neighbours.into_iter().flatten().map(|chosen| chosen.now().on).collect();
        let ChosenExtensions { on, until } = site.chosen_extensions();
        let known = report.of(version);
        let says = |list: Option<&Vec<String>>, id: &str| list.is_some_and(|list| list.iter().any(|one| one == id));
        let failing = failing(&report, site);
        let list = EXTENSIONS
            .iter()
            .map(|extension| {
                let (needed_by, needed_more) = asked
                    .as_ref()
                    .and_then(|asked| asked.who(extension))
                    .unwrap_or_default();
                let every_site = extension.kind == ExtensionKind::Needed;
                Listed {
                    about: extension,
                    called: extension.called(),
                    on: every_site || on.contains(extension.id),
                    everywhere: says(known.map(|known| &known.everywhere), extension.id),
                    available: !extension.offered()
                        || known.is_none()
                        || says(known.map(|known| &known.available), extension.id),
                    failing: failing.contains(extension.id),
                    needed_by,
                    needed_more,
                    others: neighbours.iter().filter(|on| on.contains(extension.id)).count(),
                }
            })
            .collect();
        let app = match asked {
            Some(asked) => {
                let sha: Option<String> = Release::query()
                    .filter(Release::id.eq(asked.release_id))
                    .value(Release::sha)
                    .await?;
                Some(App {
                    sha: short_sha(&sha.or_abort(500)?).to_owned(),
                    live: asked.live,
                    packages: asked.extensions.packages,
                    missing: missing(&asked.extensions, on, &report, version),
                })
            }
            None => None,
        };
        Ok(Some(Self {
            list,
            built_in: &BUILT_IN,
            until,
            app,
            problem: php_versions::cannot_extend(&site.server),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(list: &[(&str, &[&str], usize)]) -> AskedExtensions {
        let list = list.iter().map(|(name, by, more)| AskedExtension {
            name: (*name).into(),
            by: by.iter().map(|name| (*name).into()).collect(),
            more: *more,
        });
        AskedExtensions {
            list: list.collect(),
            packages: true,
        }
    }

    #[test]
    fn only_what_the_site_lacks_is_missing() {
        let app = asked(&[
            ("acme", &["acme/a"], 0),
            ("dom", &["acme/a"], 0),
            ("imagick", &["composer.json"], 0),
            ("odbc", &["acme/b"], 0),
            ("pcntl", &["acme/a"], 0),
            ("pdo_odbc", &["acme/c"], 0),
            ("soap", &["acme/a"], 0),
        ]);
        let on = PhpExtensions::of(["soap"]).unwrap();
        let of = |report: &ExtensionReport| {
            let missing = missing(&app, on, report, PhpVersion::V8_5);
            missing.into_iter().map(|one| (one.id, one.name)).collect::<Vec<_>>()
        };
        assert_eq!(
            of(&ExtensionReport::default()),
            [
                (None, "acme".to_owned()),
                (Some("imagick"), "imagick".into()),
                (Some("odbc"), "odbc".into())
            ]
        );
        let report =
            r#"{"versions":[{"version":"8.5","installed":[],"available":[],"everywhere":["imagick"]}],"sites":[]}"#;
        assert_eq!(of(&serde_json::from_str(report).unwrap()).len(), 2);
    }

    #[test]
    fn who_asks_for_the_parts_of_one_package_is_told_together() {
        let app = asked(&[
            ("dom", &["laravel/framework", "acme/a"], 0),
            ("xml", &["acme/a", "acme/b", "acme/c"], 4),
        ]);
        let who = |id| who(&app, Extension::by_id(id).unwrap());
        assert_eq!(
            who("xml"),
            Some((vec!["laravel/framework".into(), "acme/a".into(), "acme/b".into()], 5))
        );
        assert_eq!(who("gd"), None);
    }

    #[test]
    fn the_diary_names_them_with_their_time() {
        let of = |names: &[&str]| PhpExtensions::of(names.iter().copied()).unwrap();
        assert_eq!(told(of(&[]), None), "none");
        assert_eq!(told(of(&["gmp", "xdebug"]), Some(60)), "gmp and xdebug for 1 hour");
        assert_eq!(told(of(&["pcov"]), Some(30)), "pcov for 30 minutes");
        assert_eq!(
            told(of(&["sybase", "gmp", "xdebug"]), None),
            "pdo_dblib, gmp and xdebug"
        );
        assert_eq!(lasting(1440), "24 hours");
    }
}
