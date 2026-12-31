use crate::support;

use crate::support::SignsIn as _;
use app::jobs::ProvisionServer;
use app::models::{
    AccessToken, AuditLog, ConnectToken, Membership, Project, Provider, Server, ServerRole, ServerStatus, SshKey,
    TeamRole, User,
};
use app::services::ssh_keys;
use laravel::model::{create, joined, update};
use laravel::queue;
use laravel::testing::prelude::*;
use serde_json::Value;

fn panel() -> Application {
    app::testing::configure()
        .with_env("APP_URL", "https://panel.test")
        .create()
}

/// What the script says that takes the place of a command that is of no use.
const REFUSED: &str = "[fail] The panel did not accept this command.";

async fn command(app: &Application, user: &User) -> laravel::Result<(Server, String)> {
    let response = app
        .post("/servers/connect")
        .acting_as(user)
        .json(json!({"name":"","provider":"","postgres_version":18}))
        .await;
    response.assert_ok().assert_header_contains("cache-control", "no-store");
    let body = response.json();
    let raw = body["command"]
        .as_str()
        .unwrap()
        .strip_prefix("curl -fsSL https://panel.test/connect/")
        .unwrap()
        .strip_suffix(" | sudo bash")
        .unwrap();
    assert_eq!(
        body["wget_command"],
        format!("wget -qO- https://panel.test/connect/{raw} | sudo bash")
    );
    let token = ConnectToken::first_where(ConnectToken::token_hash.eq(AccessToken::hash(raw)))
        .await?
        .or_abort(500)?;
    assert_eq!(token.team_id, user.current_team_id);
    assert_eq!(token.user_id, user.id);
    assert_ne!(raw, token.token_hash);
    assert!(token.used_at.is_none());
    let server = Server::find_or_fail(token.server_id).await?;
    assert_eq!(server.status, ServerStatus::Waiting);
    assert_eq!(server.public_id.to_string(), body["id"]);
    app.assert_database_has(
        "audit_logs",
        json!({"action":"server.connect.create","team_id":user.current_team_id}),
    )
    .await;
    Ok((server, format!("/connect/{raw}")))
}

fn report() -> Value {
    let key = ssh_keys::generate("").unwrap().public_key;
    json!({"hostname":"Node1","ipv4":"203.0.113.4","ipv6":"2001:db8::1","ports":[2222,22],
        "host_key":key.trim(),"root_keys":[],"ram_mb":2048,"cpus":2,"disk_mb":20480,"free_mb":4096,
        "ubuntu":true,"x86_64":true,"systemd":true,"container":false,"panel":true,"mirrors":true,
        "root_login":true,"installed":true})
}

#[laravel::test(app=panel)]
async fn a_draft_role_is_editable_without_revoking_the_install_command(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let (server, _) = command(&app, &user).await?;
    assert_eq!(server.role, ServerRole::AppDatabase);
    let url = format!("/servers/{}", server.public_id);
    app.put(&url)
        .acting_as(&user)
        .json(json!({
            "name":server.name,"ip_address":server.ip_address,"ssh_port":22,"role":"app"
        }))
        .await
        .assert_redirect_to(&url);
    assert_eq!(Server::find_or_fail(server.id).await?.role, ServerRole::App);
    let token = ConnectToken::for_server(server.id).await?.unwrap();
    assert!(token.detect_provider && token.used_at.is_none());
    app.post("/servers/connect")
        .acting_as(&user)
        .json(json!({"role":"invalid"}))
        .await
        .assert_invalid(&["role"]);
    Ok(())
}

#[laravel::test(app=panel)]
async fn a_second_server_leaves_the_command_of_the_first_alone(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let order = async |body: Value| {
        let response = app.post("/servers/connect").acting_as(&user).json(body).await;
        response.assert_ok();
        let body = response.json();
        let command = body["command"].as_str().unwrap();
        let path = command.split(['/', ' ']).find(|part| part.len() > 30).unwrap();
        (body["id"].clone(), format!("/connect/{path}"))
    };
    let (first, command) = order(json!({"name":"app-1","role":"app"})).await;
    let (second, _) = order(json!({"name":"db-1","role":"database"})).await;
    let (third, _) = order(json!({"name":"app-2","role":"app"})).await;
    assert_eq!(Server::query().count().await?, 3);
    let script = app.get(&command).header("x-forwarded-proto", "https").await;
    assert!(support::connects(&script, &command));

    // The form again for one of them, and the last one again without its name.
    assert_eq!(order(json!({"name":"db-1","role":"database"})).await.0, second);
    assert_eq!(order(json!({"name":"app-1","role":"app"})).await.0, first);
    assert_eq!(order(json!({"role":"app"})).await.0, first);
    assert_ne!(first, third);
    assert_eq!(Server::query().count().await?, 3);

    // One without a name can get it later.
    let (unnamed, _) = order(json!({"role":"app_database"})).await;
    assert_eq!(
        order(json!({"name":"all-in-one","role":"app_database"})).await.0,
        unnamed
    );
    Ok(())
}

#[laravel::test(app=panel)]
async fn requesting_another_command_rotates_the_token_at_the_same_url(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let (server, original) = command(&app, &user).await?;
    let response = app
        .post("/servers/connect")
        .acting_as(&user)
        .json(json!({"name":"web","provider":"hetzner","postgres_version":17}))
        .await;
    response.assert_ok();
    assert_eq!(response.json()["id"], server.public_id.to_string());
    app.get("/servers")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("servers.0.command_expires_at", &response.json()["expires_at"])
        .missing("servers.0.token_hash");

    app.get(&original)
        .header("x-forwarded-proto", "https")
        .await
        .assert_ok()
        .assert_see(REFUSED);

    app.travel(61.minutes());
    let replacement = app.post("/servers/connect").acting_as(&user).json(json!({})).await;
    replacement.assert_ok();
    assert_ne!(replacement.json()["command"], response.json()["command"]);
    assert_eq!(replacement.json()["id"], server.public_id.to_string());
    let saved = Server::find_or_fail(server.id).await?;
    assert_eq!(saved.ssh_public_key, server.ssh_public_key);
    assert_eq!(saved.name, "web");
    assert_eq!(saved.provider, Provider::Hetzner);
    assert_eq!(saved.postgres_version, 17);
    let token = ConnectToken::for_server(server.id).await?.unwrap();
    assert!(!token.use_hostname && !token.detect_provider);
    assert!(token.expires_at > laravel::now().timestamp());
    assert_eq!(Server::query().count().await?, 1);
    assert_eq!(ConnectToken::query().count().await?, 1);
    Ok(())
}

#[laravel::test(app=panel)]
async fn drafts_belong_to_one_user_in_one_team(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (mut other, own) = support::owner().await?;
    let (first, _) = command(&app, &user).await?;
    let (second, _) = command(&app, &other).await?;
    other
        .teams()
        .attach((team.id, joined!(Membership { role: TeamRole::Admin })))
        .await?;
    update!(other {
        current_team_id: team.id
    })
    .await?;
    let (third, _) = command(&app, &other).await?;
    assert_ne!(third.id, first.id);
    assert_ne!(third.id, second.id);
    assert_eq!(second.team_id, own.id);
    assert_eq!(third.team_id, team.id);
    assert_eq!(command(&app, &user).await?.0.id, first.id);
    Ok(())
}

#[laravel::test(app=panel)]
async fn a_failed_report_protects_the_server_even_after_renewal(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let (server, url) = command(&app, &user).await?;
    let mut body = report();
    body["host_key"] = json!("");
    body["ipv4"] = Value::Null;
    body["ipv6"] = Value::Null;
    app.post(format!("{url}/report"))
        .header("x-forwarded-for", "203.0.113.4")
        .header("x-forwarded-proto", "https")
        .json(body)
        .await
        .assert_ok()
        .assert_json(json!({"retryable":true}));
    app.post(format!("/servers/{}/connect", server.public_id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_ok();
    app.get("/servers")
        .acting_as(&user)
        .await
        .assert_inertia()
        .missing("servers.0.command_expires_at");
    assert_ne!(command(&app, &user).await?.0.id, server.id);
    app.travel(26.hours());
    app::actions::connect::expire_drafts().await?;
    app.assert_model_exists(&server).await;
    Ok(())
}

#[laravel::test(app=panel)]
async fn command_is_scoped_revocable_and_expires(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let (other, _) = support::owner().await?;
    let (viewer, _) = support::member(TeamRole::Viewer).await?;
    app.post("/servers/connect")
        .acting_as(&viewer)
        .json(json!({}))
        .await
        .assert_status(403);
    let (server, url) = command(&app, &user).await?;
    app.get(&url)
        .header("x-forwarded-proto", "http")
        .await
        .assert_status(404);
    let script = app
        .get(&url)
        .header("x-forwarded-proto", "https")
        .header("user-agent", "curl/8.5.0")
        .await;
    script
        .assert_ok()
        .assert_header("content-type", "text/x-shellscript")
        .assert_header_contains("cache-control", "no-store");
    assert!(
        script
            .text()
            .contains(&format!("https://panel.test/servers/{}", server.public_id))
    );
    assert!(script.text().contains(url.trim_start_matches("/connect/")));
    assert!(!script.text().contains("PRIVATE KEY"));
    let wget = app
        .get(&url)
        .header("x-forwarded-proto", "https")
        .header("user-agent", "Wget/1.21.4")
        .await;
    wget.assert_ok();
    assert_eq!(wget.text(), script.text());
    let renew = format!("/servers/{}/connect", server.public_id);
    app.post(&renew)
        .acting_as(&other)
        .json(json!({}))
        .await
        .assert_status(404);
    let replacement = app.post(&renew).acting_as(&user).json(json!({})).await.json();
    let next = replacement["command"]
        .as_str()
        .unwrap()
        .split_whitespace()
        .nth(2)
        .unwrap()
        .trim_start_matches("https://panel.test");
    let renewed = app.get(next).header("x-forwarded-proto", "https").await;
    assert!(support::connects(&renewed, next));
    app.get(&url)
        .header("x-forwarded-proto", "https")
        .await
        .assert_ok()
        .assert_see(REFUSED);
    app.travel(61.minutes());
    // One that expired, one that was replaced, one that never was and one that was cut off all say the same.
    let never = format!("/connect/{}", "a".repeat(48));
    let mut answers = std::collections::HashSet::new();
    for path in [url.as_str(), next, &never, "/connect/unknown"] {
        let refused = app.get(path).header("x-forwarded-proto", "https").await;
        // curl -f and wget keep the body of an error to themselves, and `sudo bash` then ends well with nothing.
        refused
            .assert_ok()
            .assert_header("content-type", "text/x-shellscript")
            .assert_header_contains("cache-control", "no-store");
        answers.insert(refused.text());
        app.post(format!("{path}/report"))
            .header("x-forwarded-for", "203.0.113.4")
            .header("x-forwarded-proto", "https")
            .json(json!({}))
            .await
            .assert_status(404);
    }
    assert_eq!(answers.len(), 1, "{answers:?}");
    for script in answers {
        let ran = std::process::Command::new("bash").args(["-c", &script]).output()?;
        assert_eq!(ran.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&ran.stdout).starts_with(REFUSED), "{script}");
    }
    Ok(())
}

#[laravel::test(app=panel)]
async fn a_report_cannot_cross_teams(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let (_, other) = support::owner().await?;
    let (mut server, url) = command(&app, &user).await?;
    let project = Project::first_where(Project::team_id.eq(other.id))
        .await?
        .or_abort(500)?;
    update!(server {
        team_id: other.id,
        project_id: project.id
    })
    .await?;
    app.get(&url)
        .header("x-forwarded-proto", "https")
        .await
        .assert_ok()
        .assert_see(REFUSED);
    app.post(format!("{url}/report"))
        .header("x-forwarded-for", "203.0.113.4")
        .header("x-forwarded-proto", "https")
        .json(report())
        .await
        .assert_status(404);
    Ok(())
}

#[laravel::test(app=panel)]
async fn validated_report_pins_once_and_starts_for_matching_owner(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, _) = support::owner().await?;
    let (server, url) = command(&app, &user).await?;
    let endpoint = format!("{url}/report");
    let mut body = report();
    for (field, bad) in [
        ("host_key", json!("ssh-ed25519 AAAA")),
        ("ports", json!([0])),
        ("ipv4", json!("127.0.0.1")),
        ("root_keys", json!(["secret"])),
        ("signed_in_keys", json!(["secret"])),
        ("failed_mirrors", json!(["https://user:password@private.test/ubuntu"])),
    ] {
        let mut invalid = body.clone();
        invalid[field] = bad;
        app.post(&endpoint)
            .header("x-forwarded-for", "203.0.113.4")
            .header("x-forwarded-proto", "https")
            .json(invalid)
            .await
            .assert_status(422);
    }
    let key = ssh_keys::generate("owner")?.public_key;
    let fingerprint = ssh_keys::fingerprint(&key).unwrap();
    create!(SshKey {
        user_id: user.id,
        name: "Owner",
        public_key: key,
        fingerprint: &fingerprint
    })
    .await?;
    body["root_keys"] = json!([fingerprint]);
    body["signed_in_keys"] = json!([fingerprint]);
    body["provider"] = json!("google");
    body["private_ipv4"] = json!("10.8.0.3");
    let result = app
        .post(&endpoint)
        .header("x-forwarded-for", "203.0.113.4")
        .header("x-forwarded-proto", "https")
        .json(body.clone())
        .await;
    result.assert_ok();
    assert_eq!(result.json()["proceed"], true);
    let saved = Server::find_or_fail(server.id).await?;
    assert_eq!(saved.host_key.as_deref(), body["host_key"].as_str());
    assert!(saved.host_key_trusted_at.is_some());
    assert_eq!(saved.name, "node1");
    assert_eq!(saved.provider, Provider::Google);
    assert_eq!(saved.private_ip_address, Some("10.8.0.3".parse().unwrap()));
    assert_eq!(saved.ip_address.to_string(), "203.0.113.4");
    assert_eq!(saved.ssh_port, 2222);
    assert_eq!(saved.status, ServerStatus::Provisioning);
    assert!(!saved.console_access);
    app.get(&url)
        .header("x-forwarded-proto", "https")
        .await
        .assert_ok()
        .assert_see(REFUSED);
    app.post(&endpoint)
        .header("x-forwarded-for", "203.0.113.4")
        .header("x-forwarded-proto", "https")
        .json(body)
        .await
        .assert_status(404);
    queue.assert_pushed_times::<ProvisionServer>(1);
    app.assert_database_has(
        "audit_logs",
        json!({"action":"server.connect.use","team_id":user.current_team_id}),
    )
    .await;
    let setup = AuditLog::query()
        .filter(AuditLog::action.eq("server.provision"))
        .first_or_fail()
        .await?;
    assert_eq!(setup.team_id, saved.team_id);
    assert_eq!(setup.target, saved.name);
    assert_eq!(setup.result, "queued");
    assert_eq!(setup.actor_type, app::models::ActorType::User);
    assert_eq!(setup.actor_name, user.name);
    assert_eq!(setup.meta.unwrap()["server_id"], saved.id);
    Ok(())
}

#[laravel::test(app=panel)]
async fn a_manual_provider_survives_command_renewal(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let created = app
        .post("/servers/connect")
        .acting_as(&user)
        .json(json!({"provider":"custom"}))
        .await;
    created.assert_ok();
    let id = created.json()["id"].as_str().unwrap().to_owned();
    let renewed = app
        .post(format!("/servers/{id}/connect"))
        .acting_as(&user)
        .json(json!({}))
        .await;
    renewed.assert_ok();
    let command = renewed.json();
    let url = command["command"]
        .as_str()
        .unwrap()
        .split_whitespace()
        .nth(2)
        .unwrap()
        .strip_prefix("https://panel.test")
        .unwrap();
    let mut body = report();
    body["provider"] = json!("hetzner");
    app.post(format!("{url}/report"))
        .header("x-forwarded-for", "203.0.113.4")
        .header("x-forwarded-proto", "https")
        .json(body)
        .await
        .assert_ok();
    app.get(format!("/servers/{id}"))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("server.provider", "custom");
    Ok(())
}

#[laravel::test(app=panel)]
async fn provider_corrections_survive_another_report(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let (server, url) = command(&app, &user).await?;
    let path = format!("/servers/{}", server.public_id);
    let mut body = report();
    body["ram_mb"] = json!(512);
    body["provider"] = json!("aws; untrusted");
    let send = |body| {
        app.post(format!("{url}/report"))
            .header("x-forwarded-for", "203.0.113.4")
            .header("x-forwarded-proto", "https")
            .json(body)
    };
    send(body.clone()).await.assert_ok();
    let token = ConnectToken::for_server(server.id).await?.unwrap();
    assert_eq!(token.report.unwrap()["facts"]["provider"], "custom");
    assert_eq!(Server::find_or_fail(server.id).await?.provider, Provider::Custom);

    body["provider"] = json!("vultr");
    send(body.clone()).await.assert_ok();
    app.get(&path)
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("server.provider", "vultr");
    let edit = |provider| {
        app.put(&path).acting_as(&user).from(&path).form([
            ("name", "node1"),
            ("ip_address", "203.0.113.4"),
            ("ssh_port", "2222"),
            ("provider", provider),
        ])
    };
    edit("unknown").await.assert_redirect_back_with_errors(&["provider"]);
    for (choice, expected) in [("akamai", Provider::Akamai), ("custom", Provider::Custom)] {
        edit(choice).await.assert_redirect_to(&path);
        assert_eq!(Server::find_or_fail(server.id).await?.provider, expected);
        send(body.clone()).await.assert_ok();
        assert_eq!(Server::find_or_fail(server.id).await?.provider, expected);
    }
    let mut ready = Server::find_or_fail(server.id).await?;
    update!(ready {
        status: ServerStatus::Ready
    })
    .await?;
    edit("upcloud").await.assert_redirect_to(format!("{path}/settings"));
    assert_eq!(Server::find_or_fail(server.id).await?.provider, Provider::Upcloud);
    app.put(&path)
        .acting_as(&user)
        .from(&path)
        .form([
            ("name", "node1"),
            ("ip_address", "203.0.113.5"),
            ("ssh_port", "2222"),
            ("provider", "aws"),
        ])
        .await
        .assert_redirect_back_with_errors(&["server"]);
    Ok(())
}

#[laravel::test(app=panel)]
async fn failed_checks_block_even_console_override_and_missing_owner_requires_confirmation(
    app: Application,
) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, _) = support::owner().await?;
    for failed in [true, false] {
        let (server, url) = command(&app, &user).await?;
        let mut body = report();
        if failed {
            body["ram_mb"] = json!(512);
        }
        let response = app
            .post(format!("{url}/report"))
            .header("x-forwarded-for", "203.0.113.4")
            .header("x-forwarded-proto", "https")
            .json(body)
            .await;
        response.assert_ok();
        assert_eq!(response.json()["proceed"], false);
        let saved = Server::find_or_fail(server.id).await?;
        assert_eq!(saved.status, ServerStatus::Waiting);
        assert!(
            !AuditLog::query()
                .filter(AuditLog::action.eq("server.provision"))
                .exists()
                .await?
        );
        let token = ConnectToken::for_server(server.id).await?.unwrap();
        assert_eq!(token.used_at.is_none(), failed);
        assert_eq!(response.json()["retryable"], failed);
        assert_eq!(
            token.report.unwrap()["failures"].as_array().unwrap().len(),
            usize::from(failed)
        );
        app.post(format!("/servers/{}/provision", server.public_id))
            .acting_as(&user)
            .json(json!({"console_access":false,"address":"203.0.113.4:2222"}))
            .await
            .assert_status(422);
        queue.assert_nothing_pushed();
        let start = app
            .post(format!("/servers/{}/provision", server.public_id))
            .acting_as(&user)
            .json(json!({"console_access":true,"address":"203.0.113.4:2222"}))
            .await;
        if failed {
            start.assert_status(422);
            queue.assert_nothing_pushed();
        } else {
            start.assert_redirect();
            queue.assert_pushed_times::<ProvisionServer>(1);
        }
    }
    Ok(())
}

#[laravel::test(app=panel)]
async fn failed_checks_allow_the_same_command_until_success_or_original_expiry(
    app: Application,
) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, _) = support::owner().await?;
    let (server, url) = command(&app, &user).await?;
    let (other, _) = support::owner().await?;
    let (_, expiring) = command(&app, &other).await?;
    let mut body = report();
    body["ram_mb"] = json!(961);
    body["mirrors"] = json!(false);
    body["failed_mirrors"] = json!(["http://mirrors.digitalocean.com/ubuntu"]);
    body["installed"] = json!(false);
    app.travel(55.minutes());
    for path in [&url, &expiring] {
        app.post(format!("{path}/report"))
            .header("x-forwarded-for", "203.0.113.4")
            .header("x-forwarded-proto", "https")
            .json(body.clone())
            .await
            .assert_ok()
            .assert_json(json!({"connected":false,"retryable":true}));
        let again = app.get(path).header("x-forwarded-proto", "https").await;
        assert!(support::connects(&again, path));
    }
    app.get(format!("/servers/{}", server.public_id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("server.connection.active", true)
        .equals("server.connection.reported", true)
        .equals("server.connection.checks.11", json!(["Ubuntu mirrors", "failed"]))
        .equals("server.connection.checks.12", json!(["Panel SSH key", "skipped"]))
        .equals(
            "server.connection.failures",
            json!(["Cannot reach apt mirror http://mirrors.digitalocean.com/ubuntu."]),
        );

    body["mirrors"] = json!(true);
    body["failed_mirrors"] = json!([]);
    body["installed"] = json!(true);
    app.post(format!("{url}/report"))
        .header("x-forwarded-for", "203.0.113.4")
        .header("x-forwarded-proto", "https")
        .json(body.clone())
        .await
        .assert_ok()
        .assert_json(json!({"connected":true,"retryable":false,"proceed":false}));
    let token = ConnectToken::for_server(server.id).await?.unwrap();
    assert_eq!(token.report.unwrap()["failures"], json!([]));
    app.get(&url)
        .header("x-forwarded-proto", "https")
        .await
        .assert_ok()
        .assert_see(REFUSED);
    app.travel(6.minutes());
    app.post(format!("{expiring}/report"))
        .header("x-forwarded-for", "203.0.113.4")
        .header("x-forwarded-proto", "https")
        .json(body)
        .await
        .assert_status(404);
    queue.assert_nothing_pushed();
    Ok(())
}

#[laravel::test(app=panel)]
async fn a_changed_host_key_consumes_the_retry_and_preserves_the_pin(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let (server, url) = command(&app, &user).await?;
    let mut first = report();
    first["root_login"] = json!(false);
    first["installed"] = json!(false);
    app.post(format!("{url}/report"))
        .header("x-forwarded-for", "203.0.113.4")
        .header("x-forwarded-proto", "https")
        .json(first.clone())
        .await
        .assert_ok();
    app.post(format!("{url}/report"))
        .header("x-forwarded-for", "203.0.113.4")
        .header("x-forwarded-proto", "https")
        .json(report())
        .await
        .assert_ok()
        .assert_json(json!({"connected":false,"retryable":false}));
    let saved = Server::find_or_fail(server.id).await?;
    assert_eq!(saved.host_key.as_deref(), first["host_key"].as_str());
    app.get(&url)
        .header("x-forwarded-proto", "https")
        .await
        .assert_ok()
        .assert_see(REFUSED);
    Ok(())
}

#[laravel::test(app=panel)]
async fn the_second_address_comes_from_the_report_and_goes_with_an_edit(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    support::FakeRemote::new().install(&app);
    for (source, reported, second) in [
        ("203.0.113.4", json!("2001:db8::1"), Some("2001:db8::1")),
        ("2001:db8::1", json!("2001:db8::1"), Some("203.0.113.4")),
        ("203.0.113.4", Value::Null, None),
    ] {
        let (user, _) = support::owner().await?;
        let (server, url) = command(&app, &user).await?;
        let mut body = report();
        body["ipv6"] = reported;
        body["root_login"] = json!(false);
        body["installed"] = json!(false);
        app.post(format!("{url}/report"))
            .header("x-forwarded-for", source)
            .header("x-forwarded-proto", "https")
            .json(body)
            .await
            .assert_ok();
        let mut saved = Server::find_or_fail(server.id).await?;
        assert_eq!(saved.ip_address, source.parse::<std::net::IpAddr>()?);
        assert_eq!(saved.second_ip_address, second.map(|ip| ip.parse().unwrap()));
        assert_eq!(saved.second_ip_answers, None);
        let Some(second) = second else { continue };

        // Edited to the other one, the two are not the same.
        update!(saved {
            second_ip_answers: Some(true),
            second_ip_checked_at: laravel::now().timestamp()
        })
        .await?;
        let edit = async |address: &str| {
            app.put(format!("/servers/{}", server.public_id))
                .acting_as(&user)
                .form([("name", "node"), ("ip_address", address), ("ssh_port", "22")])
                .await
                .assert_redirect();
            Server::find_or_fail(server.id).await
        };
        let same = edit(source).await?;
        assert_eq!(
            (same.second_ip_address, same.second_ip_answers),
            (saved.second_ip_address, Some(true))
        );
        let other = edit(second).await?;
        assert_eq!(other.ip_address, second.parse::<std::net::IpAddr>()?);
        assert_eq!(
            (
                other.second_ip_address,
                other.second_ip_answers,
                other.second_ip_checked_at
            ),
            (None, None, None)
        );
    }
    Ok(())
}

#[laravel::test(app=panel)]
async fn a_server_that_calls_over_ipv6_is_kept_at_an_address_the_panel_reaches(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (v4, v6) = ("203.0.113.4", "2001:db8::1");
    for (source, reported, answers, main, tried) in [
        (v6, json!(v4), true, v6, vec![v6]),
        (v6, json!(v4), false, v4, vec![v6]),
        // There is nothing to choose.
        (v6, Value::Null, false, v6, vec![]),
        (v4, json!(v4), false, v4, vec![]),
    ] {
        let mut remote = support::FakeRemote::new();
        remote.answers = Some(answers);
        let seen = remote.tried.clone();
        remote.install(&app);
        let (user, _) = support::owner().await?;
        let (server, url) = command(&app, &user).await?;
        let mut body = report();
        body["ipv4"] = reported;
        app.post(format!("{url}/report"))
            .header("x-forwarded-for", source)
            .header("x-forwarded-proto", "https")
            .json(body.clone())
            .await
            .assert_ok();
        let saved = Server::find_or_fail(server.id).await?;
        let other = if main == v4 { json!(v6) } else { body["ipv4"].clone() };
        assert_eq!(saved.ip_address.to_string(), main);
        assert_eq!(json!(saved.second_ip_address), other);
        assert_eq!(saved.host_key.as_deref(), body["host_key"].as_str());
        let seen: Vec<_> = seen.lock().unwrap().iter().map(ToString::to_string).collect();
        assert_eq!(seen, tried);
    }

    // Only a valid command makes the panel try an address.
    let remote = support::FakeRemote::new();
    let seen = remote.tried.clone();
    remote.install(&app);
    app.post(format!("/connect/{}/report", "a".repeat(48)))
        .header("x-forwarded-for", v6)
        .header("x-forwarded-proto", "https")
        .json(report())
        .await
        .assert_status(404);
    assert!(seen.lock().unwrap().is_empty());
    Ok(())
}

#[laravel::test(app=panel)]
async fn manual_connection_keeps_the_draft_key_and_revokes_the_command(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let (server, url) = command(&app, &user).await?;
    app.put(format!("/servers/{}", server.public_id))
        .acting_as(&user)
        .form([("name", "manual"), ("ip_address", "203.0.113.6"), ("ssh_port", "22")])
        .await
        .assert_redirect();
    let updated = Server::find_or_fail(server.id).await?;
    assert_eq!(updated.ssh_public_key, server.ssh_public_key);
    assert_eq!(updated.status, ServerStatus::Waiting);
    app.get(url)
        .header("x-forwarded-proto", "https")
        .await
        .assert_ok()
        .assert_see(REFUSED);
    assert!(ConnectToken::for_server(server.id).await?.is_none());
    Ok(())
}

fn public_routes() -> Application {
    app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("CACHE_STORE", "memory"),
            ("SESSION_DRIVER", "memory"),
            ("APP_URL", "https://panel.test"),
        ])
        .create()
}

#[laravel::test(app=public_routes)]
async fn public_routes_throttle_by_ip_before_looking_up_tokens(app: Application) -> laravel::Result<()> {
    // A slow machine must not get an attempt back.
    app.freeze_time();
    let path = "/connect/unknown";
    let post = "/connect/unknown/report";
    for i in 0..31 {
        let response = app.get(path).header("x-forwarded-proto", "https").await;
        if i == 30 {
            response.assert_status(429);
        } else {
            response.assert_ok().assert_see(REFUSED);
        }
        if i <= 20 {
            let report = app
                .post(post)
                .header("x-forwarded-proto", "https")
                .json(json!({}))
                .await;
            report.assert_status(if i == 20 { 429 } else { 404 });
        }
    }
    app.get(path)
        .header("x-forwarded-proto", "https")
        .header("x-forwarded-for", "203.0.113.17")
        .await
        .assert_ok()
        .assert_see(REFUSED);
    Ok(())
}

const OWNER_KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIHGyPZOZ7RwcsKpAgGTF20qbMR/+iyB0Ro2LjbvrAfBv dev@laptop";
const OWNER_FP: &str = "SHA256:FcN42Toi42UDb9H1XvV8e2SVnpYdp6GzbOfdgtUKvrE";

async fn connected(app: &Application, user: &User, fingerprints: &[&str]) -> laravel::Result<Server> {
    connected_with_keys(app, user, fingerprints, &[]).await
}

async fn connected_with_keys(
    app: &Application,
    user: &User,
    fingerprints: &[&str],
    keys: &[&str],
) -> laravel::Result<Server> {
    let (server, url) = command(app, user).await?;
    let mut body = report();
    body["root_keys"] = json!(fingerprints);
    body["signed_in_keys"] = json!(fingerprints);
    body["root_public_keys"] = json!(keys);
    app.post(format!("{url}/report"))
        .header("x-forwarded-for", "203.0.113.4")
        .header("x-forwarded-proto", "https")
        .json(body)
        .await
        .assert_ok();
    Server::find_or_fail(server.id).await
}

#[laravel::test(app=panel)]
async fn claiming_a_reported_key_verifies_access_on_this_server_only(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    let (user, _) = support::owner().await?;
    let server = connected_with_keys(&app, &user, &[OWNER_FP], &[OWNER_KEY]).await?;
    let path = format!("/servers/{}", server.public_id);
    app.get(&path).acting_as(&user).await.assert_inertia().equals(
        "server.connection.found_keys",
        json!([{"comment":"dev@laptop","kind":"ED25519","fingerprint":OWNER_FP}]),
    );
    app.post(format!("{path}/root-keys/claim"))
        .signed_in_as(&user)
        .json(json!({"fingerprint":OWNER_FP}))
        .await
        .assert_redirect_to(&path);
    // The server says whose key it is. The account of the person gets no key from a server.
    assert!(!SshKey::query().exists().await?);
    assert_eq!(
        Server::find_or_fail(server.id).await?.verified_root_keys.as_slice(),
        [OWNER_FP]
    );
    let row = AuditLog::first_where(AuditLog::action.eq("server.root_key.claim")).await?;
    let row = row.or_abort(500)?;
    assert_eq!(
        (row.target.as_str(), row.actor_name.as_str()),
        ("node1", user.name.as_str())
    );
    assert_eq!(
        row.meta,
        Some(json!({"server_id":server.id,"key":"dev@laptop","fingerprint":OWNER_FP}))
    );
    assert!(runner.history().is_empty());
    app.get(&path)
        .acting_as(&user)
        .await
        .assert_inertia()
        .missing("server.connection.found_keys")
        .equals(
            "server.root_key_choices",
            json!([{"name":"dev@laptop","fingerprint":OWNER_FP,"on_root":true,"signed_in":true}]),
        );
    app.post(format!("{path}/provision"))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_redirect_to(&path);
    queue.assert_pushed_where::<ProvisionServer>(|job| job.server.id == server.id && !job.server.console_access);
    let next = connected_with_keys(&app, &user, &[OWNER_FP], &[OWNER_KEY]).await?;
    assert_eq!(next.status, ServerStatus::Waiting);
    app.get(format!("/servers/{}", next.public_id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("server.connection.found_keys.0.fingerprint", OWNER_FP);
    queue.assert_pushed_times::<ProvisionServer>(1);
    Ok(())
}

/// The person who picked the key has it. It counts while they own the team, and another owner picks their own.
#[laravel::test(app=panel)]
async fn a_picked_key_counts_only_while_that_person_is_an_owner(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let _runner = support::FakeRemote::new().install(&app);
    for leaves in [true, false] {
        let (sam, team) = support::owner().await?;
        let kim = User::factory().create().current_team_id(team.id).await?;
        let role = TeamRole::Owner;
        kim.teams().attach((team.id, joined!(Membership { role }))).await?;
        let server = connected_with_keys(&app, &sam, &[OWNER_FP], &[OWNER_KEY]).await?;
        let path = format!("/servers/{}", server.public_id);
        let claim = async |user: &User| {
            app.post(format!("{path}/root-keys/claim"))
                .signed_in_as(user)
                .json(json!({"fingerprint":OWNER_FP}))
                .await
                .assert_redirect_to(&path);
        };
        let on_root_of = async |user: &User| {
            let team = app.get("/settings/team").acting_as(user).await;
            let members = team.assert_inertia().page().props["members"].clone();
            let sam = members.as_array().unwrap().iter().find(|row| row["name"] == sam.name);
            sam.map(|row| row["root_servers"].clone())
        };
        claim(&sam).await;
        assert_eq!(on_root_of(&kim).await, Some(json!(["node1"])));
        // Kim has no key there, but Sam gets in, so nothing more has to be asked.
        let page = app.get(&path).acting_as(&kim).await;
        page.assert_inertia()
            .equals("server.access_proven", true)
            .equals("server.root_key_choices", json!([]));
        if leaves {
            sam.teams().detach(team.id).await?;
        } else {
            let role = TeamRole::Admin;
            sam.teams().update_join_row(&team, joined!(Membership { role })).await?;
        }

        let server = Server::find_or_fail(server.id).await?;
        assert!(app::actions::connect::owner_keys(&server).await?.is_empty());
        let start = || app.post(format!("{path}/provision")).acting_as(&kim).json(json!({}));
        start().await.assert_invalid(&["server"]);
        queue.assert_pushed_times::<ProvisionServer>(usize::from(!leaves));
        app.get(&path)
            .acting_as(&kim)
            .await
            .assert_inertia()
            .missing("server.access_proven")
            .equals("server.root_key_choices", json!([]))
            .equals("server.connection.found_keys.0.fingerprint", OWNER_FP);
        claim(&kim).await;
        start().await.assert_redirect_to(&path);
        queue.assert_pushed_where::<ProvisionServer>(|job| job.server.id == server.id);
    }
    Ok(())
}

#[laravel::test(app=panel)]
async fn a_key_without_a_comment_uses_the_server_name_and_cannot_be_claimed_after_step_three(
    app: Application,
) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let line = OWNER_KEY.strip_suffix(" dev@laptop").unwrap();
    let mut server = connected_with_keys(&app, &user, &[OWNER_FP], &[line]).await?;
    let url = format!("/servers/{}/root-keys/claim", server.public_id);
    let claim = || app.post(&url).signed_in_as(&user).json(json!({"fingerprint":OWNER_FP}));
    claim().await.assert_redirect();
    app.get(format!("/servers/{}", server.public_id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("server.root_key_choices.0.name", "Key on node1");
    update!(server { provision_step: 4 }).await?;
    claim().await.assert_invalid(&["ssh_key_id"]);
    Ok(())
}

#[laravel::test(app=panel)]
async fn claiming_an_already_saved_key_keeps_its_name_and_marks_it_once(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let server = connected_with_keys(&app, &user, &[OWNER_FP], &[OWNER_KEY]).await?;
    let key = saved_key(&user).await?;
    for _ in 0..2 {
        app.post(format!("/servers/{}/root-keys/claim", server.public_id))
            .signed_in_as(&user)
            .json(json!({"fingerprint":OWNER_FP}))
            .await
            .assert_redirect();
    }
    assert_eq!(SshKey::query().filter(SshKey::user_id.eq(user.id)).count().await?, 1);
    assert_eq!(SshKey::find_or_fail(key.id).await?.name, "MacBook");
    let rows = AuditLog::query().filter(AuditLog::action.eq("server.root_key.claim"));
    assert_eq!(rows.count().await?, 1);
    app.get(format!("/servers/{}", server.public_id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .has_count("server.root_key_choices", 1);
    assert_eq!(
        Server::find_or_fail(server.id).await?.verified_root_keys.as_slice(),
        [OWNER_FP]
    );
    Ok(())
}

#[laravel::test(app=panel)]
async fn claims_require_an_owner_and_a_plain_key_in_this_servers_latest_report(
    app: Application,
) -> laravel::Result<()> {
    let (admin, _) = support::member(TeamRole::Admin).await?;
    let (user, _) = support::owner().await?;
    let server = connected_with_keys(&app, &admin, &[OWNER_FP], &[OWNER_KEY]).await?;
    let path = format!("/servers/{}", server.public_id);
    let url = format!("{path}/root-keys/claim");
    let input = json!({"fingerprint":OWNER_FP});
    app.get(&path)
        .acting_as(&admin)
        .await
        .assert_inertia()
        .missing("server.connection.found_keys");
    app.post(&url).json(input.clone()).await.assert_status(401);
    app.post(&url)
        .signed_in_as(&admin)
        .json(input.clone())
        .await
        .assert_forbidden();
    app.post(&url)
        .signed_in_as(&user)
        .json(input.clone())
        .await
        .assert_not_found();

    let server = connected_with_keys(&app, &user, &[OWNER_FP], &[&format!("restrict {OWNER_KEY}")]).await?;
    let token = ConnectToken::for_server(server.id).await?.unwrap();
    assert_eq!(token.report.unwrap()["facts"]["root_public_keys"], json!([]));
    app.post(format!("/servers/{}/root-keys/claim", server.public_id))
        .signed_in_as(&user)
        .json(input.clone())
        .await
        .assert_invalid(&["fingerprint"]);

    let server = connected_with_keys(&app, &user, &[OWNER_FP], &[OWNER_KEY]).await?;
    let path = format!("/servers/{}", server.public_id);
    let url = format!("{path}/root-keys/claim");
    let other = ssh_keys::generate("other")?.public_key;
    app.post(&url)
        .signed_in_as(&user)
        .json(json!({"fingerprint":ssh_keys::fingerprint(&other),"public_key":other}))
        .await
        .assert_invalid(&["fingerprint"]);
    app.post(format!("{path}/connect"))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_ok();
    app.post(&url)
        .signed_in_as(&user)
        .json(input)
        .await
        .assert_invalid(&["fingerprint"]);
    assert!(Server::find_or_fail(server.id).await?.verified_root_keys.is_empty());
    assert!(!SshKey::query().filter(SshKey::user_id.eq(user.id)).exists().await?);
    Ok(())
}

async fn saved_key(user: &User) -> laravel::Result<SshKey> {
    create!(SshKey {
        user_id: user.id,
        name: "MacBook",
        public_key: OWNER_KEY,
        fingerprint: OWNER_FP,
    })
    .await
}

#[laravel::test(app=panel)]
async fn owner_can_add_a_saved_or_new_key_then_start_without_console_access(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("server.root_key.add", sokmo_engine::FakeResponse::ok().stdout(OWNER_FP));
    for paste in [false, true] {
        let (user, _) = support::owner().await?;
        let server = connected(&app, &user, &[]).await?;
        let path = format!("/servers/{}", server.public_id);
        let input = if paste {
            json!({"name":"MacBook","public_key":OWNER_KEY})
        } else {
            let key = saved_key(&user).await?;
            app.post(format!("{path}/provision"))
                .acting_as(&user)
                .json(json!({}))
                .await
                .assert_invalid(&["server"]);
            json!({"ssh_key_id":key.public_id})
        };
        app.post(format!("{path}/root-keys"))
            .signed_in_as(&user)
            .json(input)
            .await
            .assert_redirect_to(&path);
        let key = SshKey::first_where(SshKey::user_id.eq(user.id)).await?.or_abort(404)?;
        assert_eq!(key.public_key, OWNER_KEY);
        assert_eq!(key.fingerprint, OWNER_FP);
        let cmd = runner.history().pop().unwrap();
        let body = OWNER_KEY.strip_suffix(" dev@laptop").unwrap();
        assert_eq!(cmd.stdin.unwrap(), format!("{body} sokmo:{OWNER_FP}\n").as_bytes());
        assert!(!cmd.script.contains(body));
        assert!(!cmd.script.contains(OWNER_FP));
        app.get(&path)
            .acting_as(&user)
            .await
            .assert_inertia()
            .has_count("server.root_key_choices", 1)
            .equals("server.root_key_choices.0.name", "MacBook")
            .equals("server.root_key_choices.0.on_root", true)
            .missing("server.root_key_choices.0.public_key");
        let entry = AuditLog::query()
            .filter(AuditLog::team_id.eq(user.current_team_id) & AuditLog::action.eq("server.root_key.add"))
            .first_or_fail()
            .await?;
        assert_eq!(entry.target, server.name);
        assert_eq!(
            entry.meta,
            Some(json!({"server_id":server.id,"key":"MacBook","fingerprint":OWNER_FP}))
        );
        app.post(format!("{path}/root-keys"))
            .signed_in_as(&user)
            .json(json!({"ssh_key_id":key.public_id}))
            .await
            .assert_redirect_to(&path);
        assert_eq!(Server::find_or_fail(server.id).await?.verified_root_keys.len(), 1);
        // It was put there a moment ago, so nobody knows yet that it works.
        app.post(format!("{path}/provision"))
            .acting_as(&user)
            .json(json!({}))
            .await
            .assert_invalid(&["server"]);
        runner.on_key(
            "server.signed_in_keys",
            sokmo_engine::FakeResponse::ok().stdout(OWNER_FP),
        );
        app.post(format!("{path}/sign-in"))
            .acting_as(&user)
            .json(json!({}))
            .await
            .assert_redirect_to(&path);
        queue.assert_pushed_where::<ProvisionServer>(|job| job.server.id == server.id && !job.server.console_access);
    }
    Ok(())
}

#[laravel::test(app=panel)]
async fn a_key_on_root_waits_until_somebody_signed_in_with_it(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = support::owner().await?;
    let key = saved_key(&user).await?;
    let another = ssh_keys::fingerprint(&ssh_keys::generate("")?.public_key).unwrap();
    let (server, url) = command(&app, &user).await?;
    let path = format!("/servers/{}", server.public_id);
    // The key of an old laptop: it is there, and the person came in with another one.
    let mut body = report();
    body["root_keys"] = json!([key.fingerprint]);
    body["signed_in_keys"] = json!([another]);
    app.post(format!("{url}/report"))
        .header("x-forwarded-for", "203.0.113.4")
        .header("x-forwarded-proto", "https")
        .json(body)
        .await
        .assert_ok()
        .assert_json_path("connected", true)
        .assert_json_path("proceed", false);
    app.get(&path)
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("server.status", "waiting")
        .equals("server.waits_for_sign_in", true)
        .equals("server.root_key_choices.0.on_root", true)
        .equals("server.root_key_choices.0.signed_in", false);
    app.post(format!("{path}/provision"))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_invalid(&["server"]);

    let look = async |who: &User| app.post(format!("{path}/sign-in")).acting_as(who).json(json!({})).await;
    let deployer = User::factory()
        .recycle(&team)
        .with_role(TeamRole::Deployer)
        .create()
        .await?;
    look(&deployer).await.assert_forbidden();
    for answer in [
        sokmo_engine::FakeResponse::exit(255),
        sokmo_engine::FakeResponse::ok(),
        sokmo_engine::FakeResponse::ok().stdout(&another),
    ] {
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key("server.signed_in_keys", answer);
        look(&user).await.assert_redirect_to(&path);
        assert_eq!(Server::find_or_fail(server.id).await?.status, ServerStatus::Waiting);
    }
    queue.assert_nothing_pushed();
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "server.signed_in_keys",
        sokmo_engine::FakeResponse::ok().stdout(&another).stdout(OWNER_FP),
    );
    for _ in 0..2 {
        look(&user).await.assert_redirect_to(&path);
        queue.assert_pushed_times::<ProvisionServer>(1);
    }
    let started = Server::find_or_fail(server.id).await?;
    assert_eq!(started.status, ServerStatus::Provisioning);
    assert!(!started.console_access);
    assert_eq!(runner.keys(), ["server.signed_in_keys"], "not asked again after that");
    Ok(())
}

#[laravel::test(app=panel)]
async fn a_key_saved_after_connect_still_matches_the_original_report(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, _) = support::owner().await?;
    let server = connected(&app, &user, &[OWNER_FP]).await?;
    saved_key(&user).await?;
    let path = format!("/servers/{}", server.public_id);
    app.get(&path)
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("server.root_key_choices.0.on_root", true);
    app.post(format!("{path}/provision"))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_redirect_to(&path);
    queue.assert_pushed_times::<ProvisionServer>(1);
    Ok(())
}

#[laravel::test(app=panel)]
async fn root_keys_are_only_for_owners_on_their_current_team_before_setup(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (admin, _) = support::member(TeamRole::Admin).await?;
    let (owner, _) = support::owner().await?;
    let admin_server = connected(&app, &admin, &[]).await?;
    let path = format!("/servers/{}", admin_server.public_id);
    app.get(&path)
        .acting_as(&admin)
        .await
        .assert_inertia()
        .missing("server.root_key_choices");
    let input = json!({"name":"MacBook","public_key":OWNER_KEY});
    app.post(format!("{path}/root-keys"))
        .signed_in_as(&admin)
        .json(input.clone())
        .await
        .assert_forbidden();
    app.post(format!("{path}/root-keys"))
        .signed_in_as(&owner)
        .json(input.clone())
        .await
        .assert_not_found();

    let mut server = connected(&app, &owner, &[]).await?;
    let url = format!("/servers/{}/root-keys", server.public_id);
    app.post(&url).json(input.clone()).await.assert_status(401);
    let other = saved_key(&admin).await?;
    app.post(&url)
        .signed_in_as(&owner)
        .json(json!({"ssh_key_id":other.public_id}))
        .await
        .assert_invalid(&["ssh_key_id"]);
    for (status, provision_step) in [
        (ServerStatus::Waiting, 4),
        (ServerStatus::Provisioning, 1),
        (ServerStatus::Failed, 0),
    ] {
        update!(server { status, provision_step }).await?;
        app.post(&url)
            .signed_in_as(&owner)
            .json(input.clone())
            .await
            .assert_invalid(&["ssh_key_id"]);
    }
    assert!(runner.history().is_empty());
    assert!(!SshKey::query().filter(SshKey::user_id.eq(owner.id)).exists().await?);
    Ok(())
}

#[laravel::test(app=panel)]
async fn root_key_validation_and_remote_readback_are_required(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "server.root_key.add",
        sokmo_engine::FakeResponse::ok().stdout("SHA256:wrong"),
    );
    let (user, _) = support::owner().await?;
    let server = connected(&app, &user, &[]).await?;
    let path = format!("/servers/{}", server.public_id);
    let url = format!("{path}/root-keys");
    for bad in [
        "junk".to_owned(),
        format!("command=\"sh\" {OWNER_KEY}"),
        format!("from=\"*\" {OWNER_KEY}"),
        format!("{OWNER_KEY}\n{OWNER_KEY}"),
    ] {
        app.post(&url)
            .signed_in_as(&user)
            .json(json!({"name":"MacBook","public_key":bad}))
            .await
            .assert_invalid(&["public_key"]);
    }
    assert!(runner.history().is_empty());
    app.post(&url)
        .signed_in_as(&user)
        .json(json!({"name":"MacBook","public_key":OWNER_KEY}))
        .await
        .assert_invalid(&["ssh_key_id"]);
    assert_eq!(runner.history().len(), 1);
    assert!(Server::find_or_fail(server.id).await?.verified_root_keys.is_empty());
    app.get(&path)
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("server.root_key_choices.0.on_root", false);
    app.post(format!("{path}/provision"))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_invalid(&["server"]);
    Ok(())
}

#[laravel::test]
async fn root_key_pastes_share_the_settings_limit_and_are_throttled(app: Application) -> laravel::Result<()> {
    // A slow machine must not get an attempt back.
    app.freeze_time();
    let runner = support::FakeRemote::new().install(&app);
    let (owner, team) = support::owner().await?;
    let server = Server::factory()
        .recycle(&team)
        .state(|server, _| server.status(ServerStatus::Waiting).provision_step(0))
        .create()
        .await?;
    for i in 0..20 {
        let key = ssh_keys::generate("test")?.public_key;
        let fingerprint = ssh_keys::fingerprint(&key).unwrap();
        create!(SshKey {
            user_id: owner.id,
            name: format!("Key {i}"),
            public_key: key,
            fingerprint
        })
        .await?;
    }
    let path = format!("/servers/{}/root-keys", server.public_id);
    for attempt in 1..=11 {
        let response = app
            .post(&path)
            .signed_in_as(&owner)
            .json(json!({"name":"MacBook", "public_key":OWNER_KEY}))
            .await;
        if attempt <= 10 {
            response.assert_invalid(&["public_key"]);
        } else {
            response.assert_status(429);
        }
    }
    assert!(runner.history().is_empty());
    Ok(())
}

#[laravel::test(app=panel)]
async fn a_slow_root_key_check_releases_the_server_row_and_excludes_another_add(
    app: Application,
) -> laravel::Result<()> {
    let mut remote = support::FakeRemote::new();
    let pause = remote.pause("server.root_key.add");
    let runner = remote.install(&app);
    runner.on_key("server.root_key.add", sokmo_engine::FakeResponse::ok().stdout(OWNER_FP));
    let (user, _) = support::owner().await?;
    let server = connected(&app, &user, &[]).await?;
    let path = format!("/servers/{}/root-keys", server.public_id);
    let add = async {
        app.post(&path)
            .signed_in_as(&user)
            .json(json!({"name":"MacBook","public_key":OWNER_KEY}))
            .await
    };
    tokio::pin!(add);
    tokio::select! {
        response = &mut add => panic!("root key verification did not pause: {:?}", response.status()),
        () = pause.started.notified() => {}
    }
    let mut current = Server::find_or_fail(server.id).await?;
    assert!(current.adding_root_key());
    assert!(current.verified_root_keys.is_empty());
    update!(current {
        size_label: "updated while waiting"
    })
    .await?;
    app.post(&path)
        .signed_in_as(&user)
        .json(json!({"name":"Another","public_key":OWNER_KEY}))
        .await
        .assert_status(423);
    pause.resume.notify_one();
    add.await.assert_redirect();
    let saved = Server::find_or_fail(server.id).await?;
    assert!(saved.root_key_started_at.is_none());
    assert_eq!(saved.verified_root_keys.as_slice(), [OWNER_FP]);
    assert_eq!(saved.size_label, "updated while waiting");
    assert_eq!(runner.keys(), ["server.root_key.add"]);
    Ok(())
}

#[laravel::test(app=panel)]
async fn a_mismatched_source_requires_an_owner_to_confirm_this_report(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = support::owner().await?;
    let admin = User::factory()
        .recycle(&team)
        .with_role(TeamRole::Admin)
        .create()
        .await?;
    let key = saved_key(&user).await?;
    let (server, url) = command(&app, &user).await?;
    let path = format!("/servers/{}", server.public_id);
    let mut body = report();
    body["root_keys"] = json!([key.fingerprint]);
    body["signed_in_keys"] = json!([key.fingerprint]);
    app.post(format!("{url}/report"))
        .header("x-forwarded-proto", "https")
        .header("x-forwarded-for", "198.51.100.7")
        .json(body)
        .await
        .assert_ok()
        .assert_json_path("proceed", false);
    let waiting = Server::find_or_fail(server.id).await?;
    assert_eq!(waiting.status, ServerStatus::Waiting);
    assert!(waiting.host_key.is_none());
    let page = app.get(&path).acting_as(&user).await;
    let props = page.assert_ok().assert_inertia();
    props
        .equals("server.connection.confirmation.source", "198.51.100.7")
        .equals("server.connection.confirmation.address", "203.0.113.4");
    let nonce = &props.page().props["server"]["connection"]["confirmation"]["nonce"];
    app.get(&path)
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .missing("server.connection.confirmation.nonce")
        .etc();
    let confirm = format!("{path}/connect/confirm");
    app.post(&confirm)
        .acting_as(&admin)
        .json(json!({"nonce":nonce}))
        .await
        .assert_forbidden();
    app.post(&confirm)
        .acting_as(&user)
        .json(json!({"nonce":"stale"}))
        .await
        .assert_status(422);
    app.post(format!("{path}/provision"))
        .acting_as(&user)
        .json(json!({"console_access":true}))
        .await
        .assert_status(422);
    queue.assert_nothing_pushed();
    app.post(&confirm)
        .acting_as(&user)
        .json(json!({"nonce":nonce}))
        .await
        .assert_redirect_to(&path);
    assert_eq!(
        Server::find_or_fail(server.id).await?.status,
        ServerStatus::Provisioning
    );
    app.post(&confirm)
        .acting_as(&user)
        .json(json!({"nonce":nonce}))
        .await
        .assert_status(422);
    queue.assert_pushed_times::<ProvisionServer>(1);
    Ok(())
}

/// The report of a server whose public address is translated outside it.
fn translated(key: &str) -> Value {
    let mut body = report();
    body["ipv4"] = Value::Null;
    body["ipv6"] = Value::Null;
    body["private_ipv4"] = Value::Null;
    body["addresses"] = json!(["10.128.0.2"]);
    body["ports"] = json!([22]);
    body["root_keys"] = json!([key]);
    body["signed_in_keys"] = json!([key]);
    body
}

async fn send(app: &Application, url: &str, source: &str, body: &Value) -> Value {
    let answer = app
        .post(format!("{url}/report"))
        .header("x-forwarded-proto", "https")
        .header("x-forwarded-for", source)
        .json(body.clone())
        .await;
    answer.assert_ok();
    answer.json()
}

#[laravel::test(app=panel)]
async fn an_address_that_the_server_does_not_see_is_used_after_an_owner_confirmed_it(
    app: Application,
) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, _) = support::owner().await?;
    let key = saved_key(&user).await?;
    let (server, url) = command(&app, &user).await?;
    let path = format!("/servers/{}", server.public_id);
    let confirm = format!("{path}/connect/confirm");
    let mut body = translated(&key.fingerprint);
    body["ports"] = json!([2222, 22]);
    let there = (
        "198.51.100.7".to_owned(),
        2222,
        body["host_key"].as_str().map(str::to_owned),
    );
    let remote = support::FakeRemote::new();
    let (connections, tried) = (remote.connections.clone(), remote.tried.clone());
    remote.install(&app);

    // The key goes on the server first, so that the panel can look at the address later.
    body["asks"] = json!(true);
    body["installed"] = json!(false);
    assert_eq!(send(&app, &url, "198.51.100.7", &body).await["add_key"], true);
    body["asks"] = json!(false);
    body["installed"] = json!(true);
    let answer = send(&app, &url, "198.51.100.7", &body).await;
    assert_eq!((&answer["proceed"], &answer["answer"]), (&json!(false), &json!(true)));
    let page = app.get(&path).acting_as(&user).await;
    let props = page.assert_ok().assert_inertia();
    props
        .equals("server.ip_address", "0.0.0.0")
        .equals("server.connection.confirmation.source", "198.51.100.7")
        .equals("server.connection.confirmation.address", "198.51.100.7")
        .equals("server.connection.confirmation.port", 2222)
        .equals("server.connection.confirmation.own", json!(["10.128.0.2"]))
        .equals("server.connection.failures", json!([]));
    let nonce = props.page().props["server"]["connection"]["confirmation"]["nonce"].clone();
    app.post(&confirm)
        .acting_as(&user)
        .json(json!({"nonce":"stale"}))
        .await
        .assert_status(422);
    let unchanged = async || {
        let waiting = Server::find_or_fail(server.id).await?;
        assert_eq!(waiting.status, ServerStatus::Waiting);
        assert!(waiting.ip_address.is_unspecified() && waiting.host_key.is_none());
        queue.assert_nothing_pushed();
        Ok::<(), laravel::Error>(())
    };
    unchanged().await?;
    // Nobody confirmed it yet, so the panel went nowhere.
    assert_eq!(connections.load(std::sync::atomic::Ordering::Relaxed), 0);
    assert!(tried.lock().unwrap().is_empty());

    // The way out of a private network can be another machine, or one without SSH.
    let mut rebuilt = support::FakeRemote::new();
    rebuilt.rebuilt = Some(server.id);
    for (remote, reason) in [
        (rebuilt, "Another machine answers at 198.51.100.7"),
        (
            support::FakeRemote::new().refusing("ssh: connect to host 198.51.100.7 port 2222: Connection timed out"),
            "Sokmo can’t sign in at 198.51.100.7, port 2222",
        ),
    ] {
        let asked = remote.asked.clone();
        remote.install(&app);
        let refused = app.post(&confirm).acting_as(&user).json(json!({"nonce":nonce})).await;
        refused.assert_status(422);
        let message = refused.json()["errors"]["address"][0].to_string();
        assert!(message.contains(reason), "{message}");
        assert_eq!(asked.lock().unwrap().as_slice(), std::slice::from_ref(&there));
        unchanged().await?;
    }

    let remote = support::FakeRemote::new();
    let asked = remote.asked.clone();
    let runner = remote.install(&app);
    app.post(&confirm)
        .acting_as(&user)
        .json(json!({"nonce":nonce}))
        .await
        .assert_redirect_to(&path);
    // Only the server that sent the report has this key.
    assert_eq!(*asked.lock().unwrap(), [there]);
    assert_eq!(runner.keys(), ["server.sign_in"]);
    let saved = Server::find_or_fail(server.id).await?;
    assert_eq!(
        (saved.ip_address.to_string().as_str(), saved.ssh_port),
        ("198.51.100.7", 2222)
    );
    assert_eq!(saved.second_ip_address, None);
    assert_eq!(saved.host_key.as_deref(), body["host_key"].as_str());
    assert_eq!(saved.status, ServerStatus::Provisioning);
    queue.assert_pushed_times::<ProvisionServer>(1);
    Ok(())
}

#[laravel::test(app=panel)]
async fn a_server_without_a_public_address_hears_what_was_found(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, _) = support::owner().await?;
    let (server, url) = command(&app, &user).await?;
    let path = format!("/servers/{}", server.public_id);
    let mut body = translated("");
    body["root_keys"] = json!([]);
    body["signed_in_keys"] = json!([]);
    let failures = async || {
        let page = app.get(&path).acting_as(&user).await;
        page.assert_ok().assert_inertia().page().props["server"]["connection"]["failures"].clone()
    };
    // The panel and the server share a private network, so no public address was seen at all.
    let answer = send(&app, &url, "10.128.0.9", &body).await;
    assert_eq!(
        (&answer["connected"], &answer["retryable"]),
        (&json!(false), &json!(true))
    );
    assert_eq!(
        failures().await,
        json!([
            "Sokmo found only 10.128.0.2 on this server, and no public address. Give it one, or enter its details by hand."
        ])
    );
    body["addresses"] = json!([]);
    send(&app, &url, "10.128.0.9", &body).await;
    assert_eq!(
        failures().await,
        json!(["Sokmo found no public address on this server. Give it one, or enter its details by hand."])
    );

    // Another check failed: the address that was only seen is not kept, because nobody confirmed it.
    body["free_mb"] = json!(100);
    send(&app, &url, "198.51.100.7", &body).await;
    assert_eq!(failures().await, json!(["Free up at least 2 GB of disk space."]));
    assert!(Server::find_or_fail(server.id).await?.ip_address.is_unspecified());

    // The details by hand take the place of the report that failed.
    app.put(&path)
        .acting_as(&user)
        .form([("name", "inside"), ("ip_address", "10.128.0.2"), ("ssh_port", "22")])
        .await
        .assert_redirect_to(&path);
    let saved = Server::find_or_fail(server.id).await?;
    assert_eq!(saved.ip_address.to_string(), "10.128.0.2");
    assert!(ConnectToken::for_server(server.id).await?.is_none());
    queue.assert_nothing_pushed();
    Ok(())
}

#[laravel::test(app=panel)]
async fn another_address_by_hand_ends_the_question_about_the_one_that_was_seen(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, _) = support::owner().await?;
    let (server, url) = command(&app, &user).await?;
    let path = format!("/servers/{}", server.public_id);
    let mut body = translated("");
    body["root_keys"] = json!([]);
    body["signed_in_keys"] = json!([]);
    send(&app, &url, "198.51.100.7", &body).await;
    let token = ConnectToken::for_server(server.id).await?.unwrap();
    assert!(token.confirmation().is_some());
    app.put(&path)
        .acting_as(&user)
        .form([("name", "web"), ("ip_address", "203.0.113.20"), ("ssh_port", "2222")])
        .await
        .assert_redirect_to(&path);
    let saved = Server::find_or_fail(server.id).await?;
    assert_eq!(
        (saved.ip_address.to_string().as_str(), saved.ssh_port),
        ("203.0.113.20", 2222)
    );
    assert!(ConnectToken::for_server(server.id).await?.is_none());
    Ok(())
}

#[laravel::test(app=panel)]
async fn install_commands_only_reuse_drafts_in_the_requested_project(app: Application) -> laravel::Result<()> {
    use app::models::Project;
    let (user, team) = support::owner().await?;
    let (draft, _) = command(&app, &user).await?;
    let shop = create!(Project {
        team: &team,
        name: "Shop"
    })
    .await?;
    let foreign = Server::factory().create().await?;
    let other = Project::find_or_fail(foreign.project_id).await?;
    app.post("/servers/connect")
        .acting_as(&user)
        .json(json!({"project_id":other.public_id}))
        .await
        .assert_not_found();
    for _ in 0..2 {
        app.post("/servers/connect")
            .acting_as(&user)
            .json(json!({"project_id":shop.public_id}))
            .await
            .assert_ok();
    }
    assert_eq!(Server::query().filter(Server::project_id.eq(shop.id)).count().await?, 1);
    assert_eq!(Server::find_or_fail(draft.id).await?.project_id, draft.project_id);
    Ok(())
}

fn panel_without_https() -> Application {
    app::testing::configure()
        .with_env("APP_URL", "http://203.0.113.9")
        .create()
}

/// What both pages that add a server say about the panel's own address.
async fn missing_address(app: &Application, user: &User) -> Value {
    let mut answers = Vec::new();
    for page in ["/servers/create", "/servers/create/digitalocean"] {
        let response = app.get(page).acting_as(user).await;
        answers.push(response.assert_ok().assert_inertia().page().props["missing_address"].clone());
    }
    assert_eq!(answers[0], answers[1]);
    answers.remove(0)
}

#[laravel::test(app = panel_without_https)]
async fn the_page_says_at_once_that_the_panel_needs_https(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let missing = missing_address(&app, &user).await;
    assert_eq!(missing["current"], "http://203.0.113.9");
    // Outside production the steps are for somebody's own computer.
    assert_eq!(missing["local"], true);
    assert_eq!(missing["file"], ".env");
    assert_eq!(missing["docker"], false);
    app.post("/servers/connect")
        .acting_as(&user)
        .json(json!({"name":"web","provider":"","postgres_version":18}))
        .await
        .assert_invalid(&["panel"]);
    Ok(())
}

fn container_without_https() -> Application {
    app::testing::configure()
        .with_env("APP_URL", "http://localhost:8000")
        .with_env("SOKMO_DOCKER", "true")
        .create()
}

#[laravel::test(app = container_without_https)]
async fn a_container_gets_the_steps_of_a_container(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    assert_eq!(missing_address(&app, &user).await["docker"], true);
    Ok(())
}

#[laravel::test(app = panel)]
async fn a_panel_with_https_says_nothing_about_its_address(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    assert!(missing_address(&app, &user).await.is_null());
    Ok(())
}
