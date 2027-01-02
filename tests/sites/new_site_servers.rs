use crate::support;

use app::jobs::SetUpSite;
use app::models::{Server, ServerRole, Site};
use laravel::model::update;
use laravel::testing::prelude::*;

#[laravel::test]
async fn a_new_site_waits_for_its_server_to_answer(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let (user, team) = support::owner().await?;
    let mut web = Server::factory().recycle(&team).create().name("alpha").await?;
    update!(web {
        metrics_failed_at: laravel::now().timestamp(),
        metrics_failures: 2
    })
    .await?;
    let site = json!({
        "server_id": web.public_id, "name": "shop", "domain": "shop.example.com",
        "repository": "acme/shop", "branch": "main", "runtime": "rust", "binary_name": "shop", "database": "none"
    });
    for count in [1, 2] {
        if count == 2 {
            Server::factory().recycle(&team).create().name("beta").await?;
        }
        app.get("/sites/create")
            .acting_as(&user)
            .await
            .assert_inertia()
            .has_count("servers", count)
            .equals("servers.0.unreachable", true);
        let refused = app.post("/sites").acting_as(&user).json(site.clone()).await;
        assert_eq!(
            refused.assert_invalid(&["server_id"]).json()["errors"]["server_id"][0],
            "alpha does not answer now. Try again when it does."
        );
    }
    queue.assert_nothing_pushed();
    assert_eq!(Site::query().count().await?, 0);
    update!(web { metrics_failures: 0 }).await?;
    app.post("/sites").acting_as(&user).json(site).await.assert_redirect();
    queue.assert_pushed_times::<SetUpSite>(1);
    Ok(())
}

#[laravel::test]
async fn a_new_site_waits_for_its_database_server_to_answer(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let (user, team) = support::owner().await?;
    let web = Server::factory().recycle(&team).create().role(ServerRole::App).await?;
    let mut db = Server::factory()
        .recycle(&team)
        .create()
        .name("data")
        .role(ServerRole::Database)
        .project_id(web.project_id)
        .await?;
    update!(db {
        metrics_failed_at: laravel::now().timestamp(),
        metrics_failures: 2
    })
    .await?;
    let site = json!({
        "server_id": web.public_id, "database_server_id": db.public_id, "database": "server",
        "name": "shop", "domain": "shop.example.com", "repository": "acme/shop",
        "branch": "main", "runtime": "rust", "binary_name": "shop"
    });
    let refused = app.post("/sites").acting_as(&user).json(site.clone()).await;
    assert_eq!(
        refused.assert_invalid(&["database_server_id"]).json()["errors"]["database_server_id"][0],
        "data does not answer now. Try again when it does."
    );
    queue.assert_nothing_pushed();
    assert_eq!(Site::query().count().await?, 0);
    app.get("/sites/create")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("database_servers.0.unreachable", true);
    update!(db { metrics_failures: 0 }).await?;
    app.post("/sites").acting_as(&user).json(site).await.assert_redirect();
    queue.assert_pushed_times::<SetUpSite>(1);
    Ok(())
}
