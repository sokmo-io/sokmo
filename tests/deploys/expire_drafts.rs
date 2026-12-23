use crate::support;

use app::actions::connect;
use app::models::{ActorType, AuditLog, ConnectToken, ProvisionStep, Server, ServerStatus, Site, User};
use laravel::model::{create, update};
use laravel::testing::prelude::*;

fn panel() -> Application {
    app::testing::configure()
        .with_env("APP_URL", "https://panel.test")
        .create()
}

async fn draft(user: &User) -> laravel::Result<Server> {
    let command = connect::draft(user, None, None, None, Default::default(), Default::default(), None).await?;
    Server::query()
        .filter(Server::public_id.eq(command.id))
        .first_or_fail()
        .await
}

#[laravel::test(app=panel)]
async fn expiry_uses_the_current_token_and_writes_one_diary_entry_per_removal(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (user, team) = support::owner().await?;
    let (other, _) = support::owner().await?;
    let old = draft(&user).await?;
    let renewed = draft(&other).await?;
    app.travel(25.hours());
    connect::expire_drafts().await?;
    app.assert_model_exists(&old).await;
    assert_eq!(draft(&other).await?.id, renewed.id);
    app.travel(1.seconds());
    connect::expire_drafts().await?;
    connect::expire_drafts().await?;
    app.assert_model_missing(&old).await;
    assert!(ConnectToken::for_server(old.id).await?.is_none());
    app.assert_model_exists(&renewed).await;

    let entries = AuditLog::query()
        .filter(AuditLog::action.eq("server.connect.expire"))
        .get()
        .await?;
    assert_eq!(entries.len(), 1);
    let entry = &entries[0];
    assert_eq!(entry.team_id, team.id);
    assert_eq!(entry.actor_type, ActorType::Sokmo);
    assert_eq!(entry.actor_name, "Sokmo");
    assert_eq!(entry.target, "new-server");
    assert_eq!(entry.result, "succeeded");
    Ok(())
}

#[laravel::test(app=panel)]
async fn expiry_and_reuse_skip_every_sign_of_machine_activity(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let reported = draft(&user).await?;
    let mut report_token = ConnectToken::for_server(reported.id).await?.unwrap();
    update!(report_token {
        report: Some(json!({"facts":{}}))
    })
    .await?;
    let used = draft(&user).await?;
    let mut used_token = ConnectToken::for_server(used.id).await?.unwrap();
    update!(used_token {
        used_at: Some(laravel::now().timestamp())
    })
    .await?;
    let mut pinned = draft(&user).await?;
    update!(pinned {
        host_key: Some("pinned")
    })
    .await?;
    let mut ready = draft(&user).await?;
    update!(ready {
        status: ServerStatus::Ready
    })
    .await?;
    let mut started = draft(&user).await?;
    update!(started { provision_step: 1 }).await?;
    let attempted = draft(&user).await?;
    create!(ProvisionStep {
        server_id: attempted.id,
        position: 0,
        key: "check",
        label: "Check",
        command: "true"
    })
    .await?;
    let hosting = draft(&user).await?;
    let site = Site::factory()
        .recycle(&team)
        .for_(Site::server, &hosting)
        .create()
        .await?;
    let unused = draft(&user).await?;
    assert_eq!(Server::query().count().await?, 8);

    app.travel(26.hours());
    connect::expire_drafts().await?;
    app.assert_model_missing(&unused).await;
    for server in [reported, used, pinned, ready, started, attempted, hosting] {
        app.assert_model_exists(&server).await;
    }
    app.assert_model_exists(&site).await;
    Ok(())
}
