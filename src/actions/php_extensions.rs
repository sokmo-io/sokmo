//! The PHP extensions that somebody adds to a site, and what its PHP page shows about them. The change
//! itself is one of [`super::php_versions`]. See section 13 of `docs/decisions/0026-php-sites.md`.

use laravel::db::{self, Json};
use laravel::model::{row, update};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;
use sokmo_engine::php::extensions::{EXTENSIONS, Extension, ExtensionChoice, ExtensionKind, MINUTES, PhpExtensions};
use sokmo_engine::php::{self as engine, PhpStatus, PhpVersion};

use super::php_versions;
use crate::models::{
    AskedExtension, AskedExtensions, ChosenExtensions, Deployment, ExtensionReport, PhpChangeState, Release, Runtime,
    Server, ServerPhpReport, Site, SiteAppReading, SitePhpChange, short_sha,
};
use crate::services::recognise::BUILT_IN;
use crate::services::remote::Connection;

/// What a server can install changes a few times a year, and an extension breaks at most after the
/// updates of a night. Each change of a site asks again.
const FRESH_MINUTES: i64 = 60;

/// Asks a server with PHP sites once an hour, and keeps its answer. An old agent is not asked.
pub async fn refresh(connection: &Connection, server: &Server) -> laravel::Result<()> {
    if php_versions::cannot_extend(server).is_some() {
        return Ok(());
    }
    let php = Site::query().filter(Site::server_id.eq(server.id) & Site::runtime.eq(Runtime::Php));
    let last: Option<Timestamp> = ServerPhpReport::query()
        .filter(ServerPhpReport::server_id.eq(server.id))
        .value(ServerPhpReport::answered_at)
        .await?;
    let old = laravel::now().minus(FRESH_MINUTES.minutes()).timestamp();
    if last.is_some_and(|last| last > old) || !php.exists().await? {
        return Ok(());
    }
    let asked_at = laravel::now().timestamp();
    let status = php_versions::status(connection).await?;
    remember(server.id, &status).await?;
    follow(server.id, &status.site_extensions, asked_at).await
}

/// The server decides when the two differ, such as after a change whose end the panel never heard of.
async fn follow(server_id: u64, sites: &[engine::SiteExtensions], asked_at: Timestamp) -> laravel::Result<()> {
    let has = |id: u64| {
        let known = sites.iter().find(|one| one.site == id);
        let until = known.and_then(|one| Timestamp::from_second(i64::try_from(one.until?).ok()?).ok());
        let on = known.map(|one| one.on).unwrap_or_default();
        ChosenExtensions { on, until }.now()
    };
    let known: Vec<u64> = sites.iter().map(|one| one.site).collect();
    let own = Site::server_id.eq(server_id) & Site::runtime.eq(Runtime::Php);
    let some = Site::query()
        .filter(own & (Site::php_extensions.is_not_null() | Site::id.is_in(known)))
        .get()
        .await?;
    for id in some
        .iter()
        .filter(|site| site.chosen_extensions().on != has(site.id).on)
        .map(|site| site.id)
    {
        db::transaction(async |_| {
            let mut site = Site::query().lock_for_update().find_or_fail(id).await?;
            // A change that ran meanwhile knows better than this answer.
            let newer = SitePhpChange::state.is_in(PhpChangeState::MOVING) | SitePhpChange::updated_at.ge(asked_at);
            let changes = SitePhpChange::query().filter(SitePhpChange::site_id.eq(id) & newer);
            if changes.exists().await? {
                return Ok(());
            }
            let has = Some(has(id)).filter(|has| !has.on.is_empty());
            update!(site {
                php_extensions: has.map(Json)
            })
            .await?;
            tracing::warn!(site_id = id, "the server has other PHP extensions than the panel knew");
            Ok(())
        })
        .await?;
    }
    Ok(())
}

/// Keeps what the server said last.
pub async fn remember(server_id: u64, status: &PhpStatus) -> laravel::Result<()> {
    ServerPhpReport::upsert(
        [row!(ServerPhpReport {
            server_id,
            extensions: Json(ExtensionReport {
                versions: status.extensions.clone(),
                sites: status.site_extensions.clone(),
            }),
            answered_at: laravel::now().timestamp(),
        })],
        [ServerPhpReport::server_id],
        (ServerPhpReport::extensions, ServerPhpReport::answered_at),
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
    /// For how long Xdebug and PCOV are on.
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
        let (Some(add), Some(remove)) = (named(&self.add), named(&self.remove)) else {
            return Ok(Err("Sokmo does not offer one of these extensions.".into()));
        };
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
            let kept = remove
                .lasting()
                .without(PhpExtensions::of(report.failing(site).iter().map(String::as_str)).unwrap_or_default());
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
            return Ok(Err("Choose a time from 5 minutes to 24 hours.".into()));
        }
        let choice = ExtensionChoice { on, minutes };
        Ok(choice.validate().map(|()| choice).map_err(|error| error.to_string()))
    }
}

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

/// What the app asks for and the site lacks, for the line on the site's page.
pub(super) async fn news(site: &Site, asked: &AskedExtensions) -> laravel::Result<Vec<Missing>> {
    let Some(version) = site.php() else {
        return Ok(Vec::new());
    };
    let on = site.chosen_extensions().on;
    // Most apps lack nothing, and then the server's answer does not matter.
    if missing(asked, on, &ExtensionReport::default(), version).is_empty() {
        return Ok(Vec::new());
    }
    Ok(missing(asked, on, &report(site.server_id).await?, version))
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
        let (report, asked) = laravel::task::try_join!(report(site.server_id), Asked::load(site))?;
        let ChosenExtensions { on, until } = site.chosen_extensions();
        let known = report.of(version);
        let says = |list: Option<&Vec<String>>, id: &str| list.is_some_and(|list| list.iter().any(|one| one == id));
        let failing = report.failing(site);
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
                    failing: failing.iter().any(|one| one == extension.id),
                    needed_by,
                    needed_more,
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
