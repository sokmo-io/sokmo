use crate::support;

use app::models::{Server, Site, TeamRole};
use laravel::model::update;
use laravel::testing::prelude::*;
use sokmo_engine::{FakeResponse, agent::HELPER};

fn entry(cursor: &str, unit: &str, message: &str) -> String {
    json!({
        "__CURSOR": cursor, "__REALTIME_TIMESTAMP": "1704067200000000",
        "_SYSTEMD_UNIT": unit, "MESSAGE": message
    })
    .to_string()
}

#[laravel::test]
async fn viewers_read_redacted_instance_logs_and_continue_after_the_last_entry(
    app: Application,
) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (user, team) = support::member(TeamRole::Viewer).await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    update!(site {
        workers: 2i16,
        environment: "TOKEN=secret-key\nDATABASE_URL=postgres://shop:pa%2Fss@localhost/shop"
    })
    .await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: "agent-key"
    })
    .await?;
    let units = site.target()?.worker_units();
    let url = format!("/sites/{}/logs/lines?source=worker", site.public_id);
    runner.on_script(
        "200 json",
        FakeResponse::ok()
            .stdout(entry("s=abc;i=1", &units[0], "WARN secret-key pa/ss"))
            .stdout(entry("s=abc;i=2", &units[1], "ERROR pa%2Fss")),
    );
    app.get(&url).acting_as(&user).await.assert_ok().assert_json(json!({
        "lines":[{"msg":"@1 WARN [redacted] [redacted]"},{"msg":"@2 ERROR [redacted]"}],
        "cursor":"s=abc;i=2", "missing":false
    }));
    assert_eq!(
        runner.history()[0].script,
        format!("{HELPER} journal {} worker 200 json", site.id)
    );

    runner.on_key(
        "site.journal",
        FakeResponse::ok().stdout(entry("s=abc;i=3", &units[0], "next")),
    );
    app.get(format!("{url}&lines=9999&since=s%3Dabc%3Bi%3D2"))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json_count_at("lines", 1)
        .assert_json_path("lines.0.msg", "@1 next");
    assert_eq!(
        runner.history()[1].script,
        format!("{HELPER} journal {} worker 2000 json 's=abc;i=2'", site.id)
    );
    Ok(())
}

#[laravel::test]
async fn site_logs_default_to_web_and_bound_the_redacted_tail(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (user, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let url = format!("/sites/{}/logs/lines", site.public_id);
    runner.on_script(
        "-web",
        FakeResponse::ok()
            .stdout(entry("s=a", "", "old"))
            .stdout(entry("s=b", "", &format!("x{}", "🐈".repeat(600)))),
    );
    app.get(format!("{url}?lines=1"))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json_count_at("lines", 1)
        .assert_json_path("lines.0.msg", format!("x{}", "🐈".repeat(511)));
    assert!(runner.history()[0].script.contains(&format!("{}-web", site.slug)));
    runner.on_key("site.journal", FakeResponse::ok().stdout("not-found"));
    app.get(format!("{url}?source=scheduler"))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json_path("missing", true);
    assert!(runner.history()[1].script.contains(&format!("{}-scheduler", site.slug)));
    Ok(())
}

#[laravel::test]
async fn logs_reject_guests_other_teams_and_invalid_filters_before_connecting(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (user, team) = support::member(TeamRole::Viewer).await?;
    let site = Site::factory().recycle(&team).create().await?;
    let other = Site::factory().create().await?;
    let url = format!("/sites/{}/logs/lines", site.public_id);
    app.get(&url).await.assert_redirect();
    app.get(format!("/sites/{}/logs/lines", other.public_id))
        .acting_as(&user)
        .await
        .assert_not_found();
    for query in ["source=ssh", "since=--file%3Dfoo"] {
        app.get(format!("{url}?{query}"))
            .acting_as(&user)
            .await
            .assert_status(422);
    }
    assert!(runner.keys().is_empty());
    Ok(())
}
