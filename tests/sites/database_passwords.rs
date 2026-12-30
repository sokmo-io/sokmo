mod repairs;

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::support::{self, SignsIn as _};

use app::actions::{
    deployments::{self, Actor},
    recovery,
};
use app::http::resources::DiaryEntry;
use app::jobs::ChangeDatabasePassword;
use app::models::{
    AuditLog, Deployment, DeploymentStatus, PasswordChangeState, Runtime, Server, ServerRole, SetupStatus, Site,
    SitePasswordChange, Team, TeamRole, Trigger, User,
};
use app::notifications::{Channel, ChannelKind, ChannelSecrets, Delivery, EventType};
use laravel::db;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use sokmo_engine::{
    ENV_KEY_MOVED, ENV_NOT_KNOWN, ENV_UNCHANGED, FakeHealth, FakeHealthChecker, FakeResponse, FakeRunner, RemoteCommand,
};

const OLD: &str = "OldOldOldOldOldOldOldOldOldOld12";
const SWITCH: &str = "site.database.password";
const SIGN_IN: &str = "site.database.sign_in";
const SOCKET: &str = "?host=/var/run/postgresql";

fn switched() -> FakeResponse {
    FakeResponse::ok()
        .stdout("sokmo:password-set")
        .stdout("sokmo:app-restarted")
}

fn stdin(command: &RemoteCommand) -> String {
    String::from_utf8(command.stdin.clone().unwrap_or_default()).unwrap()
}

fn agent(runner: &FakeRunner, version: &str) {
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout(format!("sokmo-agent {version} protocol 1 configured")),
    );
}

/// PostgreSQL gets the password, the app restarts, and the login works at the network address.
fn takes_it(runner: &FakeRunner) {
    runner.on_key(SWITCH, switched());
    runner.on_key(SIGN_IN, FakeResponse::ok().stdout("1"));
}

/// Another answer for only the `nth` command with this key.
fn at_time(runner: &FakeRunner, key: &'static str, nth: usize, answer: FakeResponse) {
    let count = AtomicUsize::new(0);
    runner.on(
        move |command| command.key == key && count.fetch_add(1, Ordering::Relaxed) + 1 == nth,
        answer,
    );
}

/// A live site with the login that Sokmo made, on a server that can change its password.
async fn live() -> laravel::Result<(User, Site)> {
    let (owner, team) = support::owner().await?;
    Ok((owner, live_in(&team).await?))
}

async fn live_in(team: &Team) -> laravel::Result<Site> {
    let (mut site, _) = support::site_with_releases(team, 1).await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    let keys = app::services::ssh_keys::generate("sokmo@test")?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: &keys.private_key,
        agent_version: Some("0.15.0"),
    })
    .await?;
    let name = site.database_name();
    let url = format!("postgres://{name}:{OLD}@127.0.0.1:5432/{name}");
    update!(site {
        setup_status: SetupStatus::Ok,
        environment: format!("APP_KEY=kept\nDATABASE_URL={url}\nREAD_URL={url}?pool=2\nOTHER=1\n"),
    })
    .await?;
    Ok(site)
}

/// The same site, with an app that comes over the socket of PostgreSQL.
async fn live_on_the_socket() -> laravel::Result<(User, Site)> {
    let (owner, mut site) = live().await?;
    let name = site.database_name();
    let url = format!("postgres://{name}:{OLD}@127.0.0.1:5432/{name}{SOCKET}");
    update!(site {
        environment: format!("APP_KEY=kept\nDATABASE_URL={url}\nREAD_URL={url}&pool=2\nOTHER=1\n"),
    })
    .await?;
    Ok((owner, site))
}

async fn press(app: &Application, user: &User, site: &Site) -> laravel::testing::TestResponse {
    app.post(format!("/sites/{}/database/password", site.public_id))
        .signed_in_as(user)
        .await
}

async fn change(site: &Site) -> laravel::Result<SitePasswordChange> {
    Ok(SitePasswordChange::latest(site.id).await?.expect("a change"))
}

/// Presses the button, and returns the change with its new password.
async fn asked(app: &Application, user: &User, site: &Site) -> laravel::Result<(SitePasswordChange, String)> {
    press(app, user, site).await.assert_redirect();
    let change = change(site).await?;
    let new = change.password.as_ref().expect("a new password").to_string();
    Ok((change, new))
}

async fn run(app: &Application, change: &SitePasswordChange) {
    app.job(ChangeDatabasePassword { change_id: change.id })
        .await
        .assert_succeeded();
}

/// The password that PostgreSQL and the `.env` on the server got last.
fn last_places(runner: &FakeRunner) -> (Option<String>, Option<String>) {
    let (mut database, mut env) = (None, None);
    for command in runner.history() {
        let text = stdin(&command);
        match command.key.as_str() {
            "site.database" | SWITCH | "database.grant" => {
                let password = text
                    .split_once("\"password\":\"")
                    .map(|(_, rest)| rest[..32].to_owned());
                database = password.or(database);
            }
            "site.env" => {
                let line = text.lines().find(|line| line.starts_with("DATABASE_URL=")).unwrap();
                env = Some(line.split(':').nth(2).unwrap().split('@').next().unwrap().to_owned());
            }
            _ => {}
        }
    }
    (database, env)
}

fn assert_places(runner: &FakeRunner, password: &str) {
    let both = Some(password.to_owned());
    assert_eq!(last_places(runner), (both.clone(), both));
}

/// The site is free again, and still has the old password in the panel.
async fn assert_kept(site: &Site, words: &str) -> laravel::Result<()> {
    let (site, change) = (Site::find_or_fail(site.id).await?, change(site).await?);
    assert_eq!(change.state, PasswordChangeState::Kept);
    let error = change.error.unwrap_or_default();
    assert!(error.contains(words), "{error}");
    assert!(change.password.is_none() && change.finished_at.is_some() && !change.holds_site);
    assert!(site.environment_pending_at.is_none() && !site.environment_claimed);
    assert_eq!(site.environment.as_deref().unwrap().matches(OLD).count(), 2);
    Ok(())
}

async fn diary(site: &Site) -> laravel::Result<Vec<AuditLog>> {
    AuditLog::query()
        .filter(AuditLog::team_id.eq(site.team_id) & AuditLog::action.eq("site.database_password"))
        .order_by(AuditLog::id)
        .get()
        .await
}

#[laravel::test]
async fn the_app_gets_a_new_password_everywhere_and_nobody_reads_it(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner, "0.15.0");
    takes_it(&runner);
    let (owner, site) = live().await?;
    let (first, new) = asked(&app, &owner, &site).await?;
    assert!(new.len() == 32 && new.bytes().all(|b| b.is_ascii_alphanumeric()) && new != OLD);
    queue.assert_pushed_times::<ChangeDatabasePassword>(1);
    assert!(runner.keys().is_empty());

    let path = format!("/sites/{}/database", site.public_id);
    let page = support::assert_page_hides(&app, &owner, &path, &[&new, OLD]).await;
    let shown = page.json()["props"]["database_login_change"].clone();
    assert_eq!((&shown["state"], &shown["waiting"]), (&json!("queued"), &json!(false)));

    run(&app, &first).await;
    assert_eq!(
        runner.keys(),
        [
            "agent.version",
            "site.app_key",
            "site.app_key",
            "site.env",
            "site.command",
            "site.database",
            "site.app_key",
            "site.env",
            SWITCH,
            "site.status",
            SIGN_IN,
            "site.command"
        ]
    );
    assert_places(&runner, &new);
    let history = runner.history();
    // The old one is set first, to see that the way back works.
    assert!(stdin(&history[5]).contains(OLD));
    // No other command, and no other connection, between the password and the restart.
    let switch = &history[8];
    let id = site.id;
    let set = switch.script.find(&format!("db create {id}\n")).unwrap();
    assert!(
        set < switch
            .script
            .find(&format!("unit {id} restart environment </dev/null"))
            .unwrap()
    );
    for command in &history {
        for secret in [OLD, new.as_str()] {
            assert!(!command.script.contains(secret) && !command.display.contains(secret));
        }
    }

    let (site, done) = (Site::find_or_fail(site.id).await?, change(&site).await?);
    assert_eq!(done.state, PasswordChangeState::Done);
    assert!(done.password.is_none() && done.error.is_none() && done.finished_at.is_some());
    assert!(site.environment_pending_at.is_none() && !site.environment_claimed);
    let environment = site.environment.as_deref().unwrap();
    assert!(!environment.contains(OLD));
    assert_eq!(environment.matches(&new).count(), 2);
    assert!(environment.starts_with("APP_KEY=kept\n") && environment.ends_with("OTHER=1\n"));

    let entries = diary(&site).await?;
    let raw = serde_json::to_string(&entries)?;
    assert!(!raw.contains(&new) && !raw.contains(OLD));
    let lines = DiaryEntry::for_team(site.team_id, entries, true).await?;
    let words: Vec<_> = lines.iter().map(|line| line.text.as_str()).collect();
    assert_eq!(
        words,
        [
            format!("asked for a new database password for {}.", site.domain),
            format!("gave the database of {} a new password.", site.domain),
        ]
    );
    // Sent twice, it does nothing more.
    let ran = runner.keys().len();
    run(&app, &first).await;
    assert_eq!(runner.keys().len(), ran);
    Ok(())
}

/// Over the socket PostgreSQL does not look at the password, so the app would work with a wrong one.
#[laravel::test]
async fn a_new_password_is_tried_over_the_network_when_the_app_uses_the_socket(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner, "0.15.0");
    let full = FakeResponse::exit(2).stdout("FATAL:  sorry, too many clients already");
    at_time(&runner, SIGN_IN, 1, full);
    takes_it(&runner);
    let (owner, site) = live_on_the_socket().await?;
    let (first, new) = asked(&app, &owner, &site).await?;
    run(&app, &first).await;
    assert_eq!(change(&site).await?.state, PasswordChangeState::Done);
    let tried: Vec<_> = runner
        .history()
        .iter()
        .filter(|c| c.key == SIGN_IN)
        .map(stdin)
        .collect();
    let name = site.database_name();
    let network = format!("127.0.0.1\n5432\n{name}\n{name}\n{new}\n\n\n");
    assert_eq!(tried, [network.clone(), network]);
    assert_places(&runner, &new);
    let site = Site::find_or_fail(site.id).await?;
    let environment = site.environment.as_deref().unwrap();
    assert_eq!(
        (environment.matches(&new).count(), environment.matches(SOCKET).count()),
        (2, 2)
    );
    assert!(!environment.contains(OLD));
    Ok(())
}

/// The app itself may notice nothing: it is on the socket, or its health page asks no database.
#[laravel::test]
async fn a_password_that_postgresql_refuses_goes_back(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let refused = "FATAL:  password authentication failed for user \"shop\"";
    for (socket, said, tries) in [(true, refused, 1), (false, refused, 1), (true, "", 3)] {
        let runner = support::FakeRemote::new().install(&app);
        agent(&runner, "0.15.0");
        runner.on_key(SIGN_IN, FakeResponse::exit(2).stdout(said));
        takes_it(&runner);
        let (owner, site) = if socket {
            live_on_the_socket().await?
        } else {
            live().await?
        };
        let (first, _) = asked(&app, &owner, &site).await?;
        run(&app, &first).await;
        let tried = runner.keys().iter().filter(|key| *key == SIGN_IN).count();
        assert_eq!(tried, tries, "{said}");
        assert_places(&runner, OLD);
        assert_kept(
            &site,
            "PostgreSQL did not take the new password. The old password is back",
        )
        .await?;
    }
    Ok(())
}

/// sudo and ssh write their own remarks on the error stream.
#[laravel::test]
async fn a_remark_beside_the_answer_does_not_undo_a_good_password(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let remark = "sudo: unable to resolve host shop: Name or service not known";
    for (answer, state, tries) in [
        (FakeResponse::ok().stderr(remark), PasswordChangeState::Done, 1),
        (FakeResponse::exit(1).stderr(remark), PasswordChangeState::Kept, 3),
        (FakeResponse::exit(1), PasswordChangeState::Kept, 3),
    ] {
        let runner = support::FakeRemote::new().install(&app);
        agent(&runner, "0.15.0");
        runner.on_key(SIGN_IN, answer.stdout("1"));
        takes_it(&runner);
        let (owner, site) = live_on_the_socket().await?;
        let (first, _) = asked(&app, &owner, &site).await?;
        run(&app, &first).await;
        assert_eq!(change(&site).await?.state, state);
        assert_eq!(runner.keys().iter().filter(|key| *key == SIGN_IN).count(), tries);
    }
    Ok(())
}

/// PostgreSQL would get the new password, and the address would keep the old one.
#[laravel::test]
async fn a_password_that_sokmo_cannot_write_is_refused_with_the_reason(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    let (owner, mut site) = live().await?;
    let name = site.database_name();
    let encoded = OLD.replacen('O', "%4F", 1);
    let network = "127.0.0.1:5432";
    let socket = "%2Fvar%2Frun%2Fpostgresql";
    let signs = "is written with % signs";
    let options = "names a user or a password after the question mark";
    let good = format!("postgres://{name}:{OLD}@{network}/{name}{SOCKET}");
    // The same database, at the address of the server that visitors use.
    let public = Server::find_or_fail(site.server_id).await?.ip_address;
    let outside = format!("postgres://{name}:{OLD}@{public}:5432/{name}");
    for (php, environment, words) in [
        (
            false,
            format!("DATABASE_URL=postgres://{name}:{encoded}@{network}/{name}"),
            signs,
        ),
        (
            false,
            format!("DATABASE_URL=postgres://{name}:{encoded}@{socket}/{name}"),
            signs,
        ),
        (false, format!("DATABASE_URL={good}&password={OLD}"), options),
        (false, format!("DATABASE_URL={good}&password=my-own"), options),
        (false, format!("DATABASE_URL={good}&user={name}"), options),
        // The login itself cannot be told from these two.
        (false, format!("DATABASE_URL={good}&password=a+b"), options),
        (false, format!("DATABASE_URL={good}&user="), options),
        (true, format!("DATABASE_URL={good}&username={name}"), options),
        (
            true,
            format!("DATABASE_URL={good}\nDB_URL={outside}?password={OLD}"),
            options,
        ),
        // Written without the sign it would still be a password that a person chose.
        (
            false,
            format!("DATABASE_URL=postgres://{name}:my%40own@{network}/{name}"),
            "does not use the login that Sokmo made",
        ),
        // PHP can have an address of its own there.
        (
            true,
            format!("DATABASE_URL={good}\nDB_URL={good}&password={OLD}"),
            options,
        ),
        (
            true,
            format!("DATABASE_URL={good}\nDB_URL=postgres://{name}:{encoded}@{network}/{name}{SOCKET}"),
            signs,
        ),
        (
            true,
            format!("DATABASE_URL={good}\nDB_URL=pgsql://{name}:{encoded}@{network}/{name}"),
            signs,
        ),
    ] {
        update!(site {
            runtime: if php { Runtime::Php } else { Runtime::Rust },
            environment: environment.as_str(),
        })
        .await?;
        let refused = app
            .post(format!("/sites/{}/database/password", site.public_id))
            .signed_in_as(&owner)
            .json(json!({}))
            .await;
        refused.assert_status(422);
        assert!(refused.text().contains(words), "{environment}: {}", refused.text());
        app.travel(1.minute());
    }
    queue.assert_nothing_pushed();
    assert!(runner.keys().is_empty());
    // An option that this language does not know, and another database in the other key.
    for (php, environment) in [
        (false, format!("DATABASE_URL={good}&username=web")),
        (true, format!("DATABASE_URL={good}\nDB_URL={outside}")),
        (
            true,
            format!("DATABASE_URL={good}\nDB_URL=postgres://a:{encoded}@db.example.com/a?password=b"),
        ),
        (true, format!("DATABASE_URL={good}\nDB_URL=\"${{DATABASE_URL}}\"")),
    ] {
        let (owner, mut site) = live().await?;
        let here = Server::find_or_fail(site.server_id).await?.ip_address;
        let environment = environment
            .replace(&name, &site.database_name())
            .replace(&public.to_string(), &here.to_string());
        update!(site {
            runtime: if php { Runtime::Php } else { Runtime::Rust },
            environment: environment.as_str(),
        })
        .await?;
        press(&app, &owner, &site).await.assert_valid(&["password"]);
        assert!(SitePasswordChange::latest(site.id).await?.is_some(), "{environment}");
    }
    Ok(())
}

#[laravel::test(app = support::single_health_attempt)]
async fn an_app_that_does_not_answer_gets_its_old_password_back(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    // Before, with the new password, and with the old one again.
    let answers = [200, 503, 200].map(FakeHealth::Status);
    let runner = support::FakeRemote::new()
        .with_health(FakeHealthChecker::new(answers))
        .install(&app);
    agent(&runner, "0.15.0");
    takes_it(&runner);
    let (owner, site) = live().await?;
    let (first, new) = asked(&app, &owner, &site).await?;
    run(&app, &first).await;
    let set: Vec<_> = runner.history().iter().filter(|c| c.key == SWITCH).map(stdin).collect();
    assert_eq!(set.len(), 2);
    assert!(set[0].contains(&new) && set[1].contains(OLD));
    assert_places(&runner, OLD);
    assert_kept(
        &site,
        "did not answer with 200. The old password is back, and the app works with it.",
    )
    .await?;
    let last = diary(&site).await?.pop().unwrap();
    assert_eq!(last.result, "failed");
    let raw = serde_json::to_string(&last)?;
    assert!(raw.contains("The old password is back") && !raw.contains(OLD) && !raw.contains(&new));
    Ok(())
}

#[laravel::test(app = support::single_health_attempt)]
async fn an_app_that_stays_down_is_said_to_have_its_old_password(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let answers = [200, 503].map(FakeHealth::Status);
    let runner = support::FakeRemote::new()
        .with_health(FakeHealthChecker::new(answers))
        .install(&app);
    agent(&runner, "0.15.0");
    takes_it(&runner);
    let (owner, site) = live().await?;
    let (first, _) = asked(&app, &owner, &site).await?;
    run(&app, &first).await;
    assert_places(&runner, OLD);
    assert_kept(&site, "but the app does not answer. Look at its logs.").await
}

#[laravel::test]
async fn an_app_that_cannot_open_its_database_goes_back(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner, "0.15.0");
    takes_it(&runner);
    // The health page answers, but `migrate:status` fails once the new password is there.
    at_time(&runner, "site.command", 2, FakeResponse::exit(1));
    let (owner, site) = live().await?;
    let (first, _) = asked(&app, &owner, &site).await?;
    run(&app, &first).await;
    assert_places(&runner, OLD);
    assert_kept(&site, "the app could not open its database. The old password is back").await
}

#[laravel::test]
async fn nothing_changes_when_postgresql_refuses_or_the_app_is_down(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, site) = live().await?;
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner, "0.15.0");
    runner.on_key("site.database", FakeResponse::exit(1).stderr(OLD));
    let (first, _) = asked(&app, &owner, &site).await?;
    run(&app, &first).await;
    assert!(!runner.keys().iter().any(|key| key == SWITCH));
    assert_eq!(last_places(&runner).1.as_deref(), Some(OLD));
    assert_kept(
        &site,
        "PostgreSQL did not take a password from Sokmo. Nothing was changed.",
    )
    .await?;

    let runner = support::FakeRemote::new()
        .with_health(FakeHealthChecker::always(503))
        .install(&app);
    agent(&runner, "0.15.0");
    let (second, _) = asked(&app, &owner, &site).await?;
    run(&app, &second).await;
    assert_eq!(runner.keys(), ["agent.version", "site.app_key"]);
    assert_kept(&site, "does not answer with 200 now").await?;

    support::FakeRemote::new().refusing(OLD).install(&app);
    let (third, _) = asked(&app, &owner, &site).await?;
    run(&app, &third).await;
    assert_kept(&site, "could not connect to").await
}

#[laravel::test]
async fn a_failure_at_any_step_puts_the_old_password_back(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, site) = live().await?;
    let refused = || FakeResponse::exit(1).stderr("made-up output");
    let not_started = FakeResponse::ok()
        .stdout("sokmo:password-set")
        .stdout("sokmo:app-not-restarted");
    for (key, answer, words) in [
        ("site.env", refused(), "could not write the environment"),
        (SWITCH, refused(), "The new password could not be set."),
        // The connection broke after PostgreSQL had it.
        (
            SWITCH,
            refused().stdout("sokmo:password-set"),
            "The new password could not be set.",
        ),
        (SWITCH, not_started, "The app did not restart with the new password."),
    ] {
        let runner = support::FakeRemote::new().install(&app);
        agent(&runner, "0.15.0");
        // The first time, the environment is only compared.
        at_time(&runner, key, if key == "site.env" { 2 } else { 1 }, answer);
        takes_it(&runner);
        let (first, _) = asked(&app, &owner, &site).await?;
        run(&app, &first).await;
        assert_places(&runner, OLD);
        assert_kept(&site, words).await?;
        let error = change(&site).await?.error.unwrap();
        assert!(error.contains("The old password is back") && !error.contains("made-up"));
        app.travel(5.minutes());
    }
    Ok(())
}

/// The look at the start takes the key. After that, only the same one may be there, in whatever form.
#[laravel::test]
async fn the_key_line_is_read_as_the_app_reads_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for (line, same) in [("export APP_KEY='kept' # production", true), ("APP_KEY=other1", false)] {
        let (owner, site) = live().await?;
        let runner = support::FakeRemote::new().install(&app);
        agent(&runner, "0.15.0");
        let looks = AtomicUsize::new(0);
        runner.on(
            move |command| command.key == "site.app_key" && (same || looks.fetch_add(1, Ordering::Relaxed) > 1),
            FakeResponse::ok().stdout(format!("7:{line}")),
        );
        takes_it(&runner);
        let (first, new) = asked(&app, &owner, &site).await?;
        run(&app, &first).await;
        if same {
            assert_places(&runner, &new);
            assert_eq!(change(&site).await?.state, PasswordChangeState::Done);
        } else {
            assert_kept(&site, "The .env on the server has other settings than Sokmo.").await?;
            assert!(!runner.keys().iter().any(|key| key == SWITCH));
            assert_eq!(runner.keys().iter().filter(|key| *key == "site.env").count(), 1);
        }
    }
    Ok(())
}

/// Somebody writes the same key in another form between the look and the write.
#[laravel::test]
async fn other_quotes_around_the_key_never_end_the_way_back(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for settles in [true, false] {
        let (owner, site) = live().await?;
        let runner = support::FakeRemote::new().install(&app);
        agent(&runner, "0.15.0");
        runner.on_key("site.app_key", FakeResponse::ok().stdout("1:APP_KEY=\"kept\""));
        // The first two are the look at the start and the new password.
        let writes = AtomicUsize::new(0);
        runner.on(
            move |command| {
                let nth = command.key == "site.env" && writes.fetch_add(1, Ordering::Relaxed) > 1;
                nth && (!settles || writes.load(Ordering::Relaxed) == 3)
            },
            FakeResponse::exit(7).stderr(ENV_KEY_MOVED).stderr(ENV_UNCHANGED),
        );
        at_time(&runner, SWITCH, 1, FakeResponse::exit(1));
        takes_it(&runner);
        let (first, _) = asked(&app, &owner, &site).await?;
        run(&app, &first).await;
        if settles {
            assert_places(&runner, OLD);
            assert_kept(&site, "The old password is back, and the app works with it.").await?;
        } else {
            // It is tried again later, so both passwords are still known.
            let open = change(&site).await?;
            assert_eq!(open.state, PasswordChangeState::Undoing);
            assert!(open.password.is_some() && open.finished_at.is_none());
        }
    }
    Ok(())
}

#[laravel::test]
async fn a_server_that_goes_away_gets_the_old_password_later(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, site) = live().await?;
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner, "0.15.0");
    runner.on_key(SWITCH, FakeResponse::exit(255));
    let (first, new) = asked(&app, &owner, &site).await?;
    run(&app, &first).await;

    // The site is free, so that somebody can work on it, and the page says what is open.
    let stuck = change(&site).await?;
    assert_eq!(stuck.state, PasswordChangeState::Undoing);
    assert!(!stuck.holds_site && stuck.finished_at.is_none() && stuck.told_at.is_some());
    assert!(Site::find_or_fail(site.id).await?.environment_pending_at.is_none());
    let path = format!("/sites/{}/database", site.public_id);
    let page = support::assert_page_hides(&app, &owner, &path, &[&new, OLD]).await;
    assert_eq!(page.json()["props"]["database_login_change"]["waiting"], json!(true));
    press(&app, &owner, &site).await.assert_invalid(&["password"]);

    // Too soon.
    recovery::recover_lost_runs().await?;
    queue.assert_pushed_times::<ChangeDatabasePassword>(1);
    app.travel(1.minute());
    recovery::recover_lost_runs().await?;
    queue.assert_pushed_times::<ChangeDatabasePassword>(2);
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner, "0.15.0");
    takes_it(&runner);
    run(&app, &first).await;
    assert_places(&runner, OLD);
    assert_kept(&site, "The old password is back, and the app works with it.").await?;
    app.travel(1.hour());
    recovery::recover_lost_runs().await?;
    queue.assert_pushed_times::<ChangeDatabasePassword>(2);
    Ok(())
}

async fn statement(sql: &'static str) -> laravel::Result<()> {
    db::default_connection()?.query(sql).statement().await?;
    Ok(())
}

async fn hears_of_trouble(team_id: u64) -> laravel::Result<()> {
    let url = "https://hooks.slack.com/services/T0/B0/alerts".to_owned();
    create!(Channel {
        team_id,
        kind: ChannelKind::Slack,
        name: "Alerts",
        target: "hooks.slack.com/…",
        secrets: (ChannelSecrets::Slack { url }),
        events: vec![EventType::EnvironmentFailed],
    })
    .await?;
    Ok(())
}

#[laravel::test(app = support::single_health_attempt)]
async fn an_alert_that_could_not_be_written_is_written_later_without_touching_the_app(
    app: Application,
) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, site) = live().await?;
    hears_of_trouble(site.team_id).await?;
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner, "0.15.0");
    runner.on_key(SWITCH, FakeResponse::exit(255));
    let (first, _) = asked(&app, &owner, &site).await?;
    let refused = async |change: &SitePasswordChange| {
        statement("ALTER TABLE notification_deliveries ADD CONSTRAINT refused CHECK (false) NOT VALID").await?;
        run(&app, change).await;
        recovery::recover_lost_runs().await?;
        assert_eq!(Delivery::query().count().await?, 0);
        statement("ALTER TABLE notification_deliveries DROP CONSTRAINT refused").await
    };
    let free = async || Ok::<_, laravel::Error>(Site::find_or_fail(site.id).await?.environment_pending_at.is_none());

    refused(&first).await?;
    let open = change(&site).await?;
    assert!(open.finished_at.is_none() && open.told_at.is_none());
    assert!(!open.holds_site && free().await?, "a deploy can start");
    for _ in 0..2 {
        recovery::recover_lost_runs().await?;
        assert_eq!(Delivery::query().count().await?, 1);
    }
    assert!(change(&site).await?.told_at.is_some());
    Delivery::query().delete().await?;

    // The app does not answer with its old password either: that alert goes the same way.
    let runner = support::FakeRemote::new()
        .with_health(FakeHealthChecker::always(500))
        .install(&app);
    agent(&runner, "0.15.0");
    takes_it(&runner);
    app.travel(1.minute());
    refused(&first).await?;
    assert!(change(&site).await?.finished_at.is_some() && free().await?);
    let commands = runner.keys().len();
    app.travel(1.minute());
    for _ in 0..2 {
        run(&app, &first).await;
        recovery::recover_lost_runs().await?;
        assert_eq!(Delivery::query().count().await?, 1);
    }
    let sent = Delivery::query().first_or_fail().await?;
    assert!(
        sent.message.text.contains("the app does not answer"),
        "{}",
        sent.message.text
    );
    assert_eq!(runner.keys().len(), commands, "the app is not restarted again");
    Ok(())
}

#[laravel::test]
async fn a_run_that_died_is_taken_up_and_goes_back(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, site) = live().await?;
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner, "0.15.0");
    takes_it(&runner);
    let (mut first, _) = asked(&app, &owner, &site).await?;
    let died = laravel::str::uuid();
    update!(first {
        state: PasswordChangeState::Running,
        claim_id: Some(died),
        seen_at: laravel::now(),
    })
    .await?;
    // A run that says it is alive is left alone.
    run(&app, &first).await;
    recovery::recover_lost_runs().await?;
    assert!(runner.keys().is_empty());
    queue.assert_pushed_times::<ChangeDatabasePassword>(1);

    app.travel(1.minute());
    recovery::recover_lost_runs().await?;
    queue.assert_pushed_times::<ChangeDatabasePassword>(2);
    run(&app, &first).await;
    assert_places(&runner, OLD);
    assert_kept(
        &site,
        "Sokmo stopped before the new password was in use. The old password is back",
    )
    .await
}

/// The panel's database can come from a copy of the moment when a password changed. The server went on since.
#[laravel::test]
async fn a_change_from_an_older_copy_of_the_panel_leaves_newer_settings_alone(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    for state in [
        PasswordChangeState::Queued,
        PasswordChangeState::Running,
        PasswordChangeState::Undoing,
    ] {
        let (owner, site) = live().await?;
        let runner = support::FakeRemote::new().install(&app);
        agent(&runner, "0.15.0");
        takes_it(&runner);
        runner.on(
            |command| command.key == "site.env" && command.script.contains(ENV_NOT_KNOWN),
            FakeResponse::exit(6).stderr(ENV_NOT_KNOWN),
        );
        let (mut first, new) = asked(&app, &owner, &site).await?;
        update!(first { state: state }).await?;
        app.travel(1.minute());
        recovery::recover_lost_runs().await?;
        run(&app, &first).await;

        // Neither the login nor the app is touched, and the script knows only what the panel wrote itself.
        let keys = runner.keys();
        assert!(
            !keys.iter().any(|key| key == SWITCH || key == "site.database"),
            "{state:?} {keys:?}"
        );
        let env = runner
            .history()
            .into_iter()
            .find(|command| command.key == "site.env")
            .unwrap();
        let known = if state == PasswordChangeState::Queued { 1 } else { 2 };
        let hashes = env.script.lines().find(|line| line.ends_with(") ;;")).unwrap();
        assert_eq!(hashes.split('|').count(), known, "{state:?}");
        assert!(!env.script.contains(OLD) && !env.script.contains(&new));
        assert_kept(&site, "The .env on the server has other settings than Sokmo.").await?;
        let commands = runner.keys().len();
        app.travel(1.hour());
        recovery::recover_lost_runs().await?;
        run(&app, &first).await;
        assert_eq!(runner.keys().len(), commands);
    }
    Ok(())
}

#[laravel::test]
async fn a_change_that_waits_long_for_a_worker_keeps_its_site(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, site) = live().await?;
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner, "0.15.0");
    takes_it(&runner);
    let (first, new) = asked(&app, &owner, &site).await?;
    app.travel((recovery::ENVIRONMENT_LOST_AFTER_MINUTES + 5).minutes());
    recovery::recover_lost_runs().await?;
    let waiting = Site::find_or_fail(site.id).await?;
    assert!(waiting.environment_pending_at.is_some() && waiting.environment_error.is_none());
    run(&app, &first).await;
    assert_places(&runner, &new);
    assert_eq!(change(&site).await?.state, PasswordChangeState::Done);
    Ok(())
}

#[laravel::test]
async fn an_old_agent_is_refused_in_words(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, site) = live().await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        agent_version: Some("0.14.0")
    })
    .await?;
    let refused = press(&app, &owner, &site).await;
    refused.assert_invalid(&["password"]);
    assert!(SitePasswordChange::latest(site.id).await?.is_none());

    // The panel did not know the version yet.
    update!(server {
        agent_version: None::<String>
    })
    .await?;
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner, "0.14.0");
    let (first, _) = asked(&app, &owner, &site).await?;
    run(&app, &first).await;
    assert_eq!(last_places(&runner), (None, None));
    assert_kept(&site, "needs sokmo-agent 0.15.0 or later on").await?;

    update!(server { ssh_user: "root" }).await?;
    press(&app, &owner, &site).await.assert_invalid(&["password"]);
    Ok(())
}

#[laravel::test]
async fn only_owners_and_admins_of_the_team_can_ask(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (_, site) = live().await?;
    let (other, _) = support::owner().await?;
    press(&app, &other, &site).await.assert_not_found();
    for (role, allowed) in [
        (TeamRole::Viewer, false),
        (TeamRole::Deployer, false),
        (TeamRole::Admin, true),
    ] {
        let (member, team) = support::member(role).await?;
        let theirs = live_in(&team).await?;
        let response = press(&app, &member, &theirs).await;
        if allowed {
            response.assert_redirect();
        } else {
            response.assert_forbidden();
        }
        assert_eq!(SitePasswordChange::latest(theirs.id).await?.is_some(), allowed);
    }
    queue.assert_pushed_times::<ChangeDatabasePassword>(1);
    Ok(())
}

#[laravel::test]
async fn while_it_runs_nothing_else_touches_the_site(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, site) = live().await?;
    let (first, _) = asked(&app, &owner, &site).await?;
    let second = press(&app, &owner, &site).await;
    second.assert_invalid(&["password"]);
    assert_eq!(change(&site).await?.id, first.id);
    queue.assert_pushed_times::<ChangeDatabasePassword>(1);

    let latest = Site::find_or_fail(site.id).await?;
    let release = latest.releases().first_or_fail().await?;
    assert!(
        deployments::deploy(&latest, &release, Trigger::Manual, Actor::User(&owner))
            .await
            .is_err()
    );
    app.post(format!("/sites/{}/environment", site.public_id))
        .signed_in_as(&owner)
        .json(json!({"key":"API_TOKEN","value":"x","restart":true}))
        .await
        .assert_unprocessable();
    Ok(())
}

#[laravel::test]
async fn a_busy_or_unready_site_is_refused(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, mut site) = live().await?;
    let good = site.environment.as_deref().unwrap().clone();
    let refused = async |site: &Site| {
        press(&app, &owner, site).await.assert_invalid(&["password"]);
        app.travel(1.minute());
    };
    let release = site.releases().first_or_fail().await?;
    let mut deployment = Deployment::factory()
        .for_(Deployment::site, &site)
        .for_(Deployment::release, &release)
        .create()
        .status(DeploymentStatus::Running)
        .await?;
    refused(&site).await;
    update!(deployment {
        status: DeploymentStatus::Succeeded
    })
    .await?;
    update!(site {
        environment_changes: vec!["API_TOKEN".to_owned()]
    })
    .await?;
    refused(&site).await;
    update!(site {
        environment_changes: Vec::<String>::new(),
        environment_error: Some("No")
    })
    .await?;
    refused(&site).await;
    update!(site {
        environment_error: None::<String>,
        environment_pending_at: laravel::now()
    })
    .await?;
    refused(&site).await;
    update!(site {
        environment_pending_at: None::<laravel::time::Timestamp>,
        setup_status: SetupStatus::Failed
    })
    .await?;
    refused(&site).await;
    // Another database, or a password that a person chose.
    for environment in [
        good.replace("@127.0.0.1", "@db.example.com"),
        good.replace(OLD, "my-own-password"),
        "APP_ENV=production\n".to_owned(),
    ] {
        update!(site {
            setup_status: SetupStatus::Ok,
            environment
        })
        .await?;
        refused(&site).await;
    }
    update!(site { environment: good }).await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server { switching_agent: true }).await?;
    refused(&site).await;
    queue.assert_nothing_pushed();
    update!(server { switching_agent: false }).await?;
    press(&app, &owner, &site).await.assert_valid(&["password"]);
    assert!(SitePasswordChange::latest(site.id).await?.is_some());
    Ok(())
}

/// The same site with its database on another server, over the private network.
async fn with_database_server(site: &mut Site) -> laravel::Result<()> {
    let mut app_server = Server::find_or_fail(site.server_id).await?;
    let team = Team::find_or_fail(site.team_id).await?;
    let keys = app::services::ssh_keys::generate("sokmo@test")?;
    let host = Server::factory()
        .recycle(&team)
        .create()
        .role(ServerRole::Database)
        .ip_address(std::net::IpAddr::from([203, 0, 113, 4]))
        .private_ip_address(Some(std::net::IpAddr::from([10, 9, 2, 5])))
        .ssh_user("sokmo")
        .agent_private_key(keys.private_key)
        .agent_version(Some("0.15.0"))
        .await?;
    update!(app_server {
        private_ip_address: Some(std::net::IpAddr::from([10, 9, 1, 4]))
    })
    .await?;
    let environment = site.environment.as_deref().unwrap().replace("@127.0.0.1", "@10.9.2.5");
    update!(site {
        database: "server",
        database_server_id: Some(host.id),
        database_network: Some("private"),
        environment,
    })
    .await?;
    Ok(())
}

#[laravel::test]
async fn a_database_on_another_server_gets_the_password_there(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, mut site) = live().await?;
    with_database_server(&mut site).await?;
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner, "0.15.0");
    runner.on_key(SWITCH, FakeResponse::ok().stdout("sokmo:app-restarted"));
    let (first, new) = asked(&app, &owner, &site).await?;
    run(&app, &first).await;
    assert_eq!(change(&site).await?.state, PasswordChangeState::Done);
    assert_places(&runner, &new);
    let grants: Vec<_> = runner
        .history()
        .iter()
        .filter(|c| c.key == "database.grant")
        .map(stdin)
        .collect();
    assert_eq!(grants.len(), 2);
    assert!(grants[0].contains(OLD) && grants[1].contains(&new));
    for part in ["10.9.1.4", "10.9.2.5", "\"public\":false"] {
        assert!(grants[1].contains(part), "{part}");
    }
    let history = runner.history();
    let switch = history.iter().find(|command| command.key == SWITCH).unwrap();
    assert!(switch.stdin.is_none() && !switch.script.contains("db create"));
    assert!(!runner.keys().iter().any(|key| key == "site.database"));
    Ok(())
}

#[laravel::test]
async fn a_database_server_that_closed_the_access_opens_it_again(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, mut site) = live().await?;
    with_database_server(&mut site).await?;
    // Refused, but the app still gets in: nothing to repair.
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner, "0.15.0");
    runner.on_key("database.grant", FakeResponse::exit(1));
    let (first, _) = asked(&app, &owner, &site).await?;
    run(&app, &first).await;
    assert_kept(&site, "Nothing was changed.").await?;
    assert_eq!(runner.keys().iter().filter(|key| *key == "site.env").count(), 1);
    assert_eq!(last_places(&runner).1.as_deref(), Some(OLD));

    let runner = support::FakeRemote::new().install(&app);
    agent(&runner, "0.15.0");
    at_time(&runner, "database.grant", 1, FakeResponse::exit(1));
    runner.on_key("site.database.status", FakeResponse::exit(1));
    runner.on_key(SWITCH, FakeResponse::ok().stdout("sokmo:app-restarted"));
    let (second, _) = asked(&app, &owner, &site).await?;
    run(&app, &second).await;
    assert_places(&runner, OLD);
    assert_kept(&site, "its access may be closed. The old password is back").await
}

#[laravel::test]
async fn php_reads_the_password_at_a_reload_and_workers_come_last(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, mut site) = live().await?;
    update!(site {
        runtime: Runtime::Php,
        php_version: "8.4"
    })
    .await?;
    for cached in [true, false] {
        let runner = support::FakeRemote::new().install(&app);
        agent(&runner, "0.15.0");
        // An app that asks its database while it caches cannot do so before the password is set.
        if !cached {
            at_time(&runner, "site.optimize", 1, FakeResponse::exit(1));
        }
        takes_it(&runner);
        // The last round put another password there.
        update!(site {
            environment: format!(
                "APP_KEY=kept\nDATABASE_URL=postgres://{0}:{OLD}@127.0.0.1:5432/{0}\n",
                site.database_name()
            )
        })
        .await?;
        let (first, new) = asked(&app, &owner, &site).await?;
        run(&app, &first).await;
        assert_eq!(change(&site).await?.state, PasswordChangeState::Done);
        assert_places(&runner, &new);
        let history = runner.history();
        let script = &history.iter().find(|command| command.key == SWITCH).unwrap().script;
        let at = |text: &str| script.find(text);
        assert_eq!(at("site release").is_none(), cached);
        assert!(at("db create") < at("reload web") && at("reload web") < at("restart workers"));
        assert!(at("site release") < at("reload web"));
    }
    Ok(())
}

#[laravel::test]
async fn a_site_that_moved_to_another_database_needs_no_old_password(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, mut site) = live().await?;
    let runner = support::FakeRemote::new().install(&app);
    agent(&runner, "0.15.0");
    runner.on_key(SWITCH, FakeResponse::exit(255));
    let (first, _) = asked(&app, &owner, &site).await?;
    run(&app, &first).await;
    let environment = "DATABASE_URL=postgres://shop:other@db.example.com/shop\n";
    update!(site { environment }).await?;
    let before = runner.keys().len();
    app.travel(5.minutes());
    run(&app, &first).await;
    assert_eq!(runner.keys().len(), before);
    let (site, last) = (Site::find_or_fail(site.id).await?, change(&site).await?);
    assert_eq!((last.state, last.password.is_none()), (PasswordChangeState::Kept, true));
    assert_eq!(site.environment.as_deref().map(String::as_str), Some(environment));
    assert!(site.environment_pending_at.is_none());
    Ok(())
}

#[laravel::test(app = support::database_queue)]
async fn the_queue_and_the_table_never_hold_the_password_in_plain_text(app: Application) -> laravel::Result<()> {
    let (owner, site) = live().await?;
    let (_, new) = asked(&app, &owner, &site).await?;
    let (payload,): (String,) = laravel::db::query!("SELECT payload::text FROM jobs")
        .select_one_as()
        .await?
        .unwrap();
    assert!(payload.contains("change_id") && !payload.contains(&new) && !payload.contains(OLD));
    let (saved,): (String,) = laravel::db::query!("SELECT password FROM site_password_changes")
        .select_one_as()
        .await?
        .unwrap();
    assert!(!saved.is_empty() && !saved.contains(&new));
    Ok(())
}

#[laravel::test]
async fn a_run_that_was_taken_over_never_sets_the_new_password(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, site) = live().await?;
    let mut remote = support::FakeRemote::new();
    let paused = remote.pause("site.env");
    let runner = remote.install(&app);
    agent(&runner, "0.15.0");
    takes_it(&runner);
    let (first, new) = asked(&app, &owner, &site).await?;
    let other = laravel::str::uuid();
    let taken = async {
        paused.started.notified().await;
        paused.resume.notify_one();
        paused.started.notified().await;
        let mut change = change(&site).await?;
        update!(change {
            claim_id: Some(other),
            state: PasswordChangeState::Undoing
        })
        .await?;
        paused.resume.notify_one();
        // The way back writes it again.
        paused.started.notified().await;
        paused.resume.notify_one();
        Ok::<_, laravel::Error>(())
    };
    let (_, taken) = tokio::join!(run(&app, &first), taken);
    taken?;
    assert!(
        !runner
            .history()
            .iter()
            .any(|c| c.key == SWITCH && stdin(c).contains(&new))
    );
    let left = change(&site).await?;
    assert_eq!((left.state, left.claim_id), (PasswordChangeState::Undoing, Some(other)));
    assert!(Site::find_or_fail(site.id).await?.environment_pending_at.is_some());
    Ok(())
}
