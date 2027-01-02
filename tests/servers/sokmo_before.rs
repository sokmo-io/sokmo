//! A server that was in Sokmo before: its old key is replaced only after somebody agreed.

use std::path::Path;

use crate::support;
use crate::support::SignsIn as _;

use super::found_programs::{bash, draft, mysql, panel, report, send};
use app::jobs::ProvisionServer;
use app::models::{AgentPhase, AuditLog, Server, ServerRole, ServerStatus, Team, TeamRole};
use app::services::ssh_keys;
use laravel::model::update;
use laravel::queue;
use laravel::testing::prelude::*;
use serde_json::Value;
use sokmo_engine::FakeResponse;

const ID: &str = "0198f3a4-1111-7222-8333-444455556666";

/// A public key line for the agent of that server, and its fingerprint.
fn old_key(id: &str) -> (String, String) {
    let key = ssh_keys::generate(&format!("sokmo@{id}")).unwrap().public_key;
    let fingerprint = ssh_keys::fingerprint(&key).unwrap();
    (key, fingerprint)
}

fn before(key: &str, id: &str, role: &str) -> Value {
    json!({"key":key,"id":id,"role":role,"web_server":"caddy","sites":2})
}

/// A server that is set up, and the fingerprint of its agent's key.
async fn managed(team: &Team, name: &str) -> laravel::Result<(Server, String)> {
    let mut server = Server::factory().recycle(team).create().await?;
    let keys = ssh_keys::generate(&format!("sokmo@{}", server.public_id))?;
    update!(server {
        name,
        agent_private_key: &keys.private_key
    })
    .await?;
    let key = ssh_keys::fingerprint(&keys.public_key).unwrap();
    Ok((server, key))
}

#[laravel::test(app=panel)]
async fn setup_waits_until_somebody_agrees_to_replace_the_old_key(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, _) = support::owner().await?;
    let (viewer, _) = support::member(TeamRole::Viewer).await?;
    let (server, url) = draft(&app, &user, "app", "caddy").await?;
    let (_, key) = old_key(ID);
    let mut body = report(&user, json!([mysql()])).await?;
    body["before"] = before(&key, ID, "app");
    let reply = send(&app, &url, &body).await;
    assert_eq!((&reply["proceed"], &reply["answer"]), (&json!(false), &json!(true)));
    let page = format!("/servers/{}", server.public_id);
    app.get(&page)
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("server.found.asks", true)
        .equals("server.found.before.key", &key)
        .equals("server.found.before.sites", 2)
        .equals("server.found.before.removed", Value::Null)
        .equals("server.found.before.refusal", Value::Null);

    let answer = format!("{page}/reconnect");
    let wrong = json!({"key": old_key(ID).1});
    app.post(&answer)
        .acting_as(&user)
        .json(wrong)
        .await
        .assert_invalid(&["server"]);
    app.post(&answer)
        .signed_in_as(&viewer)
        .json(json!({"key":key}))
        .await
        .assert_not_found();
    assert!(Server::find_or_fail(server.id).await?.agreed_key().is_none());

    // What runs there is the next question, and neither answer counts for the other.
    app.post(format!("{page}/found"))
        .acting_as(&user)
        .json(json!({"seen":["mysql"]}))
        .await
        .assert_redirect_to(&page);
    queue.assert_nothing_pushed();
    app.post(&answer)
        .acting_as(&user)
        .json(json!({"key":key}))
        .await
        .assert_redirect_to(&page);
    queue.assert_pushed_times::<ProvisionServer>(1);
    let saved = Server::find_or_fail(server.id).await?;
    assert_eq!(saved.agreed_key(), Some(key.as_str()));
    assert_eq!(saved.status, ServerStatus::Provisioning);
    app.assert_database_has("audit_logs", json!({"action":"server.reconnect","target":"web-1"}))
        .await;

    // The steps get the answer, and only its fingerprint.
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.17.0 protocol 1 configured"),
    );
    let mut saved = saved;
    update!(saved { console_access: true }).await?;
    app.job(ProvisionServer::new(saved)).await.assert_succeeded();
    let history = runner.history();
    assert!(history[0].script.contains(&format!("SOKMO_AGREED_KEYS='{key}'")));
    let last = history.iter().find(|command| command.key == "provision.agent").unwrap();
    assert!(last.script.contains(&format!("SOKMO_REPLACE_KEY='{key}'")));
    assert_eq!(Server::find_or_fail(server.id).await?.status, ServerStatus::Ready);
    // What its visitors get at the address of the server stays as it was.
    app.assert_database_count("visitor_answers", 0).await;
    Ok(())
}

#[laravel::test(app=panel)]
async fn another_role_after_the_answer_asks_again(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, _) = support::owner().await?;
    let (server, url) = draft(&app, &user, "app", "caddy").await?;
    let (_, key) = old_key(ID);
    let mut body = report(&user, json!([mysql()])).await?;
    body["before"] = before(&key, ID, "app");
    send(&app, &url, &body).await;
    let page = format!("/servers/{}", server.public_id);
    app.post(format!("{page}/reconnect"))
        .acting_as(&user)
        .json(json!({"key":key}))
        .await
        .assert_redirect_to(&page);
    let mut server = Server::find_or_fail(server.id).await?;
    assert!(server.unanswered_agent().is_none());
    update!(server {
        role: ServerRole::AppDatabase
    })
    .await?;
    app.post(format!("{page}/found"))
        .acting_as(&user)
        .json(json!({"seen":["mysql"]}))
        .await
        .assert_redirect_to(&page);
    queue.assert_nothing_pushed();
    app.get(&page)
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("server.found.before.key", &key)
        .equals(
            "server.found.before.refusal",
            "This server was in Sokmo before, as an app server with Caddy. Add it to Sokmo again with the same choices.",
        );
    let mut server = Server::find_or_fail(server.id).await?;
    update!(server { role: ServerRole::App }).await?;
    assert!(server.unanswered_agent().is_none());
    Ok(())
}

#[laravel::test(app=panel)]
async fn a_removed_server_is_known_by_its_key_when_it_comes_back(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    let (old, key) = managed(&team, "web-old").await?;
    app.delete(format!("/servers/{}", old.public_id))
        .signed_in_as(&user)
        .json(json!({"confirmation":"web-old"}))
        .await
        .assert_redirect_to("/servers");
    let line = AuditLog::first_where(AuditLog::action.eq("server.delete"))
        .await?
        .unwrap();
    assert_eq!(line.meta, Some(json!({"server_id":old.id,"agent_key":key})));

    let (stranger, _) = support::owner().await?;
    for (who, name) in [(&user, json!("web-old")), (&stranger, Value::Null)] {
        let (server, url) = draft(&app, who, "app_database", "caddy").await?;
        let mut body = report(who, json!([])).await?;
        body["before"] = before(&key, &old.public_id.to_string(), "app_database");
        send(&app, &url, &body).await;
        let page = app.get(format!("/servers/{}", server.public_id)).acting_as(who).await;
        let page = page.assert_inertia();
        if name.is_null() {
            page.equals("server.found.before.removed", Value::Null);
        } else {
            page.equals("server.found.before.removed.name", name);
        }
    }
    Ok(())
}

#[laravel::test(app=panel)]
async fn a_server_that_is_still_in_this_sokmo_is_refused(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = support::owner().await?;
    let (_, others) = support::owner().await?;
    for (team, sentence) in [
        (
            &team,
            "This machine is in Sokmo already, as web-old. Run the command on another server.",
        ),
        (
            &others,
            "This machine is in Sokmo already, in another team. Remove it there first, or use another server.",
        ),
    ] {
        let (old, key) = managed(team, "web-old").await?;
        let id = old.public_id.to_string();
        let (server, url) = draft(&app, &user, "app", "caddy").await?;
        let mut body = report(&user, json!([])).await?;
        body["before"] = before(&key, &id, "app");
        body["asks"] = json!(true);
        body["installed"] = json!(false);
        let reply = send(&app, &url, &body).await;
        assert!(reply.get("add_key").is_none());
        assert_eq!(reply["message"], sentence);

        // One whose address was typed in meets it in the first step.
        let mut typed = Server::find_or_fail(server.id).await?;
        let old = app::actions::sokmo_before::met_by_setup(&format!(
            "This server was in Sokmo before: {key} {id} app caddy 0. Nothing was changed on this server."
        ));
        let found = app::actions::sokmo_before::noted(&typed, old);
        update!(typed { found }).await?;
        app.post(format!("/servers/{}/reconnect", server.public_id))
            .acting_as(&user)
            .json(json!({"key":key}))
            .await
            .assert_invalid(&["server"]);
        assert!(Server::find_or_fail(server.id).await?.agreed_key().is_none());
        // The ID alone proves nothing.
        body["before"]["key"] = json!(old_key(&id).1);
        assert_eq!(send(&app, &url, &body).await["add_key"], true);
    }
    queue.assert_nothing_pushed();
    Ok(())
}

#[laravel::test(app=panel)]
async fn another_role_than_before_is_said_before_anything_changes(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let (_, url) = draft(&app, &user, "database", "caddy").await?;
    let mut body = report(&user, json!([])).await?;
    body["before"] = before(&old_key(ID).1, ID, "app");
    body["asks"] = json!(true);
    body["installed"] = json!(false);
    let reply = send(&app, &url, &body).await;
    assert!(reply.get("add_key").is_none());
    assert_eq!(
        reply["message"],
        "This server was in Sokmo before, as an app server with Caddy. Add it to Sokmo again with the same choices."
    );
    Ok(())
}

/// The last step also asks: a release before this one can have done the first seven.
#[laravel::test]
async fn a_setup_that_met_the_old_key_goes_on_after_the_answer(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let (_, key) = old_key(ID);
    for (step, at) in [("provision.connect", 0), ("provision.agent", 7)] {
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key(
            step,
            FakeResponse::exit(3).stderr(format!(
                "[err] This server was in Sokmo before: {key} {ID} - - -. Its key was not changed."
            )),
        );
        let mut server = Server::factory().provisioning(at).create().await?;
        update!(server {
            console_access: true,
            ssh_public_key: Some("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFakeKeyForTests sokmo@test"),
        })
        .await?;
        app.job(ProvisionServer::new(server.clone())).await.assert_succeeded();
        let mut server = Server::find_or_fail(server.id).await?;
        assert_eq!(server.status, ServerStatus::Waiting, "{step}");
        assert_eq!(server.unanswered_agent().map(|old| &old.key), Some(&key));

        app::actions::sokmo_before::agree(&user, &mut server, &key).await?;
        update!(server {
            status: ServerStatus::Provisioning
        })
        .await?;
        // The connection ends in the last step: the same new key and the same answer count for the next try.
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key("provision.agent", FakeResponse::exit(255));
        app.job(ProvisionServer::new(server.clone())).await.assert_succeeded();
        let mut server = Server::find_or_fail(server.id).await?;
        assert_eq!(
            (server.status, server.agent_phase),
            (ServerStatus::Failed, Some(AgentPhase::KeyStored))
        );
        let own = server.agent_key().unwrap();
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key(
            "agent.version",
            FakeResponse::ok().stdout("sokmo-agent 0.17.0 protocol 1 configured"),
        );
        update!(server {
            status: ServerStatus::Provisioning
        })
        .await?;
        app.job(ProvisionServer::new(server.clone())).await.assert_succeeded();
        assert!(
            runner.history()[0]
                .script
                .contains(&format!("SOKMO_REPLACE_KEY='{key}'"))
        );
        let ready = Server::find_or_fail(server.id).await?;
        assert_eq!((ready.status, ready.agent_key()), (ServerStatus::Ready, Some(own)));
    }
    Ok(())
}

/// The first step up to its look at programs, on a server with this key file.
fn first_step(dir: &Path, agreed: &str) -> (Option<i32>, String) {
    let script = include_str!("../../ops/provision/01-connect.sh");
    let (_, find) = script.split_once("find_old_agent() {").unwrap();
    let (find, _) = find.split_once("\n}\n").unwrap();
    let (_, guard) = script.split_once("    old_agent=$(find_old_agent)").unwrap();
    let (guard, _) = guard.split_once("    met='' new=''").unwrap();
    let find = find.replace("/etc/", "./etc/").replace("/var/", "./var/");
    let program = format!(
        r#"set -Eeuo pipefail
fail() {{ echo "$2"; exit "$1"; }}
find_old_agent() {{{find}
}}
SOKMO_AGREED_KEYS='{agreed}'
old_agent=$(find_old_agent){guard}
echo on"#
    );
    bash(dir, &program)
}

fn write(dir: &Path, file: &str, text: &str) {
    let file = dir.join(file);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}

const KEY_FILE: &str = "etc/ssh/sokmo/authorized_keys/sokmo";

#[test]
fn the_first_step_stops_at_a_key_that_nobody_agreed_to_replace() {
    let dir = tempfile::tempdir().unwrap();
    let on = (Some(0), "on".to_owned());
    assert_eq!(first_step(dir.path(), ""), on);
    let (line, key) = old_key(ID);
    write(dir.path(), KEY_FILE, &format!("restrict {line}\n"));
    let met = |facts: &str| {
        let said = format!("This server was in Sokmo before: {key} {facts}. Nothing was changed on this server.");
        assert!(app::actions::sokmo_before::met_by_setup(&said).is_some());
        (Some(3), said)
    };
    // As the agent reads it: an old server has neither file.
    assert_eq!(first_step(dir.path(), ""), met(&format!("{ID} app_database caddy -")));
    write(dir.path(), "var/lib/sokmo/role.json", "junk\n");
    assert_eq!(first_step(dir.path(), ""), met(&format!("{ID} unknown caddy -")));
    write(dir.path(), "var/lib/sokmo/role.json", "\"app\"\n");
    write(dir.path(), "var/lib/sokmo/sites/shop.json", "{}");
    write(dir.path(), "var/lib/sokmo/sites/shop.retired", "{}");
    assert_eq!(
        first_step(dir.path(), "SHA256:other"),
        met(&format!("{ID} app caddy 1"))
    );
    write(dir.path(), "var/lib/sokmo/web_server.json", "\"later\"\n");
    assert_eq!(first_step(dir.path(), ""), met(&format!("{ID} app unknown 1")));
    write(dir.path(), "var/lib/sokmo/web_server.json", "\"nginx\"\n");
    assert_eq!(first_step(dir.path(), ""), met(&format!("{ID} app nginx 1")));
    assert_eq!(first_step(dir.path(), &format!("SHA256:other {key}")), on);

    // What it cannot read is not a free server.
    for text in [
        "",
        "junk\n",
        &format!("{line}\n"),
        &format!("restrict {line}\nrestrict {line}\n"),
    ] {
        write(dir.path(), KEY_FILE, text);
        let (code, said) = first_step(dir.path(), &key);
        assert_eq!(code, Some(2), "{text}");
        assert!(
            said.starts_with("Sokmo could not read who manages this server now."),
            "{said}"
        );
    }
}

/// The parts of the last step that look at the old key and write the new one. `stop` ends it before the rename.
fn last_step(dir: &Path, key: &str, agreed: &str, stop: bool) -> (Option<i32>, String) {
    last_step_with(dir, key, agreed, stop, ":")
}

/// `sync` is what the disk answers.
fn last_step_with(dir: &Path, key: &str, agreed: &str, stop: bool, sync: &str) -> (Option<i32>, String) {
    let script = include_str!("../../ops/provision/08-agent.sh");
    let part = |name: &str| {
        let (_, part) = script.split_once(&format!("# BEGIN {name} KEY\n")).unwrap();
        part.split_once(&format!("# END {name} KEY\n")).unwrap().0.to_owned()
    };
    let rename = if stop { "exit 9" } else { r#"command mv -f "${@: -2}""# };
    let program = format!(
        r#"set -Eeuo pipefail
fail() {{ echo "$*"; exit 3; }}
stat() {{ echo 0:644; }}
install() {{ cp "${{@: -2}}"; }}
mv() {{ echo rename >>said; {rename}; }}
sync() {{ echo "sync $*" >>said; {sync}; }}
keys=./etc/ssh/sokmo/authorized_keys authorized=$keys/sokmo state=./var/lib/sokmo work=.
key='{key}' SOKMO_REPLACE_KEY='{agreed}'
{}
{}
echo on"#,
        part("OLD"),
        part("NEW")
    );
    bash(dir, &program)
}

#[test]
fn the_last_step_replaces_only_the_key_that_was_agreed_to() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(KEY_FILE);
    let on = (Some(0), "on".to_owned());
    let (old, fingerprint) = old_key(ID);
    let (new, _) = old_key("0198f3a4-9999-7222-8333-444455556666");
    let has = |line: &str| assert_eq!(std::fs::read_to_string(&file).unwrap(), format!("restrict {line}\n"));
    write(dir.path(), KEY_FILE, &format!("restrict {old}\n"));
    write(dir.path(), "var/lib/sokmo/retiring", "old\n");

    for agreed in ["", "SHA256:other"] {
        let (code, said) = last_step(dir.path(), &new, agreed, false);
        assert_eq!(code, Some(3));
        assert_eq!(
            said,
            format!("This server was in Sokmo before: {fingerprint} {ID} - - -. Its key was not changed.")
        );
        has(&old);
    }
    // It ends just before the rename: the old key still works, and the next try goes on.
    assert_eq!(last_step(dir.path(), &new, &fingerprint, true).0, Some(9));
    has(&old);
    assert_eq!(last_step(dir.path(), &new, &fingerprint, false), on);
    has(&new);
    // The old panel's note about its own first key would stop a setup that goes on after the last step.
    assert!(!dir.path().join("var/lib/sokmo/retiring").exists());
    // Again, also after the answer is gone. The old one does not come back.
    assert_eq!(last_step(dir.path(), &new, "", false), on);
    assert_eq!(last_step(dir.path(), &old, &fingerprint, false).0, Some(3));
    has(&new);

    std::fs::remove_file(&file).unwrap();
    assert_eq!(last_step(dir.path(), &new, "", false), on);
    has(&new);
    write(dir.path(), KEY_FILE, &format!("restrict {old}\nrestrict {old}\n"));
    assert_eq!(last_step(dir.path(), &new, &fingerprint, false).0, Some(3));
}

#[test]
fn the_command_reports_what_it_found_as_json() {
    let script = include_str!("../../ops/connect.sh");
    let (_, part) = script.split_once("    before=null\n").unwrap();
    let (part, _) = part.split_once("    host=$(hostname").unwrap();
    let key = old_key(ID).1;
    let run = |answer: &str| {
        let program = format!(
            r#"set -eu
passed=true
check() {{ echo "[fail] $2. $3"; passed=false; }}
find_old_agent() {{ {answer}; }}
before=null
{part}
echo "$before $passed""#
        );
        let (code, said) = bash(Path::new("."), &program);
        assert_eq!(code, Some(0), "{said}");
        said
    };
    assert_eq!(run(":"), "null true");
    let said = run(&format!("echo '{key} {ID} app nginx 2'"));
    let json = said.split_once("before.\n").unwrap().1.strip_suffix(" true").unwrap();
    let mut whole = before(&key, ID, "app");
    whole["web_server"] = json!("nginx");
    assert_eq!(serde_json::from_str::<Value>(json).unwrap(), whole);
    let said = run(&format!("echo '{key} - - - -'"));
    assert!(
        said.contains(r#""id":null,"role":null,"web_server":null,"sites":null}"#),
        "{said}"
    );
    assert!(run("echo 'It could not read it'; return 1").ends_with("It could not read it.\nnull false"));
}

/// The power can go at any moment, and the server must still have a whole key after that.
#[test]
fn the_new_key_is_on_the_disk_before_it_takes_the_place_of_the_old_one() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(KEY_FILE);
    let (old, fingerprint) = old_key(ID);
    let (new, _) = old_key("0198f3a4-9999-7222-8333-444455556666");
    let folder = "./etc/ssh/sokmo/authorized_keys";
    write(dir.path(), KEY_FILE, &format!("restrict {old}\n"));
    let (code, _) = last_step_with(dir.path(), &new, &fingerprint, false, "return 1");
    assert_eq!(code, Some(3));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), format!("restrict {old}\n"));

    let said = dir.path().join("said");
    std::fs::remove_file(&said).unwrap();
    // The folder cannot be saved. The next try does that again, although the new key is there.
    let only_file = r#"[[ $* == *.agent.new ]]"#;
    assert_eq!(
        last_step_with(dir.path(), &new, &fingerprint, false, only_file).0,
        Some(3)
    );
    assert_eq!(last_step(dir.path(), &new, &fingerprint, false).0, Some(0));
    assert_eq!(
        std::fs::read_to_string(&said).unwrap(),
        format!("sync {folder}/.agent.new\nrename\nsync {folder}\nsync {folder}\n")
    );
}

/// A server from before there were roles has no file, and its agent reads that as both.
#[test]
fn the_last_step_refuses_another_role_for_a_server_without_a_saved_one() {
    let script = include_str!("../../ops/provision/08-agent.sh");
    let (_, part) = script
        .split_once("# The package invokes configure in postinst")
        .unwrap();
    let (part, _) = part.split_once("# Without the file it is Caddy").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let run = |role: &str| {
        let program = format!(
            r#"set -Eeuo pipefail
fail() {{ echo "$*"; exit 3; }}
state=./var/lib/sokmo authorized=./{KEY_FILE} role={role}
#{part}
echo on"#
        );
        bash(dir.path(), &program)
    };
    let on = (Some(0), "on".to_owned());
    let refused = |kind: &str| {
        let again = "Add it to Sokmo again with the same choices.";
        (Some(3), format!("This server was in Sokmo before, as {kind}. {again}"))
    };
    assert_eq!(run("database"), on);
    write(dir.path(), KEY_FILE, "restrict old\n");
    assert_eq!(run("database"), refused("an app and database server"));
    assert_eq!(run("app_database"), on);
    write(dir.path(), "var/lib/sokmo/role.json", "\"database\"\n");
    assert_eq!(run("database"), on);
    assert_eq!(run("app_database"), refused("a database server"));
    write(dir.path(), "var/lib/sokmo/role.json", "\"app\"\n");
    assert_eq!(run("database"), refused("an app server"));
    for unreadable in ["", "\"later\"\n"] {
        write(dir.path(), "var/lib/sokmo/role.json", unreadable);
        let (code, said) = run("app_database");
        assert_eq!(code, Some(3));
        assert!(
            said.starts_with("Sokmo could not read what this server was set up as."),
            "{said}"
        );
    }
}

/// The ID stands beside the key, and somebody can have changed or removed it.
#[laravel::test(app=panel)]
async fn a_server_of_any_team_is_known_by_its_key_without_the_id(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (_, others) = support::owner().await?;
    let (unrelated, _) = managed(&others, "web-other").await?;
    for team in [&team, &others] {
        let (_, key) = managed(team, "web-old").await?;
        for id in [Value::Null, json!(ID), json!(unrelated.public_id)] {
            let (_, url) = draft(&app, &user, "app", "caddy").await?;
            let mut body = report(&user, json!([])).await?;
            body["before"] = before(&key, ID, "app");
            body["before"]["id"] = id;
            body["asks"] = json!(true);
            body["installed"] = json!(false);
            let reply = send(&app, &url, &body).await;
            assert!(reply.get("add_key").is_none(), "{reply}");
            let message = reply["message"].as_str().unwrap();
            assert!(message.starts_with("This machine is in Sokmo already, "), "{message}");
        }
    }
    Ok(())
}

/// A typed-in server whose setup runs, and what its first step says about the old key.
async fn meets_the_old_key(app: &Application) -> laravel::Result<(Server, String)> {
    let (_, key) = old_key(ID);
    let said = format!("This server was in Sokmo before: {key} {ID} - - -. Nothing was changed on this server.");
    let runner = support::FakeRemote::new().install(app);
    runner.on_key(
        "provision.connect",
        FakeResponse::exit(3).stderr(format!("[err] {said}")),
    );
    let mut server = Server::factory().provisioning(0).create().await?;
    update!(server {
        console_access: true,
        ssh_public_key: Some("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFakeKeyForTests sokmo@test"),
    })
    .await?;
    Ok((server, said))
}

#[laravel::test]
async fn the_question_is_saved_together_with_the_wait_for_its_answer(app: Application) -> laravel::Result<()> {
    let (server, _) = meets_the_old_key(&app).await?;
    // The panel stops between the two.
    for sql in [
        "CREATE FUNCTION stop_here() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'stopped'; END $$",
        "CREATE TRIGGER stop_here BEFORE UPDATE ON servers FOR EACH ROW WHEN (NEW.status = 'waiting') \
         EXECUTE FUNCTION stop_here()",
    ] {
        laravel::db::default_connection()?.query(sql).statement().await?;
    }
    app.job(ProvisionServer::new(server.clone())).await.assert_failed();
    let saved = Server::find_or_fail(server.id).await?;
    assert_eq!(saved.status, ServerStatus::Provisioning);
    assert!(saved.found.is_none());
    Ok(())
}

#[laravel::test]
async fn an_interrupted_setup_with_an_open_question_waits_for_its_answer(app: Application) -> laravel::Result<()> {
    let (mut server, said) = meets_the_old_key(&app).await?;
    let found = app::actions::sokmo_before::noted(&server, app::actions::sokmo_before::met_by_setup(&said));
    update!(server {
        found,
        maintenance_claimed: true,
        provision_started_at: laravel::now().minus(1.days())
    })
    .await?;
    app::actions::recovery::recover_lost_runs().await?;
    let saved = Server::find_or_fail(server.id).await?;
    assert_eq!(saved.status, ServerStatus::Waiting);
    assert!(saved.provision_error.is_none() && !saved.maintenance_claimed);
    Ok(())
}

#[laravel::test(app=panel)]
async fn nobody_starts_the_setup_while_another_admin_gives_the_server_up(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, _) = support::owner().await?;
    let (server, url) = draft(&app, &user, "app", "caddy").await?;
    let (_, key) = old_key(ID);
    let mut body = report(&user, json!([])).await?;
    body["before"] = before(&key, ID, "app");
    send(&app, &url, &body).await;
    let mut remote = support::FakeRemote::new();
    let paused = remote.pause("server.root_key.remove");
    remote.install(&app);
    let page = format!("/servers/{}", server.public_id);
    let give_up = async { app.delete(format!("{page}/found")).signed_in_as(&user).await };
    let connect = async {
        paused.started.notified().await;
        let answer = app
            .post(format!("{page}/reconnect"))
            .acting_as(&user)
            .json(json!({"key":key}))
            .await;
        paused.resume.notify_one();
        answer
    };
    let (gone, answer) = tokio::join!(give_up, connect);
    answer.assert_not_found();
    queue.assert_nothing_pushed();
    let next = gone.header("location").unwrap();
    assert!(next.contains("/servers/create?project=") && next.ends_with("&different=1"));
    app.assert_model_missing(&server).await;
    Ok(())
}

/// `was` is the role and the web server that the machine names.
async fn refuses_what_it_does_not_know(app: Application, role: &str, was: [&str; 2]) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let (_, url) = draft(&app, &user, role, "caddy").await?;
    let mut body = report(&user, json!([])).await?;
    body["before"] = before(&old_key(ID).1, ID, was[0]);
    body["before"]["web_server"] = json!(was[1]);
    body["asks"] = json!(true);
    body["installed"] = json!(false);
    let reply = send(&app, &url, &body).await;
    assert!(reply.get("add_key").is_none());
    assert_eq!(
        reply["message"],
        "A newer version of Sokmo set up this server. Update this Sokmo first, then try again."
    );
    Ok(())
}

#[laravel::test(app=panel)]
async fn a_kind_of_server_from_a_newer_sokmo_is_not_connected(app: Application) -> laravel::Result<()> {
    refuses_what_it_does_not_know(app, "app", ["unknown", "caddy"]).await
}

#[laravel::test(app=panel)]
async fn a_web_server_from_a_newer_sokmo_is_not_put_away(app: Application) -> laravel::Result<()> {
    refuses_what_it_does_not_know(app, "database", ["database", "unknown"]).await
}

#[laravel::test(app=panel)]
async fn no_team_can_connect_the_panel_machine_again(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (other, _) = support::owner().await?;
    let (mut server, key) = managed(&team, "web-1").await?;
    update!(server { runs_panel: true }).await?;
    for (user, id) in [(&owner, json!(server.public_id)), (&other, Value::Null)] {
        let (_, url) = draft(&app, user, "app", "caddy").await?;
        let mut body = report(user, json!([])).await?;
        body["before"] = before(&key, ID, "app");
        body["before"]["id"] = id;
        body["asks"] = json!(true);
        body["installed"] = json!(false);
        let reply = send(&app, &url, &body).await;
        assert!(reply.get("add_key").is_none());
        assert_eq!(reply["proceed"], false);
        assert_eq!(
            reply["message"],
            "This machine runs the Sokmo panel. Run the command on another server."
        );
    }
    queue.assert_nothing_pushed();
    Ok(())
}

/// The file with the agent's key can be gone, so the machine is known by its own key too.
#[laravel::test(app=panel)]
async fn no_team_can_connect_the_panel_machine_without_its_agent_key_either(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let (other, _) = support::owner().await?;
    let mut body = report(&other, json!([])).await?;
    body["asks"] = json!(true);
    body["installed"] = json!(false);
    let fingerprint = ssh_keys::fingerprint(body["host_key"].as_str().unwrap());
    let (mut server, _) = managed(&team, "web-1").await?;
    update!(server {
        runs_panel: true,
        host_key_fingerprint: fingerprint
    })
    .await?;
    for user in [&owner, &other] {
        let (_, url) = draft(&app, user, "app", "caddy").await?;
        let reply = send(&app, &url, &body).await;
        assert!(reply.get("add_key").is_none());
        assert_eq!(reply["proceed"], false);
        assert_eq!(
            reply["message"],
            "This machine runs the Sokmo panel. Run the command on another server."
        );
    }
    Ok(())
}
