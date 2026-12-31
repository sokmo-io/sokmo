//! The login of a database on another server, when a setup failed and nobody knows whether it is open.

mod new_address;
mod people;
mod reservations;
mod way_back;

use std::sync::{Arc, Mutex};

use crate::php_sites::versions;
use crate::site_setup_job::{
    CA, KEPT, TAKEN, ask_and_remove, kept_on, ready_server, removal_agent, share_a_network, shop, stdin,
};
use crate::support::{self, FakeRemote, SignsIn};
use app::actions::{deployments::check_set_up, recovery};
use app::jobs::SetUpSite;
use app::models::{
    AuditLog, LoginAccess, PHP_PROGRAM, Release, Runtime, Server, ServerPair, ServerRole, SetupStatus, Site,
    SiteDatabaseLogin, SiteStatus, User,
};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use serde_json::{Value, json};
use sokmo_engine::{FakeResponse, FakeRunner, RemoteCommand};

/// What the database server does, whatever arrives of its answers.
#[derive(Default)]
struct Login {
    /// The password that opens it. Without one it is closed.
    password: Option<String>,
    /// Where it answers.
    address: String,
    /// The `.env` that the app server really has.
    delivered: String,
    /// The commands whose answer is lost. The server did what they say.
    lost: Vec<&'static str>,
    /// The commands that fail without a change.
    failing: Vec<&'static str>,
    /// An address that the app server cannot reach.
    unreachable: &'static str,
}

type Shared = Arc<Mutex<Login>>;

fn database_server(runner: &FakeRunner) -> Shared {
    let login = Shared::default();
    let rule = |matches: fn(&mut Login, &RemoteCommand) -> bool, answer: FakeResponse| {
        let login = Arc::clone(&login);
        runner.on(move |command| matches(&mut login.lock().unwrap(), command), answer);
    };
    removal_agent(runner);
    rule(
        |login, command| login.failing.contains(&command.key.as_str()),
        FakeResponse::exit(1).stderr("no room for it"),
    );
    // One that is open at another address has to be closed first.
    rule(
        |login, command| {
            command.key == "database.grant" && login.password.is_some() && !stdin(command).contains(&login.address)
        },
        FakeResponse::exit(1).stderr(KEPT),
    );
    rule(
        |login, command| {
            let address = format!("\"{}\"", login.unreachable);
            command.key == "database.probe" && !login.unreachable.is_empty() && command.script.contains(&address)
        },
        FakeResponse::exit(1),
    );
    rule(
        |login, command| {
            match command.key.as_str() {
                "database.grant" => {
                    let sent: Value = serde_json::from_str(&stdin(command)).unwrap();
                    login.password = sent["password"].as_str().map(str::to_owned);
                    login.address = sent["address"].as_str().unwrap_or_default().to_owned();
                }
                "database.revoke" => login.password = None,
                "site.env" => login.delivered = stdin(command),
                _ => {}
            }
            login.lost.contains(&command.key.as_str())
        },
        FakeResponse::exit(255).stderr("connection lost"),
    );
    rule(
        |login, command| {
            login.password.is_none() && ["database.probe", "database.certificate"].contains(&command.key.as_str())
        },
        FakeResponse::exit(1),
    );
    runner.on_key("database.grant", FakeResponse::ok().stdout(CA));
    runner.on_key("database.certificate", FakeResponse::ok().stdout(CA));
    login
}

struct Shop {
    owner: User,
    host: Server,
    site: Site,
}

async fn new_shop(app: &Application) -> laravel::Result<Shop> {
    let (owner, team) = support::owner().await?;
    let web = ready_server(&team, ServerRole::App).await?;
    let host = ready_server(&team, ServerRole::Database).await?;
    let site = shop(app, &owner, &web, Some(&host)).await?;
    Ok(Shop { owner, host, site })
}

impl Shop {
    async fn set_up(&self, app: &Application) -> laravel::Result<Site> {
        let site = Site::find_or_fail(self.site.id).await?;
        Box::pin(app.job(SetUpSite { site_id: site.id }).into_future())
            .await
            .assert_succeeded();
        Site::find_or_fail(self.site.id).await
    }

    async fn host_on_page(&self, app: &Application) -> Value {
        let page = app
            .get(format!("/sites/{}", self.site.public_id))
            .acting_as(&self.owner)
            .await;
        page.assert_inertia().prop("database_host").cloned().unwrap_or_default()
    }

    /// Whether the page of the site says that the login may be open.
    async fn warns(&self, app: &Application) -> bool {
        self.host_on_page(app).await["may_be_open"] == true
    }

    /// Whether the page says that the site needs its next setup, and a first deploy waits for that. It says that there
    /// is no database only when the server said so.
    async fn waits_for_setup(&self, app: &Application) -> bool {
        let waits = self.host_on_page(app).await["needs_setup"] == true;
        let site = Site::find_or_fail(self.site.id).await.unwrap();
        let said = check_set_up(&site).map_or_else(|error| error.to_string(), |()| String::new());
        assert_eq!(said.contains("setup"), waits, "{said}");
        let unsure = waits && site.database_login_unsure;
        assert_eq!(said.contains("cannot confirm"), unsure, "{said}");
        assert_eq!(said.contains("has no database"), waits && !unsure, "{said}");
        waits
    }

    async fn last_reason(&self) -> laravel::Result<String> {
        let entry = AuditLog::query()
            .filter(AuditLog::action.eq("site.setup"))
            .order_by(AuditLog::id.desc())
            .first_or_fail()
            .await?;
        Ok(entry.meta.unwrap_or_default()["reason"]
            .as_str()
            .unwrap_or_default()
            .to_owned())
    }

    fn warning(&self) -> String {
        format!(
            "The database on {} may still be open to this site. Retry the setup, or remove the site to close it.",
            self.host.name
        )
    }
}

/// The app has the address and the password that open the login, in the key that it reads.
fn can_sign_in(login: &Shared) -> bool {
    let login = login.lock().unwrap();
    let value = |key: &str| {
        let line = |line: &str| line.strip_prefix(key)?.strip_prefix('=').map(str::to_owned);
        login.delivered.lines().rev().find_map(line)
    };
    let url = value("DB_URL").filter(|url| !url.contains("${DATABASE_URL}"));
    let url = url.or_else(|| value("DATABASE_URL")).unwrap_or_default();
    let password = login.password.as_deref();
    password.is_some_and(|password| url.contains(&format!(":{password}@{}:", login.address)))
}

#[laravel::test]
async fn a_login_that_may_be_closed_is_made_again_before_the_site_is_ready(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for network in ["public", "private"] {
        let runner = FakeRemote::new().install(&app);
        let login = database_server(&runner);
        let shop = new_shop(&app).await?;
        login.lock().unwrap().failing = vec!["site.env"];
        login.lock().unwrap().lost = vec!["database.revoke"];
        let mut failed = shop.set_up(&app).await?;
        assert_eq!(failed.setup_status, SetupStatus::Failed);
        // The server closed it, and only Sokmo does not know.
        assert!(login.lock().unwrap().password.is_none());
        update!(failed {
            database_network: Some(network)
        })
        .await?;

        *login.lock().unwrap() = Login::default();
        let site = shop.set_up(&app).await?;
        assert_eq!(site.setup_status, SetupStatus::Ok, "{network}: {:?}", site.setup_error);
        assert!(can_sign_in(&login), "{network}");
        assert_eq!(site.databases().count().await?, 1, "{network}");
        assert!(!shop.warns(&app).await, "{network}");
        // From here on a setup leaves the login alone.
        let grants = || runner.keys().iter().filter(|key| *key == "database.grant").count();
        let before = grants();
        assert_eq!(shop.set_up(&app).await?.setup_status, SetupStatus::Ok);
        assert_eq!(grants(), before, "{network}");
        site.delete().await?;
    }
    Ok(())
}

#[laravel::test]
async fn the_warning_of_an_open_login_stays_beside_the_newest_reason(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    // The site has its database already, or the answer to the request for it was lost.
    for first in ["site.env", "database.grant"] {
        let runner = FakeRemote::new().install(&app);
        let login = database_server(&runner);
        let shop = new_shop(&app).await?;
        login.lock().unwrap().failing = vec!["database.revoke"];
        if first == "site.env" {
            login.lock().unwrap().failing.push(first);
        } else {
            login.lock().unwrap().lost = vec![first];
        }
        let failed = shop.set_up(&app).await?;
        assert_eq!(failed.setup_status, SetupStatus::Failed);
        assert!(login.lock().unwrap().password.is_some());
        assert!(shop.warns(&app).await, "{first}");
        assert!(shop.last_reason().await?.ends_with(&shop.warning()), "{first}");

        // Something before the database fails now.
        login.lock().unwrap().failing = vec!["database.revoke", "site.apply"];
        let failed = shop.set_up(&app).await?;
        let reason = failed.setup_error.clone().unwrap_or_default();
        assert!(reason.contains("no room for it"), "{first}: {reason}");
        assert!(!reason.contains("may still be open"), "{first}: {reason}");
        assert!(shop.warns(&app).await, "{first}");
        assert!(shop.last_reason().await?.ends_with(&shop.warning()), "{first}");

        // The server says that it is closed, and the setup still fails.
        *login.lock().unwrap() = Login {
            failing: vec!["site.env"],
            ..Login::default()
        };
        let failed = shop.set_up(&app).await?;
        assert_eq!(failed.setup_status, SetupStatus::Failed);
        assert!(login.lock().unwrap().password.is_none());
        assert!(!shop.warns(&app).await, "{first}");
        assert!(!shop.last_reason().await?.contains("may still be open"), "{first}");
        assert!(failed.database_network.is_none(), "{first}");
        failed.delete().await?;
    }
    Ok(())
}

/// The worker stops after the server opened the login, or before its answer came.
#[laravel::test]
async fn a_setup_that_was_cut_off_leaves_a_login_that_is_not_sure(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for step in ["database.grant", "site.env"] {
        let mut remote = FakeRemote::new();
        let login = database_server(&remote.runner);
        let pause = remote.pause(step);
        remote.install(&app);
        let shop = new_shop(&app).await?;
        tokio::select! {
            _ = shop.set_up(&app) => panic!("the setup did not pause"),
            () = pause.started.notified() => {}
        }
        app.travel((recovery::SETUP_LOST_AFTER_MINUTES + 1).minutes());
        assert_eq!(recovery::recover_lost_runs().await?.setups, 1);
        assert!(shop.warns(&app).await, "{step}");

        let runner = FakeRemote::new().install(&app);
        *login.lock().unwrap() = Login::default();
        let login = database_server(&runner);
        let site = shop.set_up(&app).await?;
        assert_eq!(site.setup_status, SetupStatus::Ok, "{step}: {:?}", site.setup_error);
        assert!(can_sign_in(&login), "{step}");
        assert!(!shop.warns(&app).await, "{step}");
        site.delete().await?;
    }
    Ok(())
}

/// Laravel PHP reads `DB_URL` first, and somebody wrote the whole address there after the setup failed.
#[laravel::test]
async fn an_address_that_was_written_by_hand_still_opens_the_login(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for moved in [false, true] {
        let runner = FakeRemote::new().install(&app);
        let login = database_server(&runner);
        runner.on_key("php.status", versions(&["8.4"], None));
        let mut shop = new_shop(&app).await?;
        update!(shop.site {
            runtime: Runtime::Php,
            php_version: "8.4",
            binary_name: PHP_PROGRAM,
        })
        .await?;
        login.lock().unwrap().failing = vec!["site.env", "database.revoke"];
        let mut failed = shop.set_up(&app).await?;
        assert_eq!(failed.setup_status, SetupStatus::Failed);
        let first = login.lock().unwrap().password.clone();
        let mut environment = failed.environment.as_deref().unwrap().clone();
        if moved {
            // The two shared a private network then, and now they do not.
            update!(shop.host {
                private_ip_address: Some("10.0.0.8".parse::<std::net::IpAddr>().unwrap())
            })
            .await?;
            environment = environment.replace(&shop.host.ip_address.to_string(), "10.0.0.8");
        }
        let url = environment.lines().find_map(|line| line.strip_prefix("DATABASE_URL="));
        let literal = format!("DB_URL={}", url.unwrap().trim_matches('"'));
        let environment: String = environment
            .lines()
            .map(|line| if line.starts_with("DB_URL=") { &literal } else { line })
            .flat_map(|line| [line, "\n"])
            .collect();
        assert!(environment.contains(&literal), "{environment}");
        update!(failed {
            environment: environment.as_str(),
            database_network: Some(if moved { "private" } else { "public" }),
        })
        .await?;

        login.lock().unwrap().failing.clear();
        let site = shop.set_up(&app).await?;
        assert_eq!(site.setup_status, SetupStatus::Ok, "{moved}: {:?}", site.setup_error);
        assert_eq!(login.lock().unwrap().password, first, "{moved}: the password changed");
        assert!(can_sign_in(&login), "{moved}: {}", login.lock().unwrap().delivered);
        site.delete().await?;
    }
    Ok(())
}

/// PostgreSQL has to restart before it takes the grant again. The first one can still be active there.
#[laravel::test]
async fn a_login_that_waits_for_a_restart_is_made_after_it(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    let login = database_server(&runner);
    let shop = new_shop(&app).await?;
    login.lock().unwrap().failing = vec!["site.env"];
    login.lock().unwrap().lost = vec!["database.revoke"];
    assert_eq!(shop.set_up(&app).await?.setup_status, SetupStatus::Failed);

    runner.forget_answers();
    removal_agent(&runner);
    let revokes = || runner.keys().iter().filter(|key| *key == "database.revoke").count();
    let before = revokes();
    runner.on_key(
        "database.grant",
        FakeResponse::exit(1).stderr("Error: Restart PostgreSQL to use it"),
    );
    let mut failed = shop.set_up(&app).await?;
    assert_eq!(failed.setup_error_code.as_deref(), Some("postgres_restart"));
    update!(failed {
        setup_error: "The address changed."
    })
    .await?;
    let host = shop.host_on_page(&app).await;
    assert_eq!(host["restart_required"], true, "{:?}", failed.setup_error);
    assert_eq!(host["may_be_open"], true);
    assert!(failed.database_network.is_some());
    // Closing it now would take away the address that the restart has to bind.
    assert_eq!(revokes(), before);

    runner.forget_answers();
    let login = database_server(&runner);
    let site = shop.set_up(&app).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
    assert_eq!((site.setup_error, site.setup_error_code), (None, None));
    assert!(can_sign_in(&login));
    Ok(())
}

/// A site that is ready, with an option of the owner in its address and a login for a person.
async fn ready_shop(app: &Application, network: &str) -> laravel::Result<Shop> {
    let shop = Box::pin(new_shop(app)).await?;
    Box::pin(make_ready(app, &shop, network)).await?;
    Ok(shop)
}

async fn make_ready(app: &Application, shop: &Shop, network: &str) -> laravel::Result<()> {
    let mut site = shop.set_up(app).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok);
    // The owner chose more for the connection, and that stays.
    let environment = site.environment.as_deref().unwrap().clone();
    let ends = |line: &str| {
        let more = if line.contains('?') { "&" } else { "?" };
        format!("{}{more}application_name=till", line.trim_end_matches('"'))
    };
    let lines = environment.lines().map(|line| match line.starts_with("DATABASE_URL=") {
        true => ends(line).replacen('"', "", 1),
        false => line.to_owned(),
    });
    let environment: String = lines.flat_map(|line| [line, "\n".to_owned()]).collect();
    update!(site {
        database_network: Some(network),
        environment: environment.as_str(),
    })
    .await?;
    create!(SiteDatabaseLogin {
        site_id: site.id,
        label: "Reports",
        username: "shop_reports",
        access: LoginAccess::Read,
        ready_at: laravel::now(),
    })
    .await?;
    assert!(!shop.waits_for_setup(app).await, "{network}");
    Ok(())
}

/// The login goes before the site on its own server, and that one refuses. Or the answer about the login is `lost`.
async fn stop_a_removal(app: &Application, login: &Shared, shop: &Shop, lost: bool) -> laravel::Result<()> {
    if lost {
        login.lock().unwrap().lost = vec!["database.revoke"];
    } else {
        login.lock().unwrap().failing = vec!["site.remove"];
    }
    ask_and_remove(app, &shop.owner, &shop.site, false).await?;
    assert!(Site::find_or_fail(shop.site.id).await?.removal_error.is_some());
    assert!(login.lock().unwrap().password.is_none());
    login.lock().unwrap().lost.clear();
    login.lock().unwrap().failing.clear();
    Ok(())
}

const STOPPED: [(&str, bool); 3] = [("public", false), ("private", false), ("private", true)];

#[laravel::test]
async fn a_removal_that_stopped_halfway_leaves_a_login_that_is_not_sure(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for (network, lost) in STOPPED {
        let login = database_server(&FakeRemote::new().install(&app));
        let shop = Box::pin(ready_shop(&app, network)).await?;
        Box::pin(stop_a_removal(&app, &login, &shop, lost)).await?;
        assert!(shop.waits_for_setup(&app).await, "{network}, {lost}");

        let site = shop.set_up(&app).await?;
        assert!(!shop.waits_for_setup(&app).await, "{network}, {lost}");
        assert!(kept_on(&shop.host).await?.is_empty(), "{network}");
        assert_eq!(site.setup_status, SetupStatus::Ok, "{network}: {:?}", site.setup_error);
        assert!(can_sign_in(&login), "{network}, {lost}");
        assert!(login.lock().unwrap().delivered.contains("application_name=till"));
        site.delete().await?;
    }
    Ok(())
}

#[laravel::test]
async fn only_an_answer_of_the_server_ends_what_the_panel_knew_of_a_login(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for (network, lost) in STOPPED {
        let login = database_server(&FakeRemote::new().install(&app));
        let shop = Box::pin(ready_shop(&app, network)).await?;
        Box::pin(stop_a_removal(&app, &login, &shop, lost)).await?;
        let left = Site::find_or_fail(shop.site.id).await?;
        assert_eq!(left.database_network.is_some(), lost, "{network}");
        assert_eq!(left.database_login_unsure, lost, "{network}");
        assert_eq!(kept_on(&shop.host).await?.len(), usize::from(!lost), "{network}");
        let people = SiteDatabaseLogin::query().filter(SiteDatabaseLogin::site_id.eq(left.id));
        assert_eq!(people.count().await?, u64::from(lost), "{network}");
        left.delete().await?;
    }
    Ok(())
}

/// The app has another database by then. A setup must not write the old address back.
#[laravel::test]
async fn a_setup_never_brings_back_a_database_that_the_app_left(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    const OTHER: &str = "DATABASE_URL=postgres://till:secret@db.example.com/till\n";
    // The app moved before the removal or after it, and the removal keeps the database or deletes it.
    for (network, first, drops) in [
        ("private", true, false),
        ("public", true, false),
        ("private", true, true),
        ("private", false, false),
        ("public", false, false),
    ] {
        let runner = FakeRemote::new().install(&app);
        let login = database_server(&runner);
        let shop = new_shop(&app).await?;
        let mut site = shop.set_up(&app).await?;
        update!(site {
            database_network: Some(network)
        })
        .await?;
        let moved = async || {
            let mut site = Site::find_or_fail(shop.site.id).await?;
            update!(site {
                environment: OTHER,
                database_login_open: true,
            })
            .await?;
            Ok::<_, laravel::Error>(site)
        };
        if first {
            site = moved().await?;
            login.lock().unwrap().failing = vec!["site.remove"];
        } else {
            // Then the panel is not sure of the login either.
            login.lock().unwrap().lost = vec!["database.revoke"];
        }
        ask_and_remove(&app, &shop.owner, &site, drops).await?;
        assert!(Site::find_or_fail(site.id).await?.removal_error.is_some());
        if !first {
            moved().await?;
        }
        login.lock().unwrap().failing.clear();
        login.lock().unwrap().lost.clear();
        assert!(!shop.waits_for_setup(&app).await, "{network}, {first}, {drops}");

        let site = shop.set_up(&app).await?;
        let case = format!("{network}, {first}, {drops}: {:?}", site.setup_error);
        assert_eq!(site.setup_status, SetupStatus::Ok, "{case}");
        assert!(login.lock().unwrap().password.is_none(), "{case}");
        assert!(login.lock().unwrap().delivered.contains(OTHER.trim_end()), "{case}");
        assert!(site.environment.as_deref().unwrap().contains(OTHER), "{case}");
        site.delete().await?;
    }
    Ok(())
}

/// Laravel PHP uses the site's database through `DB_URL`, and somebody has another one in `DATABASE_URL`.
#[laravel::test]
async fn a_setup_only_writes_the_keys_that_led_to_the_database(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    const OTHER: &str = "DATABASE_URL=postgres://other:secret@db.example.com/orders\n";
    for moved in [false, true] {
        let runner = FakeRemote::new().install(&app);
        let login = database_server(&runner);
        runner.on_key("php.status", versions(&["8.4"], None));
        let mut shop = new_shop(&app).await?;
        update!(shop.site {
            runtime: Runtime::Php,
            php_version: "8.4",
            binary_name: PHP_PROGRAM,
        })
        .await?;
        let mut site = shop.set_up(&app).await?;
        assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
        let environment = site.environment.as_deref().unwrap().clone();
        let url = environment.lines().find_map(|line| line.strip_prefix("DATABASE_URL="));
        let mut own = url.unwrap().trim_matches('"').to_owned();
        if moved {
            update!(shop.host {
                private_ip_address: Some("10.0.0.8".parse::<std::net::IpAddr>().unwrap())
            })
            .await?;
            own = own.replace(&shop.host.ip_address.to_string(), "10.0.0.8");
        }
        update!(site {
            environment: format!("{OTHER}DB_URL={own}\n")
        })
        .await?;
        login.lock().unwrap().failing = vec!["site.remove"];
        ask_and_remove(&app, &shop.owner, &site, false).await?;
        login.lock().unwrap().failing.clear();

        let site = shop.set_up(&app).await?;
        assert_eq!(site.setup_status, SetupStatus::Ok, "{moved}: {:?}", site.setup_error);
        assert!(can_sign_in(&login), "{moved}: {}", login.lock().unwrap().delivered);
        assert!(login.lock().unwrap().delivered.contains(OTHER), "{moved}");
        site.delete().await?;
    }
    Ok(())
}

/// The server deleted the database, and then the site stayed. Its next setup makes a new one.
#[laravel::test]
async fn a_site_without_its_deleted_database_gets_a_new_one(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for network in ["public", "private"] {
        let runner = FakeRemote::new().install(&app);
        let login = database_server(&runner);
        let shop = new_shop(&app).await?;
        let mut site = shop.set_up(&app).await?;
        update!(site {
            database_network: Some(network)
        })
        .await?;
        login.lock().unwrap().failing = vec!["site.remove"];
        ask_and_remove(&app, &shop.owner, &site, true).await?;
        let left = Site::find_or_fail(site.id).await?;
        assert!(left.removal_error.is_some());
        assert_eq!(left.database_network, None, "{network}");
        assert!(shop.waits_for_setup(&app).await, "{network}");

        // The server has no certificate for a grant that is gone.
        login.lock().unwrap().failing = vec!["database.certificate"];
        let site = shop.set_up(&app).await?;
        assert_eq!(site.setup_status, SetupStatus::Ok, "{network}: {:?}", site.setup_error);
        assert!(can_sign_in(&login), "{network}");
        assert!(!shop.waits_for_setup(&app).await, "{network}");
        site.delete().await?;
    }
    Ok(())
}

/// The removal never reached the database server, so the live app still works.
#[laravel::test]
async fn a_setup_that_fails_never_closes_the_login_of_a_live_site(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    // The app server does not say whether it reaches the database, or something else fails.
    for (lost, failing) in [
        ("database.probe", ""),
        ("database.grant", ""),
        ("", "database.grant"),
        ("", "site.pg-ca"),
        ("", "site.apply"),
    ] {
        for live in [Live::Known, Live::Lost, Live::Unnamed] {
            Box::pin(fails_and_stays_open(&app, live, lost, failing)).await?;
        }
    }
    Ok(())
}

/// How the panel knows that an app may be running.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Live {
    Known,
    /// A deploy was cut off, and nobody asked the server yet.
    Lost,
    /// The server named a release that the panel does not have.
    Unnamed,
}

impl Live {
    async fn save(self, site: &mut Site) -> laravel::Result<()> {
        let release = Release::factory().for_(Release::site, &*site).create().await?;
        update!(site {
            current_release_id: (self == Self::Known).then_some(release.id),
            status: if self == Self::Lost {
                SiteStatus::Down
            } else {
                SiteStatus::Up
            },
            running_release: (self == Self::Unnamed).then_some("20261226-101500"),
            database_login_unsure: true,
        })
        .await?;
        Ok(())
    }
}

async fn fails_and_stays_open(
    app: &Application,
    live: Live,
    lost: &'static str,
    failing: &'static str,
) -> laravel::Result<()> {
    let runner = FakeRemote::new().install(app);
    let login = database_server(&runner);
    let shop = new_shop(app).await?;
    let mut site = shop.set_up(app).await?;
    live.save(&mut site).await?;
    login.lock().unwrap().lost = vec![lost];
    login.lock().unwrap().failing = vec![failing];
    let failed = shop.set_up(app).await?;
    assert_eq!(failed.setup_status, SetupStatus::Failed, "{live:?}, {lost}{failing}");
    assert!(login.lock().unwrap().password.is_some(), "{live:?}, {lost}{failing}");
    assert!(
        !runner.keys().contains(&"database.revoke".to_owned()),
        "{live:?}, {lost}{failing}"
    );
    assert!(shop.warns(app).await, "{live:?}, {lost}{failing}");
    assert!(kept_on(&shop.host).await?.is_empty(), "{live:?}, {lost}{failing}");

    *login.lock().unwrap() = Login::default();
    let site = shop.set_up(app).await?;
    assert_eq!(
        site.setup_status,
        SetupStatus::Ok,
        "{live:?}, {lost}{failing}: {:?}",
        site.setup_error
    );
    assert!(can_sign_in(&login), "{live:?}, {lost}{failing}");
    site.delete().await?;
    Ok(())
}

#[laravel::test]
async fn a_database_that_nobody_is_sure_of_is_remembered_or_forgotten_with_its_site(
    app: Application,
) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for (drops, finishes) in [(false, true), (true, false)] {
        let runner = FakeRemote::new().install(&app);
        let login = database_server(&runner);
        let shop = new_shop(&app).await?;
        login.lock().unwrap().lost = vec!["database.grant"];
        login.lock().unwrap().failing = vec!["database.revoke"];
        let site = shop.set_up(&app).await?;
        assert!(shop.warns(&app).await);

        login.lock().unwrap().failing.clear();
        if !finishes {
            login.lock().unwrap().failing = vec!["site.remove"];
        }
        ask_and_remove(&app, &shop.owner, &site, drops).await?;
        assert!(login.lock().unwrap().password.is_none());
        if finishes {
            // The server can have made the database before its answer was lost.
            app.assert_model_missing(&site).await;
            assert_eq!(kept_on(&shop.host).await?, ["shop"]);
        } else {
            let left = Site::find_or_fail(site.id).await?;
            assert!(left.removal_error.is_some());
            assert!(!shop.warns(&app).await, "the server deleted it");
            left.delete().await?;
        }
    }
    Ok(())
}

/// On one server nothing closes the login again. A setup without the answer only makes it once more.
#[laravel::test]
async fn one_server_makes_the_login_again_after_a_lost_answer(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    removal_agent(&runner);
    let (owner, team) = support::owner().await?;
    let server = ready_server(&team, ServerRole::AppDatabase).await?;
    let site = shop(&app, &owner, &server, None).await?;
    let asked = || runner.keys().iter().filter(|key| *key == "site.database").count();
    let set_up = async || {
        let current = Site::find_or_fail(site.id).await?;
        Box::pin(app.job(SetUpSite { site_id: current.id }).into_future())
            .await
            .assert_succeeded();
        Site::find_or_fail(site.id).await
    };
    for (key, status, times) in [
        // The answer is lost, then a later step fails, and then nothing does.
        ("site.database", SetupStatus::Failed, 1),
        ("site.env", SetupStatus::Failed, 2),
        ("", SetupStatus::Ok, 2),
    ] {
        runner.forget_answers();
        removal_agent(&runner);
        runner.on_key(key, FakeResponse::exit(255));
        let site = set_up().await?;
        assert_eq!(site.setup_status, status, "{key}: {:?}", site.setup_error);
        assert_eq!(asked(), times, "{key}");
        assert_eq!(site.databases().count().await?, u64::from(times > 1), "{key}");
    }
    let sent = runner.history();
    let last = sent.iter().rfind(|command| command.key == "site.env").unwrap();
    let made = sent.iter().rfind(|command| command.key == "site.database").unwrap();
    let password: Value = serde_json::from_str(&stdin(made)).unwrap_or_default();
    let password = password["password"].as_str().unwrap_or("no password").to_owned();
    assert!(stdin(last).contains(&password), "the app has another password");
    Ok(())
}

const PRIVATE: &str = "10.0.0.8";

/// The two servers share a private network from now on, or nothing shows any longer that they do.
async fn private_network(shop: &Shop, there: bool) -> laravel::Result<()> {
    let mut web = Server::find_or_fail(shop.site.server_id).await?;
    let mut host = Server::find_or_fail(shop.host.id).await?;
    update!(web {
        private_ip_address: Some("10.0.0.7".parse::<std::net::IpAddr>().unwrap())
    })
    .await?;
    update!(host {
        private_ip_address: Some(PRIVATE.parse::<std::net::IpAddr>().unwrap())
    })
    .await?;
    ServerPair::query()
        .filter(ServerPair::app_server_id.eq(web.id))
        .delete()
        .await?;
    if there {
        share_a_network(&web, &host).await?;
    }
    Ok(())
}

/// A live site with a login at one of the two addresses. The panel is not sure of it, and it works.
async fn live_shop(app: &Application, private: bool, live: Live) -> laravel::Result<Shop> {
    let shop = Box::pin(new_shop(app)).await?;
    private_network(&shop, private).await?;
    let mut site = shop.set_up(app).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
    let network = if private { "private" } else { "public" };
    assert_eq!(site.database_network.as_deref(), Some(network));
    live.save(&mut site).await?;
    Ok(shop)
}

/// The network of the servers changed since the login was made. The server has one address for it, and closing that
/// before there is another one would take the database from an app that works.
#[laravel::test]
async fn a_setup_never_closes_a_login_that_works_to_move_it(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for live in [Live::Known, Live::Lost, Live::Unnamed] {
        for private in [false, true] {
            Box::pin(keeps_its_address(&app, private, live)).await?;
        }
    }
    Ok(())
}

async fn keeps_its_address(app: &Application, private: bool, live: Live) -> laravel::Result<()> {
    let case = format!("{private}, {live:?}");
    let runner = FakeRemote::new().install(app);
    let login = database_server(&runner);
    let shop = Box::pin(live_shop(app, private, live)).await?;
    let password = login.lock().unwrap().password.clone();
    private_network(&shop, !private).await?;
    let site = shop.set_up(app).await?;
    assert!(!runner.keys().contains(&"database.revoke".to_owned()), "{case}");
    assert_eq!(login.lock().unwrap().password, password, "{case}");
    assert!(can_sign_in(&login), "{case}");
    if private {
        // Nothing shows that the private address still leads to that server.
        assert_eq!(site.setup_status, SetupStatus::Failed, "{case}");
        let reason = site.setup_error.clone().unwrap_or_default();
        assert!(reason.contains("Sokmo did not close it"), "{case}: {reason}");
        assert!(reason.ends_with("then retry setup."), "{case}: {reason}");
        assert!(shop.warns(app).await, "{case}");
        // It goes on when the network is back.
        private_network(&shop, true).await?;
        assert_eq!(shop.set_up(app).await?.setup_status, SetupStatus::Ok, "{case}");
        assert!(can_sign_in(&login), "{case}");
    } else {
        // The public address still works, so the login stays there.
        assert_eq!(site.setup_status, SetupStatus::Ok, "{case}: {:?}", site.setup_error);
        assert_eq!(site.database_network.as_deref(), Some("public"), "{case}");
    }
    site.delete().await
}

/// The app server does not reach the private address now. The app may have its login there, or not.
#[laravel::test]
async fn a_private_address_that_does_not_answer_closes_only_a_login_that_no_app_has(
    app: Application,
) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for private in [true, false] {
        let runner = FakeRemote::new().install(&app);
        let login = database_server(&runner);
        let shop = Box::pin(live_shop(&app, private, Live::Known)).await?;
        login.lock().unwrap().unreachable = PRIVATE;
        if !private {
            // A removal closed the login at the public address, and its answer was lost.
            private_network(&shop, true).await?;
            login.lock().unwrap().password = None;
        }
        let site = shop.set_up(&app).await?;
        let closed = runner.keys().contains(&"database.revoke".to_owned());
        assert_eq!(closed, !private);
        assert!(can_sign_in(&login), "{private}: {:?}", site.setup_error);
        let status = if private { SetupStatus::Failed } else { SetupStatus::Ok };
        assert_eq!(site.setup_status, status, "{private}: {:?}", site.setup_error);
        site.delete().await?;
    }
    Ok(())
}

/// The panel saved another address, and writing it to the app server failed. So the app still has its login at the
/// private one, whatever the panel shows.
#[laravel::test]
async fn an_address_that_did_not_reach_the_app_closes_no_login(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for saved in [true, false] {
        let runner = FakeRemote::new().install(&app);
        let login = database_server(&runner);
        let shop = Box::pin(live_shop(&app, true, Live::Known)).await?;
        let mut site = Site::find_or_fail(shop.site.id).await?;
        let old = site.environment.as_deref().unwrap().clone();
        let public = shop.host.ip_address.to_string();
        let environment = old.replace(PRIVATE, &public);
        assert_ne!(environment, old);
        let changes = if saved {
            vec!["DATABASE_URL".to_owned()]
        } else {
            Vec::new()
        };
        update!(site {
            environment: environment.as_str(),
            environment_before: saved.then_some(old),
            environment_changes: changes,
        })
        .await?;
        login.lock().unwrap().unreachable = PRIVATE;
        let site = shop.set_up(&app).await?;
        let closed = runner.keys().contains(&"database.revoke".to_owned());
        assert_eq!(closed, !saved, "{saved}: {:?}", site.setup_error);
        assert!(can_sign_in(&login), "{saved}: {:?}", site.setup_error);
        site.delete().await?;
    }
    Ok(())
}

/// Its data is under the name that it has.
#[laravel::test]
async fn a_live_site_never_gets_another_database_name(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for live in [Live::Known, Live::Lost, Live::Unnamed] {
        let runner = FakeRemote::new().install(&app);
        let login = database_server(&runner);
        let shop = Box::pin(live_shop(&app, false, live)).await?;
        login.lock().unwrap().failing = vec!["site.remove"];
        ask_and_remove(&app, &shop.owner, &Site::find_or_fail(shop.site.id).await?, false).await?;
        assert_eq!(Site::find_or_fail(shop.site.id).await?.databases().count().await?, 0);
        runner.forget_answers();
        removal_agent(&runner);
        runner.on_key("database.grant", FakeResponse::exit(1).stderr(TAKEN));
        let site = shop.set_up(&app).await?;
        assert_eq!(site.setup_status, SetupStatus::Failed, "{live:?}");
        assert_eq!(site.database_name(), "shop", "{live:?}");
        site.delete().await?;
    }
    Ok(())
}

/// Laravel PHP reads the parts when there is no `DB_URL`, and `DATABASE_URL` can be for something else then.
#[laravel::test]
async fn a_setup_writes_the_parts_of_a_php_app_and_not_its_other_address(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    const OTHER: &str = "DATABASE_URL=postgres://other:secret@db.example.com/orders\n";
    for (moved, ours) in [(false, true), (true, true), (true, false)] {
        for other in [OTHER, ""] {
            Box::pin(writes_the_parts(&app, moved, ours, other)).await?;
        }
    }
    Ok(())
}

/// `moved`: the database answers at another address than before. `ours`: the password is one that Sokmo made.
async fn writes_the_parts(app: &Application, moved: bool, ours: bool, other: &str) -> laravel::Result<()> {
    let case = format!("{moved}, {ours}, {other}");
    let runner = FakeRemote::new().install(app);
    let login = database_server(&runner);
    runner.on_key("php.status", versions(&["8.4"], None));
    let mut shop = Box::pin(new_shop(app)).await?;
    update!(shop.site {
        runtime: Runtime::Php,
        php_version: "8.4",
        binary_name: PHP_PROGRAM,
    })
    .await?;
    let mut site = shop.set_up(app).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok, "{:?}", site.setup_error);
    let first = login.lock().unwrap().password.clone().unwrap();
    let password = if ours { first.as_str() } else { "chosen by hand" };
    let address = if moved {
        PRIVATE.to_owned()
    } else {
        shop.host.ip_address.to_string()
    };
    private_network(&shop, moved).await?;
    let parts = format!(
        "DB_CONNECTION=pgsql\nDB_HOST={address}\nDB_PORT=5432\nDB_DATABASE=shop\nDB_USERNAME=shop\n\
         DB_PASSWORD=\"{password}\"\n"
    );
    update!(site {
        environment: format!("{other}{parts}"),
        environment_config_keys: vec!["DB_HOST".to_owned(), "DB_USERNAME".to_owned()],
    })
    .await?;
    login.lock().unwrap().failing = vec!["site.remove"];
    ask_and_remove(app, &shop.owner, &site, false).await?;
    login.lock().unwrap().failing.clear();
    private_network(&shop, false).await?;

    let site = shop.set_up(app).await?;
    assert_eq!(site.setup_status, SetupStatus::Ok, "{case}: {:?}", site.setup_error);
    {
        let login = login.lock().unwrap();
        let value = |key: &str| {
            let line = |line: &str| {
                line.strip_prefix(key)?
                    .strip_prefix('=')
                    .map(|value| value.trim_matches('"').to_owned())
            };
            login.delivered.lines().find_map(line)
        };
        assert_eq!(value("DB_HOST").as_ref(), Some(&login.address), "{case}");
        assert_eq!(value("DB_USERNAME").as_deref(), Some("shop"), "{case}");
        assert_eq!(value("DB_PASSWORD"), login.password, "{case}");
        // An app that runs still has the old one.
        assert_eq!(login.password.as_ref() == Some(&first), ours, "{case}");
        let expected = other.trim_end().strip_prefix("DATABASE_URL=").map(str::to_owned);
        assert_eq!(value("DATABASE_URL"), expected, "{case}");
        assert_eq!(value("DB_URL"), None, "{case}: it would decide over the parts");
        let config = &site.environment_config_keys.0;
        assert!(!config.iter().any(|key| key == "DB_PASSWORD") && config.iter().any(|key| key == "DB_HOST"));
    }
    site.delete().await
}

const FINISH: &str =
    "The server has already begun to remove this site, so its setup cannot run again. Retry deletion to finish.";

#[test]
fn a_deploy_must_wait_for_an_unfinished_removal_even_with_a_live_release() {
    for release in [None, Some(1)] {
        let setup: app::models::SiteSetup = serde_json::from_value(serde_json::json!({
            "current_release_id": release, "setup_status": "ok", "database": "server",
            "database_server_id": 2, "database_network": null, "database_login_open": false,
            "database_login_unsure": false, "removal_begun": true
        }))
        .unwrap();
        assert_eq!(check_set_up(setup).unwrap_err().to_string(), FINISH);
    }
}

#[laravel::test]
async fn a_failed_deletion_keeps_the_way_that_still_works(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for (answer, begun) in [
        (
            FakeResponse::ok().stdout(r#"{"begun":true,"registered":true}"#),
            Some(true),
        ),
        (
            FakeResponse::ok().stdout(r#"{"begun":false,"registered":true}"#),
            Some(false),
        ),
        (
            FakeResponse::exit(255).stdout(r#"{"begun":true,"registered":true}"#),
            None,
        ),
        (FakeResponse::ok().stdout("{}"), None),
    ] {
        let runner = FakeRemote::new().install(&app);
        runner.on_key(
            "agent.version",
            FakeResponse::ok().stdout("sokmo-agent 0.21.0 protocol 1 configured"),
        );
        runner.on_key("site.removal", answer);
        let login = database_server(&runner);
        let shop = Box::pin(ready_shop(&app, "private")).await?;
        Box::pin(stop_a_removal(&app, &login, &shop, false)).await?;
        let site = Site::find_or_fail(shop.site.id).await?;
        assert_eq!(site.removal_begun, begun);
        let question = format!("--owner {} site removal {}", site.public_id, site.id);
        assert!(runner.history().iter().any(|cmd| cmd.script.ends_with(&question)));
        let page = app
            .get(format!("/sites/{}", site.public_id))
            .acting_as(&shop.owner)
            .await;
        let props = page.assert_inertia();
        let detail = props.prop("site").unwrap();
        assert_eq!(
            detail["finish_removal"].as_str(),
            begun.filter(|yes| *yes).map(|_| FINISH)
        );
        if begun == Some(true) {
            assert_eq!(check_set_up(&site).unwrap_err().to_string(), FINISH);
            assert_eq!(props.prop("database_host").unwrap()["needs_setup"], false);
            app.post(format!("/sites/{}/setup", site.public_id))
                .acting_as(&shop.owner)
                .await
                .assert_invalid_messages(&[("setup", FINISH)]);
            refuses_changes(&app, &shop.owner, &site).await?;
            // What the server said stays known when the next attempt does not get there.
            FakeRemote::new().refusing("no route").install(&app);
            Box::pin(ask_and_remove(&app, &shop.owner, &site, false)).await?;
            let unreached = Site::find_or_fail(site.id).await?;
            assert_eq!(unreached.removal_begun, Some(true));
            assert!(unreached.removal_error.unwrap().contains("Could not connect"));
            FakeRemote {
                runner: runner.clone(),
                ..FakeRemote::new()
            }
            .install(&app);
            Box::pin(ask_and_remove(&app, &shop.owner, &site, false)).await?;
            assert!(Site::find(site.id).await?.is_none());
        } else {
            assert!(shop.waits_for_setup(&app).await);
            assert_eq!(shop.set_up(&app).await?.setup_status, SetupStatus::Ok);
            assert!(can_sign_in(&login));
            site.delete().await?;
        }
    }
    Ok(())
}

/// Nothing that is saved now would reach the server any more.
async fn refuses_changes(app: &Application, owner: &User, site: &Site) -> laravel::Result<()> {
    app.put(format!("/sites/{}", site.public_id))
        .acting_as(owner)
        .json(json!({ "workers": site.workers + 1 }))
        .await
        .assert_invalid_messages(&[("domain", FINISH)]);
    app.post(format!("/sites/{}/environment", site.public_id))
        .signed_in_as(owner)
        .json(json!({ "key": "APP_COLOR", "value": "blue", "type": "config", "restart": false }))
        .await
        .assert_invalid_messages(&[("key", FINISH)]);
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        agent_version: "0.21.0"
    })
    .await?;
    let redis = Box::pin(app::actions::site_redis::held(site, &server)).await?;
    assert_eq!(redis.as_deref(), Some(FINISH));
    Ok(())
}

#[laravel::test]
async fn an_older_agent_can_still_refuse_setup_because_removal_began(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    let runner = FakeRemote::new().install(&app);
    let login = database_server(&runner);
    let shop = Box::pin(ready_shop(&app, "private")).await?;
    Box::pin(stop_a_removal(&app, &login, &shop, false)).await?;
    assert!(!runner.keys().iter().any(|key| key == "site.removal"));
    assert!(shop.waits_for_setup(&app).await);
    runner.on_key(
        "site.apply",
        FakeResponse::exit(1).stderr("Error: Site removal in progress"),
    );
    let stopped = Site::find_or_fail(shop.site.id).await?;
    let site = shop.set_up(&app).await?;
    assert_eq!(site.removal_begun, Some(true));
    assert_eq!(site.setup_error.as_deref(), Some(FINISH));
    assert_eq!(site.removal_error, stopped.removal_error);
    assert_eq!(shop.last_reason().await?, FINISH);
    assert_eq!(check_set_up(&site).unwrap_err().to_string(), FINISH);
    Box::pin(ask_and_remove(&app, &shop.owner, &site, false)).await?;
    assert!(Site::find(site.id).await?.is_none());
    Ok(())
}

/// The panel can be older than the removal, after it went back to a copy of its database. Then the setup is the first
/// that hears of it, also at the certificate, which goes before the rest.
#[laravel::test]
async fn a_setup_that_meets_an_unknown_removal_offers_to_finish_it(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for (network, refused) in [("private", "site.apply"), ("public", "site.pg-ca")] {
        let runner = FakeRemote::new().install(&app);
        database_server(&runner);
        let shop = Box::pin(ready_shop(&app, network)).await?;
        runner.on_key(refused, FakeResponse::exit(1).stderr("Error: Site removal in progress"));
        let site = shop.set_up(&app).await?;
        assert_eq!(site.removal_begun, Some(true), "{network}: {:?}", site.setup_error);
        assert_eq!(site.removal_error.as_deref(), Some(FINISH));
        assert_eq!(site.setup_error.as_deref(), Some(FINISH));
        site.delete().await?;
    }
    Ok(())
}
