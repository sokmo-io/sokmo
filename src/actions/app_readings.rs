//! Whether the app of a site still fits the site. After each deploy Sokmo reads the repository once,
//! and the site's page compares that with the settings. Nothing changes by itself.

use laravel::db::Json;
use laravel::model::row;
use serde::Serialize;

use crate::actions::environments;
use crate::actions::php_extensions::{self, Missing};
use crate::models::{
    AppFacts, AskedExtension, AskedExtensions, AskedPhp, Deployment, DeploymentStatus, GitHubApp, RefusedPhp, Release,
    Runtime, Site, SiteAppReading, short_sha,
};
use crate::services::github::GitHub;
use crate::services::recognise::{Certainty, Feature, Kind, Project};

/// Reads the app of a release. A release that was read already is not read again.
pub async fn read(github: &GitHub, site: &Site, release: &Release) -> laravel::Result<()> {
    let last = SiteAppReading::first_where(SiteAppReading::site_id.eq(site.id)).await?;
    if last.as_ref().is_some_and(|last| last.release_id == release.id) {
        return Ok(());
    }
    let Some(app) = GitHubApp::first_where(GitHubApp::team_id.eq(site.team_id)).await? else {
        return Ok(());
    };
    let project = github.read_release(&app, site, release).await?;
    // Nothing is known about an app in a folder, or one that a person described by hand.
    if project.kind.value.map(runtime) != Some(site.runtime) {
        SiteAppReading::query()
            .filter(SiteAppReading::site_id.eq(site.id))
            .delete()
            .await?;
        return Ok(());
    }
    let mut had_jobs = None;
    if let Some(last) = last {
        // Jobs that came with a release which never went live are still news.
        let seen = !last.facts.jobs_began
            || Deployment::query()
                .filter(Deployment::release_id.eq(last.release_id) & Deployment::status.eq(DeploymentStatus::Succeeded))
                .exists()
                .await?;
        had_jobs = Some(last.facts.jobs && seen);
    }
    let facts = facts(&project, had_jobs);
    SiteAppReading::upsert(
        [row!(SiteAppReading {
            site_id: site.id,
            release_id: release.id,
            facts: Json(facts),
        })],
        [SiteAppReading::site_id],
        (SiteAppReading::release_id, SiteAppReading::facts),
    )
    .await?;
    Ok(())
}

fn runtime(kind: Kind) -> Runtime {
    match kind {
        Kind::LaravelRust => Runtime::Rust,
        Kind::LaravelGo => Runtime::Go,
        Kind::LaravelPhp => Runtime::Php,
    }
}

/// `had_jobs`: whether the release before had some. `None` when that one was not read.
fn facts(project: &Project, had_jobs: Option<bool>) -> AppFacts {
    // Every new Laravel app names a queue in its example file, so a guess says nothing here.
    let jobs = project.running.iter().any(|running| {
        matches!(running.feature, Feature::Queue | Feature::Horizon) && running.certainty == Certainty::Found
    });
    AppFacts {
        php: project.php.as_ref().map(|php| AskedPhp {
            asked: php.asked.value.clone(),
            suggested: php.suggested.map(|version| version.as_str().to_owned()),
            refused: php
                .choices
                .iter()
                .filter(|choice| !choice.allowed)
                .map(|choice| RefusedPhp {
                    version: choice.version.as_str().to_owned(),
                    blocked_by: choice.blocked_by.clone(),
                })
                .collect(),
            extensions: Some(AskedExtensions {
                list: php
                    .extensions
                    .iter()
                    .map(|one| AskedExtension {
                        name: one.name.clone(),
                        by: one.by.clone(),
                        more: one.more,
                    })
                    .collect(),
                packages: php.locked,
            }),
        }),
        jobs,
        jobs_began: jobs && had_jobs == Some(false),
    }
}

/// What the app asks for and the site does not give it, for the site's page.
#[derive(Serialize)]
pub struct AppNews {
    pub sha: String,
    /// Whether that release is the live one. The newest can have failed for this reason.
    pub live: bool,
    pub php: Option<PhpNews>,
    /// The PHP extensions that it needs and the site does not have.
    pub extensions: Vec<Missing>,
    /// Those that it needs and the site has, but PHP does not load.
    pub failing: Vec<Missing>,
    pub queue: Option<QueueNews>,
}

#[derive(Serialize)]
pub struct PhpNews {
    pub runs: String,
    pub asked: Option<String>,
    pub blocked_by: Option<String>,
    pub suggested: Option<String>,
}

#[derive(Serialize)]
pub struct QueueNews {
    pub workers: i16,
    /// The app runs its jobs at once, so the workers have nothing to do.
    pub sync: bool,
}

/// `newest` is the release of the last deploy or rollback. An older reading says nothing any more.
pub async fn news(site: &Site, newest: Option<u64>) -> laravel::Result<Option<AppNews>> {
    let Some(reading) = SiteAppReading::first_where(SiteAppReading::site_id.eq(site.id)).await? else {
        return Ok(None);
    };
    let live = site.current_release_id == Some(reading.release_id);
    if !live && newest != Some(reading.release_id) {
        return Ok(None);
    }
    let php = site.php_version.as_ref().and_then(|runs| {
        let php = reading.facts.php.as_ref()?;
        let refused = php.refused.iter().find(|refused| refused.version == *runs)?;
        Some(PhpNews {
            runs: runs.clone(),
            asked: php.asked.clone(),
            blocked_by: refused.blocked_by.clone(),
            suggested: php.suggested.clone(),
        })
    });
    let asked = reading.facts.php.as_ref().and_then(|php| php.extensions.as_ref());
    let (extensions, failing) = match asked {
        Some(asked) => php_extensions::news(site, asked).await?,
        None => Default::default(),
    };
    let queue = (live && reading.facts.jobs_began).then(|| QueueNews {
        workers: site.workers,
        sync: environments::plain_value(site, "QUEUE_CONNECTION").as_deref() == Some("sync"),
    });
    if php.is_none() && extensions.is_empty() && failing.is_empty() && queue.is_none() {
        return Ok(None);
    }
    let sha: Option<String> = Release::query()
        .filter(Release::id.eq(reading.release_id))
        .value(Release::sha)
        .await?;
    Ok(sha.map(|sha| AppNews {
        sha: short_sha(&sha).to_owned(),
        live,
        php,
        extensions,
        failing,
        queue,
    }))
}
