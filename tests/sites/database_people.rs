//! Logins for people and tools: what the server is asked, what stays behind, and who sees the password.

use app::actions::database_people;
use app::http::resources::DiaryEntry;
use app::models::{
    AuditLog, BackupRestore, LoginAccess, RestoreStatus, Server, ServerRole, Site, SiteDatabaseLogin, Team, TeamRole,
    User,
};
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;
use sokmo_engine::{FakeResponse, FakeRunner};

use crate::support;
use crate::support::SignsIn as _;

fn agent(version: &str) -> FakeRunner {
    let runner = FakeRunner::new();
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout(format!("sokmo-agent {version} protocol 1 configured")),
    );
    runner
}

fn remote_of(runner: &FakeRunner) -> support::FakeRemote {
    let mut remote = support::FakeRemote::new();
    remote.runner = runner.clone();
    remote
}

fn install(app: &Application, runner: &FakeRunner) {
    remote_of(runner).install(app);
}

async fn on_agent(server: &mut Server, name: &str) -> laravel::Result<()> {
    let keys = app::services::ssh_keys::generate("sokmo@test")?;
    update!(server {
        ssh_user: "sokmo",
        name,
        agent_private_key: &keys.private_key,
    })
    .await
    .map(drop)
}

async fn shop(team: &Team) -> laravel::Result<Site> {
    let mut server = Server::factory().recycle(team).create().await?;
    on_agent(&mut server, "web-1").await?;
    let mut site = Site::factory().recycle(team).recycle(&server).create().await?;
    update!(site {
        user_name: Some("shop"),
        database_role: Some("shop")
    })
    .await?;
    Ok(site)
}

async fn login(site: &Site, label: &str, username: &str) -> laravel::Result<SiteDatabaseLogin> {
    create!(SiteDatabaseLogin {
        site_id: site.id,
        label,
        username,
        access: LoginAccess::Read,
        ready_at: laravel::now().timestamp(),
    })
    .await
}

async fn add(app: &Application, user: &User, site: &Site, label: &str, access: &str) -> TestResponse {
    app.post(format!("/sites/{}/database/logins", site.public_id))
        .signed_in_as(user)
        .json(json!({"label": label, "access": access}))
        .await
}

fn sent(runner: &FakeRunner, key: &str) -> Vec<(String, String, Value)> {
    let history = runner.history();
    let asked = history.iter().filter(|command| command.key == key);
    asked
        .map(|command| {
            let body = serde_json::from_slice(command.stdin.as_deref().unwrap()).unwrap();
            (command.script.clone(), command.display.clone(), body)
        })
        .collect()
}

async fn diary(team: &Team) -> laravel::Result<Vec<String>> {
    let entries = AuditLog::query().order_by(AuditLog::id).get().await?;
    let lines = DiaryEntry::for_team(team.id, entries, true).await?;
    Ok(lines.into_iter().map(|line| line.text).collect())
}

#[laravel::test]
async fn the_password_is_shown_once_and_the_login_can_go_again(app: Application) -> laravel::Result<()> {
    let runner = agent("0.15.0");
    install(&app, &runner);
    let (user, team) = support::owner().await?;
    let site = shop(&team).await?;

    let answer = add(&app, &user, &site, "Monthly report", "read").await;
    answer.assert_ok().assert_header("cache-control", "no-store");
    let made = answer.json();
    let password = made["password"].as_str().unwrap().to_owned();
    assert!(password.len() == 32 && password.bytes().all(|b| b.is_ascii_alphanumeric()));
    assert_eq!(
        made,
        json!({
            "host": "127.0.0.1", "port": 5433, "database": "shop", "user": "shop_monthly_report",
            "password": password, "tunnel": true,
            "url": format!("postgres://shop_monthly_report:{password}@127.0.0.1:5433/shop"),
        })
    );
    let asked = sent(&runner, "database.login.add");
    assert_eq!(asked.len(), 1);
    let (script, display, body) = &asked[0];
    assert!(script.ends_with(&format!(" db login {} add", site.id)), "{script}");
    assert!(!script.contains(&password) && !display.contains(&password));
    assert_eq!(
        body,
        &json!({"name": "shop_monthly_report", "access": "read", "password": password})
    );

    let row = SiteDatabaseLogin::query().first_or_fail().await?;
    assert!(row.ready_at.is_some());
    assert!(!json!(AuditLog::query().get().await?).to_string().contains(&password));
    let path = format!("/sites/{}/database", site.public_id);
    let page = support::assert_page_hides(&app, &user, &path, &[&password]).await;
    assert_eq!(
        page.json()["props"]["database_logins"],
        json!({"most": 5, "logins": [{
            "id": row.public_id, "label": "Monthly report", "username": "shop_monthly_report",
            "access": "read", "ready": true,
        }]})
    );
    // The other tabs do not look them up.
    let page = app.get(format!("/sites/{}", site.public_id)).acting_as(&user).await;
    page.assert_inertia()
        .equals("database_logins", json!({"most": 5, "logins": null}));

    add(&app, &user, &site, "Alex, laptop", "write").await.assert_ok();
    app.delete(format!("{path}/logins/{}", row.public_id))
        .acting_as(&user)
        .await
        .assert_redirect_to(&path);
    let gone = sent(&runner, "database.login.remove");
    assert!(gone[0].0.ends_with(&format!(" db login {} remove", site.id)));
    assert_eq!(gone[0].2, json!({"name": "shop_monthly_report"}));
    let left = SiteDatabaseLogin::query().pluck(SiteDatabaseLogin::username).await?;
    assert_eq!(left, ["shop_alex_laptop"]);
    let domain = &site.domain;
    assert_eq!(
        diary(&team).await?,
        [
            format!("made a login for Monthly report to read the database of {domain}."),
            format!("made a login for Alex, laptop to read and change the database of {domain}."),
            format!("removed the database login of Monthly report from {domain}."),
        ]
    );
    Ok(())
}

#[laravel::test]
async fn an_older_agent_says_what_it_needs_and_nothing_is_added(app: Application) -> laravel::Result<()> {
    let runner = agent("0.14.2");
    install(&app, &runner);
    let (user, team) = support::owner().await?;
    let site = shop(&team).await?;
    let answer = add(&app, &user, &site, "Monthly report", "read").await;
    answer.assert_status(422);
    assert_eq!(
        answer.json()["errors"]["login"][0],
        "web-1 needs sokmo-agent 0.15.0 or later for this. Check its page and try again."
    );
    assert!(sent(&runner, "database.login.add").is_empty());
    assert_eq!(SiteDatabaseLogin::query().count().await?, 0);

    // One that cannot be reached at all says so.
    support::FakeRemote::new().refusing("ssh: secret detail").install(&app);
    let answer = add(&app, &user, &site, "Monthly report", "read").await;
    answer.assert_status(422);
    let text = answer.json().to_string();
    assert!(text.contains("cannot reach web-1") && !text.contains("secret detail"));
    assert_eq!(SiteDatabaseLogin::query().count().await?, 0);
    Ok(())
}

#[laravel::test]
async fn a_login_that_failed_halfway_is_taken_back_or_stays_to_be_removed(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let site = shop(&team).await?;
    let failed = || FakeResponse::exit(1).stderr("ERROR near PASSWORD 'sensitive-word'");

    let runner = agent("0.15.0");
    runner.on_key("database.login.add", failed());
    install(&app, &runner);
    let answer = add(&app, &user, &site, "Monthly report", "read").await;
    answer.assert_status(422);
    assert!(answer.json().to_string().contains("Nothing was added"));
    assert!(!answer.json().to_string().contains("sensitive-word"));
    assert_eq!(sent(&runner, "database.login.remove").len(), 1);
    assert_eq!(SiteDatabaseLogin::query().count().await?, 0);

    runner.on_key("database.login.remove", failed());
    let answer = add(&app, &user, &site, "Monthly report", "read").await;
    answer.assert_status(422);
    assert!(answer.json().to_string().contains("Remove this login"));
    let row = SiteDatabaseLogin::query().first_or_fail().await?;
    assert!(row.ready_at.is_none());

    let path = format!("/sites/{}/database/logins/{}", site.public_id, row.public_id);
    app.delete(&path)
        .from(&format!("/sites/{}/database", site.public_id))
        .acting_as(&user)
        .await
        .assert_redirect_back_with_errors(&["login"]);
    assert_eq!(SiteDatabaseLogin::query().count().await?, 1);
    install(&app, &agent("0.15.0"));
    app.delete(&path).acting_as(&user).await.assert_redirect();
    assert_eq!(SiteDatabaseLogin::query().count().await?, 0);
    assert!(
        !json!(AuditLog::query().get().await?)
            .to_string()
            .contains("sensitive-word")
    );
    assert_eq!(
        diary(&team).await?[0],
        format!("couldn’t make a database login for Monthly report on {}.", site.domain)
    );
    Ok(())
}

#[laravel::test]
async fn a_lost_removal_answer_keeps_the_row_until_the_server_confirms_a_retry(
    app: Application,
) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let site = shop(&team).await?;
    let row = login(&site, "Jo", "shop_jo").await?;
    let path = format!("/sites/{}/database/logins/{}", site.public_id, row.public_id);
    let runner = agent("0.15.0");
    runner.on_key(
        "database.login.remove",
        FakeResponse::exit(255).stderr("private detail"),
    );
    install(&app, &runner);

    let answer = app.delete(&path).acting_as(&user).json(json!({})).await;
    answer.assert_status(422);
    assert_eq!(
        answer.json()["errors"]["login"][0],
        "The server did not say whether it removed the login. Try again."
    );
    app.assert_model_exists(&row).await;
    let asked = format!(
        "asked to remove the database login of Jo from {}. The server did not confirm it.",
        site.domain
    );
    assert_eq!(diary(&team).await?, [asked.as_str()]);
    let audit = app.get("/audit").acting_as(&user).await;
    let page = audit.assert_inertia();
    let entries = &page.page().props["entries"];
    assert_eq!(entries[0]["result"], "started");
    assert_eq!(entries[0]["meta"]["words"], asked);
    assert!(!entries.to_string().contains("private detail"));

    // The role is gone. The agent has nothing to do and returns success.
    let retry = agent("0.15.0");
    install(&app, &retry);
    app.delete(&path)
        .acting_as(&user)
        .await
        .assert_redirect()
        .assert_valid(&["login"]);
    assert_eq!(
        sent(&retry, "database.login.remove"),
        sent(&runner, "database.login.remove")
    );
    app.assert_model_missing(&row).await;
    assert_eq!(
        diary(&team).await?,
        [asked, format!("removed the database login of Jo from {}.", site.domain)]
    );
    Ok(())
}

#[laravel::test]
async fn a_removal_error_warns_that_access_may_still_work(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let site = shop(&team).await?;
    let row = login(&site, "Jo", "shop_jo").await?;
    let runner = agent("0.15.0");
    runner.on_key("database.login.remove", FakeResponse::exit(1).stderr("private detail"));
    install(&app, &runner);
    let answer = app
        .delete(format!("/sites/{}/database/logins/{}", site.public_id, row.public_id))
        .acting_as(&user)
        .json(json!({}))
        .await;
    answer.assert_status(422);
    assert_eq!(
        answer.json()["errors"]["login"][0],
        "The server reported an error and the login may still work. Try again."
    );
    app.assert_model_exists(&row).await;
    assert_eq!(AuditLog::query().first_or_fail().await?.result, "failed");
    assert_eq!(
        diary(&team).await?,
        [format!(
            "couldn’t remove the database login of Jo from {}.",
            site.domain
        )]
    );
    Ok(())
}

#[laravel::test]
async fn an_unreachable_server_changes_nothing_on_removal(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let site = shop(&team).await?;
    let row = login(&site, "Jo", "shop_jo").await?;
    let path = format!("/sites/{}/database/logins/{}", site.public_id, row.public_id);
    let runner = FakeRunner::new();
    runner.on_key("agent.version", FakeResponse::exit(255).stderr("private detail"));
    install(&app, &runner);
    let answer = app.delete(&path).acting_as(&user).json(json!({})).await;
    answer.assert_status(422);
    assert_eq!(
        answer.json()["errors"]["login"][0],
        "web-1 did not answer. Nothing was changed. Check its page and try again."
    );
    assert!(sent(&runner, "database.login.remove").is_empty());

    // Its key is missing or not the known one.
    let runner = support::FakeRemote::new().refusing("private detail").install(&app);
    let answer = app.delete(&path).acting_as(&user).json(json!({})).await;
    answer.assert_status(422);
    assert_eq!(
        answer.json()["errors"]["login"][0],
        "Sokmo cannot reach web-1. Nothing was changed. Check its page and try again."
    );
    assert!(runner.history().is_empty());
    app.assert_model_exists(&row).await;
    assert_eq!(AuditLog::query().first_or_fail().await?.result, "failed");
    Ok(())
}

#[laravel::test]
async fn a_lost_add_answer_needs_a_confirmed_cleanup_before_forgetting_the_login(
    app: Application,
) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let site = shop(&team).await?;
    let runner = agent("0.15.0");
    runner.on_key("database.login.add", FakeResponse::exit(124));
    install(&app, &runner);
    let answer = add(&app, &user, &site, "Jo", "read").await;
    answer.assert_status(422);
    assert_eq!(answer.json()["errors"]["login"][0], "Nothing was added. Try again.");
    assert_eq!(sent(&runner, "database.login.remove").len(), 1);
    assert_eq!(SiteDatabaseLogin::query().count().await?, 0);

    runner.on_key("database.login.remove", FakeResponse::killed());
    let answer = add(&app, &user, &site, "Jo", "read").await;
    answer.assert_status(422);
    assert_eq!(
        answer.json()["errors"]["login"][0],
        "The server did not say whether it added the login. Remove this login before trying again."
    );
    assert_eq!(sent(&runner, "database.login.remove").len(), 2);
    assert!(SiteDatabaseLogin::query().first_or_fail().await?.ready_at.is_none());
    assert_eq!(
        AuditLog::query().order_by(AuditLog::id).pluck(AuditLog::result).await?,
        ["failed", "started"]
    );
    assert_eq!(
        diary(&team).await?[1],
        format!(
            "asked to make a database login for Jo on {}. The server did not confirm it.",
            site.domain
        )
    );
    Ok(())
}

#[laravel::test]
async fn only_owners_and_admins_of_the_team_change_logins(app: Application) -> laravel::Result<()> {
    let runner = agent("0.15.0");
    install(&app, &runner);
    let (owner, team) = support::owner().await?;
    let site = shop(&team).await?;
    let row = login(&site, "Monthly report", "shop_monthly_report").await?;
    let path = format!("/sites/{}/database/logins", site.public_id);

    app.post(&path)
        .json(json!({"label": "Jo", "access": "read"}))
        .await
        .assert_status(401);
    let check = format!("{path}/{}/check", row.public_id);
    app.post(&check).json(json!({})).await.assert_status(401);
    let (stranger, _) = support::owner().await?;
    app.post(&check).acting_as(&stranger).await.assert_not_found();
    add(&app, &stranger, &site, "Jo", "read").await.assert_not_found();
    app.delete(format!("{path}/{}", row.public_id))
        .acting_as(&stranger)
        .await
        .assert_not_found();
    for role in [TeamRole::Deployer, TeamRole::Viewer] {
        let (member, own) = support::member(role).await?;
        let theirs = shop(&own).await?;
        let known = login(&theirs, "Jo", "shop_jo").await?;
        app.post(format!(
            "/sites/{}/database/logins/{}/check",
            theirs.public_id, known.public_id
        ))
        .acting_as(&member)
        .await
        .assert_forbidden();
        add(&app, &member, &theirs, "Kim", "read").await.assert_forbidden();
        app.delete(format!(
            "/sites/{}/database/logins/{}",
            theirs.public_id, known.public_id
        ))
        .acting_as(&member)
        .await
        .assert_forbidden();
    }
    // The login of another site, under an address of one's own.
    let mine = Site::factory().recycle(&team).create().await?;
    app.post(format!(
        "/sites/{}/database/logins/{}/check",
        mine.public_id, row.public_id
    ))
    .acting_as(&owner)
    .await
    .assert_not_found();
    app.delete(format!("/sites/{}/database/logins/{}", mine.public_id, row.public_id))
        .acting_as(&owner)
        .await
        .assert_not_found();
    for (label, access) in [
        ("", "read"),
        ("Jo", "admin"),
        ("Jo\u{7}x", "read"),
        (&"x".repeat(61), "read"),
    ] {
        add(&app, &owner, &site, label, access).await.assert_status(422);
    }
    assert!(runner.history().is_empty());
    assert_eq!(SiteDatabaseLogin::query().count().await?, 3);
    Ok(())
}

#[laravel::test]
async fn checking_and_removing_logins_share_the_limit_for_adding_them(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let runner = agent("0.21.0");
    install(&app, &runner);
    let (owner, team) = support::owner().await?;
    let site = shop(&team).await?;
    let mut row = login(&site, "Jo", "shop_jo").await?;
    update!(row {
        problem: app::models::LoginProblem::Unconfirmed
    })
    .await?;
    let path = format!("/sites/{}/database/logins/{}", site.public_id, row.public_id);
    for _ in 0..10 {
        app.post(format!("{path}/check"))
            .acting_as(&owner)
            .await
            .assert_redirect();
    }
    app.delete(path)
        .acting_as(&owner)
        .json(json!({}))
        .await
        .assert_status(429);
    add(&app, &owner, &site, "Sam", "read").await.assert_status(429);
    assert_eq!(sent(&runner, "db.copies").len(), 10);
    Ok(())
}

#[laravel::test]
async fn a_site_has_five_logins_with_names_of_their_own(app: Application) -> laravel::Result<()> {
    let runner = agent("0.15.0");
    install(&app, &runner);
    let (user, team) = support::owner().await?;
    let site = shop(&team).await?;
    // The Unix user of a neighbour: PostgreSQL would let it in as a role of the same name.
    let server = Server::find_or_fail(site.server_id).await?;
    let mut other = Site::factory().recycle(&team).recycle(&server).create().await?;
    update!(other {
        user_name: Some("shop_jo"),
        database_role: Some("blog")
    })
    .await?;
    add(&app, &user, &site, "Jo", "read").await.assert_ok();
    let first = SiteDatabaseLogin::query().first_or_fail().await?;
    assert_eq!(first.username, "shop_jo_2");
    add(&app, &user, &site, "jo", "read").await.assert_status(422);
    for n in 2..=5 {
        login(&site, &format!("Tool {n}"), &format!("shop_tool_{n}")).await?;
    }
    let answer = add(&app, &user, &site, "One more", "read").await;
    answer.assert_status(422);
    assert_eq!(
        answer.json()["errors"]["label"][0],
        "A site can have 5 logins. Remove one first."
    );
    assert_eq!(sent(&runner, "database.login.add").len(), 1);

    // A new site gets neither the user nor the role of such a login.
    let _queue = laravel::queue::fake();
    let body = |name: &str| {
        json!({
            "server_id": server.public_id, "name": "third", "domain": "third.example.com", "repository": "acme/shop",
            "branch": "main", "runtime": "rust", "binary_name": "shop", "user_name": name
        })
    };
    app.post("/sites")
        .acting_as(&user)
        .json(body("shop_tool_2"))
        .await
        .assert_invalid(&["user_name"]);
    app.post("/sites")
        .acting_as(&user)
        .json(body("shop_tool_9"))
        .await
        .assert_redirect();
    Ok(())
}

#[laravel::test]
async fn nothing_changes_without_a_database_or_during_a_switch(app: Application) -> laravel::Result<()> {
    let runner = agent("0.15.0");
    install(&app, &runner);
    let (user, team) = support::owner().await?;
    let mut site = shop(&team).await?;
    let mut restore = create!(BackupRestore {
        team_id: site.team_id,
        site_id: Some(site.id),
        server_id: Some(site.server_id),
        site_name: &site.name,
        domain: &site.domain,
        database_name: "shop",
        restored_name: "shop_restored",
        actor: "Ada",
        status: RestoreStatus::Switching,
        backup_at: laravel::now().timestamp(),
        backup_bytes: 1_i64,
    })
    .await?;
    let answer = add(&app, &user, &site, "Jo", "read").await;
    answer.assert_status(422);
    assert!(answer.json().to_string().contains("Try again in a minute"));

    // Nor does a login go while the databases change their names. Once nobody knows how that ended, nothing
    // works on it any more: a person must lose their access now, and not when the switch is explained.
    let old = login(&site, "Sam", "shop_sam").await?;
    let close = async || {
        app.delete(format!("/sites/{}/database/logins/{}", site.public_id, old.public_id))
            .signed_in_as(&user)
            .await
    };
    close().await.assert_invalid(&["login"]);
    assert!(sent(&runner, "database.login.remove").is_empty());
    update!(restore {
        error: Some("web-1 has lost its record of this job.")
    })
    .await?;
    close().await.assert_redirect().assert_valid(&["login"]);
    assert_eq!(sent(&runner, "database.login.remove").len(), 1);
    assert!(!SiteDatabaseLogin::query().exists().await?);
    // A new one would get its rights in only one of the two.
    let answer = add(&app, &user, &site, "Jo", "read").await;
    answer.assert_status(422);
    let answer = answer.json().to_string();
    assert!(answer.contains("does not know which database"), "{answer}");

    update!(restore {
        status: RestoreStatus::Ready,
        error: None::<String>,
    })
    .await?;
    add(&app, &user, &site, "Jo", "read").await.assert_ok();

    update!(site { database: "none" }).await?;
    add(&app, &user, &site, "Kim", "read").await.assert_status(422);
    let page = app
        .get(format!("/sites/{}/database", site.public_id))
        .acting_as(&user)
        .await;
    page.assert_inertia().equals("database_logins", json!(null));
    assert_eq!(sent(&runner, "database.login.add").len(), 1);
    Ok(())
}

#[laravel::test]
async fn a_database_server_makes_the_login_and_forgets_all_when_the_site_leaves(
    app: Application,
) -> laravel::Result<()> {
    let runner = agent("0.15.0");
    install(&app, &runner);
    let (user, team) = support::owner().await?;
    let mut site = shop(&team).await?;
    let mut host = Server::factory()
        .recycle(&team)
        .create()
        .role(ServerRole::Database)
        .ip_address("203.0.113.9".parse::<std::net::IpAddr>().unwrap())
        .await?;
    on_agent(&mut host, "db-1").await?;
    update!(site {
        database: "server",
        database_server_id: Some(host.id),
        database_network: Some("public"),
        environment: "DATABASE_URL=postgres://shop:sensitive-word@203.0.113.9:5432/shop?sslmode=verify-full\n"
    })
    .await?;
    let answer = add(&app, &user, &site, "Monthly report", "write").await;
    answer.assert_ok();
    let made = answer.json();
    assert!(
        made["url"]
            .as_str()
            .unwrap()
            .ends_with("@127.0.0.1:5433/shop?sslmode=require")
    );
    let asked = sent(&runner, "database.login.add");
    assert_eq!(
        asked[0].2,
        json!({
            "operation": "add_login",
            "site": {"name": "shop", "owner": site.public_id},
            "login": {"name": "shop_monthly_report", "access": "write", "password": made["password"]},
        })
    );
    app::actions::databases::undo_setup(&support::FakeRemote::new(), &mut site).await?;
    assert_eq!(SiteDatabaseLogin::query().count().await?, 0);
    Ok(())
}

#[laravel::test]
async fn one_change_of_the_logins_at_a_time(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let site = shop(&team).await?;
    let old = login(&site, "Report", "shop_report").await?;
    let runner = agent("0.15.0");
    let mut remote = support::FakeRemote::new();
    remote.runner = runner.clone();
    let pause = remote.pause("database.login.remove");
    remote.install(&app);
    let removal = async || {
        app.delete(format!("/sites/{}/database/logins/{}", site.public_id, old.public_id))
            .acting_as(&user)
            .await
    };

    let second = async {
        pause.started.notified().await;
        // The same login again, and another one: both wait for the first.
        let refused = removal().await;
        let added = add(&app, &user, &site, "Jo", "read").await;
        pause.resume.notify_one();
        (refused, added)
    };
    let (first, (refused, added)) = tokio::join!(removal(), second);
    first.assert_redirect().assert_valid(&["login"]);
    refused.assert_invalid(&["login"]);
    added.assert_status(422);
    assert!(
        added
            .json()
            .to_string()
            .contains("working on the logins of this database")
    );
    assert_eq!(sent(&runner, "database.login.remove").len(), 1);

    // Somebody adds it again under the same name. An old request does not take the new one away.
    add(&app, &user, &site, "Report", "read").await.assert_ok();
    let new = SiteDatabaseLogin::query().first_or_fail().await?;
    assert_eq!(new.username, "shop_report");
    let remote = remote_of(&runner);
    Box::pin(database_people::remove(&user, &remote, &site, old)).await?;
    assert_eq!(sent(&runner, "database.login.remove").len(), 1);
    assert_eq!(SiteDatabaseLogin::query().count().await?, 1);
    Ok(())
}

#[laravel::test]
async fn a_request_that_slept_too_long_does_not_touch_the_new_login(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let site = shop(&team).await?;
    let old = login(&site, "Report", "shop_report").await?;
    let path = format!("/sites/{}/database/logins/{}", site.public_id, old.public_id);
    let runner = agent("0.15.0");
    install(&app, &runner);
    let mut slow = remote_of(&runner);
    let pause = slow.pause("agent.version");
    let meanwhile = async {
        pause.started.notified().await;
        app.travel(16.minutes());
        app.delete(&path).signed_in_as(&user).await.assert_redirect();
        add(&app, &user, &site, "Report", "read").await.assert_ok();
        pause.resume.notify_one();
    };
    let (slept, ()) = tokio::join!(
        Box::pin(database_people::remove(&user, &slow, &site, old)),
        Box::pin(meanwhile)
    );
    assert!(slept.is_err());
    assert_eq!(sent(&runner, "database.login.remove").len(), 1);
    let new = SiteDatabaseLogin::query().first_or_fail().await?;
    assert_eq!(new.username, "shop_report");
    Ok(())
}
