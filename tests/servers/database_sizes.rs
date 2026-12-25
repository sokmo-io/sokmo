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

/// The server says the sizes of PostgreSQL, and then that MySQL did not answer.
#[laravel::test]
async fn one_program_that_is_down_does_not_hide_the_sizes_of_the_other(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let _queue = laravel::queue::fake();
    let (owner, team) = support::owner().await?;
    let web = server(&team, ServerRole::App).await?;
    let db = server(&team, ServerRole::Database).await?;
    let shop = site(&team, "shop", &web, Some(&db)).await?;
    let mut store = site(&team, "store", &web, Some(&db)).await?;
    update!(store { database_kind: "mysql" }).await?;
    let mut old = store.databases().first_or_fail().await?;
    let measured_at = laravel::now().minus(2.hours()).timestamp();
    update!(old {
        bytes: Some(512_i64),
        measured_at: Some(measured_at)
    })
    .await?;

    let half = || {
        FakeResponse::exit(1)
            .stdout("shop|2048")
            .stderr("Error: MySQL did not answer")
    };
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("database.sizes", half());
    app.job(ServerUpkeep { server_id: db.id }).await.assert_succeeded();
    assert_eq!((size_of(&shop).await?, size_of(&store).await?), (Some(2048), Some(512)));
    assert_eq!(store.databases().first_or_fail().await?.measured_at, Some(measured_at));

    let page = app
        .get(format!("/servers/{}/databases", db.public_id))
        .acting_as(&owner)
        .await
        .assert_inertia();
    page.reload_only(&["database_sizes"])
        .await
        .equals("database_sizes", json!({"shop": 2048}));

    // A broken connection can cut a number.
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("database.sizes", FakeResponse::exit(255).stdout("shop|20"));
    page.reload_only(&["database_sizes"])
        .await
        .equals("database_sizes", json!({}));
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
    let lines = String::from_utf8(asked.stdin.clone().unwrap()).unwrap();
    // Each as the user of its own site.
    assert_eq!(lines.matches("pg_database_size").count(), 2);
    assert_eq!(lines.matches("sokmo-agent db sizes").count(), 1);
    assert!(lines.contains("sudo -n -u") && !lines.contains("runuser"));

    // Linux takes at most 128 KiB in one argument, and the script is one for SSH.
    let many = vec![shop.target()?; 400];
    let command = app::services::site_data::sizes(&many, true, true);
    assert!(command.script.len() < 1024, "{}", command.script.len());
    // MySQL and ten databases that say nothing leave enough time for the others, at 55 ms each.
    let lines = String::from_utf8(command.stdin.unwrap()).unwrap();
    let (_, limit) = lines.split_once("/usr/bin/timeout ").unwrap();
    let limit: u64 = limit.split_once(' ').unwrap().0.parse()?;
    let needed = 15 + 10 * limit + 390 * 55 / 1000;
    assert!(needed < command.timeout.as_secs(), "{needed} seconds");

    // One that takes too long or fails does not stop the others, and one speaks only for itself.
    let wiki = site(&team, "wiki", &both, None).await?;
    let dir = tempfile::tempdir()?;
    let sudo = dir.path().join("sudo");
    let answers = "#!/bin/sh\ncase \"$*\" in *\"db sizes\"*) echo 'mail|512'; exit 1;; *BLOG*) echo 1024;; *WIKI*) echo 'blog|7'; echo 7;; *) exit 124;; esac\n";
    sokmo_engine::runner::write_program(
        &sudo,
        answers
            .replace("BLOG", &blog.target()?.user)
            .replace("WIKI", &wiki.target()?.user),
    )
    .unwrap();
    let targets = [shop.target()?, blog.target()?, wiki.target()?];
    let command = app::services::site_data::sizes(&targets, true, true);
    let mut shell = std::process::Command::new("/bin/sh")
        .args(["-c", &command.script])
        .env("PATH", format!("{}:/usr/bin:/bin", dir.path().display()))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()?;
    std::io::Write::write_all(&mut shell.stdin.take().unwrap(), &command.stdin.unwrap_or_default())?;
    let answer = shell.wait_with_output()?;
    assert_eq!(String::from_utf8_lossy(&answer.stdout), "mail|512\nblog|1024\n");
    assert!(answer.status.success());
    Ok(())
}

/// The time was over before the server came to the last ones.
#[laravel::test]
async fn a_database_that_was_missed_comes_first_the_next_time(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let (_, team) = support::owner().await?;
    let both = server(&team, ServerRole::AppDatabase).await?;
    let mut names = ["shop", "blog", "wiki", "docs"];
    for name in names {
        site(&team, name, &both, None).await?;
    }
    let mut asked = Vec::new();
    for answered in [&["shop", "blog"][..], &["wiki", "docs", "shop"], &[]] {
        let runner = support::FakeRemote::new().install(&app);
        let answer = answered.iter().map(|name| format!("{name}|1"));
        runner.on_key(
            "site.database.sizes",
            answer.fold(FakeResponse::exit(124), FakeResponse::stdout),
        );
        app.job(ServerUpkeep { server_id: both.id }).await.assert_succeeded();
        let history = runner.history();
        let command = history
            .iter()
            .find(|command| command.key == "site.database.sizes")
            .unwrap();
        let lines = String::from_utf8(command.stdin.clone().unwrap()).unwrap();
        names.sort_by_key(|name| lines.find(*name).unwrap());
        asked.push(names);
        app.travel(61.minutes());
    }
    assert!(
        !asked[1][2..].contains(&"wiki") && !asked[1][2..].contains(&"docs"),
        "{asked:?}"
    );
    // Then the one with the oldest number.
    assert_eq!(asked[2][0], "blog", "{asked:?}");
    Ok(())
}

/// Those that never answer cost 5 seconds each, and the server has two minutes for all of them.
#[laravel::test]
async fn slow_databases_do_not_take_the_time_of_the_others_for_ever(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for measured in [false, true] {
        let (_, team) = support::owner().await?;
        let both = server(&team, ServerRole::AppDatabase).await?;
        let mut sites = Vec::new();
        for number in 0..28 {
            let name = format!("{}{number:02}", if number < 25 { "slow" } else { "fast" });
            let site = site(&team, &name, &both, None).await?;
            if measured {
                // It was quick once.
                let mut old = site.databases().first_or_fail().await?;
                let measured_at = laravel::now()
                    .minus(if number < 25 { 9 } else { 2 }.hours())
                    .timestamp();
                update!(old {
                    bytes: Some(1_i64),
                    measured_at: Some(measured_at)
                })
                .await?;
            }
            sites.push((name, site));
        }
        let start = laravel::now().timestamp();
        for _ in 0..3 {
            let runner = support::FakeRemote::new().install(&app);
            runner.on_key("site.database.sizes", FakeResponse::exit(124));
            app.job(ServerUpkeep { server_id: both.id }).await.assert_succeeded();
            let history = runner.history();
            let asked = history.iter().find(|command| command.key == "site.database.sizes");
            let lines = String::from_utf8(asked.unwrap().stdin.clone().unwrap()).unwrap();
            let mut left = 120;
            let mut sizes = std::collections::HashMap::new();
            for line in lines.lines() {
                let (name, _) = sites.iter().find(|(name, _)| line.contains(name.as_str())).unwrap();
                if left > 0 && name.starts_with("fast") {
                    sizes.insert(name.clone(), 2);
                } else {
                    left -= 5;
                }
            }
            app::actions::database_sizes::keep(&both, &sizes).await?;
            app.travel(61.minutes());
        }
        for (name, site) in &sites[25..] {
            let seen = site.databases().first_or_fail().await?.measured_at;
            assert!(seen >= Some(start), "{name} had no turn, measured before: {measured}");
        }
    }
    Ok(())
}
