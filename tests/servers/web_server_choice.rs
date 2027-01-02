//! Choosing the web server of a new server, and what reaches the server.

use crate::support;

use app::jobs::ProvisionServer;
use app::models::{ConnectToken, ProvisionStep, Server, ServerRole, ServerStatus, User, WebServer};
use app::services::ssh_keys;
use laravel::model::update;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;
use sokmo_engine::FakeResponse;

fn panel() -> Application {
    app::testing::configure()
        .with_env("APP_URL", "https://panel.test")
        .create()
}

async fn ask(app: &Application, user: &User, draft: Value) -> TestResponse {
    app.post("/servers/connect").acting_as(user).json(&draft).await
}

/// The path of the install command in an answer of the panel.
fn path(command: &Value) -> String {
    let command = command["command"].as_str().unwrap();
    let (_, path) = command.split_once("https://panel.test").unwrap();
    path.strip_suffix(" | sudo bash").unwrap().to_owned()
}

async fn script(app: &Application, path: &str) -> String {
    app.get(path).header("x-forwarded-proto", "https").await.text()
}

fn report(agent: Value) -> Value {
    json!({"hostname":"web-1","ipv4":"203.0.113.4","ipv6":null,"ports":[22],
        "host_key":ssh_keys::generate("").unwrap().public_key.trim(),"root_keys":[],"ram_mb":2048,"cpus":2,
        "disk_mb":20480,"free_mb":4096,"ubuntu":true,"x86_64":true,"systemd":true,"container":false,"panel":true,
        "mirrors":true,"agent":agent,"root_login":true,"installed":agent != "too_old"})
}

#[laravel::test(app = panel)]
async fn a_new_server_gets_the_web_server_that_was_picked(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let saved = async || Server::first_where(Server::team_id.eq(team.id)).await?.or_abort(404);

    let suggested = ask(&app, &user, json!({})).await;
    suggested.assert_ok();
    assert_eq!(
        saved().await?.web_server,
        WebServer::Nginx,
        "Nginx unless another is picked"
    );
    assert!(
        script(&app, &path(&suggested.json()))
            .await
            .contains("web_server='nginx'")
    );

    let caddy = ask(&app, &user, json!({ "web_server": "caddy" })).await;
    caddy.assert_ok();
    let server = saved().await?;
    assert_eq!(server.web_server, WebServer::Caddy);
    assert!(script(&app, &path(&caddy.json())).await.contains("web_server='caddy'"));

    // A new command, also after the first one has expired, is for the same choice.
    app.travel(61.minutes());
    let renewed = app
        .post(format!("/servers/{}/connect", server.public_id))
        .acting_as(&user)
        .json(json!({}))
        .await;
    renewed.assert_ok();
    assert!(
        script(&app, &path(&renewed.json()))
            .await
            .contains("web_server='caddy'")
    );
    assert_eq!(saved().await?.web_server, WebServer::Caddy);

    // A server without sites has none, whatever the form sent.
    let database = ask(&app, &user, json!({ "role": "database", "web_server": "nginx" })).await;
    database.assert_ok();
    let server = Server::first_where(Server::role.eq(ServerRole::Database))
        .await?
        .or_abort(404)?;
    assert_eq!(
        (server.role, server.web_server),
        (ServerRole::Database, WebServer::Caddy)
    );
    app.get(format!("/servers/{}", server.public_id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("server.web_server", Value::Null);

    for wrong in [json!("apache"), json!("NGINX"), json!(1)] {
        ask(&app, &user, json!({ "web_server": wrong }))
            .await
            .assert_invalid(&["web_server"]);
    }
    assert_eq!(Server::query().count().await?, 2);
    Ok(())
}

#[laravel::test(app = panel)]
async fn the_choice_can_change_until_the_setup_starts(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let command = ask(&app, &user, json!({ "web_server": "nginx" })).await.json();
    let server = Server::first_where(Server::team_id.eq(team.id)).await?.or_abort(404)?;
    let url = format!("/servers/{}", server.public_id);
    let edit = |role: &str, web_server: Option<&str>| {
        let mut data = json!({ "name": server.name, "ip_address": server.ip_address, "ssh_port": 22, "role": role });
        if let Some(name) = web_server {
            data["web_server"] = json!(name);
        }
        app.put(&url).acting_as(&user).json(&data)
    };

    // A form that says nothing about it leaves it alone.
    edit("app", None).await.assert_redirect_to(&url);
    assert_eq!(Server::find_or_fail(server.id).await?.web_server, WebServer::Nginx);
    edit("app", Some("caddy")).await.assert_redirect_to(&url);
    assert_eq!(Server::find_or_fail(server.id).await?.web_server, WebServer::Caddy);
    // The command from before still works, and now checks for Caddy.
    assert!(ConnectToken::for_server(server.id).await?.is_some());
    assert!(script(&app, &path(&command)).await.contains("web_server='caddy'"));

    for status in [ServerStatus::Provisioning, ServerStatus::Failed, ServerStatus::Ready] {
        update!(Server::query().filter(Server::id.eq(server.id)) { status }).await?;
        edit("app", Some("nginx")).await.assert_invalid(&["web_server"]);
    }
    assert_eq!(Server::find_or_fail(server.id).await?.web_server, WebServer::Caddy);
    Ok(())
}

#[laravel::test(app = panel)]
async fn an_agent_that_is_too_old_stops_the_setup_before_it_starts(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let (user, _) = support::owner().await?;
    let command = ask(&app, &user, json!({ "web_server": "nginx" })).await.json();
    let send = |agent: Value| {
        app.post(format!("{}/report", path(&command)))
            .header("x-forwarded-for", "203.0.113.4")
            .header("x-forwarded-proto", "https")
            .json(report(agent))
    };
    let answer = send(json!("too_old")).await;
    answer.assert_ok();
    // The same command works again once the agent is there.
    assert_eq!(
        answer.json(),
        json!({ "proceed": false, "connected": false, "retryable": true })
    );
    let page = app
        .get(format!("/servers/{}", command["id"].as_str().unwrap()))
        .acting_as(&user)
        .await;
    page.assert_inertia()
        .equals("server.status", "waiting")
        .equals(
            "server.connection.failures",
            json!(["The web server you picked needs Sokmo agent 0.15.0, which is not released yet. Pick Caddy under Server options, or run the command again later."]),
        );
    queue.assert_nothing_pushed();

    send(json!("newest")).await.assert_status(422);
    Ok(())
}

async fn nginx_server(role: ServerRole) -> laravel::Result<Server> {
    let mut server = Server::factory().provisioning(0).create().await?;
    update!(server {
        role,
        web_server: WebServer::Nginx,
        console_access: true,
        ssh_public_key: Some("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFakeKeyForTests sokmo@test"),
    })
    .await?;
    Ok(server)
}

#[laravel::test]
async fn the_setup_installs_nginx_and_a_retry_keeps_it(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake().only::<app::jobs::CollectServerMetrics>();
    let agent = || FakeResponse::ok().stdout("sokmo-agent 0.15.0 protocol 1 configured");
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "provision.nginx",
        FakeResponse::exit(3).stderr("[err] Nginx is not running."),
    );
    let server = nginx_server(ServerRole::App).await?;
    app.job(ProvisionServer::new(server.clone())).await.assert_succeeded();

    let steps = ProvisionStep::query()
        .filter(ProvisionStep::server_id.eq(server.id))
        .order_by(ProvisionStep::position)
        .pluck(ProvisionStep::label)
        .await?;
    assert_eq!(steps[6], "Install Nginx");
    for command in runner.history() {
        assert!(command.script.contains(" SOKMO_WEB_SERVER='nginx' "), "{}", command.key);
        assert_ne!(command.key, "provision.caddy");
    }

    let retry = support::FakeRemote::new().install(&app);
    retry.on_key("agent.version", agent());
    let mut failed = Server::find_or_fail(server.id).await?;
    assert_eq!((failed.status, failed.provision_step), (ServerStatus::Failed, 6));
    update!(failed {
        status: ServerStatus::Provisioning
    })
    .await?;
    app.job(ProvisionServer::new(failed)).await.assert_succeeded();
    assert_eq!(
        retry.keys(),
        [
            "provision.nginx",
            "provision.agent",
            "agent.version",
            "agent.retire_key"
        ]
    );
    assert!(retry.history()[1].script.contains(" SOKMO_WEB_SERVER='nginx' "));
    let server = Server::find_or_fail(server.id).await?;
    assert_eq!(
        (server.status, server.web_server),
        (ServerStatus::Ready, WebServer::Nginx)
    );
    Ok(())
}

/// The scripts ask for the version that the panel needs before it gives such a server a site.
#[test]
fn the_scripts_and_the_panel_agree_on_the_oldest_agent() {
    let (major, minor, patch) = sokmo_engine::agent::WEB_SERVER_AGENT;
    let script = include_str!("../../ops/provision/01-connect.sh");
    let number = major * 1_000_000 + minor * 1_000 + patch;
    assert!(script.contains(&format!("n[3] >= {number})")));
    assert!(script.contains(&format!("needs Sokmo agent {major}.{minor}.{patch}, which")));
}

#[test]
fn the_first_step_asks_for_a_newer_agent_only_when_the_choice_needs_it() {
    let script = include_str!("../../ops/provision/01-connect.sh");
    let from = script.find("needs='' instead=''").unwrap();
    let to = script.find("if [[ -n $needs && ").unwrap();
    let block = format!("{}\nprintf '%s|%s' \"$needs\" \"$instead\"", &script[from..to]);
    for (role, version, says) in [
        ("app_database", "15", "PostgreSQL 15|PostgreSQL 17 or newer"),
        ("database", "16", "PostgreSQL 16|PostgreSQL 17 or newer"),
        ("app_database", "17", "|"),
        ("database", "", "|"),
        ("app", "15", "|"),
    ] {
        let output = std::process::Command::new("bash")
            .args(["-c", &block])
            .env("SOKMO_SERVER_ROLE", role)
            .env("SOKMO_POSTGRES_VERSION", version)
            .env_remove("SOKMO_WEB_SERVER")
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stdout), says, "{role} {version}");
    }
    let (major, minor, patch) = sokmo_engine::agent::OLDER_POSTGRES_AGENT;
    assert!(script.contains(&format!("$needs needs Sokmo agent {major}.{minor}.{patch}, which")));
}

/// An update of the panel runs this step too, and there the web server is installed already.
#[test]
fn the_first_step_asks_for_a_signing_key_only_when_it_is_needed() {
    let script = include_str!("../../ops/provision/01-connect.sh");
    let (_, block) = script.split_once("\nhosts=()").unwrap();
    let (block, _) = block.split_once("\nfor host in ").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let key = dir.path().join("nginx-archive-keyring.gpg");
    let block = block.replace("/usr/share/keyrings/nginx-archive-keyring.gpg", key.to_str().unwrap());
    let asks = |web_server: &str, installed: &str| {
        let program = format!(
            r#"set -Eeuo pipefail
command() {{ [[ "$2" == "{installed}" ]]; }}
hosts=(){block}
echo "${{hosts[*]}}|${{urls[*]}}""#
        );
        let output = std::process::Command::new("bash")
            .args(["-c", &program])
            .env("SOKMO_WEB_SERVER", web_server)
            .env_remove("SOKMO_SERVER_ROLE")
            .output()
            .unwrap();
        String::from_utf8(output.stdout).unwrap()
    };
    let database = "www.postgresql.org apt.postgresql.org|https://apt.postgresql.org/pub/repos/apt/\n";
    assert!(asks("caddy", "").contains("dl.cloudsmith.io|"));
    assert!(asks("caddy", "").contains("/gpg.key"));
    assert!(asks("caddy", "nginx").contains("/gpg.key"));
    assert_eq!(asks("caddy", "caddy"), database);
    assert!(asks("nginx", "").contains("/nginx_signing.key"));
    // Step 7 looks at the key alone, also when a run was cut off before Nginx was installed.
    assert!(asks("nginx", "nginx").contains("nginx.org|"));
    std::fs::write(&key, "key").unwrap();
    assert_eq!(asks("nginx", "nginx"), database);
    assert_eq!(asks("nginx", ""), database);
    assert!(include_str!("../../ops/provision/07-nginx.sh").contains("if [[ ! -s $keyring ]]; then"));
}

/// The web server of the choice would not start, so its step ends before it installs anything.
#[test]
fn the_web_server_step_stops_when_another_program_has_the_ports() {
    let ss = |name: &str, port: u16| {
        format!("LISTEN 0 511 0.0.0.0:{port} 0.0.0.0:* users:((\"{name}\",pid=7,fd=6),(\"{name}\",pid=8,fd=6))\n")
    };
    for (own, script) in [
        ("nginx", include_str!("../../ops/provision/07-nginx.sh")),
        ("caddy", include_str!("../../ops/provision/07-caddy.sh")),
    ] {
        let from = script.find("\nif other=").unwrap();
        let (part, _) = script[from..].split_once("\nfi\n").unwrap();
        assert!(
            !script[..from].contains("install -d") && !script[..from].contains("apt_get"),
            "{own}"
        );
        let run = |listens: &str| {
            let program = format!(
                r#"set -Eeuo pipefail
fail() {{ echo "$2"; exit "$1"; }}
ss() {{ [[ $* == "-Htlnp ( sport = :80 or sport = :443 )" ]] || exit 9; printf '%s' "$LISTENS"; }}
{part}
fi
echo on"#
            );
            let output = std::process::Command::new("bash")
                .args(["-c", &program])
                .env("LISTENS", listens)
                .output()
                .unwrap();
            (
                output.status.code(),
                String::from_utf8(output.stdout).unwrap().trim_end().to_owned(),
            )
        };
        let taken = |by: &str| {
            (
                Some(3),
                format!("Another program already listens on port 80 or 443: {by}"),
            )
        };
        for port in [80, 443] {
            assert_eq!(run(&ss("apache2", port)), taken("apache2"), "{own}");
            // Also beside its own, which has the other port.
            let both = ss(own, 523 - port) + &ss("haproxy", port);
            assert_eq!(run(&both), taken("haproxy"), "{own}");
        }
        assert_eq!(
            run(&(ss("haproxy", 443) + &ss("apache2", 80))),
            taken("apache2 haproxy")
        );
        // Free, or this step ran here before.
        for listens in [String::new(), ss(own, 80) + &ss(own, 443)] {
            assert_eq!(run(&listens), (Some(0), "on".into()), "{own}");
        }
    }
}

/// A droplet, or a server added by its address, has no report. Its first step finds out.
#[laravel::test]
async fn the_first_step_ends_the_setup_when_the_agent_is_too_old(app: Application) -> laravel::Result<()> {
    let reason = "Nginx needs Sokmo agent 0.15.0, which is not released yet. Nothing was changed on this server. Retry later, or add the server again with Caddy.";
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "provision.connect",
        FakeResponse::exit(2).stderr(format!("[err] {reason}")),
    );
    let server = nginx_server(ServerRole::AppDatabase).await?;
    app.job(ProvisionServer::new(server.clone())).await.assert_succeeded();
    assert_eq!(runner.keys(), ["provision.connect"]);
    let server = Server::find_or_fail(server.id).await?;
    assert_eq!((server.status, server.provision_step), (ServerStatus::Failed, 0));
    assert!(server.provision_error.unwrap().contains(reason));
    Ok(())
}

#[laravel::test]
async fn a_server_that_cannot_be_reached_at_step_7_names_its_own_web_server(app: Application) -> laravel::Result<()> {
    support::FakeRemote::new()
        .refusing("Permission denied (publickey).")
        .install(&app);
    let mut server = nginx_server(ServerRole::App).await?;
    update!(server { provision_step: 6 }).await?;
    app.job(ProvisionServer::new(server.clone())).await.assert_succeeded();
    let log = app::models::AuditLog::first_where(app::models::AuditLog::action.eq("server.provision"))
        .await?
        .or_abort(404)?;
    assert_eq!(serde_json::to_value(&log.meta)?["step"], "nginx");
    Ok(())
}

#[laravel::test]
async fn a_new_site_knows_the_web_server_of_each_server(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    for (name, web_server) in [("a-caddy", WebServer::Caddy), ("b-nginx", WebServer::Nginx)] {
        let mut server = Server::factory().recycle(&team).create().await?;
        update!(server { name, web_server }).await?;
    }
    app.get("/sites/create")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("servers.0.web_server", "caddy")
        .equals("servers.1.web_server", "nginx");
    Ok(())
}
