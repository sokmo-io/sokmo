mod support;

use app::models::{AuditLog, ProvisionStep, Server, ServerMetric, Site, StepStatus, TeamRole};
use laravel::testing::prelude::*;
use support::SignsIn as _;

#[laravel::test]
async fn owners_take_a_server_without_sites_off_the_panel(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().name("sg-old").await?;

    app.delete(format!("/servers/{}", server.public_id))
        .signed_in_as(&user)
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
