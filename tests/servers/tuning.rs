//! The page Tuning: which sites are certain enough to change, the change of one site after the other, and the
//! way back.

use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use crate::support::{self, SignsIn as _};

use app::actions::{databases, recovery, tuning};
use app::jobs::{ChangeDatabasePassword, TuneServer};
use app::models::{
    AccessToken, AuditLog, Deployment, DeploymentStatus, PHP_PROGRAM, Runtime, Server, ServerMetric, ServerRole,
    ServerTuning, ServerTuningSite, SetupStatus, Site, SitePasswordChange, SiteStatus, Team, TeamRole, TokenScope,
    Trigger, TunedState, TuningDirection, TuningState, User,
};
use app::notifications::{Channel, ChannelKind, ChannelSecrets, Delivery, EventType};
use app::services::dns::Resolver;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use sokmo_engine::{ENV_NOT_KNOWN, FakeHealth, FakeHealthChecker, FakeResponse, FakeRunner, RemoteCommand};

const PASSWORD: &str = "OldOldOldOldOldOldOldOldOldOld12";
const SOCKET: &str = "?host=/var/run/postgresql";
const SIGN_IN: &str = "site.database.sign_in";
const USE: &str = "site.environment.use";
const WRITE: &str = "site.env";
const ANSWER: &str = "site.answer";

struct LeadsTo(IpAddr);

#[async_trait::async_trait]
impl Resolver for LeadsTo {
    async fn addresses(&self, _: &str) -> laravel::Result<Vec<IpAddr>> {
        Ok(vec![self.0])
    }
}

fn network(site: &Site) -> String {
    let name = site.database_name();
    format!("postgres://{name}:{PASSWORD}@127.0.0.1:5432/{name}")
}

fn socket(site: &Site) -> String {
    format!("{}{SOCKET}", network(site))
}

/// What Sokmo writes for a site with PHP, with a line of the person before and after it.
fn environment(site: &Site, address: &str) -> String {
    let php = match site.runtime {
        Runtime::Php => "DB_CONNECTION=pgsql\nDB_URL=\"${DATABASE_URL}\"\n",
        _ => "",
    };
    format!("APP_KEY=kept\nAPP_NAME=\"Acme Shop\"\nDATABASE_URL={address}\n{php}OTHER=1\n")
}

/// A server that is set up, with the agent and PostgreSQL.
async fn server_of(team: &Team) -> laravel::Result<Server> {
    let mut server = Server::factory().recycle(team).create().await?;
    let keys = app::services::ssh_keys::generate("sokmo@test")?;
    update!(server {
        name: "web-1",
        ssh_user: "sokmo",
        agent_private_key: &keys.private_key,
        agent_version: Some("0.16.0"),
        host_key: "ssh-ed25519 AAAAexample",
        host_key_fingerprint: "SHA256:example",
    })
    .await?;
    Ok(server)
}

/// A live site on the server that comes over the network.
async fn site_on(team: &Team, server: &Server, name: &str, runtime: Runtime) -> laravel::Result<Site> {
    let (mut site, _) = support::site_with_releases(team, 1).await?;
    let php = runtime == Runtime::Php;
    update!(site {
        server_id: server.id,
        name,
        runtime,
        php_version: php.then_some("8.4"),
        binary_name: if php { PHP_PROGRAM } else { "shop" },
        database: "local",
        setup_status: SetupStatus::Ok,
        status: SiteStatus::Up,
    })
    .await?;
    let environment = environment(&site, &network(&site));
    update!(site { environment }).await?;
    Ok(site)
}

struct World {
    owner: User,
    team: Team,
    server: Server,
}

async fn world() -> laravel::Result<World> {
    let (owner, team) = support::owner().await?;
    let server = server_of(&team).await?;
    Ok(World { owner, team, server })
}

impl World {
    async fn site(&self, name: &str) -> laravel::Result<Site> {
        site_on(&self.team, &self.server, name, Runtime::Php).await
    }

    /// Presses on the page of this moment.
    async fn press(&self, app: &Application, direction: &str) -> laravel::testing::TestResponse {
        let report = self.report(app).await;
        let shown = report[if direction == "use" { "plan" } else { "back" }]
            .as_array()
            .unwrap();
        self.press_for(app, direction, shown.iter().map(|site| site["id"].clone()).collect())
            .await
    }

    /// The page showed these sites.
    async fn press_for(&self, app: &Application, direction: &str, sites: Vec<Value>) -> laravel::testing::TestResponse {
        app.post(format!("/servers/{}/tuning", self.server.public_id))
            .signed_in_as(&self.owner)
            .json(json!({ "direction": direction, "sites": sites }))
            .await
    }

    async fn run(&self) -> laravel::Result<ServerTuning> {
        Ok(ServerTuning::latest(self.server.id).await?.expect("a run"))
    }

    /// Presses, and works until nothing goes on by itself.
    async fn tune(&self, app: &Application, direction: &str) -> laravel::Result<ServerTuning> {
        self.press(app, direction).await.assert_redirect();
        self.work(app).await
    }

    async fn work(&self, app: &Application) -> laravel::Result<ServerTuning> {
        for _ in 0..20 {
            let run = self.run().await?;
            if run.finished_at.is_some() || run.waits_since.is_some() {
                break;
            }
            step(app, &run).await;
        }
        self.run().await
    }

    async fn report(&self, app: &Application) -> Value {
        let path = format!("/servers/{}/tuning", self.server.public_id);
        let page = support::assert_page_hides(app, &self.owner, &path, &[PASSWORD, "127.0.0.1:5432", SOCKET]).await;
        page.json()["props"]["tuning"].clone()
    }
}

/// One job, which takes one site.
async fn step(app: &Application, run: &ServerTuning) {
    app.job(TuneServer { tuning_id: run.id }).await.assert_succeeded();
}

/// Each site of a run with its state and reason.
async fn outcome(run: &ServerTuning) -> laravel::Result<Vec<(String, TunedState, String)>> {
    Ok(ServerTuningSite::query()
        .filter(ServerTuningSite::tuning_id.eq(run.id))
        .order_by(ServerTuningSite::id)
        .get()
        .await?
        .into_iter()
        .map(|row| (row.name, row.state, row.reason.unwrap_or_default()))
        .collect())
}

fn states(rows: &[(String, TunedState, String)]) -> Vec<(&str, TunedState)> {
    rows.iter().map(|(name, state, _)| (name.as_str(), *state)).collect()
}

/// PostgreSQL lets the sites in, and the apps come up again.
fn works(runner: &FakeRunner) {
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.16.0 protocol 1 configured"),
    );
    runner.on_key(SIGN_IN, FakeResponse::ok().stdout("1"));
    runner.on_key(USE, FakeResponse::ok().stdout("sokmo:app-restarted"));
    runner.on_key(ANSWER, FakeResponse::ok().stdout("200"));
}

fn working(app: &Application) -> FakeRunner {
    let runner = support::FakeRemote::new().install(app);
    works(&runner);
    runner
}

/// Another answer for only the `nth` command with this key.
fn at_time(runner: &FakeRunner, key: &'static str, nth: usize, answer: FakeResponse) {
    let count = AtomicUsize::new(0);
    runner.on(
        move |command| command.key == key && count.fetch_add(1, Ordering::Relaxed) + 1 == nth,
        answer,
    );
}

fn stdin(command: &RemoteCommand) -> String {
    String::from_utf8(command.stdin.clone().unwrap_or_default()).unwrap()
}

/// The address in each `.env` that went to the server.
fn sent(runner: &FakeRunner) -> Vec<String> {
    let addresses = runner.history().into_iter().filter(|command| command.key == WRITE);
    addresses
        .map(|command| {
            let text = stdin(&command);
            let line = text.lines().find_map(|line| line.strip_prefix("DATABASE_URL="));
            line.expect("an address").to_owned()
        })
        .collect()
}

async fn saved(site: &Site) -> laravel::Result<String> {
    let site = Site::find_or_fail(site.id).await?;
    Ok(site.environment.as_deref().cloned().unwrap_or_default())
}

async fn assert_free(site: &Site) -> laravel::Result<()> {
    let site = Site::find_or_fail(site.id).await?;
    assert!(site.environment_pending_at.is_none() && !site.environment_claimed);
    assert!(site.environment_error.is_none() && site.environment_changes.0.is_empty());
    let held = ServerTuningSite::query().filter(ServerTuningSite::holds_site.eq(true));
    assert!(!held.exists().await?);
    Ok(())
}

// Which sites.

#[laravel::test]
async fn only_an_address_that_sokmo_wrote_is_in_the_plan(app: Application) -> laravel::Result<()> {
    let world = world().await?;
    let mut site = world.site("Shop").await?;
    let ours = network(&site);
    let name = site.database_name();
    let php = "DB_CONNECTION=pgsql\nDB_URL=\"${DATABASE_URL}\"\n";
    let line = format!("DATABASE_URL={ours}\n");
    let own = "own_address";
    for (environment, why) in [
        (format!("{line}{php}"), None),
        (format!("# DATABASE_URL=old\n{line}{php}DB_HOST=\n"), None),
        // Another form of the same thing is the person's own.
        (format!("DATABASE_URL=\"{ours}\"\n{php}"), Some(own)),
        (format!("export {line}{php}"), Some(own)),
        (format!(" {line}{php}"), Some(own)),
        (format!("{line}{line}{php}"), Some(own)),
        (format!("DATABASE_URL={ours}?sslmode=disable\n{php}"), Some(own)),
        (format!("DATABASE_URL={ours}?host=/tmp\n{php}"), Some(own)),
        (format!("DATABASE_URL={ours}/\n{php}"), Some(own)),
        (
            format!("DATABASE_URL={}\n{php}", ours.replace("127.0.0.1", "localhost")),
            Some(own),
        ),
        (format!("DATABASE_URL={}\n{php}", ours.replace(":5432", "")), Some(own)),
        (
            format!("DATABASE_URL={}\n{php}", ours.replace(":5432", ":6432")),
            Some(own),
        ),
        (
            format!("DATABASE_URL={}\n{php}", ours.replace("postgres://", "postgresql://")),
            Some(own),
        ),
        (
            format!("DATABASE_URL={}\n{php}", ours.replace(PASSWORD, "short")),
            Some(own),
        ),
        (
            format!("DATABASE_URL={}\n{php}", ours.replace("127.0.0.1", "203.0.113.7")),
            Some(own),
        ),
        (
            format!("DATABASE_URL={}\n{php}", ours.replace(&name, "acme")),
            Some(own),
        ),
        (php.to_owned(), Some(own)),
        // What the app reads can come from somewhere else.
        (format!("{line}DB_CONNECTION=pgsql\nDB_URL={ours}\n"), Some(own)),
        (format!("{line}{php}DB_HOST=127.0.0.1\n"), Some("own_settings")),
        (format!("{line}{php}DB_PASSWORD=other\n"), Some("own_settings")),
        (
            format!("{line}DB_URL=\"${{DATABASE_URL}}\"\nDB_CONNECTION=tenant\n"),
            Some("own_settings"),
        ),
        (format!("{line}DB_URL=\"${{DATABASE_URL}}\"\n"), Some("own_settings")),
        (format!("{line}DB_CONNECTION=pgsql\n"), Some("own_settings")),
        (
            format!("{line}{php}POOL=\"${{DATABASE_URL}}?pool=2\"\n"),
            Some("derived"),
        ),
        (format!("{line}{php}REPORTING_URL=\"${{DB_URL}}\"\n"), Some("derived")),
    ] {
        update!(site {
            environment: environment.as_str()
        })
        .await?;
        let report = world.report(&app).await;
        let shown = environment.replace(PASSWORD, "…");
        match why {
            None => assert_eq!(report["plan"][0]["name"], "Shop", "{shown}"),
            Some(why) => {
                assert_eq!(report["plan"], json!([]), "{shown}");
                assert_eq!(report["stay"], json!([{ "name": "Shop", "why": why }]), "{shown}");
            }
        }
    }
    Ok(())
}

#[laravel::test]
async fn sites_with_another_database_or_something_open_stay_out(app: Application) -> laravel::Result<()> {
    let world = world().await?;
    let mut site = world.site("Shop").await?;
    let release = site.current_release_id;
    let host = server_of(&world.team).await?;
    let why = async || world.report(&app).await["stay"][0]["why"].clone();

    update!(site { database_kind: "mysql" }).await?;
    assert_eq!(why().await, "mysql");
    update!(site {
        database_kind: "mariadb"
    })
    .await?;
    assert_eq!(why().await, "mariadb");
    update!(site {
        database_kind: "sqlite",
        database: "file"
    })
    .await?;
    assert_eq!(why().await, "sqlite");
    update!(site {
        database: "server",
        database_kind: "postgresql",
        database_server_id: Some(host.id),
        database_network: Some("private")
    })
    .await?;
    assert_eq!(why().await, "other_server");
    update!(site {
        database: "local",
        database_server_id: None::<u64>,
        database_network: None::<String>
    })
    .await?;

    update!(site {
        status: SiteStatus::Down
    })
    .await?;
    assert_eq!(why().await, "down");
    update!(site {
        status: SiteStatus::Up,
        environment_changes: vec!["MAIL_HOST".to_owned()]
    })
    .await?;
    assert_eq!(why().await, "unsaved");
    update!(site {
        environment_changes: Vec::<String>::new(),
        environment_error: Some("It did not start.")
    })
    .await?;
    assert_eq!(why().await, "unsaved");
    update!(site {
        environment_error: None::<String>,
        environment_pending_at: laravel::now()
    })
    .await?;
    assert_eq!(why().await, "busy");
    update!(site {
        environment_pending_at: None::<laravel::time::Timestamp>,
        current_release_id: None::<u64>
    })
    .await?;
    assert_eq!(why().await, "not_deployed");
    update!(site {
        current_release_id: release,
        database: "none"
    })
    .await?;
    let report = world.report(&app).await;
    assert_eq!((&report["stay"], &report["plan"]), (&json!([]), &json!([])));
    Ok(())
}

// The change.

#[laravel::test]
async fn the_sites_change_one_after_the_other(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let runner = working(&app);
    let world = world().await?;
    let admin = world.site("Admin").await?;
    let api = site_on(&world.team, &world.server, "Api", Runtime::Rust).await?;
    let mut shop = world.site("Shop").await?;
    let own = environment(&shop, &network(&shop)).replace("127.0.0.1", "localhost");
    update!(shop {
        environment: own.as_str()
    })
    .await?;

    world.press(&app, "use").await.assert_redirect();
    queue.assert_pushed_times::<TuneServer>(1);
    assert!(runner.keys().is_empty());
    let run = world.run().await?;
    step(&app, &run).await;
    // The second one is not touched before the first one works.
    assert_eq!(saved(&admin).await?, environment(&admin, &socket(&admin)));
    assert_eq!(saved(&api).await?, environment(&api, &network(&api)));
    assert_eq!(
        runner.keys(),
        [
            "agent.version",
            "agent.version",
            "site.app_key",
            ANSWER,
            SIGN_IN,
            "site.command",
            "site.app_key",
            WRITE,
            USE,
            "site.status",
            ANSWER,
            ANSWER,
            ANSWER,
            "site.command"
        ]
    );
    queue.assert_pushed_times::<TuneServer>(2);

    let run = world.work(&app).await?;
    assert_eq!((run.state, run.error.as_deref()), (TuningState::Done, None));
    assert_eq!(
        states(&outcome(&run).await?),
        [("Admin", TunedState::Done), ("Api", TunedState::Done)]
    );
    assert_eq!(sent(&runner), [socket(&admin), socket(&api)]);
    assert_eq!(saved(&api).await?, environment(&api, &socket(&api)));
    assert_eq!(saved(&shop).await?, own, "no line of a person changes");
    for site in [&admin, &api, &shop] {
        assert_free(site).await?;
    }
    let tried = runner.history().into_iter().filter(|command| command.key == SIGN_IN);
    for command in tried {
        assert!(stdin(&command).starts_with("/var/run/postgresql\n"));
    }

    let report = world.report(&app).await;
    assert_eq!((&report["plan"], &report["direct"]), (&json!([]), &json!(2)));
    assert_eq!(report["stay"], json!([{ "name": "Shop", "why": "own_address" }]));
    assert_eq!(report["back"][0]["name"], "Admin");
    assert_eq!(report["run"]["state"], "done");
    let diary: Vec<(String, String)> = AuditLog::query()
        .filter(AuditLog::team_id.eq(world.team.id))
        .order_by(AuditLog::id)
        .get()
        .await?
        .into_iter()
        .map(|entry| (entry.action, entry.result))
        .collect();
    let line = |action: &str, result: &str| (action.to_owned(), result.to_owned());
    assert_eq!(
        diary,
        [
            line("server.tuning", "started"),
            line("site.database_way", "succeeded"),
            line("site.database_way", "succeeded"),
            line("server.tuning", "succeeded"),
        ]
    );
    Ok(())
}

/// The app is asked over the new address, and not over the one that is still in its cache.
#[laravel::test(app = support::single_health_attempt)]
async fn a_php_site_caches_the_new_address_before_anybody_asks_the_app(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = working(&app);
    // `migrate:status` works before the change, not after it, and again when the old address is back.
    at_time(&runner, "site.command", 2, FakeResponse::exit(1));
    let world = world().await?;
    let shop = world.site("Shop").await?;
    let run = world.tune(&app, "use").await?;
    let rows = outcome(&run).await?;
    assert_eq!(rows[0].1, TunedState::Kept);
    assert_eq!(
        rows[0].2,
        "With the new address, the app could not open its database. The old address is back, and the app answers again."
    );
    assert_eq!(sent(&runner), [socket(&shop), network(&shop)]);

    let history = runner.history();
    let place = |key: &str, nth: usize| {
        let mut places = history.iter().enumerate().filter(|(_, command)| command.key == key);
        places.nth(nth).map(|(place, _)| place).expect(key)
    };
    let order = [
        place("site.command", 0),
        place(WRITE, 0),
        place(USE, 0),
        place("site.command", 1),
        place(WRITE, 1),
        place(USE, 1),
    ];
    assert!(order.is_sorted(), "{order:?}");
    // Both ways write the cache first. Without it nothing reloads, and the change does not count.
    for command in history.iter().filter(|command| command.key == USE) {
        let id = shop.id;
        let script = &command.script;
        let cache = script.find("optimize").expect("the cache");
        let reload = script.find(&format!("unit {id} reload web")).expect("a reload");
        let workers = script.find(&format!("unit {id} restart workers")).expect("the workers");
        assert!(cache < reload && reload < workers, "{script}");
        assert_eq!(script.matches(" && ").count(), 2, "{script}");
    }
    Ok(())
}

#[laravel::test]
async fn only_php_sites_reload(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = working(&app);
    let world = world().await?;
    let api = site_on(&world.team, &world.server, "Api", Runtime::Go).await?;
    world.tune(&app, "use").await?;
    let history = runner.history();
    let used = history.iter().find(|command| command.key == USE).unwrap();
    assert!(used.script.contains(&format!("unit {} restart environment", api.id)));
    assert!(!used.script.contains("reload"));
    // Go has no command that asks the database, so nobody claims that one did.
    assert!(!history.iter().any(|command| command.key == "site.command"));
    assert_eq!(saved(&api).await?, environment(&api, &socket(&api)));
    Ok(())
}

#[laravel::test(app = support::single_health_attempt)]
async fn a_site_that_stops_answering_ends_the_run_and_the_rest_stays(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    // Admin before and after, blog before, after and with its old address.
    let answers = [200, 200, 200, 503, 200].map(FakeHealth::Status);
    let runner = support::FakeRemote::new()
        .with_health(FakeHealthChecker::new(answers))
        .install(&app);
    works(&runner);
    let world = world().await?;
    let admin = world.site("Admin").await?;
    let blog = world.site("Blog").await?;
    let shop = world.site("Shop").await?;
    let run = world.tune(&app, "use").await?;
    assert_eq!(run.state, TuningState::Stopped);
    let rows = outcome(&run).await?;
    assert_eq!(
        states(&rows),
        [
            ("Admin", TunedState::Done),
            ("Blog", TunedState::Kept),
            ("Shop", TunedState::Untouched)
        ]
    );
    let path = &blog.health_path;
    assert_eq!(
        rows[1].2,
        format!(
            "With the new address, {path} did not answer with 200. The old address is back, and the app answers again."
        )
    );
    assert_eq!(sent(&runner), [socket(&admin), socket(&blog), network(&blog)]);
    assert_eq!(saved(&admin).await?, environment(&admin, &socket(&admin)));
    for site in [&blog, &shop] {
        assert_eq!(saved(site).await?, environment(site, &network(site)));
        assert_free(site).await?;
    }
    // It is over: neither the job nor the minute's check goes on.
    let (commands, jobs) = (runner.keys().len(), queue.pushed::<TuneServer>().len());
    app.travel(5.minutes());
    recovery::recover_lost_runs().await?;
    step(&app, &run).await;
    assert_eq!(runner.keys().len(), commands);
    assert_eq!(queue.pushed::<TuneServer>().len(), jobs);
    let report = world.report(&app).await;
    assert_eq!(report["run"]["state"], "stopped");
    assert_eq!(report["plan"].as_array().unwrap().len(), 2);
    assert_eq!(report["back"].as_array().unwrap().len(), 1);
    Ok(())
}

#[laravel::test(app = support::single_health_attempt)]
async fn the_team_hears_when_the_app_does_not_come_back(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let answers = [200, 503].map(FakeHealth::Status);
    let runner = support::FakeRemote::new()
        .with_health(FakeHealthChecker::new(answers))
        .install(&app);
    works(&runner);
    let world = world().await?;
    channel(&world.team).await?;
    let shop = world.site("Shop").await?;
    let run = world.tune(&app, "use").await?;
    assert!(
        outcome(&run).await?[0]
            .2
            .ends_with("but the app does not answer. Look at its logs.")
    );
    assert_free(&shop).await?;
    recovery::recover_lost_runs().await?;
    assert_eq!(Delivery::query().count().await?, 1);
    let sent = Delivery::query().first_or_fail().await?;
    assert!(sent.message.text.contains("does not answer") && !sent.message.text.contains(PASSWORD));
    Ok(())
}

async fn channel(team: &Team) -> laravel::Result<()> {
    let url = "https://hooks.slack.com/services/T0/B0/alerts".to_owned();
    create!(Channel {
        team_id: team.id,
        kind: ChannelKind::Slack,
        name: "Alerts",
        target: "hooks.slack.com/…",
        secrets: (ChannelSecrets::Slack { url }),
        events: vec![EventType::EnvironmentFailed],
    })
    .await?;
    Ok(())
}

#[laravel::test]
async fn a_site_that_cannot_sign_in_is_left_out_and_the_run_goes_on(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    at_time(
        &runner,
        SIGN_IN,
        1,
        FakeResponse::exit(2).stdout("FATAL:  Peer authentication failed for user"),
    );
    works(&runner);
    let world = world().await?;
    let admin = world.site("Admin").await?;
    let shop = world.site("Shop").await?;
    let run = world.tune(&app, "use").await?;
    assert_eq!(run.state, TuningState::Done);
    let rows = outcome(&run).await?;
    assert_eq!(states(&rows), [("Admin", TunedState::Left), ("Shop", TunedState::Done)]);
    assert_eq!(rows[0].2, "PostgreSQL does not let this site in without the network.");
    assert_eq!(sent(&runner), [socket(&shop)]);
    assert_eq!(saved(&admin).await?, environment(&admin, &network(&admin)));
    assert_free(&admin).await
}

#[laravel::test(app = support::single_health_attempt)]
async fn a_site_that_does_not_answer_before_is_left_out(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = support::FakeRemote::new()
        .with_health(FakeHealthChecker::always(503))
        .install(&app);
    works(&runner);
    let world = world().await?;
    let shop = world.site("Shop").await?;
    let run = world.tune(&app, "use").await?;
    let rows = outcome(&run).await?;
    assert_eq!(rows[0].1, TunedState::Left);
    assert!(rows[0].2.ends_with("did not answer with 200 before the change."));
    assert!(sent(&runner).is_empty());
    assert_free(&shop).await
}

/// Whatever step fails after the first write, the server ends with the address that the panel has.
#[laravel::test(app = support::single_health_attempt)]
async fn a_failure_at_any_step_puts_the_old_address_back(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let world = world().await?;
    let shop = world.site("Shop").await?;
    for (key, answer) in [
        (WRITE, FakeResponse::exit(1)),
        (WRITE, FakeResponse::exit(255)),
        (USE, FakeResponse::exit(1)),
        (USE, FakeResponse::exit(255)),
        (USE, FakeResponse::ok().stdout("sokmo:app-not-restarted")),
    ] {
        let runner = support::FakeRemote::new().install(&app);
        at_time(&runner, key, 1, answer);
        works(&runner);
        app.travel(2.minutes());
        let run = world.tune(&app, "use").await?;
        assert_eq!(
            (run.state, outcome(&run).await?[0].1),
            (TuningState::Stopped, TunedState::Kept)
        );
        assert_eq!(sent(&runner).pop(), Some(network(&shop)), "{key}");
        assert_eq!(saved(&shop).await?, environment(&shop, &network(&shop)));
        assert_free(&shop).await?;
    }
    Ok(())
}

/// No answer is not a "no": the restart may have happened or not.
#[laravel::test(app = support::single_health_attempt)]
async fn a_way_back_without_an_answer_is_asked_again_until_the_server_confirms_it(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    // The app cannot open its database, the old `.env` is written, and then the connection breaks.
    at_time(&runner, "site.command", 2, FakeResponse::exit(1));
    at_time(&runner, USE, 2, FakeResponse::exit(255));
    works(&runner);
    let world = world().await?;
    channel(&world.team).await?;
    let shop = world.site("Shop").await?;
    let zoo = world.site("Zoo").await?;
    let run = world.tune(&app, "use").await?;
    assert_eq!(sent(&runner), [socket(&shop), network(&shop)]);
    let rows = outcome(&run).await?;
    assert_eq!(
        (run.state, states(&rows)),
        (
            TuningState::Running,
            vec![("Shop", TunedState::Undoing), ("Zoo", TunedState::Waiting)]
        )
    );
    // The page claims nothing that nobody knows.
    assert_eq!(rows[0].2, "With the new address, the app could not open its database.");
    assert_eq!(
        run.error.as_deref(),
        Some("Sokmo could not put the address of Shop back yet. It tries again by itself.")
    );
    assert_eq!(Delivery::query().count().await?, 1);

    let runner = working(&app);
    app.travel(1.minute());
    let run = world.run().await?;
    step(&app, &run).await;
    let run = world.run().await?;
    let rows = outcome(&run).await?;
    assert_eq!(run.state, TuningState::Stopped);
    assert_eq!(
        states(&rows),
        [("Shop", TunedState::Kept), ("Zoo", TunedState::Untouched)]
    );
    assert!(
        rows[0]
            .2
            .ends_with("The old address is back, and the app answers again."),
        "{}",
        rows[0].2
    );
    assert_eq!(sent(&runner), [network(&shop)]);
    assert!(runner.keys().contains(&USE.to_owned()));
    assert_free(&shop).await?;
    assert_free(&zoo).await
}

const NOT_RESTARTED: &str = "sokmo:app-not-restarted";

/// The restart that nobody heard of can still run, and the server refuses a second one beside it.
#[laravel::test(app = support::single_health_attempt)]
async fn a_no_after_a_lost_answer_is_asked_again(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    // The answer is lost on the way there, on the way back, or with the worker that waited for it.
    for lost in ["there", "back", "worker"] {
        let world = world().await?;
        let shop = world.site("Shop").await?;
        let runner = support::FakeRemote::new().install(&app);
        let run = if lost == "worker" {
            world.press(&app, "use").await.assert_redirect();
            let mut run = world.run().await?;
            let mut row = ServerTuningSite::query()
                .filter(ServerTuningSite::site_id.eq(shop.id))
                .first_or_fail()
                .await?;
            update!(row {
                state: TunedState::Checking,
                holds_site: true,
                write_tried: true,
            })
            .await?;
            update!(run {
                claim_id: Some(laravel::str::uuid()),
                seen_at: laravel::now(),
            })
            .await?;
            at_time(&runner, USE, 1, FakeResponse::ok().stdout(NOT_RESTARTED));
            works(&runner);
            app.travel(1.minute());
            step(&app, &run).await;
            world.run().await?
        } else {
            if lost == "there" {
                at_time(&runner, USE, 1, FakeResponse::exit(255));
            } else {
                at_time(&runner, "site.command", 2, FakeResponse::exit(1));
                at_time(&runner, USE, 2, FakeResponse::exit(255));
            }
            // The one after the lost one, which this rule does not see.
            let no = if lost == "there" { 1 } else { 2 };
            at_time(&runner, USE, no, FakeResponse::ok().stdout(NOT_RESTARTED));
            works(&runner);
            let run = world.tune(&app, "use").await?;
            if lost == "back" {
                app.travel(1.minute());
                step(&app, &run).await;
            }
            world.run().await?
        };
        assert_eq!(
            (run.state, outcome(&run).await?[0].1),
            (TuningState::Running, TunedState::Undoing),
            "{lost}"
        );
        app.travel(1.minute());
        step(&app, &run).await;
        let run = world.run().await?;
        let rows = outcome(&run).await?;
        assert_eq!(
            (run.state, rows[0].1),
            (TuningState::Stopped, TunedState::Kept),
            "{lost}"
        );
        assert!(
            rows[0]
                .2
                .ends_with("The old address is back, and the app answers again."),
            "{lost}: {}",
            rows[0].2
        );
        assert_eq!(sent(&runner).last(), Some(&network(&shop)));
        assert_eq!(saved(&shop).await?, environment(&shop, &network(&shop)));
        assert_free(&shop).await?;
    }
    Ok(())
}

/// The lost restart is over after 6 minutes, so a "no" is then one about this restart.
#[laravel::test(app = support::single_health_attempt)]
async fn a_no_is_final_when_the_lost_restart_must_be_over(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    at_time(&runner, USE, 1, FakeResponse::exit(255));
    runner.on_key(USE, FakeResponse::ok().stdout(NOT_RESTARTED));
    works(&runner);
    let world = world().await?;
    let shop = world.site("Shop").await?;
    let run = world.tune(&app, "use").await?;
    for minute in 1..=5 {
        app.travel(1.minute());
        step(&app, &run).await;
        assert_eq!(outcome(&run).await?[0].1, TunedState::Undoing, "minute {minute}");
    }
    app.travel(1.minute());
    step(&app, &run).await;
    let run = world.run().await?;
    let rows = outcome(&run).await?;
    assert_eq!((run.state, rows[0].1), (TuningState::Stopped, TunedState::Kept));
    assert!(
        rows[0]
            .2
            .ends_with("the app did not restart with it. Look at its logs."),
        "{}",
        rows[0].2
    );
    let tries = runner.keys().len();
    app.travel(1.minute());
    step(&app, &run).await;
    assert_eq!(runner.keys().len(), tries);
    assert_free(&shop).await
}

/// The server answered, and the app did not take the old address. No answer was lost before, so this one is final.
#[laravel::test(app = support::single_health_attempt)]
async fn a_restart_that_fails_on_the_way_back_is_told(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(USE, FakeResponse::ok().stdout(NOT_RESTARTED));
    works(&runner);
    let world = world().await?;
    channel(&world.team).await?;
    let shop = world.site("Shop").await?;
    let run = world.tune(&app, "use").await?;
    assert_eq!(run.state, TuningState::Stopped);
    assert_eq!(
        outcome(&run).await?[0].2,
        "The app did not restart. The old address is back in its settings, but the app did not restart with it. Look at \
         its logs."
    );
    assert_eq!(Delivery::query().count().await?, 1);
    let tried = format!("tried to let {} reach its database directly.", shop.domain);
    assert_eq!(
        diary(&app, &world).await,
        format!("{tried} Its address from before is not in use again.")
    );
    assert_free(&shop).await?;

    let runner = support::FakeRemote::new().install(&app);
    at_time(&runner, USE, 1, FakeResponse::ok().stdout(NOT_RESTARTED));
    works(&runner);
    app.travel(1.minute());
    world.tune(&app, "use").await?;
    assert_eq!(
        diary(&app, &world).await,
        format!("{tried} Its address from before is back.")
    );
    Ok(())
}

/// What the Diary says about the newest change of a site.
async fn diary(app: &Application, world: &World) -> String {
    let page = app.get("/audit").acting_as(&world.owner).await;
    let entries = page.assert_inertia().page().props["entries"].clone();
    let list = entries.as_array().or_else(|| entries["data"].as_array()).unwrap();
    let entry = list
        .iter()
        .find(|entry| entry["action"] == "site.database_way")
        .unwrap();
    entry["meta"]["words"].as_str().unwrap_or("no words").to_owned()
}

#[laravel::test(app = support::single_health_attempt)]
async fn a_look_without_an_answer_waits_and_changes_nothing(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    // The key is read once more right before the write.
    for (key, nth) in [
        (ANSWER, 1),
        (SIGN_IN, 1),
        ("site.command", 1),
        ("site.app_key", 1),
        ("site.app_key", 2),
    ] {
        let world = world().await?;
        let mut shop = world.site("Shop").await?;
        if (key, nth) == ("site.app_key", 1) {
            let environment = environment(&shop, &network(&shop)).replace("APP_KEY=kept\n", "");
            update!(shop { environment }).await?;
        }
        let runner = support::FakeRemote::new().install(&app);
        at_time(&runner, key, nth, FakeResponse::exit(255));
        works(&runner);
        let run = world.tune(&app, "use").await?;
        assert_eq!(
            (run.state, outcome(&run).await?[0].1),
            (TuningState::Running, TunedState::Waiting),
            "{key} {nth}"
        );
        assert_eq!(
            run.error.as_deref(),
            Some("Sokmo could not connect to web-1. It tries again by itself.")
        );
        assert!(sent(&runner).is_empty());
        assert_free(&shop).await?;
        app.travel(1.minute());
        step(&app, &run).await;
        assert_eq!(outcome(&world.run().await?).await?[0].1, TunedState::Done, "{key}");
    }
    Ok(())
}

// The release that a restart would start.

/// Its last deploy could not restart it. A restart starts the new release, and nobody knows whether that works.
#[laravel::test]
async fn a_site_that_still_runs_an_older_release_is_left_out(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let world = world().await?;
    let mut admin = world.site("Admin").await?;
    let mut shop = world.site("Shop").await?;
    let zoo = world.site("Zoo").await?;
    update!(admin {
        running_release: Some("0123456-1")
    })
    .await?;
    let report = world.report(&app).await;
    assert_eq!(report["stay"], json!([{ "name": "Admin", "why": "old_release" }]));

    // And when it is the turn of the site.
    world.press(&app, "use").await.assert_redirect();
    update!(shop {
        running_release: Some("0123456-1")
    })
    .await?;
    let runner = working(&app);
    let run = world.work(&app).await?;
    let rows = outcome(&run).await?;
    assert_eq!(states(&rows), [("Shop", TunedState::Left), ("Zoo", TunedState::Done)]);
    assert_eq!(
        rows[0].2,
        "It still runs an older release, and a restart would start another one."
    );
    assert_eq!(sent(&runner), [socket(&zoo)]);
    assert_free(&shop).await
}

/// A deploy came while the address waited, and its release did not start.
#[laravel::test]
async fn the_way_back_starts_no_release_that_has_not_worked(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let world = world().await?;
    let mut shop = world.site("Shop").await?;
    let run = parked(&app, &world).await?;
    update!(shop {
        running_release: Some("0123456-1")
    })
    .await?;
    let runner = working(&app);
    app.travel(1.minute());
    step(&app, &run).await;
    let run = world.run().await?;
    assert_eq!(
        (run.state, outcome(&run).await?[0].1),
        (TuningState::Running, TunedState::Undoing)
    );
    assert_eq!(
        run.error.as_deref(),
        Some(
            "Shop still runs an older release, and a restart would start another one. Deploy it again, then its old \
             address comes back."
        )
    );
    assert!(runner.keys().is_empty(), "{:?}", runner.keys());
    // The deploy that helps is possible.
    assert_free(&shop).await?;

    let mut shop = Site::find_or_fail(shop.id).await?;
    update!(shop {
        running_release: None::<String>
    })
    .await?;
    app.travel(1.minute());
    step(&app, &run).await;
    assert_eq!(outcome(&run).await?[0].1, TunedState::Kept);
    assert_eq!(sent(&runner), [network(&shop)]);
    Ok(())
}

// The app on its own server, and not whatever answers for its domain.

#[laravel::test(app = support::single_health_attempt)]
async fn another_server_cannot_answer_for_the_app(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let world = world().await?;
    let api = site_on(&world.team, &world.server, "Api", Runtime::Go).await?;
    let shop = world.site("Shop").await?;
    // The public address answers with 200 all the time.
    let runner = support::FakeRemote::new().install(&app);
    at_time(&runner, ANSWER, 2, FakeResponse::ok().stdout("503"));
    works(&runner);
    let run = world.tune(&app, "use").await?;
    let rows = outcome(&run).await?;
    assert_eq!(
        states(&rows),
        [("Api", TunedState::Kept), ("Shop", TunedState::Untouched)]
    );
    let path = &api.health_path;
    assert_eq!(
        rows[0].2,
        format!(
            "With the new address, {path} did not answer with 200 on this server. The old address is back, and the app \
             answers again."
        )
    );
    assert_eq!(sent(&runner), [socket(&api), network(&api)]);
    assert_eq!(saved(&shop).await?, environment(&shop, &network(&shop)));

    // Before the change too: nothing is written for a site that does not answer here.
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(ANSWER, FakeResponse::ok().stdout("0"));
    works(&runner);
    app.travel(1.minute());
    let run = world.tune(&app, "use").await?;
    let rows = outcome(&run).await?;
    assert_eq!(rows[0].1, TunedState::Left);
    assert_eq!(
        rows[0].2,
        format!("{path} did not answer with 200 on this server before the change.")
    );
    assert!(sent(&runner).is_empty());
    Ok(())
}

/// The old address was restarted, but the app is not there.
#[laravel::test(app = support::single_health_attempt)]
async fn the_way_back_asks_the_app_on_its_server_too(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let world = world().await?;
    world.site("Shop").await?;
    let runner = support::FakeRemote::new().install(&app);
    at_time(&runner, ANSWER, 1, FakeResponse::ok().stdout("200"));
    runner.on_key(ANSWER, FakeResponse::ok().stdout("503"));
    works(&runner);
    let run = world.tune(&app, "use").await?;
    let reason = &outcome(&run).await?[0].2;
    assert!(
        reason.ends_with("The old address is back, but the app does not answer. Look at its logs."),
        "{reason}"
    );

    // No answer of the server says nothing about the app.
    let zoo = world.site("Zoo").await?;
    Site::query().filter(Site::id.ne(zoo.id)).delete().await?;
    let runner = support::FakeRemote::new().install(&app);
    at_time(&runner, ANSWER, 1, FakeResponse::ok().stdout("200"));
    runner.on_key(ANSWER, FakeResponse::exit(255));
    works(&runner);
    app.travel(1.minute());
    let run = world.tune(&app, "use").await?;
    assert_eq!(outcome(&run).await?[0].1, TunedState::Undoing);
    working(&app);
    app.travel(1.minute());
    step(&app, &run).await;
    assert!(
        outcome(&run).await?[0]
            .2
            .ends_with("The old address is back, and the app answers again.")
    );
    Ok(())
}

/// Agents before 0.15.0 cannot ask the app, so the public address has to lead to this server.
#[laravel::test]
async fn an_older_agent_changes_only_sites_whose_domain_leads_here(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for (agent, elsewhere, state) in [
        ("0.14.0", true, TunedState::Left),
        ("0.14.0", false, TunedState::Done),
        ("0.15.0", true, TunedState::Done),
    ] {
        let mut world = world().await?;
        let server = &mut world.server;
        update!(server {
            agent_version: Some(agent)
        })
        .await?;
        let shop = world.site("Shop").await?;
        let here: IpAddr = world.server.ip_address;
        let address = if elsewhere {
            IpAddr::from([198, 51, 100, 7])
        } else {
            here
        };
        app.swap_as(Arc::new(LeadsTo(address)) as Arc<dyn Resolver>);
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key(
            "agent.version",
            FakeResponse::ok().stdout(format!("sokmo-agent {agent} protocol 1 configured")),
        );
        works(&runner);
        let run = world.tune(&app, "use").await?;
        let rows = outcome(&run).await?;
        assert_eq!(rows[0].1, state, "{agent} {elsewhere}: {}", rows[0].2);
        assert_eq!(runner.keys().contains(&ANSWER.to_owned()), agent == "0.15.0");
        if state == TunedState::Left {
            assert_eq!(
                rows[0].2,
                format!(
                    "The agent of this server cannot ask the app itself yet, and Sokmo cannot tell that {} leads to this \
                     server.",
                    shop.domain
                )
            );
            assert!(sent(&runner).is_empty());
        }
        assert_free(&shop).await?;
    }
    Ok(())
}

// A `.env` that somebody changed on the server.

#[laravel::test]
async fn a_site_with_other_settings_on_the_server_stays_as_it_is(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    at_time(&runner, WRITE, 1, FakeResponse::exit(6).stderr(ENV_NOT_KNOWN));
    works(&runner);
    let world = world().await?;
    let admin = world.site("Admin").await?;
    let shop = world.site("Shop").await?;
    let run = world.tune(&app, "use").await?;
    let rows = outcome(&run).await?;
    assert_eq!(run.state, TuningState::Done);
    assert_eq!(states(&rows), [("Admin", TunedState::Left), ("Shop", TunedState::Done)]);
    assert_eq!(
        rows[0].2,
        "Its .env on the server is not the one that Sokmo saved, so nothing was changed."
    );
    assert_eq!(sent(&runner), [socket(&admin), socket(&shop)]);
    let history = runner.history();
    let used = history.iter().filter(|command| command.key == USE);
    assert_eq!(used.count(), 1, "nothing restarts for Admin");
    for command in history.iter().filter(|command| command.key == WRITE) {
        assert!(command.script.contains(ENV_NOT_KNOWN) && !command.script.contains(PASSWORD));
    }
    assert_eq!(saved(&admin).await?, environment(&admin, &network(&admin)));
    assert_free(&admin).await
}

/// From the `after`th look on, the server gives this answer for the key of the site, and never another one.
fn key_line_from(runner: &FakeRunner, site: &Site, after: usize, answer: FakeResponse) {
    let (home, looks) = (site.target().unwrap().base_dir, AtomicUsize::new(0));
    runner.on(
        move |command| {
            command.key == "site.app_key"
                && command.script.contains(&home)
                && looks.fetch_add(1, Ordering::Relaxed) + 1 >= after
        },
        answer,
    );
}

/// Nothing is written yet, so there is no way back that could wait for that line.
#[laravel::test(app = support::single_health_attempt)]
async fn a_key_that_nobody_can_read_leaves_the_site_as_it_was(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for (look, answer, words) in [
        (
            1,
            FakeResponse::exit(1),
            "Sokmo could not act as the user of this site.",
        ),
        (2, FakeResponse::ok().stdout("4:APP_KEY=abc#note"), "APP_KEY line 4"),
        (2, FakeResponse::exit(4), "Check who owns it"),
    ] {
        let world = world().await?;
        let admin = world.site("Admin").await?;
        let shop = world.site("Shop").await?;
        let runner = support::FakeRemote::new().install(&app);
        key_line_from(&runner, &admin, look, answer);
        works(&runner);
        let run = world.tune(&app, "use").await?;
        let rows = outcome(&run).await?;
        assert_eq!(states(&rows), [("Admin", TunedState::Left), ("Shop", TunedState::Done)]);
        assert!(rows[0].2.contains(words), "{}", rows[0].2);
        assert_eq!(run.state, TuningState::Done);
        assert_eq!(sent(&runner), [socket(&shop)]);
        assert_eq!(saved(&admin).await?, environment(&admin, &network(&admin)));
        assert_free(&admin).await?;
    }
    Ok(())
}

/// Somebody wrote it while the new address was tried. Nobody can wait for that to change.
#[laravel::test(app = support::single_health_attempt)]
async fn a_key_that_nobody_can_read_ends_the_way_back(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for (line, words) in [
        (FakeResponse::ok().stdout("4:APP_KEY=abc#note"), "APP_KEY line 4"),
        (FakeResponse::exit(1), "Sokmo could not act as the user of this site."),
    ] {
        let world = world().await?;
        let shop = world.site("Shop").await?;
        let runner = support::FakeRemote::new().install(&app);
        key_line_from(&runner, &shop, 3, line);
        at_time(&runner, USE, 1, FakeResponse::exit(1));
        works(&runner);
        let run = world.tune(&app, "use").await?;
        let rows = outcome(&run).await?;
        assert_eq!((run.state, rows[0].1), (TuningState::Stopped, TunedState::Left));
        assert!(rows[0].2.contains(words), "{}", rows[0].2);
        assert_free(&shop).await?;
    }
    Ok(())
}

#[laravel::test(app = support::single_health_attempt)]
async fn settings_that_somebody_wrote_before_the_way_back_stay(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    at_time(&runner, WRITE, 2, FakeResponse::exit(6).stderr(ENV_NOT_KNOWN));
    at_time(&runner, USE, 1, FakeResponse::exit(1));
    works(&runner);
    let world = world().await?;
    channel(&world.team).await?;
    let shop = world.site("Shop").await?;
    let zoo = world.site("Zoo").await?;
    let run = world.tune(&app, "use").await?;
    let rows = outcome(&run).await?;
    assert_eq!(run.state, TuningState::Stopped);
    assert_eq!(
        states(&rows),
        [("Shop", TunedState::Left), ("Zoo", TunedState::Untouched)]
    );
    assert_eq!(
        run.error.as_deref(),
        Some(
            "Somebody changed the .env of Shop on the server meanwhile, so Sokmo left it alone. Compare its \
             DATABASE_URL with the one on the Environment tab."
        )
    );
    assert_eq!(Delivery::query().count().await?, 1);
    let used = runner.keys().into_iter().filter(|key| key == USE).count();
    assert_eq!(used, 1);
    assert_eq!(
        diary(&app, &world).await,
        format!(
            "tried to let {} reach its database directly. Its address from before is not in use again.",
            shop.domain
        )
    );
    assert_free(&shop).await?;
    assert_free(&zoo).await
}

// What can happen meanwhile.

#[laravel::test]
async fn a_worker_that_died_is_followed_by_one_that_goes_back(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let runner = working(&app);
    let world = world().await?;
    let mut shop = world.site("Shop").await?;
    let zoo = world.site("Zoo").await?;
    world.press(&app, "use").await.assert_redirect();
    let mut run = world.run().await?;
    let mut row = ServerTuningSite::query()
        .filter(ServerTuningSite::site_id.eq(shop.id))
        .first_or_fail()
        .await?;
    // It had written the new address, and then the panel was gone.
    update!(row {
        state: TunedState::Checking,
        holds_site: true,
        write_tried: true,
    })
    .await?;
    update!(shop {
        environment_pending_at: laravel::now(),
        environment_claimed: true
    })
    .await?;
    let died = laravel::str::uuid();
    update!(run {
        claim_id: Some(died),
        seen_at: laravel::now()
    })
    .await?;

    step(&app, &run).await;
    recovery::recover_lost_runs().await?;
    assert!(runner.keys().is_empty());
    queue.assert_pushed_times::<TuneServer>(1);

    app.travel(1.minute());
    recovery::recover_lost_runs().await?;
    queue.assert_pushed_times::<TuneServer>(2);
    let run = world.work(&app).await?;
    let rows = outcome(&run).await?;
    assert_eq!(
        states(&rows),
        [("Shop", TunedState::Kept), ("Zoo", TunedState::Untouched)]
    );
    assert_eq!(
        rows[0].2,
        "Sokmo stopped while it checked this site. The old address is back, and the app answers again."
    );
    assert_eq!(sent(&runner), [network(&shop)]);
    assert_free(&shop).await?;
    assert_free(&zoo).await
}

/// A worker can wait minutes for the job of a queue to end. It says all the time that it is alive.
#[laravel::test]
async fn a_long_restart_is_no_silence(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let mut remote = support::FakeRemote::new();
    let paused = remote.pause(USE);
    let runner = remote.install(&app);
    works(&runner);
    let world = world().await?;
    let shop = world.site("Shop").await?;
    world.press(&app, "use").await.assert_redirect();
    let run = world.run().await?;
    let meanwhile = async {
        paused.started.notified().await;
        let mut seen = world.run().await?.seen_at;
        for _ in 0..2 {
            // The restart takes 40 seconds more, and the worker says that it is alive every ten.
            app.travel(40.seconds());
            tokio::time::timeout(Duration::from_secs(15), async {
                while world.run().await.unwrap().seen_at == seen {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            })
            .await
            .expect("a sign of life");
            seen = world.run().await?.seen_at;
            recovery::recover_lost_runs().await?;
            step(&app, &run).await;
        }
        paused.resume.notify_one();
        Ok::<_, laravel::Error>(())
    };
    let (_, meanwhile) = tokio::join!(step(&app, &run), meanwhile);
    meanwhile?;
    let run = world.work(&app).await?;
    assert_eq!(run.state, TuningState::Done);
    assert_eq!(sent(&runner), [socket(&shop)]);
    assert_eq!(saved(&shop).await?, environment(&shop, &socket(&shop)));
    // One for the press, and one for the end of the run.
    queue.assert_pushed_times::<TuneServer>(2);
    Ok(())
}

#[laravel::test]
async fn a_worker_that_was_taken_over_saves_nothing(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut remote = support::FakeRemote::new();
    let paused = remote.pause(USE);
    let runner = remote.install(&app);
    works(&runner);
    let world = world().await?;
    let shop = world.site("Shop").await?;
    world.press(&app, "use").await.assert_redirect();
    let run = world.run().await?;
    let other = laravel::str::uuid();
    let taken = async {
        paused.started.notified().await;
        let mut run = world.run().await?;
        update!(run { claim_id: Some(other) }).await?;
        paused.resume.notify_one();
        Ok::<_, laravel::Error>(())
    };
    let (_, taken) = tokio::join!(step(&app, &run), taken);
    taken?;
    let run = world.run().await?;
    assert_eq!((run.claim_id, run.finished_at.is_none()), (Some(other), true));
    assert_eq!(saved(&shop).await?, environment(&shop, &network(&shop)));
    assert_eq!(outcome(&run).await?[0].1, TunedState::Checking);
    Ok(())
}

/// The panel stopped while it only looked, so whatever is on the server is not from this run.
#[laravel::test]
async fn a_worker_that_died_before_it_wrote_leads_back_to_the_look(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for theirs in [false, true] {
        let world = world().await?;
        let mut shop = world.site("Shop").await?;
        world.press(&app, "use").await.assert_redirect();
        let mut run = world.run().await?;
        let mut row = ServerTuningSite::query()
            .filter(ServerTuningSite::site_id.eq(shop.id))
            .first_or_fail()
            .await?;
        update!(row {
            state: TunedState::Checking,
            holds_site: true
        })
        .await?;
        update!(shop {
            environment_pending_at: laravel::now(),
            environment_claimed: true
        })
        .await?;
        update!(run {
            claim_id: Some(laravel::str::uuid()),
            seen_at: laravel::now()
        })
        .await?;
        let runner = support::FakeRemote::new().install(&app);
        if theirs {
            runner.on_key(WRITE, FakeResponse::exit(6).stderr(ENV_NOT_KNOWN));
        }
        works(&runner);
        app.travel(1.minute());
        step(&app, &run).await;
        // It is tried like at the first time, and never "put back" over a file that a person wrote.
        assert_eq!(sent(&runner), [socket(&shop)]);
        let rows = outcome(&run).await?;
        let state = if theirs { TunedState::Left } else { TunedState::Done };
        assert_eq!(rows[0].1, state, "{}", rows[0].2);
        assert_free(&shop).await?;
    }
    Ok(())
}

/// Its next command would come after the ones of the worker that has the run now.
#[laravel::test]
async fn a_worker_that_was_taken_over_sends_no_change_any_more(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for (undoing, at, not) in [
        (false, SIGN_IN, WRITE),
        (false, WRITE, USE),
        (true, "agent.version", WRITE),
        (true, WRITE, USE),
    ] {
        let world = world().await?;
        let shop = world.site("Shop").await?;
        world.press(&app, "use").await.assert_redirect();
        let run = world.run().await?;
        if undoing {
            let mut row = ServerTuningSite::query()
                .filter(ServerTuningSite::site_id.eq(shop.id))
                .first_or_fail()
                .await?;
            update!(row {
                state: TunedState::Undoing
            })
            .await?;
        }
        let mut remote = support::FakeRemote::new();
        let paused = remote.pause(at);
        let runner = remote.install(&app);
        works(&runner);
        let taken = async {
            paused.started.notified().await;
            let mut run = world.run().await?;
            update!(run {
                claim_id: Some(laravel::str::uuid())
            })
            .await?;
            loop {
                paused.resume.notify_one();
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            #[expect(unreachable_code)]
            Ok::<_, laravel::Error>(())
        };
        tokio::select! {
            () = step(&app, &run) => {}
            taken = taken => taken?,
        }
        assert!(runner.keys().contains(&at.to_owned()));
        assert!(
            !runner.keys().contains(&not.to_owned()),
            "{undoing} {at}: {:?}",
            runner.keys()
        );
        assert_eq!(saved(&shop).await?, environment(&shop, &network(&shop)));
    }
    Ok(())
}

/// A run whose site has either address, and a server that takes nothing any more.
async fn parked(app: &Application, world: &World) -> laravel::Result<ServerTuning> {
    let runner = support::FakeRemote::new().install(app);
    at_time(&runner, WRITE, 2, FakeResponse::exit(255));
    at_time(&runner, USE, 1, FakeResponse::exit(255));
    works(&runner);
    let run = world.tune(app, "use").await?;
    assert_eq!(outcome(&run).await?[0].1, TunedState::Undoing);
    Ok(run)
}

/// The way back would bring a setting into use that somebody saved without a restart.
#[laravel::test]
async fn settings_wait_until_the_old_address_is_back(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let world = world().await?;
    let shop = world.site("Shop").await?;
    let zoo = world.site("Zoo").await?;
    let run = parked(&app, &world).await?;
    let reason = "Sokmo still has to put the database address of this site back. Wait until that is done. The page \
                  Tuning of its server shows it.";
    let save = async |site: &Site| {
        app.post(format!("/sites/{}/environment", site.public_id))
            .signed_in_as(&world.owner)
            .json(json!({ "key": "MAIL_HOST", "value": "mail.example.com", "type": "config", "restart": false }))
            .await
    };
    save(&shop).await.assert_invalid_messages(&[("key", reason)]);
    app.post(format!("/sites/{}/environment/apply", shop.public_id))
        .signed_in_as(&world.owner)
        .await
        .assert_invalid_messages(&[("key", reason)]);
    app.post(format!("/sites/{}/database/password", shop.public_id))
        .signed_in_as(&world.owner)
        .await
        .assert_invalid_messages(&[("password", reason)]);
    assert_eq!(SitePasswordChange::query().count().await?, 0);
    save(&zoo).await.assert_redirect();

    working(&app);
    app.travel(1.minute());
    step(&app, &run).await;
    assert_eq!(world.run().await?.state, TuningState::Stopped);
    save(&shop).await.assert_redirect();
    Ok(())
}

#[laravel::test]
async fn a_site_that_is_removed_in_the_middle_of_its_change_stops_the_run(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let world = world().await?;
    let admin = world.site("Admin").await?;
    let shop = world.site("Shop").await?;
    let run = parked(&app, &world).await?;
    Site::query().filter(Site::id.eq(admin.id)).delete().await?;
    let runner = working(&app);
    app.travel(1.minute());
    step(&app, &run).await;
    let run = world.run().await?;
    assert_eq!(
        (run.state, run.error.as_deref()),
        (
            TuningState::Stopped,
            Some("Admin was removed while Sokmo changed its address.")
        )
    );
    assert_eq!(
        states(&outcome(&run).await?),
        [("Admin", TunedState::Left), ("Shop", TunedState::Untouched)]
    );
    assert!(sent(&runner).is_empty());
    assert_free(&shop).await
}

/// The way back would be over 1,000 sites long on the largest server that somebody has.
#[laravel::test]
async fn a_press_can_name_five_thousand_sites(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let world = world().await?;
    let shop = world.site("Shop").await?;
    let ids = |count: usize| -> Vec<Value> {
        let others = std::iter::repeat_with(|| json!(laravel::str::uuid())).take(count - 1);
        std::iter::once(json!(shop.public_id)).chain(others).collect()
    };
    world.press_for(&app, "use", ids(5001)).await.assert_invalid(&["sites"]);
    world.press_for(&app, "use", ids(5000)).await.assert_redirect();
    assert_eq!(outcome(&world.run().await?).await?.len(), 1);
    Ok(())
}

/// A saved address is not in use before the app was restarted.
#[laravel::test]
async fn an_address_that_the_app_has_not_taken_is_not_direct(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let world = world().await?;
    let mut shop = world.site("Shop").await?;
    let theirs = environment(&shop, &socket(&shop));
    let direct = async |world: &World| {
        let report = world.report(&app).await;
        (report["direct"].clone(), report["stay"].clone())
    };
    let waits = json!([{ "name": "Shop", "why": "unsaved" }]);
    update!(shop {
        environment: theirs.as_str(),
        environment_changes: vec!["DATABASE_URL".to_owned()],
    })
    .await?;
    assert_eq!(direct(&world).await, (json!(0), waits.clone()));
    // Nobody knows what a save that failed left behind.
    update!(shop {
        environment_changes: Vec::<String>::new(),
        environment_error: Some("The app did not restart."),
    })
    .await?;
    assert_eq!(direct(&world).await, (json!(0), waits));
    // Another setting that waits says nothing about the address.
    update!(shop {
        environment_changes: vec!["MAIL_HOST".to_owned()],
        environment_error: None::<String>,
    })
    .await?;
    assert_eq!(direct(&world).await, (json!(1), json!([])));
    Ok(())
}

/// Orders became certain after the page was shown, so nobody was told that it restarts.
#[laravel::test]
async fn a_press_changes_only_the_sites_that_the_page_showed(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = working(&app);
    let world = world().await?;
    let mut blog = world.site("Blog").await?;
    let orders = site_on(&world.team, &world.server, "Orders", Runtime::Rust).await?;
    let shop = world.site("Shop").await?;
    let id = |site: &Site| json!(site.public_id);
    // Blog was in the plan, and went down before the press.
    update!(blog {
        status: SiteStatus::Down
    })
    .await?;
    world
        .press_for(&app, "use", vec![id(&blog), id(&shop)])
        .await
        .assert_redirect();
    let run = world.work(&app).await?;
    let mut rows = outcome(&run).await?;
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(states(&rows), [("Blog", TunedState::Left), ("Shop", TunedState::Done)]);
    assert_eq!(rows[0].2, "The site did not answer any more.");
    assert_eq!(sent(&runner), [socket(&shop)]);
    let report = world.report(&app).await;
    assert_eq!(report["plan"].as_array().unwrap().len(), 1);
    assert_eq!(report["plan"][0]["name"], "Orders");
    world
        .press_for(&app, "use", vec![id(&shop)])
        .await
        .assert_invalid(&["tuning"]);

    // The same on the way back.
    world.tune(&app, "use").await?;
    world.press_for(&app, "back", vec![id(&orders)]).await.assert_redirect();
    world.work(&app).await?;
    assert_eq!(saved(&orders).await?, environment(&orders, &network(&orders)));
    assert_eq!(saved(&shop).await?, environment(&shop, &socket(&shop)));
    assert_eq!(world.report(&app).await["back"][0]["name"], "Shop");
    Ok(())
}

#[laravel::test]
async fn a_server_that_is_away_is_tried_again_and_its_sites_are_free(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    support::FakeRemote::new().refusing(PASSWORD).install(&app);
    let world = world().await?;
    let shop = world.site("Shop").await?;
    let run = world.tune(&app, "use").await?;
    assert_eq!(run.state, TuningState::Running);
    let waits = "Sokmo could not connect to web-1. It tries again by itself.";
    assert_eq!(run.error.as_deref(), Some(waits));
    assert_eq!(outcome(&run).await?[0].1, TunedState::Waiting);
    assert_free(&shop).await?;

    let jobs = queue.pushed::<TuneServer>().len();
    recovery::recover_lost_runs().await?;
    assert_eq!(queue.pushed::<TuneServer>().len(), jobs, "not every moment");
    app.travel(1.minute());
    recovery::recover_lost_runs().await?;
    assert_eq!(queue.pushed::<TuneServer>().len(), jobs + 1);

    working(&app);
    step(&app, &run).await;
    let run = world.work(&app).await?;
    assert_eq!((run.state, run.error), (TuningState::Done, None));
    assert_eq!(saved(&shop).await?, environment(&shop, &socket(&shop)));
    Ok(())
}

#[laravel::test]
async fn a_server_that_stays_away_ends_the_run_after_an_hour(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    support::FakeRemote::new().refusing("ssh").install(&app);
    let world = world().await?;
    let shop = world.site("Shop").await?;
    let run = world.tune(&app, "use").await?;
    app.travel(61.minutes());
    step(&app, &run).await;
    let run = world.run().await?;
    assert_eq!(run.state, TuningState::Stopped);
    assert_eq!(
        run.error.as_deref(),
        Some("Sokmo could not connect to web-1. It tried for an hour, and the sites that are left keep their address.")
    );
    assert_eq!(outcome(&run).await?[0].1, TunedState::Untouched);
    assert_free(&shop).await
}

#[laravel::test]
async fn an_old_address_that_is_not_back_yet_is_never_given_up(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    // The restart fails, and after it the server takes nothing any more.
    at_time(&runner, WRITE, 2, FakeResponse::exit(255));
    runner.on_key(USE, FakeResponse::exit(255));
    works(&runner);
    let world = world().await?;
    channel(&world.team).await?;
    let shop = world.site("Shop").await?;
    let run = world.tune(&app, "use").await?;
    assert_eq!(
        (run.state, outcome(&run).await?[0].1),
        (TuningState::Running, TunedState::Undoing)
    );
    assert_eq!(
        run.error.as_deref(),
        Some("Sokmo could not put the address of Shop back yet. It tries again by itself.")
    );
    assert_free(&shop).await?;
    assert_eq!(Delivery::query().count().await?, 1);

    support::FakeRemote::new().refusing("ssh").install(&app);
    app.travel(3.hours());
    step(&app, &run).await;
    assert_eq!(world.run().await?.state, TuningState::Running);
    assert_eq!(Delivery::query().count().await?, 1, "told once");

    let runner = working(&app);
    app.travel(1.hour());
    step(&app, &run).await;
    let run = world.run().await?;
    assert_eq!(
        (run.state, outcome(&run).await?[0].1),
        (TuningState::Stopped, TunedState::Kept)
    );
    assert_eq!(sent(&runner), [network(&shop)]);
    assert_free(&shop).await
}

#[laravel::test]
async fn two_presses_make_one_run(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let world = world().await?;
    world.site("Shop").await?;
    let (first, second) = tokio::join!(world.press(&app, "use"), world.press(&app, "use"));
    let refused = [&first, &second]
        .into_iter()
        .filter(|response| response.header("location").is_none())
        .count();
    assert_eq!(refused, 1);
    assert_eq!(ServerTuning::query().count().await?, 1);
    queue.assert_pushed_times::<TuneServer>(1);
    world.press(&app, "back").await.assert_invalid(&["tuning"]);
    Ok(())
}

#[laravel::test]
async fn a_site_that_changed_meanwhile_is_left_out(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = working(&app);
    let world = world().await?;
    let mut address = world.site("A").await?;
    let deploys = world.site("B").await?;
    let gone = world.site("C").await?;
    let mut mysql = world.site("D").await?;
    let last = world.site("E").await?;
    world.press(&app, "use").await.assert_redirect();
    let own = environment(&address, "postgres://acme:other@db.example.com/acme");
    update!(address {
        environment: own.as_str()
    })
    .await?;
    create!(Deployment {
        team_id: world.team.id,
        site_id: deploys.id,
        release_id: deploys.current_release_id.unwrap(),
        status: DeploymentStatus::Queued,
        trigger: Trigger::Manual,
        actor: "Asha",
    })
    .await?;
    Site::query().filter(Site::id.eq(gone.id)).delete().await?;
    update!(mysql { database_kind: "mysql" }).await?;

    let run = world.work(&app).await?;
    assert_eq!(run.state, TuningState::Done);
    let rows = outcome(&run).await?;
    let reasons: Vec<&str> = rows.iter().map(|(_, _, reason)| reason.as_str()).collect();
    assert_eq!(
        reasons,
        [
            "Its address was changed meanwhile.",
            "A deploy or another change was running.",
            "The site was removed.",
            "Its address was changed meanwhile.",
            ""
        ]
    );
    assert_eq!(
        rows.iter().filter(|(_, state, _)| *state == TunedState::Left).count(),
        4
    );
    assert_eq!(sent(&runner), [socket(&last)]);
    assert_eq!(saved(&address).await?, own);
    Ok(())
}

/// The minute's check frees a site whose environment update was lost. This one is not lost.
#[laravel::test]
async fn nobody_else_frees_a_site_that_a_run_holds(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let world = world().await?;
    let mut shop = world.site("Shop").await?;
    world.press(&app, "use").await.assert_redirect();
    update!(shop {
        environment_pending_at: laravel::now(),
        environment_claimed: true
    })
    .await?;
    let mut row = ServerTuningSite::query().first_or_fail().await?;
    update!(row {
        state: TunedState::Checking,
        holds_site: true
    })
    .await?;
    app.travel((recovery::ENVIRONMENT_LOST_AFTER_MINUTES + 5).minutes());
    recovery::recover_lost_runs().await?;
    let shop = Site::find_or_fail(shop.id).await?;
    assert!(shop.environment_claimed && shop.environment_error.is_none());
    Ok(())
}

// The way back.

#[laravel::test]
async fn go_back_takes_only_the_option_away(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let world = world().await?;
    let shop = world.site("Shop").await?;
    let mut born = world.site("Zoo").await?;
    let direct = environment(&born, &socket(&born));
    update!(born {
        environment: direct.as_str()
    })
    .await?;
    world.press(&app, "back").await.assert_invalid(&["tuning"]);
    working(&app);
    world.tune(&app, "use").await?;

    let runner = working(&app);
    let run = world.tune(&app, "back").await?;
    assert_eq!((run.state, run.direction), (TuningState::Done, TuningDirection::Back));
    assert_eq!(states(&outcome(&run).await?), [("Shop", TunedState::Done)]);
    assert_eq!(saved(&shop).await?, environment(&shop, &network(&shop)));
    assert_eq!(saved(&born).await?, direct, "it was made with this address");
    // Over the socket nobody noticed a wrong password, so it is tried where it counts.
    let tried = runner
        .history()
        .into_iter()
        .find(|command| command.key == SIGN_IN)
        .unwrap();
    assert!(stdin(&tried).starts_with("127.0.0.1\n"));
    let report = world.report(&app).await;
    assert_eq!(
        (&report["back"], &report["plan"][0]["name"]),
        (&json!([]), &json!("Shop"))
    );
    Ok(())
}

#[laravel::test(app = support::single_health_attempt)]
async fn a_way_back_that_does_not_work_keeps_the_direct_address(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let world = world().await?;
    let shop = world.site("Shop").await?;
    working(&app);
    world.tune(&app, "use").await?;
    let answers = [200, 503, 200].map(FakeHealth::Status);
    let runner = support::FakeRemote::new()
        .with_health(FakeHealthChecker::new(answers))
        .install(&app);
    works(&runner);
    let run = world.tune(&app, "back").await?;
    let rows = outcome(&run).await?;
    assert_eq!(rows[0].1, TunedState::Kept);
    assert!(
        rows[0].2.starts_with("With the address over the network, "),
        "{}",
        rows[0].2
    );
    assert!(
        rows[0]
            .2
            .ends_with("The direct address is back, and the app answers again.")
    );
    assert_eq!(sent(&runner), [network(&shop), socket(&shop)]);
    assert_eq!(saved(&shop).await?, environment(&shop, &socket(&shop)));
    Ok(())
}

#[laravel::test]
async fn an_address_that_somebody_changed_since_then_is_left_alone_and_named(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let world = world().await?;
    let mut option = world.site("Admin").await?;
    let mut moved = world.site("Blog").await?;
    let shop = world.site("Shop").await?;
    working(&app);
    world.tune(&app, "use").await?;

    let own = environment(&option, &format!("{}&sslmode=disable", socket(&option)));
    update!(option {
        environment: own.as_str()
    })
    .await?;
    // The database went to another server, with a login of the same name.
    let host = server_of(&world.team).await?;
    let there = environment(&moved, &network(&moved).replace("127.0.0.1", "10.0.0.7"));
    update!(moved {
        database: "server",
        database_server_id: Some(host.id),
        database_network: Some("private"),
        environment: there.as_str(),
    })
    .await?;
    let report = world.report(&app).await;
    assert_eq!(report["back"].as_array().unwrap().len(), 1);
    assert_eq!(report["changed_since"], json!(["Admin", "Blog"]));

    let runner = working(&app);
    let run = world.tune(&app, "back").await?;
    let mut rows = outcome(&run).await?;
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        states(&rows),
        [
            ("Admin", TunedState::Left),
            ("Blog", TunedState::Left),
            ("Shop", TunedState::Done)
        ]
    );
    assert_eq!(rows[0].2, "Its address was changed meanwhile.");
    assert_eq!(sent(&runner), [network(&shop)]);
    assert_eq!((saved(&option).await?, saved(&moved).await?), (own, there));
    Ok(())
}

/// The address of ours is still there, but the app does not read it any more.
#[laravel::test]
async fn go_back_asks_what_the_way_there_asked(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let world = world().await?;
    let mut admin = world.site("Admin").await?;
    let mut shop = world.site("Shop").await?;
    let zoo = world.site("Zoo").await?;
    let runner = working(&app);
    world.tune(&app, "use").await?;
    let own = |site: &Site| {
        environment(site, &socket(site)).replace(
            "DB_URL=\"${DATABASE_URL}\"",
            "DB_URL=postgres://acme:other@db.example.com/acme",
        )
    };
    let theirs = own(&admin);
    update!(admin {
        environment: theirs.as_str()
    })
    .await?;
    let report = world.report(&app).await;
    let names = |list: &Value| -> Vec<String> {
        let sites = list.as_array().unwrap().iter();
        sites.map(|site| site["name"].as_str().unwrap().to_owned()).collect()
    };
    assert_eq!(names(&report["back"]), ["Shop", "Zoo"]);
    assert_eq!(report["changed_since"], json!(["Admin"]));
    assert_eq!(report["direct"], 2);
    assert_eq!(report["stay"], json!([{ "name": "Admin", "why": "own_address" }]));

    // And once more when it is the turn of the site.
    world.press(&app, "back").await.assert_redirect();
    let theirs_too = own(&shop);
    update!(shop {
        environment: theirs_too.as_str()
    })
    .await?;
    let before = sent(&runner).len();
    let run = world.work(&app).await?;
    let mut rows = outcome(&run).await?;
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        states(&rows),
        [
            ("Admin", TunedState::Left),
            ("Shop", TunedState::Left),
            ("Zoo", TunedState::Done)
        ]
    );
    assert_eq!(sent(&runner)[before..], [network(&zoo)]);
    assert_eq!((saved(&admin).await?, saved(&shop).await?), (theirs, theirs_too));
    Ok(())
}

// After the change.

/// Whatever else writes or reads the address then goes the way of a site that was made today.
#[laravel::test]
async fn a_changed_site_has_the_line_of_a_new_one_and_keeps_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let world = world().await?;
    let shop = world.site("Shop").await?;
    let runner = working(&app);
    world.tune(&app, "use").await?;
    let mut made = world.site("Made").await?;
    let name = shop.database_name();
    let line = databases::socket_url(&name, PASSWORD);
    update!(made {
        environment: "DB_CONNECTION=pgsql\n"
    })
    .await?;
    app::actions::environments::set_database_url(&mut made, &line).await?;
    let address = |text: &str| -> Vec<String> {
        let lines = text.lines().filter(|line| line.contains("DATABASE_URL"));
        lines.map(str::to_owned).collect()
    };
    assert_eq!(address(&saved(&shop).await?), address(&saved(&made).await?));

    runner.on_key(
        "site.database.password",
        FakeResponse::ok()
            .stdout("sokmo:password-set")
            .stdout("sokmo:app-restarted"),
    );
    app.post(format!("/sites/{}/database/password", shop.public_id))
        .signed_in_as(&world.owner)
        .await
        .assert_redirect();
    let change = SitePasswordChange::latest(shop.id).await?.unwrap();
    let new = change.password.as_ref().unwrap().to_string();
    app.job(ChangeDatabasePassword { change_id: change.id })
        .await
        .assert_succeeded();
    let now = saved(&shop).await?;
    assert_eq!(now, environment(&shop, &socket(&shop)).replace(PASSWORD, &new));
    // And with the new password it can still go back.
    let run = world.tune(&app, "back").await?;
    assert_eq!(run.state, TuningState::Done);
    assert_eq!(
        saved(&shop).await?,
        environment(&shop, &network(&shop)).replace(PASSWORD, &new)
    );
    Ok(())
}

// Who, and where.

#[laravel::test]
async fn only_owners_and_admins_can_press(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for (role, allowed) in [
        (TeamRole::Viewer, false),
        (TeamRole::Deployer, false),
        (TeamRole::Admin, true),
        (TeamRole::Owner, true),
    ] {
        let (owner, team) = support::member(role).await?;
        let server = server_of(&team).await?;
        let world = World { owner, team, server };
        world.site("Shop").await?;
        assert_eq!(world.report(&app).await["plan"][0]["name"], "Shop");
        let response = world.press(&app, "use").await;
        if allowed {
            response.assert_redirect();
        } else {
            response.assert_forbidden();
        }
        assert_eq!(ServerTuning::latest(world.server.id).await?.is_some(), allowed);
        let (stranger, _) = support::owner().await?;
        let path = format!("/servers/{}/tuning", world.server.public_id);
        app.post(&path)
            .signed_in_as(&stranger)
            .json(json!({ "direction": "use", "sites": [] }))
            .await
            .assert_not_found();
    }
    Ok(())
}

#[laravel::test]
async fn a_server_that_cannot_change_says_why(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut world = world().await?;
    world.site("Shop").await?;
    assert_eq!(world.report(&app).await["problem"], Value::Null);
    update!(world.server { agent_version: Some("0.9.0") }).await?;
    let refused = async |world: &World, words: &str| {
        let problem = world.report(&app).await["problem"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        assert!(problem.contains(words), "{problem}");
        world.press(&app, "use").await.assert_invalid(&["tuning"]);
    };
    refused(&world, "This needs sokmo-agent 0.10.0 or later, and web-1 has 0.9.0.").await;
    update!(world.server { ssh_user: "root" }).await?;
    refused(&world, "still works over root").await;
    update!(world.server {
        ssh_user: "sokmo",
        agent_version: Some("0.16.0"),
        metrics_failed_at: laravel::now(),
        metrics_failures: 2,
    })
    .await?;
    refused(&world, "web-1 does not answer now.").await;
    update!(world.server { metrics_failures: 0, role: ServerRole::App }).await?;
    refused(
        &world,
        "There is no PostgreSQL on this server, so there is nothing to change here.",
    )
    .await;
    assert_eq!(world.report(&app).await["postgres"], false);
    update!(world.server {
        role: ServerRole::Database
    })
    .await?;
    refused(
        &world,
        "This server has databases and no sites, so there is nothing to change here.",
    )
    .await;
    assert_eq!(ServerTuning::query().count().await?, 0);
    Ok(())
}

#[laravel::test]
async fn the_page_shows_only_values_that_are_known(app: Application) -> laravel::Result<()> {
    let mut world = world().await?;
    let mut shop = world.site("Shop").await?;
    let nothing = json!({
        "database_memory": null, "connections": null, "php_processes": null, "php_code_cache": null
    });
    let report = world.report(&app).await;
    assert_eq!((&report["memory"], &report["values"]), (&Value::Null, &nothing));
    const MIB: i64 = 1024 * 1024;
    create!(ServerMetric {
        server_id: world.server.id,
        captured_at: laravel::now(),
        mem_total_bytes: Some(3900 * MIB),
    })
    .await?;
    let report = world.report(&app).await;
    assert_eq!(
        report["memory"],
        json!({ "total": 3900, "system": 384, "databases": 768, "two": false, "sites": 2748 })
    );
    assert_eq!(
        report["values"],
        json!({ "database_memory": 768, "connections": 150, "php_processes": 16, "php_code_cache": 256 })
    );
    // With 1 GB beside the panel, both places still name the same memory for the database.
    update!(world.server { runs_panel: true }).await?;
    let measured = || ServerMetric::query().filter(ServerMetric::server_id.eq(world.server.id));
    update!(measured() { mem_total_bytes: 961 * MIB }).await?;
    let small = world.report(&app).await;
    assert_eq!(
        small["memory"],
        json!({ "total": 961, "system": 321, "panel": 256, "databases": 128, "two": false, "sites": 256 })
    );
    assert_eq!(small["values"]["database_memory"], 128);
    update!(measured() { mem_total_bytes: 3900 * MIB }).await?;
    update!(world.server { runs_panel: false }).await?;
    // PostgreSQL reads these only at its start.
    update!(world.server {
        postgres_restart_pending: true
    })
    .await?;
    let waits = world.report(&app).await;
    assert_eq!(waits["memory"], Value::Null);
    assert_eq!(
        waits["values"],
        json!({ "database_memory": null, "connections": null, "php_processes": 16, "php_code_cache": 256 })
    );
    update!(world.server {
        postgres_restart_pending: false
    })
    .await?;
    // With a number of its own for the only site, the rule applies to nobody.
    let settings = sokmo_engine::php::settings::PhpSettings {
        processes: Some(12),
        ..Default::default()
    };
    update!(shop {
        php_settings: Some(laravel::db::Json(settings))
    })
    .await?;
    assert_eq!(world.report(&app).await["values"]["php_processes"], Value::Null);
    update!(world.server { tuning_error: Some("sysctl: refused") }).await?;
    let report = world.report(&app).await;
    assert_eq!((&report["memory"], &report["values"]), (&Value::Null, &nothing));
    Ok(())
}

#[laravel::test]
async fn forty_sites_ask_no_more_than_one(app: Application) -> laravel::Result<()> {
    let world = world().await?;
    let asked = std::sync::Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    laravel::db::listen(move |_| {
        count.fetch_add(1, Ordering::Relaxed);
    });
    let path = format!("/servers/{}/tuning", world.server.public_id);
    let questions = async || {
        let before = asked.load(Ordering::Relaxed);
        app.get(&path).acting_as(&world.owner).await.assert_ok();
        asked.load(Ordering::Relaxed) - before
    };
    world.site("Shop").await?;
    questions().await;
    let one = questions().await;
    for nth in 0..39 {
        world.site(&format!("Shop {nth}")).await?;
    }
    assert_eq!(questions().await, one);
    assert_eq!(world.report(&app).await["plan"].as_array().unwrap().len(), 40);
    Ok(())
}

/// The page takes this number from the panel, and the server gets it from this file.
#[test]
fn the_php_code_cache_is_the_one_that_sites_get() {
    let unit = include_str!("../../ops/templates/site-php-web.service");
    let cache = app::http::server_tuning::PHP_CODE_CACHE;
    assert!(unit.contains(&format!("-d opcache.memory_consumption={cache} ")));
}

// Nothing secret leaves.

#[laravel::test(app = support::database_queue)]
async fn no_address_and_no_password_stands_anywhere_else(app: Application) -> laravel::Result<()> {
    let world = world().await?;
    let admin = world.site("Admin").await?;
    world.site("Shop").await?;
    let runner = support::FakeRemote::new().install(&app);
    // What a command prints can hold the address too.
    at_time(
        &runner,
        USE,
        2,
        FakeResponse::exit(1).stderr(format!("{}\n", socket(&admin))),
    );
    works(&runner);
    let run = world.tune(&app, "use").await?;
    assert_eq!(run.state, TuningState::Stopped);
    for query in [
        "SELECT coalesce(string_agg(t::text, ' '), '') FROM server_tunings t",
        "SELECT coalesce(string_agg(t::text, ' '), '') FROM server_tuning_sites t",
        "SELECT coalesce(string_agg(t::text, ' '), '') FROM audit_logs t",
        "SELECT coalesce(string_agg(t::text, ' '), '') FROM jobs t",
        "SELECT coalesce(string_agg(t::text, ' '), '') FROM notification_deliveries t",
    ] {
        let (text,): (String,) = laravel::db::default_connection()?
            .query(query)
            .select_one_as()
            .await?
            .unwrap();
        assert!(!text.contains(PASSWORD) && !text.contains("postgres://"), "{query}");
    }
    Ok(())
}

async fn call(app: &Application, token: &str, tool: &str, arguments: Value) -> Value {
    let body = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": tool, "arguments": arguments },
    });
    let response = app
        .post("/mcp")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-06-18")
        .token(token)
        .body(body.to_string())
        .await;
    let answer = response.json();
    let text = answer.to_string();
    assert!(!text.contains(PASSWORD) && !text.contains("postgres://"));
    answer["result"].clone()
}

#[laravel::test]
async fn agents_read_the_plan_and_only_admins_let_them_use_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    working(&app);
    let world = world().await?;
    let shop = world.site("Shop").await?;
    let mut blog = world.site("Blog").await?;
    update!(blog { database_kind: "mysql" }).await?;
    let read = AccessToken::issue(&world.owner, "reader", TokenScope::Read).await?;
    let admin = AccessToken::issue(&world.owner, "admin", TokenScope::Admin).await?;
    let server = json!({ "server_id": world.server.id });
    let plan = call(&app, &read.plain_text, "server_tuning", server.clone()).await["structuredContent"].clone();
    assert_eq!(plan["can_change"], json!(["Shop"]));
    assert_eq!(
        plan["stay"],
        json!([{ "site": "Blog", "state": "stays", "reason": "MySQL" }])
    );
    assert_eq!((&plan["last_run"], &plan["refused"]), (&Value::Null, &Value::Null));

    let using = json!({ "server_id": world.server.id, "choice": "use" });
    let refused = call(&app, &read.plain_text, "apply_server_tuning", using.clone()).await;
    assert_eq!(ServerTuning::query().count().await?, 0, "{refused}");
    let begun = call(&app, &admin.plain_text, "apply_server_tuning", using).await;
    assert_eq!(begun["structuredContent"]["last_run"]["state"], "running", "{begun}");
    // Which sites it is about: nobody looked at a page before.
    assert_eq!(
        begun["structuredContent"]["last_run"]["sites"],
        json!([{ "site": "Shop", "state": "waiting", "reason": null }])
    );
    world.work(&app).await?;
    assert_eq!(saved(&shop).await?, environment(&shop, &socket(&shop)));
    let after = call(&app, &read.plain_text, "server_tuning", server).await["structuredContent"].clone();
    assert_eq!(
        (&after["direct"], &after["can_go_back"]),
        (&json!(["Shop"]), &json!(["Shop"]))
    );
    assert_eq!(after["last_run"]["sites"][0]["state"], "done");
    Ok(())
}

/// What the page counts on: these two forms, and nothing else, are ways that Sokmo knows.
#[laravel::test]
async fn the_way_of_a_site_is_one_of_two(app: Application) -> laravel::Result<()> {
    let world = world().await?;
    let mut shop = world.site("Shop").await?;
    assert_eq!(tuning::way(&shop), Some(tuning::Way::Network));
    let direct = environment(&shop, &socket(&shop));
    update!(shop {
        environment: direct.as_str()
    })
    .await?;
    assert_eq!(tuning::way(&shop), Some(tuning::Way::Socket));
    let other = direct.replace("/var/run/postgresql", "/run/postgresql");
    update!(shop {
        environment: other.as_str()
    })
    .await?;
    assert_eq!(tuning::way(&shop), None);
    assert_eq!(world.report(&app).await["stay"][0]["why"], "own_address");
    Ok(())
}
