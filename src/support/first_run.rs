//! The way from an empty team to a first live deploy, for the checklist on the overview and the
//! empty pages. Every step is read from the team's records, so nothing here is ever out of date.

use laravel::db;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::actions::deployments::check_set_up;
use crate::actions::local_server;
use crate::models::{
    DeploymentStatus, DropletState, Membership, Runtime, ServerStatus, SetupStatus, SiteSetup, TeamRole, User,
};
use crate::support::mail::mail_is_set_up;
use crate::support::status::FleetCounts;

/// How many people a member without the right role is told to ask.
const MANAGERS_NAMED: i64 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepKey {
    Security,
    Server,
    Github,
    Site,
    Deploy,
    Notifications,
    Storage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    /// Someone can do it now.
    Todo,
    /// An earlier step comes first.
    Blocked,
    /// Sokmo is working on it.
    Running,
    Failed,
    Done,
}

#[derive(Serialize)]
pub struct Step {
    key: StepKey,
    state: StepState,
    optional: bool,
    /// The person's role lets them do it.
    allowed: bool,
    /// Begun, and waiting for a person to finish it.
    started: bool,
    /// Where to do it or watch it. Left out when the person can do neither there.
    #[serde(skip_serializing_if = "Option::is_none")]
    href: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    runs_panel: bool,
    /// The server or site it is about.
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
}

#[derive(Serialize)]
pub struct FirstRun {
    /// The person put the checklist away. The empty pages still name the next step.
    hidden: bool,
    /// The one step to do now, or `None` while Sokmo works.
    next: Option<StepKey>,
    steps: Vec<Step>,
    /// Owners and admins, for a member who may not do every step.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    managers: Vec<String>,
}

#[derive(db::FromRow)]
struct Progress {
    github_registered: bool,
    github_installed: bool,
    has_channel: bool,
    /// Whether a connected bucket passed its last test. Null without a bucket.
    storage_works: Option<bool>,
    site_id: Option<Uuid>,
    runtime: Option<Runtime>,
    site_name: Option<String>,
    setup: Option<db::Json<SiteSetup>>,
    deployment_id: Option<Uuid>,
    deployment_status: Option<DeploymentStatus>,
    deployment_finished_at: Option<Timestamp>,
    server_id: Option<Uuid>,
    server_name: Option<String>,
    runs_panel: Option<bool>,
    server_status: Option<ServerStatus>,
    server_unreachable: Option<bool>,
    server_reported: Option<bool>,
    droplet_state: Option<DropletState>,
}

impl FirstRun {
    /// `None` once a deploy of the team is live.
    pub async fn for_member(user: &User, membership: &Membership) -> laravel::Result<Option<Self>> {
        let team_id = user.current_team_id;
        // The page counts the sites anyway, so most teams need no query here.
        let counts = FleetCounts::for_team(team_id).await?;
        if counts.sites_up + counts.sites_unchecked > 0 {
            return Ok(None);
        }
        let Some((progress, site)) = Progress::for_team(team_id).await? else {
            return Ok(None);
        };
        let managers = if membership.role.can_manage() {
            Vec::new()
        } else {
            managers(team_id).await?
        };
        let choose_here = counts.servers_total == 0
            && local_server::choice(user)
                .await?
                .is_some_and(|choice| choice.refusal.is_none());
        let steps = progress.steps(user, membership.role, site, choose_here);

        Ok(Some(Self {
            hidden: membership.first_run_hidden_at.is_some(),
            next: steps
                .iter()
                .find(|step| !step.optional && matches!(step.state, StepState::Todo | StepState::Failed))
                .map(|step| step.key),
            steps,
            managers,
        }))
    }
}

async fn managers(team_id: u64) -> laravel::Result<Vec<String>> {
    let team_id = i64::try_from(team_id)?;
    db::query!(
        "SELECT users.name FROM team_user JOIN users ON users.id = team_user.user_id
         WHERE team_user.team_id = {team_id} AND team_user.role IN ('owner', 'admin')
         ORDER BY team_user.role = 'owner' DESC, users.name LIMIT {MANAGERS_NAMED}"
    )
    .select_as()
    .await
}

impl Progress {
    /// Follows the site that is furthest along, and its server. Without a site, the server that is.
    async fn for_team(team_id: u64) -> laravel::Result<Option<(Self, StepState)>> {
        let team_id = i64::try_from(team_id)?;
        let mail_ready = mail_is_set_up();
        let candidates: Vec<Self> = db::query!(
            "SELECT
                github.id IS NOT NULL AS github_registered,
                github.installation_id IS NOT NULL AS github_installed,
                EXISTS (
                    SELECT 1 FROM notification_channels WHERE team_id = {team_id} AND (kind <> 'email' OR {mail_ready})
                ) AS has_channel,
                (SELECT bool_or(test_error IS NULL) FROM storage_connections WHERE team_id = {team_id}) AS storage_works,
                site.public_id AS site_id, site.runtime, site.name AS site_name, to_jsonb(site) AS setup,
                site.deployment_id, site.deployment_status, site.deployment_finished_at,
                server.public_id AS server_id, server.name AS server_name, server.status AS server_status, server.runs_panel,
                server.metrics_failed_at IS NOT NULL AND server.metrics_failures >= 2 AS server_unreachable,
                server.reported AS server_reported, server.droplet_state
            FROM (SELECT 1) AS team
            LEFT JOIN github_apps AS github ON github.team_id = {team_id}
            LEFT JOIN LATERAL (
                SELECT sites.id, sites.public_id, sites.name, sites.runtime, sites.setup_status, sites.server_id,
                    sites.current_release_id, sites.database, sites.database_server_id, sites.database_network,
                    sites.database_login_open, sites.database_login_unsure,
                    latest.public_id AS deployment_id, latest.status AS deployment_status,
                    latest.finished_at AS deployment_finished_at
                FROM sites
                LEFT JOIN LATERAL (
                    SELECT public_id, status, finished_at FROM deployments WHERE site_id = sites.id AND NOT build_stopped
                    ORDER BY created_at DESC, id DESC LIMIT 1
                ) AS latest ON true
                WHERE sites.team_id = {team_id} AND sites.removing_at IS NULL AND sites.removal_begun IS NOT TRUE
            ) AS site ON true
            LEFT JOIN LATERAL (
                SELECT servers.*, droplets.state AS droplet_state, connect_tokens.report IS NOT NULL AS reported
                FROM servers
                LEFT JOIN droplets ON droplets.server_id = servers.id
                LEFT JOIN connect_tokens ON connect_tokens.server_id = servers.id
                WHERE servers.team_id = {team_id} AND servers.role IN ('app', 'app_database') AND servers.web_server IN ('nginx', 'caddy')
                    AND (servers.allow_new_sites OR servers.id = site.server_id)
                ORDER BY COALESCE(servers.id = site.server_id, false) DESC, servers.status = 'ready' DESC,
                    servers.status = 'provisioning' DESC, servers.id DESC
                LIMIT 1
            ) AS server ON true
            WHERE NOT EXISTS (
                SELECT 1 FROM sites WHERE team_id = {team_id} AND (status = 'up' OR EXISTS (
                    SELECT 1 FROM deployments WHERE site_id = sites.id AND deployments.status = 'succeeded'
                ))
            )
            ORDER BY site.id"
        )
        .select_as()
        .await?;
        Ok(candidates
            .into_iter()
            .map(|mut progress| {
                let site = progress.site();
                (progress, site)
            })
            .max_by_key(|(progress, site)| (progress.deploying(), *site == StepState::Done)))
    }

    fn steps(self, user: &User, role: TeamRole, site: StepState, choose_here: bool) -> Vec<Step> {
        let manage = role.can_manage();
        let add_server = if choose_here {
            "/sites/create"
        } else {
            "/servers/create"
        };
        let (server, server_started) = self.server();
        let done_when = |done| if done { StepState::Done } else { StepState::Todo };
        let github = done_when(self.github_installed);
        let deploy = self.deploy(site, github);

        let step = |key, state, allowed: bool, href: &str| Step {
            key,
            state,
            optional: false,
            allowed,
            started: false,
            runs_panel: false,
            href: allowed.then(|| href.to_owned()),
            id: None,
            name: None,
        };
        let optional = |key, state, href| Step {
            optional: true,
            ..step(key, state, true, href)
        };
        let storage = match self.storage_works {
            None => StepState::Todo,
            Some(true) => StepState::Done,
            Some(false) => StepState::Failed,
        };
        let page = |path: &str, id: Option<Uuid>| id.map(|id| format!("/{path}/{id}"));

        let mut steps = vec![
            step(
                StepKey::Security,
                done_when(user.has_two_factor()),
                true,
                "/settings/security",
            ),
            Step {
                started: server_started,
                runs_panel: self.runs_panel.unwrap_or_default(),
                id: self.server_id,
                name: self.server_name,
                ..step(StepKey::Server, server, manage, add_server)
            },
            Step {
                started: self.github_registered && !self.github_installed,
                ..step(StepKey::Github, github, manage, "/github")
            },
            Step {
                id: self.site_id,
                name: self.site_name.clone(),
                started: site == StepState::Todo && self.site_id.is_some(),
                ..step(StepKey::Site, site, manage, "/sites/create")
            },
            Step {
                id: self.site_id,
                name: self.site_name,
                ..step(StepKey::Deploy, deploy, role.can_deploy(), "/deployments")
            },
        ];
        if manage {
            steps.extend([
                optional(StepKey::Notifications, done_when(self.has_channel), "/notifications"),
                optional(StepKey::Storage, storage, "/storage"),
            ]);
        }
        // Everyone in the team may look at what exists.
        let site_page = page("sites", self.site_id);
        let deploy_page = match deploy {
            StepState::Running | StepState::Failed => page("deployments", self.deployment_id),
            _ => site_page.clone(),
        };
        for (key, href) in [
            (StepKey::Server, page("servers", self.server_id)),
            (StepKey::Site, site_page),
            (StepKey::Deploy, deploy_page),
        ] {
            if let (Some(step), Some(href)) = (steps.iter_mut().find(|step| step.key == key), href) {
                step.href = Some(href);
            }
        }
        steps
    }

    /// The state, and whether it waits for a person to finish connecting it.
    fn server(&self) -> (StepState, bool) {
        let Some(status) = self.server_status else {
            return (StepState::Todo, false);
        };
        match status {
            ServerStatus::Unknown => (StepState::Blocked, false),
            ServerStatus::Ready if self.server_unreachable == Some(true) => (StepState::Failed, false),
            ServerStatus::Ready => (StepState::Done, false),
            ServerStatus::Provisioning => (StepState::Running, false),
            ServerStatus::Failed => (StepState::Failed, false),
            ServerStatus::Waiting => match self.droplet_state {
                Some(DropletState::Failed) => (StepState::Failed, false),
                Some(_) if self.server_reported != Some(true) => (StepState::Running, false),
                _ => (StepState::Todo, true),
            },
        }
    }

    fn site(&mut self) -> StepState {
        let server_coming = matches!(self.server().0, StepState::Done | StepState::Running);
        let Some(db::Json(setup)) = self.setup.take() else {
            return if server_coming && self.github_installed {
                StepState::Todo
            } else {
                StepState::Blocked
            };
        };
        if self.runtime == Some(Runtime::Unknown) {
            return StepState::Blocked;
        }
        let status = setup.setup_status;
        if check_set_up(setup).is_ok() {
            return StepState::Done;
        }
        match status {
            SetupStatus::Ok => StepState::Todo,
            SetupStatus::Failed => StepState::Failed,
            SetupStatus::Unknown => StepState::Running,
            SetupStatus::Pending | SetupStatus::Running if server_coming => StepState::Running,
            _ => StepState::Blocked,
        }
    }

    fn deploying(&self) -> bool {
        self.deployment_status
            .is_some_and(|status| status.is_active(self.deployment_finished_at))
    }

    fn deploy(&self, site: StepState, github: StepState) -> StepState {
        match self.deployment_status {
            _ if self.deploying() => StepState::Running,
            _ if site != StepState::Done => StepState::Blocked,
            Some(DeploymentStatus::Failed | DeploymentStatus::RolledBack) => StepState::Failed,
            _ if github == StepState::Done => StepState::Todo,
            _ => StepState::Blocked,
        }
    }
}
