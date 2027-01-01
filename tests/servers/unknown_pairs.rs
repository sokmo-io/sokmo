use crate::server_pairs::World;
use crate::support::{FakeRemote, owner};
use app::actions::{after_restore, databases, server_pairs, server_removal};
use app::jobs::ConnectServerPair;
use app::models::{Opening, PairNetwork, PairProblem, PairState, Project, Server, ServerPair, ServerRole, Site, Team};
use app::services::remote::Remote;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use laravel::{db, queue};
use sokmo_engine::FakeResponse;

#[test]
fn saved_state_can_be_new() {
    let state: PairState = serde_json::from_value(json!("verifying")).unwrap();
    assert_eq!(json!(state), "unknown");
}

#[test]
fn saved_network_can_be_new() {
    let network: PairNetwork = serde_json::from_value(json!("tunnel")).unwrap();
    assert_eq!(json!(network), "unknown");
}

#[test]
fn saved_problem_can_be_new() {
    let problem: PairProblem = serde_json::from_value(json!("timeout")).unwrap();
    assert_eq!(json!(problem), "unknown");
}

async fn pair(team: &Team, name: &str) -> laravel::Result<(ServerPair, Server, Server)> {
    let web = Server::factory()
        .recycle(team)
        .create()
        .role(ServerRole::App)
        .name(name)
        .await?;
    let data = Server::factory()
        .recycle(team)
        .create()
        .role(ServerRole::Database)
        .name(format!("{name}-db"))
        .await?;
    let pair = create!(ServerPair {
        team_id: team.id,
        attempt: laravel::str::uuid(),
        app_server_id: web.id,
        database_server_id: data.id,
        database_kind: "postgresql",
        database_version: "18",
    })
    .await?;
    Ok((pair, web, data))
}

async fn save(pair: &ServerPair, [state, network, problem]: [&str; 3]) -> laravel::Result<()> {
    let id = pair.id.cast_signed();
    db::query!("UPDATE server_pairs SET state = {state}, network = {network}, problem = {problem} WHERE id = {id}")
        .update()
        .await?;
    Ok(())
}

async fn unchanged(app: &Application, pair: &ServerPair, [state, network, problem]: [&str; 3]) {
    app.assert_database_has(
        "server_pairs",
        json!({"id":pair.id, "state":state, "network":network, "problem":problem}),
    )
    .await;
}

#[laravel::test]
async fn both_pages_open_and_only_the_known_pair_is_suggested(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = owner().await?;
    let project = Project::resolve(team.id, None).await?;
    let url = format!("/projects/{}", project.public_id);
    let mut rows = Vec::new();
    for (field, names) in [
        ("state", ["verifying", "private", "server"]),
        ("network", ["connected", "tunnel", "server"]),
        ("problem", ["connected", "encrypted", "timeout"]),
    ] {
        let (pair, _, data) = pair(&team, field).await?;
        save(&pair, names).await?;
        rows.push((pair, data, field, names));
    }
    let (mut known, _, database) = pair(&team, "working").await?;
    update!(known {
        state: PairState::Connected,
        network: Some(PairNetwork::Private),
    })
    .await?;

    let response = app.get("/sites/create").acting_as(&user).await;
    let create = response.assert_ok().assert_inertia();
    let response = app.get(&url).acting_as(&user).await;
    let show = response.assert_ok().assert_inertia();
    let servers = create.prop("servers").unwrap().as_array().unwrap();
    let links = show.prop("links").unwrap().as_array().unwrap();
    for (index, (pair, data, field, names)) in rows.iter().enumerate() {
        let web = servers.iter().find(|row| row["name"] == *field).unwrap();
        assert!(web.get("database_server_id").is_none());
        show.equals(&format!("making.{index}.{field}"), "unknown")
            .equals(&format!("making.{index}.can_test_again"), false);
        let link = links
            .iter()
            .find(|link| link["database_server_id"] == json!(data.public_id))
            .unwrap();
        assert_eq!(link["state"], "unknown");
        assert!(link["network"].is_null() && link.get("test_again").is_none());
        app.post(format!("/server-pairs/{}/connection", pair.public_id))
            .acting_as(&user)
            .from(&url)
            .await
            .assert_redirect_to(&url);
        unchanged(&app, pair, *names).await;
    }
    queue.assert_not_pushed::<ConnectServerPair>();
    create.equals("servers.3.database_server_id", database.public_id.to_string());
    show.equals("making.3.state", "connected")
        .equals("links.3.state", "ready");
    Ok(())
}

const UNFAMILIAR: [[&str; 3]; 3] = [
    ["verifying", "private", "server"],
    ["making", "tunnel", "server"],
    ["testing", "encrypted", "timeout"],
];

#[laravel::test]
async fn only_known_pairs_are_tested_in_both_teams(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let runner = FakeRemote::new().install(&app);
    let (user, team) = owner().await?;
    let (_, other) = owner().await?;
    let mut held = Vec::new();
    for (index, names) in UNFAMILIAR.into_iter().enumerate() {
        let (pair, web, _) = pair(&team, &format!("web-{index}")).await?;
        save(&pair, names).await?;
        server_pairs::server_ready(web.id).await;
        app.job(ConnectServerPair { pair_id: pair.id }).await.assert_succeeded();
        unchanged(&app, &pair, names).await;
        held.push((pair, names));
    }
    assert!(runner.keys().is_empty());
    let (one, ..) = pair(&team, "one").await?;
    let (two, ..) = pair(&other, "two").await?;
    server_pairs::follow_up().await?;
    queue.assert_pushed_times::<ConnectServerPair>(2);
    for pair in [one, two] {
        queue.assert_pushed_where::<ConnectServerPair>(|job| job.pair_id == pair.id);
        app.job(ConnectServerPair { pair_id: pair.id }).await.assert_succeeded();
        assert_eq!(ServerPair::find_or_fail(pair.id).await?.state, PairState::Connected);
    }
    after_restore::close_unfinished().await?;
    for (pair, names) in held {
        // Work from before a copy of the panel may never run again, whatever its other names.
        let saved = ServerPair::find_or_fail(pair.id).await?;
        assert!(saved.state == PairState::Unknown || saved.state == PairState::Failed);
        let failed = ["failed", names[1], names[2]];
        if names[0] != "verifying" {
            save(&pair, failed).await?;
            server_pairs::retry(&user, &ServerPair::find_or_fail(pair.id).await?).await?;
            unchanged(&app, &pair, failed).await;
        }
    }
    queue.assert_pushed_times::<ConnectServerPair>(2);
    Ok(())
}

async fn opening(pair: &mut ServerPair) -> laravel::Result<()> {
    update!(pair {
        opening: Some(db::Json(Opening {
            source: [192, 0, 2, 1].into(),
            address: [192, 0, 2, 2].into(),
            public: true,
        })),
        tested_at: Some(laravel::now().timestamp()),
    })
    .await
}

#[laravel::test]
async fn an_unfamiliar_program_only_closes_the_opening_after_the_claim_expires(
    app: Application,
) -> laravel::Result<()> {
    let (_, team) = owner().await?;
    let (mut pair, _, data) = pair(&team, "web").await?;
    crate::support::upgrading_mysql(data.id).await?;
    opening(&mut pair).await?;
    update!(pair {
        database_kind: "mysql",
        database_version: "9.7",
        state: PairState::Testing,
        claimed_until: Some(laravel::now().minus(1.minute()).timestamp()),
    })
    .await?;

    let runner = FakeRemote::new().install(&app);
    app.job(ConnectServerPair { pair_id: pair.id }).await.assert_succeeded();
    assert_eq!(runner.keys(), ["database.close"]);
    let left = ServerPair::find_or_fail(pair.id).await?;
    assert!(left.opening.is_none() && left.claimed_until.is_none());
    assert_eq!(left.state, PairState::Testing);
    Ok(())
}

#[laravel::test]
async fn the_worker_only_closes_the_recorded_opening_and_tries_again_if_it_has_to(
    app: Application,
) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, team) = owner().await?;
    let remote = FakeRemote::new();
    remote.runner.on_key("database.close", FakeResponse::exit(1));
    let failed = remote.install(&app);
    let mut pairs = Vec::new();
    for (index, names) in UNFAMILIAR.into_iter().enumerate() {
        let (mut pair, ..) = pair(&team, &format!("web-{index}")).await?;
        opening(&mut pair).await?;
        save(&pair, names).await?;
        pairs.push((pair, names));
    }
    server_pairs::follow_up().await?;
    for (pair, names) in &pairs {
        queue.assert_pushed_where::<ConnectServerPair>(|job| job.pair_id == pair.id);
        app.job(ConnectServerPair { pair_id: pair.id }).await.assert_succeeded();
        unchanged(&app, pair, *names).await;
        let left = ServerPair::find_or_fail(pair.id).await?;
        assert!(left.opening.is_some() && left.claimed_until.is_none());
    }
    assert_eq!(failed.keys(), ["database.close"; 3]);

    app.travel(1.minute());
    let runner = FakeRemote::new().install(&app);
    for (pair, names) in pairs {
        app.job(ConnectServerPair { pair_id: pair.id }).await.assert_succeeded();
        unchanged(&app, &pair, names).await;
        let closed = ServerPair::find_or_fail(pair.id).await?;
        assert!(closed.opening.is_none() && closed.claimed_until.is_none());
    }
    assert_eq!(runner.keys(), ["database.close"; 3]);
    for command in runner.history() {
        let request: serde_json::Value = serde_json::from_slice(command.stdin.as_ref().unwrap())?;
        assert_eq!(
            request,
            json!({
                "operation":"close", "source":"192.0.2.1", "address":"192.0.2.2", "kind":"postgresql", "public":true,
            })
        );
    }
    Ok(())
}

#[laravel::test]
async fn removal_still_waits_only_for_the_claim_or_a_recent_opening(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    app.freeze_time();
    let (user, team) = owner().await?;
    let (mut closing, web, data) = pair(&team, "web").await?;
    opening(&mut closing).await?;
    save(&closing, UNFAMILIAR[0]).await?;
    let (mut busy, other, database) = pair(&team, "other").await?;
    update!(busy {
        claimed_until: Some(laravel::now().timestamp().plus(server_pairs::CLAIM_MINUTES.minutes())),
    })
    .await?;
    save(&busy, UNFAMILIAR[2]).await?;
    assert!(
        server_removal::remove(&user, &web, Some(&web.name), None)
            .await
            .is_err()
    );
    assert!(
        server_removal::remove(&user, &database, Some(&database.name), None)
            .await
            .is_err()
    );
    app.travel(10.minutes());
    server_removal::remove(&user, &web, Some(&web.name), None).await?;
    app.travel(2.minutes());
    server_removal::remove(&user, &database, Some(&database.name), None).await?;
    for id in [closing.id, busy.id] {
        assert!(ServerPair::find(id).await?.is_none());
    }
    for id in [data.id, other.id] {
        assert!(Server::find(id).await?.is_some());
    }
    Ok(())
}

#[laravel::test]
async fn site_setup_needs_its_own_proof_for_an_unfamiliar_pair(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let world = World::new("postgresql", "18", [None; 2]).await?;
    let pair = ServerPair::of(world.web.id).await?.unwrap();
    let mut web = world.web.clone();
    let connection = world.remote.connect(&web).await?;
    let certificate = "-----BEGIN CERTIFICATE-----\nU29rbW8=\n-----END CERTIFICATE-----\n";
    world
        .remote
        .data
        .runner
        .on_key("database.grant", FakeResponse::ok().stdout(certificate));
    for names in [["connected", "tunnel", "server"], ["connected", "private", "timeout"]] {
        save(&pair, names).await?;
        let mut site = Site::factory()
            .recycle(&world.team)
            .recycle(&world.web)
            .create()
            .await?;
        update!(site {
            server_id: web.id,
            database: "server",
            database_kind: "postgresql",
            database_server_id: Some(world.data.id),
        })
        .await?;
        Box::pin(databases::create(&world.remote, &mut web, &connection, &mut site)).await?;
        assert_eq!(site.database_network.as_deref(), Some("public"));
        unchanged(&app, &pair, names).await;
    }
    let keys = world.remote.app.runner.keys();
    assert_eq!(keys.iter().filter(|key| *key == "network.addresses").count(), 2);
    let project = Project::find_or_fail(web.project_id).await?;
    app.get(format!("/projects/{}", project.public_id))
        .acting_as(&world.user)
        .await
        .assert_inertia()
        .equals("making.0.problem", "unknown")
        .equals("links.0.network", "public");
    app.get("/sites/create")
        .acting_as(&world.user)
        .await
        .assert_inertia()
        // Its sites use that server, so a new one may too. The setup looks for a way of its own.
        .equals("servers.0.database_server_id", world.data.public_id.to_string());
    Ok(())
}
