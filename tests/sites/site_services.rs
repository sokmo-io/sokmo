use app::models::{Daemon, DaemonKind, DaemonStatus};
use laravel::model::create;
use laravel::testing::prelude::*;
use sokmo_engine::FakeResponse;

use crate::support;

#[laravel::test]
async fn a_restart_saves_only_a_known_state_from_standard_output(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let kind = DaemonKind::Worker;
    let worker = create!(site.daemons() {
        kind,
        unit_name: kind.unit_name(&site.slug),
        status: DaemonStatus::Inactive,
    })
    .await?;
    let restart = async |answer| {
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key("site.restart", answer);
        app.post(format!("/sites/{}/restart", site.public_id))
            .acting_as(&owner)
            .json(json!({ "daemon": "worker" }))
            .await
    };
    restart(FakeResponse::ok().stdout("active").stderr("host name warning"))
        .await
        .assert_redirect();
    assert_eq!(Daemon::find_or_fail(worker.id).await?.status, DaemonStatus::Active);

    for answer in [
        FakeResponse::ok(),
        FakeResponse::ok().stdout("unexpected"),
        FakeResponse::ok().stdout("active").stdout("failed"),
    ] {
        restart(answer).await.assert_status(422);
        assert_eq!(Daemon::find_or_fail(worker.id).await?.status, DaemonStatus::Active);
    }

    let failed = restart(FakeResponse::exit(1).stderr("unit failed")).await;
    failed.assert_status(422);
    assert!(failed.json()["errors"]["daemon"][0].to_string().contains("unit failed"));
    Ok(())
}
