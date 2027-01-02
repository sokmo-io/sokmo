use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;

use super::loader_tests::{live, measure, server};
use super::{Eligibility, State, load};
use crate::models::{LoginAccess, Server, Site, SiteDatabaseLogin, SiteRedis, Team};

async fn populate(team: &Team, server: &Server, count: usize, login: &str) -> laravel::Result<()> {
    for n in 0..count {
        let site = Site::factory().recycle(team).recycle(server).create().await?;
        if n == 0 {
            create!(SiteDatabaseLogin {
                site_id: site.id,
                label: "Reports",
                username: login,
                access: LoginAccess::Read,
            })
            .await?;
            create!(SiteRedis {
                site_id: site.id,
                limit_mb: 64,
            })
            .await?;
        }
    }
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn one_or_twenty_team_servers_take_the_same_number_of_queries(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let team = Team::factory().create().await?;
    let site = live(&team).await?;
    let other = Team::factory().create().await?;
    server(&other, 22).await?;
    let count = Arc::new(AtomicUsize::new(0));
    let counted = count.clone();
    db::listen(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
    });
    let read = async || -> laravel::Result<_> {
        count.store(0, Ordering::SeqCst);
        let answer = load(&site).await?;
        assert!(matches!(answer.site, Eligibility::AskOwner { .. }));
        Ok((answer.servers, count.load(Ordering::SeqCst)))
    };
    let (only, queries) = read().await?;
    assert!(only.is_empty());
    assert!(queries > 0);

    let target = server(&team, 2).await?;
    measure(&target, 1).await?;
    app.travel(1.seconds());
    measure(&target, 2_147_483_848).await?;
    let (one, few) = read().await?;
    assert_eq!(one.len(), 1);
    assert_eq!(one[0].id, target.public_id);
    assert_eq!(one[0].state, State::FitsAfterInstall);
    assert_eq!(one[0].installs, ["PHP 8.4"]);
    assert!(one[0].suggested);

    let source = Server::find_or_fail(site.server_id).await?;
    populate(&team, &source, 19, "reports").await?;
    populate(&team, &target, 20, &site.unix_user()).await?;
    for number in 3..=20 {
        populate(&team, &server(&team, number).await?, 20, "reports").await?;
    }
    assert_eq!(Site::query().filter(Site::team_id.eq(team.id)).count().await?, 400);
    let (many, more) = read().await?;
    assert_eq!(many.len(), 19);
    assert_eq!(many.iter().filter(|row| row.state == State::Unknown).count(), 18);
    let occupied = many.iter().find(|row| row.id == target.public_id).unwrap();
    assert!(occupied.reason.as_deref().unwrap().contains("system user"));
    assert_eq!(few, queries);
    assert_eq!(more, queries);
    Ok(())
}
