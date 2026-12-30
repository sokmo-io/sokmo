//! What an assistant can say about the release that is live.

use app::models::{AccessToken, SiteStatus, TokenScope};
use laravel::model::update;
use laravel::testing::prelude::*;

use crate::build_settings::call;
use crate::support;

#[laravel::test]
async fn site_status_distinguishes_an_unknown_release_from_no_deploy(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 0).await?;
    let token = AccessToken::issue(&user, "status", TokenScope::Read).await?;
    let site_id = site.id;
    let ask = || call(&app, &token.plain_text, "site_status", json!({ "site_id": site_id }));
    update!(site {
        status: SiteStatus::Waiting
    })
    .await?;
    let before = ask().await;
    assert_eq!(before["structuredContent"]["release_unknown"], false, "{before}");
    update!(site {
        status: SiteStatus::Down
    })
    .await?;
    let down = ask().await;
    assert_eq!(down["structuredContent"]["release_unknown"], true, "{down}");
    assert!(down["structuredContent"]["current_release"].is_null());
    Ok(())
}

#[laravel::test]
async fn site_status_names_the_other_commit_still_running(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (mut site, releases) = support::site_with_releases(&team, 2).await?;
    let token = AccessToken::issue(&user, "status", TokenScope::Read).await?;
    update!(site {
        running_release: format!("{}-42", releases[0].sha)
    })
    .await?;
    let told = call(&app, &token.plain_text, "site_status", json!({ "site_id": site.id })).await;
    let status = &told["structuredContent"];
    assert_eq!(status["current_release"]["sha"], releases[1].sha, "{told}");
    assert_eq!(status["running_sha"], releases[0].sha);
    assert_eq!(status["release_unknown"], false);
    Ok(())
}
