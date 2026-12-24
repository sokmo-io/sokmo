use crate::support;

use crate::support::SignsIn as _;
use app::jobs::{ProvisionServer, RemoveSite, RevokeDatabaseAccess, SwitchServerAgent};
use app::models::{
    AuditLog, Deployment, DeploymentStatus, KeptDatabase, ProvisionStep, Release, Server, ServerMetric, ServerRole,
    ServerStatus, SetupStatus, Site, SiteDatabase, StepStatus, Team, TeamRole,
};
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use serde_json::json;
use sokmo_engine::FakeResponse;

#[laravel::test]
async fn owners_take_a_server_without_sites_off_the_panel(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().name("sg-old").await?;

    for wrong in [json!({}), json!({"confirmation": "SG-old"})] {
        app.delete(format!("/servers/{}", server.public_id))
            .signed_in_as(&user)
            .json(wrong)
            .await
            .assert_invalid(&["confirmation"]);
    }
    assert!(Server::find(server.id).await?.is_some());
    app.delete(format!("/servers/{}", server.public_id))
        .signed_in_as(&user)
        .json(json!({"confirmation": "sg-old"}))
        .await
        .assert_redirect_to("/servers");

    assert!(Server::find(server.id).await?.is_none());
    assert!(
        AuditLog::query()
            .filter(AuditLog::action.eq("server.delete") & AuditLog::target.eq("sg-old"))
            .exists()
            .await?
    );
    assert_eq!(
        ProvisionStep::query()
            .filter(ProvisionStep::server_id.eq(server.id))
            .count()
            .await?,
        0
    );
    assert_eq!(
        ServerMetric::query()
            .filter(ServerMetric::server_id.eq(server.id))
            .count()
            .await?,
        0
    );

    Ok(())
}

#[laravel::test]
async fn a_draft_goes_without_its_name(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let mut draft = Server::factory().recycle(&team).create().await?;
    update!(draft {
        status: ServerStatus::Waiting
    })
    .await?;
    app.delete(format!("/servers/{}", draft.public_id))
        .signed_in_as(&user)
        .await
        .assert_redirect_to("/servers");
    app.assert_model_missing(&draft).await;
    Ok(())
}

#[laravel::test]
async fn a_server_with_sites_or_mid_setup_stays(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 0).await?;
    let busy = Server::find_or_fail(site.server_id).await?;

    app.delete(format!("/servers/{}", busy.public_id))
        .signed_in_as(&user)
        .from(&format!("/servers/{}", busy.public_id))
        .await
        .assert_redirect_back_with_errors(&["server"]);
    assert!(Server::find(busy.id).await?.is_some());
    assert!(Site::find(site.id).await?.is_some());

    let setting_up = Server::factory().recycle(&team).create().await?;
    laravel::model::create!(ProvisionStep {
        server_id: setting_up.id,
        position: 1i16,
        key: "connect",
        label: "Connect over SSH",
        command: "connect",
        status: StepStatus::Running,
    })
    .await?;
    app.delete(format!("/servers/{}", setting_up.public_id))
        .signed_in_as(&user)
        .from(&format!("/servers/{}", setting_up.public_id))
        .await
        .assert_redirect_back_with_errors(&["server"]);
    assert!(Server::find(setting_up.id).await?.is_some());

    Ok(())
}

/// Between two steps, and before the first one, no step runs.
#[laravel::test]
async fn a_server_that_a_setup_or_a_move_has_taken_stays_between_two_steps(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    for moves in [false, true] {
        let mut server = Server::factory().recycle(&team).create().name("web-9").await?;
        let long_ago = laravel::now().minus(4.hours());
        if moves {
            update!(server {
                switching_agent: true,
                agent_switch_started_at: &long_ago
            })
            .await?;
        } else {
            update!(server {
                status: ServerStatus::Provisioning,
                provision_started_at: &long_ago
            })
            .await?;
        }
        update!(server {
            maintenance_id: Some(laravel::str::uuid7()),
            maintenance_claimed: true,
        })
        .await?;
        let remove = async || {
            app.delete(format!("/servers/{}", server.public_id))
                .signed_in_as(&user)
                .json(json!({"confirmation": "web-9"}))
                .await
        };
        let refused = remove().await;
        refused.assert_invalid(&["server"]);
        assert!(refused.text().contains("Sokmo is setting this server up right now."));
        app.assert_model_exists(&server).await;

        // Its worker died, and the recovery gives the server free.
        app::actions::recovery::recover_lost_runs().await?;
        remove().await.assert_redirect_to("/servers");
        app.assert_model_missing(&server).await;
    }
    Ok(())
}

#[laravel::test]
async fn a_setup_that_only_waits_goes_with_its_server(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let remote = support::FakeRemote::new();
    let connections = remote.connections.clone();
    remote.install(&app);
    let (user, team) = support::owner().await?;
    for moves in [false, true] {
        let mut server = Server::factory().recycle(&team).create().name("web-9").await?;
        if moves {
            update!(server { switching_agent: true }).await?;
        } else {
            update!(server {
                status: ServerStatus::Provisioning
            })
            .await?;
        }
        update!(server {
            maintenance_id: Some(laravel::str::uuid7())
        })
        .await?;
        app.delete(format!("/servers/{}", server.public_id))
            .signed_in_as(&user)
            .json(json!({"confirmation": "web-9"}))
            .await
            .assert_redirect_to("/servers");
        app.assert_model_missing(&server).await;
        // A worker that took the job in this moment finds no server.
        if moves {
            app.job(SwitchServerAgent::new(server)).await;
        } else {
            app.job(ProvisionServer::new(server)).await;
        }
    }
    assert_eq!(connections.load(std::sync::atomic::Ordering::Relaxed), 0);
    assert_eq!(ProvisionStep::query().count().await?, 0);
    Ok(())
}

#[laravel::test]
async fn deployers_and_other_teams_cannot_remove_a_server(app: Application) -> laravel::Result<()> {
    let (deployer, team) = support::member(TeamRole::Deployer).await?;
    let server = Server::factory().recycle(&team).create().await?;
    app.delete(format!("/servers/{}", server.public_id))
        .signed_in_as(&deployer)
        .await
        .assert_forbidden();

    let (stranger, _) = support::owner().await?;
    let response = app
        .delete(format!("/servers/{}", server.public_id))
        .signed_in_as(&stranger)
        .await;
    assert!(matches!(response.status().as_u16(), 403 | 404), "{}", response.status());
    assert!(Server::find(server.id).await?.is_some());

    Ok(())
}

async fn stop_answering(server: &Server) -> laravel::Result<()> {
    update!(Server::query().filter(Server::id.eq(server.id)) {
        metrics_failures: 3,
        metrics_failed_at: laravel::now(),
    })
    .await?;
    Ok(())
}

async fn database_server(team: &Team) -> laravel::Result<Server> {
    Server::factory()
        .recycle(team)
        .create()
        .role(ServerRole::Database)
        .name("db-1")
        .await
}

async fn use_database(site: &mut Site, host: &Server) -> laravel::Result<()> {
    update!(site {
        database: "server",
        database_server_id: Some(host.id),
        database_network: Some("private"),
    })
    .await?;
    Ok(())
}

async fn answer_again(server: &Server) -> laravel::Result<()> {
    update!(Server::query().filter(Server::id.eq(server.id)) {
        metrics_failures: 0,
        metrics_failed_at: None::<laravel::time::Timestamp>,
    })
    .await?;
    Ok(())
}

async fn diary(action: &str) -> laravel::Result<Vec<(String, String, Option<serde_json::Value>)>> {
    Ok(AuditLog::query()
        .filter(AuditLog::action.eq(action))
        .order_by(AuditLog::id)
        .get()
        .await?
        .into_iter()
        .map(|entry| (entry.target, entry.result, entry.meta))
        .collect())
}

#[laravel::test]
async fn an_unreachable_server_goes_with_its_sites_after_its_name_is_typed(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let remote = support::FakeRemote::new();
    let connections = remote.connections.clone();
    remote.install(&app);
    let (admin, team) = support::member(TeamRole::Admin).await?;
    let (mut site, releases) = support::site_with_releases(&team, 2).await?;
    let host = database_server(&team).await?;
    use_database(&mut site, &host).await?;
    let gone = Server::find_or_fail(site.server_id).await?;
    let other = Site::factory()
        .recycle(&team)
        .create()
        .server_id(gone.id)
        .port(9100)
        .await?;
    let run = Deployment::factory()
        .recycle(&team)
        .create()
        .site_id(site.id)
        .release_id(releases[0].id)
        .status(DeploymentStatus::Failed)
        .await?;
    let path = format!("/servers/{}", gone.public_id);

    // Reachable servers keep their sites, even with the right name.
    app.delete(&path)
        .signed_in_as(&admin)
        .json(json!({"confirmation": gone.name}))
        .await
        .assert_status(422)
        .assert_invalid(&["server"]);

    stop_answering(&gone).await?;
    for body in [json!({}), json!({"confirmation": "web"})] {
        app.delete(&path)
            .signed_in_as(&admin)
            .json(body)
            .await
            .assert_status(422)
            .assert_invalid(&["confirmation"]);
    }
    assert!(Server::find(gone.id).await?.is_some());

    app.delete(&path)
        .signed_in_as(&admin)
        .json(json!({"confirmation": gone.name, "logins": [{"site": site.public_id, "domain": site.domain, "server": "db-1"}]}))
        .await
        .assert_redirect_to("/servers");
    app.assert_model_missing(&gone).await;
    app.assert_model_missing(&site).await;
    app.assert_model_missing(&other).await;
    app.assert_model_missing(&run).await;
    assert_eq!(Release::query().filter(Release::site_id.eq(site.id)).count().await?, 0);
    assert_eq!(connections.load(std::sync::atomic::Ordering::Relaxed), 0);
    assert_eq!(
        diary("server.delete").await?,
        [(
            gone.name.clone(),
            "succeeded".into(),
            Some(json!({"panel_only": true, "sites": 2}))
        )]
    );
    assert_eq!(diary("site.delete").await?.len(), 2);
    // The database server still answers, so the site's access there is closed.
    queue.assert_pushed_times::<RevokeDatabaseAccess>(1);
    queue.assert_pushed_where::<RevokeDatabaseAccess>(|job| job.server_id == host.id && job.domain == site.domain);
    app.get("/audit")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("entries.0.meta.sites", 2)
        .equals("entries.0.meta.panel_only", true);
    Ok(())
}

#[laravel::test]
async fn sites_that_keep_their_database_on_an_unreachable_server_go_first(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let host = database_server(&team).await?;
    let mut names = Vec::new();
    for _ in 0..5 {
        let (mut site, _) = support::site_with_releases(&team, 0).await?;
        use_database(&mut site, &host).await?;
        names.push(site.domain);
    }
    names.sort();
    stop_answering(&host).await?;
    let response = app
        .delete(format!("/servers/{}", host.public_id))
        .signed_in_as(&owner)
        .json(json!({"confirmation": host.name}))
        .await;
    response.assert_status(422).assert_invalid(&["server"]);
    let message = format!("db-1 holds the database of {} and 2 others.", names[..3].join(", "));
    assert!(response.text().contains(&message), "{}", response.text());
    app.assert_model_exists(&host).await;
    Ok(())
}

#[laravel::test]
async fn running_work_keeps_an_unreachable_server(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (mut site, releases) = support::site_with_releases(&team, 1).await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    stop_answering(&server).await?;
    let path = format!("/servers/{}", server.public_id);
    let refused = async || {
        app.delete(&path)
            .signed_in_as(&owner)
            .json(json!({"confirmation": server.name}))
            .await
            .assert_status(422)
            .assert_invalid(&["server"]);
        Ok::<_, laravel::Error>(())
    };

    update!(site {
        setup_status: SetupStatus::Running
    })
    .await?;
    refused().await?;
    update!(site {
        setup_status: SetupStatus::Ok,
        removing_at: laravel::now()
    })
    .await?;
    refused().await?;
    update!(site {
        removing_at: None::<laravel::time::Timestamp>,
        environment_pending_at: laravel::now()
    })
    .await?;
    refused().await?;
    update!(site {
        environment_pending_at: None::<laravel::time::Timestamp>,
        database_revoking_at: laravel::now()
    })
    .await?;
    refused().await?;
    update!(site {
        database_revoking_at: None::<laravel::time::Timestamp>
    })
    .await?;
    let mut run = Deployment::factory()
        .recycle(&team)
        .create()
        .site_id(site.id)
        .release_id(releases[0].id)
        .await?;
    for status in [DeploymentStatus::Queued, DeploymentStatus::Running] {
        update!(run { status }).await?;
        refused().await?;
    }
    update!(run {
        status: DeploymentStatus::Failed
    })
    .await?;
    update!(server { switching_agent: true }).await?;
    app.delete(&path)
        .signed_in_as(&owner)
        .json(json!({"confirmation": server.name}))
        .await
        .assert_invalid(&["server"]);
    update!(server { switching_agent: false }).await?;
    app.delete(&path)
        .signed_in_as(&owner)
        .json(json!({"confirmation": server.name}))
        .await
        .assert_redirect_to("/servers");
    app.assert_model_missing(&server).await;
    Ok(())
}

#[laravel::test]
async fn one_site_leaves_a_dead_app_server_without_a_job(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let remote = support::FakeRemote::new();
    let connections = remote.connections.clone();
    remote.install(&app);
    let (owner, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let server = Server::find_or_fail(site.server_id).await?;
    stop_answering(&server).await?;
    let path = format!("/sites/{}", site.public_id);

    app.get(&path)
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("site.server_unreachable", true);
    app.delete(&path)
        .signed_in_as(&owner)
        .json(json!({"confirmation": site.name, "drop_database": true, "forget": true}))
        .await
        .assert_status(422)
        .assert_invalid(&["drop_database"]);
    app.delete(&path)
        .signed_in_as(&owner)
        .json(json!({"confirmation": site.name, "forget": true}))
        .await
        .assert_redirect_to("/sites");
    app.assert_model_missing(&site).await;
    app.assert_model_exists(&server).await;
    queue.assert_not_pushed::<RemoveSite>();
    queue.assert_not_pushed::<RevokeDatabaseAccess>();
    assert_eq!(connections.load(std::sync::atomic::Ordering::Relaxed), 0);
    assert_eq!(
        diary("site.delete").await?,
        [(
            site.domain.clone(),
            "succeeded".into(),
            Some(json!({"panel_only": true}))
        )]
    );
    Ok(())
}

#[laravel::test]
async fn a_site_goes_only_the_way_that_the_dialog_said(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server { ssh_user: "sokmo" }).await?;
    let path = format!("/sites/{}", site.public_id);
    let refused = async |body: serde_json::Value, words: &str| -> laravel::Result<()> {
        let response = app.delete(&path).signed_in_as(&owner).json(body).await;
        response.assert_status(422).assert_invalid(&["forget"]);
        assert!(response.text().contains(words), "{}", response.text());
        assert!(!Site::find_or_fail(site.id).await?.removing());
        queue.assert_not_pushed::<RemoveSite>();
        Ok(())
    };

    // The dialog said that Sokmo only forgets the site, and the server answers again.
    let words = format!("{} answers again, so this would delete the files too.", server.name);
    refused(json!({"confirmation": site.name, "forget": true}), &words).await?;

    // The dialog said that everything is deleted, and the server stopped answering.
    stop_answering(&server).await?;
    let words = format!("{} does not answer now, so the files would stay there.", server.name);
    for body in [
        json!({"confirmation": site.name, "forget": false}),
        json!({"confirmation": site.name, "forget": false, "drop_database": true}),
    ] {
        refused(body, &words).await?;
    }

    // A page from before the update cannot say what its dialog said, whether the server answers or not. It
    // shows only what is wrong with the name.
    for answers in [false, true] {
        if answers {
            answer_again(&server).await?;
        }
        let response = app
            .delete(&path)
            .signed_in_as(&owner)
            .json(json!({"confirmation": site.name}))
            .await;
        response.assert_status(422).assert_invalid(&["confirmation"]);
        assert!(response.text().contains("Reload"), "{}", response.text());
        assert!(!Site::find_or_fail(site.id).await?.removing());
        queue.assert_not_pushed::<RemoveSite>();
    }

    app.delete(&path)
        .signed_in_as(&owner)
        .json(json!({"confirmation": site.name, "forget": false}))
        .await
        .assert_redirect_to(&path);
    queue.assert_pushed_times::<RemoveSite>(1);
    Ok(())
}

#[laravel::test]
async fn the_page_lists_the_logins_that_a_removal_closes(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 0).await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        host_key: "ssh-ed25519 AAAAexample",
        host_key_fingerprint: "SHA256:example"
    })
    .await?;
    let host = database_server(&team).await?;
    let silent = Server::factory()
        .recycle(&team)
        .create()
        .role(ServerRole::Database)
        .name("db-2")
        .await?;
    stop_answering(&silent).await?;
    use_database(&mut site, &host).await?;
    // One more on the same database server, one on a silent one, and one with its database at home.
    for (port, on) in [(9100, Some(&host)), (9101, Some(&silent)), (9102, None)] {
        let mut other = Site::factory()
            .recycle(&team)
            .create()
            .server_id(server.id)
            .port(port)
            .await?;
        if let Some(on) = on {
            use_database(&mut other, on).await?;
        }
    }
    let path = format!("/servers/{}", server.public_id);
    let listed = async || {
        let page = app.get(format!("{path}/settings")).acting_as(&owner).await;
        page.assert_ok();
        page.assert_inertia().prop("logins_elsewhere").cloned()
    };
    // Its sites have to go first while it answers, so there is nothing to say.
    assert_eq!(listed().await, Some(json!([])));

    stop_answering(&server).await?;
    let said = listed().await.unwrap();
    app.delete(&path)
        .signed_in_as(&owner)
        .json(json!({"confirmation": server.name, "logins": said}))
        .await
        .assert_redirect_to("/servers");
    queue.assert_pushed_times::<RevokeDatabaseAccess>(2);
    let said = said.as_array().unwrap();
    assert_eq!(said.len(), 2);
    for login in said {
        queue.assert_pushed_where::<RevokeDatabaseAccess>(|job| {
            login["domain"] == json!(job.domain) && login["server"] == json!(job.server)
        });
    }
    Ok(())
}

#[laravel::test]
async fn a_login_is_closed_only_when_the_dialog_named_it(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 0).await?;
    let server = Server::find_or_fail(site.server_id).await?;
    let host = database_server(&team).await?;
    use_database(&mut site, &host).await?;
    let (site_path, server_path) = (
        format!("/sites/{}", site.public_id),
        format!("/servers/{}", server.public_id),
    );
    let ask = async |path: &str, body: serde_json::Value| app.delete(path).signed_in_as(&owner).json(body).await;

    // Both are silent while the dialog opens, so it names no login. Then the database server answers again.
    stop_answering(&server).await?;
    stop_answering(&host).await?;
    answer_again(&host).await?;
    let words = format!("the database login of {} there", site.domain);
    let named = json!([{"site": site.public_id, "domain": site.domain, "server": "db-1"}]);
    let elsewhere = json!([{"site": site.public_id, "domain": site.domain, "server": "db-2"}]);
    for (path, body, field) in [
        (
            &site_path,
            json!({"confirmation": site.name, "forget": true, "logins": []}),
            "logins",
        ),
        (
            &site_path,
            json!({"confirmation": site.name, "forget": true, "logins": elsewhere}),
            "logins",
        ),
        (
            &server_path,
            json!({"confirmation": server.name, "logins": []}),
            "logins",
        ),
        (
            &server_path,
            json!({"confirmation": server.name, "logins": elsewhere}),
            "logins",
        ),
    ] {
        let response = ask(path, body).await;
        response.assert_status(422).assert_invalid(&[field]);
        assert!(response.text().contains(&words), "{}", response.text());
    }
    // A page from before the update shows only what is wrong with the name.
    for (path, body) in [
        (&site_path, json!({"confirmation": site.name, "forget": true})),
        (&server_path, json!({"confirmation": server.name})),
    ] {
        let response = ask(path, body).await;
        response.assert_status(422).assert_invalid(&["confirmation"]);
        assert!(response.text().contains("Reload"), "{}", response.text());
    }
    app.assert_model_exists(&site).await;
    app.assert_model_exists(&server).await;
    queue.assert_not_pushed::<RevokeDatabaseAccess>();

    ask(
        &site_path,
        json!({"confirmation": site.name, "forget": true, "logins": named}),
    )
    .await
    .assert_redirect_to("/sites");
    queue.assert_pushed_times::<RevokeDatabaseAccess>(1);
    Ok(())
}

/// The dialog of the server stayed open while somebody deleted a site and made it again.
#[laravel::test]
async fn a_new_site_with_the_old_domain_is_not_the_one_that_the_dialog_named(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 0).await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        host_key: "ssh-ed25519 AAAAexample",
        host_key_fingerprint: "SHA256:example"
    })
    .await?;
    let host = database_server(&team).await?;
    use_database(&mut site, &host).await?;
    stop_answering(&server).await?;
    let path = format!("/servers/{}", server.public_id);
    let listed = async || {
        let page = app.get(format!("{path}/settings")).acting_as(&owner).await;
        page.assert_ok();
        page.assert_inertia().prop("logins_elsewhere").cloned()
    };
    let named = listed().await;

    let domain = site.domain.clone();
    site.delete().await?;
    let mut again = Site::factory()
        .recycle(&team)
        .create()
        .server_id(server.id)
        .domain(&domain)
        .await?;
    use_database(&mut again, &host).await?;
    let ask = async |logins: Option<serde_json::Value>| {
        app.delete(&path)
            .signed_in_as(&owner)
            .json(json!({"confirmation": server.name, "logins": logins}))
            .await
    };
    ask(named).await.assert_status(422).assert_invalid(&["logins"]);
    app.assert_model_exists(&again).await;
    queue.assert_not_pushed::<RevokeDatabaseAccess>();

    ask(listed().await).await.assert_redirect_to("/servers");
    queue.assert_pushed_times::<RevokeDatabaseAccess>(1);
    Ok(())
}

/// The app server answers all the time. Its database server was silent while the dialog was open.
#[laravel::test]
async fn deleting_a_site_closes_only_a_login_that_the_dialog_named(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 0).await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server { ssh_user: "sokmo" }).await?;
    let host = database_server(&team).await?;
    use_database(&mut site, &host).await?;
    let path = format!("/sites/{}", site.public_id);
    let ask = async |body: serde_json::Value| app.delete(&path).signed_in_as(&owner).json(body).await;

    for (body, field) in [
        (
            json!({"confirmation": site.name, "forget": false, "logins": []}),
            "logins",
        ),
        // A page from before the update shows only what is wrong with the name.
        (json!({"confirmation": site.name, "forget": false}), "confirmation"),
    ] {
        ask(body).await.assert_status(422).assert_invalid(&[field]);
        assert!(!Site::find_or_fail(site.id).await?.removing());
    }
    queue.assert_not_pushed::<RemoveSite>();

    // Nothing is closed while it is still silent.
    stop_answering(&host).await?;
    ask(json!({"confirmation": site.name, "forget": false, "logins": []}))
        .await
        .assert_redirect_to(&path);
    queue.assert_pushed_times::<RemoveSite>(1);
    Ok(())
}

#[laravel::test]
async fn fewer_logins_than_the_dialog_named_need_no_second_look(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 0).await?;
    let server = Server::find_or_fail(site.server_id).await?;
    let host = database_server(&team).await?;
    use_database(&mut site, &host).await?;
    stop_answering(&server).await?;
    stop_answering(&host).await?;
    app.delete(format!("/servers/{}", server.public_id))
        .signed_in_as(&owner)
        .json(json!({"confirmation": server.name, "logins": [{"site": site.public_id, "domain": site.domain, "server": "db-1"}]}))
        .await
        .assert_redirect_to("/servers");
    queue.assert_not_pushed::<RevokeDatabaseAccess>();
    Ok(())
}

#[laravel::test]
async fn a_database_that_outlives_a_forgotten_site_is_remembered(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    // With its server or alone, while the database server answers or not, and with its database at home.
    for (whole_server, elsewhere, host_answers) in [
        (true, true, true),
        (true, true, false),
        (false, true, true),
        (false, true, false),
        (false, false, true),
    ] {
        let (mut site, _) = support::site_with_releases(&team, 0).await?;
        let server = Server::find_or_fail(site.server_id).await?;
        let mut host = database_server(&team).await?;
        update!(host {
            host_key: "ssh-ed25519 AAAAexample",
            host_key_fingerprint: "SHA256:example"
        })
        .await?;
        if elsewhere {
            use_database(&mut site, &host).await?;
        }
        let name = site.database_name();
        create!(SiteDatabase {
            site: &site,
            name: &name,
            username: &name
        })
        .await?;
        // One whose setup never made a database leaves none.
        let mut empty = Site::factory()
            .recycle(&team)
            .create()
            .server_id(server.id)
            .port(9100)
            .await?;
        use_database(&mut empty, &host).await?;
        stop_answering(&server).await?;
        if !host_answers {
            stop_answering(&host).await?;
        }
        let logins: Vec<_> = [&site, &empty]
            .iter()
            .map(|site| json!({"site": site.public_id, "domain": site.domain, "server": "db-1"}))
            .collect();
        let (path, name_typed) = if whole_server {
            (format!("/servers/{}", server.public_id), &server.name)
        } else {
            (format!("/sites/{}", site.public_id), &site.name)
        };
        app.delete(path)
            .signed_in_as(&owner)
            .json(json!({"confirmation": name_typed, "forget": true, "logins": logins}))
            .await
            .assert_redirect();
        app.assert_model_missing(&site).await;
        let kept = KeptDatabase::query().get().await?;
        let kept: Vec<_> = kept
            .iter()
            .map(|kept| (kept.server_id, kept.name.clone(), kept.domain.clone()))
            .collect();
        let keeper = if elsewhere { host.id } else { server.id };
        assert_eq!(
            kept,
            [(keeper, name, site.domain.clone())],
            "{whole_server} {elsewhere} {host_answers}"
        );
        if host_answers && elsewhere {
            app.get(format!("/servers/{}/databases", host.public_id))
                .acting_as(&owner)
                .await
                .assert_ok()
                .assert_inertia()
                .equals("kept_databases.0.domain", site.domain.clone());
        }
        KeptDatabase::query().delete().await?;
        if !whole_server {
            empty.delete().await?;
            server.delete().await?;
        }
        host.delete().await?;
    }
    Ok(())
}

#[laravel::test]
async fn one_site_is_removed_without_its_dead_database_server(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.9.0 protocol 1 configured"),
    );
    let (owner, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    let keys = app::services::ssh_keys::generate("sokmo@test")?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: &keys.private_key
    })
    .await?;
    let host = database_server(&team).await?;
    use_database(&mut site, &host).await?;
    stop_answering(&host).await?;
    let path = format!("/sites/{}", site.public_id);

    app.delete(&path)
        .signed_in_as(&owner)
        .json(json!({"confirmation": site.name, "drop_database": true, "forget": false}))
        .await
        .assert_status(422)
        .assert_invalid(&["drop_database"]);
    app.delete(&path)
        .signed_in_as(&owner)
        .json(json!({"confirmation": site.name, "forget": false}))
        .await
        .assert_redirect_to(&path);
    let removal_id = Site::find_or_fail(site.id).await?.removal_id.unwrap();
    Box::pin(
        app.job(RemoveSite {
            site_id: site.id,
            removal_id,
        })
        .into_future(),
    )
    .await
    .assert_succeeded();
    assert_eq!(runner.keys(), ["agent.version", "site.remove"]);
    app.assert_model_missing(&site).await;
    let entry = diary("site.delete").await?.pop().unwrap();
    assert_eq!(entry.2, Some(json!({"database": "left", "drop_database": false})));
    Ok(())
}

#[laravel::test]
async fn closing_database_access_is_recorded_either_way(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let host = database_server(&team).await?;
    let (site, _) = support::site_with_releases(&team, 0).await?;
    let job = RevokeDatabaseAccess {
        team_id: team.id,
        server_id: host.id,
        server: host.name.clone(),
        domain: site.domain.clone(),
        database: site.database_identity(),
    };
    let runner = support::FakeRemote::new().install(&app);
    app.job(job.clone()).await.assert_succeeded();
    assert_eq!(runner.keys(), ["database.revoke"]);
    let request = String::from_utf8(runner.history()[0].stdin.clone().unwrap()).unwrap();
    assert!(request.contains("\"drop_database\":false"), "{request}");

    support::FakeRemote::new().refusing("ssh: timed out").install(&app);
    app.job(job.clone()).attempt(5).await.assert_failed();
    job.clone().failed(&laravel::Error::msg("ssh: timed out")).await?;
    let results: Vec<_> = diary("database.revoke")
        .await?
        .into_iter()
        .map(|entry| entry.1)
        .collect();
    assert_eq!(results, ["succeeded", "failed"]);

    host.delete().await?;
    app.job(job).await.assert_succeeded();
    assert_eq!(diary("database.revoke").await?.len(), 2);
    Ok(())
}

#[laravel::test(app = support::unavailable_queue)]
async fn a_dead_queue_does_not_keep_the_server(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 0).await?;
    let host = database_server(&team).await?;
    use_database(&mut site, &host).await?;
    let server = Server::find_or_fail(site.server_id).await?;
    stop_answering(&server).await?;
    app.delete(format!("/servers/{}", server.public_id))
        .signed_in_as(&owner)
        .json(json!({"confirmation": server.name, "logins": [{"site": site.public_id, "domain": site.domain, "server": "db-1"}]}))
        .await
        .assert_redirect_to("/servers");
    app.assert_model_missing(&site).await;
    assert_eq!(diary("database.revoke").await?[0].1, "failed");
    Ok(())
}
