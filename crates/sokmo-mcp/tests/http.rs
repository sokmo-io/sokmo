//! The MCP endpoint end to end: HTTP request in, JSON-RPC response out, audit entries recorded.

use std::sync::Arc;

use bytes::Bytes;
use http::{Request, StatusCode};
use http_body_util::{BodyExt, Full};
use serde_json::{Value, json};
use sokmo_mcp::memory::{InMemoryAudit, InMemoryPanel, InMemoryVerifier};
use sokmo_mcp::{
    Arrival, ArrivalWay, AuditOutcome, Caller, Daemon, DaemonKind, DeployLog, Deployment, DeploymentStatus,
    DeploymentStep, FailureKind, HealthCheck, McpConfig, McpService, Member, MemberRole, Provider, Release, Runtime,
    Scope, Server, ServerDatabase, ServerStatus, Site, SiteState, SiteStatus, StepStatus, Trigger,
};
use tower::ServiceExt;

const READ_TOKEN: &str = "sokmo_read_8f2c";
const DEPLOY_TOKEN: &str = "sokmo_deploy_1a9e";
const OTHER_TEAM_TOKEN: &str = "sokmo_other_77d0";
const LEGACY_VERSION: &str = "2025-06-18";

type Service = McpService<InMemoryPanel, InMemoryVerifier, InMemoryAudit>;

fn caller(team_id: i64, token_name: &str, scope: Scope) -> Caller {
    Caller {
        team_id,
        token_name: token_name.to_owned(),
        scope,
        sites: None,
    }
}

fn release(id: i64, sha: &str) -> Release {
    Release {
        id,
        sha: sha.to_owned(),
        message: format!("Release {id}"),
        built_with: (id == 2).then(|| "Go 1.27.1".to_owned()),
        can_roll_back: None,
        created_at: "2026-12-18T10:00:00Z".to_owned(),
    }
}

fn site(id: i64, domain: &str, server_id: i64) -> Site {
    Site {
        project: "Default".to_owned(),
        id,
        name: "Shop".to_owned(),
        domain: domain.to_owned(),
        server_id,
        server_name: "sg-prod-1".to_owned(),
        repository: "acme/shop".to_owned(),
        branch: "main".to_owned(),
        runtime: Runtime::Rust,
        runtime_error: None,
        php_version: None,
        database_kind: Some("postgresql".to_owned()),
        status: SiteState::Up,
        current_release_sha: Some("b2c3d4e".to_owned()),
        last_check: Some(HealthCheck {
            status_code: Some(200),
            response_ms: Some(42),
            checked_at: "2026-12-19T09:00:00Z".to_owned(),
        }),
    }
}

fn site_status(site: Site) -> SiteStatus {
    SiteStatus {
        release_unknown: false,
        running_sha: None,
        database_server: None,
        database_network: None,
        database_stopped: None,
        setup: None,
        backups: None,
        arrival: Arrival {
            how: ArrivalWay::Direct,
            proxies: vec![],
            suggested: None,
            note: None,
        },
        site,
        current_release: Some(release(2, "b2c3d4e")),
        last_deployment: None,
        daemons: vec![
            Daemon {
                kind: DaemonKind::Web,
                unit_name: "shop-web.service".to_owned(),
                last_run_at: None,
                stopped_at: None,
                status: "active".to_owned(),
            },
            Daemon {
                kind: DaemonKind::Worker,
                unit_name: "shop-worker.service".to_owned(),
                last_run_at: None,
                stopped_at: None,
                status: "failed".to_owned(),
            },
            Daemon {
                kind: DaemonKind::Scheduler,
                unit_name: "shop-scheduler.timer".to_owned(),
                status: "inactive".to_owned(),
                last_run_at: Some("2026-12-22T11:45:00Z".to_owned()),
                stopped_at: Some("2026-12-22T11:55:00Z".to_owned()),
            },
        ],
        releases_kept: vec![release(2, "b2c3d4e"), release(1, "a1b2c3d")],
        changed_before: None,
        stops_at: None,
    }
}

fn finished_deploy(id: i64) -> DeployLog {
    DeployLog {
        deployment: Deployment {
            id,
            sha: Some("b2c3d4e".to_owned()),
            message: Some("Release 2".to_owned()),
            built_with: Some("Go 1.27.1".to_owned()),
            trigger: Trigger::Push,
            actor: "GitHub".to_owned(),
            status: DeploymentStatus::Succeeded,
            cause: None,
            build_stopped: false,
            findings: Vec::new(),
            finding_details: Vec::new(),
            restored_healthy: None,
            started_at: Some("2026-12-18T10:00:00Z".to_owned()),
            finished_at: Some("2026-12-18T10:01:00Z".to_owned()),
        },
        steps: vec![DeploymentStep {
            position: 1,
            key: "download".to_owned(),
            label: "Download artifact".to_owned(),
            status: StepStatus::Ok,
            output: "downloaded 4.2 MB".to_owned(),
            duration_ms: Some(900),
        }],
    }
}

struct Fixture {
    service: Service,
    audit: Arc<InMemoryAudit>,
}

fn fixture() -> Fixture {
    let server = Server {
        project: "Default".into(),
        id: 1,
        name: "sg-prod-1".to_owned(),
        ip_address: "203.0.113.10".to_owned(),
        second_ip_address: None,
        role: "app_database".to_owned(),
        accepts_new_sites: true,
        new_site_refusal: None,
        databases: vec![ServerDatabase {
            kind: "postgresql".to_owned(),
            version: "18".to_owned(),
            state: "ready".to_owned(),
            stopped: None,
        }],
        provider: Provider::Digitalocean,
        size_label: Some("2 vCPU / 4 GB".to_owned()),
        status: ServerStatus::Ready,
        visitors: None,
        provision_step: 7,
    };
    let journal = (1..=600).map(|line| format!("line {line}")).collect();
    let panel = InMemoryPanel::new()
        .with_server(1, server)
        .with_member(
            1,
            Member {
                name: "Anna".to_owned(),
                role: MemberRole::Deployer,
                last_active_at: None,
            },
        )
        .with_site(
            1,
            site_status(site(10, "shop.example.com", 1)),
            vec![finished_deploy(5)],
        )
        .with_site(2, site_status(site(20, "other.example.com", 9)), Vec::new())
        .with_journal(10, DaemonKind::Web, journal);
    let verifier = InMemoryVerifier::new()
        .with_token("sokmo_admin", caller(1, "admin", Scope::Admin))
        .with_token(READ_TOKEN, caller(1, "claude-read", Scope::Read))
        .with_token(DEPLOY_TOKEN, caller(1, "claude-deploy", Scope::Deploy))
        .with_token(OTHER_TEAM_TOKEN, caller(2, "other-agent", Scope::Deploy));
    let audit = Arc::new(InMemoryAudit::new());
    let service = McpService::new(
        Arc::new(panel),
        Arc::new(verifier),
        Arc::clone(&audit),
        McpConfig::default(),
    );
    Fixture { service, audit }
}

/// POST one JSON-RPC message, as a legacy (session-less) client would.
async fn post(service: &Service, token: Option<&str>, message: Value) -> (StatusCode, Value) {
    post_with(service, token, message, &[("MCP-Protocol-Version", LEGACY_VERSION)]).await
}

async fn post_with(
    service: &Service,
    token: Option<&str>,
    message: Value,
    headers: &[(&str, &str)],
) -> (StatusCode, Value) {
    let mut request = Request::post("http://localhost/mcp")
        .header("Host", "localhost")
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    if let Some(token) = token {
        request = request.header("Authorization", format!("Bearer {token}"));
    }
    let request = request
        .body(Full::new(Bytes::from(message.to_string())))
        .expect("a valid request");

    let response = service.clone().oneshot(request).await.expect("infallible");
    let status = response.status();
    let body = response.into_body().collect().await.expect("a body").to_bytes();
    let json = serde_json::from_slice(&body).unwrap_or_else(|_| {
        panic!("a JSON body, got {}", String::from_utf8_lossy(&body));
    });
    (status, json)
}

fn call(id: u32, tool: &str, arguments: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": { "name": tool, "arguments": arguments },
    })
}

#[tokio::test]
async fn initialize_names_sokmo_and_explains_the_tools() {
    let fixture = fixture();
    let (status, body) = post(
        &fixture.service,
        Some(READ_TOKEN),
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": LEGACY_VERSION,
                "capabilities": {},
                "clientInfo": { "name": "test", "version": "1.0" },
            },
        }),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["result"]["serverInfo"]["name"], "sokmo");
    assert!(body["result"]["capabilities"]["tools"].is_object());
    let instructions = body["result"]["instructions"].as_str().unwrap_or_default();
    assert!(instructions.contains("deploy scope"), "{instructions}");
}

#[tokio::test]
async fn tools_list_returns_the_tools_with_schemas() {
    let fixture = fixture();
    let (status, body) = post(
        &fixture.service,
        Some(READ_TOKEN),
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    let tools = body["result"]["tools"].as_array().expect("a tools array");
    let mut names: Vec<&str> = tools.iter().filter_map(|tool| tool["name"].as_str()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "app_log",
            "apply_server_tuning",
            "create_connect_command",
            "create_database",
            "create_site",
            "deploy_log",
            "deploy_site",
            "dns_status",
            "get_build",
            "get_env",
            "get_protection",
            "inspect_repository",
            "list_branches",
            "list_env",
            "list_members",
            "list_repositories",
            "list_servers",
            "list_sites",
            "queue_status",
            "restart_daemon",
            "retry_failed_job",
            "rollback_site",
            "run_command",
            "server_metrics",
            "server_security",
            "server_tuning",
            "set_arrival",
            "set_build",
            "set_env",
            "set_protection",
            "set_visitors",
            "site_status",
        ]
    );

    for (name, read_only) in [
        ("server_metrics", true),
        ("server_security", true),
        ("server_tuning", true),
        ("apply_server_tuning", false),
        ("run_command", false),
        ("create_database", false),
    ] {
        let tool = tools.iter().find(|tool| tool["name"] == name).unwrap();
        assert_eq!(tool["annotations"]["readOnlyHint"], read_only);
        assert_eq!(tool["annotations"]["destructiveHint"], !read_only);
        assert_eq!(tool["annotations"]["idempotentHint"], read_only);
        assert_eq!(tool["inputSchema"]["additionalProperties"], false);
    }

    let set_env = tools.iter().find(|tool| tool["name"] == "set_env").unwrap();
    assert_eq!(set_env["inputSchema"]["properties"]["restart"]["type"], "boolean");
    assert_eq!(set_env["inputSchema"]["properties"]["restart"]["default"], false);
    let deploy = tools
        .iter()
        .find(|tool| tool["name"] == "deploy_site")
        .expect("deploy_site");
    assert_eq!(deploy["inputSchema"]["type"], "object");
    assert_eq!(deploy["inputSchema"]["required"], json!(["site_id", "sha"]));
    assert!(deploy["outputSchema"]["properties"]["deployment_id"].is_object());
    assert_eq!(deploy["annotations"]["readOnlyHint"], false);
    let app_log = tools.iter().find(|tool| tool["name"] == "app_log").expect("app_log");
    assert_eq!(app_log["annotations"]["readOnlyHint"], true);
}

#[tokio::test]
async fn a_read_call_returns_only_the_callers_team() {
    let fixture = fixture();
    let (status, body) = post(&fixture.service, Some(READ_TOKEN), call(2, "list_sites", json!({}))).await;

    assert_eq!(status, StatusCode::OK);
    let result = &body["result"];
    assert_eq!(result["isError"], false);
    let sites = result["structuredContent"]["sites"].as_array().expect("sites");
    assert_eq!(sites.len(), 1);
    assert_eq!(sites[0]["name"], "Shop");
    assert_eq!(sites[0]["domain"], "shop.example.com");
    assert_eq!(sites[0]["last_check"]["status_code"], 200);

    let entries = fixture.audit.entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].tool, "list_sites");
    assert_eq!(entries[0].actor_name, "claude-read");
    assert_eq!(entries[0].outcome, AuditOutcome::Succeeded);
}

#[tokio::test]
async fn site_status_returns_the_display_name_and_domain() {
    let fixture = fixture();
    let (_, body) = post(
        &fixture.service,
        Some(READ_TOKEN),
        call(3, "site_status", json!({ "site_id": 10 })),
    )
    .await;
    let site = &body["result"]["structuredContent"]["site"];
    assert_eq!(body["result"]["structuredContent"]["release_unknown"], false);
    assert!(body["result"]["structuredContent"].get("running_sha").is_none());
    assert_eq!(site["name"], "Shop");
    assert_eq!(site["domain"], "shop.example.com");
    let daemons = &body["result"]["structuredContent"]["daemons"];
    assert!(daemons[0].get("last_run_at").is_none());
    assert!(daemons[0].get("stopped_at").is_none());
    assert_eq!(daemons[2]["last_run_at"], "2026-12-22T11:45:00Z");
    assert_eq!(daemons[2]["stopped_at"], "2026-12-22T11:55:00Z");
}

#[tokio::test]
async fn a_read_token_can_inspect_its_queue_but_cannot_retry() {
    let fixture = fixture();
    let status = || call(1, "queue_status", json!({"site_id":10}));
    let (_, body) = post(&fixture.service, Some(READ_TOKEN), status()).await;
    assert_eq!(body["result"]["structuredContent"]["state"], "ready");
    let (_, other) = post(&fixture.service, Some(OTHER_TEAM_TOKEN), status()).await;
    assert_eq!(other["result"]["isError"], true);
    let (_, denied) = post(
        &fixture.service,
        Some(READ_TOKEN),
        call(2, "retry_failed_job", json!({"site_id":10,"job_id":"42"})),
    )
    .await;
    assert_eq!(denied["error"]["code"], -32003);
}

#[tokio::test]
async fn members_are_listed_for_the_tokens_own_team() {
    let fixture = fixture();
    let list = || call(1, "list_members", json!({}));
    let (_, body) = post(&fixture.service, Some(READ_TOKEN), list()).await;
    assert_eq!(
        body["result"]["structuredContent"]["members"],
        json!([{ "name": "Anna", "role": "deployer", "last_active_at": null }])
    );
    let (_, other) = post(&fixture.service, Some(OTHER_TEAM_TOKEN), list()).await;
    assert_eq!(other["result"]["structuredContent"]["members"], json!([]));
}

#[tokio::test]
async fn another_teams_site_is_not_found() {
    let fixture = fixture();
    let (_, body) = post(
        &fixture.service,
        Some(OTHER_TEAM_TOKEN),
        call(3, "site_status", json!({ "site_id": 10 })),
    )
    .await;

    assert_eq!(body["result"]["isError"], true);
    let text = body["result"]["content"][0]["text"].as_str().unwrap_or_default();
    assert!(text.contains("not found"), "{text}");
    let entries = fixture.audit.entries();
    assert_eq!(entries[0].outcome, AuditOutcome::Failed(FailureKind::NotFound));
    assert_eq!(entries[0].team_id, 2);
}

#[tokio::test]
async fn a_read_token_cannot_deploy() {
    let fixture = fixture();
    let (status, body) = post(
        &fixture.service,
        Some(READ_TOKEN),
        call(4, "deploy_site", json!({ "site_id": 10 })),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    let error = &body["error"];
    assert_eq!(error["code"], -32003);
    let message = error["message"].as_str().unwrap_or_default();
    assert!(message.contains("`deploy` scope"), "{message}");
    assert_eq!(error["data"]["token_scope"], "read");
    assert!(body.get("result").is_none());

    // Nothing was queued: the latest deployment is still the old one.
    let (_, log) = post(
        &fixture.service,
        Some(READ_TOKEN),
        call(5, "deploy_log", json!({ "site_id": 10 })),
    )
    .await;
    assert_eq!(log["result"]["structuredContent"]["deployment"]["id"], 5);

    let entries = fixture.audit.entries();
    assert_eq!(entries[0].tool, "deploy_site");
    assert_eq!(entries[0].target.as_deref(), Some("site:10"));
    assert_eq!(entries[0].outcome, AuditOutcome::Denied);
}

#[tokio::test]
async fn deploy_requires_an_explicit_full_sha() {
    let fixture = fixture();
    for args in [json!({"site_id":10}), json!({"site_id":10,"sha":"abc1234"})] {
        let (_, body) = post(&fixture.service, Some(DEPLOY_TOKEN), call(23, "deploy_site", args)).await;
        assert_eq!(body["result"]["isError"], true);
    }
}

#[tokio::test]
async fn a_deploy_token_deploys_and_every_call_is_audited() {
    let fixture = fixture();
    let (_, body) = post(
        &fixture.service,
        Some(DEPLOY_TOKEN),
        call(
            6,
            "deploy_site",
            json!({ "site_id": 10, "sha": "c3d4e5f000000000000000000000000000000000" }),
        ),
    )
    .await;
    let started = &body["result"]["structuredContent"];
    assert_eq!(body["result"]["isError"], false);
    assert_eq!(started["deployment_id"], 6);
    assert_eq!(started["status"], "queued");

    // A second deploy while the first is queued is refused.
    let (_, again) = post(
        &fixture.service,
        Some(DEPLOY_TOKEN),
        call(
            7,
            "deploy_site",
            json!({ "site_id": 10, "sha":"c3d4e5f000000000000000000000000000000000" }),
        ),
    )
    .await;
    assert_eq!(again["result"]["isError"], true);

    let (_, log) = post(
        &fixture.service,
        Some(DEPLOY_TOKEN),
        call(8, "deploy_log", json!({ "site_id": 10 })),
    )
    .await;
    let deployment = &log["result"]["structuredContent"]["deployment"];
    assert_eq!(deployment["trigger"], "mcp");
    assert_eq!(deployment["actor"], "claude-deploy");
    assert_eq!(deployment["sha"], "c3d4e5f000000000000000000000000000000000");

    let entries = fixture.audit.entries();
    let outcomes: Vec<_> = entries
        .iter()
        .map(|entry| (entry.tool.as_str(), entry.outcome))
        .collect();
    assert_eq!(
        outcomes,
        [
            ("deploy_site", AuditOutcome::Succeeded),
            ("deploy_site", AuditOutcome::Failed(FailureKind::Conflict)),
            ("deploy_log", AuditOutcome::Succeeded),
        ]
    );
    assert!(entries.iter().all(|entry| entry.actor_name == "claude-deploy"));
    let serialized = serde_json::to_string(&entries).expect("entries serialize");
    assert!(
        !serialized.contains(DEPLOY_TOKEN),
        "the token leaked into the audit log"
    );
}

#[tokio::test]
async fn bad_arguments_are_tool_errors_the_agent_can_fix() {
    let fixture = fixture();
    let cases = [
        call(9, "deploy_site", json!({ "site_id": 10, "sha": "main; rm -rf /" })),
        call(10, "app_log", json!({ "site_id": 10, "lines": 501 })),
        call(11, "site_status", json!({ "site": 10 })),
    ];
    for message in cases {
        let (_, body) = post(&fixture.service, Some(DEPLOY_TOKEN), message).await;
        assert_eq!(body["result"]["isError"], true, "{body}");
    }
    assert!(
        fixture
            .audit
            .entries()
            .iter()
            .all(|entry| entry.outcome == AuditOutcome::Failed(FailureKind::InvalidInput))
    );
}

#[tokio::test]
async fn app_log_returns_the_last_lines() {
    let fixture = fixture();
    let (_, body) = post(
        &fixture.service,
        Some(READ_TOKEN),
        call(12, "app_log", json!({ "site_id": 10, "lines": 500 })),
    )
    .await;
    let log = &body["result"]["structuredContent"];
    assert_eq!(log["unit_name"], "shop-web.service");
    let lines = log["lines"].as_array().expect("lines");
    assert_eq!(lines.len(), 500);
    assert_eq!(lines[499], "line 600");
}

#[tokio::test]
async fn an_unknown_tool_is_an_error_and_audited() {
    let fixture = fixture();
    let (_, body) = post(&fixture.service, Some(DEPLOY_TOKEN), call(13, "dump_env", json!({}))).await;
    assert_eq!(body["error"]["code"], -32602);
    let entries = fixture.audit.entries();
    assert_eq!(entries[0].tool, "dump_env");
    assert_eq!(entries[0].outcome, AuditOutcome::Failed(FailureKind::UnknownTool));
}

#[tokio::test]
async fn a_missing_token_is_rejected() {
    let fixture = fixture();
    let (status, body) = post(&fixture.service, None, call(14, "list_servers", json!({}))).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"], "missing_token");
    assert!(fixture.audit.entries().is_empty());
}

#[tokio::test]
async fn an_unknown_token_is_rejected_with_a_bearer_challenge() {
    let fixture = fixture();
    let request = Request::post("http://localhost/mcp")
        .header("Host", "localhost")
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .header("Authorization", "Bearer not-a-token")
        .body(Full::new(Bytes::from(call(15, "list_servers", json!({})).to_string())))
        .expect("a valid request");
    let response = fixture.service.clone().oneshot(request).await.expect("infallible");

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let challenge = response
        .headers()
        .get("www-authenticate")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    assert!(challenge.contains(r#"error="invalid_token""#), "{challenge}");
    assert!(fixture.audit.entries().is_empty());
}

#[tokio::test]
async fn a_2026_client_calls_tools_without_initialize() {
    let fixture = fixture();
    let message = json!({
        "jsonrpc": "2.0",
        "id": 16,
        "method": "tools/call",
        "params": {
            "name": "list_servers",
            "arguments": {},
            "_meta": {
                "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                "io.modelcontextprotocol/clientInfo": { "name": "test", "version": "1.0" },
                "io.modelcontextprotocol/clientCapabilities": {},
            },
        },
    });
    let (status, body) = post_with(
        &fixture.service,
        Some(READ_TOKEN),
        message,
        &[
            ("MCP-Protocol-Version", "2026-07-28"),
            ("Mcp-Method", "tools/call"),
            ("Mcp-Name", "list_servers"),
        ],
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{body}");
    let servers = &body["result"]["structuredContent"]["servers"];
    assert_eq!(servers[0]["name"], "sg-prod-1");
    assert_eq!(servers[0]["role"], "app_database");
    assert_eq!(servers[0]["accepts_new_sites"], true);
    assert_eq!(servers[0].get("new_site_refusal"), Some(&Value::Null));
    assert_eq!(fixture.audit.entries()[0].actor_name, "claude-read");
}

#[tokio::test]
async fn rollback_and_restart_need_deploy_and_act_on_the_site() {
    let fixture = fixture();
    let (_, denied) = post(
        &fixture.service,
        Some(READ_TOKEN),
        call(17, "restart_daemon", json!({ "site_id": 10, "daemon": "worker" })),
    )
    .await;
    assert_eq!(denied["error"]["code"], -32003, "{denied}");

    let (_, restarted) = post(
        &fixture.service,
        Some(DEPLOY_TOKEN),
        call(18, "restart_daemon", json!({ "site_id": 10, "daemon": "worker" })),
    )
    .await;
    let restarted = &restarted["result"]["structuredContent"];
    assert_eq!(restarted["unit_name"], "shop-worker.service");
    assert_eq!(restarted["status"], "active");

    let (_, rolled_back) = post(
        &fixture.service,
        Some(DEPLOY_TOKEN),
        call(19, "rollback_site", json!({ "site_id": 10 })),
    )
    .await;
    assert_eq!(rolled_back["result"]["structuredContent"]["status"], "queued");
    let (_, log) = post(
        &fixture.service,
        Some(DEPLOY_TOKEN),
        call(20, "deploy_log", json!({ "site_id": 10 })),
    )
    .await;
    // Without release_id the rollback targets the release before the live one.
    assert_eq!(log["result"]["structuredContent"]["deployment"]["sha"], "a1b2c3d");

    let outcomes: Vec<_> = fixture.audit.entries().iter().map(|entry| entry.outcome).collect();
    assert_eq!(
        outcomes,
        [
            AuditOutcome::Denied,
            AuditOutcome::Succeeded,
            AuditOutcome::Succeeded,
            AuditOutcome::Succeeded,
        ]
    );
}

/// A framework handler holds the service in shared state and awaits `handle` on any thread.
#[test]
fn the_service_can_live_in_shared_state() {
    fn shared<T: Clone + Send + Sync + 'static>(_: &T) {}
    fn sendable<F: Future + Send>(_: F) {}

    let fixture = fixture();
    shared(&fixture.service);
    let request = Request::post("http://localhost/mcp")
        .body(Full::new(Bytes::new()))
        .expect("a valid request");
    sendable(fixture.service.handle(request));
}

fn request_to(host: &str, token: Option<&str>) -> Request<Full<Bytes>> {
    let mut request = Request::post(format!("http://{host}/mcp"))
        .header("Host", host)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", LEGACY_VERSION);
    if let Some(token) = token {
        request = request.header("Authorization", format!("Bearer {token}"));
    }
    request
        .body(Full::new(Bytes::from(call(30, "list_servers", json!({})).to_string())))
        .expect("a valid request")
}

/// A panel whose hostname setting came out empty must not answer every `Host`: rmcp treats an empty list as
/// "allow all", which would switch the DNS-rebinding check off without a word.
#[tokio::test]
async fn an_empty_host_list_answers_no_host() {
    let verifier = InMemoryVerifier::new().with_token(READ_TOKEN, caller(1, "claude-read", Scope::Read));
    let audit = Arc::new(InMemoryAudit::new());
    let service = McpService::new(
        Arc::new(InMemoryPanel::new()),
        Arc::new(verifier),
        Arc::clone(&audit),
        McpConfig::default().with_allowed_hosts(Vec::<String>::new()),
    );

    let response = service
        .clone()
        .oneshot(request_to("rebind.attacker.example", Some(READ_TOKEN)))
        .await
        .expect("infallible");

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert!(audit.entries().is_empty());
}

/// The `Host` check runs before the token check, so a request for another host never reaches the token store
/// (which updates `last_used_at`) and cannot probe tokens.
#[tokio::test]
async fn a_foreign_host_is_refused_before_the_token_is_checked() {
    let fixture = fixture();
    for token in [None, Some("not-a-token"), Some(READ_TOKEN)] {
        let response = fixture
            .service
            .clone()
            .oneshot(request_to("rebind.attacker.example", token))
            .await
            .expect("infallible");
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "token {token:?}");
    }
    let response = fixture
        .service
        .clone()
        .oneshot(request_to("LOCALHOST:8080", Some(READ_TOKEN)))
        .await
        .expect("infallible");
    assert_eq!(response.status(), StatusCode::OK, "host names are case-insensitive");
    assert!(fixture.audit.entries().len() == 1);
}

/// Unknown tool names are the caller's text. They go to the audit log and back in the error, so only plain name
/// characters survive: no newlines or control characters that could forge a line in a log viewer.
#[tokio::test]
async fn an_unknown_tool_name_is_cleaned_before_it_is_logged() {
    let fixture = fixture();
    let name = "deploy_site\n2026-12-19 succeeded\u{1b}[2K\u{202e}";
    let (_, body) = post(&fixture.service, Some(DEPLOY_TOKEN), call(31, name, json!({}))).await;

    let logged = &fixture.audit.entries()[0].tool;
    assert!(
        logged.chars().all(|c| c.is_ascii_graphic()),
        "the audit log got {logged:?}"
    );
    assert!(logged.starts_with("deploy_site"), "{logged:?}");
    let message = body["error"]["message"].as_str().unwrap_or_default();
    assert!(!message.contains('\n') && !message.contains('\u{1b}'), "{message:?}");
}

/// GitHub names a build `sokmo-<sha>` with the lowercase SHA. An agent that pastes an uppercase SHA must deploy the
/// same commit, not miss the artifact.
#[tokio::test]
async fn a_sha_is_deployed_in_lowercase() {
    let fixture = fixture();
    let (_, body) = post(
        &fixture.service,
        Some(DEPLOY_TOKEN),
        call(
            32,
            "deploy_site",
            json!({ "site_id": 10, "sha": "C3D4E5F000000000000000000000000000000000" }),
        ),
    )
    .await;
    assert_eq!(body["result"]["isError"], false, "{body}");

    let (_, log) = post(
        &fixture.service,
        Some(DEPLOY_TOKEN),
        call(33, "deploy_log", json!({ "site_id": 10 })),
    )
    .await;
    assert_eq!(
        log["result"]["structuredContent"]["deployment"]["sha"],
        "c3d4e5f000000000000000000000000000000000"
    );
}

fn request_from(origin: &str, token: Option<&str>) -> Request<Full<Bytes>> {
    let mut request = request_to("localhost", token);
    request
        .headers_mut()
        .insert("Origin", origin.parse().expect("a valid header value"));
    request
}

/// A browser page on another origin (a DNS-rebinding page, or any site holding a stolen token) gets `403`
/// before its token is looked up. The default config allows no browser origin at all.
#[tokio::test]
async fn a_browser_origin_is_refused_before_the_token_is_checked() {
    let fixture = fixture();
    for origin in ["http://localhost", "https://attacker.example", "null"] {
        for token in [None, Some("not-a-token"), Some(READ_TOKEN)] {
            let response = fixture
                .service
                .clone()
                .oneshot(request_from(origin, token))
                .await
                .expect("infallible");
            assert_eq!(
                response.status(),
                StatusCode::FORBIDDEN,
                "origin {origin}, token {token:?}"
            );
            let body = response.into_body().collect().await.expect("a body").to_bytes();
            let body: Value = serde_json::from_slice(&body).expect("a JSON body");
            assert_eq!(body["error"], "origin_not_allowed");
        }
    }
    assert!(fixture.audit.entries().is_empty());
}

/// Agents that send no `Origin` (CLI and desktop clients) are served as before, and a listed origin is
/// served too.
#[tokio::test]
async fn requests_without_an_origin_or_from_an_allowed_one_are_served() {
    let verifier = InMemoryVerifier::new().with_token(READ_TOKEN, caller(1, "claude-read", Scope::Read));
    let audit = Arc::new(InMemoryAudit::new());
    let service = McpService::new(
        Arc::new(InMemoryPanel::new()),
        Arc::new(verifier),
        Arc::clone(&audit),
        McpConfig::default().with_allowed_origins(["http://localhost:8000"]),
    );

    let response = service
        .clone()
        .oneshot(request_to("localhost", Some(READ_TOKEN)))
        .await
        .expect("infallible");
    assert_eq!(response.status(), StatusCode::OK);

    let response = service
        .clone()
        .oneshot(request_from("http://localhost:8000", Some(READ_TOKEN)))
        .await
        .expect("infallible");
    assert_eq!(response.status(), StatusCode::OK);

    for origin in ["http://localhost:9000", "https://localhost:8000", "http://localhost"] {
        let response = service
            .clone()
            .oneshot(request_from(origin, Some(READ_TOKEN)))
            .await
            .expect("infallible");
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "origin {origin}");
    }
    assert_eq!(audit.entries().len(), 2);
}

#[tokio::test]
async fn connect_commands_require_admin_and_return_an_expiry() {
    let fixture = fixture();
    for token in [READ_TOKEN, DEPLOY_TOKEN] {
        let (_, body) = post(
            &fixture.service,
            Some(token),
            call(501, "create_connect_command", json!({})),
        )
        .await;
        assert_eq!(body["error"]["data"]["required_scope"], "admin");
    }
    let (_, body) = post(
        &fixture.service,
        Some("sokmo_admin"),
        call(502, "create_connect_command", json!({})),
    )
    .await;
    let command = &body["result"]["structuredContent"];
    assert_eq!(
        command["command"],
        "curl -fsSL https://panel.test/connect/example | sudo bash"
    );
    assert_eq!(
        command["wget_command"],
        "wget -qO- https://panel.test/connect/example | sudo bash"
    );
    assert!(command["expires_at"].is_string());

    for (web_server, refused) in [("nginx", false), ("apache", true)] {
        let arguments = json!({ "web_server": web_server });
        let request = call(503, "create_connect_command", arguments);
        let (_, body) = post(&fixture.service, Some("sokmo_admin"), request).await;
        assert_eq!(body["result"]["isError"] == true, refused, "{body}");
    }
}

#[tokio::test]
async fn discovery_is_read_only_and_site_creation_requires_admin() {
    let fixture = fixture();
    let (_, body) = post(
        &fixture.service,
        Some(READ_TOKEN),
        call(510, "list_repositories", json!({"search":"shop"})),
    )
    .await;
    assert_eq!(body["result"]["structuredContent"]["repositories"], json!([]));
    let (_, body) = post(
        &fixture.service,
        Some(READ_TOKEN),
        call(511, "list_branches", json!({"repository":"acme/shop"})),
    )
    .await;
    assert_eq!(body["result"]["isError"], true);
    let (_, body) = post(
        &fixture.service,
        Some(READ_TOKEN),
        call(515, "inspect_repository", json!({"repository":"acme/shop"})),
    )
    .await;
    assert_eq!(body["result"]["isError"], true);
    let query = json!({"server_id":1,"domain":"shop.test"});
    let (_, body) = post(
        &fixture.service,
        Some(READ_TOKEN),
        call(512, "dns_status", query.clone()),
    )
    .await;
    assert_eq!(body["result"]["structuredContent"]["value"], "203.0.113.10");
    let (_, body) = post(&fixture.service, Some(OTHER_TEAM_TOKEN), call(513, "dns_status", query)).await;
    assert_eq!(body["result"]["isError"], true);
    let (_, body) = post(
        &fixture.service,
        Some(DEPLOY_TOKEN),
        call(514, "create_site", json!({})),
    )
    .await;
    assert_eq!(body["error"]["data"]["required_scope"], "admin");
}

#[tokio::test]
async fn environment_values_need_admin_scope_and_are_not_echoed_in_errors() {
    let fixture = fixture();
    for name in ["get_env", "set_env"] {
        let (_, body) = post(
            &fixture.service,
            Some(DEPLOY_TOKEN),
            call(701, name, json!({"site_id":10,"key":"APP_ENV"})),
        )
        .await;
        assert_eq!(body["error"]["code"], -32003);
    }
    let (_, body) = post(
        &fixture.service,
        Some("sokmo_admin"),
        call(
            702,
            "set_env",
            json!({"site_id":10,"key":"APP_ENV","value":"never-echo","type":"never-echo"}),
        ),
    )
    .await;
    assert_eq!(body["result"]["isError"], true);
    assert!(!body.to_string().contains("never-echo"));
    assert!(!json!(fixture.audit.entries()).to_string().contains("never-echo"));
}

#[tokio::test]
async fn metric_windows_and_app_commands_are_closed_sets() {
    let fixture = fixture();
    let send = |token, tool, args| post(&fixture.service, Some(token), call(1, tool, args));
    let (_, metrics) = send(READ_TOKEN, "server_metrics", json!({"server_id":1})).await;
    let data = &metrics["result"]["structuredContent"];
    assert_eq!(data["window"], "1h");
    assert_eq!(data["status"], "missing");
    assert_eq!(data["history"], json!([]));
    let (_, hidden) = send(OTHER_TEAM_TOKEN, "server_metrics", json!({"server_id":1})).await;
    assert_eq!(hidden["result"]["isError"], true);
    let (_, security) = send(READ_TOKEN, "server_security", json!({"server_id":1})).await;
    assert_eq!(security["result"]["structuredContent"]["things"], json!(null));
    let (_, hidden) = send(OTHER_TEAM_TOKEN, "server_security", json!({"server_id":1})).await;
    assert_eq!(hidden["result"]["isError"], true);
    let (_, invalid) = send(READ_TOKEN, "server_metrics", json!({"server_id":1, "window":"7d"})).await;
    assert_eq!(invalid["result"]["isError"], true);

    for args in [
        json!({"site_id":10, "command":"migrate:fresh"}),
        json!({"site_id":10, "command":"queue:flush"}),
        json!({"site_id":10, "command":"migrate:status; echo example"}),
        json!({"site_id":10, "command":"queue:restart", "args":["example"]}),
    ] {
        let (_, body) = send(DEPLOY_TOKEN, "run_command", args).await;
        assert_eq!(body["result"]["isError"], true);
        let text = body["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("migrate:status") && text.contains("queue:restart"));
        assert!(!text.contains("example"));
    }
    for (token, tool) in [
        (READ_TOKEN, "run_command"),
        (READ_TOKEN, "create_database"),
        (DEPLOY_TOKEN, "create_database"),
    ] {
        let (_, body) = send(token, tool, json!({"site_id":10})).await;
        assert_eq!(body["error"]["code"], -32003);
    }
}
