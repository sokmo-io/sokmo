use super::*;
use crate::support::SignsIn as _;
use app::models::{AccessToken, SiteSshKey, SshKey, TokenScope};

#[laravel::test]
async fn settings_commands_and_removal_give_the_same_reason(app: Application) -> laravel::Result<()> {
    let (user, site, to) = shop().await?;
    let queue = queue::fake();
    support::FakeRemote::new().install(&app);
    let row = site_move::begin(&site, &to, &user).await?;
    let path = format!("/sites/{}", site.public_id);
    let release = Release::factory().for_(Release::site, &site).create().await?;
    let failed = support::deployed(&site, &release, app::models::DeploymentStatus::Failed).await?;
    let build = format!("/deployments/{}/build", failed.public_id);
    let put = |end: &str| app.put(format!("{path}{end}"));
    let post = |end: &str| app.post(format!("{path}{end}"));
    for (request, field) in [
        (app.post(&build).json(json!({})), "build"),
        (app.delete(&build).json(json!({})), "build"),
        (post("/deploy").json(json!({"sha":"a".repeat(40)})), "deploy"),
        (
            post("/rollback")
                .json(json!({"sha":release.sha, "release_id":release.id,"live_id":site.current_release_id})),
            "deploy",
        ),
        (post("/app-key").json(json!({})), "app_key"),
        (post("/app-key/keep").json(json!({})), "app_key"),
        (put("").json(json!({"workers":2})), "domain"),
        (put("").json(json!({"horizon":true})), "domain"),
        (put("/branch").json(json!({"branch":"next"})), "branch"),
        (
            put("/health-path").json(json!({"health_path":"/ok","anyway":true})),
            "health_path",
        ),
        (put("/build").json(json!({"builds_on":"github"})), "build"),
        (
            post("/domains").json(json!({"domain":"alias.example.com","role":"serve"})),
            "domain",
        ),
        (
            put("/main-domain").json(json!({"domain":"new.example.com","old_role":"serve"})),
            "domain",
        ),
        (put("/arrival").json(json!({"how":"cloudflare"})), "domain"),
        (put("/php-version").json(json!({"version":"8.5"})), "version"),
        (put("/php-settings").json(json!({"memory":256})), "settings"),
        (put("/php-extensions").json(json!({"add":["imagick"]})), "extensions"),
        (post("/redis").json(json!({"limit_mb":64})), "redis"),
        (post("/environment").json(json!({"key":"COLOR","value":"blue"})), "key"),
        (post("/database/password").json(json!({})), "password"),
        (
            post("/database/logins").json(json!({"label":"Reports","access":"read"})),
            "login",
        ),
        (put("/protection").json(json!({"mode":"off"})), "domain"),
        (post("/environment/apply").json(json!({})), "key"),
        (
            app.put("/site-projects")
                .json(json!({"sites":[site.public_id],"project_name":"Shop"})),
            "sites",
        ),
        (post("/setup").json(json!({})), "setup"),
        (post("/restart").json(json!({"daemon":"web"})), "daemon"),
        (post("/queue").json(json!({"action":"retry_all"})), "queue"),
        (
            app.delete(&path).json(json!({"confirmation":"shop","forget":false})),
            "confirmation",
        ),
    ] {
        request
            .signed_in_as(&user)
            .await
            .assert_invalid_messages(&[(field, MESSAGE)]);
    }
    queue.assert_nothing_pushed();
    app.get(format!("{path}/settings")).acting_as(&user).await.assert_ok();
    site_move::call_off(&row, "No longer needed.").await?;
    put("/branch")
        .acting_as(&user)
        .json(json!({"branch":"next"}))
        .await
        .assert_redirect();
    assert_eq!(Site::find_or_fail(site.id).await?.branch, "next");
    post("/setup").acting_as(&user).await.assert_redirect();
    queue.assert_pushed::<SetUpSite>();
    Ok(())
}

#[laravel::test]
async fn a_move_allows_revocation_on_the_current_server_but_refuses_a_grant(app: Application) -> laravel::Result<()> {
    let (user, site, to) = shop().await?;
    let remote = support::FakeRemote::new();
    let asked = remote.asked.clone();
    let runner = remote.install(&app);
    runner.on_key(
        "agent.version",
        sokmo_engine::FakeResponse::ok().stdout("sokmo-agent 0.22.0 protocol 1 configured"),
    );
    let key = create!(SshKey {
        user_id: user.id,
        name: "Laptop",
        public_key: app::services::ssh_keys::generate("test@example.com")?.public_key,
        fingerprint: "example"
    })
    .await?;
    let path = format!("/sites/{}/ssh-keys", site.public_id);
    let grant = || {
        app.post(&path)
            .signed_in_as(&user)
            .json(json!({"ssh_key":key.public_id}))
    };
    grant().await.assert_redirect();
    let before = Site::find_or_fail(site.id).await?;
    site_move::begin(&site, &to, &user).await?;
    app.delete(format!("{path}/{}", key.public_id))
        .signed_in_as(&user)
        .json(json!({}))
        .await
        .assert_redirect();
    grant().await.assert_invalid_messages(&[("ssh_key", MESSAGE)]);
    assert!(
        !SiteSshKey::query()
            .filter(SiteSshKey::site_id.eq(site.id))
            .exists()
            .await?
    );
    let after = Site::find_or_fail(site.id).await?;
    assert_eq!(after.ssh_keys_version, before.ssh_keys_version + 1);
    assert_eq!(after.ssh_keys_synced_version, after.ssh_keys_version);
    let sent: Vec<_> = runner
        .history()
        .into_iter()
        .filter(|command| command.key == "site.keys")
        .map(|command| serde_json::from_slice::<serde_json::Value>(&command.stdin.unwrap()).unwrap())
        .collect();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0]["keys"], json!([key.public_key]));
    assert_eq!(sent[1]["keys"], json!([]));
    assert_eq!(sent[1]["version"], after.ssh_keys_version);
    assert_eq!(asked.lock().unwrap().last().unwrap().0, "192.0.2.1");
    Ok(())
}

#[laravel::test]
async fn upkeep_retries_a_missed_revocation_during_a_move(_app: Application) -> laravel::Result<()> {
    use app::services::remote::Remote;

    let (user, mut site, to) = shop().await?;
    site_move::begin(&site, &to, &user).await?;
    update!(site {
        ssh_keys_version: 2,
        ssh_keys_synced_version: 1
    })
    .await?;
    let remote = support::FakeRemote::new();
    let mut server = Server::find_or_fail(site.server_id).await?;
    let connection = remote.connect(&server).await?;
    app::actions::site_keys::reconcile(&connection, &mut server, Some((0, 22, 0))).await?;
    assert!(remote.runner.keys().contains(&"site.keys".to_owned()));
    assert_eq!(Site::find_or_fail(site.id).await?.ssh_keys_synced_version, 2);
    Ok(())
}

#[laravel::test]
async fn a_missing_destination_keeps_the_page_and_the_move_message(app: Application) -> laravel::Result<()> {
    let (user, site, to) = shop().await?;
    let _queue = queue::fake();
    support::FakeRemote::new().install(&app);
    site_move::begin(&site, &to, &user).await?;
    to.delete().await?;
    let message = "shop is moving to another server. Try again when it is done.";
    assert_eq!(site_move::reason(&site).await?.as_deref(), Some(message));
    let path = format!("/sites/{}", site.public_id);
    app.get(format!("{path}/settings")).acting_as(&user).await.assert_ok();
    app.put(format!("{path}/branch"))
        .signed_in_as(&user)
        .json(json!({"branch":"next"}))
        .await
        .assert_invalid_messages(&[("branch", message)]);
    Ok(())
}

#[laravel::test]
async fn changing_the_project_of_both_servers_leaves_the_move_alone(app: Application) -> laravel::Result<()> {
    let (user, site, to) = shop().await?;
    let from = Server::find_or_fail(site.server_id).await?;
    site_move::begin(&site, &to, &user).await?;
    app.put("/server-projects")
        .signed_in_as(&user)
        .json(json!({"servers":[from.public_id, to.public_id],"project_name":"Shop"}))
        .await
        .assert_redirect();
    let project = Server::find_or_fail(from.id).await?.project_id;
    assert_ne!(project, from.project_id);
    assert_eq!(Server::find_or_fail(to.id).await?.project_id, project);
    assert_eq!(site_move::reason(&site).await?.as_deref(), Some(MESSAGE));
    Ok(())
}

#[laravel::test]
async fn restarts_and_queue_actions_do_not_need_the_release_lock(app: Application) -> laravel::Result<()> {
    use laravel::time::ToSpan;
    let (user, site, _) = shop().await?;
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("site.restart", sokmo_engine::FakeResponse::ok().stdout("active"));
    let lock = laravel::cache::lock(&format!("site:release:{}", site.public_id), 2.minutes())?;
    assert!(lock.acquire().await?);
    for (path, body) in [
        ("restart", json!({"daemon":"web"})),
        ("queue", json!({"action":"retry_all"})),
    ] {
        app.post(format!("/sites/{}/{path}", site.public_id))
            .signed_in_as(&user)
            .json(body)
            .await
            .assert_redirect();
    }
    assert!(runner.keys().contains(&"site.restart".to_owned()));
    assert!(runner.keys().contains(&"site.queue.retry".to_owned()));
    Ok(())
}

#[laravel::test]
async fn both_servers_are_held_until_the_end(app: Application) -> laravel::Result<()> {
    let (user, site, to) = shop().await?;
    let _queue = queue::fake();
    let row = site_move::begin(&site, &to, &user).await?;
    for server in [Server::find_or_fail(site.server_id).await?, to.clone()] {
        let path = format!("/servers/{}", server.public_id);
        for (request, field) in [
            (app.post(format!("{path}/agent")).json(json!({})), "server"),
            (app.delete(&path).json(json!({"confirmation":server.name})), "server"),
            (
                app.put(&path).json(
                    json!({"name":server.name,"ip_address":server.ip_address,"ssh_port":22,"web_server":"nginx"}),
                ),
                "web_server",
            ),
            (
                app.post(format!("{path}/maintenance"))
                    .json(json!({"operation":"restart_services"})),
                "operation",
            ),
            (
                app.put(format!("{path}/visitors"))
                    .json(json!({"domain":{"answer":"page"}})),
                "visitors",
            ),
            (
                app.post(format!("{path}/tuning"))
                    .json(json!({"direction":"use","sites":[site.public_id]})),
                "tuning",
            ),
        ] {
            request
                .signed_in_as(&user)
                .await
                .assert_invalid_messages(&[(field, MESSAGE)]);
        }
    }
    site_move::call_off(&row, "Stay here.").await?;
    app.delete(format!("/servers/{}", to.public_id))
        .signed_in_as(&user)
        .json(json!({"confirmation":to.name}))
        .await
        .assert_redirect();
    assert!(Server::find(to.id).await?.is_none());
    assert_eq!(SiteMove::find_or_fail(row.id).await?.to_server_id, None);
    Ok(())
}

#[laravel::test]
async fn mcp_reports_the_move_and_can_still_read_the_site(app: Application) -> laravel::Result<()> {
    let (user, site, to) = shop().await?;
    let token = AccessToken::issue(&user, "assistant", TokenScope::Admin).await?;
    site_move::begin(&site, &to, &user).await?;
    for (name, arguments) in [
        ("site_status", json!({"site_id":site.id})),
        ("deploy_site", json!({"site_id":site.id,"sha":"b".repeat(40)})),
        ("rollback_site", json!({"site_id":site.id})),
        ("set_env", json!({"site_id":site.id,"key":"REGION","value":"here"})),
        ("restart_daemon", json!({"site_id":site.id,"daemon":"web"})),
        ("run_command", json!({"site_id":site.id,"command":"queue:restart"})),
        ("retry_failed_job", json!({"site_id":site.id,"job_id":"42"})),
    ] {
        let call = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":arguments}});
        let answer = app
            .post("/mcp")
            .token(&token.plain_text)
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", "2025-06-18")
            .body(call.to_string())
            .await
            .json();
        if name == "site_status" {
            assert!(answer["result"]["structuredContent"].is_object(), "{answer}");
        } else {
            assert!(answer.to_string().contains(MESSAGE), "{name}: {answer}");
        }
    }
    Ok(())
}

#[laravel::test]
async fn queued_domain_and_environment_jobs_keep_their_turn(app: Application) -> laravel::Result<()> {
    use app::jobs::{ChangeMainDomain, PushEnvironment};
    use app::models::{DomainChangeState, DomainRole, SiteDomainChange};

    let (user, mut site, to) = shop().await?;
    let queue = queue::fake();
    let alias = "alias.example.com";
    update!(site {
        aliases: vec![alias.to_owned()]
    })
    .await?;
    let row = site_move::begin(&site, &to, &user).await?;
    // One that is in the queue keeps a move from starting, so these come from an older panel.
    let change = create!(SiteDomainChange {
        site_id: site.id,
        from_domain: &site.domain,
        to_domain: alias,
        old_role: DomainRole::Serve,
        new_role: DomainRole::Serve,
        app_url: false,
        undo: false,
        state: DomainChangeState::Queued,
    })
    .await?;
    app.job(ChangeMainDomain { change_id: change.id })
        .await
        .assert_succeeded();
    queue.assert_pushed_times::<ChangeMainDomain>(1);
    assert_eq!(
        SiteDomainChange::find_or_fail(change.id).await?.state,
        DomainChangeState::Queued
    );

    let environment_id = laravel::str::uuid();
    update!(site {
        environment_id,
        environment_pending_at: laravel::now(),
    })
    .await?;
    app.job(PushEnvironment {
        site_id: site.id,
        environment_id,
    })
    .await
    .assert_succeeded();
    queue.assert_pushed_times::<PushEnvironment>(1);
    let waiting = Site::find_or_fail(site.id).await?;
    assert!(waiting.environment_pending_at.is_some());
    assert!(!waiting.environment_claimed);
    site_move::finish(&row).await
}

#[laravel::test]
async fn only_a_manager_of_this_team_can_hold_its_site(app: Application) -> laravel::Result<()> {
    let (user, site, to) = shop().await?;
    let (other, another_team) = support::owner().await?;
    let outside = host(&another_team, 3).await?;
    assert!(site_move::begin(&site, &to, &other).await.is_err());
    assert!(site_move::begin(&site, &outside, &user).await.is_err());
    assert!(!SiteMove::query().exists().await?);

    let row = site_move::begin(&site, &to, &user).await?;
    let team = Team::find_or_fail(site.team_id).await?;
    let source = Server::find_or_fail(site.server_id).await?;
    let neighbour = Site::factory().recycle(&team).recycle(&source).create().await?;
    app.put(format!("/sites/{}/branch", neighbour.public_id))
        .signed_in_as(&user)
        .json(json!({"branch":"next"}))
        .await
        .assert_redirect();
    assert_eq!(Site::find_or_fail(neighbour.id).await?.branch, "next");
    site_move::call_off(&row, "Stay here.").await?;
    let next = site_move::begin(&site, &to, &user).await?;
    site_move::call_off(&row, "An old request arrived.").await?;
    assert_eq!(site_move::reason(&site).await?.as_deref(), Some(MESSAGE));
    site_move::call_off(&next, "Stay here.").await
}

#[laravel::test]
async fn a_tuning_warning_leaves_both_key_revocation_paths_open(app: Application) -> laravel::Result<()> {
    use app::jobs::{ServerUpkeep, SyncSiteKeys};

    let (user, mut site, to) = shop().await?;
    site_move::begin(&site, &to, &user).await?;
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("agent.version", sokmo_engine::FakeResponse::exit(1));
    app.job(ServerUpkeep {
        server_id: site.server_id,
    })
    .await
    .assert_succeeded();
    assert!(Server::find_or_fail(site.server_id).await?.agent_update_error.is_some());
    runner.forget_answers();
    runner.on_key(
        "agent.version",
        sokmo_engine::FakeResponse::ok().stdout("sokmo-agent 0.22.0 protocol 1 configured\ntuning_errors=1"),
    );
    update!(site { ssh_keys_version: 1 }).await?;
    app.job(SyncSiteKeys { site_id: site.id }).await.assert_succeeded();
    assert_eq!(Site::find_or_fail(site.id).await?.ssh_keys_synced_version, 1);
    assert!(Server::find_or_fail(site.server_id).await?.agent_update_error.is_none());
    update!(site { ssh_keys_version: 2 }).await?;
    app.job(ServerUpkeep {
        server_id: site.server_id,
    })
    .await
    .assert_succeeded();
    assert_eq!(Site::find_or_fail(site.id).await?.ssh_keys_synced_version, 2);
    let keys = runner.keys();
    assert_eq!(keys.iter().filter(|key| *key == "site.keys").count(), 2);
    assert!(!keys.iter().any(|key| key == "agent.configure" || key == "agent.update"));
    Ok(())
}

#[laravel::test]
async fn an_incoming_site_reserves_its_names_but_leaves_the_port_free(app: Application) -> laravel::Result<()> {
    let (user, mut site, to) = shop().await?;
    let _queue = queue::fake();
    update!(site {
        slug: "former",
        user_name: "merchant",
        port: 8001,
    })
    .await?;
    site_move::begin(&site, &to, &user).await?;
    let body = json!({
        "server_id":to.public_id, "name":"blog", "domain":"blog.example.com",
        "repository":"acme/blog", "branch":"main", "runtime":"rust", "binary_name":"blog",
        "database":"local"
    });
    for (field, name) in [
        ("name", "former"),
        ("user_name", "merchant"),
        ("database_user", "shop"),
        ("database_user", "merchant"),
        ("user_name", "shop"),
    ] {
        let mut request = body.clone();
        request[field] = json!(name);
        app.post("/sites")
            .acting_as(&user)
            .json(request)
            .await
            .assert_invalid(&[field]);
    }
    app.post("/sites").acting_as(&user).json(body).await.assert_redirect();
    let blog = to.sites().first_or_fail().await?;
    assert_eq!(blog.name, "blog");
    assert_eq!(blog.port, site.port);
    Ok(())
}

#[laravel::test]
async fn showing_a_secret_as_config_waits_for_the_move(app: Application) -> laravel::Result<()> {
    let (user, mut site, to) = shop().await?;
    update!(site {
        environment: format!("APP_ENV=production\n{}", site.environment.as_ref().unwrap().as_str())
    })
    .await?;
    let row = site_move::begin(&site, &to, &user).await?;
    let show = || {
        app.post(format!("/sites/{}/environment/settings", site.public_id))
            .signed_in_as(&user)
            .json(json!({"keys":["APP_ENV"]}))
    };
    show().await.assert_invalid_messages(&[("keys", MESSAGE)]);
    assert!(Site::find_or_fail(site.id).await?.environment_config_keys.is_empty());
    site_move::finish(&row).await?;
    show().await.assert_redirect();
    assert_eq!(
        Site::find_or_fail(site.id).await?.environment_config_keys.0,
        ["APP_ENV"]
    );
    Ok(())
}

#[laravel::test]
async fn a_move_holds_the_reboot_window_database_and_composer(app: Application) -> laravel::Result<()> {
    let (user, site, to) = shop().await?;
    let queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    site_move::begin(&site, &to, &user).await?;
    let path = format!("/servers/{}", to.public_id);
    for operation in ["enable_reboots", "disable_reboots"] {
        app.post(format!("{path}/maintenance"))
            .signed_in_as(&user)
            .json(json!({"operation":operation}))
            .await
            .assert_invalid_messages(&[("operation", MESSAGE)]);
    }
    app.post(format!("{path}/databases"))
        .signed_in_as(&user)
        .json(json!({"kind":"mysql","version":"9.7"}))
        .await
        .assert_invalid_messages(&[("kind", MESSAGE)]);
    app.put(format!("{path}/composer"))
        .signed_in_as(&user)
        .json(json!({"version":"newest"}))
        .await
        .assert_invalid_messages(&[("composer", MESSAGE)]);
    queue.assert_nothing_pushed();
    assert!(runner.keys().is_empty());
    Ok(())
}

#[laravel::test]
async fn a_move_only_defers_server_jobs_that_have_not_been_sent(_app: Application) -> laravel::Result<()> {
    use app::actions::{database_programs, server_composers};
    use app::models::{ProgramState, ServerComposer, ServerDatabase};
    use app::services::jobs::Next;

    let (user, site, to) = shop().await?;
    site_move::begin(&site, &to, &user).await?;
    let mut database = create!(ServerDatabase {
        server_id: to.id,
        kind: "mysql",
        version: "9.7",
        actor: "Owner",
        state: ProgramState::Installing,
    })
    .await?;
    let mut composer = create!(ServerComposer {
        server_id: site.server_id,
        version: "2.8.0",
        chosen: false,
        changing: "newest",
        asked_at: laravel::now(),
    })
    .await?;
    let remote = support::FakeRemote::new();
    assert_eq!(database_programs::advance(&remote, database.id).await?, Next::Later);
    assert_eq!(server_composers::advance(&remote, site.server_id).await?, Next::Later);
    assert!(remote.asked.lock().unwrap().is_empty());

    update!(database {
        job_id: laravel::str::uuid7(),
        sent_at: laravel::now()
    })
    .await?;
    update!(composer {
        job_id: laravel::str::uuid7(),
        sent_at: laravel::now()
    })
    .await?;
    remote.runner.on_key("job.status", support::backups::unknown());
    remote.runner.on_key("build.status", support::backups::unknown());
    database_programs::advance(&remote, database.id).await?;
    server_composers::advance(&remote, site.server_id).await?;
    assert_eq!(remote.runner.keys(), ["job.status", "build.status"]);
    Ok(())
}

#[laravel::test]
async fn a_queue_retry_holds_the_restart_turn_until_it_answers(app: Application) -> laravel::Result<()> {
    use app::actions::site_data;
    use app::services::site_data::QueueAction;

    let (user, site, to) = shop().await?;
    let mut remote = support::FakeRemote::new();
    let pause = remote.pause("site.queue.retry");
    remote.install(&app);
    let mut retry = Box::pin(site_data::run(&site, &QueueAction::RetryAll));
    tokio::select! {
        () = pause.started.notified() => {}
        result = &mut retry => panic!("retry ended early: {result:?}"),
    }
    assert!(site_move::begin(&site, &to, &user).await.is_err());
    app.post(format!("/sites/{}/queue", site.public_id))
        .signed_in_as(&user)
        .json(json!({"action":"flush"}))
        .await
        .assert_invalid_messages(&[("queue", "in progress for this site")]);
    pause.resume.notify_one();
    retry.await?;
    site_move::begin(&site, &to, &user).await?;
    Ok(())
}

#[laravel::test]
async fn a_lost_queue_answer_keeps_the_move_waiting(app: Application) -> laravel::Result<()> {
    use app::actions::site_data;
    use app::services::site_data::QueueAction;

    let (user, site, to) = shop().await?;
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("site.queue.retry", sokmo_engine::FakeResponse::exit(255));
    assert!(site_data::run(&site, &QueueAction::RetryAll).await.is_err());
    assert!(site_move::begin(&site, &to, &user).await.is_err());
    Ok(())
}

#[laravel::test]
async fn maintenance_checks_again_after_connecting(app: Application) -> laravel::Result<()> {
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    let (user, site, mut to) = shop().await?;
    update!(to {
        postgres_restart_pending: true
    })
    .await?;
    let mut remote = support::FakeRemote::new();
    remote.connect_delay = Some(Duration::from_secs(1));
    let connections = remote.connections.clone();
    let runner = remote.install(&app);
    let mut restart = Box::pin(async {
        app.post(format!("/servers/{}/maintenance", to.public_id))
            .signed_in_as(&user)
            .json(json!({"operation":"restart_postgres"}))
            .await
    });
    while connections.load(Ordering::Relaxed) == 0 {
        tokio::select! {
            _ = &mut restart => panic!("restart ended before connecting"),
            () = tokio::task::yield_now() => {}
        }
    }
    site_move::begin(&site, &to, &user).await?;
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(1)).await;
    tokio::time::resume();
    restart.await.assert_invalid_messages(&[("operation", MESSAGE)]);
    assert!(runner.keys().is_empty());
    assert!(Server::find_or_fail(to.id).await?.postgres_restart_pending);
    Ok(())
}

#[laravel::test]
async fn a_personal_login_leaves_an_incoming_name_free(app: Application) -> laravel::Result<()> {
    let (user, mut site, to) = shop().await?;
    update!(site {
        user_name: "blog_reports"
    })
    .await?;
    site_move::begin(&site, &to, &user).await?;
    let team = Team::find_or_fail(site.team_id).await?;
    let mut blog = Site::factory().recycle(&team).recycle(&to).create().await?;
    update!(blog {
        user_name: "blog",
        database_role: "blog"
    })
    .await?;
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "agent.version",
        sokmo_engine::FakeResponse::ok().stdout("sokmo-agent 0.22.0 protocol 1 configured"),
    );
    let response = app
        .post(format!("/sites/{}/database/logins", blog.public_id))
        .signed_in_as(&user)
        .json(json!({"label":"Reports","access":"read"}))
        .await;
    response.assert_ok();
    assert_eq!(response.json()["user"], "blog_reports_2");
    Ok(())
}

#[laravel::test]
async fn a_setup_retry_skips_an_incoming_user_name(_app: Application) -> laravel::Result<()> {
    use app::actions::kept_databases;

    let (user, mut site, to) = shop().await?;
    update!(site { user_name: "blog2" }).await?;
    site_move::begin(&site, &to, &user).await?;
    let team = Team::find_or_fail(site.team_id).await?;
    let mut blog = Site::factory().recycle(&team).recycle(&to).create().await?;
    update!(blog {
        user_name: "blog",
        database_role: "blog_db"
    })
    .await?;
    let error = laravel::Error::msg("Unmanaged user blog");
    let remote = support::FakeRemote::new();
    assert!(kept_databases::take_next_name(&remote, &mut blog, &error, &mut Default::default()).await?);
    assert_eq!(blog.unix_user(), "blog3");
    Ok(())
}

#[laravel::test]
async fn build_settings_from_the_previous_server_are_refused(_app: Application) -> laravel::Result<()> {
    use app::actions::build_settings::{self, Changes};
    use laravel::validation::Sometimes;

    let (user, mut site, to) = shop().await?;
    let before = site.clone();
    let row = site_move::begin(&site, &to, &user).await?;
    site_move::finish(&row).await?;
    site.refresh().await?;
    let changes = Changes {
        memory_mib: Sometimes::Present(Some(4096)),
        ..Default::default()
    };
    assert!(build_settings::save(&user, &before, changes).await.is_err());
    assert_eq!(
        Site::find_or_fail(site.id).await?.build_memory_mib,
        before.build_memory_mib
    );
    Ok(())
}

#[laravel::test]
async fn long_queues_do_not_hold_up_key_revocation(app: Application) -> laravel::Result<()> {
    use app::jobs::{ServerUpkeep, SyncSiteKeys};

    let (user, mut site, to) = shop().await?;
    let mut source = Server::find_or_fail(site.server_id).await?;
    update!(source {
        agent_version: "0.14.0"
    })
    .await?;
    update!(site {
        queues: vec!["a".repeat(80)]
    })
    .await?;
    site_move::begin(&site, &to, &user).await?;
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "agent.version",
        sokmo_engine::FakeResponse::ok().stdout("sokmo-agent 0.14.0 protocol 1 configured"),
    );
    update!(site { ssh_keys_version: 1 }).await?;
    app.job(SyncSiteKeys { site_id: site.id }).await.assert_succeeded();
    assert_eq!(Site::find_or_fail(site.id).await?.ssh_keys_synced_version, 1);
    update!(site { ssh_keys_version: 2 }).await?;
    app.job(ServerUpkeep { server_id: source.id }).await.assert_succeeded();
    assert_eq!(Site::find_or_fail(site.id).await?.ssh_keys_synced_version, 2);
    let keys = runner.keys();
    assert_eq!(keys.iter().filter(|key| *key == "site.keys").count(), 2);
    assert!(!keys.iter().any(|key| key == "agent.update" || key == "agent.configure"));
    let server = Server::find_or_fail(source.id).await?;
    assert_eq!(server.required_agent().await?, (0, 17, 0));
    assert!(server.agent_update_error.is_some());
    Ok(())
}

#[laravel::test]
async fn removal_requires_the_same_app_and_database_servers(_app: Application) -> laravel::Result<()> {
    use app::actions::sites;

    let (user, mut site, to) = shop().await?;
    let queue = queue::fake();
    let asked = site.clone();
    let remove = async || sites::remove(&user, &asked, &asked.name, false, None, None, sites::Said::default()).await;
    update!(site { server_id: to.id }).await?;
    assert!(remove().await.is_err());
    update!(site {
        server_id: asked.server_id,
        database: "server",
        database_server_id: to.id
    })
    .await?;
    assert!(remove().await.is_err());
    assert!(!Site::find_or_fail(site.id).await?.removing());
    queue.assert_not_pushed::<app::jobs::RemoveSite>();
    Ok(())
}

#[laravel::test]
async fn a_held_destination_keeps_unused_php_until_the_move_ends(app: Application) -> laravel::Result<()> {
    use app::actions::php_versions;
    use app::models::{PhpChangeState, PhpLeftover, SitePhpChange};
    use app::services::jobs::Next;

    let (user, site, to) = shop().await?;
    let team = Team::find_or_fail(site.team_id).await?;
    let mut blog = Site::factory().recycle(&team).recycle(&to).create().await?;
    update!(blog {
        runtime: Runtime::Php,
        php_version: "8.3",
        binary_name: app::models::PHP_PROGRAM
    })
    .await?;
    let mut change = create!(SitePhpChange {
        site_id: blog.id,
        server_id: to.id,
        actor: "Owner",
        from_version: "8.3",
        to_version: "8.4",
        state: PhpChangeState::Failed,
        finished_at: laravel::now(),
        leftover: Some(PhpLeftover::Offered),
    })
    .await?;
    let _queue = queue::fake();
    let row = site_move::begin(&site, &to, &user).await?;
    crate::php_sites::remove(&app, &user, &blog)
        .await
        .assert_invalid_messages(&[("leftover", MESSAGE)]);
    update!(change {
        leftover: Some(PhpLeftover::Queued)
    })
    .await?;
    let remote = support::FakeRemote::new();
    assert_eq!(php_versions::advance(&remote, change.id).await?, Next::Later);
    assert!(remote.asked.lock().unwrap().is_empty());
    assert!(SitePhpChange::find_or_fail(change.id).await?.removal_job_id.is_none());

    site_move::call_off(&row, "Stay here.").await?;
    let mut slow = support::FakeRemote::new();
    let delay = std::time::Duration::from_secs(1);
    slow.connect_delay = Some(delay);
    let mut removal = Box::pin(php_versions::advance(&slow, change.id));
    while slow.connections.load(std::sync::atomic::Ordering::Relaxed) == 0 {
        tokio::select! {
            _ = &mut removal => panic!("removal ended before connecting"),
            () = tokio::task::yield_now() => {}
        }
    }
    site_move::begin(&site, &to, &user).await?;
    tokio::time::pause();
    tokio::time::advance(delay).await;
    tokio::time::resume();
    assert_eq!(removal.await?, Next::Later);
    assert!(slow.runner.keys().is_empty());
    assert!(SitePhpChange::find_or_fail(change.id).await?.removal_job_id.is_none());

    update!(change {
        leftover: Some(PhpLeftover::Removing),
        removal_job_id: laravel::str::uuid7(),
        removal_sent_at: laravel::now(),
    })
    .await?;
    remote.runner.on_key("job.status", support::backups::unknown());
    php_versions::advance(&remote, change.id).await?;
    assert_eq!(remote.runner.keys(), ["job.status"]);
    Ok(())
}

#[laravel::test]
async fn removing_a_neighbour_waits_for_the_visitor_handover(app: Application) -> laravel::Result<()> {
    use app::actions::server_visitors;
    use app::models::{VisitorAnswer, VisitorChoice, VisitorQuestion};
    use app::services::remote::Remote;

    let (user, site, to) = shop().await?;
    let queue = queue::fake();
    let team = Team::find_or_fail(site.team_id).await?;
    let blog = Site::factory().recycle(&team).recycle(&to).create().await?;
    let mut answer = create!(VisitorAnswer {
        server_id: to.id,
        question: VisitorQuestion::Domain,
        answer: VisitorChoice::Site,
        site_id: blog.id,
        applied_at: laravel::now(),
    })
    .await?;
    let row = site_move::begin(&site, &to, &user).await?;
    app.delete(format!("/sites/{}", blog.public_id))
        .signed_in_as(&user)
        .json(json!({"confirmation":blog.name,"instead":{"answer":"page"},"forget":false}))
        .await
        .assert_invalid_messages(&[("confirmation", MESSAGE)]);
    queue.assert_not_pushed::<app::jobs::RemoveSite>();

    // A worker may already have saved the replacement before the move began.
    update!(answer {
        answer: VisitorChoice::Page,
        site_id: None::<u64>,
        applied_at: None::<laravel::time::Timestamp>,
    })
    .await?;
    let remote = support::FakeRemote::new();
    let connection = remote.connect(&to).await?;
    assert!(server_visitors::replace(&connection, &to, &blog, None).await.is_err());
    assert!(remote.runner.keys().is_empty());
    site_move::finish(&row).await?;
    server_visitors::replace(&connection, &to, &blog, None).await?;
    assert!(VisitorAnswer::find_or_fail(answer.id).await?.applied_at.is_some());
    Ok(())
}

#[laravel::test]
async fn a_visitor_change_rechecks_the_move_after_connecting(app: Application) -> laravel::Result<()> {
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    let (user, site, to) = shop().await?;
    let mut remote = support::FakeRemote::new();
    remote.connect_delay = Some(Duration::from_secs(1));
    let connections = remote.connections.clone();
    let runner = remote.install(&app);
    let mut change = Box::pin(async {
        app.put(format!("/servers/{}/visitors", to.public_id))
            .signed_in_as(&user)
            .json(json!({"domain":{"answer":"page"}}))
            .await
    });
    while connections.load(Ordering::Relaxed) == 0 {
        tokio::select! {
            _ = &mut change => panic!("visitor change ended before connecting"),
            () = tokio::task::yield_now() => {}
        }
    }
    site_move::begin(&site, &to, &user).await?;
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(1)).await;
    tokio::time::resume();
    change.await.assert_invalid_messages(&[("visitors", MESSAGE)]);
    assert!(runner.keys().is_empty());
    assert!(app::models::VisitorAnswer::on(to.id).await?.is_empty());
    Ok(())
}
