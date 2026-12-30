//! A new server restarts once in step 2, when the updates of Ubuntu ask for it.

use crate::support;

use app::actions::recovery;
use app::jobs::ProvisionServer;
use app::models::{ProvisionStep, Server, ServerRole, ServerStatus, StepStatus, User};
use laravel::model::update;
use laravel::testing::prelude::*;
use serde_json::Value;
use sokmo_engine::{FakeResponse, FakeRunner};

const ASKS: &str = "SOKMO_RESTART_NEW_SERVER='1'";

/// A server on its way through setup, its owner, and a remote whose step 2 restarts it.
async fn restarting(app: &Application) -> laravel::Result<(Server, User, FakeRunner)> {
    let (user, team) = support::owner().await?;
    let runner = remote(app);
    runner.on_key(
        "provision.packages",
        FakeResponse::ok()
            .stdout("[ok] Packages ready")
            .stdout("[info] This server is new, so it restarts once to use the updates.")
            .stdout("sokmo:restarting old"),
    );
    let mut server = Server::factory().recycle(&team).provisioning(0).create().await?;
    update!(server {
        console_access: true,
        ssh_public_key: Some("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFakeKeyForTests sokmo@test"),
    })
    .await?;
    Ok((server, user, runner))
}

fn remote(app: &Application) -> FakeRunner {
    let runner = support::FakeRemote::new().install(app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.7.1 protocol 1 configured"),
    );
    runner
}

fn boot(now: &str, before: &str) -> FakeResponse {
    FakeResponse::ok().stdout(format!("sokmo:boot {now} {before} running"))
}

async fn packages(server: &Server) -> laravel::Result<ProvisionStep> {
    ProvisionStep::first_where(ProvisionStep::server_id.eq(server.id) & ProvisionStep::position.eq(2))
        .await?
        .or_abort(404)
}

/// The step as the page gets it.
async fn shown(app: &Application, user: &User, server: &Server) -> Value {
    app.get(format!("/servers/{}", server.public_id))
        .acting_as(user)
        .await
        .assert_inertia()
        .prop("steps.1")
        .cloned()
        .unwrap()
}

/// What Retry does before the job starts.
async fn retry(app: &Application, server: &Server) -> laravel::Result<()> {
    let mut server = Server::find_or_fail(server.id).await?;
    assert_eq!((server.status, server.provision_step), (ServerStatus::Failed, 1));
    update!(server {
        status: ServerStatus::Provisioning
    })
    .await?;
    app.job(ProvisionServer::new(server)).await.assert_succeeded();
    Ok(())
}

#[laravel::test]
async fn a_new_server_restarts_once_and_goes_on(app: Application) -> laravel::Result<()> {
    let (server, user, runner) = restarting(&app).await?;
    runner.on_key("provision.boot", boot("new", "old"));
    app.job(ProvisionServer::new(server.clone())).await.assert_succeeded();

    let history = runner.history();
    assert_eq!(
        runner.keys()[..4],
        [
            "provision.connect",
            "provision.packages",
            "provision.boot",
            "provision.sokmo_user"
        ]
    );
    assert!(history[1].script.contains(ASKS));
    let step = packages(&server).await?;
    assert!(step.restarts && step.status == StepStatus::Ok);
    assert!(step.output.contains("[ok] The server is back"), "{}", step.output);
    assert!(!step.output.contains("sokmo:"));
    assert_eq!(Server::find_or_fail(server.id).await?.status, ServerStatus::Ready);
    assert_eq!(shown(&app, &user, &server).await["restarts"], true);
    Ok(())
}

#[laravel::test]
async fn the_page_shows_the_restart_while_it_runs(app: Application) -> laravel::Result<()> {
    let (server, user, _) = restarting(&app).await?;
    let mut fake = support::FakeRemote::new();
    fake.runner
        .on_key("provision.packages", FakeResponse::ok().stdout("sokmo:restarting old"));
    fake.runner.on_key("provision.boot", boot("new", "old"));
    let pause = fake.pause("provision.boot");
    fake.install(&app);
    let job = Box::pin(async { app.job(ProvisionServer::new(server.clone())).await });
    let look = Box::pin(async {
        pause.started.notified().await;
        // Another task saves what the engine tells.
        let mut step = shown(&app, &user, &server).await;
        for _ in 0..100 {
            if step["restarts"] == true {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            step = shown(&app, &user, &server).await;
        }
        pause.resume.notify_one();
        step
    });
    let (_, step) = tokio::join!(job, look);
    assert_eq!(
        (&step["status"], &step["restarts"]),
        (&json!("running"), &json!(true)),
        "{step}"
    );
    Ok(())
}

#[laravel::test]
async fn a_server_with_something_on_it_is_never_asked_to_restart(app: Application) -> laravel::Result<()> {
    let (mut server, user, _) = restarting(&app).await?;
    let runner = remote(&app);
    // Its owner agreed that Sokmo replaces it, so the setup goes on.
    let found = app::actions::found_programs::merged(
        &server,
        serde_json::from_value(json!([{"name":"nginx","kind":"web","running":true,"ports":[80]}]))?,
    );
    update!(server {
        found,
        role: ServerRole::Database
    })
    .await?;
    app::actions::found_programs::agree(&user, &mut server, &["nginx".into()], false).await?;
    app.job(ProvisionServer::new(server.clone())).await.assert_succeeded();
    let history = runner.history();
    assert_eq!(history[1].key, "provision.packages");
    assert!(!history[1].script.contains("SOKMO_RESTART_NEW_SERVER='1'"));
    assert!(!runner.keys().contains(&"provision.boot".to_owned()));
    let step = shown(&app, &user, &server).await;
    assert!(step.get("restarts").is_none(), "{step}");
    Ok(())
}

#[laravel::test]
async fn without_a_restart_nothing_waits(app: Application) -> laravel::Result<()> {
    let (server, _, _) = restarting(&app).await?;
    let runner = remote(&app);
    app.job(ProvisionServer::new(server.clone())).await.assert_succeeded();
    assert!(!runner.keys().contains(&"provision.boot".to_owned()));
    assert!(!packages(&server).await?.restarts);
    Ok(())
}

#[laravel::test]
async fn a_server_that_does_not_come_back_waits_for_retry(app: Application) -> laravel::Result<()> {
    for (answer, says) in [
        (
            FakeResponse::exit(255).stderr("Connection timed out"),
            "has not answered",
        ),
        (boot("old", "old"), "still runs as before"),
    ] {
        let (server, user, runner) = restarting(&app).await?;
        runner.on_key("provision.boot", answer);
        app.job(ProvisionServer::new(server.clone())).await.assert_succeeded();
        let failed = Server::find_or_fail(server.id).await?;
        assert_eq!((failed.status, failed.provision_step), (ServerStatus::Failed, 1));
        assert!(!failed.maintenance_claimed && failed.maintenance_id.is_none());
        let reason = failed.provision_error.unwrap();
        assert!(reason.contains(says) && reason.contains("Retry"), "{reason}");
        let step = shown(&app, &user, &server).await;
        assert_eq!((&step["status"], &step["restarts"]), (&json!("failed"), &json!(true)));

        // It is back. The packages do not run again, so nothing can restart it a second time.
        let runner = remote(&app);
        runner.on_key("provision.boot", boot("new", "old"));
        retry(&app, &server).await?;
        assert_eq!(runner.keys()[..2], ["provision.boot", "provision.sokmo_user"]);
        assert_eq!(Server::find_or_fail(server.id).await?.status, ServerStatus::Ready);
        assert_eq!(packages(&server).await?.status, StepStatus::Ok);
    }
    Ok(())
}

#[laravel::test]
async fn a_setup_cut_off_in_the_restart_goes_on(app: Application) -> laravel::Result<()> {
    let (mut server, _, _) = restarting(&app).await?;
    // The panel stopped while it waited for the server.
    app.job(ProvisionServer::new(server.clone())).await.assert_succeeded();
    let mut step = packages(&server).await?;
    update!(step {
        status: StepStatus::Running,
        restarts: true
    })
    .await?;
    server = Server::find_or_fail(server.id).await?;
    update!(server {
        status: ServerStatus::Provisioning,
        provision_step: 1,
        ssh_user: "root",
        maintenance_claimed: true,
        maintenance_id: Some(laravel::str::Uuid::new_v4()),
        provision_started_at: laravel::now(),
    })
    .await?;
    app.travel(186.minutes());
    assert_eq!(recovery::recover_lost_runs().await?.provisions, 1);

    let runner = remote(&app);
    runner.on_key("provision.boot", boot("new", "old"));
    retry(&app, &server).await?;
    assert_eq!(runner.keys()[..2], ["provision.boot", "provision.sokmo_user"]);
    let step = packages(&server).await?;
    assert!(step.restarts && step.status == StepStatus::Ok);
    Ok(())
}

#[laravel::test]
async fn a_machine_rebuilt_since_the_restart_gets_its_packages(app: Application) -> laravel::Result<()> {
    let (server, _, runner) = restarting(&app).await?;
    runner.on_key("provision.boot", FakeResponse::exit(255));
    app.job(ProvisionServer::new(server.clone())).await.assert_succeeded();
    let runner = remote(&app);
    runner.on_key("provision.boot", boot("other", "-"));
    retry(&app, &server).await?;
    assert_eq!(
        runner.keys()[..3],
        ["provision.boot", "provision.packages", "provision.sokmo_user"]
    );
    Ok(())
}

#[laravel::test]
async fn packages_wait_after_a_failed_access_check_on_a_rebuilt_machine(app: Application) -> laravel::Result<()> {
    let (server, user, runner) = restarting(&app).await?;
    runner.on_key("provision.boot", FakeResponse::exit(255));
    app.job(ProvisionServer::new(server.clone())).await.assert_succeeded();
    let runner = remote(&app);
    runner.on_key("provision.boot", boot("other", "-"));
    runner.on_key("provision.connect", FakeResponse::exit(1));
    let mut server = Server::find_or_fail(server.id).await?;
    update!(server { console_access: false }).await?;
    retry(&app, &server).await?;
    assert_eq!(runner.keys(), ["provision.boot", "provision.connect"]);
    assert_eq!(packages(&server).await?.status, StepStatus::Pending);
    assert_eq!(shown(&app, &user, &server).await["status"], "pending");
    Ok(())
}
