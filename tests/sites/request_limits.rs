//! Requests that ask GitHub, name servers, a server or an outside service.

use laravel::queue;
use laravel::testing::prelude::*;
use serde_json::json;

use crate::support;

#[laravel::test]
async fn a_person_can_ask_others_only_so_often(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    app.freeze_time();
    let (owner, team) = support::owner().await?;
    let (stranger, _) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 0).await?;
    let nobody = laravel::str::uuid();
    let of_site = |page: &str| format!("/sites/{}/{page}", site.public_id);
    let looks = [
        ("/sites/create/repositories".to_owned(), 60),
        ("/sites/create/branches".to_owned(), 60),
        ("/sites/create/source".to_owned(), 30),
        (format!("/sites/create/dns?server_id={nobody}&domain=example.com"), 60),
        (of_site("deploy"), 60),
    ];
    let limited = |status: u16| status == 429;
    for (path, most) in looks {
        let ask = async |user| {
            app.get(&path)
                .acting_as(user)
                .header("accept", "application/json")
                .await
        };
        for _ in 0..most {
            assert!(!limited(ask(&owner).await.status().as_u16()), "{path}");
        }
        let response = ask(&owner).await;
        response.assert_status(429);
        assert!(response.headers().contains_key("retry-after"), "{path}");
        assert!(!limited(ask(&stranger).await.status().as_u16()), "{path}");
    }
    let orders = [
        (of_site("deploy"), 60),
        (of_site("app-key"), 10),
        (format!("/servers/{nobody}/maintenance"), 20),
        (format!("/notifications/channels/{nobody}/test"), 10),
    ];
    for (path, most) in orders {
        let order = async || {
            app.post(&path)
                .acting_as(&owner)
                .json(json!({}))
                .await
                .status()
                .as_u16()
        };
        for _ in 0..most {
            assert!(!limited(order().await), "{path}");
        }
        assert!(limited(order().await), "{path}");
    }
    app.travel(1.minute());
    let response = app.post(of_site("app-key")).acting_as(&owner).json(json!({})).await;
    response.assert_status(422);
    Ok(())
}
