#![allow(dead_code)]

pub mod backups;
pub mod in_lines;
pub mod lost_answers;
pub mod own_database;
pub mod s3;

use std::sync::Arc;

use app::actions::deployments::{self, Actor};
use app::models::{
    Deployment, DeploymentStatus, DeploymentStep, Release, Server, Site, StepStatus, Team, TeamRole, Trigger, User,
};
use app::services::github::GitHub;
use laravel::model::update;
use laravel::testing::{MakesHttpRequests, RunsJobs};
use laravel::time::{Dates, ToSpan};
use laravel::{Application, queue};
use sokmo_github::FakeHttpClient;

pub async fn upgrading_mysql(server_id: u64) -> laravel::Result<()> {
    let id = server_id.cast_signed();
    laravel::db::query!("ALTER TABLE server_databases DROP CONSTRAINT server_databases_state_known")
        .statement()
        .await?;
    laravel::db::query!(
        "INSERT INTO server_databases (server_id, kind, version, state, actor, created_at, updated_at)
         VALUES ({id}, 'mysql', '9.7', 'upgrading', 'Ada', now(), now())"
    )
    .statement()
    .await?;
    Ok(())
}

/// A user who belongs to their current team with the given role...
pub async fn member(role: TeamRole) -> laravel::Result<(User, Team)> {
    let user = User::factory().with_role(role).create().await?;
    let team = Team::find_or_fail(user.current_team_id).await?;

    Ok((user, team))
}

pub async fn owner() -> laravel::Result<(User, Team)> {
    member(TeamRole::Owner).await
}

pub async fn server_with_site(team: &Team, runs_panel: bool) -> laravel::Result<Server> {
    let server = Server::factory().recycle(team).create().runs_panel(runs_panel).await?;
    Site::factory()
        .recycle(team)
        .for_(Site::server, &server)
        .create()
        .await?;
    Ok(server)
}

/// A site in the team that serves `count` releases' newest one, oldest first in the returned list...
pub async fn site_with_releases(team: &Team, count: usize) -> laravel::Result<(Site, Vec<Release>)> {
    let mut site = Site::factory().recycle(team).create().await?;
    let mut releases = Vec::new();

    for n in (1..=count).rev() {
        let mut release = Release::factory().for_(Release::site, &site).create().await?;
        if n <= 5 {
            update!(release {
                kept_position: i32::try_from(n)?
            })
            .await?;
        }
        releases.push(release);
    }

    if let Some(current) = releases.last() {
        update!(site {
            current_release: current
        })
        .await?;
    }

    Ok((site, releases))
}

/// A deploy of the release that has ended.
pub async fn deployed(site: &Site, release: &Release, status: DeploymentStatus) -> laravel::Result<Deployment> {
    laravel::model::create!(Deployment {
        team_id: site.team_id,
        site,
        release,
        trigger: Trigger::Push,
        actor: "GitHub",
        status,
    })
    .await
}

pub async fn queued_deploy(
    app: &Application,
) -> laravel::Result<(Site, Vec<Release>, Deployment, Arc<FakeHttpClient>)> {
    let _queue = queue::fake();
    let (user, team) = owner().await?;
    github_app(&team).await?;
    let (mut site, mut releases) = site_with_releases(&team, 2).await?;
    update!(site {
        current_release: &releases[0]
    })
    .await?;
    built_by_run(&mut releases[1], 555).await?;

    let http = Arc::new(FakeHttpClient::new());
    github_answers_for_deploy(&http, &releases[1].sha);
    app.swap(GitHub::fake(Arc::clone(&http)));

    let deployment = deployments::deploy(&site, &releases[1], Trigger::Manual, Actor::User(&user)).await?;

    Ok((site, releases, deployment, http))
}

/// Deploys the release over the live one of the site, on a server whose PostgreSQL stopped. The check fails after the
/// switch, and going back would not help, so the deploy fails and its release stays live. The app has
/// [`single_health_attempt`], and GitHub's answers are gone afterwards.
pub async fn fails_and_stays_live(app: &Application, site: &Site, release: &Release) -> laravel::Result<Deployment> {
    let stopped = include_str!("../../crates/sokmo-engine/src/diagnosis/healthy.json")
        .replace(r#""postgres": {"active":true"#, r#""postgres": {"active":false"#);
    let mut server = app::models::Server::find_or_fail(site.server_id).await?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: app::services::ssh_keys::generate("agent@test")?.private_key,
        agent_version: "0.13.0",
    })
    .await?;
    let mut site = Site::find_or_fail(site.id).await?;
    update!(site {
        database: "local",
        database_kind: "postgresql"
    })
    .await?;
    let http = Arc::new(FakeHttpClient::new());
    github_answers_for_deploy(&http, &release.sha);
    app.swap(GitHub::fake(http));
    let runner = FakeRemote::new()
        .with_health(sokmo_engine::FakeHealthChecker::always(500))
        .install(app);
    let live = Release::find_or_fail(site.current_release_id.expect("a live release")).await?;
    switch_from(&runner, &live.folder());
    runner.on_key("site.diagnose", sokmo_engine::FakeResponse::ok().stdout(stopped));
    runner.on_key(
        "agent.version",
        sokmo_engine::FakeResponse::ok().stdout("sokmo-agent 0.13.0 protocol 1 configured"),
    );

    let deployment = deployments::deploy(&site, release, Trigger::Push, Actor::GitHub).await?;
    app.job(app::jobs::RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();
    let deployment = Deployment::find_or_fail(deployment.id).await?;
    assert_eq!(deployment.status, DeploymentStatus::Failed);
    let steps = deployment.steps().get().await?;
    let said: Vec<_> = steps.iter().map(|step| (&step.key, &step.output)).collect();
    assert_eq!(deployment.cause.as_deref(), Some("server"), "{said:?}");
    let site = Site::find_or_fail(site.id).await?;
    assert_eq!(site.current_release_id, Some(release.id));
    Ok(deployment)
}

/// A person deploys a release while the server does not answer, so nothing begins there.
pub async fn never_begins(app: &Application, site: &Site, release: &Release) -> laravel::Result<Deployment> {
    FakeRemote::new().refusing("ssh: timed out").install(app);
    let site = Site::find_or_fail(site.id).await?;
    let deployment = deployments::deploy(&site, release, Trigger::Manual, Actor::GitHub).await?;
    app.job(app::jobs::RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();
    let deployment = Deployment::find_or_fail(deployment.id).await?;
    assert_eq!(deployment.status, DeploymentStatus::Failed);
    assert!(deployment.finished_at.is_some());
    Ok(deployment)
}

/// A person deploys a release whose migration fails, so the switch never comes.
pub async fn fails_before_the_switch(app: &Application, site: &Site, release: &Release) -> laravel::Result<()> {
    let http = Arc::new(FakeHttpClient::new());
    github_answers_for_deploy(&http, &release.sha);
    app.swap(GitHub::fake(http));
    let runner = FakeRemote::new().install(app);
    runner.on_key("deploy.migrate", sokmo_engine::FakeResponse::exit(1));
    let before = Site::find_or_fail(site.id).await?;
    let deployment = deployments::deploy(&before, release, Trigger::Manual, Actor::GitHub).await?;
    app.job(app::jobs::RunDeployment {
        deployment: deployment.clone(),
    })
    .await
    .assert_succeeded();
    let failed = deployment
        .steps()
        .filter(DeploymentStep::status.eq(StepStatus::Failed))
        .pluck(DeploymentStep::key)
        .await?;
    assert_eq!(failed, ["migrate"]);
    let after = Site::find_or_fail(site.id).await?;
    assert_eq!(after.current_release_id, before.current_release_id);
    assert_eq!(after.release_unknown(), before.release_unknown());
    Ok(())
}

/// Deploys the release, and the worker dies. The migration is the last step that it told about, but it saves its
/// steps late, so nobody knows whether the release went live.
pub async fn loses_its_worker(site: &Site, release: &Release) -> laravel::Result<()> {
    let site = Site::find_or_fail(site.id).await?;
    let mut deployment = deployments::deploy(&site, release, Trigger::Manual, Actor::GitHub).await?;
    for mut step in deployment.steps().order_by(DeploymentStep::position).get().await? {
        let last = step.key == "migrate";
        update!(step {
            status: if last { StepStatus::Running } else { StepStatus::Ok },
            started_at: laravel::now(),
            duration_ms: (!last).then_some(900),
        })
        .await?;
        if last {
            break;
        }
    }
    update!(deployment {
        status: DeploymentStatus::Running,
        started_at: laravel::now().minus((app::actions::recovery::DEPLOY_LOST_AFTER_MINUTES + 1).minutes()),
    })
    .await?;
    assert_eq!(app::actions::recovery::recover_lost_runs().await?.deployments, 1);
    assert!(Site::find_or_fail(site.id).await?.release_unknown());
    Ok(())
}

/// The server says which release is live.
pub async fn is_live(site: &Site, release: &Release) -> laravel::Result<Site> {
    let mut site = Site::find_or_fail(site.id).await?;
    update!(site {
        current_release: release
    })
    .await?;
    Ok(site)
}

/// The agent of the server says this number of its protocol from now on.
pub fn speaks(runner: &sokmo_engine::FakeRunner, protocol: u32) {
    runner.forget_answers();
    runner.on_key(
        "agent.version",
        sokmo_engine::FakeResponse::ok().stdout(format!("sokmo-agent 2.0.0 protocol {protocol} configured")),
    );
}

/// The switch step's report, as the engine's script prints it.
pub fn switch_from(runner: &sokmo_engine::FakeRunner, previous: &str) {
    runner.on_key(
        "deploy.switch",
        sokmo_engine::FakeResponse::ok()
            .stdout(format!("sokmo:previous={previous}"))
            .stdout("sokmo:switched")
            .stdout("current now points at releases/x"),
    );
}

/// The address, the port and the trusted host key of a connection.
pub type Asked = (String, i32, Option<String>);

/// A remote over the engine's `FakeRunner` and `FakeHealthChecker`: nothing leaves the machine.
/// Clones of the runner share its rules and history, so the test keeps one to script answers and
/// read what ran.
pub struct FakeRemote {
    pub runner: sokmo_engine::FakeRunner,
    pub health: sokmo_engine::FakeHealthChecker,
    pub refuse: Option<String>,
    /// A server that cannot be reached, while the others can.
    pub away: Option<u64>,
    /// A server that was installed anew, so its host key is not the one that Sokmo trusts.
    pub rebuilt: Option<u64>,
    pub connect_delay: Option<std::time::Duration>,
    pub panel_offline: bool,
    /// What the panel sees of a server's second address, and which ones it tried.
    pub answers: Option<bool>,
    pub tried: std::sync::Arc<std::sync::Mutex<Vec<std::net::IpAddr>>>,
    pub connections: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    pub asked: std::sync::Arc<std::sync::Mutex<Vec<Asked>>>,
    pub custom_runner: Option<Arc<dyn sokmo_engine::Runner>>,
}

impl FakeRemote {
    pub fn new() -> Self {
        Self {
            runner: sokmo_engine::FakeRunner::new(),
            health: sokmo_engine::FakeHealthChecker::always(200),
            refuse: None,
            away: None,
            rebuilt: None,
            connect_delay: None,
            panel_offline: false,
            answers: Some(true),
            tried: Default::default(),
            connections: Default::default(),
            asked: Default::default(),
            custom_runner: None,
        }
    }

    pub fn pause(&mut self, key: &'static str) -> std::sync::Arc<PausedCommand> {
        let paused = std::sync::Arc::new(PausedCommand {
            key,
            runner: self.runner.clone(),
            started: tokio::sync::Notify::new(),
            resume: tokio::sync::Notify::new(),
        });
        self.custom_runner = Some(paused.clone());
        paused
    }

    pub fn with_health(mut self, health: sokmo_engine::FakeHealthChecker) -> Self {
        self.health = health;
        self
    }

    /// Fails every connection with `reason`, as ssh does when it cannot log in.
    pub fn refusing(mut self, reason: &str) -> Self {
        self.refuse = Some(reason.to_owned());
        self
    }

    /// Swaps this remote into the app and returns the runner for scripting and assertions.
    /// The runner this remote answers with; clones share rules and history.
    pub fn runner(&self) -> sokmo_engine::FakeRunner {
        self.runner.clone()
    }

    pub fn install(self, app: &laravel::Application) -> sokmo_engine::FakeRunner {
        let runner = self.runner.clone();
        app.swap_as(std::sync::Arc::new(self) as std::sync::Arc<dyn app::services::remote::Remote>);
        runner
    }
}

#[async_trait::async_trait]
impl app::services::remote::Remote for FakeRemote {
    async fn scan_host_key(&self, _: &app::models::Server) -> Option<String> {
        None
    }

    async fn connect_with_timeout(
        &self,
        server: &app::models::Server,
        _timeout: Option<std::time::Duration>,
    ) -> laravel::Result<app::services::remote::Connection> {
        self.connections.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let asked = (
            server.ssh_address().to_string(),
            server.ssh_port,
            server.host_key.clone(),
        );
        self.asked.lock().unwrap().push(asked);
        if self.custom_runner.is_some() {
            assert!(!laravel::db::in_transaction()?, "SSH connection inside a transaction");
        }
        if let Some(delay) = self.connect_delay {
            tokio::time::sleep(delay).await;
        }
        if let Some(reason) = &self.refuse {
            return Err(laravel::Error::msg(reason.clone()));
        }
        if self.away == Some(server.id) {
            return Err(laravel::Error::msg("ssh: timed out"));
        }

        app::services::remote::private_key(server)?;
        let target = sokmo_engine::ServerTarget {
            host: server.ssh_address().to_string(),
            port: server.ssh_port as u16,
            user: server.ssh_user.clone(),
            key_path: "/tmp/sokmo-fake-key".into(),
            web_server: server.web_server.engine()?,
        };

        let runner: std::sync::Arc<dyn sokmo_engine::Runner> = match &self.custom_runner {
            Some(command) => command.clone(),
            None if self.rebuilt == Some(server.id) => std::sync::Arc::new(Rebuilt(target.host.clone())),
            None => std::sync::Arc::new(self.runner.clone()),
        };
        let runner = std::sync::Arc::new(in_lines::InLines(runner));
        Ok(app::services::remote::Connection::new(target, runner))
    }

    fn health(&self) -> std::sync::Arc<dyn sokmo_engine::HealthChecker> {
        std::sync::Arc::new(self.health.clone())
    }

    fn restart_wait(&self) -> sokmo_engine::RestartWait {
        sokmo_engine::RestartWait {
            limit: std::time::Duration::from_secs(1),
            pause: std::time::Duration::from_millis(5),
        }
    }

    async fn panel_online(&self) -> bool {
        !self.panel_offline
    }

    async fn answers_outside(&self, address: std::net::IpAddr) -> Option<bool> {
        assert!(
            !laravel::db::in_transaction().unwrap(),
            "network check inside a transaction"
        );
        self.tried.lock().unwrap().push(address);
        self.answers
    }

    async fn reaches(&self, address: std::net::SocketAddr) -> bool {
        assert!(
            !laravel::db::in_transaction().unwrap(),
            "network check inside a transaction"
        );
        self.tried.lock().unwrap().push(address.ip());
        self.answers.unwrap_or(true)
    }
}

/// The team's GitHub App, signed with a throwaway RSA key from `tests/fixtures`.
pub async fn github_app(team: &Team) -> laravel::Result<app::models::GitHubApp> {
    laravel::model::create!(app::models::GitHubApp {
        team_id: team.id,
        app_id: 4242u64,
        slug: "sokmo-test",
        name: "Sokmo test",
        client_id: "Iv1.test",
        html_url: "https://github.com/apps/sokmo-test",
        client_secret: "client-secret",
        webhook_secret: WEBHOOK_SECRET,
        private_key: include_str!("../fixtures/github-app-key.pem"),
        installation_id: 77u64,
    })
    .await
}

pub const WEBHOOK_SECRET: &str = "whsec-test-secret";

/// GitHub's answers for one deploy: an installation token, the run's artifacts, and the signed
/// download URL.
pub fn github_answers_for_deploy(http: &sokmo_github::FakeHttpClient, sha: &str) {
    http.respond(201, r#"{"token":"ghs_test","expires_at":"2026-12-19T12:00:00Z"}"#);
    http.respond(200, artifacts_json(sha));
    http.redirect(302, "https://pipelines.actions.example/artifact.zip?sig=very-secret");
}

/// GitHub's token, and the newest commit of the branch, for every question.
pub fn github_branch(http: &sokmo_github::FakeHttpClient, branch: &str, tip: &str) {
    http.always(
        "/access_tokens",
        201,
        r#"{"token":"ghs_test","expires_at":"2026-12-19T12:00:00Z"}"#,
    );
    let tip = serde_json::json!({
        "ref": format!("refs/heads/{branch}"), "object": { "type": "commit", "sha": tip },
    });
    http.always(format!("/git/ref/heads/{branch}"), 200, tip.to_string());
}

/// The successful runs that GitHub lists, with the artifact of those that have one: (run, artifact, made at).
/// A run that a person started stands in the second list.
pub fn github_runs(http: &sokmo_github::FakeHttpClient, runs: &[serde_json::Value], artifacts: &[(u64, u64, String)]) {
    for event in ["push", "workflow_dispatch"] {
        let runs: Vec<_> = runs
            .iter()
            .filter(|run| (run["event"] == "workflow_dispatch") == (event == "workflow_dispatch"))
            .collect();
        let list = serde_json::json!({ "total_count": runs.len(), "workflow_runs": runs });
        http.always(format!("&event={event}&status=success&"), 200, list.to_string());
    }
    for run in runs {
        http.always(format!("/actions/runs/{}", run["id"]), 200, run.to_string());
        let artifacts: Vec<_> = artifacts
            .iter()
            .filter(|(of, ..)| run["id"] == *of)
            .map(|(of, id, made_at)| {
                serde_json::json!({
                    "id": id, "name": format!("sokmo-{}", run["head_sha"].as_str().unwrap()),
                    "size_in_bytes": 18_400_000, "expired": false, "created_at": made_at,
                    "archive_download_url": format!("https://api.github.com/repos/acme/app/actions/artifacts/{id}/zip"),
                    "workflow_run": { "id": of, "head_branch": run["head_branch"], "head_sha": run["head_sha"] },
                })
            })
            .collect();
        let list = serde_json::json!({ "total_count": artifacts.len(), "artifacts": artifacts });
        http.always(format!("/runs/{}/artifacts", run["id"]), 200, list.to_string());
    }
}

/// GitHub's answers about one run that built `sha` on `main`.
pub fn github_build(http: &sokmo_github::FakeHttpClient, run_id: u64, sha: &str) {
    github_attempt(http, run_id, 1, sha);
}

/// The same, when `attempt` is the last one of the run.
pub fn github_attempt(http: &sokmo_github::FakeHttpClient, run_id: u64, attempt: u64, sha: &str) {
    let run = workflow_run_json(run_id, sha, "main", "push", "success", 4242);
    let run = run.replace(r#""run_attempt":1"#, &format!(r#""run_attempt":{attempt}"#));
    http.always(format!("/actions/runs/{run_id}"), 200, run);
    http.always(format!("/runs/{run_id}/artifacts"), 200, artifacts_json(sha));
}

pub fn artifacts_json(sha: &str) -> String {
    serde_json::json!({
        "total_count": 1,
        "artifacts": [{
            "id": 9001,
            "name": format!("sokmo-{sha}"),
            "size_in_bytes": 18_400_000,
            "expired": false,
            "archive_download_url": "https://api.github.com/repos/acme/app/actions/artifacts/9001/zip",
            "digest": "sha256:CFC3236BDAD15B5898BCA8408945C9E19E1917DA8704ADC20EAA618444290A8C",
        }],
    })
    .to_string()
}

/// Gives the release a GitHub build: the run that uploaded `sokmo-<sha>`.
pub async fn built_by_run(release: &mut Release, run_id: u64) -> laravel::Result<()> {
    update!(release {
        github_run_id: Some(run_id),
        github_installation_id: Some(77u64),
    })
    .await?;

    Ok(())
}

/// A server's public ID, the one URLs and forms use, from its row ID.
pub async fn server_public_id(server_id: u64) -> laravel::Result<laravel::str::Uuid> {
    Ok(app::models::Server::find_or_fail(server_id).await?.public_id)
}

/// GitHub's answer to `GET /repos/{owner}/{repo}/actions/runs/{run_id}`: a run of `repository` on `branch`
/// that built `sha`, started by `event`, finished with `conclusion`, from the repository itself unless
/// `head_repository_id` names a fork.
pub fn workflow_run_json(
    run_id: u64,
    sha: &str,
    branch: &str,
    event: &str,
    conclusion: &str,
    head_repository_id: u64,
) -> String {
    serde_json::json!({
        "id": run_id,
        "name": "Sokmo build",
        "head_branch": branch,
        "head_sha": sha,
        "event": event,
        "status": "completed",
        "conclusion": conclusion,
        "head_repository": { "id": head_repository_id, "full_name": "acme/app" },
        "artifacts_url": format!("https://api.github.com/repos/acme/app/actions/runs/{run_id}/artifacts"),
        "html_url": format!("https://github.com/acme/app/actions/runs/{run_id}"),
        "run_number": 7,
        "run_attempt": 1,
        "repository": { "id": 4242, "name": "app", "full_name": "acme/app", "private": true },
    })
    .to_string()
}

/// ssh refuses its host key, so no command runs there.
struct Rebuilt(String);

#[async_trait::async_trait]
impl sokmo_engine::Runner for Rebuilt {
    async fn run(
        &self,
        _: &sokmo_engine::RemoteCommand,
    ) -> Result<sokmo_engine::RunningCommand, sokmo_engine::RunnerError> {
        Err(sokmo_engine::RunnerError::HostKeyMismatch { host: self.0.clone() })
    }
}

/// Whether this is the script that connects a server with the command at `path`. A command that is of no use any
/// more gets a script too.
pub fn connects(response: &laravel::testing::TestResponse, path: &str) -> bool {
    response.status().as_u16() == 200 && response.text().contains(&format!("endpoint=\"$panel_url{path}\""))
}

pub struct PausedCommand {
    key: &'static str,
    runner: sokmo_engine::FakeRunner,
    pub started: tokio::sync::Notify,
    pub resume: tokio::sync::Notify,
}

#[async_trait::async_trait]
impl sokmo_engine::Runner for PausedCommand {
    async fn run(
        &self,
        command: &sokmo_engine::RemoteCommand,
    ) -> Result<sokmo_engine::RunningCommand, sokmo_engine::RunnerError> {
        assert!(
            !laravel::db::in_transaction().unwrap(),
            "SSH inside a transaction: {}",
            command.key
        );
        if command.key == self.key {
            self.started.notify_one();
            self.resume.notified().await;
        }
        self.runner.run(command).await
    }
}

pub const SECRET: &str = "s3cr/et&x<y";
pub const DATABASE_URL: &str = "postgres://shop:remote-password@10.0.0.8:5432/shop";

/// What Sokmo writes for an app with its own database, here or on another server. Later lines win.
pub async fn own_environment(site: &Site, more: &str) -> laravel::Result<String> {
    let host = match site.database_server_id {
        Some(id) => app::models::Server::find_or_fail(id).await?.ip_address.to_string(),
        None => "127.0.0.1".to_owned(),
    };
    let name = site.database_name();
    let kind = site.database_program();
    let (scheme, port) = (kind.connection().replace("pgsql", "postgres"), kind.port());
    Ok(format!(
        "DATABASE_URL={scheme}://{name}:x@{host}:{port}/{name}\nDB_URL=\"${{DATABASE_URL}}\"\n{more}\n"
    ))
}

pub async fn environment_job(site: &Site) -> laravel::Result<app::jobs::PushEnvironment> {
    Ok(app::jobs::PushEnvironment {
        site_id: site.id,
        environment_id: Site::find_or_fail(site.id)
            .await?
            .environment_id
            .expect("queued environment"),
    })
}

pub async fn seed_secrets(site: &mut Site) -> laravel::Result<()> {
    let host = app::models::Server::factory()
        .recycle(&Team::find_or_fail(site.team_id).await?)
        .create()
        .role(app::models::ServerRole::Database)
        .await?;
    update!(site {
        database: "server",
        database_server_id: Some(host.id),
        database_network: Some("private"),
        environment: format!("API_KEY={SECRET}\nDATABASE_URL={DATABASE_URL}\n"),
    })
    .await?;
    Ok(())
}

pub async fn assert_page_hides(
    app: &laravel::Application,
    user: &User,
    path: &str,
    secrets: &[&str],
) -> laravel::testing::TestResponse {
    let initial = app.get(path).acting_as(user).await;
    let page = initial.assert_ok().assert_inertia();
    let response = app
        .get(path)
        .acting_as(user)
        .header("X-Inertia", "true")
        .header("X-Inertia-Version", &page.page().version)
        .await;
    response.assert_ok().assert_header("x-inertia", "true");
    let decoded = response.json().to_string();
    for secret in secrets {
        assert!(!decoded.contains(secret), "secret leaked on {path}");
    }
    response
}

pub fn assert_no_secrets(body: &serde_json::Value) {
    let decoded = body.to_string();
    for secret in [SECRET, DATABASE_URL, "remote-password"] {
        assert!(!decoded.contains(secret), "site credentials leaked");
    }
}

pub fn single_health_attempt() -> laravel::Application {
    app::testing::configure().with_env("SOKMO_HEALTH_TIMEOUT", "0").create()
}

pub fn unavailable_queue() -> Application {
    app::testing::configure()
        .with_envs([("QUEUE_CONNECTION", "database"), ("DB_QUEUE_TABLE", "missing_jobs")])
        .create()
}

pub fn database_queue() -> Application {
    app::testing::configure()
        .with_env("QUEUE_CONNECTION", "database")
        .create()
}

pub trait SignsIn {
    /// Sends the request in the session this user has right after signing in. `acting_as` alone has
    /// an empty session, so sensitive actions ask to confirm.
    fn signed_in_as(self, user: &User) -> Self;
}

impl SignsIn for laravel::testing::TestRequest {
    fn signed_in_as(self, user: &User) -> Self {
        self.acting_as(user).with_session(serde_json::json!({ "security": {
            "version": user.session_version,
            "confirmed_at": laravel::now().timestamp().as_second(),
        } }))
    }
}

pub async fn rebuild(site: &Site, original: &Release, id: u64) -> laravel::Result<Release> {
    let mut response: serde_json::Value = serde_json::from_str(&artifacts_json(&original.sha))?;
    response["artifacts"][0]["id"] = serde_json::json!(id);
    let artifact = serde_json::from_value(response["artifacts"][0].take())?;
    Release::for_artifact(site, &original.sha, "Rebuilt", 77, 555, None, &artifact).await
}
