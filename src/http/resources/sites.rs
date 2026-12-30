//! Sites, in a list and on their own page.

use std::net::IpAddr;

use laravel::db::{self};
use laravel::model::IntoEager;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;
use sokmo_engine::php::{LaravelSupport, laravel_support};

use super::deployments::{note, release_sha};
use crate::actions::build_frontends::has_one;
use crate::actions::health::Unchecked;
use crate::actions::php_versions::today;
use crate::actions::server_builds::builds_here;
use crate::actions::site_protection::{self, live_code};
use crate::models::{
    BuildsOn, Deployment, DeploymentStatus, GitHubApp, HealthCheck, OUT_OF_REACH, Project, ProtectionMode, Provider,
    Runtime, ServerStatus, SetupStatus, Site, SiteStatus, VisitorAnswer, VisitorQuestion,
};

#[derive(Serialize)]
pub struct SiteCard {
    pub id: Uuid,
    pub server_id: Uuid,
    pub name: String,
    pub domain: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub favicon_url: Option<String>,
    pub runtime: Runtime,
    pub status: SiteStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_sha: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_ms: Option<i32>,
    pub note: String,
    /// When the deploy in `note` shipped; the page says how long ago that is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deployed_at: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<Timestamp>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub deploy_failed: bool,
}

/// A site by name and state, for the tabs of its server that do not list the sites.
#[derive(Serialize)]
pub struct SiteState {
    pub id: Uuid,
    pub name: String,
    pub domain: String,
    pub runtime: Runtime,
    pub status: SiteStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_ms: Option<i32>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub deploy_failed: bool,
}

/// One health check, for the site page's chart.
#[derive(Serialize)]
pub struct PulseCheck {
    pub status_code: i32,
    /// Missing when the check got no answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_ms: Option<i32>,
    pub checked_at: Timestamp,
}

impl From<&HealthCheck> for PulseCheck {
    fn from(check: &HealthCheck) -> Self {
        Self {
            status_code: check.status_code,
            response_ms: check.response_ms,
            checked_at: check.checked_at,
        }
    }
}

/// A site as the site, environment and deployment pages show it...
#[derive(Serialize)]
pub struct SiteDetail {
    pub id: Uuid,
    /// Only the site's own page needs it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Uuid>,
    pub name: String,
    pub domain: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub favicon_url: Option<String>,
    pub slug: String,
    pub base_dir: String,
    pub repository: String,
    /// The GitHub App may not read it any more.
    pub repository_lost: bool,
    pub branch: String,
    pub runtime: Runtime,
    pub binary_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub php_version: Option<String>,
    /// The major version of Laravel PHP in the live release, from its `composer.lock`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub laravel_major: Option<u32>,
    /// How long that version gets security fixes. Missing for one that Sokmo does not know.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub laravel_support: Option<LaravelSupport>,
    /// Missing for Laravel PHP, which listens on a socket.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<i32>,
    pub health_path: String,
    pub status: SiteStatus,
    pub server_id: Uuid,
    pub server_name: String,
    pub server_provider: Provider,
    pub server_ip: IpAddr,
    pub server_unreachable: bool,
    pub server_status: ServerStatus,
    /// `pending`, `running`, `ok` or `failed`: whether the units, web server, timer and database are on
    /// the server yet...
    pub setup_status: SetupStatus,
    pub set_up: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setup_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setup_error_code: Option<String>,
    /// Saved changes wait for a deploy or other work on the site to end.
    pub setup_waiting: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub environment_status: Option<&'static str>,
    pub environment_claimed: bool,
    pub environment_restart: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub environment_error: Option<String>,
    /// The server had another `APP_KEY`, and nobody decided yet.
    pub app_key_kept: bool,
    /// The program of its database, wherever that is, or `sqlite` when it is a file.
    pub database_kind: String,
    pub removing: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub removal_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finish_removal: Option<&'static str>,
    pub release_id: Option<u64>,
    pub repeated_releases: Vec<u64>,
    pub release_unknown: bool,
    /// The app still runs this release, although `release_sha` is in place.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub running_sha: Option<String>,
    /// When Sokmo last went back to an older copy of itself. Only beside `running_sha`: a deploy from before
    /// that is not restarted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restored_at: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_sha: Option<String>,
    /// What compiled the live release, such as `Go 1.27.1`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub built_with: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_ms: Option<i32>,
    /// Other domains that serve the app...
    pub aliases: Vec<String>,
    /// Other domains that send visitors to `domain`...
    pub redirects: Vec<String>,
    /// Whether the `www` counterpart redirects to `domain`...
    pub www_redirect: bool,
    /// The host that redirects, such as `www.shop.example.com`, when `www_redirect` is on...
    #[serde(skip_serializing_if = "Option::is_none")]
    pub www_redirect_from: Option<String>,
    /// Queue worker processes, 1 to 8...
    pub workers: i16,
    /// Horizon runs in their place.
    pub horizon: bool,
    /// Queues in priority order; empty means the default queue...
    pub queues: Vec<String>,
    /// What its web server does with scanners and too many requests. `None`: its server cannot do that.
    pub protection: Option<ProtectionMode>,
    pub to_look_at: SiteToLookAt,
    /// The questions that it answers for visitors without a site.
    pub default_for: Vec<VisitorQuestion>,
    pub builds_on: BuildsOn,
    /// Its server builds the frontend too, with the values for the browser that the site has then.
    pub builds_frontend: bool,
}

/// What somebody has to look at, by the part of the site's page that has it. Its menu marks those.
#[derive(Default, Serialize, db::FromRow)]
pub struct SiteToLookAt {
    /// The last deploy failed or was rolled back.
    pub deploy: bool,
    /// The schedule has no good backup since the last try.
    pub backup: bool,
    /// The newest backup did not restore.
    pub restore_test: bool,
    /// A site that was deployed has no worker running.
    pub worker: bool,
    /// A limit refuses far more than usual, or Watch is over and nobody has decided.
    pub protection: bool,
}

impl SiteToLookAt {
    async fn load(site: &Site) -> laravel::Result<Self> {
        let id = i64::try_from(site.id)?;
        let live = site.current_release_id.is_some();
        let protection = site.protection_needs.is_some();
        let found = db::query!(
            "SELECT COALESCE((
                    SELECT status IN ('failed', 'rolled_back') AND NOT build_stopped
                        AND cause IS DISTINCT FROM {OUT_OF_REACH} FROM deployments
                    WHERE site_id = {id} ORDER BY created_at DESC, id DESC LIMIT 1
                ), false) AS deploy,
                COALESCE(plan.every <> 'off' AND plan.failing_since IS NOT NULL, false) AS backup,
                COALESCE(plan.every <> 'off' AND plan.test_failing_since IS NOT NULL, false) AS restore_test,
                {live} AND EXISTS (
                    SELECT 1 FROM daemons WHERE site_id = {id} AND kind = 'worker' AND status <> 'active'
                ) AS worker,
                {protection} AS protection
             FROM (SELECT 1) AS one LEFT JOIN backup_plans AS plan ON plan.site_id = {id}"
        )
        .select_one_as()
        .await?;
        Ok(found.unwrap_or_default())
    }
}

impl SiteDetail {
    pub async fn load(site: &Site) -> laravel::Result<Self> {
        let mut detail = Self::from(site);
        detail.status = Unchecked::of_team(site.team_id).await?.status(site.id, site.status);
        if detail.status == SiteStatus::Unchecked {
            detail.response_ms = None;
        }
        detail.to_look_at = SiteToLookAt::load(site).await?;
        detail.default_for = VisitorAnswer::by_site(site.id).await?;
        detail.repository_lost |= out_of_reach(site).await?;
        detail.repeated_releases = crate::actions::releases::repeated(site).await?;
        detail.project_id = Project::query()
            .filter(Project::id.eq(site.project_id))
            .value(Project::public_id)
            .await?;
        Ok(detail)
    }

    /// What a site detail reads besides the site's own columns and [`Site::load_latest_check`]...
    pub fn relations() -> impl IntoEager<Site> {
        (Site::server, Site::favicon_version, Site::current_release)
    }
}

/// The owner took the whole GitHub App away. Then nothing asks for the repository, so nothing marks the site.
async fn out_of_reach(site: &Site) -> laravel::Result<bool> {
    let app = GitHubApp::first_where(GitHubApp::team_id.eq(site.team_id)).await?;
    Ok(app.map_or(site.repository_id.is_some(), |app| app.installation_id.is_none()))
}

impl From<&Site> for SiteDetail {
    fn from(site: &Site) -> Self {
        let laravel_major = live_code(site).and_then(|code| code.laravel_major);
        Self {
            laravel_major,
            laravel_support: laravel_major.and_then(|major| laravel_support(major, today())),
            favicon_url: site.favicon_url(),
            id: site.public_id,
            project_id: None,
            name: site.name.clone(),
            domain: site.domain.clone(),
            slug: site.slug.clone(),
            base_dir: site.base_dir(),
            repository: site.repository.clone(),
            repository_lost: site.repository_lost_at.is_some(),
            branch: site.branch.clone(),
            runtime: site.runtime,
            binary_name: site.binary_name.clone(),
            php_version: site.php_version.clone(),
            database_kind: site.database_kind.clone(),
            port: (site.runtime != Runtime::Php).then_some(site.port),
            health_path: site.health_path.clone(),
            status: site.status,
            server_id: site.server.public_id,
            server_name: site.server.name.clone(),
            server_provider: site.server.provider,
            server_ip: site.server.ip_address,
            server_unreachable: site.server.unreachable_since().is_some(),
            server_status: site.server.status,
            setup_status: site.setup_status,
            set_up: crate::actions::deployments::check_set_up(site).is_ok(),
            setup_error: site.setup_error.clone(),
            setup_error_code: site.setup_error_code.clone(),
            setup_waiting: site.setup_waiting_at.is_some(),
            environment_status: site.environment_status(),
            environment_claimed: site.environment_claimed,
            environment_restart: site.environment_restart,
            environment_error: site.environment_error.clone(),
            app_key_kept: site.app_key_kept_at.is_some(),
            removing: site.removing(),
            removal_error: site.removal_error.clone(),
            finish_removal: site.finish_removal(),
            release_id: site.current_release_id,
            repeated_releases: Vec::new(),
            release_unknown: site.release_unknown(),
            running_sha: site.running_sha(),
            restored_at: site.restored_at.filter(|_| site.running_release.is_some()),
            release_sha: release_sha(site),
            built_with: site
                .current_release
                .as_ref()
                .and_then(|release| release.built_with.clone()),
            response_ms: site.latest_check.as_ref().and_then(|check| check.response_ms),
            aliases: site.aliases.0.clone(),
            redirects: site.redirects.0.clone(),
            www_redirect: site.www_redirect,
            www_redirect_from: site.www_redirect.then(|| sokmo_engine::www_counterpart(&site.domain)),
            workers: site.workers,
            horizon: site.horizon,
            queues: site.queues.0.clone(),
            protection: site_protection::shown_mode(site, &site.server),
            to_look_at: SiteToLookAt::default(),
            default_for: Vec::new(),
            builds_on: site.builds_on,
            builds_frontend: builds_here(site) && has_one(site),
        }
    }
}

impl SiteCard {
    pub async fn list(sites: db::Builder<Site>) -> laravel::Result<Vec<Self>> {
        let mut sites = sites
            .order_by(Site::domain)
            .with((Site::server, Site::favicon_version, Site::current_release))
            .get()
            .await?;
        Site::load_latest_check(&mut sites).await?;
        Site::load_latest_deployment(&mut sites).await?;
        show_unchecked(&mut sites).await?;
        Ok(sites.iter().map(Self::from).collect())
    }
}

impl SiteState {
    pub async fn list(sites: db::Builder<Site>) -> laravel::Result<Vec<Self>> {
        let mut sites = sites.order_by(Site::domain).get().await?;
        Site::load_latest_check(&mut sites).await?;
        Site::load_latest_deployment(&mut sites).await?;
        show_unchecked(&mut sites).await?;
        Ok(sites
            .iter()
            .map(|site| Self {
                id: site.public_id,
                name: site.name.clone(),
                domain: site.domain.clone(),
                runtime: site.runtime,
                status: status_now(site),
                response_ms: response_ms(site),
                deploy_failed: deploy_failed(site),
            })
            .collect())
    }
}

/// Gives sites of one team the status that people see. They are not saved after this.
pub(crate) async fn show_unchecked(sites: &mut [Site]) -> laravel::Result<()> {
    let Some(team_id) = sites.first().map(|site| site.team_id) else {
        return Ok(());
    };
    let unchecked = Unchecked::of_team(team_id).await?;
    for site in sites {
        site.status = unchecked.status(site.id, site.status);
    }
    Ok(())
}

/// How fast it answers, as long as it is checked.
pub(crate) fn response_ms(site: &Site) -> Option<i32> {
    let check = site.latest_check.as_ref()?;
    check.response_ms.filter(|_| site.status != SiteStatus::Unchecked)
}

/// Its status, or that a deploy waits or runs.
fn status_now(site: &Site) -> SiteStatus {
    site.status.with_deploy(
        site.latest_deployment.as_ref().is_some_and(|deployment| {
            matches!(deployment.status, DeploymentStatus::Queued | DeploymentStatus::Running)
        }),
    )
}

fn deploy_failed(site: &Site) -> bool {
    site.latest_deployment.as_ref().is_some_and(Deployment::went_wrong)
}

impl From<&Site> for SiteCard {
    fn from(site: &Site) -> Self {
        Self {
            favicon_url: site.favicon_url(),
            id: site.public_id,
            server_id: site.server.public_id,
            name: site.name.clone(),
            domain: site.domain.clone(),
            runtime: site.runtime,
            status: status_now(site),
            release_sha: release_sha(site),
            response_ms: response_ms(site),
            note: note(site),
            deployed_at: site
                .latest_deployment
                .as_ref()
                .filter(|deployment| deployment.has_worked())
                .map(|deployment| deployment.created_at),
            checked_at: site.latest_check.as_ref().map(|check| check.checked_at),
            deploy_failed: deploy_failed(site),
        }
    }
}
