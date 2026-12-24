//! The last known size of a database: who is asked, how often, and what is forgotten.

use crate::support;

use app::jobs::ServerUpkeep;
use app::models::{Server, ServerRole, SetupStatus, Site, SiteDatabase, Team};
use app::services::ssh_keys;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use sokmo_engine::{FakeResponse, FakeRunner};

async fn server(team: &Team, role: ServerRole) -> laravel::Result<Server> {
    let mut server = Server::factory().recycle(team).create().role(role).await?;
    update!(server {
        host_key: "ssh-ed25519 AAAAexample",
        host_key_fingerprint: "SHA256:example",
        ssh_user: "sokmo",
        agent_private_key: ssh_keys::generate("sokmo@test")?.private_key,
        agent_version: "0.15.0",
    })
    .await?;
    Ok(server)
}

async fn site(team: &Team, name: &str, on: &Server, keeper: Option<&Server>) -> laravel::Result<Site> {
    let mut site = Site::factory()
        .recycle(team)
        .for_(Site::server, on)
        .create()
        .name(name)
        .domain(format!("{name}.example.com"))
        .database_role(Some(name.to_owned()))
        .setup_status(SetupStatus::Ok)
        .await?;
    if let Some(keeper) = keeper {
        update!(site {
            database: "server",
            database_server_id: Some(keeper.id),
            database_network: Some("private"),
        })
        .await?;
    }
    create!(SiteDatabase {
        site: &site,
        name,
        username: name
    })
    .await?;
    Ok(site)
}

async fn size_of(site: &Site) -> laravel::Result<Option<i64>> {
    let database = site.databases().first_or_fail().await?;
    assert_eq!(database.bytes.is_some(), database.measured_at.is_some());
    Ok(database.bytes)
}

fn times(runner: &FakeRunner, key: &str) -> usize {
    runner.keys().iter().filter(|asked| *asked == key).count()
}

#[laravel::test]
async fn a_database_server_is_asked_once_an_hour(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (_, team) = support::owner().await?;
    let web = server(&team, ServerRole::App).await?;
    let db = server(&team, ServerRole::Database).await?;
    let (shop, blog) = (
        site(&team, "shop", &web, Some(&db)).await?,
        site(&team, "blog", &web, Some(&db)).await?,
    );
    // Another server has a database with the same name.
    let both = server(&team, ServerRole::AppDatabase).await?;
    let other = site(&team, "store", &both, None).await?;
    let mut twin = other.databases().first_or_fail().await?;
    update!(twin { name: "shop" }).await?;

    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "database.sizes",
        FakeResponse::ok().stdout("shop|2048").stdout("strange|1"),
    );
    let upkeep = |server: &Server| ServerUpkeep { server_id: server.id };
    app.job(upkeep(&db)).await.assert_succeeded();
    app.job(upkeep(&db)).await.assert_succeeded();
    assert_eq!(times(&runner, "database.sizes"), 1);
    assert_eq!((size_of(&shop).await?, size_of(&blog).await?), (Some(2048), None));
    assert_eq!(size_of(&other).await?, None);

    // An app server keeps nothing.
    app.job(upkeep(&web)).await.assert_succeeded();
    assert_eq!(times(&runner, "database.sizes"), 1);

    // A server that fails keeps its last sizes, and is not asked more often for it.
    app.travel(61.minutes());
    runner.on_key("database.sizes", FakeResponse::exit(1));
    app.job(upkeep(&db)).await.assert_succeeded();
    app.job(upkeep(&db)).await.assert_succeeded();
    assert_eq!(times(&runner, "database.sizes"), 2);
    assert_eq!(size_of(&shop).await?, Some(2048));
    Ok(())
}

#[laravel::test]
async fn a_server_that_does_both_says_all_sizes_in_one_answer(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (_, team) = support::owner().await?;
    let both = server(&team, ServerRole::AppDatabase).await?;
    let (shop, blog) = (
        site(&team, "shop", &both, None).await?,
        site(&team, "blog", &both, None).await?,
    );
    let mut mail = site(&team, "mail", &both, None).await?;
    update!(mail { database_kind: "mysql" }).await?;

    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "site.database.sizes",
        FakeResponse::ok()
            .stdout("shop|2048")
            .stdout("blog|1024")
            .stdout("mail|512"),
    );
    app.job(ServerUpkeep { server_id: both.id }).await.assert_succeeded();
    assert_eq!((size_of(&shop).await?, size_of(&blog).await?), (Some(2048), Some(1024)));
    assert_eq!(size_of(&mail).await?, Some(512));
    let history = runner.history();
    let asked = history
        .iter()
        .find(|command| command.key == "site.database.sizes")
        .unwrap();
    // Each as the user of its own site, and one that fails does not stop the others.
    assert_eq!(asked.script.matches("pg_database_size").count(), 2);
    assert_eq!(asked.script.matches("|| :").count(), 3);
    assert_eq!(asked.script.matches("sokmo-agent db sizes").count(), 1);
    assert!(asked.script.contains("sudo -n -u") && !asked.script.contains("runuser"));
    Ok(())
}
