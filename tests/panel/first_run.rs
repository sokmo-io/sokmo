//! The way to a first live deploy: every step's state, who sees what, and putting it away.

use crate::support;

use app::models::{
    ConnectToken, Deployment, DeploymentStatus, Droplet, DropletState, Release, Server, ServerRole, ServerStatus,
    SetupStatus, Site, SiteStatus, StorageConnection, StorageKeys, Team, TeamRole, User,
};
use app::notifications::{Channel, ChannelKind, ChannelSecrets};
use laravel::db;
use laravel::model::{create, joined, update};
use laravel::testing::prelude::*;
use serde_json::Value;

const STEPS: [&str; 7] = [
    "security",
    "server",
    "github",
    "site",
    "deploy",
    "notifications",
    "storage",
];

async fn first_run(app: &Application, user: &User, path: &str) -> Value {
    app.get(path)
        .acting_as(user)
        .await
        .assert_ok()
        .assert_inertia()
        .prop("first_run")
        .cloned()
        .unwrap()
}

fn step<'a>(run: &'a Value, key: &str) -> &'a Value {
    run["steps"]
        .as_array()
        .and_then(|steps| steps.iter().find(|step| step["key"] == key))
        .unwrap_or_else(|| panic!("no {key} step in {run}"))
}

/// The states in order, and the next step.
fn states(run: &Value) -> (Vec<&str>, Option<&str>) {
    let steps = run["steps"].as_array().unwrap();
    (
        steps.iter().map(|step| step["state"].as_str().unwrap()).collect(),
        run["next"].as_str(),
    )
}

async fn secure(user: &mut User) -> laravel::Result<()> {
    update!(user {
        two_factor_secret: "JBSWY3DPEHPK3PXP".to_owned(),
        two_factor_confirmed_at: laravel::now(),
    })
    .await
}

/// A site that was created and has no release yet.
async fn new_site(team: &Team, server: &Server, setup: SetupStatus) -> laravel::Result<Site> {
    Site::factory()
        .recycle(team)
        .recycle(server)
        .create()
        .status(SiteStatus::Waiting)
        .setup_status(setup)
        .await
}

async fn deploy(team: &Team, site: &Site, status: DeploymentStatus) -> laravel::Result<Deployment> {
    let release = Release::factory().for_(Release::site, site).create().await?;
    Deployment::factory()
        .recycle(team)
        .recycle(site)
        .recycle(&release)
        .create()
        .status(status)
        .await
}

#[laravel::test]
async fn a_new_owner_goes_from_an_empty_team_to_a_live_deploy(app: Application) -> laravel::Result<()> {
    let (mut owner, team) = support::owner().await?;

    let run = first_run(&app, &owner, "/").await;
    let keys: Vec<_> = run["steps"].as_array().unwrap().iter().map(|s| &s["key"]).collect();
    assert_eq!(keys, STEPS);
    assert_eq!(
        states(&run),
        (
            vec!["todo", "todo", "todo", "blocked", "blocked", "todo", "todo"],
            Some("security")
        )
    );
    assert_eq!(run["hidden"], false);
    assert!(run.get("managers").is_none());
    assert_eq!(step(&run, "server")["href"], "/servers/create");
    assert_eq!(step(&run, "storage")["optional"], true);
    assert_eq!(step(&run, "deploy")["optional"], false);

    secure(&mut owner).await?;
    assert_eq!(first_run(&app, &owner, "/").await["next"], "server");

    let mut server = Server::factory()
        .recycle(&team)
        .provisioning(3)
        .create()
        .name("web-1")
        .await?;
    let run = first_run(&app, &owner, "/").await;
    assert_eq!(step(&run, "server")["state"], "running");
    assert_eq!(step(&run, "server")["name"], "web-1");
    assert_eq!(step(&run, "server")["href"], format!("/servers/{}", server.public_id));
    assert_eq!(
        run["next"], "github",
        "GitHub can be connected while the server is set up"
    );

    let github = support::github_app(&team).await?;
    assert_eq!(first_run(&app, &owner, "/").await["next"], "site");

    let mut site = new_site(&team, &server, SetupStatus::Pending).await?;
    assert_eq!(
        states(&first_run(&app, &owner, "/").await),
        (
            vec!["done", "running", "done", "running", "blocked", "todo", "todo"],
            None
        )
    );

    update!(server {
        status: ServerStatus::Ready
    })
    .await?;
    update!(site {
        setup_status: SetupStatus::Ok
    })
    .await?;
    let run = first_run(&app, &owner, "/").await;
    assert_eq!(
        states(&run),
        (
            vec!["done", "done", "done", "done", "todo", "todo", "todo"],
            Some("deploy")
        )
    );
    assert_eq!(step(&run, "deploy")["href"], format!("/sites/{}", site.public_id));

    let mut deployment = deploy(&team, &site, DeploymentStatus::Running).await?;
    let run = first_run(&app, &owner, "/").await;
    assert_eq!(step(&run, "deploy")["state"], "running");
    assert_eq!(
        step(&run, "deploy")["href"],
        format!("/deployments/{}", deployment.public_id)
    );
    assert!(run["next"].is_null());

    update!(deployment {
        status: DeploymentStatus::Succeeded
    })
    .await?;
    assert!(first_run(&app, &owner, "/").await.is_null());

    // The site goes, and GitHub with it: the steps that are left to do come back.
    site.delete().await?;
    github.delete().await?;
    let run = first_run(&app, &owner, "/").await;
    assert_eq!(step(&run, "server")["state"], "done");
    assert_eq!(run["next"], "github");
    Ok(())
}

#[laravel::test]
async fn a_removal_that_closed_the_database_login_leaves_setup_open(app: Application) -> laravel::Result<()> {
    let (mut owner, team) = support::owner().await?;
    secure(&mut owner).await?;
    support::github_app(&team).await?;
    let server = Server::factory()
        .recycle(&team)
        .create()
        .status(ServerStatus::Ready)
        .await?;
    let host = Server::factory()
        .recycle(&team)
        .create()
        .role(ServerRole::Database)
        .await?;
    let mut site = new_site(&team, &server, SetupStatus::Ok).await?;
    update!(site {
        database: "server",
        database_server_id: Some(host.id),
        removal_error: "Removal stopped.",
    })
    .await?;
    let href = format!("/sites/{}", site.public_id);
    for unsure in [false, true] {
        if unsure {
            deploy(&team, &site, DeploymentStatus::Failed).await?;
            update!(site {
                database_network: Some("private"),
                database_login_unsure: true
            })
            .await?;
        }
        let run = first_run(&app, &owner, "/").await;
        assert_eq!(run["next"], "site");
        assert_eq!(step(&run, "site")["state"], "todo");
        assert_eq!(step(&run, "site")["started"], true);
        assert_eq!(step(&run, "site")["href"], href);
        assert_eq!(step(&run, "deploy")["state"], "blocked");
        app.get(&href)
            .acting_as(&owner)
            .await
            .assert_inertia()
            .equals("site.set_up", false);
    }

    update!(site {
        database_login_unsure: false
    })
    .await?;
    let run = first_run(&app, &owner, "/").await;
    assert_eq!(step(&run, "site")["state"], "done");
    assert_eq!(run["next"], "deploy");

    // Its server has begun to remove it, so it cannot become the first site any more.
    update!(site {
        removal_begun: Some(true)
    })
    .await?;
    let run = first_run(&app, &owner, "/").await;
    assert_eq!(step(&run, "site")["state"], "todo");
    assert_eq!(step(&run, "site")["started"], false);
    assert_eq!(step(&run, "deploy")["state"], "blocked");
    Ok(())
}

#[laravel::test]
async fn the_first_deploy_follows_a_ready_site_even_when_a_newer_one_lost_its_login(
    app: Application,
) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    support::github_app(&team).await?;
    let server = Server::factory()
        .recycle(&team)
        .create()
        .status(ServerStatus::Ready)
        .await?;
    let ready = new_site(&team, &server, SetupStatus::Ok).await?;
    let mut newer = new_site(&team, &server, SetupStatus::Ok).await?;
    let host = Server::factory()
        .recycle(&team)
        .create()
        .role(ServerRole::Database)
        .await?;
    update!(newer {
        database: "server",
        database_server_id: Some(host.id)
    })
    .await?;

    let run = first_run(&app, &owner, "/").await;
    assert_eq!(step(&run, "deploy")["state"], "todo");
    assert_eq!(step(&run, "deploy")["href"], format!("/sites/{}", ready.public_id));
    Ok(())
}

#[laravel::test]
async fn failed_steps_are_next_and_link_to_the_fix(app: Application) -> laravel::Result<()> {
    let (mut owner, team) = support::owner().await?;
    secure(&mut owner).await?;
    support::github_app(&team).await?;
    let mut server = Server::factory()
        .recycle(&team)
        .create()
        .status(ServerStatus::Failed)
        .await?;
    let run = first_run(&app, &owner, "/").await;
    assert_eq!(step(&run, "server")["state"], "failed");
    assert_eq!(step(&run, "server")["href"], format!("/servers/{}", server.public_id));
    assert_eq!(step(&run, "site")["state"], "blocked");
    assert_eq!(run["next"], "server");

    update!(server {
        status: ServerStatus::Ready,
        metrics_failures: 2,
        metrics_failed_at: laravel::now(),
    })
    .await?;
    let run = first_run(&app, &owner, "/").await;
    assert_eq!(step(&run, "server")["state"], "failed", "a server that does not answer");

    update!(server {
        metrics_failures: 0,
        metrics_failed_at: None::<laravel::time::Timestamp>,
    })
    .await?;
    let mut site = new_site(&team, &server, SetupStatus::Failed).await?;
    let run = first_run(&app, &owner, "/").await;
    assert_eq!(step(&run, "site")["state"], "failed");
    assert_eq!(step(&run, "site")["href"], format!("/sites/{}", site.public_id));
    assert_eq!(run["next"], "site");

    update!(site {
        setup_status: SetupStatus::Ok
    })
    .await?;
    for status in [DeploymentStatus::Failed, DeploymentStatus::RolledBack] {
        let deployment = deploy(&team, &site, status).await?;
        let run = first_run(&app, &owner, "/").await;
        assert_eq!(step(&run, "deploy")["state"], "failed");
        assert_eq!(
            step(&run, "deploy")["href"],
            format!("/deployments/{}", deployment.public_id)
        );
        assert_eq!(run["next"], "deploy");
    }
    Ok(())
}

#[laravel::test]
async fn a_server_that_waits_says_whether_a_person_or_sokmo_goes_on(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let server = Server::factory()
        .recycle(&team)
        .create()
        .status(ServerStatus::Waiting)
        .await?;
    let run = first_run(&app, &owner, "/").await;
    assert_eq!(step(&run, "server")["state"], "todo");
    assert_eq!(step(&run, "server")["started"], true);
    assert_eq!(step(&run, "server")["href"], format!("/servers/{}", server.public_id));

    let mut droplet = create!(Droplet {
        team_id: team.id,
        server_id: server.id,
        attempt: laravel::str::uuid(),
        state: DropletState::Created,
        region: "sgp1",
        region_name: "Singapore",
        size: "s-1vcpu-2gb",
        image: "ubuntu-24-04-x64",
        price_monthly: "12",
    })
    .await?;
    let run = first_run(&app, &owner, "/").await;
    assert_eq!(step(&run, "server")["state"], "running");

    let mut token = create!(ConnectToken {
        team_id: team.id,
        user_id: owner.id,
        server_id: server.id,
        token_hash: "a".repeat(64),
        use_hostname: false,
        expires_at: laravel::now().plus(1.hours()),
    })
    .await?;
    let run = first_run(&app, &owner, "/").await;
    assert_eq!(step(&run, "server")["state"], "running");
    update!(token {
        report: Some(json!({}))
    })
    .await?;
    let run = first_run(&app, &owner, "/").await;
    assert_eq!(
        step(&run, "server")["state"],
        "todo",
        "it reported and asks for a confirmation"
    );

    update!(droplet {
        state: DropletState::Failed
    })
    .await?;
    let run = first_run(&app, &owner, "/").await;
    assert_eq!(step(&run, "server")["state"], "failed");
    Ok(())
}

#[laravel::test]
async fn a_database_server_or_an_app_that_is_not_installed_does_not_count(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    Server::factory()
        .recycle(&team)
        .create()
        .role(ServerRole::Database)
        .await?;
    let mut github = support::github_app(&team).await?;
    update!(github {
        installation_id: None::<u64>
    })
    .await?;

    let run = first_run(&app, &owner, "/").await;
    assert_eq!(step(&run, "server")["state"], "todo");
    assert_eq!(step(&run, "server")["href"], "/servers/create");
    assert_eq!(step(&run, "github")["state"], "todo");
    assert_eq!(step(&run, "github")["started"], true);
    Ok(())
}

#[laravel::test]
async fn an_inbox_is_no_way_to_get_alerts_without_a_mail_server(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    create!(Channel {
        team_id: team.id,
        kind: ChannelKind::Email,
        name: "Inbox",
        target: "ops@example.com",
        secrets: (ChannelSecrets::Email {
            address: "ops@example.com".to_owned()
        }),
        events: Vec::<app::notifications::EventType>::new(),
    })
    .await?;
    let run = first_run(&app, &owner, "/").await;
    assert_eq!(step(&run, "notifications")["state"], "todo");
    Ok(())
}

#[laravel::test]
async fn optional_steps_are_done_with_a_channel_and_a_bucket(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    create!(Channel {
        team_id: team.id,
        kind: ChannelKind::Slack,
        name: "Alerts",
        target: "hooks.slack.com/…",
        secrets: (ChannelSecrets::Slack {
            url: "https://hooks.slack.com/services/T/B/x".to_owned()
        }),
        events: Vec::<app::notifications::EventType>::new(),
    })
    .await?;
    let mut bucket = create!(StorageConnection {
        team_id: team.id,
        name: "Backups",
        endpoint: "https://s3.example.com",
        region: "auto",
        bucket: "backups",
        keys: (StorageKeys {
            access_key: "key".to_owned(),
            secret_key: "secret".to_owned(),
        }),
    })
    .await?;
    let run = first_run(&app, &owner, "/").await;
    assert_eq!(step(&run, "notifications")["state"], "done");
    assert_eq!(step(&run, "storage")["state"], "done");
    assert_eq!(run["next"], "security");

    update!(bucket {
        test_error: "Access denied"
    })
    .await?;
    let run = first_run(&app, &owner, "/").await;
    assert_eq!(step(&run, "storage")["state"], "failed");
    assert_eq!(run["next"], "security");
    Ok(())
}

#[laravel::test]
async fn members_see_who_can_do_what_their_role_cannot(app: Application) -> laravel::Result<()> {
    let (mut owner, team) = support::owner().await?;
    update!(owner { name: "Dana Reyes" }).await?;
    for (role, name) in [(TeamRole::Admin, "Alex Kim"), (TeamRole::Deployer, "Robin Lee")] {
        let member = User::factory().create().current_team(&team).name(name).await?;
        member
            .teams()
            .attach((&team, joined!(app::models::Membership { role })))
            .await?;
    }

    for role in [TeamRole::Deployer, TeamRole::Viewer] {
        let mut member = User::factory().create().current_team(&team).await?;
        member
            .teams()
            .attach((&team, joined!(app::models::Membership { role })))
            .await?;
        secure(&mut member).await?;

        let run = first_run(&app, &member, "/").await;
        assert_eq!(run["managers"], json!(["Dana Reyes", "Alex Kim"]));
        assert_eq!(run["next"], "server");
        assert_eq!(run["steps"].as_array().unwrap().len(), 5, "no optional steps");
        for key in ["server", "github", "site"] {
            assert_eq!(step(&run, key)["allowed"], false);
            assert!(step(&run, key).get("href").is_none());
        }
        assert_eq!(step(&run, "security")["allowed"], true);
        assert_eq!(step(&run, "deploy")["allowed"], role == TeamRole::Deployer);
    }

    let server = Server::factory().recycle(&team).provisioning(2).create().await?;
    let viewer = User::factory().create().current_team(&team).await?;
    viewer
        .teams()
        .attach((&team, joined!(app::models::Membership { role: TeamRole::Viewer })))
        .await?;
    let run = first_run(&app, &viewer, "/").await;
    assert_eq!(
        step(&run, "server")["href"],
        format!("/servers/{}", server.public_id),
        "everyone may watch the setup"
    );
    Ok(())
}

#[laravel::test]
async fn another_teams_records_do_not_count(app: Application) -> laravel::Result<()> {
    let (owner, _) = support::owner().await?;
    let (other, team) = support::owner().await?;
    support::github_app(&team).await?;
    let server = Server::factory().recycle(&team).create().await?;
    let site = new_site(&team, &server, SetupStatus::Ok).await?;
    deploy(&team, &site, DeploymentStatus::Succeeded).await?;

    assert!(first_run(&app, &other, "/").await.is_null());
    let run = first_run(&app, &owner, "/").await;
    assert_eq!(
        states(&run).0,
        ["todo", "todo", "todo", "blocked", "blocked", "todo", "todo"]
    );
    Ok(())
}

#[laravel::test]
async fn a_team_with_a_live_site_never_sees_it(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let mut site = new_site(&team, &server, SetupStatus::Ok).await?;
    deploy(&team, &site, DeploymentStatus::Succeeded).await?;
    deploy(&team, &site, DeploymentStatus::Failed).await?;
    new_site(&team, &server, SetupStatus::Failed).await?;

    for status in [SiteStatus::Up, SiteStatus::Down, SiteStatus::Deploying] {
        update!(site { status }).await?;
        assert!(first_run(&app, &owner, "/").await.is_null());
    }
    Ok(())
}

#[laravel::test]
async fn it_is_hidden_for_one_person_in_one_team_and_comes_back(app: Application) -> laravel::Result<()> {
    let (mut owner, team) = support::owner().await?;
    let second = User::factory().create().current_team(&team).await?;
    second
        .teams()
        .attach((&team, joined!(app::models::Membership { role: TeamRole::Admin })))
        .await?;
    let other_team = Team::factory().create().await?;
    owner
        .teams()
        .attach((&other_team, joined!(app::models::Membership { role: TeamRole::Owner })))
        .await?;

    app.put("/first-run")
        .json(json!({"hidden": true}))
        .await
        .assert_status(401);
    app.put("/first-run")
        .acting_as(&owner)
        .json(json!({"hidden": true}))
        .await
        .assert_redirect();

    let run = first_run(&app, &owner, "/sites").await;
    assert_eq!(run["hidden"], true);
    assert_eq!(run["next"], "security", "the empty pages still name the next step");
    assert_eq!(first_run(&app, &second, "/").await["hidden"], false);
    update!(owner {
        current_team: &other_team
    })
    .await?;
    assert_eq!(first_run(&app, &owner, "/").await["hidden"], false);

    update!(owner { current_team: &team }).await?;
    app.put("/first-run")
        .acting_as(&owner)
        .json(json!({"hidden": false}))
        .await
        .assert_redirect();
    assert_eq!(first_run(&app, &owner, "/").await["hidden"], false);
    Ok(())
}

#[laravel::test]
async fn it_costs_one_query_and_none_once_a_site_is_up(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let reads = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = std::sync::Arc::clone(&reads);
    db::listen(move |query| {
        if query.sql.contains("github_registered") || query.sql.contains("users.name FROM team_user") {
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    });
    first_run(&app, &owner, "/").await;
    assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 1);

    support::site_with_releases(&team, 1).await?;
    first_run(&app, &owner, "/").await;
    assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 1);
    Ok(())
}

#[laravel::test]
async fn a_closed_server_only_counts_for_a_site_already_on_it(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let panel = Server::factory()
        .recycle(&team)
        .create()
        .runs_panel(true)
        .allow_new_sites(false)
        .await?;
    let run = first_run(&app, &owner, "/").await;
    assert_eq!(step(&run, "server")["state"], "todo");
    assert_eq!(step(&run, "server")["href"], "/servers/create");

    new_site(&team, &panel, SetupStatus::Pending).await?;
    let run = first_run(&app, &owner, "/").await;
    assert_eq!(step(&run, "server")["state"], "done");
    assert_eq!(step(&run, "server")["id"], json!(panel.public_id));
    Ok(())
}
