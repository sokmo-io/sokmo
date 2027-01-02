use laravel::str::Uuid;
use std::collections::{HashMap, HashSet};
use std::slice::from_mut;

use laravel::db;
use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::time::{Dates, Timestamp};
use serde::{Deserialize, Serialize};
use sokmo_engine::php::extensions::Extension;

use crate::actions::deploy_news::failed_after_live_step;
use crate::actions::deployments::{BEFORE_LIVE, rollback_target};
use crate::actions::failed_builds;
use crate::http::deploy_changes::DeployChanges;
use crate::http::handlers::deployment_builds::DeploymentBuild;
use crate::http::resources::{DeploymentWait, ProjectRef, SiteDetail, failed_after_live_steps};
use crate::models::{
    Deployment, DeploymentPolicy, DeploymentStatus, DeploymentStep, OUT_OF_REACH, Project, Runtime, Site, SiteBuild,
    SitePolicy, StepStatus, Team, Trigger, User, oldest_of,
};
use crate::services::{deploy_errors, step_log};

#[derive(Serialize)]
struct DeploymentDetail {
    #[serde(skip_serializing_if = "Option::is_none")]
    wait: Option<DeploymentWait>,
    release_id: u64,
    previous_release_id: Option<u64>,
    id: Uuid,
    status: DeploymentStatus,
    cause: Option<String>,
    findings: Option<laravel::db::Json<Vec<sokmo_engine::Finding>>>,
    restored_healthy: Option<bool>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    reached: bool,
    build_stopped: bool,
    trigger: Trigger,
    actor: String,
    sha: String,
    full_sha: String,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    started_at: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    finished_at: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    previous_sha: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    built_with: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    branch: Option<String>,
    created_at: Timestamp,
}

const PER_PAGE: u64 = 25;

#[laravel::query]
pub struct Filters {
    site: Option<Uuid>,
    result: Option<ResultFilter>,
    project: Option<Uuid>,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ResultFilter {
    Running,
    Failed,
    RolledBack,
    Succeeded,
}

impl ResultFilter {
    fn finished_status(self) -> Option<DeploymentStatus> {
        match self {
            Self::Running => None,
            Self::Failed => Some(DeploymentStatus::Failed),
            Self::RolledBack => Some(DeploymentStatus::RolledBack),
            Self::Succeeded => Some(DeploymentStatus::Succeeded),
        }
    }
}

/// The filters the list was made with: an unknown site or result is left out, so the page never
/// names a filter that did nothing.
#[derive(Serialize)]
struct AppliedFilters {
    site: Option<Uuid>,
    result: Option<ResultFilter>,
}

/// Up to this many sites go along with the page. With more, the filter reads them from `/search`.
const FEW_SITES: usize = 10;

/// A site in the filter.
#[derive(Deserialize, Serialize)]
struct SiteOption {
    runtime: Runtime,
    id: Uuid,
    name: String,
    domain: String,
}

impl From<&Site> for SiteOption {
    fn from(site: &Site) -> Self {
        Self {
            runtime: site.runtime,
            id: site.public_id,
            name: site.name.clone(),
            domain: site.domain.clone(),
        }
    }
}

#[derive(Serialize)]
struct ListedDeployment {
    id: Uuid,
    site: ListedSite,
    full_sha: String,
    sha: String,
    message: String,
    trigger: Trigger,
    actor: String,
    status: DeploymentStatus,
    restored_healthy: Option<bool>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    build_stopped: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    failed_after_live_step: Option<i16>,
    /// The site serves this deploy's release now.
    serving: bool,
    started_at: Option<Timestamp>,
    duration_ms: Option<i64>,
    created_at: Timestamp,
}

#[derive(Serialize)]
struct ListedSite {
    id: Uuid,
    name: String,
    domain: String,
    branch: String,
    repository: String,
    runtime: Runtime,
    #[serde(skip_serializing_if = "Option::is_none")]
    favicon_url: Option<String>,
}

/// Why a deploy did not succeed, for the page's "Cause" box...
#[derive(Serialize)]
struct Cause {
    error_line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
    summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    migration_failure: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
    /// The PHP extensions that the release needed and the site did not have.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    extensions: Vec<LackedExtension>,
    /// The command before going live failed, and the database has the migrations of this release already.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    migrated: bool,
}

#[derive(Serialize)]
struct LackedExtension {
    /// `None` when Sokmo does not offer it.
    id: Option<&'static str>,
    name: String,
    /// The site has it by now.
    on: bool,
}

/// How far back it looks for them. The page of a running deploy asks every 2 seconds.
const TYPICAL_DEPLOYS: i64 = 30;
/// How many of a step's past successful runs give its typical time, and how few are too few.
const TYPICAL_RUNS: i64 = 10;
const TYPICAL_RUNS_MIN: usize = 3;

/// A step as the deployment page and the site page's timeline show it.
#[derive(db::FromRow, Serialize)]
pub(crate) struct StepRow {
    position: i16,
    key: String,
    label: String,
    command: String,
    status: StepStatus,
    /// `null` until the step starts, and for skipped steps.
    started_at: Option<Timestamp>,
    /// `null` until the step ends.
    finished_at: Option<Timestamp>,
    duration_ms: Option<i32>,
    /// The median of the site's last 10 successful runs of this step (other deploys), or `null`
    /// with fewer than 3.
    typical_duration_ms: Option<i64>,
}

#[derive(Serialize)]
struct LogLine {
    /// The line number in this snapshot, from 1.
    n: usize,
    /// When the line was written, as an ISO 8601 timestamp...
    t: Timestamp,
    msg: String,
    /// The step the line belongs to.
    step_key: String,
    kind: LogKind,
}

#[derive(db::FromRow)]
struct PastRun {
    key: String,
    duration_ms: i32,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum LogKind {
    Info,
    Warn,
    Err,
    Ok,
}

fn asks_only(request: &Request, component: &str, prop: &str) -> bool {
    request.header("x-inertia").is_some()
        && request.header("x-inertia-partial-component") == Some(component)
        && request.header("x-inertia-partial-data") == Some(prop)
}

pub async fn index(
    Authenticated(user): Authenticated<User>,
    Query(filters): Query<Filters>,
    request: Request,
) -> laravel::Result<Page> {
    let team = Team::current(&user).await?;
    let (site, project) = scope(team.id, &filters).await?;
    let poll = asks_only(&request, "Deployments/Index", "deploy_news");
    let (deploy_version, sites, many_sites) = site_options(team.id, project.as_ref(), site.as_ref(), poll).await?;
    if poll {
        return Ok(inertia::render(
            "Deployments/Index",
            props! { deploy_news => deploy_version },
        ));
    }
    let deployments = match &site {
        Some(site) => Deployment::query().filter(Deployment::site_id.eq(site.id)),
        None => Deployment::in_project(team.id, project.as_ref().map(|project| project.id)),
    };

    // Their own group. Read before the finished ones: a deploy that ends in between shows twice until the next
    // poll, instead of not at all.
    let mut active = Vec::new();
    if matches!(filters.result, None | Some(ResultFilter::Running)) {
        active = Box::pin(
            deployments
                .clone()
                .filter(Deployment::active())
                .with((Deployment::site.with(Site::favicon_version), Deployment::release))
                .order_by(Deployment::created_at.desc())
                .order_by(Deployment::id.desc())
                .get(),
        )
        .await?;
        active.sort_by_key(|deployment| deployment.status == DeploymentStatus::Queued);
    }

    let finished = match filters.result {
        None => Some(deployments.filter(!Deployment::active())),
        // A build that somebody stopped is not a failure.
        Some(result) => result
            .finished_status()
            .map(|status| deployments.filter(Deployment::status.eq(status) & Deployment::build_stopped.eq(false))),
    };
    let (mut newer_page, mut older_page) = (None, None);
    let finished = match finished {
        Some(finished) => {
            let page = Box::pin(
                finished
                    .with((Deployment::site.with(Site::favicon_version), Deployment::release))
                    .order_by(Deployment::created_at.desc())
                    .order_by(Deployment::id.desc())
                    .cursor_paginate(PER_PAGE)
                    .into_future(),
            )
            .await?
            .with_query_string();
            (newer_page, older_page) = (page.previous_page_url(), page.next_page_url());
            page.into_items()
        }
        None => Vec::new(),
    };
    if newer_page.is_some() {
        active.clear();
    }
    let failed_builds = if newer_page.is_none() && matches!(filters.result, None | Some(ResultFilter::Failed)) {
        let project = project.as_ref().map(|project| project.id);
        failed_builds::open(team.id, project, site.as_ref().map(|site| site.id)).await?
    } else {
        Vec::new()
    };

    let active: Vec<_> = active
        .iter()
        .map(|deployment| ListedDeployment::new(deployment, false, None))
        .collect();
    let finished = listed_deployments(&finished).await?;

    head::merge(Head::new().title("Deployments"));

    Ok(inertia::render(
        "Deployments/Index",
        props! {
            deploy_version,
            active,
            failed_builds,
            deployments => finished,
            newer_page,
            older_page,
            project => project.as_ref().map(ProjectRef::from),
            sites,
            many_sites,
            site => site.as_ref().map(SiteOption::from),
            filters => AppliedFilters {
                site: site.map(|site| site.public_id),
                result: filters.result,
            },
        },
    ))
}

async fn scope(team_id: u64, filters: &Filters) -> laravel::Result<(Option<Site>, Option<Project>)> {
    let site = match filters.site {
        Some(id) => {
            Site::query()
                .filter(Site::team_id.eq(team_id) & Site::public_id.eq(id))
                .first()
                .await?
        }
        None => None,
    };
    // A project the site is not in would leave an empty list, so the site wins.
    let project = Project::chosen(team_id, filters.project)
        .await?
        .filter(|project| site.as_ref().is_none_or(|site| site.project_id == project.id));
    Ok((site, project))
}

/// Read the version before the list so a push between the two reads is seen on the next poll.
/// The index gives one deploy per site, however long its history. Only the page needs the picker.
async fn site_options(
    team_id: u64,
    project: Option<&Project>,
    site: Option<&Site>,
    poll: bool,
) -> laravel::Result<(String, Vec<SiteOption>, bool)> {
    let team = i64::try_from(team_id)?;
    let project = project.map(|project| project.id.cast_signed());
    let chosen = site.map(|site| site.id.cast_signed());
    let limit = if poll { 0 } else { i64::try_from(FEW_SITES)? + 1 };
    let (version, db::Json(mut sites)) = db::query!(
        "WITH choices AS (
            SELECT id, public_id, name, domain, runtime, current_release_id FROM sites
            WHERE team_id = {team} AND ({project}::bigint IS NULL OR project_id = {project})
         )
         SELECT coalesce(bit_xor(hashtextextended(
                    ROW(s.id, s.current_release_id, d.id, d.status, f.github_run_id, f.github_run_attempt)::text, 0
                )), 0)::text,
                (SELECT coalesce(jsonb_agg(picker ORDER BY domain), '[]'::jsonb) FROM (
                    SELECT public_id AS id, name, domain, runtime FROM choices ORDER BY domain LIMIT {limit}
                ) picker)
         FROM choices s
         LEFT JOIN LATERAL (
            SELECT id, status FROM deployments WHERE site_id = s.id ORDER BY created_at DESC, id DESC LIMIT 1
         ) d ON true
         LEFT JOIN failed_builds f ON f.site_id = s.id
         WHERE {chosen}::bigint IS NULL OR s.id = {chosen}"
    )
    .select_one_as::<(String, db::Json<Vec<SiteOption>>)>()
    .await?
    .or_abort(500)?;
    let many_sites = sites.len() > FEW_SITES;
    if many_sites {
        sites.clear();
    }
    if let Some(site) = site
        && !many_sites
        && !sites.iter().any(|option| option.id == site.public_id)
    {
        sites.push(SiteOption::from(site));
    }

    Ok((version, sites, many_sites))
}

async fn listed_deployments(finished: &[Deployment]) -> laravel::Result<Vec<ListedDeployment>> {
    let serving = serving_deployments(finished).await?;
    let warnings = failed_after_live_steps(finished).await?;
    Ok(finished
        .iter()
        .map(|deploy| ListedDeployment::new(deploy, serving.contains(&deploy.id), warnings.get(&deploy.id).copied()))
        .collect())
}

/// Which of these deploys put their site's current release in place. A failed deploy counts: its
/// release can still be the one `current` points to.
pub(super) async fn serving_deployments(deployments: &[Deployment]) -> laravel::Result<HashSet<u64>> {
    let sites: HashSet<i64> = deployments
        .iter()
        .map(|deployment| deployment.site_id.cast_signed())
        .collect();
    if sites.is_empty() {
        return Ok(HashSet::new());
    }

    let serving: Vec<(i64,)> = db::query!(
        "SELECT live.id FROM sites
         CROSS JOIN LATERAL (
            SELECT id FROM deployments
            WHERE site_id = sites.id AND release_id = sites.current_release_id AND status IN ('succeeded', 'failed')
            ORDER BY created_at DESC, id DESC LIMIT 1
         ) AS live
         WHERE sites.id IN ({...sites})"
    )
    .select_as()
    .await?;
    Ok(serving.into_iter().map(|(id,)| id.cast_unsigned()).collect())
}

pub async fn show(
    Authenticated(user): Authenticated<User>,
    mut deployment: Deployment,
    request: Request,
) -> laravel::Result<Page> {
    if let Some(page) = super::team_switches::offer(&user, deployment.team_id, &request).await? {
        return Ok(page);
    }
    user.authorize(DeploymentPolicy::view, &deployment).await?;
    if asks_only(&request, "Deployments/Show", "release_news") {
        let release_news = DeployChanges::news(&deployment).await?;
        return Ok(inertia::render("Deployments/Show", props! { release_news }));
    }

    deployment
        .load((
            Deployment::site.with(SiteDetail::relations()),
            Deployment::release,
            Deployment::previous_release,
        ))
        .await?;
    Site::load_latest_check(from_mut(&mut deployment.site)).await?;

    let steps = redacted_steps(&deployment, &deployment.site).await?;
    let log = log(&deployment, &steps);
    let cause = cause(&deployment, &steps, &log);
    let warnings = warnings(&deployment, &steps);
    let build = SiteBuild::of(deployment.id).await?;
    let wait = DeploymentWait::load(&deployment, build.as_ref()).await;
    let build = Box::pin(DeploymentBuild::load(&user, &deployment, build)).await?;
    let deploy_site = deployment.site.clone();
    // What can help now depends on the site, and only its newest deploy still says something about it.
    let newest = oldest_of(Deployment::query(), Deployment::site_id, deployment.site_id)
        .filter(Deployment::id.gt(deployment.id))
        .value(Deployment::id)
        .await?
        .is_none();
    let failed = newest && cause.is_some();
    let changes = Box::pin(DeployChanges::load(&deployment, &deploy_site, &steps, newest)).await?;
    let live = changes.as_ref().is_some_and(DeployChanges::is_live);
    let rollback_sha = if failed || live {
        let target = rollback_target(&deploy_site).await?;
        target.map(|release| release.short_sha().to_owned())
    } else {
        None
    };
    let env_keys = if failed {
        deploy_site.environment_keys()
    } else {
        Vec::new()
    };
    let site = SiteDetail::load(&deployment.site).await?;
    let steps = step_rows(&deployment, steps.into_iter().map(StepRow::from).collect()).await?;

    head::merge(Head::new().title(format!("Deploy {} · {}", deployment.release.short_sha(), site.name)));

    Ok(inertia::render(
        "Deployments/Show",
        props! {
            deployment => DeploymentDetail::new(deployment, wait),
            site,
            steps,
            log,
            newest,
            rollback_sha,
            env_keys,
            changes,
            build,
            warnings,
            can_deploy => inertia::lazy(async move || user.can(SitePolicy::deploy, &*deploy_site).await),
            if let Some(cause) = cause {
                cause,
            }
        },
    ))
}

/// Send a snapshot: a running step can replace output and a failure can reveal earlier diagnostics.
fn log(deployment: &Deployment, steps: &[DeploymentStep]) -> Vec<LogLine> {
    let Some(started_at) = deployment.started_at else {
        return Vec::new();
    };

    let mut lines = Vec::new();
    let mut elapsed_ms: i64 = 0;

    let began = |step: &&DeploymentStep| match step.status {
        StepStatus::Pending => false,
        StepStatus::Unknown => step.started_at.is_some(),
        _ => true,
    };
    for step in steps.iter().filter(began) {
        let (start, end) = step_clock(
            started_at,
            elapsed_ms,
            step.started_at,
            step.finished_at,
            step.duration_ms,
        );
        let duration_ms = i64::from(step.duration_ms.unwrap_or_default());
        elapsed_ms += duration_ms;
        let mut push = |t: Timestamp, msg: String, kind: LogKind| {
            lines.push(LogLine {
                n: lines.len() + 1,
                t,
                msg,
                step_key: step.key.clone(),
                kind,
            });
        };

        // The step at which somebody stopped the build has a log like any other.
        let stopped = deployment.build_stopped && step.started_at.is_some();
        if step.status == StepStatus::Skipped && !stopped {
            let stayed = matches!(deployment.cause.as_deref(), Some("server" | OUT_OF_REACH));
            // The step is saved a moment before the deploy ends, so a deploy that still runs counts too.
            let went_well = !deployment.went_wrong() && steps.iter().all(|step| step.status != StepStatus::Failed);
            let not_needed = step.key == "rollback" && went_well && !stayed;
            let kind = if not_needed { LogKind::Info } else { LogKind::Warn };
            push(start, format!("{}: skipped", step.label), kind);
            // A trial that the server could not run began, and says why it was left out.
            if (step.key == "rollback" && stayed) || step.started_at.is_some() {
                push(start, step_log::plain_output(step.output.trim()), LogKind::Warn);
            }
            continue;
        }

        // A step that failed before it ran anything (no GitHub App, say) has no command to show.
        if !step.command.trim().is_empty() {
            push(start, format!("$ {}", step.command), LogKind::Info);
        }
        for (line, kind) in output_lines(step.status, &step.output, &step.command) {
            push(start, line.to_owned(), kind);
        }

        match step.status {
            StepStatus::Ok => push(
                end,
                format!("{} done in {:.1}s", step.label, duration_ms as f64 / 1000.0),
                LogKind::Ok,
            ),
            StepStatus::Failed => push(end, format!("{} failed", step.label), LogKind::Warn),
            StepStatus::Skipped => push(end, format!("{} stopped", step.label), LogKind::Warn),
            _ => {}
        }
    }

    lines
}

fn output_lines<'a>(status: StepStatus, output: &'a str, command: &'a str) -> impl Iterator<Item = (&'a str, LogKind)> {
    // Without boundaries an older log may include errors from a successful migration.
    let ambiguous = (command.contains("artisan optimize") || command.contains("artisan storage:link"))
        && !output.lines().any(|line| line == sokmo_engine::step::NEXT_COMMAND);
    step_log::lines(output)
        .filter(|(line, _)| !line.trim().is_empty())
        .map(move |(line, last)| {
            let line = line.trim_end_matches(['\r', '\n']);
            let kind = if status == StepStatus::Failed && !ambiguous && last && deploy_errors::is_error(line) {
                LogKind::Err
            } else {
                LogKind::Info
            };
            (line, kind)
        })
}

/// Fall back to elapsed durations for deployments recorded before steps had timestamps.
fn step_clock(
    deploy_started_at: Timestamp,
    elapsed_ms: i64,
    started_at: Option<Timestamp>,
    finished_at: Option<Timestamp>,
    duration_ms: Option<i32>,
) -> (Timestamp, Timestamp) {
    let start = started_at.unwrap_or_else(|| deploy_started_at.plus(elapsed_ms.milliseconds()));
    let end = finished_at.unwrap_or_else(|| start.plus(i64::from(duration_ms.unwrap_or_default()).milliseconds()));
    (start, end)
}

// Older deployments may include values that were previously considered harmless.
async fn redacted_steps(deployment: &Deployment, site: &Site) -> laravel::Result<Vec<DeploymentStep>> {
    let mut steps = deployment.steps().order_by(DeploymentStep::position).get().await?;
    let redactor = crate::support::redact::Redactor::for_deploy(site, deployment);
    for step in &mut steps {
        step.output = redactor.redact(&step.output);
    }
    Ok(steps)
}

/// The site timeline never needs to fetch or redact the deployment's log.
pub(crate) async fn step_timeline(deployment: &Deployment) -> laravel::Result<Vec<StepRow>> {
    let id = i64::try_from(deployment.id)?;
    let steps = db::query!(
        "SELECT position, key, label, command, status, started_at, finished_at, duration_ms,
                NULL::bigint AS typical_duration_ms
         FROM deployment_steps WHERE deployment_id = {id} ORDER BY position"
    )
    .select_as()
    .await?;
    step_rows(deployment, steps).await
}

impl From<DeploymentStep> for StepRow {
    fn from(step: DeploymentStep) -> Self {
        Self {
            position: step.position,
            key: step.key,
            label: step.label,
            command: step.command,
            status: step.status,
            started_at: step.started_at,
            finished_at: step.finished_at,
            duration_ms: step.duration_ms,
            typical_duration_ms: None,
        }
    }
}

async fn step_rows(deployment: &Deployment, mut steps: Vec<StepRow>) -> laravel::Result<Vec<StepRow>> {
    let typical = typical_durations(deployment, &steps).await?;
    let mut elapsed_ms = 0;
    for step in &mut steps {
        step.typical_duration_ms = typical.get(&step.key).copied();
        let Some(started) = deployment.started_at else { continue };
        if matches!(
            step.status,
            StepStatus::Pending | StepStatus::Skipped | StepStatus::Unknown
        ) {
            continue;
        }

        let (start, end) = step_clock(started, elapsed_ms, step.started_at, step.finished_at, step.duration_ms);
        elapsed_ms += i64::from(step.duration_ms.unwrap_or_default());
        step.started_at = Some(start);
        step.finished_at = (step.status != StepStatus::Running).then_some(end);
    }
    Ok(steps)
}

/// The median time of each step key over the site's last [`TYPICAL_RUNS`] successful runs of it
/// in its last [`TYPICAL_DEPLOYS`] other deploys, in one query for all keys. Keys with fewer than [`TYPICAL_RUNS_MIN`] runs are
/// left out.
async fn typical_durations(deployment: &Deployment, steps: &[StepRow]) -> laravel::Result<HashMap<String, i64>> {
    let keys: Vec<&str> = steps.iter().map(|step| step.key.as_str()).collect();
    if keys.is_empty() {
        return Ok(HashMap::new());
    }
    let site_id = i64::try_from(deployment.site_id).unwrap_or(i64::MAX);
    let deployment_id = i64::try_from(deployment.id).unwrap_or(i64::MAX);
    let (limit, deploys) = (TYPICAL_RUNS, TYPICAL_DEPLOYS);

    let runs: Vec<PastRun> = db::query!(
        "SELECT key, duration_ms FROM (
            SELECT deployment_steps.key, deployment_steps.duration_ms,
                ROW_NUMBER() OVER (
                    PARTITION BY deployment_steps.key
                    ORDER BY deployment_steps.deployment_id DESC, deployment_steps.id DESC
                ) AS run
            FROM (
                SELECT id FROM deployments WHERE site_id = {site_id} AND id <> {deployment_id}
                ORDER BY created_at DESC, id DESC LIMIT {deploys}
            ) AS last
            JOIN deployment_steps ON deployment_steps.deployment_id = last.id
            WHERE deployment_steps.status = 'ok'
                AND deployment_steps.duration_ms IS NOT NULL
                AND deployment_steps.key IN ({...keys})
        ) AS recent
        WHERE run <= {limit}"
    )
    .select_as()
    .await?;

    let mut by_key: HashMap<String, Vec<i64>> = HashMap::new();
    for run in runs {
        by_key.entry(run.key).or_default().push(i64::from(run.duration_ms));
    }

    Ok(by_key
        .into_iter()
        .filter(|(_, durations)| durations.len() >= TYPICAL_RUNS_MIN)
        .map(|(key, mut durations)| (key, median(&mut durations)))
        .collect())
}

/// The middle value, or the mean of the two middle values, rounded down.
fn median(values: &mut [i64]) -> i64 {
    values.sort_unstable();
    let middle = values.len() / 2;

    if values.len().is_multiple_of(2) {
        (values[middle - 1] + values[middle]) / 2
    } else {
        values[middle]
    }
}

/// What went wrong after visitors got the release.
fn warnings(deployment: &Deployment, steps: &[DeploymentStep]) -> Vec<&'static str> {
    if failed_after_live_step(deployment, steps).is_some() {
        vec!["The command after going live failed. The release went live. The log says why."]
    } else {
        Vec::new()
    }
}

/// The first diagnostic in the failed step, numbered after redaction and blank line removal.
fn cause(deployment: &Deployment, steps: &[DeploymentStep], log: &[LogLine]) -> Option<Cause> {
    if !matches!(
        deployment.status,
        DeploymentStatus::Failed | DeploymentStatus::RolledBack
    ) || deployment.build_stopped
    {
        return None;
    }

    let step = steps.iter().find(|step| step.status == StepStatus::Failed)?;

    let error = log
        .iter()
        .find(|line| line.step_key == step.key && matches!(line.kind, LogKind::Err));
    let migration_failure = (step.key == "migrate")
        .then(|| sokmo_engine::deploy::migration_failure(&step.command))
        .flatten();
    let (message, detail) = failure_text(&step.output, error.map(|line| line.msg.trim()), migration_failure);
    let has = deployment.site.chosen_extensions().on;
    let lacked = |name: String| {
        let known = Extension::of_composer(&name).filter(|known| known.offered());
        LackedExtension {
            id: known.map(|known| known.id),
            on: known.is_some_and(|known| has.contains(known.id)),
            name: known.map_or(name, |known| known.called().to_owned()),
        }
    };
    let extensions = deploy_errors::extensions(detail.or(message).unwrap_or_default())
        .into_iter()
        .map(lacked)
        .collect();

    // Laravel says `Nothing to migrate.` when there was none.
    let ran = |step: &DeploymentStep| step.key == "migrate" && step.output.contains("Running migrations.");
    Some(Cause {
        error_line: error.map(|line| line.n),
        message: message.map(str::to_owned),
        migrated: step.key == BEFORE_LIVE.0 && steps.iter().any(ran),
        summary: format!("{} failed", step.label),
        migration_failure,
        detail: detail.map(str::to_owned),
        extensions,
    })
}

fn failure_text<'a>(
    output: &'a str,
    diagnostic: Option<&'a str>,
    migration_failure: Option<&str>,
) -> (Option<&'a str>, Option<&'a str>) {
    let last = step_log::last_line(output);
    let message = last.and_then(step_log::explanation);
    let detail = diagnostic.or_else(|| match (message, migration_failure) {
        // Older deployments saved the explanation as an unmarked last line.
        (None, _) => last,
        (Some(text), Some(_)) => Some(text.split_once(" Error: ")?.1),
        _ => None,
    });
    (message, detail)
}

impl ListedDeployment {
    fn new(deployment: &Deployment, serving: bool, failed_after_live_step: Option<i16>) -> Self {
        let site = &deployment.site;
        Self {
            id: deployment.public_id,
            site: ListedSite {
                id: site.public_id,
                name: site.name.clone(),
                domain: site.domain.clone(),
                branch: site.branch.clone(),
                repository: site.repository.clone(),
                runtime: site.runtime,
                favicon_url: site.favicon_url(),
            },
            full_sha: deployment.release.sha.clone(),
            sha: deployment.release.short_sha().to_owned(),
            message: deployment.release.message.clone(),
            trigger: deployment.trigger,
            actor: deployment.actor.clone(),
            status: deployment.status,
            restored_healthy: deployment.restored_healthy,
            build_stopped: deployment.build_stopped,
            failed_after_live_step,
            serving,
            started_at: deployment.started_at,
            duration_ms: deployment.duration_ms(),
            created_at: deployment.created_at,
        }
    }
}

impl DeploymentDetail {
    fn new(deployment: Deployment, wait: Option<DeploymentWait>) -> Self {
        Self {
            wait,
            release_id: deployment.release_id,
            previous_release_id: deployment.previous_release_id,
            id: deployment.public_id,
            duration_ms: deployment.duration_ms(),
            previous_sha: deployment.previous_release.as_ref().map(|release| release.sha.clone()),
            built_with: deployment.release.built_with.clone(),
            branch: deployment.release.branch.clone(),
            full_sha: deployment.release.sha.clone(),
            sha: deployment.release.short_sha().to_owned(),
            message: deployment.release.message.clone(),
            status: deployment.status,
            cause: deployment.cause,
            findings: deployment.findings,
            restored_healthy: deployment.restored_healthy,
            reached: deployment.reached_at.is_some(),
            build_stopped: deployment.build_stopped,
            trigger: deployment.trigger,
            actor: deployment.actor,
            started_at: deployment.started_at,
            finished_at: deployment.finished_at,
            created_at: deployment.created_at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{LogKind, StepStatus, median, output_lines};

    fn errors(output: &str) -> Vec<&str> {
        output_lines(StepStatus::Failed, output, "")
            .filter_map(|(line, kind)| matches!(kind, LogKind::Err).then_some(line.trim()))
            .collect()
    }

    #[test]
    fn only_the_diagnostics_of_a_failed_command_are_errors() {
        for (output, number) in [
            (include_str!("../../../tests/fixtures/step-errors/composer.txt"), 7),
            (include_str!("../../../tests/fixtures/step-errors/php.txt"), 1),
            (include_str!("../../../tests/fixtures/step-errors/sqlstate.txt"), 1),
            (include_str!("../../../tests/fixtures/step-errors/npm.txt"), 1),
            (include_str!("../../../tests/fixtures/step-errors/cargo.txt"), 1),
            (include_str!("../../../tests/fixtures/step-errors/go.txt"), 1),
            (include_str!("../../../tests/fixtures/step-errors/disk.txt"), 3),
        ] {
            let expected = output.lines().nth(number - 1).unwrap().trim();
            let saved = format!("{output}[Sokmo] A command of the build failed. The log says why.\n");
            assert_eq!(errors(&saved), [expected]);
        }
    }

    #[test]
    fn explanations_are_plain_text_in_the_log() {
        let output = "[Sokmo] Error: no access.\n[Sokmo] Check the GitHub App.\n";
        let lines: Vec<_> = output_lines(StepStatus::Failed, output, "")
            .map(|(line, _)| line)
            .collect();
        assert_eq!(lines, ["Error: no access.", "Check the GitHub App."]);
        assert!(errors(output).is_empty());
    }

    #[test]
    fn only_the_last_command_can_explain_the_failure() {
        let output = "sokmo:next\nError: handled\nsokmo:next\n";
        assert!(errors(output).is_empty());
        assert_eq!(errors(&format!("{output}Error: bad route\n")), ["Error: bad route"]);
    }

    #[test]
    fn an_older_log_cannot_blame_a_migration_that_succeeded() {
        let output = "Error: handled\nphp artisan optimize failed. php artisan migrate ended well before it.\n";
        let all = "php8.5 artisan migrate --force; php8.5 artisan optimize; php8.5 artisan storage:link --force";
        for command in ["php artisan optimize", all] {
            assert!(output_lines(StepStatus::Failed, output, command).all(|(_, kind)| !matches!(kind, LogKind::Err)));
        }
    }

    #[test]
    fn an_old_explanation_keeps_its_words_and_extensions() {
        let old = "`ln -s` failed with exit status 1: This release needs PHP extensions that PHP 8.4 on this server does not have: zend-acme, imagick.";
        let (_, detail) = super::failure_text(old, None, None);
        assert_eq!(detail, Some(old));
        assert_eq!(
            super::deploy_errors::extensions(detail.unwrap()),
            ["zend-acme", "imagick"]
        );
    }

    #[test]
    fn unknown_and_empty_steps_have_no_error_line() {
        assert!(errors(include_str!("../../../tests/fixtures/step-errors/unknown.txt")).is_empty());
        assert!(errors("").is_empty());
        assert!(errors("[Sokmo] A command failed. Error: SQLSTATE[HY000]: no such table").is_empty());
    }

    #[test]
    fn errors_stay_in_order_before_a_trace() {
        let output = "Checking MAIL_HOST\nMAIL_HOST isn’t set\nStack trace:\n#0 {main}\nPHP Parse error: syntax error";
        assert_eq!(errors(output), ["MAIL_HOST isn’t set", "PHP Parse error: syntax error"]);
    }

    #[test]
    fn the_median_takes_the_middle_or_the_mean_of_the_two_middles() {
        assert_eq!(median(&mut [30, 10, 20]), 20);
        assert_eq!(median(&mut [40, 10, 30, 20]), 25);
        assert_eq!(median(&mut [7]), 7);
    }
}
