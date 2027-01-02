use app::actions::server_builds;
use app::models::{BuildState, Server, Site, SiteBuild, User};
use app::services::jobs::Next;
use laravel::model::update;
use laravel::testing::prelude::*;
use laravel::{db, queue};

use crate::server_builds::{
    FIRST, answer, code, deploy_of, github, lines, now, on_agent, props, queued, server_that_builds, shop, team,
};
use crate::support::SignsIn as _;

#[laravel::test]
async fn removal_waits_for_the_build_of_a_site_that_moved_and_keeps_its_log(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = team().await?;
    let mut site = shop(&team).await?;
    let server = Server::find_or_fail(site.server_id).await?;
    let build = queued(&site, FIRST).await?;
    let next = shop(&team).await?;
    on_agent(next.server_id, "0.19.0").await?;
    update!(site {
        server_id: next.server_id
    })
    .await?;

    let remove = async || {
        app.delete(format!("/servers/{}", server.public_id))
            .signed_in_as(&owner)
            .json(json!({ "confirmation": server.name }))
            .await
    };
    let stays = async |state| -> laravel::Result<()> {
        assert_eq!(SiteBuild::find_or_fail(build.id).await?.state, state);
        let refused = remove().await;
        refused.assert_invalid(&["server"]);
        let message = format!(
            "{} still builds {}. Wait for it to end, then remove the server.",
            server.name, site.domain
        );
        assert!(refused.text().contains(&message), "{}", refused.text());
        app.assert_model_exists(&server).await;
        Ok(())
    };
    stays(BuildState::Waiting).await?;
    // A state that only a newer panel knows is no end either.
    let id = build.id.cast_signed();
    db::query!("UPDATE site_builds SET state = 'dreaming' WHERE id = {id}")
        .update()
        .await?;
    stays(BuildState::Unknown).await?;
    db::query!("UPDATE site_builds SET state = 'waiting' WHERE id = {id}")
        .update()
        .await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    code(&http);
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Ask);
    stays(BuildState::Running).await?;

    let printed = lines(9, &[("getting_code", "90 files")]);
    now(&remote.runner, [("build.log", printed)]);
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Ask);

    let failed = json!({
        "problem": "memory_limit",
        "build": { "steps": [{ "step": "getting_code", "ms": 900 }], "peak_mib": 512, "php_packages": "kept" }
    });
    now(
        &remote.runner,
        [("build.status", answer("failed", "installing_packages", failed))],
    );
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Over);
    remove().await.assert_redirect_to("/servers");
    app.assert_model_missing(&server).await;

    check_history(&app, &owner, &site, build.id).await
}

async fn check_history(app: &Application, owner: &User, site: &Site, build_id: u64) -> laravel::Result<()> {
    let saved = SiteBuild::find_or_fail(build_id).await?;
    assert_eq!(
        (saved.server_id, saved.site_id, saved.state),
        (None, site.id, BuildState::Failed)
    );
    let deployment = deploy_of(&saved).await?;
    let page = props(app, owner, &format!("/deployments/{}", deployment.public_id)).await;
    assert_eq!(page["build"]["problem"]["code"], "memory");
    assert_eq!(page["build"]["packages"][0]["kept"], true);
    assert!(page["build"]["offer"].is_null());
    assert_eq!(page["build"]["can_build_fresh"], false);
    assert!(
        page["log"]
            .as_array()
            .unwrap()
            .iter()
            .any(|line| line["msg"] == "90 files")
    );
    let history = props(app, owner, &format!("/sites/{}/build", site.public_id)).await;
    assert_eq!(history["build"]["last"][0]["state"], "failed");
    assert_eq!(history["build"]["last"][0]["peak_mib"], 512);
    Ok(())
}
