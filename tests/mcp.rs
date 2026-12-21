mod support;

use app::models::{
    AccessToken, AuditLog, DaemonKind, Deployment, DeploymentStep, Membership, Provider, Server, ServerRole, Site,
    StepStatus, TeamRole, TokenScope, Trigger,
};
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
            message: "The disk is full".into(),
            action: "Free disk space.".into()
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
    assert_eq!(detail["findings"], json!(["The disk is full"]));
    let output = body["result"]["structuredContent"]["steps"][0]["output"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert_eq!(
        output, "config: key=[redacted] db=[redacted] env=production\n",
        "{body}"
    );
    support::assert_no_secrets(&body);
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
        .assert_status(403);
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
    assert_eq!(site.base_dir(), "/home/shop/store");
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
    queue.assert_pushed_where::<app::jobs::SetUpSite>(|job| job.site.id == site.id);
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
    let result = mcp(&app, Some(&deploy.plain_text), retry(site.id, "42")).await.json();
    assert_eq!(result["result"]["structuredContent"]["job_id"], "42");
    assert_eq!(runner.keys(), ["site.queue.status", "site.queue.retry"]);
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
async fn rollback_only_accepts_a_kept_noncurrent_release_of_this_site(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (_, other) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 6).await?;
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
        (&releases[0], "not one of the 5 releases"),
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
    app.assert_database_empty("deployments").await;
    let response = rollback(releases[4].id).await;
    let deployment = site.deployments().first_or_fail().await?;
    response
        .assert_ok()
        .assert_json_path("result.isError", false)
        .assert_json_path("result.structuredContent.deployment_id", deployment.id);
    assert_eq!(deployment.release_id, releases[4].id);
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
        assert_eq!(result.json()["result"]["structuredContent"]["key"], "API_TOKEN");
        support::assert_no_secrets(&result.json());
        let saved = Site::find_or_fail(site.id).await?;
        assert_eq!(saved.environment_restart, restart);
        assert_eq!(saved.environment_status(), Some("pending"));
    }
    queue.assert_pushed_times::<app::jobs::PushEnvironment>(2);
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

    let status = send("site_status", json!({ "site_id": allowed.id })).await.json();
    assert_ne!(status["result"]["isError"], true);

    let sha = "a".repeat(40);
    for (tool, arguments) in [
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
        "dns_status",
    ] {
        let body = send(tool, json!({})).await.json();
        assert_eq!(body["error"]["data"]["limited_to_sites"], true, "{tool}: {body}");
    }

    Ok(())
}

#[laravel::test]
async fn each_token_has_its_own_request_limit(app: Application) -> laravel::Result<()> {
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
