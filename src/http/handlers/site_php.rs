use std::collections::BTreeMap;

use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::validation::invalid;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sokmo_engine::php::extensions::Extension;
use sokmo_engine::php::more::PhpMore;
use sokmo_engine::php::settings::{PhpSettings, PhpStart};
use sokmo_engine::php::{PhpDates, PhpState, PhpVersion};

use crate::actions::php_extensions::{self, Ask};
use crate::actions::php_leftovers::{self, Leftover};
use crate::actions::php_versions;
use crate::models::{
    ExtensionReport, LineTone, PhpChangeState, PhpLine, Release, Runtime, Site, SitePhpChange, SitePolicy, SiteStatus,
    User,
};
use crate::services::github::GitHub;

#[laravel::input]
#[validate(authorize(SitePolicy::update, route))]
pub struct NewPhpVersion {
    #[validate(required, max_length(8))]
    pub version: String,
}

/// Which versions the code of the live release accepts, from the repository.
pub async fn index(
    Authenticated(user): Authenticated<User>,
    site: Site,
    github: Inject<GitHub>,
) -> laravel::Result<Json<Value>> {
    user.authorize(SitePolicy::update, &site).await?;
    let release = site.current_release_id.or_abort(404)?;
    let sha: Option<String> = Release::query()
        .filter(Release::id.eq(release))
        .value(Release::sha)
        .await?;
    let php = github
        .accepted_php(site.team_id, &site.repository, &sha.or_abort(404)?)
        .await?;
    let refused: Vec<_> = php
        .iter()
        .flat_map(|php| &php.choices)
        .filter(|choice| !choice.allowed)
        .map(|choice| json!({ "version": choice.version, "blocked_by": choice.blocked_by }))
        .collect();
    Ok(Json(json!({ "refused": refused })))
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    site: Site,
    Valid(input): Valid<NewPhpVersion>,
) -> laravel::Result<Redirect> {
    Box::pin(php_versions::change(&user, &site, &input.version)).await?;
    Ok(redirect!(super::sites::show, &site, "php"))
}

/// When its processes run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum Start {
    Ready,
    Needed,
}

/// Only what differs from Sokmo's defaults. The rest is left out and follows them.
#[laravel::input]
#[validate(authorize(SitePolicy::update, route))]
pub struct NewPhpSettings {
    #[validate(between(32, 2048))]
    pub memory: Option<u16>,
    #[validate(between(1, 64))]
    pub processes: Option<u8>,
    pub start: Option<Start>,
    #[validate(between(1, 2048))]
    pub upload: Option<u16>,
    #[validate(between(5, 3600))]
    pub seconds: Option<u16>,
    #[validate(between(100, 100_000))]
    pub fields: Option<u32>,
    #[validate(between(32, 4096))]
    pub max_memory: Option<u16>,
    #[validate(between(128, 4096))]
    pub job_memory: Option<u16>,
    pub block_commands: Option<bool>,
    /// By the names of PHP. The engine has the list of them, with their ranges.
    pub more: Option<BTreeMap<String, u32>>,
}

pub async fn choose(
    Authenticated(user): Authenticated<User>,
    site: Site,
    Valid(input): Valid<NewPhpSettings>,
) -> laravel::Result<Redirect> {
    let Ok(more) = PhpMore::try_from(input.more.unwrap_or_default()) else {
        invalid!(more => "Sokmo does not offer one of these PHP settings.");
    };
    let settings = PhpSettings {
        memory: input.memory,
        processes: input.processes,
        start: input.start.map(|start| match start {
            Start::Ready => PhpStart::Ready,
            Start::Needed => PhpStart::Needed,
        }),
        upload: input.upload,
        seconds: input.seconds,
        fields: input.fields,
        max_memory: input.max_memory,
        job_memory: input.job_memory,
        block_commands: input.block_commands.unwrap_or_default(),
        more,
    };
    Box::pin(php_versions::choose(&user, &site, settings)).await?;
    Ok(redirect!(super::sites::show, &site, "php"))
}

/// What comes and what goes. The others stay, also those that somebody else added a moment ago.
#[laravel::input]
#[validate(authorize(SitePolicy::update, route))]
pub struct NewPhpExtensions {
    #[validate(max_items(55), each(max_length(32)))]
    pub add: Option<Vec<String>>,
    #[validate(max_items(55), each(max_length(32)))]
    pub remove: Option<Vec<String>>,
    /// Those that PHP does not load: their newest packages are installed and tried.
    #[validate(max_items(55), each(max_length(32)))]
    pub again: Option<Vec<String>>,
    /// For Xdebug and PCOV, which end by themselves. Alone, a new time for the ones that are on.
    #[validate(between(5, 1440))]
    pub minutes: Option<u32>,
}

pub async fn extend(
    Authenticated(user): Authenticated<User>,
    site: Site,
    Valid(input): Valid<NewPhpExtensions>,
) -> laravel::Result<Redirect> {
    let ask = Ask {
        add: input.add.unwrap_or_default(),
        remove: input.remove.unwrap_or_default(),
        again: input.again.unwrap_or_default(),
        minutes: input.minutes,
    };
    Box::pin(php_versions::extend(&user, &site, &ask)).await?;
    Ok(redirect!(super::sites::show, &site, "php"))
}

/// The PHP version of a site and what it can change to.
#[derive(Serialize)]
pub struct SitePhp {
    version: PhpVersion,
    state: PhpState,
    /// The newest first, without the ones that get no fixes any more.
    choices: Vec<Choice>,
    /// Why the version cannot change now.
    #[serde(skip_serializing_if = "Option::is_none")]
    problem: Option<String>,
    /// The version that built the live release, when it is another one.
    #[serde(skip_serializing_if = "Option::is_none")]
    built_for: Option<String>,
    /// What is still wrong after a retry of an extension that worked.
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    change: Option<Change>,
}

#[derive(Serialize)]
struct Choice {
    version: PhpVersion,
    state: PhpState,
    /// Another site on the server runs it. Otherwise it may have to be installed first.
    installed: bool,
    /// Extensions of the site that the server cannot give to this version.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    lacks: Vec<&'static str>,
    #[serde(flatten)]
    dates: PhpDates,
}

/// The last change, while it goes on and after it failed. A done one is the version itself.
#[derive(Serialize)]
struct Change {
    from: String,
    to: String,
    /// Whether the settings change, and not the version.
    settings: bool,
    /// Set when extensions change, and not the version.
    #[serde(skip_serializing_if = "Option::is_none")]
    extensions: Option<Changed>,
    state: PhpChangeState,
    log: Vec<PhpLine>,
    error: Option<String>,
    started_at: Timestamp,
    finished_at: Option<Timestamp>,
    /// The version is still on the server, and nothing uses it.
    #[serde(skip_serializing_if = "Option::is_none")]
    leftover: Option<Leftover>,
}

/// By the names that Composer has for them.
#[derive(Serialize)]
struct Changed {
    added: Vec<&'static str>,
    removed: Vec<&'static str>,
    /// The site has them, and they were installed and tried again.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    again: Vec<&'static str>,
    /// The ones that only got a later end.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    longer: Vec<&'static str>,
}

impl SitePhp {
    /// `None` for a site that is not Laravel PHP.
    pub async fn load(site: &Site) -> laravel::Result<Value> {
        Ok(json!(Self::of(site).await?))
    }

    async fn of(site: &Site) -> laravel::Result<Option<Self>> {
        let Some(version) = site.php().filter(|_| site.runtime == Runtime::Php) else {
            return Ok(None);
        };
        let today = php_versions::today();
        let (installed, change, built_with) = laravel::task::try_join!(
            php_versions::installed(site.server_id),
            SitePhpChange::latest(site.id),
            php_versions::built_with(site),
        )?;
        // The last line of the log, while the site is still down. Later it can have another reason.
        let note = change
            .as_ref()
            .filter(|change| change.readable())
            .filter(|change| change.state == PhpChangeState::Done && site.status == SiteStatus::Down)
            .filter(|change| change.finished_at.is_some_and(|at| at.plus(1.days()).is_future()))
            .and_then(|change| change.log.last().filter(|line| line.tone == LineTone::Bad))
            .map(|line| line.text.clone());
        let change = change
            .filter(|change| change.unknown_open() || (change.readable() && change.state != PhpChangeState::Done));
        let leftover = match &change {
            Some(change) => php_leftovers::shown(site.server_id, change).await?,
            None => None,
        };
        let extensions = site.chosen_extensions().on;
        let report = match extensions.is_empty() {
            true => ExtensionReport::default(),
            false => php_extensions::report(site.server_id).await?,
        };
        let called = |extension: &Extension| extension.called();
        let has = |version: PhpVersion| installed.iter().any(|name| name == version.as_str());
        let live = version;
        let choices = PhpVersion::ALL
            .into_iter()
            .rev()
            .map(|version| Choice {
                version,
                state: version.state(today),
                installed: has(version),
                lacks: match version == live {
                    true => Vec::new(),
                    false => report.lacking(extensions, version).into_iter().map(called).collect(),
                },
                dates: version.dates(),
            })
            .filter(|choice| choice.state != PhpState::Ended || choice.version == live)
            .collect();
        Ok(Some(Self {
            version,
            state: version.state(today),
            choices,
            problem: php_versions::cannot_change(&site.server, site),
            built_for: built_with.filter(|built| built != version.as_str()),
            note,
            change: change.map(|change| Change {
                // First, because the others move out of the change.
                extensions: change.extensions().map(|(added, removed)| Changed {
                    added: added.iter().map(called).collect(),
                    removed: removed.iter().map(called).collect(),
                    again: change.again().iter().map(called).collect(),
                    longer: change.longer().iter().map(called).collect(),
                }),
                state: if change.unknown_open() {
                    PhpChangeState::Unknown
                } else {
                    change.state
                },
                from: change.from_version,
                to: change.to_version,
                settings: change.to_settings.is_some(),
                log: change.log.0,
                error: change.error,
                started_at: change.created_at,
                finished_at: change.finished_at,
                leftover,
            }),
        }))
    }
}
