use app::actions::{after_restore, recovery};
use app::jobs::TuneServer;
use app::models::{
    AccessToken, Server, ServerTuning, ServerTuningSite, SetupStatus, Site, TokenScope, TunedState, TuningDirection,
    TuningState, User,
};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use laravel::{db, queue};

use crate::support::{self, SignsIn as _};

#[test]
fn saved_name_of_a_direction_can_be_new() {
    let direction: TuningDirection = serde_json::from_value(json!("other")).unwrap();
    assert_eq!(json!(direction), "unknown");
}

#[test]
fn saved_name_of_a_tuning_can_be_new() {
    let state: TuningState = serde_json::from_value(json!("pausing")).unwrap();
    assert_eq!(json!(state), "unknown");
}

#[test]
fn saved_name_of_a_site_in_a_tuning_can_be_new() {
    let state: TunedState = serde_json::from_value(json!("verifying")).unwrap();
    assert_eq!(json!(state), "unknown");
}

#[test]
fn the_choice_for_an_agent_still_has_only_two_names() {
    for choice in ["unknown", "other"] {
        assert!(serde_json::from_value::<sokmo_mcp::ApplyTuning>(json!({"server_id": 1, "choice": choice})).is_err());
    }
}

async fn start(server: &Server) -> laravel::Result<ServerTuning> {
    create!(ServerTuning {
        server_id: server.id,
        direction: TuningDirection::Use,
        actor: "Ada",
    })
    .await
}

async fn saved(run: &ServerTuning) -> laravel::Result<Vec<(String, String)>> {
    let id = run.id.cast_signed();
    db::query!(
        "SELECT r::text, s::text FROM server_tunings r JOIN server_tuning_sites s ON s.tuning_id = r.id
         WHERE r.id = {id} ORDER BY s.id"
    )
    .select_as()
    .await
}

async fn shown(app: &Application, owner: &User, server: &Server, field: &str) -> laravel::Result<()> {
    let path = format!("/servers/{}/tuning", server.public_id);
    app.get(&path)
        .acting_as(owner)
        .await
        .assert_ok()
        .assert_inertia()
        .equals(&format!("tuning.run.{field}"), "unknown")
        .equals("tuning.run.unfinished", true);
    app.post(&path)
        .signed_in_as(owner)
        .json(json!({"direction":"use","sites":[laravel::str::uuid()]}))
        .await
        .assert_invalid_messages(&[("tuning", "Sokmo is already changing the sites of this server.")]);

    let token = AccessToken::issue(owner, "reader", TokenScope::Read).await?;
    let run = last_run(app, server, &token.plain_text).await;
    assert_eq!(
        run.pointer(&format!("/{}", field.replace('.', "/"))),
        Some(&json!("unknown"))
    );
    // One that may not see the site with the new name still hears that nothing goes on.
    let shop = Site::query().filter(Site::server_id.eq(server.id)).order_by(Site::id);
    let mut limited = AccessToken::issue(owner, "shop", TokenScope::Read).await?;
    limited.token.limit_to_sites(&[shop.first_or_fail().await?.id]).await?;
    let run = last_run(app, server, &limited.plain_text).await;
    assert_eq!(
        (&run["state"], run["sites"].as_array().map(Vec::len)),
        (&json!("unknown"), Some(1))
    );
    Ok(())
}

async fn last_run(app: &Application, server: &Server, token: &str) -> serde_json::Value {
    let answer = app
        .post("/mcp")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-06-18")
        .token(token)
        .body(
            json!({
                "jsonrpc":"2.0", "id":1, "method":"tools/call",
                "params":{"name":"server_tuning","arguments":{"server_id":server.id}},
            })
            .to_string(),
        )
        .await;
    answer.json()["result"]["structuredContent"]["last_run"].clone()
}

async fn new_name(run: &ServerTuning, field: &str) -> laravel::Result<()> {
    let id = run.id.cast_signed();
    match field {
        "direction" => {
            db::query!("UPDATE server_tunings SET direction = 'other' WHERE id = {id}")
                .update()
                .await?
        }
        "state" => {
            db::query!("UPDATE server_tunings SET state = 'pausing' WHERE id = {id}")
                .update()
                .await?
        }
        _ => {
            db::query!("UPDATE server_tuning_sites SET state = 'verifying' WHERE tuning_id = {id} AND name = 'blog'")
                .update()
                .await?
        }
    };
    Ok(())
}

#[laravel::test]
async fn a_new_direction_is_not_a_choice_on_the_page(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    for direction in ["unknown", "other"] {
        app.post(format!("/servers/{}/tuning", server.public_id))
            .signed_in_as(&owner)
            .json(json!({"direction":direction, "sites":[laravel::str::uuid()]}))
            .await
            .assert_invalid(&["direction"]);
    }
    assert!(!ServerTuning::query().exists().await?);
    Ok(())
}

#[laravel::test]
async fn a_new_name_keeps_the_whole_run_and_only_that_run(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    let (owner, team) = support::owner().await?;
    let mut runs = Vec::new();
    let mut held = Vec::new();
    for field in ["direction", "state", "sites.1.state"] {
        let mut server = Server::factory().recycle(&team).create().await?;
        update!(server {
            host_key: "ssh-ed25519 AAAAexample"
        })
        .await?;
        let run = start(&server).await?;
        for name in ["shop", "blog"] {
            let mut site = Site::factory()
                .recycle(&team)
                .for_(Site::server, &server)
                .create()
                .await?;
            let writing = name == "blog";
            if writing {
                update!(site {
                    environment_pending_at: laravel::now().minus(4.hours()),
                    environment_claimed: true,
                })
                .await?;
                held.push(site.id);
            }
            create!(ServerTuningSite {
                tuning_id: run.id,
                site_id: Some(site.id),
                name,
                to_tell: true,
                state: if writing {
                    TunedState::Checking
                } else {
                    TunedState::Waiting
                },
                write_tried: writing,
                holds_site: writing,
            })
            .await?;
        }
        new_name(&run, field).await?;
        runs.push((saved(&run).await?, run, server, field));
    }
    let other = Server::factory().recycle(&team).create().await?;
    let next = start(&other).await?;
    let mut lost = Site::factory()
        .recycle(&team)
        .for_(Site::server, &runs[0].2)
        .create()
        .await?;
    update!(lost {
        setup_status: SetupStatus::Running,
        setup_started_at: laravel::now().minus(4.hours()),
    })
    .await?;

    assert_eq!(recovery::recover_lost_runs().await?.setups, 1);
    queue.assert_pushed_times::<TuneServer>(1);
    queue.assert_pushed_where::<TuneServer>(|job| job.tuning_id == next.id);
    for (before, run, server, field) in &runs {
        app.job(TuneServer { tuning_id: run.id }).await.assert_succeeded();
        shown(&app, &owner, server, field).await?;
        assert_eq!(&saved(run).await?, before);
    }
    assert!(runner.keys().is_empty());

    for id in &held {
        let site = Site::find_or_fail(*id).await?;
        assert!(site.environment_pending_at.is_some() && site.environment_claimed);
    }

    // Work from before a copy of the panel may never run again, whatever its name.
    after_restore::close_unfinished().await?;
    for (_, run, _, _) in runs {
        let run = ServerTuning::find_or_fail(run.id).await?;
        assert!(run.finished_at.is_some() && run.state == TuningState::Stopped);
    }
    for id in held {
        assert!(Site::find_or_fail(id).await?.environment_pending_at.is_none());
    }
    assert!(ServerTuning::find_or_fail(next.id).await?.finished_at.is_some());
    Ok(())
}
