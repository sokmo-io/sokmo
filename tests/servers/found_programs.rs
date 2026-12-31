//! Programs that were on a server before Sokmo: setup waits for an answer, and one machine is one server.

use crate::support;

use crate::support::SignsIn as _;
use app::jobs::ProvisionServer;
use app::models::{ConnectToken, Server, ServerRole, ServerStatus, SshKey, User, WebServer};
use app::services::ssh_keys;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use serde_json::Value;
use sokmo_engine::FakeResponse;

pub(super) fn panel() -> Application {
    app::testing::configure()
        .with_env("APP_URL", "https://panel.test")
        .create()
}

/// A draft with this role, and where its server reports to.
pub(super) async fn draft(
    app: &Application,
    user: &User,
    role: &str,
    web_server: &str,
) -> laravel::Result<(Server, String)> {
    let response = app
        .post("/servers/connect")
        .acting_as(user)
        .json(json!({"name":"web-1","role":role,"web_server":web_server}))
        .await;
    response.assert_ok();
    let body = response.json();
    let command = body["command"].as_str().unwrap();
    let path = command.split_whitespace().nth(2).unwrap();
    let id = body["id"].as_str().unwrap().to_owned();
    let server = Server::query()
        .get()
        .await?
        .into_iter()
        .find(|s| s.public_id.to_string() == id);
    Ok((
        server.unwrap(),
        format!("{}/report", path.trim_start_matches("https://panel.test")),
    ))
}

/// A server that passes every check. A key of its owner is on it.
pub(super) async fn report(user: &User, programs: Value) -> laravel::Result<Value> {
    let key = ssh_keys::generate("owner")?.public_key;
    let fingerprint = ssh_keys::fingerprint(&key).unwrap();
    create!(SshKey {
        user_id: user.id,
        name: "Owner",
        public_key: key,
        fingerprint: &fingerprint
    })
    .await?;
    let host_key = ssh_keys::generate("")?.public_key;
    Ok(json!({"hostname":"node1","ipv4":"203.0.113.4","ipv6":null,"ports":[22],
        "host_key":host_key.trim(),"root_keys":[fingerprint],"signed_in_keys":[fingerprint],"ram_mb":2048,"cpus":2,"disk_mb":20480,"free_mb":4096,
        "ubuntu":true,"x86_64":true,"systemd":true,"container":false,"panel":true,"mirrors":true,
        "root_login":true,"installed":true,"programs":programs}))
}

pub(super) async fn send(app: &Application, url: &str, body: &Value) -> Value {
    let response = app
        .post(url)
        .header("x-forwarded-for", "203.0.113.4")
        .header("x-forwarded-proto", "https")
        .json(body.clone())
        .await;
    response.assert_ok();
    response.json()
}

pub(super) fn mysql() -> Value {
    json!({"name":"mysql","kind":"database","running":true,"ports":[3306]})
}

fn nginx() -> Value {
    json!({"name":"nginx","kind":"web","running":true,"ports":[80,443]})
}

#[laravel::test(app=panel)]
async fn setup_waits_until_a_person_answers_for_what_runs_there(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, _) = support::owner().await?;
    let (server, url) = draft(&app, &user, "database", "caddy").await?;
    let body = report(&user, json!([nginx(), mysql()])).await?;

    let reply = send(&app, &url, &body).await;
    assert_eq!(reply["answer"], true);
    assert_eq!((&reply["proceed"], &reply["connected"]), (&json!(false), &json!(true)));
    queue.assert_nothing_pushed();
    let path = format!("/servers/{}", server.public_id);
    app.get(&path)
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("server.status", "waiting")
        .equals("server.found.asks", true)
        .equals("server.found.programs.0.name", "nginx")
        .equals("server.found.programs.0.effect", "closed")
        .equals("server.found.programs.1.effect", "closed");

    // Time does not answer, and neither does the button of the next step.
    app.travel(26.hours());
    app::actions::connect::expire_drafts().await?;
    app.post(format!("{path}/provision"))
        .acting_as(&user)
        .json(json!({"console_access":true,"address":"203.0.113.4:22"}))
        .await
        .assert_invalid(&["server"]);
    app.post(format!("{path}/found"))
        .acting_as(&user)
        .json(json!({"seen":["nginx"]}))
        .await
        .assert_invalid(&["server"]);
    queue.assert_nothing_pushed();

    app.post(format!("{path}/found"))
        .acting_as(&user)
        .json(json!({"seen":["nginx","mysql"]}))
        .await
        .assert_redirect_to(&path);
    queue.assert_pushed_times::<ProvisionServer>(1);
    let saved = Server::find_or_fail(server.id).await?;
    assert_eq!(saved.status, ServerStatus::Provisioning);
    assert_eq!(saved.agreed_programs(), ["nginx", "mysql"]);
    app.assert_database_has("audit_logs", json!({"action":"server.found.agree","target":"web-1"}))
        .await;
    Ok(())
}

#[laravel::test(app=panel)]
async fn a_clean_server_and_an_older_script_start_as_before(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, _) = support::owner().await?;
    for (count, programs) in [(1, json!([])), (2, Value::Null)] {
        let (server, url) = draft(&app, &user, "app_database", "caddy").await?;
        let mut body = report(&user, programs.clone()).await?;
        if programs.is_null() {
            body.as_object_mut().unwrap().remove("programs");
        }
        let reply = send(&app, &url, &body).await;
        assert_eq!(reply["proceed"], true);
        assert!(reply.get("answer").is_none() && reply.get("message").is_none());
        queue.assert_pushed_times::<ProvisionServer>(count);
        assert!(Server::find_or_fail(server.id).await?.found.is_none());
    }
    Ok(())
}

#[laravel::test(app=panel)]
async fn another_role_after_the_answer_asks_again(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, _) = support::owner().await?;
    let (server, url) = draft(&app, &user, "database", "nginx").await?;
    let mut body = report(&user, json!([nginx()])).await?;
    // Nobody of the team can log in yet, so the answer does not start the setup.
    body["root_keys"] = json!([]);
    send(&app, &url, &body).await;
    let path = format!("/servers/{}", server.public_id);
    app.post(format!("{path}/found"))
        .acting_as(&user)
        .json(json!({"seen":["nginx"]}))
        .await
        .assert_redirect_to(&path);
    queue.assert_nothing_pushed();
    let mut saved = Server::find_or_fail(server.id).await?;
    assert!(!saved.needs_an_answer());

    update!(saved {
        role: ServerRole::App,
        web_server: WebServer::Nginx
    })
    .await?;
    assert!(saved.needs_an_answer());
    app.get(&path)
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("server.found.programs.0.effect", "replaced");
    Ok(())
}

#[laravel::test(app=panel)]
async fn what_stands_in_the_way_is_said_before_the_key_is_added(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    let (user, _) = support::owner().await?;
    let (server, url) = draft(&app, &user, "app", "caddy").await?;
    let mut body = report(&user, json!([nginx()])).await?;
    body["installed"] = json!(false);
    body["asks"] = json!(true);

    let reply = send(&app, &url, &body).await;
    assert!(reply.get("add_key").is_none());
    assert_eq!(reply["retryable"], true);
    let sentence = "Nginx has the ports 80 and 443, which Caddy needs. Use another server, or stop Nginx there first.";
    assert_eq!(reply["message"], sentence);
    let path = format!("/servers/{}", server.public_id);
    app.get(&path)
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("server.connection.failures.0", sentence);
    app.post(format!("{path}/found"))
        .acting_as(&user)
        .json(json!({"seen":["nginx"]}))
        .await
        .assert_invalid(&["server"]);

    // It is stopped, and the same command goes on. The question changes nothing by itself.
    body["programs"] = json!([]);
    let token = ConnectToken::for_server(server.id).await?.unwrap();
    assert_eq!(send(&app, &url, &body).await["add_key"], true);
    assert_eq!(ConnectToken::for_server(server.id).await?.unwrap().report, token.report);
    body["asks"] = json!(false);
    body["installed"] = json!(true);
    assert_eq!(send(&app, &url, &body).await["proceed"], true);
    queue.assert_pushed_times::<ProvisionServer>(1);
    assert!(runner.history().is_empty());
    Ok(())
}

/// Step 5 of a server with databases needs port 5432, also when nobody outside reaches what has it.
#[laravel::test(app=panel)]
async fn a_program_on_the_port_of_postgresql_is_in_the_way_of_a_database(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, _) = support::owner().await?;
    let mut body = report(&user, json!([])).await?;
    body["installed"] = json!(false);
    body["asks"] = json!(true);
    let (server, url) = draft(&app, &user, "database", "caddy").await?;
    for (ports, inside) in [(json!([5432]), json!([])), (json!([]), json!([5432]))] {
        body["programs"] = json!([{"name":"haproxy","kind":"other","running":true,"ports":ports,"local_ports":inside}]);
        let reply = send(&app, &url, &body).await;
        assert!(reply.get("add_key").is_none(), "{reply}");
        assert_eq!(
            reply["message"],
            "haproxy has port 5432, which PostgreSQL needs. Use another server, or stop haproxy there first."
        );
        app.get(format!("/servers/{}", server.public_id))
            .acting_as(&user)
            .await
            .assert_inertia()
            .equals("server.found.programs.0.blocks", json!([5432]));
    }
    queue.assert_nothing_pushed();
    Ok(())
}

#[laravel::test(app=panel)]
async fn one_machine_is_one_server_of_a_team(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, _) = support::owner().await?;
    let (first, url) = draft(&app, &user, "app", "caddy").await?;
    let mut body = report(&user, json!([])).await?;
    assert_eq!(send(&app, &url, &body).await["proceed"], true);

    let (second, url) = draft(&app, &user, "database", "caddy").await?;
    assert_ne!(first.id, second.id);
    body["asks"] = json!(true);
    body["installed"] = json!(false);
    let reply = send(&app, &url, &body).await;
    let sentence = "This machine is in Sokmo already, as web-1. Run the command on another server.";
    assert_eq!(reply["message"], sentence);
    assert_eq!(
        (&reply["connected"], &reply["retryable"]),
        (&json!(false), &json!(true))
    );
    // Nothing of that machine is kept, and the same command works on the right one.
    let saved = Server::find_or_fail(second.id).await?;
    assert!(saved.host_key.is_none() && saved.ip_address.is_unspecified());
    app.get(format!("/servers/{}", second.public_id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("server.connection.failures.0", sentence);
    let other = report(&user, json!([])).await?;
    assert_eq!(send(&app, &url, &other).await["proceed"], true);
    queue.assert_pushed_times::<ProvisionServer>(2);

    // Another team is not told anything.
    let (stranger, _) = support::owner().await?;
    let (_, url) = draft(&app, &stranger, "app", "caddy").await?;
    assert_eq!(send(&app, &url, &body).await["add_key"], true);
    Ok(())
}

#[laravel::test(app=panel)]
async fn another_server_takes_the_key_off_and_leaves_the_machine(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    for works in [true, false] {
        let runner = support::FakeRemote::new().install(&app);
        if !works {
            runner.on_key("server.root_key.remove", FakeResponse::exit(1));
        }
        let (user, _) = support::owner().await?;
        let (viewer, _) = support::member(app::models::TeamRole::Viewer).await?;
        let (server, url) = draft(&app, &user, "database", "caddy").await?;
        send(&app, &url, &report(&user, json!([mysql()])).await?).await;
        let path = format!("/servers/{}/found", server.public_id);
        app.delete(&path).signed_in_as(&viewer).await.assert_not_found();
        let gone = app.delete(&path).signed_in_as(&user).await;
        assert!(gone.header("location").unwrap().contains("/servers/create?project="));
        app.assert_model_missing(&server).await;
        assert_eq!(runner.keys(), ["server.root_key.remove"]);
        let key = server.ssh_public_key.as_deref().unwrap();
        let sent = runner.history().pop().unwrap().stdin.unwrap();
        let body = key.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
        assert_eq!(sent, format!("{body}\n").as_bytes());
    }
    queue.assert_nothing_pushed();
    Ok(())
}

#[laravel::test]
async fn a_server_that_was_typed_in_is_looked_at_by_the_first_step(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "provision.connect",
        FakeResponse::exit(3).stderr(
            "[err] Programs run here already: nginx web running 443,80; mysql database running 3306. \
             Nothing was changed on this server.",
        ),
    );
    let (user, _) = support::owner().await?;
    let mut server = Server::factory().provisioning(0).create().await?;
    update!(server {
        console_access: true,
        role: ServerRole::Database,
        ssh_public_key: Some("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFakeKeyForTests sokmo@test"),
    })
    .await?;
    app.job(ProvisionServer::new(server.clone())).await.assert_succeeded();

    assert_eq!(runner.keys(), ["provision.connect"]);
    let mut server = Server::find_or_fail(server.id).await?;
    assert_eq!(server.status, ServerStatus::Waiting);
    assert!(server.needs_an_answer() && server.provision_error.is_none());

    app::actions::found_programs::agree(&user, &mut server, &["nginx".into(), "mysql".into()], true).await?;
    update!(server {
        status: ServerStatus::Provisioning
    })
    .await?;
    app.job(ProvisionServer::new(server.clone())).await.assert_succeeded();
    let first = runner.history().pop().unwrap();
    assert!(
        first.script.contains("SOKMO_AGREED_PROGRAMS='nginx mysql'"),
        "{}",
        first.script.lines().next().unwrap()
    );
    Ok(())
}

#[laravel::test(app=panel)]
async fn a_server_that_could_not_be_looked_at_is_not_an_empty_one(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, _) = support::owner().await?;
    let (server, url) = draft(&app, &user, "app", "caddy").await?;
    let mut body = report(&user, json!([])).await?;
    body["looked"] = json!(false);
    body["installed"] = json!(false);
    let reply = send(&app, &url, &body).await;
    assert_eq!(reply["proceed"], false);
    queue.assert_nothing_pushed();
    app.get(format!("/servers/{}", server.public_id))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals(
            "server.connection.failures.0",
            "Sokmo could not see which programs run on this server. The command says how to find out why.",
        );
    Ok(())
}

/// The first step itself, up to where it would go on, with these programs on the server.
fn first_step(sockets: &str, processes: &str, agreed: &str, role: &str, own: &str) -> (Option<i32>, String) {
    first_step_on(
        std::path::Path::new("."),
        [
            &format!("printf '{sockets}'"),
            &format!("printf '{processes}'"),
            "return 1",
        ],
        agreed,
        role,
        own,
    )
}

/// `answers` are what ss, ps and dpkg-query do.
pub(super) fn first_step_on(
    dir: &std::path::Path,
    answers: [&str; 3],
    agreed: &str,
    role: &str,
    own: &str,
) -> (Option<i32>, String) {
    let [ss, ps, packages] = answers;
    let script = include_str!("../../ops/provision/01-connect.sh");
    let find = script.split("# Who serves the network").nth(1).unwrap();
    // Not the programs of the machine that runs this test.
    let find = find
        .split("# END CONNECT CHECKS")
        .next()
        .unwrap()
        .replace("/etc/", "./none/");
    let guard = script
        .split("# The panel's own server is checked by its installer.")
        .nth(1)
        .unwrap();
    let guard = guard.split("hosts=()").next().unwrap();
    let program = format!(
        r#"set -Eeuo pipefail
ss() {{ {ss}; }}
ps() {{ {ps}; }}
dpkg-query() {{ {packages}; }}
fail() {{ echo "$2"; exit "$1"; }}
SOKMO_AGREED_PROGRAMS='{agreed}' SOKMO_SERVER_ROLE='{role}' SOKMO_WITHOUT_AGENT='{own}'
#{find}
{guard}
echo on"#
    );
    bash(dir, &program)
}

const MYSQL: &str = r#"LISTEN 0 1 *:3306 *:* users:(("mysqld",pid=2,fd=1))\n"#;

#[test]
fn the_first_step_stops_only_at_what_nobody_agreed_to() {
    let sockets = format!(r#"LISTEN 0 1 0.0.0.0:80 0.0.0.0:* users:(("nginx",pid=1,fd=1))\n{MYSQL}"#);
    let run = |agreed: &str, role: &str, own: &str| first_step(&sockets, r"nginx\nmysqld\n", agreed, role, own);
    let both = "Programs run here already: nginx web running 80; mysql database running 3306. Nothing was changed on this server.";
    assert_eq!(run("", "app", ""), (Some(3), both.to_owned()));
    // One that is new brings the agreed one along, so the next answer counts for both.
    assert_eq!(run("nginx", "database", ""), (Some(3), both.to_owned()));
    assert_eq!(run("nginx mysql", "database", ""), (Some(0), "on".to_owned()));
    // One that is gone since the answer is nothing new.
    assert_eq!(run("nginx mysql node", "database", ""), (Some(0), "on".to_owned()));
    assert_eq!(run("", "app", "1"), (Some(0), "on".to_owned()));
}

/// Step 5 refuses these, so step 1 does it first, also when somebody agreed before.
#[test]
fn the_first_step_says_what_step_five_would_refuse() {
    let empty = tempfile::tempdir().unwrap();
    let on = |address: &str, program: &str| {
        format!(r#"printf 'LISTEN 0 1 {address}:5432 *:* users:(("{program}",pid=1,fd=1))\n'"#)
    };
    let run = |answers: [&str; 3], role: &str| {
        first_step_on(empty.path(), answers, "haproxy docker-proxy postgresql", role, "")
    };
    let met = |what: &str| {
        let said = format!("Programs run here already: {what}. Nothing was changed on this server.");
        (Some(3), said)
    };
    let goes_on = (Some(0), "on".to_owned());
    let none = "return 1";
    let (proxy, tunnel) = (on("0.0.0.0", "haproxy"), on("127.0.0.1", "docker-proxy"));
    let six = on("[::1]", "docker-proxy");
    let package = "echo 'installed postgresql-16'";
    for role in ["app_database", "database"] {
        assert_eq!(run([&proxy, ":", none], role), met("haproxy other running 5432"));
        for local in [&tunnel, &six] {
            assert_eq!(run([local, ":", none], role), met("docker-proxy other running - 5432"));
        }
        for state in ["installed", "unpacked"] {
            let package = format!("echo '{state} postgresql-16'");
            assert_eq!(run([":", ":", &package], role), met("postgresql database stopped -"));
        }
        // Only the programs that connect to one, and what is left of one that was removed.
        let left = "printf 'installed postgresql-client-16\ninstalled postgresql-common\nconfig-files postgresql-16\n'";
        assert_eq!(run([":", ":", left], role), goes_on);
    }
    // An app server gets no PostgreSQL.
    for answers in [[&proxy, ":", none], [&tunnel, ":", none], [":", ":", package]] {
        assert_eq!(run(answers, "app"), goes_on);
    }

    // Sokmo's own, by each of its two signs.
    let own = [
        &on("127.0.0.1", "postgres"),
        r"printf 'postgres\n'",
        "echo 'installed postgresql-18'",
    ];
    assert_eq!(run(own, "database"), met("postgresql database running -"));
    for (file, text) in [
        ("none/apt/sources.list.d/pgdg.sources", "# Managed by Sokmo.\n"),
        ("none/postgresql/18/main/pg_ident.conf", "sokmo postgres postgres\n"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
        assert_eq!(first_step_on(dir.path(), own, "", "database", ""), goes_on);
        // Another program on its port is still in the way.
        let (code, said) = first_step_on(dir.path(), [&tunnel, ":", own[2]], "docker-proxy", "database", "");
        assert_eq!((code, said), met("docker-proxy other running - 5432"));
    }
}

#[test]
fn the_first_step_stops_when_a_question_failed() {
    let dir = tempfile::tempdir().unwrap();
    // ss can end with 0 and say only why it could not ask.
    for (answers, what) in [
        (["return 1", ":", "return 1"], "ss -ltnp"),
        (["echo 'Cannot open netlink socket' >&2", ":", "return 1"], "ss -ltnp"),
        ([":", "return 1", "return 1"], "ps -e"),
        ([":", ":", "return 2"], "dpkg --audit"),
    ] {
        let (code, said) = first_step_on(dir.path(), answers, "", "app", "");
        assert_eq!(code, Some(2), "{said}");
        assert!(said.starts_with("Sokmo could not "), "{said}");
        assert!(
            said.ends_with(&format!(
                "See why with: {what}, then try again. Nothing was changed on this server."
            )),
            "{said}"
        );
    }
}

/// The answer for the first program still counts when a second one starts before the setup begins.
#[laravel::test]
async fn one_answer_counts_for_the_old_and_the_new_program(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let mut server = Server::factory().provisioning(0).create().await?;
    update!(server {
        console_access: true,
        ssh_public_key: Some("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFakeKeyForTests sokmo@test"),
    })
    .await?;
    let node = format!(r#"{MYSQL}LISTEN 0 1 *:3000 *:* users:(("node",pid=3,fd=1))\n"#);
    for (sockets, seen, new) in [
        (MYSQL, vec!["mysql"], vec![false]),
        (&node, vec!["mysql", "node"], vec![false, true]),
    ] {
        let agreed = server.agreed_programs().join(" ");
        let (code, said) = first_step(sockets, r"mysqld\n", &agreed, "app_database", "");
        assert_eq!(code, Some(3));
        support::FakeRemote::new().install(&app).on_key(
            "provision.connect",
            FakeResponse::exit(3).stderr(format!("[err] {said}")),
        );
        app.job(ProvisionServer::new(server.clone())).await.assert_succeeded();
        server = Server::find_or_fail(server.id).await?;
        assert_eq!(server.status, ServerStatus::Waiting);
        let rows = server.found_rows();
        assert_eq!(rows.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(), seen);
        assert_eq!(rows.iter().map(|row| row.new).collect::<Vec<_>>(), new);
        let seen: Vec<_> = seen.into_iter().map(str::to_owned).collect();
        app::actions::found_programs::agree(&user, &mut server, &seen, false).await?;
        update!(server {
            status: ServerStatus::Provisioning
        })
        .await?;
    }
    let agreed = server.agreed_programs().join(" ");
    assert_eq!(agreed, "mysql node");
    assert_eq!(
        first_step(&node, r"mysqld\n", &agreed, "app_database", ""),
        (Some(0), "on".to_owned())
    );
    Ok(())
}

pub(super) fn bash(dir: &std::path::Path, program: &str) -> (Option<i32>, String) {
    let output = std::process::Command::new("bash")
        .current_dir(dir)
        .args(["-c", program])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (output.status.code(), text)
}

/// The upgrade leaves an old database at its version, and a hold that a person made stays.
#[test]
fn the_upgrade_leaves_an_old_database_alone() {
    let script = include_str!("../../ops/provision/02-packages.sh");
    let (_, part) = script.split_once("held_list=/var/lib/").unwrap();
    let (part, _) = part.split_once("info \"Installing ").unwrap();
    for (nightly, kept) in [("0", true), ("1", false)] {
        let dir = tempfile::tempdir().unwrap();
        let program = format!(
            r#"set -Eeuo pipefail
# The bash of macOS has no mapfile.
type mapfile >/dev/null 2>&1 || mapfile() {{ eval "$2=()"; while IFS= read -r line; do eval "$2+=(\"\$line\")"; done; }}
info() {{ :; }}; warn() {{ echo "warn $1"; }}; fail() {{ echo "$2"; exit "$1"; }}
dpkg-query() {{
  case $* in
    *Status-Status*) printf 'install installed mysql-server-8.0\nhold installed postgresql-14\ninstall installed mysql-common\ndeinstall config-files mariadb-server\n' ;;
    *) printf 'hold mysql-common\nhold mysql-server-8.0\nhold postgresql-14\n' ;;
  esac
}}
apt-config() {{ echo 'APT::Periodic::Unattended-Upgrade "{nightly}";'; }}
apt-mark() {{ echo "mark $*" >>said; }}
apt_get() {{ echo "apt $*" >>said; }}
held_list=./{}
cat said"#,
            part.replace("/etc/apt/apt.conf.d/", "./")
                .replace("install -d -m 755", "true")
        );
        assert_eq!(
            bash(dir.path(), &program),
            (
                Some(0),
                "mark hold mysql-server-8.0 mysql-common\napt -y upgrade\nmark unhold mysql-common mysql-server-8.0"
                    .into()
            )
        );
        assert!(!dir.path().join("sokmo-held-packages").exists());
        let list = std::fs::read_to_string(dir.path().join("51-sokmo-keep-database")).unwrap_or_default();
        assert_eq!(
            list.contains("Unattended-Upgrade::Package-Blacklist:: \"^mysql\";"),
            kept,
            "{list}"
        );
        assert!(!list.contains("postgresql"));
    }
}

#[test]
fn step_five_does_not_take_over_a_postgresql_of_somebody_else() {
    let script = include_str!("../../ops/provision/05-postgresql.sh");
    let part = script.split("# BEGIN FOREIGN CHECK").nth(1).unwrap();
    let part = part.split("# END FOREIGN CHECK").next().unwrap().replace("/etc/", "./");
    let (_, call) = script.split_once("# END FOREIGN CHECK\n").unwrap();
    let call = call.split("\n\n").next().unwrap();
    let program = format!(
        r#"set -Eeuo pipefail
trap 'echo "stopped by: $BASH_COMMAND"' ERR
fail() {{ echo "$2"; exit "$1"; }}
dpkg-query() {{ [[ ! -f unreadable ]] || return 2; cat packages 2>/dev/null; }}
ss() {{ [[ ! -f no-answer ]] || {{ cat no-answer >&2; return 0; }}; }}
{part}
{call}
echo on"#
    );
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(bash(dir.path(), &program), (Some(0), "on".into()));
    let packages = dir.path().join("packages");
    std::fs::write(&packages, "installed postgresql-client-16\n").unwrap();
    assert_eq!(bash(dir.path(), &program), (Some(0), "on".into()));
    std::fs::write(&packages, "installed postgresql-16\n").unwrap();
    let (code, said) = bash(dir.path(), &program);
    assert_eq!(code, Some(2));
    assert!(said.contains("Sokmo did not install it"), "{said}");
    std::fs::write(&packages, "").unwrap();

    let cluster = dir.path().join("postgresql/16/main");
    std::fs::create_dir_all(&cluster).unwrap();
    std::fs::write(cluster.join("postgresql.conf"), "").unwrap();
    std::fs::write(cluster.join("pg_ident.conf"), "# MAPNAME\n").unwrap();
    let (code, said) = bash(dir.path(), &program);
    assert_eq!(code, Some(2));
    assert!(said.contains("Sokmo did not install it"), "{said}");

    std::fs::write(cluster.join("pg_ident.conf"), "sokmo postgres postgres\n").unwrap();
    assert_eq!(bash(dir.path(), &program), (Some(0), "on".into()));

    // A question that failed is not an empty server.
    let dir = tempfile::tempdir().unwrap();
    for (file, what) in [("no-answer", "sudo ss -ltnp"), ("unreadable", "sudo dpkg --audit")] {
        std::fs::write(dir.path().join(file), "Cannot open netlink socket\n").unwrap();
        let (code, said) = bash(dir.path(), &program);
        assert_eq!(code, Some(2));
        assert!(said.starts_with("Sokmo could not ") && said.contains(what), "{said}");
    }
}

/// Exit code 2 says that nothing changed, so the port of a cluster that is there comes before the first change.
#[test]
fn step_five_looks_at_the_port_before_it_changes_anything() {
    let script = include_str!("../../ops/provision/05-postgresql.sh");
    let (before, part) = script.split_once("# BEGIN PORT\n").unwrap();
    let (part, after) = part.split_once("# END PORT\n").unwrap();
    for change in ["install -d", "apt_get -y", "/etc/apt/apt.conf.d/", "systemctl "] {
        assert!(
            !before.contains(&format!("\n{change}")) && after.contains(change),
            "{change}"
        );
    }
    let last = after.split("# A new cluster gets the next port").nth(1).unwrap();
    let last = last.split_once('\n').unwrap().1.split("\n\n").next().unwrap();
    let run = |first: &str, then: &str| {
        let program = format!(
            r#"set -Eeuo pipefail
fail() {{ echo "$2"; exit "$1"; }}
pg_version=18
pg_lsclusters() {{ printf '{first}'; }}
{part}
echo changed
pg_lsclusters() {{ printf '{then}'; }}
{last}
echo on"#
        );
        bash(std::path::Path::new("."), &program)
    };
    let old = "16 main 5432 online postgres\\n";
    let good = "18 main 5432 online postgres\\n";
    let moved = "18 main 5433 down postgres\\n";
    assert_eq!(run("", good), (Some(0), "changed\non".into()));
    assert_eq!(run(good, good), (Some(0), "changed\non".into()));
    let (code, said) = run(moved, moved);
    assert_eq!(code, Some(2));
    assert!(said.starts_with("PostgreSQL 18/main is set to port 5433,"), "{said}");
    assert!(!said.contains("changed"), "{said}");
    // The new one got another port, after the packages. Only the port that was seen is said.
    let (code, said) = run(old, &format!("{old}{moved}"));
    assert_eq!(code, Some(3));
    assert!(said.contains("PostgreSQL 18/main has port 5433,"), "{said}");
    assert!(!said.contains("holds"), "{said}");
}

/// Somebody can run the step by hand while the installer runs it.
#[test]
fn two_runs_of_step_five_do_not_write_into_one_file() {
    let script = include_str!("../../ops/provision/05-postgresql.sh");
    let (_, part) = script
        .split_once("# On the disk as a whole before the first package")
        .unwrap();
    let (part, _) = part.split_once("\n    apt_update\n").unwrap();
    let part = part.split_once('\n').unwrap().1.replace("/etc/apt/", "./");
    let program = format!(
        r#"set -Eeuo pipefail
VERSION_CODENAME=noble key_file=key
dpkg() {{ echo amd64; }}
# macOS has no -T.
mv() {{ command mv -f "${{@: -2}}"; }}
write() {{
{part}
}}
# The second run opens its file and is killed there.
sync() {{ [[ -n ${{again:-}} ]] || {{ again=1; (cat() {{ exit 1; }}; write) || true; }}; }}
mkdir sources.list.d
write
cat sources.list.d/pgdg.sources"#
    );
    let dir = tempfile::tempdir().unwrap();
    let (code, text) = bash(dir.path(), &program);
    assert_eq!(code, Some(0));
    assert!(text.starts_with("# Managed by Sokmo.\nTypes: deb\n"), "{text:?}");
    assert!(text.ends_with("Signed-By: key"), "{text:?}");
}

/// The language of a server can be `C`, which gives SQL_ASCII, or one that is not installed, which gives no cluster.
#[test]
fn step_five_makes_a_cluster_in_utf8_and_leaves_one_that_is_there() {
    let script = include_str!("../../ops/provision/05-postgresql.sh");
    assert!(
        script.find("create_main_cluster = false").unwrap()
            < script.find("install \"postgresql-$pg_version\"").unwrap()
    );
    let part = |name: &str| {
        let part = script.split(&format!("# BEGIN {name}\n")).nth(1).unwrap();
        part.split(&format!("# END {name}\n")).next().unwrap().to_owned()
    };
    let run = |clusters: &str, encoding: &str| {
        let program = format!(
            r#"set -Eeuo pipefail
export LANG=C LC_ALL=xx_XX.UTF-8
info() {{ :; }}
warn() {{ echo "warn: $1"; }}
fail() {{ echo "fail: $2"; exit "$1"; }}
pg_lsclusters() {{ printf '{clusters}'; }}
pg_createcluster() {{ echo "made with $LC_ALL: $*"; }}
runuser() {{ echo {encoding}; }}
pg_version=18
{}
{}"#,
            part("CLUSTER"),
            part("ENCODING")
        );
        bash(std::path::Path::new("."), &program)
    };
    let made = "made with C.UTF-8: --locale C.UTF-8 --encoding UTF8 18 main";
    assert_eq!(run("", "UTF8"), (Some(0), made.into()));
    let (code, said) = run("", "SQL_ASCII");
    assert_eq!(code, Some(3));
    assert!(
        said.contains("fail: The new PostgreSQL 18/main is in 'SQL_ASCII'"),
        "{said}"
    );
    let there = "18 main 5432 online postgres\\n";
    assert_eq!(run(there, "UTF8"), (Some(0), String::new()));
    // An update of the panel runs this step again, and must not end here.
    let (code, said) = run(there, "SQL_ASCII");
    assert_eq!(code, Some(0));
    assert!(
        said.starts_with("warn: PostgreSQL 18/main was made in SQL_ASCII"),
        "{said}"
    );
    assert!(said.contains("From sokmo-agent 0.17.0 on"), "{said}");
}

/// The power can go between unpacking PostgreSQL and configuring it. The package makes its cluster when it is
/// configured, so the file that says no has to be there before anything repairs the packages.
#[test]
fn no_repair_of_packages_makes_a_cluster_in_the_language_of_the_server() {
    let five = include_str!("../../ops/provision/05-postgresql.sh");
    let file = five.find("create_main_cluster = false").unwrap();
    assert!(file < five.find("\n    recover_dpkg\n").unwrap());

    let two = include_str!("../../ops/provision/02-packages.sh");
    let (before, after) = two.split_once("\nrecover_dpkg\n").unwrap();
    assert!(!after.contains("create_main_cluster"));
    let part = before.split("# BEGIN PENDING POSTGRESQL\n").nth(1).unwrap();
    let part = part
        .split("# END PENDING POSTGRESQL")
        .next()
        .unwrap()
        .replace("/etc/", "./");
    let program = format!("set -Eeuo pipefail\n{part}\necho on");
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("postgresql-common/createcluster.d/50-sokmo.conf");
    // Nothing for a server without a PostgreSQL of Sokmo.
    assert_eq!(bash(dir.path(), &program), (Some(0), "on".into()));
    assert!(!file.exists());
    // The source is there before the package.
    let sources = dir.path().join("apt/sources.list.d");
    std::fs::create_dir_all(&sources).unwrap();
    std::fs::write(sources.join("pgdg.sources"), "# Managed by Sokmo.\nTypes: deb\n").unwrap();
    assert_eq!(bash(dir.path(), &program), (Some(0), "on".into()));
    let text = std::fs::read_to_string(&file).unwrap();
    assert_eq!(text, "# Managed by Sokmo.\ncreate_main_cluster = false\n");
    assert!(five.contains(r"'# Managed by Sokmo.\ncreate_main_cluster = false\n'"));
}

#[laravel::test(app=panel)]
async fn the_sign_in_still_counts_when_the_first_step_meets_a_program(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, _) = support::owner().await?;
    let (server, url) = draft(&app, &user, "database", "caddy").await?;
    let mut body = report(&user, json!([])).await?;
    let key = body["root_keys"][0].as_str().unwrap().to_owned();
    body["signed_in_keys"] = json!([]);
    send(&app, &url, &body).await;
    let path = format!("/servers/{}", server.public_id);

    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("server.signed_in_keys", FakeResponse::ok().stdout(&key));
    app.post(format!("{path}/sign-in"))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_redirect_to(&path);
    queue.assert_pushed_times::<ProvisionServer>(1);
    runner.on_key(
        "provision.connect",
        FakeResponse::exit(3)
            .stderr("[err] Programs run here already: nginx web running 80. Nothing was changed on this server."),
    );
    let started = Server::find_or_fail(server.id).await?;
    app.job(ProvisionServer::new(started)).await.assert_succeeded();
    assert!(Server::find_or_fail(server.id).await?.needs_an_answer());

    // Nginx is stopped now.
    app.post(format!("{path}/found"))
        .acting_as(&user)
        .json(json!({"seen": ["nginx"], "again": true}))
        .await
        .assert_redirect_to(&path);
    queue.assert_pushed_times::<ProvisionServer>(2);
    Ok(())
}
