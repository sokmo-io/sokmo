use crate::support;

use app::models::Release;
use app::models::{
    AccessToken, ActorType, AuditLog, BackupEvery, BackupPlan, BuildCommands, DaemonKind, Deployment, DeploymentStatus,
    DeploymentStep, Membership, ProgramState, Provider, Runtime, Server, ServerDatabase, ServerMetric, ServerRole,
    SetupStatus, Site, SiteDatabase, SiteStatus, StepStatus, TeamRole, TokenScope, Trigger, WebServer,
};
use app::notifications::SiteMonitor;
use laravel::model::{create, joined, update};
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;

fn call(tool: &str, arguments: Value) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": tool, "arguments": arguments },
    })
    .to_string()
}

async fn mcp(app: &Application, token: Option<&str>, body: String) -> TestResponse {
    let mut request = app
        .post("/mcp")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-06-18");
    if let Some(token) = token {
        request = request.token(token);
    }
    request.body(body).await
}

#[laravel::test]
async fn a_read_token_lists_only_its_teams_sites(app: Application) -> laravel::Result<()> {
    let (user, team) = support::member(TeamRole::Owner).await?;
    let (mine, _) = support::site_with_releases(&team, 1).await?;
    Site::factory().create().await?;
    let token = AccessToken::issue(&user, "claude-read", TokenScope::Read).await?;

    let response = mcp(&app, Some(&token.plain_text), call("list_sites", json!({}))).await;

    response.assert_ok();
    let body = response.json();
    let sites = body["result"]["structuredContent"]["sites"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert_eq!(sites.len(), 1, "{body}");
    assert_eq!(sites[0]["name"], mine.name);
    assert_eq!(sites[0]["domain"], mine.domain);
    assert_eq!(sites[0]["database_kind"], "postgresql");
    let status = mcp(
        &app,
        Some(&token.plain_text),
        call("site_status", json!({"site_id": mine.id})),
    )
    .await
    .json();
    let site = &status["result"]["structuredContent"]["site"];
    assert_eq!(site["name"], mine.name);
    assert_eq!(site["domain"], mine.domain);
    assert_eq!(site["database_kind"], "postgresql");

    let token = AccessToken::find_or_fail(token.token.id).await?;
    assert!(token.last_used_at.is_some());
    app.assert_database_has(
        "audit_logs",
        json!({ "team_id": team.id, "actor_type": "agent", "actor_name": "claude-read", "action": "list_sites", "result": "succeeded" }),
    )
    .await;

    Ok(())
}

#[laravel::test]
async fn site_status_reports_scheduler_times_only_when_known(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let token = AccessToken::issue(&user, "status", TokenScope::Read).await?;
    let last_run_at: laravel::time::Timestamp = "2026-12-22T11:45:00Z".parse()?;
    let stopped_at: laravel::time::Timestamp = "2026-12-22T11:55:00Z".parse()?;
    create!(site.daemons() {
        kind: DaemonKind::Web,
        unit_name: DaemonKind::Web.unit_name(&site.slug),
    })
    .await?;
    create!(site.daemons() {
        kind: DaemonKind::Scheduler,
        unit_name: DaemonKind::Scheduler.unit_name(&site.slug),
        last_run_at,
        stopped_at,
    })
    .await?;

    let response = mcp(
        &app,
        Some(&token.plain_text),
        call("site_status", json!({"site_id": site.id})),
    )
    .await;
    response.assert_ok();
    let daemons = &response.json()["result"]["structuredContent"]["daemons"];
    assert_eq!(daemons[0]["kind"], "web");
    assert!(daemons[0].get("last_run_at").is_none());
    assert!(daemons[0].get("stopped_at").is_none());
    assert_eq!(daemons[1]["kind"], "scheduler");
    assert_eq!(daemons[1]["last_run_at"], "2026-12-22T11:45:00Z");
    assert_eq!(daemons[1]["stopped_at"], "2026-12-22T11:55:00Z");
    Ok(())
}

#[laravel::test]
async fn site_status_says_that_a_failed_setup_may_have_left_the_database_open(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 0).await?;
    let host = Server::factory()
        .recycle(&team)
        .create()
        .name("db-east")
        .role(ServerRole::Database)
        .await?;
    update!(site {
        database: "server",
        database_server_id: Some(host.id),
        database_login_unsure: true,
        setup_status: SetupStatus::Failed,
        setup_error: "The disk is full",
        setup_error_code: "newer",
    })
    .await?;
    let token = AccessToken::issue(&user, "status", TokenScope::Read).await?;
    let status = mcp(
        &app,
        Some(&token.plain_text),
        call("site_status", json!({"site_id": site.id})),
    )
    .await
    .json()["result"]["structuredContent"]
        .clone();
    assert_eq!(status["setup"]["state"], "failed");
    assert_eq!(
        status["setup"]["error"],
        "The disk is full. The database on db-east may still be open to this site. Retry the setup, or remove the \
         site to close it."
    );
    Ok(())
}

/// A deletion that stopped halfway leaves a setup that ended well and a first deploy that is refused.
#[laravel::test]
async fn site_status_says_that_a_site_without_a_sure_login_needs_its_setup(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 0).await?;
    let host = Server::factory()
        .recycle(&team)
        .create()
        .role(ServerRole::Database)
        .await?;
    update!(site {
        database: "server",
        database_server_id: Some(host.id),
        setup_status: SetupStatus::Ok,
        setup_error: None::<String>,
    })
    .await?;
    let token = AccessToken::issue(&user, "status", TokenScope::Read).await?;
    for (unsure, network, words) in [
        (true, Some("private"), Some("Sokmo cannot confirm")),
        (false, None, Some("This site has no database")),
        (false, Some("private"), None),
    ] {
        update!(site {
            database_login_unsure: unsure,
            database_network: network,
        })
        .await?;
        let ask = call("site_status", json!({"site_id": site.id}));
        let answer = mcp(&app, Some(&token.plain_text), ask).await;
        let setup = answer.json()["result"]["structuredContent"]["setup"].clone();
        let refused = app::actions::deployments::check_set_up(&site)
            .err()
            .map(|error| error.to_string());
        assert_eq!(setup["error"].as_str(), refused.as_deref());
        assert_eq!(setup["state"].as_str(), words.map(|_| "failed"));
        assert_eq!(refused.is_some(), words.is_some());
        assert!(refused.unwrap_or_default().starts_with(words.unwrap_or_default()));
    }
    Ok(())
}

#[laravel::test]
async fn site_status_and_deploy_agree_that_deletion_must_finish(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    let token = AccessToken::issue(&user, "status", TokenScope::Read).await?;
    for status in [SetupStatus::Ok, SetupStatus::Failed] {
        update!(site {
            setup_status: status,
            removal_error: "Could not remove the site.",
            removal_begun: Some(true),
        })
        .await?;
        let ask = call("site_status", json!({"site_id": site.id}));
        let answer = mcp(&app, Some(&token.plain_text), ask).await;
        let setup = answer.json()["result"]["structuredContent"]["setup"].clone();
        let refused = app::actions::deployments::check_set_up(&site).unwrap_err().to_string();
        assert!(refused.contains("Retry deletion"));
        assert_eq!(setup, json!({"state":"failed", "error":refused}));
    }
    // While the next attempt runs, nobody has to press it again.
    update!(site {
        removing_at: Some(laravel::now())
    })
    .await?;
    let ask = call("site_status", json!({"site_id": site.id}));
    let answer = mcp(&app, Some(&token.plain_text), ask).await;
    let setup = answer.json()["result"]["structuredContent"]["setup"].clone();
    assert!(!setup.to_string().contains("Retry deletion"), "{setup}");
    Ok(())
}

#[laravel::test]
async fn deployments_and_releases_say_what_built_them_when_known(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (site, mut releases) = support::site_with_releases(&team, 2).await?;
    update!(releases[1] { built_with: "Go 1.27.1" }).await?;
    create!(Deployment {
        team_id: team.id,
        site: &site,
        release: &releases[1],
        trigger: Trigger::Manual,
        actor: "Test",
    })
    .await?;
    let token = AccessToken::issue(&user, "status", TokenScope::Read).await?;

    let ask = async |tool| {
        mcp(&app, Some(&token.plain_text), call(tool, json!({"site_id": site.id})))
            .await
            .json()["result"]["structuredContent"]
            .clone()
    };
    let status = ask("site_status").await;
    assert_eq!(status["current_release"]["built_with"], "Go 1.27.1");
    assert_eq!(status["last_deployment"]["built_with"], "Go 1.27.1");
    let older = status["releases_kept"].as_array().and_then(|kept| kept.last());
    assert!(
        older.is_some_and(|release| release.get("built_with").is_none()),
        "{status}"
    );
    assert_eq!(ask("deploy_log").await["deployment"]["built_with"], "Go 1.27.1");
    Ok(())
}

#[laravel::test]
async fn site_status_says_what_changed_before_the_site_went_down(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (user, team) = support::member(TeamRole::Owner).await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let token = AccessToken::issue(&user, "status", TokenScope::Read).await?;
    let changed = async || {
        mcp(
            &app,
            Some(&token.plain_text),
            call("site_status", json!({"site_id": site.id})),
        )
        .await
        .json()["result"]["structuredContent"]["changed_before"]
            .clone()
    };
    assert_eq!(changed().await, Value::Null);

    let since = laravel::now().timestamp();
    create!(AuditLog {
        team_id: team.id,
        actor_type: ActorType::User,
        actor_name: "Jo",
        action: "env.update",
        target: &site.domain,
        result: "succeeded",
        meta: json!({ "keys": ["DB_PASSWORD"], "restarted": true }),
        created_at: since,
    })
    .await?;
    create!(SiteMonitor {
        site_id: site.id,
        failing_since: since,
    })
    .await?;
    update!(Site::query().filter(Site::id.eq(site.id)) {
        status: SiteStatus::Down
    })
    .await?;

    let changed = changed().await;
    assert_eq!(changed["since"], since.to_string());
    assert_eq!(changed["changes"][0]["what"], "DB_PASSWORD was changed");
    assert_eq!(changed["changes"][0]["by"], "Jo");
    Ok(())
}

#[laravel::test]
async fn list_servers_names_the_database_programs(app: Application) -> laravel::Result<()> {
    let (user, team) = support::member(TeamRole::Owner).await?;
    let both = Server::factory().recycle(&team).create().name("a-both").await?;
    Server::factory().recycle(&team).create().name("b-one").await?;
    create!(ServerDatabase {
        server_id: both.id,
        kind: "mysql",
        version: "9.7",
        state: ProgramState::Installing,
        actor: "Alex",
    })
    .await?;
    let token = AccessToken::issue(&user, "claude-read", TokenScope::Read).await?;
    let body = mcp(&app, Some(&token.plain_text), call("list_servers", json!({})))
        .await
        .json();
    let servers = &body["result"]["structuredContent"]["servers"];
    let version = both.postgres_version.to_string();
    let postgres = json!({ "kind": "postgresql", "version": version, "state": "ready" });
    assert_eq!(
        servers[0]["databases"],
        json!([postgres, { "kind": "mysql", "version": "9.7", "state": "installing" }]),
        "{body}"
    );
    assert_eq!(servers[1]["databases"], json!([postgres]));
    Ok(())
}

#[laravel::test]
async fn list_servers_names_each_servers_provider(app: Application) -> laravel::Result<()> {
    let (user, team) = support::member(TeamRole::Owner).await?;
    for (name, provider) in [
        ("a-do", Provider::Digitalocean),
        ("b-hetzner", Provider::Hetzner),
        ("c-aws", Provider::Aws),
        ("d-custom", Provider::Custom),
    ] {
        Server::factory()
            .recycle(&team)
            .create()
            .name(name)
            .provider(provider)
            .role(if name == "c-aws" {
                ServerRole::Database
            } else {
                ServerRole::AppDatabase
            })
            .await?;
    }
    let token = AccessToken::issue(&user, "claude-read", TokenScope::Read).await?;

    let response = mcp(&app, Some(&token.plain_text), call("list_servers", json!({}))).await;

    response.assert_ok();
    let body = response.json();
    let mut providers: Vec<(String, String)> = body["result"]["structuredContent"]["servers"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|server| {
            assert_eq!(server["project"], "Default");
            assert_eq!(
                server["role"],
                if server["name"] == "c-aws" {
                    "database"
                } else {
                    "app_database"
                }
            );
            (
                server["name"].as_str().unwrap_or_default().to_owned(),
                server["provider"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect();
    providers.sort();
    let expected: Vec<(String, String)> = [
        ("a-do", "digitalocean"),
        ("b-hetzner", "hetzner"),
        ("c-aws", "aws"),
        ("d-custom", "custom"),
    ]
    .iter()
    .map(|(name, provider)| ((*name).to_owned(), (*provider).to_owned()))
    .collect();
    assert_eq!(providers, expected, "{body}");

    Ok(())
}

#[laravel::test]
async fn a_read_token_cannot_deploy(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let token = AccessToken::issue(&user, "claude-read", TokenScope::Read).await?;

    let response = mcp(
        &app,
        Some(&token.plain_text),
        call("deploy_site", json!({ "site_id": site.id })),
    )
    .await;

    response.assert_ok().assert_json_path("error.code", -32003);
    queue.assert_nothing_pushed();
    assert_eq!(Deployment::query().count().await?, 0);
    app.assert_database_has(
        "audit_logs",
        json!({ "actor_type": "agent", "action": "deploy_site", "result": "denied", "target": site.domain }),
    )
    .await;

    Ok(())
}

#[laravel::test]
async fn a_deploy_before_the_setup_is_done_says_so(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = support::owner().await?;
    let (mut site, mut releases) = support::site_with_releases(&team, 1).await?;
    support::built_by_run(&mut releases[0], 901).await?;
    update!(site {
        setup_status: app::models::SetupStatus::Pending,
        current_release_id: None::<u64>,
    })
    .await?;
    let token = AccessToken::issue(&user, "claude-deploy", TokenScope::Deploy).await?;
    let asked = call("deploy_site", json!({ "site_id": site.id, "sha": releases[0].sha }));
    let body = mcp(&app, Some(&token.plain_text), asked).await.json();
    assert!(body.to_string().contains("still being set up"), "{body}");
    queue.assert_nothing_pushed();
    Ok(())
}

#[laravel::test]
async fn a_deploy_token_deploys_a_build_by_its_exact_sha(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = support::owner().await?;
    let (site, mut releases) = support::site_with_releases(&team, 2).await?;
    support::built_by_run(&mut releases[0], 901).await?;
    let token = AccessToken::issue(&user, "claude-deploy", TokenScope::Deploy).await?;
    let sha = releases[0].sha.to_uppercase();

    let response = mcp(
        &app,
        Some(&token.plain_text),
        call("deploy_site", json!({ "site_id": site.id, "sha": sha })),
    )
    .await;

    let body = response.json();
    assert_eq!(body["result"]["isError"], false, "{body}");
    let deployment = Deployment::first_where(Deployment::site_id.eq(site.id))
        .await?
        .or_abort(404)?;
    assert_eq!(deployment.release_id, releases[0].id);
    assert_eq!(deployment.trigger, Trigger::Mcp);
    assert_eq!(deployment.actor, "claude-deploy");
    assert_eq!(body["result"]["structuredContent"]["deployment_id"], deployment.id);
    queue.assert_pushed_times::<app::jobs::RunDeployment>(1);

    // A second deploy while the first is queued is a conflict, not a second deployment.
    let again = mcp(
        &app,
        Some(&token.plain_text),
        call("deploy_site", json!({ "site_id": site.id, "sha":sha })),
    )
    .await;
    let again = again.json();
    assert_eq!(again["result"]["isError"], true, "{again}");
    assert_eq!(Deployment::query().count().await?, 1);

    // A commit Sokmo has no build of is refused with a reason.
    let unknown = mcp(
        &app,
        Some(&token.plain_text),
        call(
            "deploy_site",
            json!({ "site_id": site.id, "sha": "abcdef0abcdef0abcdef0abcdef0abcdef0abcde" }),
        ),
    )
    .await
    .json();
    assert!(unknown.to_string().contains("No build of abcdef0"), "{unknown}");

    Ok(())
}

/// A commit has a release for each build of it, also for those that failed.
#[laravel::test]
async fn a_deploy_token_gets_the_release_that_the_server_still_has(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    let (site, mut releases) = support::site_with_releases(&team, 2).await?;
    let token = AccessToken::issue(&user, "assistant", TokenScope::Deploy).await?;
    let sha = releases[0].sha.clone();
    let [kept, failed] = &mut releases[..] else { panic!() };
    update!(kept {
        built_here: true,
        build_id: Some(900_001),
        kept_position: Some(1),
    })
    .await?;
    update!(failed {
        built_here: true,
        build_id: Some(900_002),
        kept_position: None::<i32>,
        sha: sha.as_str(),
    })
    .await?;
    let deploy = async || {
        let asked = call("deploy_site", json!({ "site_id": site.id, "sha": sha }));
        mcp(&app, Some(&token.plain_text), asked).await.json()
    };
    let body = deploy().await;
    assert_eq!(body["result"]["isError"], false, "{body}");
    let mut deployment = Deployment::query().first_or_fail().await?;
    assert_eq!(deployment.release_id, releases[0].id);

    // When it has none of them any more, it builds the commit again.
    update!(deployment {
        status: DeploymentStatus::Failed
    })
    .await?;
    update!(Release::query().filter(Release::site_id.eq(site.id)) {
        kept_position: None::<i32>
    })
    .await?;
    let body = deploy().await;
    assert_eq!(body["result"]["isError"], false, "{body}");
    assert_eq!(app::models::SiteBuild::query().count().await?, 1);
    Ok(())
}

#[laravel::test]
async fn the_deploy_log_hides_the_sites_secrets(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (mut site, releases) = support::site_with_releases(&team, 1).await?;
    support::seed_secrets(&mut site).await?;
    let deployment = create!(Deployment {
        team_id: team.id,
        site: &site,
        release: &releases[0],
        trigger: Trigger::Manual,
        actor: "Asyraf",
        cause: "server",
        findings: vec![sokmo_engine::Finding {
            message: format!("The disk is full {}", support::SECRET),
            action: format!("Free disk space. {}", support::SECRET)
        }],
    })
    .await?;
    create!(DeploymentStep {
        deployment_id: deployment.id,
        position: 1i16,
        key: "migrate",
        label: "Run migrations",
        command: "./app migrate --force",
        status: StepStatus::Failed,
        output: format!(
            "config: key={} db={} env=production\n",
            support::SECRET,
            support::DATABASE_URL
        ),
    })
    .await?;
    let token = AccessToken::issue(&user, "claude-read", TokenScope::Read).await?;

    let body = mcp(
        &app,
        Some(&token.plain_text),
        call("deploy_log", json!({ "site_id": site.id })),
    )
    .await
    .json();

    let detail = &body["result"]["structuredContent"]["deployment"];
    assert_eq!(detail["cause"], "server");
    assert_eq!(detail["findings"], json!(["The disk is full [redacted]"]));
    assert_eq!(
        detail["finding_details"],
        json!([{ "message": "The disk is full [redacted]", "action": "Free disk space. [redacted]" }])
    );
    let output = body["result"]["structuredContent"]["steps"][0]["output"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert_eq!(
        output, "config: key=[redacted] db=[redacted] env=production\n",
        "{body}"
    );
    support::assert_no_secrets(&body);

    // The steps of a build on the server come before the first one of the deploy, and their output can repeat the
    // site's own command.
    update!(Deployment::query().filter(Deployment::id.eq(deployment.id)) {
        build_commands: BuildCommands {
            install: Some("composer install --key=private-word-9".to_owned()),
            ..Default::default()
        }
    })
    .await?;
    for position in -3..=0i16 {
        create!(DeploymentStep {
            deployment_id: deployment.id,
            position,
            key: format!("build_{}", position + 3),
            label: "Build",
            command: "",
            output: "sh: composer install --key=private-word-9: failed",
        })
        .await?;
    }
    let call_log = call("deploy_log", json!({ "site_id": site.id }));
    let body = mcp(&app, Some(&token.plain_text), call_log).await.json();
    let steps = body["result"]["structuredContent"]["steps"].as_array().unwrap();
    let positions: Vec<_> = steps.iter().map(|step| step["position"].as_i64()).collect();
    assert_eq!(positions, (-3..=1).map(Some).collect::<Vec<_>>());
    assert!(!body.to_string().contains("private-word-9"), "{body}");
    for (tool, args) in [
        ("list_sites", json!({})),
        ("site_status", json!({"site_id":site.id})),
        ("list_env", json!({"site_id":site.id})),
    ] {
        let response = mcp(&app, Some(&token.plain_text), call(tool, args)).await;
        response.assert_ok().assert_json_path("result.isError", false);
        support::assert_no_secrets(&response.json());
    }
    let logs = AuditLog::query().filter(AuditLog::team_id.eq(team.id)).get().await?;
    assert!(logs.iter().any(|entry| entry.action == "deploy_log"));
    support::assert_no_secrets(&json!(logs));

    Ok(())
}

#[laravel::test]
async fn requests_without_a_valid_token_or_from_another_host_are_refused(app: Application) -> laravel::Result<()> {
    mcp(&app, None, call("list_servers", json!({})))
        .await
        .assert_status(401);
    mcp(&app, Some("sokmo_not-a-token"), call("list_servers", json!({})))
        .await
        .assert_status(401);

    let (user, _) = support::owner().await?;
    let token = AccessToken::issue(&user, "claude-read", TokenScope::Read).await?;
    app.post("/mcp")
        .header("host", "evil.example")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .token(&token.plain_text)
        .body(call("list_servers", json!({})))
        .await
        .assert_not_found();
    assert_eq!(AuditLog::query().count().await?, 0);

    Ok(())
}

/// A browser page on another origin is refused before the token is looked up (`last_used_at` stays empty);
/// the panel's own origin from `APP_URL` is allowed, and agents send no `Origin` at all.
#[laravel::test]
async fn requests_from_another_browser_origin_are_refused(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let token = AccessToken::issue(&user, "claude-read", TokenScope::Read).await?;
    let from = |origin: &str| {
        app.post("/mcp")
            .header("origin", origin)
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", "2025-06-18")
            .token(&token.plain_text)
            .body(call("list_servers", json!({})))
    };

    for origin in ["https://attacker.example", "null"] {
        from(origin).await.assert_status(403);
    }
    assert!(AccessToken::find_or_fail(token.token.id).await?.last_used_at.is_none());
    assert_eq!(AuditLog::query().count().await?, 0);

    let own = url::Url::parse(&laravel::config().app.url)
        .map(|url| url.origin().ascii_serialization())
        .unwrap_or_default();
    from(&own).await.assert_ok();

    Ok(())
}

fn https_panel() -> Application {
    app::testing::configure()
        .with_env("APP_URL", "https://localhost")
        .create()
}

#[laravel::test(app=https_panel)]
async fn connect_tool_binds_the_draft_to_the_admin_tokens_user_and_team(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let token = AccessToken::issue(&user, "agent", TokenScope::Admin).await?;
    let result = mcp(&app, Some(&token.plain_text), call("create_connect_command", json!({})))
        .await
        .json();
    let command = &result["result"]["structuredContent"];
    let curl = command["command"].as_str().unwrap();
    assert!(curl.starts_with("curl -fsSL https://localhost/connect/"));
    assert_eq!(command["wget_command"], curl.replacen("curl -fsSL", "wget -qO-", 1));
    assert!(command["expires_at"].is_string());
    let server = Server::first_where(Server::team_id.eq(team.id)).await?.or_abort(500)?;
    let issued = app::models::ConnectToken::for_server(server.id).await?.or_abort(500)?;
    assert_eq!(issued.user_id, user.id);
    assert_eq!(issued.team_id, team.id);
    assert_eq!(server.web_server, WebServer::Nginx);

    let with = async |arguments: serde_json::Value| {
        mcp(&app, Some(&token.plain_text), call("create_connect_command", arguments))
            .await
            .json()
    };
    let refused = with(json!({ "web_server": "apache" })).await;
    assert_eq!(refused["result"]["isError"], true, "{refused}");
    let chosen = with(json!({ "web_server": "caddy" })).await;
    assert!(chosen["result"]["structuredContent"]["command"].is_string());
    let server = Server::first_where(Server::team_id.eq(team.id)).await?.or_abort(500)?;
    assert_eq!(server.web_server, WebServer::Caddy);
    Ok(())
}

#[laravel::test]
async fn an_admin_creates_a_site_with_form_defaults_and_the_same_validation(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = support::owner().await?;
    let mine = Server::factory().recycle(&team).create().await?;
    let foreign = Server::factory().create().await?;
    let database = Server::factory()
        .recycle(&team)
        .create()
        .role(ServerRole::Database)
        .await?;
    let token = AccessToken::issue(&user, "site-admin", TokenScope::Admin).await?;
    let request = |server_id, binary: &str, name: &str, domain: &str| {
        call(
            "create_site",
            json!({
                "server_id":server_id,"binary_name":binary,"repository":"acme/shop","branch":"stable",
                "name":name,"domain":domain,"runtime":"go"
            }),
        )
    };
    for bad in [
        request(foreign.id, "app", "store", "shop.test"),
        request(database.id, "app", "store", "shop.test"),
        request(mine.id, "../app", "store", "shop.test"),
        request(mine.id, "app", "Shop", "shop.test"),
        request(mine.id, "app", "panel-new", "shop.test"),
    ] {
        let body = mcp(&app, Some(&token.plain_text), bad).await.json();
        assert_eq!(body["result"]["isError"], true, "{body}");
    }
    queue.assert_nothing_pushed();
    let result = mcp(
        &app,
        Some(&token.plain_text),
        request(mine.id, "shop", "store", "shop.test"),
    )
    .await
    .json();
    let site = Site::query().filter(Site::team_id.eq(team.id)).first_or_fail().await?;
    assert_eq!(result["result"]["structuredContent"]["site_id"], site.id);
    assert_eq!(site.name, "store");
    assert_eq!(site.slug, "store");
    assert_eq!(site.base_dir(), "/home/store/store");
    let duplicate = mcp(
        &app,
        Some(&token.plain_text),
        request(mine.id, "api", "store", "api.test"),
    )
    .await
    .json();
    assert_eq!(duplicate["result"]["isError"], true, "{duplicate}");
    assert!(duplicate.to_string().contains("Try store-2"), "{duplicate}");
    assert_eq!((site.server_id, site.port, site.workers), (mine.id, 8001, 1));
    assert_eq!(site.health_path, "/up");
    queue.assert_pushed_where::<app::jobs::SetUpSite>(|job| job.site_id == site.id);
    let shop = create!(app::models::Project {
        team: &team,
        name: "Shop"
    })
    .await?;
    let other = Server::factory()
        .recycle(&team)
        .create()
        .role(ServerRole::Database)
        .project_id(shop.id)
        .await?;
    let unknown = call(
        "create_site",
        json!({
            "server_id":mine.id,"project":"Nothing",
            "name":"blog","domain":"blog.test","repository":"acme/shop","branch":"main","runtime":"go","binary_name":"api"
        }),
    );
    let rejected = mcp(&app, Some(&token.plain_text), unknown).await.json();
    assert!(rejected.to_string().contains("No project has this name"), "{rejected}");
    let elsewhere = call(
        "create_site",
        json!({
            "server_id":mine.id,"project":" shop ",
            "name":"blog","domain":"blog.test","repository":"acme/shop","branch":"main","runtime":"go","binary_name":"api"
        }),
    );
    mcp(&app, Some(&token.plain_text), elsewhere).await;
    let blog = Site::first_where(Site::domain.eq("blog.test")).await?.or_abort(500)?;
    assert_eq!(blog.project_id, shop.id);
    let listed = mcp(&app, Some(&token.plain_text), call("list_sites", json!({})))
        .await
        .json();
    let sites = &listed["result"]["structuredContent"]["sites"];
    assert_eq!(sites[0]["domain"], "blog.test");
    assert_eq!(sites[0]["project"], "Shop");
    assert_eq!(sites[1]["project"], "Default");
    let wrong = call(
        "create_site",
        json!({
            "server_id":mine.id,"database":"server","database_server_id":other.id,
            "name":"api","domain":"api.test","repository":"acme/shop","branch":"main","runtime":"go","binary_name":"api"
        }),
    );
    let rejected = mcp(&app, Some(&token.plain_text), wrong).await.json();
    assert_eq!(rejected["result"]["isError"], true);
    assert!(
        rejected
            .to_string()
            .contains("Choose a database server in the same project.")
    );
    let remote = call(
        "create_site",
        json!({
            "server_id":mine.id,"database":"server","database_server_id":database.id,
            "name":"api","domain":"api.test","repository":"acme/shop","branch":"main","runtime":"go","binary_name":"api"
        }),
    );
    let made = mcp(&app, Some(&token.plain_text), remote).await.json();
    let mut api = Site::first_where(Site::domain.eq("api.test")).await?.or_abort(500)?;
    assert_eq!(made["result"]["structuredContent"]["site_id"], api.id);
    assert_eq!(api.database_server_id, Some(database.id));
    update!(api {
        database_network: Some("private")
    })
    .await?;
    let status = mcp(
        &app,
        Some(&token.plain_text),
        call("site_status", json!({"site_id":api.id})),
    )
    .await
    .json();
    assert_eq!(status["result"]["structuredContent"]["database_server"], database.name);
    assert_eq!(status["result"]["structuredContent"]["database_network"], "private");
    Ok(())
}

#[laravel::test]
async fn site_status_says_how_the_backups_are_doing(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let site = Site::factory().recycle(&team).create().await?;
    let token = AccessToken::issue(&user, "read", TokenScope::Read).await?;
    let backups = async || {
        let call = call("site_status", json!({ "site_id": site.id }));
        let answer = mcp(&app, Some(&token.plain_text), call).await.json();
        answer["result"]["structuredContent"]["backups"].clone()
    };
    assert_eq!(backups().await, Value::Null);

    create!(SiteDatabase {
        site: &site,
        name: "shop",
        username: "shop"
    })
    .await?;
    let old = backups().await;
    assert!(
        old["error"]
            .as_str()
            .unwrap()
            .starts_with("Backups need the Sokmo agent on")
    );
    update!(Server::query().filter(Server::id.eq(site.server_id)) {
        ssh_user: "sokmo"
    })
    .await?;
    assert_eq!(backups().await, json!({ "state": "unplanned", "schedule": "off" }));

    let now = laravel::now();
    create!(BackupPlan {
        team_id: team.id,
        site_id: site.id,
        every: BackupEvery::Daily,
        keep_days: 14,
        time_zone: "UTC",
        next_run_at: Some(now.plus(3.hours()).timestamp()),
        turned_on_at: Some(now.minus(3.days()).timestamp()),
    })
    .await?;
    let late = backups().await;
    assert_eq!(
        (&late["state"], &late["schedule"]),
        (&json!("problem"), &json!("daily"))
    );
    assert_eq!(late["keep_days"], 14);
    assert!(late["next_run_at"].is_string() && late["last_good_at"].is_null());
    Ok(())
}

/// A client has no fields of a form, so it gets the reason itself.
#[laravel::test]
async fn set_env_says_that_horizon_needs_the_queue(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    update!(site {
        runtime: Runtime::Php,
        php_version: Some("8.4"),
        setup_status: SetupStatus::Ok,
        environment: format!(
            "QUEUE_CONNECTION=redis\nREDIS_HOST=/run/{}-redis/redis.sock\nREDIS_PORT=0\nREDIS_CLIENT=phpredis\n",
            site.slug
        ),
        horizon: true,
    })
    .await?;
    let admin = AccessToken::issue(&user, "admin-env", TokenScope::Admin).await?;
    let change = json!({ "site_id": site.id, "key": "QUEUE_CONNECTION", "value": "database" });
    let answer = mcp(&app, Some(&admin.plain_text), call("set_env", change)).await;
    answer.assert_see("Choose the usual workers in Settings first");
    let kept = Site::find_or_fail(site.id).await?;
    assert!(kept.environment.as_deref().unwrap().contains("QUEUE_CONNECTION=redis"));
    Ok(())
}

#[laravel::test]
async fn environment_tools_list_only_metadata_and_require_an_admin_for_values(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let site = Site::factory().recycle(&team).create().await?;
    let admin = AccessToken::issue(&user, "admin-env", TokenScope::Admin).await?;
    let reader = AccessToken::issue(&user, "read-env", TokenScope::Read).await?;
    let write = |args: Value| call("set_env", args);
    let get = |key: &str| call("get_env", json!({"site_id":site.id,"key":key}));
    for (key, value) in [("APP_ENV", "staging-private"), ("API_KEY", support::SECRET)] {
        let result = mcp(
            &app,
            Some(&admin.plain_text),
            write(json!({"site_id":site.id,"key":key,"value":value})),
        )
        .await;
        result.assert_ok();
        assert!(!result.json().to_string().contains(value));
        assert_eq!(result.json()["result"]["structuredContent"]["key"], key);
    }
    let list = mcp(
        &app,
        Some(&reader.plain_text),
        call("list_env", json!({"site_id":site.id})),
    )
    .await;
    list.assert_ok();
    assert!(!list.json().to_string().contains("staging-private"));
    support::assert_no_secrets(&list.json());
    assert_eq!(
        list.json()["result"]["structuredContent"],
        json!({"keys":[{"key":"APP_ENV","type":"config"},{"key":"API_KEY","type":"secret"}]})
    );
    for body in [
        get("APP_ENV"),
        write(json!({"site_id":site.id,"key":"APP_ENV","value":"bad"})),
    ] {
        let denied = mcp(&app, Some(&reader.plain_text), body).await;
        assert_eq!(denied.json()["error"]["code"], -32003);
    }
    for body in [
        get("API_KEY"),
        write(json!({"site_id":site.id,"key":"API_KEY","type":"config"})),
        write(json!({"site_id":site.id,"key":"APP_ENV","value":"x\nINJECTED=y"})),
    ] {
        let denied = mcp(&app, Some(&admin.plain_text), body).await;
        denied.assert_ok();
        support::assert_no_secrets(&denied.json());
        assert_eq!(denied.json()["result"]["isError"], true);
    }
    let saved = mcp(
        &app,
        Some(&admin.plain_text),
        write(json!({"site_id":site.id,"key":"API_KEY","type":"config","value":"replacement"})),
    )
    .await;
    saved.assert_dont_see("replacement");
    let shown = mcp(&app, Some(&admin.plain_text), get("API_KEY")).await;
    shown.assert_header("cache-control", "no-store");
    assert_eq!(
        shown.json()["result"]["structuredContent"],
        json!({"value":"replacement"})
    );
    let log = AuditLog::query()
        .filter(AuditLog::action.eq("get_env") & AuditLog::result.eq("succeeded"))
        .first_or_fail()
        .await?;
    assert_eq!(
        log.meta.as_ref().and_then(|meta| meta.get("key")),
        Some(&json!("API_KEY"))
    );
    let logs = AuditLog::query().filter(AuditLog::team_id.eq(team.id)).get().await?;
    assert!(
        logs.iter()
            .any(|log| log.action == "set_env" && log.result == "succeeded")
    );
    support::assert_no_secrets(&json!(logs));
    assert!(!json!(logs).to_string().contains("replacement"));
    Ok(())
}

#[laravel::test]
async fn an_admin_token_still_requires_a_current_manager(app: Application) -> laravel::Result<()> {
    let (user, team) = support::member(TeamRole::Viewer).await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    update!(site {
        environment: "REGION=not-for-viewers\n",
        environment_config_keys: vec!["REGION".to_owned()],
    })
    .await?;
    let token = AccessToken::issue(&user, "former-admin", TokenScope::Admin).await?;
    for body in [
        call("get_env", json!({"site_id":site.id,"key":"REGION"})),
        call("set_env", json!({"site_id":site.id,"key":"REGION","value":"bad"})),
    ] {
        let denied = mcp(&app, Some(&token.plain_text), body).await;
        denied.assert_status(401).assert_dont_see("not-for-viewers");
    }
    Ok(())
}

#[laravel::test]
async fn queue_tools_check_team_and_scope_and_retry_only_one_id(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (user, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    support::seed_secrets(&mut site).await?;
    let name = site.database_name();
    create!(app::models::SiteDatabase {
        site: &site,
        name: &name,
        username: &name
    })
    .await?;
    let other = Site::factory().create().await?;
    let read = AccessToken::issue(&user, "queue-reader", TokenScope::Read).await?;
    let deploy = AccessToken::issue(&user, "queue-deployer", TokenScope::Deploy).await?;
    runner.on_key(
        "site.queue.status",
        sokmo_engine::FakeResponse::ok().stdout(
            json!({"state":"ready","queues":[{"queue":"high","pending":1,"reserved":2,"failed":1,"oldest_seconds":6}],
            "failed":[{"job_id":"42","name":"SendMail","queue":"high","failed_at":"2026-12-01T00:00:00Z",
                "error":format!("{} {}",support::SECRET,support::DATABASE_URL)}]})
            .to_string(),
        ),
    );
    let retry = |site_id, job_id: &str| call("retry_failed_job", json!({"site_id":site_id, "job_id":job_id}));
    let denied = mcp(&app, Some(&read.plain_text), retry(site.id, "42")).await.json();
    assert_eq!(denied["error"]["code"], -32003);
    for input in [retry(other.id, "42"), retry(site.id, "all")] {
        mcp(&app, Some(&deploy.plain_text), input).await.assert_ok();
    }
    assert!(runner.keys().is_empty());
    let status = mcp(
        &app,
        Some(&read.plain_text),
        call("queue_status", json!({"site_id":site.id})),
    )
    .await
    .json();
    assert_eq!(status["result"]["structuredContent"]["queues"][0]["pending"], 1);
    assert_eq!(
        status["result"]["structuredContent"]["failed"][0]["error"],
        "[redacted] [redacted]"
    );
    support::assert_no_secrets(&status);
    update!(site {
        environment: support::own_environment(&site, "").await?
    })
    .await?;
    let result = mcp(&app, Some(&deploy.plain_text), retry(site.id, "42")).await.json();
    assert_eq!(result["result"]["structuredContent"]["job_id"], "42", "{result}");
    assert_eq!(runner.keys(), ["site.queue.status", "site.queue.retry"]);

    // The app keeps its failures in another table than the one that was read.
    let environment = support::own_environment(&site, "DB_QUEUE_FAILED_TABLE=dead_jobs").await?;
    update!(site {
        environment: environment
    })
    .await?;
    let refused = mcp(&app, Some(&deploy.plain_text), retry(site.id, "42")).await.json();
    assert_eq!(refused["result"]["isError"], true);
    let said = refused["result"]["content"][0]["text"].to_string();
    assert!(said.contains("may keep its failed jobs elsewhere"), "{said}");
    update!(site {
        environment_pending_at: laravel::now()
    })
    .await?;
    let refused = mcp(&app, Some(&deploy.plain_text), retry(site.id, "42")).await.json();
    let said = refused["result"]["content"][0]["text"].to_string();
    assert!(said.contains("in progress for this site"), "{said}");
    assert_eq!(runner.keys().len(), 2);
    Ok(())
}

#[laravel::test]
async fn deploy_tools_recheck_the_token_owners_membership_and_role(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    let (user, team) = support::owner().await?;
    let (site, mut releases) = support::site_with_releases(&team, 2).await?;
    support::built_by_run(&mut releases[0], 901).await?;
    let token = AccessToken::issue(&user, "former-owner", TokenScope::Deploy).await?;

    for removed in [false, true] {
        if removed {
            user.teams().detach(team.id).await?;
        } else {
            user.teams()
                .update_join_row(&team, joined!(Membership { role: TeamRole::Viewer }))
                .await?;
        }
        for (tool, args) in [
            ("deploy_site", json!({"site_id":site.id,"sha":releases[0].sha})),
            ("rollback_site", json!({"site_id":site.id,"release_id":releases[0].id})),
            ("restart_daemon", json!({"site_id":site.id,"daemon":"web"})),
        ] {
            let response = mcp(&app, Some(&token.plain_text), call(tool, args)).await;
            response.assert_status(401);
        }
    }
    assert_eq!(Deployment::query().count().await?, 0);
    assert!(runner.keys().is_empty());
    queue.assert_nothing_pushed();
    Ok(())
}

#[laravel::test]
async fn every_site_tool_refuses_another_teams_site(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    let (user, _) = support::owner().await?;
    let token = AccessToken::issue(&user, "admin", TokenScope::Admin).await?;
    let (_, other) = support::owner().await?;
    let (mut site, mut releases) = support::site_with_releases(&other, 2).await?;
    support::built_by_run(&mut releases[0], 901).await?;
    update!(site {
        environment: "REGION=private-region",
        environment_config_keys: vec!["REGION".to_owned()],
    })
    .await?;

    for (tool, args) in [
        ("site_status", json!({"site_id":site.id})),
        ("deploy_log", json!({"site_id":site.id})),
        ("app_log", json!({"site_id":site.id})),
        ("list_env", json!({"site_id":site.id})),
        ("get_env", json!({"site_id":site.id,"key":"REGION"})),
        ("set_env", json!({"site_id":site.id,"key":"REGION","value":"changed"})),
        ("queue_status", json!({"site_id":site.id})),
        ("retry_failed_job", json!({"site_id":site.id,"job_id":"42"})),
        ("run_command", json!({"site_id":site.id,"command":"migrate:status"})),
        ("create_database", json!({"site_id":site.id})),
        ("deploy_site", json!({"site_id":site.id,"sha":releases[0].sha})),
        ("rollback_site", json!({"site_id":site.id,"release_id":releases[0].id})),
        ("restart_daemon", json!({"site_id":site.id,"daemon":"web"})),
    ] {
        let response = mcp(&app, Some(&token.plain_text), call(tool, args)).await;
        response.assert_ok().assert_dont_see("private-region");
        let body = response.json();
        assert_eq!(body["result"]["isError"], true, "{tool}: {body}");
        assert!(
            body.to_string().contains("was not found in this team"),
            "{tool}: {body}"
        );
    }
    let saved = Site::find_or_fail(site.id).await?;
    assert_eq!(saved.environment.as_deref().unwrap(), "REGION=private-region");
    assert_eq!(saved.updated_at, site.updated_at);
    assert_eq!(saved.status, site.status);
    assert_eq!(saved.current_release_id, site.current_release_id);
    assert_eq!(saved.environment_config_keys.0, site.environment_config_keys.0);
    assert_eq!(Deployment::query().count().await?, 0);
    assert_eq!(
        AuditLog::query().filter(AuditLog::team_id.eq(other.id)).count().await?,
        0
    );
    assert!(runner.keys().is_empty());
    queue.assert_nothing_pushed();
    Ok(())
}

#[laravel::test]
async fn expired_and_removed_members_read_tokens_are_rejected_before_use(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let short = AccessToken::issue(&user, "expires", TokenScope::Read).await?;
    let permanent = AccessToken::issue_until(&user, "never", TokenScope::Read, None).await?;
    app.travel(91.days());
    mcp(&app, Some(&short.plain_text), call("list_sites", json!({})))
        .await
        .assert_status(401);
    assert!(AccessToken::find_or_fail(short.token.id).await?.last_used_at.is_none());
    mcp(&app, Some(&permanent.plain_text), call("list_sites", json!({})))
        .await
        .assert_ok();
    user.teams().detach(team.id).await?;
    mcp(&app, Some(&permanent.plain_text), call("list_sites", json!({})))
        .await
        .assert_status(401);
    Ok(())
}

#[laravel::test]
async fn failed_journal_reads_redact_the_last_line(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "site.journal",
        sokmo_engine::FakeResponse::exit(1).stderr(format!(
            "failure with {} {}",
            support::SECRET,
            support::DATABASE_URL
        )),
    );
    let (user, team) = support::owner().await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    support::seed_secrets(&mut site).await?;
    let token = AccessToken::issue(&user, "logs", TokenScope::Read).await?;
    let response = mcp(
        &app,
        Some(&token.plain_text),
        call("app_log", json!({"site_id":site.id})),
    )
    .await;
    response.assert_ok().assert_json_path("result.isError", true);
    support::assert_no_secrets(&response.json());
    assert!(
        response
            .json()
            .to_string()
            .contains("failure with [redacted] [redacted]")
    );
    Ok(())
}

#[laravel::test]
async fn a_program_reads_the_log_like_the_page_does(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (user, team) = support::owner().await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    update!(site {
        environment: "API_TOKEN='not-a-real/one'\n"
    })
    .await?;
    let entry = |cursor: &str, message: &str| {
        json!({
            "__CURSOR": cursor, "__REALTIME_TIMESTAMP": "1704067200000000", "_SYSTEMD_UNIT": "", "MESSAGE": message
        })
        .to_string()
    };
    // In two pieces, and as JSON writes it.
    runner.on_key(
        "site.journal",
        sokmo_engine::FakeResponse::ok()
            .stdout(entry("s=1", "start not-a-r"))
            .stdout(entry("s=2", "eal/one end"))
            .stdout(entry("s=3", r#"{"token":"not-a-real\/one"}"#)),
    );
    let token = AccessToken::issue(&user, "logs", TokenScope::Read).await?;
    let response = mcp(
        &app,
        Some(&token.plain_text),
        call("app_log", json!({"site_id":site.id})),
    )
    .await;
    response.assert_ok();
    let answer = response.json().to_string();
    assert!(!answer.contains("not-a-r") && !answer.contains("eal/one"), "{answer}");
    let lines = &response.json()["result"]["structuredContent"]["lines"];
    let said: Vec<&str> = lines
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|line| line.as_str()?.split_once(' '))
        .map(|line| line.1)
        .collect();
    assert_eq!(
        said,
        ["start [redacted]", "[redacted] end", r#"{"token":"[redacted]"}"#]
    );
    // Only what the account of the site wrote counts, also when Sokmo signs in as root.
    let script = &runner.history()[0].script;
    assert!(script.contains("_UID="), "{script}");
    Ok(())
}

#[laravel::test]
async fn an_old_agent_says_what_a_log_needs(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (user, team) = support::owner().await?;
    let site = Site::factory().recycle(&team).create().await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: "agent-key",
        agent_version: Some("0.7.3"),
    })
    .await?;
    runner.on_key(
        "site.journal",
        sokmo_engine::FakeResponse::exit(1).stderr("usage: sokmo-agent journal"),
    );
    let token = AccessToken::issue(&user, "logs", TokenScope::Read).await?;
    let ask = || {
        mcp(
            &app,
            Some(&token.plain_text),
            call("app_log", json!({"site_id":site.id})),
        )
    };
    let answer = ask().await.json().to_string();
    assert!(answer.contains("needs sokmo-agent 0.7.4 or later"), "{answer}");
    // A newer one has another reason.
    update!(server {
        agent_version: Some("0.12.0")
    })
    .await?;
    let answer = ask().await.json().to_string();
    assert!(
        answer.contains("journalctl failed") && !answer.contains("0.7.4"),
        "{answer}"
    );
    Ok(())
}

#[laravel::test]
async fn rollback_only_accepts_a_kept_noncurrent_release_of_this_site(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (_, other) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 6).await?;
    let mut oldest = releases[0].clone();
    let mut pruned = releases[4].clone();
    update!(oldest { kept_position: 2i32 }).await?;
    update!(pruned {
        kept_position: None::<i32>
    })
    .await?;
    for release in [&oldest, &pruned] {
        support::deployed(&site, release, DeploymentStatus::Succeeded).await?;
    }
    let (_, sibling) = support::site_with_releases(&team, 1).await?;
    let (_, foreign) = support::site_with_releases(&other, 1).await?;
    let token = AccessToken::issue(&owner, "rollback-bot", TokenScope::Deploy).await?;
    let rollback = |id: u64| {
        mcp(
            &app,
            Some(&token.plain_text),
            call("rollback_site", json!({"site_id":site.id,"release_id":id})),
        )
    };
    for (release, reason) in [
        (&sibling[0], "not one of the 5 releases"),
        (&foreign[0], "not one of the 5 releases"),
        (&pruned, "not one of the 5 releases"),
        (&releases[5], "already serving"),
    ] {
        let response = rollback(release.id).await;
        response.assert_ok().assert_json_path("result.isError", true);
        assert!(
            response.json()["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains(reason)
        );
        assert_eq!(
            Site::find_or_fail(site.id).await?.current_release_id,
            site.current_release_id
        );
    }
    queue.assert_nothing_pushed();
    app.assert_database_count("deployments", 2).await;
    let status = mcp(
        &app,
        Some(&token.plain_text),
        call("site_status", json!({"site_id":site.id})),
    )
    .await
    .json();
    let kept = status["result"]["structuredContent"]["releases_kept"]
        .as_array()
        .unwrap();
    assert_eq!(kept.len(), 5);
    assert!(kept.iter().any(|row| row["id"] == oldest.id));
    assert!(!kept.iter().any(|row| row["id"] == pruned.id));
    let response = rollback(oldest.id).await;
    let deployment = site
        .deployments()
        .order_by(Deployment::id.desc())
        .first_or_fail()
        .await?;
    response
        .assert_ok()
        .assert_json_path("result.isError", false)
        .assert_json_path("result.structuredContent.deployment_id", deployment.id);
    assert_eq!(deployment.release_id, oldest.id);
    assert_eq!(deployment.status, app::models::DeploymentStatus::Queued);
    queue.assert_pushed_times::<app::jobs::RunDeployment>(1);
    app.assert_database_has(
        "audit_logs",
        json!({"team_id":team.id,"action":"rollback_site","target":site.domain,
        "actor_type":"agent","actor_name":"rollback-bot","result":"succeeded"}),
    )
    .await;
    Ok(())
}

#[laravel::test]
async fn an_agent_cannot_roll_back_to_a_release_that_never_worked(app: Application) -> laravel::Result<()> {
    use app::models::StepStatus;
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 4).await?;
    let [good, failed, unused, live] = &releases[..] else {
        panic!("four releases")
    };
    support::deployed(&site, live, DeploymentStatus::Succeeded).await?;
    support::deployed(&site, good, DeploymentStatus::Succeeded).await?;
    support::deployed(&site, failed, DeploymentStatus::Succeeded).await?;
    let run = support::deployed(&site, failed, DeploymentStatus::Failed).await?;
    for (position, (key, label, status)) in (1..).zip([
        ("download", "Download the release", StepStatus::Ok),
        ("migrate", "Run migrations", StepStatus::Failed),
        ("switch", "Switch to the new release", StepStatus::Skipped),
    ]) {
        create!(DeploymentStep {
            deployment_id: run.id,
            position,
            key,
            label,
            command: "",
            status
        })
        .await?;
    }
    let token = AccessToken::issue(&owner, "rollback-bot", TokenScope::Deploy).await?;
    let ask = async |tool, args| mcp(&app, Some(&token.plain_text), call(tool, args)).await.json()["result"].clone();

    for (release, reason) in [
        (
            failed,
            "The deploy of this release failed at: Run migrations. Deploy it again instead.",
        ),
        (
            unused,
            "This release was never deployed on this site. Deploy it instead.",
        ),
    ] {
        let answer = ask("rollback_site", json!({"site_id": site.id, "release_id": release.id})).await;
        assert_eq!(answer["isError"], true, "{answer}");
        assert!(
            answer["content"][0]["text"].as_str().unwrap().contains(reason),
            "{answer}"
        );
    }
    queue.assert_nothing_pushed();

    let status = ask("site_status", json!({"site_id": site.id})).await;
    let usable: Vec<_> = status["structuredContent"]["releases_kept"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (row["id"].as_u64().unwrap(), row["can_roll_back"].as_bool()))
        .collect();
    assert_eq!(
        usable,
        [
            (live.id, Some(false)),
            (unused.id, Some(false)),
            (failed.id, Some(false)),
            (good.id, Some(true))
        ]
    );
    assert!(
        status["structuredContent"]["current_release"]
            .get("can_roll_back")
            .is_none()
    );

    let answer = ask("rollback_site", json!({"site_id": site.id, "release_id": good.id})).await;
    assert_eq!(answer["isError"], false, "{answer}");
    queue.assert_pushed_times::<app::jobs::RunDeployment>(1);
    Ok(())
}

#[laravel::test]
async fn revoking_a_working_bearer_token_returns_the_invalid_token_challenge(app: Application) -> laravel::Result<()> {
    let (owner, _) = support::owner().await?;
    let issued = AccessToken::issue(&owner, "reader", TokenScope::Read).await?;
    let list = || mcp(&app, Some(&issued.plain_text), call("list_sites", json!({})));
    list().await.assert_ok().assert_json_path("result.isError", false);
    app.delete(format!("/agents/tokens/{}", issued.token.public_id))
        .acting_as(&owner)
        .await
        .assert_redirect_to("/agents");
    app.assert_model_missing(&issued.token).await;
    let issuer = app::actions::oauth::issuer();
    list().await.assert_status(401).assert_header(
        "www-authenticate",
        &format!(
            r#"Bearer resource_metadata="{issuer}/.well-known/oauth-protected-resource/mcp", error="invalid_token""#
        ),
    );
    Ok(())
}

#[laravel::test]
async fn no_mcp_scope_can_delete_a_site_or_replace_panel_authentication(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (owner, team) = support::owner().await?;
    let site = Site::factory().recycle(&team).create().await?;
    for scope in [TokenScope::Read, TokenScope::Deploy, TokenScope::Admin] {
        let token = AccessToken::issue(&owner, "removal", scope).await?;
        let body = json!({"site_id":site.id, "confirmation":site.name, "drop_database":true});
        let response = mcp(&app, Some(&token.plain_text), call("delete_site", body.clone())).await;
        response.assert_ok();
        assert_eq!(response.json()["error"]["code"], -32602);
        app.delete(format!("/sites/{}", site.public_id))
            .token(&token.plain_text)
            .json(body)
            .await
            .assert_status(401);
        app.assert_model_exists(&site).await;
    }
    assert!(runner.keys().is_empty());
    Ok(())
}

#[laravel::test]
async fn set_env_defaults_to_save_and_can_request_a_restart(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    let (owner, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    update!(site {
        setup_status: app::models::SetupStatus::Ok
    })
    .await?;
    let admin = AccessToken::issue(&owner, "admin", TokenScope::Admin).await?;
    let mut args = json!({"site_id": site.id, "key":"API_TOKEN", "value":support::SECRET});
    for restart in [false, true] {
        if restart {
            args["restart"] = json!(true);
        }
        let result = mcp(&app, Some(&admin.plain_text), call("set_env", args.clone())).await;
        result.assert_ok();
        let answer = &result.json()["result"]["structuredContent"];
        assert_eq!(
            (&answer["key"], &answer["restarts"]),
            (&json!("API_TOKEN"), &json!(restart))
        );
        support::assert_no_secrets(&result.json());
        let saved = Site::find_or_fail(site.id).await?;
        assert_eq!(saved.environment_restart, restart);
        assert_eq!(saved.environment_status(), Some("pending"));
    }
    queue.assert_pushed_times::<app::jobs::PushEnvironment>(2);

    // The app has to answer with the new address before the old login ends, so it restarts unasked.
    let mut site = Site::find_or_fail(site.id).await?;
    support::seed_secrets(&mut site).await?;
    let url = "postgres://shop:other@db.example.com/shop";
    let args = json!({"site_id": site.id, "key": "DATABASE_URL", "value": url});
    let result = mcp(&app, Some(&admin.plain_text), call("set_env", args)).await;
    assert_eq!(result.json()["result"]["structuredContent"]["restarts"], true);
    assert!(Site::find_or_fail(site.id).await?.environment_restart);
    assert!(runner.keys().is_empty());
    Ok(())
}

#[laravel::test]
async fn a_site_limited_token_reaches_only_its_sites(app: Application) -> laravel::Result<()> {
    let (user, team) = support::member(TeamRole::Owner).await?;
    let (allowed, _) = support::site_with_releases(&team, 1).await?;
    let (hidden, _) = support::site_with_releases(&team, 1).await?;
    let mut token = AccessToken::issue(&user, "limited", TokenScope::Admin).await?;
    token.token.limit_to_sites(&[allowed.id]).await?;
    let send = |tool: &'static str, arguments: Value| mcp(&app, Some(&token.plain_text), call(tool, arguments));

    let sites = send("list_sites", json!({})).await.json();
    let sites = sites["result"]["structuredContent"]["sites"]
        .as_array()
        .cloned()
        .unwrap();
    assert_eq!(sites.len(), 1);
    assert_eq!(sites[0]["id"], allowed.id);

    let servers = send("list_servers", json!({})).await.json();
    let servers = servers["result"]["structuredContent"]["servers"]
        .as_array()
        .cloned()
        .unwrap();
    assert_eq!(servers.len(), 1);
    assert_eq!(servers[0]["id"], allowed.server_id);
    let metrics = send("server_metrics", json!({"server_id": allowed.server_id}))
        .await
        .json();
    assert_eq!(metrics["result"]["structuredContent"]["server_id"], allowed.server_id);

    let status = send("site_status", json!({ "site_id": allowed.id })).await.json();
    assert_ne!(status["result"]["isError"], true);

    let sha = "a".repeat(40);
    for (tool, arguments) in [
        ("server_metrics", json!({"server_id": hidden.server_id})),
        ("run_command", json!({"site_id":hidden.id,"command":"queue:restart"})),
        ("create_database", json!({"site_id":hidden.id})),
        ("site_status", json!({ "site_id": hidden.id })),
        ("deploy_log", json!({ "site_id": hidden.id })),
        ("app_log", json!({ "site_id": hidden.id })),
        ("list_env", json!({ "site_id": hidden.id })),
        ("queue_status", json!({ "site_id": hidden.id })),
        ("get_env", json!({ "site_id": hidden.id, "key": "APP_NAME" })),
        (
            "set_env",
            json!({ "site_id": hidden.id, "key": "APP_NAME", "value": "x", "type": "config" }),
        ),
        ("deploy_site", json!({ "site_id": hidden.id, "sha": sha })),
        ("rollback_site", json!({ "site_id": hidden.id, "release_id": 1 })),
        ("restart_daemon", json!({ "site_id": hidden.id, "daemon": "web" })),
        ("retry_failed_job", json!({ "site_id": hidden.id, "job_id": "1" })),
    ] {
        let body = send(tool, arguments).await.json();
        assert_eq!(body["result"]["isError"], true, "{tool}: {body}");
        assert!(
            body["result"]["content"][0]["text"]
                .as_str()
                .is_some_and(|text| text.contains("not found")),
            "{tool}: {body}"
        );
    }

    for tool in [
        "create_site",
        "create_connect_command",
        "list_repositories",
        "list_branches",
        "inspect_repository",
        "dns_status",
    ] {
        let body = send(tool, json!({})).await.json();
        assert_eq!(body["error"]["data"]["limited_to_sites"], true, "{tool}: {body}");
    }

    Ok(())
}

#[laravel::test]
async fn each_token_has_its_own_request_limit(app: Application) -> laravel::Result<()> {
    // A slow machine must not get an attempt back.
    app.freeze_time();
    let (user, _) = support::member(TeamRole::Owner).await?;
    let busy = AccessToken::issue(&user, "busy", TokenScope::Read).await?;
    let calm = AccessToken::issue(&user, "calm", TokenScope::Read).await?;
    for _ in 0..120 {
        laravel::rate_limit::hit(
            &format!("mcp:token:{}", busy.token.id),
            laravel::rate_limit::Limit::per_minute(120),
        )
        .await?;
    }

    let limited = mcp(&app, Some(&busy.plain_text), call("list_sites", json!({}))).await;
    limited.assert_status(429).assert_header("retry-after", "1");
    mcp(&app, Some(&calm.plain_text), call("list_sites", json!({})))
        .await
        .assert_ok();

    app.travel(1.minutes());
    mcp(&app, Some(&busy.plain_text), call("list_sites", json!({})))
        .await
        .assert_ok();

    Ok(())
}

#[laravel::test]
async fn restarts_in_the_panel_and_through_agents_count_together(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("site.restart", sokmo_engine::FakeResponse::ok().stdout("active"));
    let (owner, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let token = AccessToken::issue(&owner, "deploys", TokenScope::Deploy).await?;
    let args = json!({ "site_id": site.id, "daemon": "web" });
    let agent = async || {
        let answer = mcp(&app, Some(&token.plain_text), call("restart_daemon", args.clone())).await;
        answer.json()["result"].clone()
    };
    let panel = async || {
        app.post(format!("/sites/{}/restart", site.public_id))
            .acting_as(&owner)
            .json(json!({ "daemon": "web" }))
            .await
    };
    for _ in 0..19 {
        panel().await.assert_redirect();
    }
    assert_ne!(agent().await["isError"], true);
    let refused = agent().await;
    assert_eq!(refused["isError"], true, "{refused}");
    assert!(refused.to_string().contains("too many restarts"), "{refused}");
    panel().await.assert_status(422);
    assert_eq!(runner.keys().len(), 20);

    app.travel(1.minutes());
    panel().await.assert_redirect();
    Ok(())
}

#[laravel::test]
async fn dns_status_names_the_records_of_both_addresses(app: Application) -> laravel::Result<()> {
    struct OneOldRecord;
    #[async_trait::async_trait]
    impl app::services::dns::Resolver for OneOldRecord {
        async fn addresses(&self, _: &str) -> laravel::Result<Vec<std::net::IpAddr>> {
            Ok(vec!["203.0.113.8".parse()?, "2001:db8::9".parse()?])
        }
    }
    app.swap_as(std::sync::Arc::new(OneOldRecord) as std::sync::Arc<dyn app::services::dns::Resolver>);
    let (user, team) = support::owner().await?;
    let mut server = Server::factory().recycle(&team).create().await?;
    update!(server {
        ip_address: "203.0.113.8".parse::<std::net::IpAddr>()?,
        second_ip_address: Some("2001:db8::8".parse::<std::net::IpAddr>()?),
        second_ip_answers: Some(true)
    })
    .await?;
    let token = AccessToken::issue(&user, "dns", TokenScope::Read).await?;
    let send = async |tool, args| {
        let body = mcp(&app, Some(&token.plain_text), call(tool, args)).await.json();
        body["result"]["structuredContent"].clone()
    };
    assert_eq!(
        send(
            "dns_status",
            json!({ "server_id": server.id, "domain": "shop.example.com" })
        )
        .await,
        json!({
            "addresses": ["203.0.113.8", "2001:db8::9"],
            "status": "elsewhere",
            "record_type": "A",
            "name": "shop.example.com",
            "value": "203.0.113.8",
            "records": [
                { "record_type": "A", "value": "203.0.113.8", "optional": false, "found": true },
                { "record_type": "AAAA", "value": "2001:db8::8", "optional": true, "found": false },
            ],
            "wrong": [{ "record_type": "AAAA", "address": "2001:db8::9" }],
            "advice": "The AAAA record points to 2001:db8::9. Change it to 2001:db8::8 or remove it.",
        })
    );
    let servers = send("list_servers", json!({})).await;
    assert_eq!(servers["servers"][0]["second_ip_address"], "2001:db8::8");
    Ok(())
}

/// Cloudflare's own records are right. An AI client that is told to change them would take the site away.
#[laravel::test]
async fn dns_status_calls_no_record_of_cloudflare_wrong(app: Application) -> laravel::Result<()> {
    struct Proxied;
    #[async_trait::async_trait]
    impl app::services::dns::Resolver for Proxied {
        async fn addresses(&self, name: &str) -> laravel::Result<Vec<std::net::IpAddr>> {
            let second = if name.starts_with("old.") {
                "2001:db8::9"
            } else {
                "104.16.0.10"
            };
            Ok(vec!["104.16.0.9".parse()?, second.parse()?])
        }
    }
    app.swap_as(std::sync::Arc::new(Proxied) as std::sync::Arc<dyn app::services::dns::Resolver>);
    let (user, team) = support::owner().await?;
    let mut server = Server::factory().recycle(&team).create().await?;
    update!(server {
        ip_address: "203.0.113.8".parse::<std::net::IpAddr>()?
    })
    .await?;
    let token = AccessToken::issue(&user, "dns", TokenScope::Read).await?;
    let question = json!({ "server_id": server.id, "domain": "shop.example.com" });
    let body = mcp(&app, Some(&token.plain_text), call("dns_status", question))
        .await
        .json();
    let answer = &body["result"]["structuredContent"];
    assert_eq!((&answer["status"], &answer["wrong"]), (&json!("proxied"), &json!([])));
    assert_eq!(
        answer["advice"],
        "It goes through Cloudflare, which hides the server behind it. Let its record there lead to 203.0.113.8."
    );
    // Beside it, a record that leads elsewhere is still wrong, and only that one.
    let question = json!({ "server_id": server.id, "domain": "old.example.com" });
    let body = mcp(&app, Some(&token.plain_text), call("dns_status", question))
        .await
        .json();
    let answer = &body["result"]["structuredContent"];
    assert_eq!(answer["status"], "elsewhere");
    assert_eq!(
        answer["wrong"],
        json!([{ "record_type": "AAAA", "address": "2001:db8::9" }])
    );
    assert_eq!(answer["advice"], "The AAAA record points to 2001:db8::9. Remove it.");
    Ok(())
}

#[laravel::test]
async fn server_metrics_uses_only_stored_team_measurements(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (user, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let other = Server::factory().create().await?;
    let token = AccessToken::issue(&user, "metrics", TokenScope::Read).await?;
    let send = |args| mcp(&app, Some(&token.plain_text), call("server_metrics", args));
    let latest = || send(json!({"server_id":server.id}));

    let hidden = send(json!({"server_id":other.id})).await.json();
    let missing = send(json!({"server_id":0})).await.json();
    assert_eq!(hidden["result"]["isError"], true);
    assert_eq!(hidden["result"], missing["result"]);
    let empty = latest().await.json();
    assert_eq!(empty["result"]["structuredContent"]["status"], "missing");
    assert!(empty["result"]["structuredContent"]["latest"].is_null());
    let invalid = send(json!({"server_id":server.id,"window":"7d"})).await.json();
    assert_eq!(invalid["result"]["isError"], true);

    app.freeze_second();
    for i in 0..60 {
        create!(ServerMetric {
            server_id: server.id,
            captured_at: laravel::now().minus((i * 5).minutes()),
            cpus: Some(4),
            load_1m: Some(2.0),
            load_5m: Some(1.5),
            root_used_percent: Some(20i16),
            home_used_percent: Some(60i16),
            mem_used_percent: Some(40i16),
            uptime_seconds: Some(90000i64 - i * 300),
            errors: Some(support::SECRET),
        })
        .await?;
    }
    let body = latest().await.json();
    support::assert_no_secrets(&body);
    let data = &body["result"]["structuredContent"];
    assert_eq!(data["status"], "fresh");
    assert_eq!(data["window"], "1h");
    assert_eq!(data["latest"]["captured_at"], laravel::now().timestamp().to_string());
    assert_eq!(data["latest"]["cpu_percent"], 50.0);
    assert_eq!(data["latest"]["load_5m"], 1.5);
    assert_eq!(data["latest"]["disk_used_percent"], 60);
    assert_eq!(data["latest"]["mem_used_percent"], 40);
    assert_eq!(data["latest"]["uptime_seconds"], 90000);
    assert_eq!(data["history"].as_array().unwrap().len(), 13);
    assert_eq!(data["history"][0]["uptime_seconds"], 86400);

    let day = send(json!({"server_id":server.id,"window":"24h"})).await.json();
    let history = day["result"]["structuredContent"]["history"].as_array().unwrap();
    assert!((14..=49).contains(&history.len()));
    assert_eq!(history.last().unwrap()["uptime_seconds"], 90000);
    app.travel(2.hours());
    let stale = latest().await.json();
    let stale = &stale["result"]["structuredContent"];
    assert_eq!(stale["status"], "stale");
    assert_eq!(stale["latest"], data["latest"]);
    assert_eq!(stale["history"], json!([]));
    assert!(runner.keys().is_empty());
    Ok(())
}

#[laravel::test]
async fn commands_require_deploy_and_redact_before_truncating(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (user, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    support::seed_secrets(&mut site).await?;
    let read = AccessToken::issue(&user, "read", TokenScope::Read).await?;
    let deploy = AccessToken::issue(&user, "deploy", TokenScope::Deploy).await?;
    let run = |command: &str| call("run_command", json!({"site_id":site.id,"command":command}));
    let denied = mcp(&app, Some(&read.plain_text), run("migrate:status")).await.json();
    assert_eq!(denied["error"]["code"], -32003);
    for command in ["migrate --force", "queue:flush", "queue:restart; id", support::SECRET] {
        let body = mcp(&app, Some(&deploy.plain_text), run(command)).await.json();
        assert_eq!(body["result"]["isError"], true);
        assert!(body.to_string().contains("migrate:status"));
        assert!(body.to_string().contains("queue:restart"));
        support::assert_no_secrets(&body);
    }
    assert!(runner.keys().is_empty());
    runner.on_script(
        "migrate:status",
        sokmo_engine::FakeResponse::ok()
            .stdout(support::DATABASE_URL)
            .stderr(support::SECRET)
            .stdout("🛠".repeat(3000)),
    );
    let body = mcp(&app, Some(&deploy.plain_text), run("migrate:status")).await.json();
    support::assert_no_secrets(&body);
    let data = &body["result"]["structuredContent"];
    assert_eq!(data["truncated"], true);
    let output = data["output"].as_str().unwrap();
    assert!(output.starts_with("[redacted]\n[redacted]\n"));
    assert!((8189..=8192).contains(&output.len()));
    let command = &runner.history()[0];
    assert!(
        command
            .script
            .starts_with(&format!("exec runuser -u {} -- sh -c ", site.unix_user()))
    );
    assert!(command.script.contains(&site.base_dir()));
    assert!(command.script.contains("/current"));
    assert_eq!(command.timeout.as_secs(), 20);
    app.assert_database_has(
        "audit_logs",
        json!({"action":"run_command","result":"succeeded","target":site.domain}),
    )
    .await;
    runner.on_script(
        "queue:restart",
        sokmo_engine::FakeResponse::exit(1).stderr(support::SECRET),
    );
    let failed = mcp(&app, Some(&deploy.plain_text), run("queue:restart")).await.json();
    assert_eq!(failed["result"]["isError"], true);
    support::assert_no_secrets(&failed);
    let entries = AuditLog::query()
        .filter(AuditLog::action.eq("run_command"))
        .get()
        .await?;
    let success = entries.iter().find(|entry| entry.result == "succeeded").unwrap();
    assert_eq!(success.meta.as_ref().unwrap()["command"], "migrate:status");
    support::assert_no_secrets(&json!(entries));
    Ok(())
}

#[laravel::test]
async fn commands_check_the_runtime_release_and_active_deployments(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (user, team) = support::owner().await?;
    let (mut site, releases) = support::site_with_releases(&team, 1).await?;
    update!(site { runtime: Runtime::Go }).await?;
    let empty = Site::factory().recycle(&team).create().await?;
    let token = AccessToken::issue(&user, "deploy", TokenScope::Deploy).await?;
    let run = |site_id, command: &str| {
        mcp(
            &app,
            Some(&token.plain_text),
            call("run_command", json!({"site_id":site_id,"command":command})),
        )
    };
    assert_eq!(run(empty.id, "queue:restart").await.json()["result"]["isError"], true);
    let refused = run(site.id, "migrate:status").await.json();
    assert_eq!(refused["result"]["isError"], true);
    assert!(refused.to_string().contains("queue:restart"));

    let mut deployment = create!(Deployment {
        team: &team,
        site: &site,
        release: &releases[0],
        trigger: Trigger::Manual,
        actor: "Acme",
    })
    .await?;
    for status in [DeploymentStatus::Queued, DeploymentStatus::Running] {
        update!(deployment { status }).await?;
        let busy = run(site.id, "queue:restart").await.json();
        assert_eq!(busy["result"]["isError"], true);
        assert!(busy.to_string().contains("deploy"));
    }
    assert!(runner.keys().is_empty());
    update!(deployment {
        status: DeploymentStatus::Succeeded
    })
    .await?;
    let ok = run(site.id, "queue:restart").await.json();
    assert_eq!(ok["result"]["structuredContent"]["command"], "queue:restart");
    assert_eq!(runner.keys(), ["site.command"]);
    Ok(())
}

#[laravel::test]
async fn create_database_queues_panel_setup_only_for_an_admin_and_never_returns_credentials(
    app: Application,
) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = support::owner().await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    let admin = AccessToken::issue(&user, "admin", TokenScope::Admin).await?;
    let site_id = site.id;
    let setup = || call("create_database", json!({"site_id":site_id}));
    for (name, scope) in [("read", TokenScope::Read), ("deploy", TokenScope::Deploy)] {
        let token = AccessToken::issue(&user, name, scope).await?;
        let denied = mcp(&app, Some(&token.plain_text), setup()).await.json();
        assert_eq!(denied["error"]["code"], -32003);
    }
    let bad = call("create_database", json!({"site_id":site.id,"password":support::SECRET}));
    let refused = mcp(&app, Some(&admin.plain_text), bad).await.json();
    assert_eq!(refused["result"]["isError"], true);
    support::assert_no_secrets(&refused);
    update!(site { database: "none" }).await?;
    let none = mcp(&app, Some(&admin.plain_text), setup()).await.json();
    assert_eq!(none["result"]["isError"], true);
    update!(site {
        database: "local",
        setup_status: SetupStatus::Running
    })
    .await?;
    let busy = mcp(&app, Some(&admin.plain_text), setup()).await.json();
    assert_eq!(busy["result"]["isError"], true);
    queue.assert_nothing_pushed();
    update!(site {
        setup_status: SetupStatus::Failed,
        environment: format!("API_KEY={}", support::SECRET)
    })
    .await?;
    let body = mcp(&app, Some(&admin.plain_text), setup()).await.json();
    support::assert_no_secrets(&body);
    assert!(!body.to_string().contains("password"));
    let data = &body["result"]["structuredContent"];
    assert_eq!(data["database"], site.database_name());
    assert!(data["connection_details"].as_str().unwrap().contains("Database tab"));
    queue.assert_pushed_where::<app::jobs::SetUpSite>(|job| job.site_id == site.id);
    app.assert_database_has(
        "audit_logs",
        json!({"action":"site.setup","target":site.domain,"result":"queued"}),
    )
    .await;
    app.assert_database_has(
        "audit_logs",
        json!({"action":"create_database","target":site.domain,"result":"succeeded"}),
    )
    .await;
    let name = site.database_name();
    create!(SiteDatabase {
        site: &site,
        name: &name,
        username: &name
    })
    .await?;
    let duplicate = mcp(&app, Some(&admin.plain_text), setup()).await.json();
    assert_eq!(duplicate["result"]["isError"], true);
    queue.assert_pushed_times::<app::jobs::SetUpSite>(1);
    Ok(())
}

#[laravel::test]
async fn a_deploy_waits_for_a_command_to_finish(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 1).await?;
    let token = AccessToken::issue(&user, "deploy", TokenScope::Deploy).await?;
    let mut remote = support::FakeRemote::new();
    let pause = remote.pause("site.command");
    remote.install(&app);
    let command = mcp(
        &app,
        Some(&token.plain_text),
        call("run_command", json!({"site_id":site.id,"command":"migrate:status"})),
    );
    tokio::pin!(command);
    tokio::select! {
        _ = &mut command => panic!("command did not pause"),
        () = pause.started.notified() => {}
    }

    let deploy = || {
        mcp(
            &app,
            Some(&token.plain_text),
            call("deploy_site", json!({"site_id":site.id,"sha":releases[0].sha})),
        )
    };
    assert_eq!(deploy().await.json()["result"]["isError"], true);
    queue.assert_nothing_pushed();
    pause.resume.notify_one();
    assert_eq!(command.await.json()["result"]["isError"], false);
    assert_eq!(deploy().await.json()["result"]["isError"], false);
    queue.assert_pushed_times::<app::jobs::RunDeployment>(1);
    Ok(())
}

#[laravel::test]
async fn site_status_says_where_a_site_that_is_down_stops(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (user, team) = support::member(TeamRole::Owner).await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let token = AccessToken::issue(&user, "status", TokenScope::Read).await?;
    let look = json!({
        "web_server": { "state": "running", "since": null },
        "app": { "state": "failed", "since": null },
        "answer": 0,
        "postgres": null,
        "login": null,
        "log_read": true,
        "error": { "line": "panic: no config", "count": 3, "more": false, "first": 1, "last": 2 },
    });
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("site.look", sokmo_engine::FakeResponse::ok().stdout(look.to_string()));
    let stops = async || {
        mcp(
            &app,
            Some(&token.plain_text),
            call("site_status", json!({"site_id": site.id})),
        )
        .await
        .json()["result"]["structuredContent"]["stops_at"]
            .clone()
    };
    assert_eq!(stops().await, Value::Null);

    let now = laravel::now().timestamp();
    create!(SiteMonitor {
        site_id: site.id,
        failing_since: now,
    })
    .await?;
    update!(Site::query().filter(Site::id.eq(site.id)) {
        status: SiteStatus::Down
    })
    .await?;
    update!(app::models::Server::query().filter(app::models::Server::id.eq(site.server_id)) {
        ssh_user: "sokmo",
        agent_private_key: "test-key",
        agent_version: "0.15.0",
    })
    .await?;

    assert_eq!(
        stops().await,
        json!({
            "reason": "The app stopped by itself.",
            "asked_at": now.to_string(),
            "last_error": "panic: no config",
            "last_error_count": 3,
        })
    );
    Ok(())
}

#[laravel::test]
async fn a_new_site_language_is_reported_and_work_is_refused(app: Application) -> laravel::Result<()> {
    use laravel::db;

    let (user, team) = support::owner().await?;
    let (future, releases) = support::site_with_releases(&team, 1).await?;
    let (mut known, _) = support::site_with_releases(&team, 1).await?;
    update!(known {
        server_id: future.server_id
    })
    .await?;
    let id = future.id.cast_signed();
    db::query!("UPDATE sites SET runtime = 'future' WHERE id = {id}")
        .update()
        .await?;
    let token = AccessToken::issue(&user, "language", TokenScope::Admin).await?;
    let ask = async |tool: &str, args| {
        mcp(&app, Some(&token.plain_text), call(tool, args))
            .await
            .assert_ok()
            .json()["result"]
            .clone()
    };
    let message =
        "The language of this site is unknown. A newer version of Sokmo saved it. Update Sokmo to change this site.";
    let list = ask("list_sites", json!({"server_id": future.server_id})).await;
    let rows = list["structuredContent"]["sites"].as_array().unwrap();
    let row = |site: &Site| rows.iter().find(|row| row["id"] == site.id).unwrap();
    assert_eq!(row(&known)["runtime"], "rust");
    assert_eq!(row(&known)["name"], known.name);
    assert_eq!(row(&future)["runtime"], "unknown");
    assert_eq!(row(&future)["runtime_error"], message);
    let status = ask("site_status", json!({"site_id":future.id})).await;
    assert_eq!(status["structuredContent"]["site"], *row(&future));
    for (tool, args) in [
        ("deploy_site", json!({"site_id":future.id,"sha":releases[0].sha})),
        (
            "rollback_site",
            json!({"site_id":future.id,"release_id":releases[0].id}),
        ),
        ("restart_daemon", json!({"site_id":future.id,"daemon":"web"})),
        ("run_command", json!({"site_id":future.id,"command":"migrate:status"})),
        ("set_env", json!({"site_id":future.id,"key":"REGION","value":"changed"})),
        ("app_log", json!({"site_id":future.id})),
        ("queue_status", json!({"site_id":future.id})),
        ("create_database", json!({"site_id":future.id})),
        (
            "set_visitors",
            json!({"server_id":future.server_id,"question":"domain","answer":"site","site_id":future.id}),
        ),
    ] {
        let refusal = ask(tool, args).await;
        assert_eq!(refusal["isError"], true, "{refusal}");
        assert!(
            refusal["content"][0]["text"].as_str().unwrap().contains(message),
            "{refusal}"
        );
    }
    Ok(())
}
