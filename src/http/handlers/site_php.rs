use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::{Value, json};
use sokmo_engine::php::{PhpDates, PhpState, PhpVersion};

use crate::actions::php_leftovers::{self, Leftover};
use crate::actions::php_versions;
use crate::models::{PhpChangeState, PhpLine, Release, Runtime, Site, SitePhpChange, SitePolicy, User};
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
    Ok(redirect!(super::sites::show, &site, "settings"))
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
    #[serde(skip_serializing_if = "Option::is_none")]
    change: Option<Change>,
}

#[derive(Serialize)]
struct Choice {
    version: PhpVersion,
    state: PhpState,
    /// Another site on the server runs it. Otherwise it may have to be installed first.
    installed: bool,
    #[serde(flatten)]
    dates: PhpDates,
}

/// The last change, while it goes on and after it failed. A done one is the version itself.
#[derive(Serialize)]
struct Change {
    from: String,
    to: String,
    state: PhpChangeState,
    log: Vec<PhpLine>,
    error: Option<String>,
    started_at: Timestamp,
    finished_at: Option<Timestamp>,
    /// The version is still on the server, and nothing uses it.
    #[serde(skip_serializing_if = "Option::is_none")]
    leftover: Option<Leftover>,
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
        let change = change.filter(|change| change.state != PhpChangeState::Done);
        let leftover = match &change {
            Some(change) => php_leftovers::shown(site.server_id, change).await?,
            None => None,
        };
        let has = |version: PhpVersion| installed.iter().any(|name| name == version.as_str());
        let live = version;
        let choices = PhpVersion::ALL
            .into_iter()
            .rev()
            .map(|version| Choice {
                version,
                state: version.state(today),
                installed: has(version),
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
            change: change.map(|change| Change {
                from: change.from_version,
                to: change.to_version,
                state: change.state,
                log: change.log.0,
                error: change.error,
                started_at: change.created_at,
                finished_at: change.finished_at,
                leftover,
            }),
        }))
    }
}
