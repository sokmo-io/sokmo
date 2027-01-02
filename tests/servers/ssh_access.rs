use crate::support;

use crate::support::SignsIn as _;
use app::models::{AuditLog, Membership, Server, Site, SiteSshKey, SshKey, TeamRole};
use app::services::remote::Remote;
use app::services::ssh_keys;
use laravel::model::{joined, update};
use laravel::testing::prelude::*;
use sokmo_engine::FakeRunner;

const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIHGyPZOZ7RwcsKpAgGTF20qbMR/+iyB0Ro2LjbvrAfBv dev@laptop";

/// The fake server reports a helper new enough for site keys.
fn current_helper(runner: &FakeRunner) {
    runner.on_key(
        "agent.version",
        sokmo_engine::FakeResponse::ok().stdout("sokmo-agent 0.7.1 protocol 1 configured"),
    );
}

/// A site in `team` whose server runs through the Sokmo agent.
async fn agent_site(team: &app::models::Team) -> laravel::Result<Site> {
    let site = Site::factory().recycle(team).create().await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    let keys = ssh_keys::generate("sokmo@test")?;
    update!(server {
        ssh_user: "sokmo",
        ssh_private_key: None::<String>,
        ssh_public_key: None::<String>,
        agent_private_key: &keys.private_key,
    })
    .await?;
    Ok(site)
}

/// Until its setup worked, the number of a site can belong to another one on the server.
#[laravel::test]
async fn keys_go_only_to_the_site_that_has_the_number(app: Application) -> laravel::Result<()> {
    use app::models::SetupStatus::{self, Failed, Ok as Done};
    let (_, team) = support::owner().await?;
    for (version, setup, sent) in [
        ("0.16.0", Failed, false),
        ("0.16.0", Done, true),
        ("0.17.0", Failed, true),
        ("0.17.0", Done, true),
    ] {
        let remote = support::FakeRemote::new();
        let runner = remote.runner();
        let agent = format!("sokmo-agent {version} protocol 1 configured");
        runner.on_key("agent.version", sokmo_engine::FakeResponse::ok().stdout(agent));
        let mut site = agent_site(&team).await?;
        let setup: SetupStatus = setup;
        update!(site {
            setup_status: setup,
            ssh_keys_version: 1i64,
        })
        .await?;
        let done = app::actions::site_keys::sync(&remote, &site).await;
        assert_eq!(done.is_ok(), sent, "{version} {setup:?}");
        let history = runner.history();
        let keys = history.iter().find(|command| command.key == "site.keys");
        assert_eq!(keys.is_some(), sent);
        // By what the server says, not by the older version that the panel saved.
        if let Some(keys) = keys {
            let owner = format!("--owner {} site keys", site.public_id);
            assert_eq!(keys.script.contains(&owner), version == "0.17.0");
        }
    }
    let _ = app;
    Ok(())
}

fn sent_version(runner: &FakeRunner) -> u64 {
    let command = runner
        .history()
        .into_iter()
        .rev()
        .find(|command| command.key == "site.keys")
        .expect("a site.keys command");
    let body: serde_json::Value = serde_json::from_slice(&command.stdin.unwrap()).unwrap();
    body["version"].as_u64().unwrap()
}

fn sent_keys(runner: &FakeRunner) -> Vec<String> {
    let command = runner
        .history()
        .into_iter()
        .rev()
        .find(|command| command.key == "site.keys")
        .expect("a site.keys command");
    let body: serde_json::Value = serde_json::from_slice(&command.stdin.unwrap()).unwrap();
    body["keys"]
        .as_array()
        .unwrap()
        .iter()
        .map(|key| key.as_str().unwrap().to_owned())
        .collect()
}

#[laravel::test]
async fn a_pasted_key_is_stored_as_one_line_with_its_fingerprint(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;

    app.post("/settings/ssh-keys")
        .signed_in_as(&user)
        .json(serde_json::json!({ "name": "MacBook", "public_key": format!("  {KEY}\n") }))
        .await
        .assert_redirect_to("/settings/ssh-keys");
    let key = SshKey::first_where(SshKey::user_id.eq(user.id)).await?.or_abort(404)?;
    assert_eq!(key.public_key, KEY);
    assert!(key.fingerprint.starts_with("SHA256:"));

    for bad in [format!("command=\"sh\" {KEY}"), "not a key".to_owned()] {
        app.post("/settings/ssh-keys")
            .signed_in_as(&user)
            .json(serde_json::json!({ "name": "Bad", "public_key": bad }))
            .await
            .assert_invalid(&["public_key"]);
    }
    // The same key twice is refused too.
    app.post("/settings/ssh-keys")
        .signed_in_as(&user)
        .json(serde_json::json!({ "name": "Again", "public_key": KEY }))
        .await
        .assert_invalid(&["public_key"]);

    Ok(())
}

#[laravel::test]
async fn granting_and_revoking_write_the_sites_keys_through_the_helper(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    current_helper(&runner);
    let (owner, team) = support::owner().await?;
    let site = agent_site(&team).await?;
    let key = laravel::model::create!(SshKey {
        user_id: owner.id,
        name: "MacBook",
        public_key: KEY,
        fingerprint: "SHA256:test",
    })
    .await?;

    app.post(format!("/sites/{}/ssh-keys", site.public_id))
        .signed_in_as(&owner)
        .json(serde_json::json!({ "ssh_key": key.public_id.to_string() }))
        .await
        .assert_redirect();
    assert!(
        SiteSshKey::query()
            .filter(SiteSshKey::site_id.eq(site.id) & SiteSshKey::ssh_key_id.eq(key.id))
            .exists()
            .await?
    );
    let command = runner.history().into_iter().find(|c| c.key == "site.keys").unwrap();
    assert_eq!(
        command.script,
        format!("sudo -n /usr/sbin/sokmo-agent site keys {}", site.id)
    );
    assert_eq!(sent_keys(&runner), vec![KEY.to_owned()]);

    app.delete(format!("/sites/{}/ssh-keys/{}", site.public_id, key.public_id))
        .acting_as(&owner)
        .await
        .assert_redirect();
    assert_eq!(sent_keys(&runner), Vec::<String>::new());
    app.assert_database_has(
        "audit_logs",
        serde_json::json!({ "action": "ssh_access.revoke", "result": "succeeded" }),
    )
    .await;

    Ok(())
}

#[laravel::test]
async fn remote_database_tunnel_uses_the_site_grant_and_app_server(app: Application) -> laravel::Result<()> {
    use app::models::{ServerRole, SetupStatus};
    use sokmo_engine::FakeResponse;
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.8.2 protocol 1 configured"),
    );
    let (owner, team) = support::owner().await?;
    let _queue = laravel::queue::fake();
    let key = laravel::model::create!(SshKey {
        user_id: owner.id,
        name: "MacBook",
        public_key: KEY,
        fingerprint: "SHA256:test",
    })
    .await?;
    let db = Server::factory()
        .recycle(&team)
        .create()
        .role(ServerRole::Database)
        .ip_address(std::net::IpAddr::from([203, 0, 113, 9]))
        .private_ip_address(Some(std::net::IpAddr::from([10, 2, 4, 5])))
        .await?;

    for (role, network, address, port, option) in [
        (ServerRole::App, "private", "10.2.4.5", 2200, " -p 2200"),
        (ServerRole::AppDatabase, "public", "203.0.113.9", 22, ""),
    ] {
        let mut site = agent_site(&team).await?;
        let mut web = Server::find_or_fail(site.server_id).await?;
        update!(web {
            role,
            ip_address: std::net::IpAddr::from([192, 0, 2, 1]),
            ssh_port: port,
        })
        .await?;
        assert_eq!(web.required_agent().await?, role.required_agent()?);
        let name = site.database_name();
        let url = format!("DATABASE_URL=postgres://{name}:secret@{address}:5432/{name}");
        update!(site {
            database: "server",
            database_server_id: Some(db.id),
            database_network: Some(network),
            setup_status: SetupStatus::Ok,
            environment: url.as_str(),
        })
        .await?;
        let public = network == "public";
        assert_eq!(web.required_agent().await?, if public { (0, 8, 2) } else { (0, 8, 1) });
        assert_eq!(db.required_agent().await?, if public { (0, 8, 2) } else { (0, 8, 0) });
        let path = format!("/sites/{}", site.public_id);
        app.get(&path)
            .acting_as(&owner)
            .await
            .assert_inertia()
            .equals("ssh_access.database_tunnel", serde_json::Value::Null);
        app.post(format!("{path}/ssh-keys"))
            .signed_in_as(&owner)
            .json(serde_json::json!({"ssh_key":key.public_id}))
            .await
            .assert_redirect();
        let request = || {
            let command = runner
                .history()
                .into_iter()
                .rev()
                .find(|cmd| cmd.key == "site.keys")
                .unwrap();
            let body = command.stdin.unwrap();
            assert!(!String::from_utf8_lossy(&body).contains("secret"));
            serde_json::from_slice::<serde_json::Value>(&body).unwrap()
        };
        assert_eq!(request()["database_address"], address);
        app.get(&path)
            .acting_as(&owner)
            .await
            .assert_inertia()
            .equals("database_host.database", &name)
            .equals("database_host.network", network)
            .equals(
                "ssh_access.database_tunnel",
                format!("ssh -N -L 5433:{address}:5432{option} {}@192.0.2.1", site.unix_user()),
            );

        let version = sent_version(&runner);
        if network == "private" {
            // Fail only the first attempt, so the retry below can go through.
            let failed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            runner.on(
                move |cmd| {
                    cmd.key == "site.keys"
                        && cmd.stdin.as_deref().is_some_and(|body| {
                            serde_json::from_slice::<serde_json::Value>(body).unwrap()["version"] == version + 1
                        })
                        && !failed.swap(true, std::sync::atomic::Ordering::SeqCst)
                },
                FakeResponse::exit(1),
            );
            app.post(format!("{path}/environment"))
                .signed_in_as(&owner)
                .json(serde_json::json!({"key":"DATABASE_URL","remove":true}))
                .await
                .assert_redirect();
            app.job(support::environment_job(&site).await?).await.assert_succeeded();
            assert_eq!(Site::find_or_fail(site.id).await?.environment_status(), Some("failed"));
            assert_eq!(Site::find_or_fail(site.id).await?.database_server_id, Some(db.id));
            assert!(!runner.keys().iter().any(|key| key == "database.revoke"));
        }
        app.post(format!("{path}/environment"))
            .signed_in_as(&owner)
            .json(serde_json::json!({"key":"DATABASE_URL","value":"postgres://other@10.9.9.9:5432/other"}))
            .await
            .assert_redirect();
        app.job(support::environment_job(&site).await?).await.assert_succeeded();
        assert!(sent_version(&runner) > version);
        assert_eq!(request().get("database_address"), Some(&serde_json::Value::Null));
        assert_eq!(sent_keys(&runner), [KEY]);
    }
    Ok(())
}

#[laravel::test]
async fn deleting_a_key_takes_it_off_every_site(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    current_helper(&runner);
    let (owner, team) = support::owner().await?;
    let site = agent_site(&team).await?;
    let key = laravel::model::create!(SshKey {
        user_id: owner.id,
        name: "MacBook",
        public_key: KEY,
        fingerprint: "SHA256:test",
    })
    .await?;
    laravel::model::create!(SiteSshKey {
        site_id: site.id,
        ssh_key_id: key.id,
        granted_by_id: Some(owner.id),
    })
    .await?;

    app.delete(format!("/settings/ssh-keys/{}", key.public_id))
        .acting_as(&owner)
        .await
        .assert_redirect_to("/settings/ssh-keys");
    app.assert_database_has(
        "audit_logs",
        json!({"team_id":team.id,"action":"ssh_key.delete","target":site.domain,"result":"succeeded"}),
    )
    .await;
    assert!(SshKey::find(key.id).await?.is_none());
    assert_eq!(sent_keys(&runner), Vec::<String>::new());

    Ok(())
}

/// The lists that the usual repair sends to the servers of these sites.
async fn repaired_lists(sites: &[Site]) -> laravel::Result<Vec<Vec<String>>> {
    let mut lists = Vec::new();
    for site in sites {
        let remote = support::FakeRemote::new();
        let runner = remote.runner();
        current_helper(&runner);
        let mut server = Server::find_or_fail(site.server_id).await?;
        let connection = remote.connect(&server).await?;
        app::actions::site_keys::reconcile(&connection, &mut server, Some((0, 7, 1))).await?;
        let asked = runner.keys().contains(&"site.keys".to_owned());
        lists.push(if asked {
            sent_keys(&runner)
        } else {
            vec!["nothing was sent".to_owned()]
        });
    }
    Ok(lists)
}

/// A key of `user` on three sites, each on its own server, which all have it.
pub async fn key_on_three_sites(
    user: &app::models::User,
    team: &app::models::Team,
) -> laravel::Result<(SshKey, Vec<Site>)> {
    let key = laravel::model::create!(SshKey {
        user_id: user.id,
        name: "MacBook",
        public_key: KEY,
        fingerprint: "SHA256:test",
    })
    .await?;
    let mut sites = Vec::new();
    for _ in 0..3 {
        let mut site = agent_site(team).await?;
        laravel::model::create!(SiteSshKey {
            site_id: site.id,
            ssh_key_id: key.id,
            granted_by_id: Some(user.id),
        })
        .await?;
        update!(site {
            ssh_keys_version: 1,
            ssh_keys_synced_version: 1,
        })
        .await?;
        sites.push(site);
    }
    Ok((key, sites))
}

/// Sends the request and ends it while a server keeps it waiting.
async fn delete_and_leave(app: &Application, user: &app::models::User, path: String) {
    let mut remote = support::FakeRemote::new();
    remote.connect_delay = Some(std::time::Duration::from_secs(3600));
    remote.install(app);
    let request = app.delete(path).acting_as(user).into_future();
    let _ = tokio::time::timeout(std::time::Duration::from_secs(3), request).await;
}

#[laravel::test]
async fn a_deleted_key_leaves_every_site_when_the_request_ends_early(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let (key, sites) = key_on_three_sites(&owner, &team).await?;
    delete_and_leave(&app, &owner, format!("/settings/ssh-keys/{}", key.public_id)).await;

    assert!(SshKey::find(key.id).await?.is_none());
    assert_eq!(repaired_lists(&sites).await?, vec![Vec::<String>::new(); 3]);
    let said = AuditLog::query().filter(AuditLog::action.eq("ssh_key.delete"));
    assert_eq!(said.count().await?, 3);
    Ok(())
}

#[laravel::test]
async fn deleting_a_key_does_not_wait_for_a_server(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    let (owner, team) = support::owner().await?;
    let (key, sites) = key_on_three_sites(&owner, &team).await?;
    app.delete(format!("/settings/ssh-keys/{}", key.public_id))
        .acting_as(&owner)
        .await
        .assert_redirect_to("/settings/ssh-keys");
    assert!(runner.keys().is_empty());
    queue.assert_pushed_times::<app::jobs::SyncSiteKeys>(3);
    for site in &sites {
        queue.assert_pushed_where::<app::jobs::SyncSiteKeys>(|job| job.site_id == site.id);
    }

    // At that moment nobody knows whether a server has done it.
    let entries = AuditLog::query()
        .filter(AuditLog::action.eq("ssh_key.delete"))
        .get()
        .await?;
    let diary = app::http::resources::DiaryEntry::for_team(team.id, entries, true).await?;
    assert!(
        diary[0].text.contains("asked to take an SSH key off"),
        "{}",
        diary[0].text
    );
    Ok(())
}

#[laravel::test]
async fn a_member_who_deletes_a_key_and_is_removed_leaves_no_key_behind(app: Application) -> laravel::Result<()> {
    let (member, team) = support::member(TeamRole::Deployer).await?;
    let (owner, _) = support::owner().await?;
    owner
        .teams()
        .attach((team.id, joined!(Membership { role: TeamRole::Owner })))
        .await?;
    let (key, sites) = key_on_three_sites(&member, &team).await?;
    delete_and_leave(&app, &member, format!("/settings/ssh-keys/{}", key.public_id)).await;

    let joined = member.teams().joined().find(team.id).await?.or_abort(404)?;
    {
        let _queue = laravel::queue::fake();
        app::actions::team_members::remove(&owner, team.id, joined.join.public_id).await?;
    }
    assert_eq!(repaired_lists(&sites).await?, vec![Vec::<String>::new(); 3]);
    Ok(())
}

#[path = "../../database/migrations/2026_12_24_000551_send_ssh_keys_once_more.rs"]
mod send_once_more;

#[laravel::test]
async fn the_upgrade_sends_the_current_keys_to_every_site_that_ever_had_one(_app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let (_, mut sites) = key_on_three_sites(&owner, &team).await?;
    // One that lost its last key, and one that never had any.
    SiteSshKey::query()
        .filter(SiteSshKey::site_id.eq(sites[0].id))
        .delete()
        .await?;
    sites.push(agent_site(&team).await?);
    let queue = laravel::queue::fake();
    laravel::db::transaction(async |tx| send_once_more::migrate(tx).await).await?;
    queue.assert_nothing_pushed();
    let nothing = vec!["nothing was sent".to_owned()];
    let key = vec![KEY.to_owned()];
    assert_eq!(
        repaired_lists(&sites).await?,
        [vec![], key.clone(), key, nothing.clone()]
    );
    assert_eq!(repaired_lists(&sites).await?, vec![nothing; 4], "only once");
    Ok(())
}

#[laravel::test]
async fn a_key_taken_off_one_site_is_saved_before_the_server_hears_of_it(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let (key, sites) = key_on_three_sites(&owner, &team).await?;
    let queue = laravel::queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    app.delete(format!("/sites/{}/ssh-keys/{}", sites[0].public_id, key.public_id))
        .acting_as(&owner)
        .await
        .assert_redirect();
    assert!(runner.keys().is_empty(), "the request does not wait for SSH");
    queue.assert_pushed_times::<app::jobs::SyncSiteKeys>(1);
    assert_eq!(repaired_lists(&sites[..1]).await?, [Vec::<String>::new()]);
    // The two others keep it.
    assert_eq!(repaired_lists(&sites[1..]).await?, vec![["nothing was sent"]; 2]);
    Ok(())
}

#[laravel::test]
async fn only_managers_grant_and_only_team_keys_or_agent_servers(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (deployer, team) = support::member(TeamRole::Deployer).await?;
    let site = agent_site(&team).await?;
    let mine = laravel::model::create!(SshKey {
        user_id: deployer.id,
        name: "Mine",
        public_key: KEY,
        fingerprint: "SHA256:mine",
    })
    .await?;
    app.post(format!("/sites/{}/ssh-keys", site.public_id))
        .signed_in_as(&deployer)
        .json(serde_json::json!({ "ssh_key": mine.public_id.to_string() }))
        .await
        .assert_forbidden();

    // An owner cannot grant a stranger's key.
    let (owner, owner_team) = support::owner().await?;
    let owners_site = agent_site(&owner_team).await?;
    app.post(format!("/sites/{}/ssh-keys", owners_site.public_id))
        .signed_in_as(&owner)
        .json(serde_json::json!({ "ssh_key": mine.public_id.to_string() }))
        .await
        .assert_invalid(&["ssh_key"]);

    // A server still on root cannot take developer keys.
    let root_site = Site::factory().recycle(&owner_team).create().await?;
    let own = laravel::model::create!(SshKey {
        user_id: owner.id,
        name: "Own",
        public_key: KEY,
        fingerprint: "SHA256:own",
    })
    .await?;
    app.post(format!("/sites/{}/ssh-keys", root_site.public_id))
        .signed_in_as(&owner)
        .json(serde_json::json!({ "ssh_key": own.public_id.to_string() }))
        .await
        .assert_invalid(&["ssh_key"]);
    assert!(
        !SiteSshKey::query()
            .filter(SiteSshKey::site_id.eq(root_site.id))
            .exists()
            .await?
    );
    assert!(runner.history().iter().all(|command| command.key != "site.keys"));

    Ok(())
}

#[laravel::test]
async fn a_server_whose_helper_cannot_be_updated_gets_no_keys(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "agent.version",
        sokmo_engine::FakeResponse::ok().stdout("sokmo-agent 0.1.0 protocol 1"),
    );
    runner.on_key(
        "agent.update",
        sokmo_engine::FakeResponse::exit(100).stderr("E: Could not get lock /var/lib/dpkg/lock-frontend"),
    );
    let (owner, team) = support::owner().await?;
    let site = agent_site(&team).await?;
    let key = laravel::model::create!(SshKey {
        user_id: owner.id,
        name: "MacBook",
        public_key: KEY,
        fingerprint: "SHA256:test",
    })
    .await?;

    app.post(format!("/sites/{}/ssh-keys", site.public_id))
        .signed_in_as(&owner)
        .json(serde_json::json!({ "ssh_key": key.public_id.to_string() }))
        .await
        .assert_invalid(&["ssh_key"]);
    assert!(
        !SiteSshKey::query()
            .filter(SiteSshKey::site_id.eq(site.id))
            .exists()
            .await?
    );
    assert!(runner.history().iter().all(|command| command.key != "site.keys"));
    let server = Server::find_or_fail(site.server_id).await?;
    assert!(
        server
            .agent_update_error
            .unwrap_or_default()
            .contains("Could not get lock")
    );

    Ok(())
}

#[laravel::test]
async fn a_late_answer_about_keys_belongs_to_the_server_asked(_app: Application) -> laravel::Result<()> {
    use app::actions::site_keys;

    let (_, team) = support::owner().await?;
    for (pause, failed) in [("agent.version", false), ("site.keys", false), ("site.keys", true)] {
        let mut site = agent_site(&team).await?;
        update!(site { ssh_keys_version: 1 }).await?;
        let next = agent_site(&team).await?;
        let mut remote = support::FakeRemote::new();
        current_helper(&remote.runner);
        if failed {
            remote.runner.on_key("site.keys", sokmo_engine::FakeResponse::exit(1));
        }
        let paused = remote.pause(pause);
        let sync = site_keys::sync(&remote, &site);
        tokio::pin!(sync);
        tokio::select! {
            result = &mut sync => panic!("sync ended before {pause}: {result:?}"),
            () = paused.started.notified() => {}
        }
        update!(Site::query().filter(Site::id.eq(site.id)) {
            server_id: next.server_id,
            ssh_keys_error: "The new server is waiting."
        })
        .await?;
        paused.resume.notify_one();
        assert_eq!(sync.await.is_err(), failed);
        let moved = Site::find_or_fail(site.id).await?;
        assert_eq!(moved.ssh_keys_synced_version, 0);
        assert_eq!(moved.ssh_keys_error.as_deref(), Some("The new server is waiting."));

        let current = support::FakeRemote::new();
        current_helper(&current.runner);
        site_keys::sync(&current, &moved).await?;
        assert_eq!(sent_version(&current.runner), 1);
        let saved = Site::find_or_fail(site.id).await?;
        assert_eq!(saved.ssh_keys_synced_version, 1);
        assert_eq!(saved.ssh_keys_error, None);
    }
    Ok(())
}

#[laravel::test]
async fn a_late_failure_during_reconcile_stays_off_the_new_server(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let mut site = agent_site(&team).await?;
    update!(site { ssh_keys_version: 1 }).await?;
    let next = agent_site(&team).await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    let mut remote = support::FakeRemote::new();
    remote.runner.on_key("site.keys", sokmo_engine::FakeResponse::exit(1));
    let paused = remote.pause("site.keys");
    let connection = remote.connect(&server).await?;
    let sync = app::actions::site_keys::reconcile(&connection, &mut server, Some((0, 7, 1)));
    tokio::pin!(sync);
    tokio::select! {
        result = &mut sync => panic!("reconcile ended before sending keys: {result:?}"),
        () = paused.started.notified() => {}
    }
    update!(site {
        server_id: next.server_id
    })
    .await?;
    paused.resume.notify_one();
    sync.await?;
    assert_eq!(Site::find_or_fail(site.id).await?.ssh_keys_error, None);
    Ok(())
}

#[laravel::test]
async fn a_revoke_the_server_missed_is_applied_by_the_next_reconcile(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let mut site = agent_site(&team).await?;
    let key = laravel::model::create!(SshKey {
        user_id: owner.id,
        name: "MacBook",
        public_key: KEY,
        fingerprint: "SHA256:test",
    })
    .await?;
    laravel::model::create!(SiteSshKey {
        site_id: site.id,
        ssh_key_id: key.id,
        granted_by_id: Some(owner.id),
    })
    .await?;
    // The server has the key, from an earlier sync.
    laravel::model::update!(site {
        ssh_keys_version: 1,
        ssh_keys_synced_version: 1,
    })
    .await?;

    // The server cannot be reached: the revoke is recorded anyway.
    support::FakeRemote::new()
        .refusing("Connection timed out")
        .install(&app);
    app.delete(format!("/sites/{}/ssh-keys/{}", site.public_id, key.public_id))
        .acting_as(&owner)
        .await
        .assert_redirect();
    assert!(
        !SiteSshKey::query()
            .filter(SiteSshKey::site_id.eq(site.id))
            .exists()
            .await?
    );
    let behind = Site::find_or_fail(site.id).await?;
    assert!(behind.ssh_keys_synced_version < behind.ssh_keys_version);
    assert!(behind.ssh_keys_error.unwrap_or_default().contains("timed out"));

    // Five minutes later the server answers: the reconcile sends the list without the key.
    let remote = support::FakeRemote::new();
    let runner = remote.runner();
    current_helper(&runner);
    let mut server = Server::find_or_fail(site.server_id).await?;
    let connection = remote.connect(&server).await?;
    app::actions::site_keys::reconcile(&connection, &mut server, Some((0, 7, 1))).await?;
    assert_eq!(sent_keys(&runner), Vec::<String>::new());
    assert_eq!(sent_version(&runner), 2);
    let caught_up = Site::find_or_fail(site.id).await?;
    assert_eq!(caught_up.ssh_keys_synced_version, caught_up.ssh_keys_version);
    assert_eq!(caught_up.ssh_keys_error, None);

    Ok(())
}

#[laravel::test]
async fn shared_ssh_access_reports_where_a_key_is_still_granted(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    current_helper(&runner);
    let (owner, team) = support::owner().await?;
    let first = agent_site(&team).await?;
    let server = Server::find_or_fail(first.server_id).await?;
    let mut second = Site::factory()
        .recycle(&team)
        .for_(Site::server, &server)
        .state(|site, _| site.port(9100))
        .create()
        .await?;
    update!(second {
        user_name: Some(first.unix_user())
    })
    .await?;
    let key = laravel::model::create!(SshKey {
        user_id: owner.id,
        name: "Laptop",
        public_key: KEY,
        fingerprint: "SHA256:test"
    })
    .await?;
    for site in [&first, &second] {
        app.post(format!("/sites/{}/ssh-keys", site.public_id))
            .signed_in_as(&owner)
            .json(json!({"ssh_key":key.public_id}))
            .await
            .assert_redirect();
    }
    app.delete(format!("/sites/{}/ssh-keys/{}", first.public_id, key.public_id))
        .acting_as(&owner)
        .await
        .assert_redirect();
    assert!(sent_keys(&runner).is_empty());
    app.get(format!("/sites/{}", first.public_id))
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("ssh_access.can_connect", true)
        .equals("ssh_access.database_tunnel", serde_json::Value::Null)
        .equals("ssh_access.shared_sites.0", &second.domain)
        .equals("ssh_access.keys.0.direct", false)
        .equals("ssh_access.keys.0.via.0", &second.domain);
    Ok(())
}

#[laravel::test]
async fn deleting_a_personal_key_keeps_other_teams_sites_and_errors_out_of_the_selected_diary(
    app: Application,
) -> laravel::Result<()> {
    let _runner = support::FakeRemote::new()
        .refusing("other team SSH failure")
        .install(&app);
    let (owner, selected) = support::owner().await?;
    let (_, other) = support::owner().await?;
    owner
        .teams()
        .attach((other.id, joined!(Membership { role: TeamRole::Admin })))
        .await?;
    app.post("/settings/ssh-keys")
        .signed_in_as(&owner)
        .form([("name", "Laptop"), ("public_key", KEY)])
        .await
        .assert_redirect();
    let key = SshKey::first_where(SshKey::user_id.eq(owner.id)).await?.or_abort(404)?;
    let site = Site::factory().recycle(&other).create().await?;
    laravel::model::create!(SiteSshKey {
        site_id: site.id,
        ssh_key_id: key.id,
        granted_by_id: Some(owner.id)
    })
    .await?;
    app.delete(format!("/settings/ssh-keys/{}", key.public_id))
        .acting_as(&owner)
        .await
        .assert_redirect_to("/settings/ssh-keys");
    assert_eq!(
        AuditLog::query()
            .filter(AuditLog::team_id.eq(selected.id))
            .count()
            .await?,
        0
    );
    let entry = AuditLog::first_where(AuditLog::team_id.eq(other.id) & AuditLog::action.eq("ssh_key.delete"))
        .await?
        .or_abort(404)?;
    assert_eq!(entry.target, site.domain);
    // The page of the site says why its server does not have the change yet.
    let site = Site::find_or_fail(site.id).await?;
    assert!(site.ssh_keys_synced_version < site.ssh_keys_version);
    assert!(site.ssh_keys_error.unwrap().contains("other team SSH failure"));
    app.get("/audit")
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_dont_see(&site.domain)
        .assert_dont_see("other team SSH failure")
        .assert_inertia()
        .has_count("entries", 0)
        .etc();
    Ok(())
}

#[laravel::test]
async fn only_the_sites_managers_can_change_ssh_grants(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    current_helper(&runner);
    let (owner, team) = support::owner().await?;
    let (other, _) = support::owner().await?;
    let site = agent_site(&team).await?;
    let key = laravel::model::create!(SshKey {
        user_id: owner.id,
        name: "MacBook",
        public_key: KEY,
        fingerprint: "SHA256:test"
    })
    .await?;
    let url = format!("/sites/{}/ssh-keys", site.public_id);
    let form = [("ssh_key", key.public_id.to_string())];
    let revoke = format!("{url}/{}", key.public_id);
    let deployer = app::models::User::factory()
        .recycle(&team)
        .with_role(TeamRole::Deployer)
        .create()
        .await?;
    let viewer = app::models::User::factory()
        .recycle(&team)
        .with_role(TeamRole::Viewer)
        .create()
        .await?;
    let denied = [(&other, 404), (&deployer, 403), (&viewer, 403)];

    app.post(&url).form(&form).await.assert_redirect_to("/login");
    for (user, status) in denied {
        app.post(&url)
            .signed_in_as(user)
            .form(&form)
            .await
            .assert_status(status);
    }
    app.assert_database_empty("site_ssh_keys").await;
    assert_eq!(
        Site::find_or_fail(site.id).await?.ssh_keys_version,
        site.ssh_keys_version
    );
    assert!(runner.keys().is_empty());

    app.post(&url)
        .signed_in_as(&owner)
        .form(&form)
        .await
        .assert_redirect_to(format!("/sites/{}/settings", site.public_id));
    let grant = SiteSshKey::query()
        .filter(SiteSshKey::site_id.eq(site.id) & SiteSshKey::ssh_key_id.eq(key.id))
        .first_or_fail()
        .await?;
    let granted = Site::find_or_fail(site.id).await?;
    let commands = runner.keys();
    assert_eq!(sent_keys(&runner), [KEY]);

    app.delete(&revoke).await.assert_redirect_to("/login");
    for (user, status) in denied {
        app.delete(&revoke).acting_as(user).await.assert_status(status);
    }
    app.assert_model_exists(&grant).await;
    assert_eq!(
        Site::find_or_fail(site.id).await?.ssh_keys_version,
        granted.ssh_keys_version
    );
    assert_eq!(runner.keys(), commands);

    app.delete(&revoke)
        .acting_as(&owner)
        .await
        .assert_redirect_to(format!("/sites/{}/settings", site.public_id));
    app.assert_model_missing(&grant).await;
    assert!(sent_keys(&runner).is_empty());
    Ok(())
}
