//! The hourly look at the security of a server, what the pages say about it, and what stays on purpose.

use crate::support;

use app::jobs::{LookAtSecurity, ServerUpkeep};
use app::models::{
    AccessToken, AuditLog, BackupEvery, BackupPlan, BackupRestore, Membership, RestorePurpose, RestoreStatus,
    SecurityAcceptance, Server, ServerRole, ServerSecurity, Site, SiteDatabase, Team, TeamRole, TokenScope, User,
};
use laravel::model::{create, joined, update};
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use sokmo_engine::{FakeResponse, FakeRunner};

const DAY: i64 = 24 * 3600;
const PORT: &str = "Port 8080 is open to everyone";

fn now() -> i64 {
    laravel::now().timestamp().as_second()
}

/// A server where nothing is wrong. Its clock is an hour behind, which must not matter.
fn facts() -> Value {
    let listener = |address: &str, port: u16, program: &str| json!({"address": address, "port": port, "program": program, "user": "root"});
    let allow = |port: u16| json!({"allow": true, "ports": [port, port], "protocol": "tcp"});
    json!({
        "now": now() - 3600,
        "sign_in": {"ports": [22], "users": [{"user": "root", "root": "without-password"}, {"user": "sokmo"}]},
        "keys": [{"user": "root", "fingerprint": "SHA256:laptop", "kind": "ssh-ed25519", "comment": "maria@laptop",
            "file": "/root/.ssh/authorized_keys"}],
        "key_uses": [{"fingerprint": "SHA256:laptop", "at": now() - 3600 - DAY}],
        "full_rights": [{"user": "root", "through": ["user_id"]}],
        "listeners": [listener("0.0.0.0", 22, "sshd"), listener("*", 443, "caddy"), listener("*", 8080, "node")],
        "firewall": {"active": true, "closed": true, "rules": [allow(22), allow(80), allow(443)]},
        "blocking": {"running": true, "tries": 5, "seconds": 3600},
        "automatic_updates": true,
        "restart": {"waits": false},
        "sites": [],
        "certificates": [],
    })
}

/// The same with a port that somebody opened.
fn open_port() -> Value {
    let mut facts = facts();
    let rules = facts["firewall"]["rules"].as_array_mut().unwrap();
    rules.push(json!({"allow": true, "ports": [8080, 8080], "protocol": "tcp"}));
    facts
}

async fn server(team: &Team, version: &str) -> laravel::Result<Server> {
    let mut server = Server::factory().recycle(team).create().await?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: "fake key",
        host_key: Some("[192.0.2.1]:22 ssh-ed25519 AAAA"),
        agent_version: Some(version.to_owned()),
    })
    .await?;
    Ok(server)
}

/// From now on every server says this.
fn answers(app: &Application, facts: &Value) -> FakeRunner {
    let runner = support::FakeRemote::new().install(app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("tuning_errors=0\nsokmo-agent 0.15.0 protocol 1 configured"),
    );
    // OpenSSL talks beside the answer.
    runner.on_key(
        "server.security",
        FakeResponse::ok()
            .stderr("depth=0 CN = shop.example.com\nverify return:1\nDONE")
            .stdout(facts.to_string()),
    );
    runner
}

/// The scripts of the looks so far.
fn looks(runner: &FakeRunner) -> Vec<String> {
    let history = runner.history();
    let looks = history.iter().filter(|command| command.key == "server.security");
    looks.map(|command| command.script.clone()).collect()
}

async fn look(app: &Application, server: &Server) {
    app.job(LookAtSecurity { server_id: server.id })
        .await
        .assert_succeeded();
}

async fn page(app: &Application, user: &User, server: &Server) -> TestResponse {
    let page = app
        .get(format!("/servers/{}/security", server.public_id))
        .acting_as(user)
        .await;
    page.assert_ok();
    page
}

fn prop(response: &TestResponse, path: &str) -> Value {
    response.assert_inertia().prop(path).cloned().unwrap_or(Value::Null)
}

fn state_of(response: &TestResponse, check: &str) -> Value {
    let checks = prop(response, "security.detail.checks");
    let found = checks.as_array().unwrap().iter().find(|row| row["key"] == check);
    found.unwrap()["state"].clone()
}

#[laravel::test]
async fn upkeep_asks_once_an_hour_also_when_there_is_no_answer(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let server = server(&team, "0.15.0").await?;
    app.freeze_second();
    let runner = answers(&app, &facts());
    let upkeep = || app.job(ServerUpkeep { server_id: server.id });

    upkeep().await.assert_succeeded();
    upkeep().await.assert_succeeded();
    let first = looks(&runner);
    assert_eq!(first.len(), 1, "{first:?}");
    assert!(first[0].ends_with(&format!("security look {} certificates", now() - 30 * DAY)));
    let there = page(&app, &owner, &server).await;
    assert_eq!(prop(&there, "security_count"), json!(0));
    assert_eq!(state_of(&there, "ports"), "fine");
    assert_eq!(state_of(&there, "certificates"), "does_not_apply");

    let looked_at = now();
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("tuning_errors=0\nsokmo-agent 0.15.0 protocol 1 configured"),
    );
    runner.on_key("server.security", FakeResponse::exit(1).stderr("no"));
    app.travel(1.hour());
    upkeep().await.assert_succeeded();
    upkeep().await.assert_succeeded();
    let second = looks(&runner);
    assert_eq!(second.len(), 1, "a failure waits for the next hour too");
    assert!(second[0].contains(&format!("security look {}", looked_at - 3600)));
    let page = page(&app, &owner, &server).await;
    assert!(!prop(&page, "security.failed_at").is_null());
    assert_eq!(prop(&page, "security.old"), json!(false));

    app.travel(6.hours());
    assert_eq!(
        prop(&self::page(&app, &owner, &server).await, "security.old"),
        json!(true)
    );
    Ok(())
}

#[laravel::test]
async fn an_old_agent_is_not_asked(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let (owner, team) = support::owner().await?;
    let server = server(&team, "0.14.0").await?;
    look(&app, &server).await;
    assert!(looks(&runner).is_empty());
    let page = page(&app, &owner, &server).await;
    assert_eq!(prop(&page, "security.agent_needed"), "0.15.0");
    assert_eq!(prop(&page, "security_count"), Value::Null);
    app.post(format!("/servers/{}/security/looks", server.public_id))
        .acting_as(&owner)
        .await
        .assert_invalid(&["security"]);
    Ok(())
}

#[laravel::test]
async fn a_finding_names_the_sources_of_its_own_check(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let server = server(&team, "0.15.0").await?;
    let mut facts = open_port();
    facts["sign_in"]["users"][0]["password"] = json!(true);
    facts["sign_in"]["users"][0]["root"] = json!("yes");
    answers(&app, &facts);
    look(&app, &server).await;
    let there = page(&app, &owner, &server).await;
    let (things, checks) = (
        prop(&there, "security.detail.things"),
        prop(&there, "security.detail.checks"),
    );
    let first_source = |check: &str| {
        let thing = things.as_array().unwrap().iter().find(|thing| thing["check"] == check);
        let thing = thing.unwrap_or_else(|| panic!("nothing about {check} in {things}"));
        let row = checks.as_array().unwrap().iter().find(|row| row["key"] == check);
        assert_eq!(thing["sources"], row.unwrap()["sources"]);
        thing["sources"][0]["name"].clone()
    };
    assert_eq!(first_source("ports"), "Ubuntu, firewall");
    assert_eq!(first_source("keys_only"), "OpenSSH, sshd_config");
    Ok(())
}

#[laravel::test]
async fn a_finding_says_since_when_and_what_to_do(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let server = server(&team, "0.15.0").await?;
    app.freeze_second();
    answers(&app, &open_port());
    look(&app, &server).await;
    let thing = prop(&page(&app, &owner, &server).await, "security.detail.things.0");
    assert_eq!(thing["title"], PORT);
    assert_eq!(thing["since"]["first"], true, "{thing}");
    assert!(thing["step"]["command"].as_str().unwrap().contains("ufw"));

    // It went, and came back.
    answers(&app, &facts());
    app.travel(1.hour());
    look(&app, &server).await;
    assert_eq!(prop(&page(&app, &owner, &server).await, "security.count"), json!(0));
    answers(&app, &open_port());
    app.travel(1.hour());
    look(&app, &server).await;
    let back = laravel::now().timestamp();
    app.travel(1.hour());
    look(&app, &server).await;
    let thing = prop(&page(&app, &owner, &server).await, "security.detail.things.0");
    assert_eq!(thing["since"], json!({"at": back, "first": false}));

    // A part that could not be read is not fine, and what was found there keeps its time.
    let mut unread = open_port();
    unread["listeners"] = Value::Null;
    answers(&app, &unread);
    look(&app, &server).await;
    let page_ = page(&app, &owner, &server).await;
    assert_eq!(state_of(&page_, "ports"), "not_read");
    assert_eq!(prop(&page_, "security.count"), json!(0));
    assert!(prop(&page_, "security.unread").as_u64().unwrap() >= 1);
    answers(&app, &open_port());
    look(&app, &server).await;
    let thing = prop(&page(&app, &owner, &server).await, "security.detail.things.0");
    assert_eq!(thing["since"]["at"], json!(back));
    Ok(())
}

#[laravel::test]
async fn an_open_environment_file_names_the_site(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let server = server(&team, "0.15.0").await?;
    let sites = Site::factory()
        .count(2)
        .recycle(&team)
        .recycle(&server)
        .create()
        .await?;
    let mut facts = facts();
    let file = |site: &Site, name: &str, mode: u32| {
        let user = site.unix_user();
        json!({"path": format!("/home/{user}/{name}"), "user": user, "group": user, "mode": mode})
    };
    facts["sites"] = [(&sites[0], 0o644), (&sites[1], 0o600)]
        .map(|(site, mode)| {
            json!({"id": site.id, "user": site.unix_user(), "home": file(site, "", 0o755), "groups": [],
                "folder": file(site, "app", 0o755), "env": file(site, "app/shared/.env", mode)})
        })
        .into();
    answers(&app, &facts);
    look(&app, &server).await;
    let page = page(&app, &owner, &server).await;
    assert_eq!(prop(&page, "security.detail.picture.sites_total"), json!(2));
    let things = prop(&page, "security.detail.things");
    let open = things
        .as_array()
        .unwrap()
        .iter()
        .find(|thing| thing["check"] == "site_files");
    let open = open.unwrap_or_else(|| panic!("{things:#}"));
    assert_eq!(open["items"].as_array().unwrap().len(), 1, "{open}");
    assert!(
        open["title"].as_str().unwrap().contains(&sites[0].name),
        "{}",
        open["title"]
    );
    Ok(())
}

#[laravel::test]
async fn the_panel_remembers_when_a_key_was_used(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let server = server(&team, "0.15.0").await?;
    app.freeze_second();
    let used = laravel::now().minus(1.day()).timestamp();
    answers(&app, &facts());
    look(&app, &server).await;
    app.travel(100.days());
    let mut quiet = facts();
    quiet["key_uses"] = json!([]);
    answers(&app, &quiet);
    look(&app, &server).await;
    let page_ = page(&app, &owner, &server).await;
    assert_eq!(
        prop(&page_, "security.detail.picture.people"),
        json!([{"name": "maria@laptop", "used_at": used}])
    );
    assert_eq!(state_of(&page_, "keys"), "fine");

    app.travel(80.days());
    let mut quiet = facts();
    quiet["key_uses"] = json!([]);
    answers(&app, &quiet);
    look(&app, &server).await;
    assert_eq!(state_of(&page(&app, &owner, &server).await, "keys"), "look");
    Ok(())
}

#[laravel::test]
async fn members_who_do_not_manage_it_read_only_how_many(app: Application) -> laravel::Result<()> {
    let (deployer, team) = support::member(TeamRole::Deployer).await?;
    let server = server(&team, "0.15.0").await?;
    answers(&app, &open_port());
    look(&app, &server).await;

    let page = page(&app, &deployer, &server).await;
    assert_eq!(prop(&page, "security.count"), json!(1));
    assert_eq!(prop(&page, "security_count"), json!(1));
    assert_eq!(prop(&page, "security.detail"), Value::Null);
    let all = app.get("/servers/security").acting_as(&deployer).await;
    assert_eq!(prop(&all, "fleet.servers.0.count"), json!(1));
    assert_eq!(prop(&all, "fleet.servers.0.groups"), Value::Null);
    assert_eq!(prop(&all, "fleet.things"), json!([]));
    for page in [&page, &all] {
        let text = page.text();
        for secret in ["Port 8080", "8080/tcp", "SHA256:laptop"] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
    }

    let base = format!("/servers/{}/security", server.public_id);
    app.post(format!("{base}/looks"))
        .acting_as(&deployer)
        .await
        .assert_forbidden();
    app.post(format!("{base}/acceptances"))
        .acting_as(&deployer)
        .json(accepting("2099-01-01"))
        .await
        .assert_forbidden();
    Ok(())
}

fn accepting(until: &str) -> Value {
    json!({"kind": "open_port", "subjects": ["8080/tcp"], "reason": "The preview for one client.", "until": until})
}

fn day(days: i64) -> String {
    let day = laravel::now().plus(days.days()).timestamp().in_tz("UTC").unwrap();
    day.date().to_string()
}

#[laravel::test]
async fn an_accepted_risk_is_not_fine_and_ends_by_itself(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let mine = server(&team, "0.15.0").await?;
    let other = server(&team, "0.15.0").await?;
    answers(&app, &open_port());
    look(&app, &mine).await;
    let acceptances = format!("/servers/{}/security/acceptances", mine.public_id);
    let accept = |body: Value| app.post(&*acceptances).acting_as(&owner).json(&body);

    accept(accepting(&day(0))).await.assert_invalid(&["until"]);
    accept(accepting(&day(367))).await.assert_invalid(&["until"]);
    let mut wrong = accepting(&day(30));
    wrong["subjects"] = json!(["9090/tcp"]);
    accept(wrong).await.assert_invalid(&["subjects"]);
    let mut silent = accepting(&day(30));
    silent["reason"] = json!(" ");
    accept(silent).await.assert_invalid(&["reason"]);

    accept(accepting(&day(30))).await.assert_redirect();
    accept(accepting(&day(30))).await.assert_invalid(&["subjects"]);
    let there = page(&app, &owner, &mine).await;
    assert_eq!(prop(&there, "security.count"), json!(0));
    assert_eq!(state_of(&there, "ports"), "accepted");
    assert_eq!(prop(&there, "security.detail.picture.groups.network"), "accepted");
    let row = prop(&there, "security.detail.accepted.0");
    assert_eq!((&row["title"], &row["by"]), (&json!(PORT), &json!(owner.name)));
    assert_eq!(row["there"], true);

    // Another port is something new.
    let mut two = open_port();
    let more = json!({"address": "*", "port": 9090, "program": "node", "user": "root"});
    two["listeners"].as_array_mut().unwrap().push(more);
    let rules = two["firewall"]["rules"].as_array_mut().unwrap();
    rules.push(json!({"allow": true, "ports": [9090, 9090], "protocol": "tcp"}));
    answers(&app, &two);
    look(&app, &mine).await;
    assert_eq!(prop(&page(&app, &owner, &mine).await, "security.count"), json!(1));

    let accepted = SecurityAcceptance::query().first_or_fail().await?;
    let one = format!("{acceptances}/{}", accepted.public_id);
    let elsewhere = format!(
        "/servers/{}/security/acceptances/{}",
        other.public_id, accepted.public_id
    );
    let change = json!({"reason": "Until the launch.", "until": day(60)});
    app.put(&*elsewhere)
        .acting_as(&owner)
        .json(&change)
        .await
        .assert_not_found();
    app.put(&*one).acting_as(&owner).json(&change).await.assert_redirect();
    let there = page(&app, &owner, &mine).await;
    assert_eq!(prop(&there, "security.detail.accepted.0.reason"), "Until the launch.");

    app.travel(62.days());
    let there = page(&app, &owner, &mine).await;
    assert_eq!(prop(&there, "security.count"), json!(2), "the time is over");
    assert_eq!(prop(&there, "security.detail.accepted"), json!([]));

    accept(accepting(&day(30))).await.assert_redirect();
    let accepted = SecurityAcceptance::query()
        .order_by(SecurityAcceptance::id.desc())
        .first_or_fail()
        .await?;
    let one = format!("{acceptances}/{}", accepted.public_id);
    app.delete(&*one).acting_as(&owner).await.assert_redirect();
    app.delete(&*one).acting_as(&owner).await.assert_not_found();
    assert_eq!(prop(&page(&app, &owner, &mine).await, "security.count"), json!(2));

    // Every member can read the Diary.
    let entries = AuditLog::query()
        .filter(AuditLog::action.is_in(["server.risk_accept", "server.risk_change", "server.risk_end"]))
        .get()
        .await?;
    assert_eq!(entries.len(), 4);
    for entry in entries {
        assert_eq!(entry.target, mine.name);
        assert!(!format!("{:?}", entry.meta).contains("8080"));
    }
    Ok(())
}

#[laravel::test]
async fn a_person_asks_for_a_look_now(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let server = server(&team, "0.15.0").await?;
    let queue = queue::fake();
    let ask = || {
        app.post(format!("/servers/{}/security/looks", server.public_id))
            .acting_as(&owner)
    };
    ask().await.assert_redirect();
    queue.assert_pushed_where::<LookAtSecurity>(|job| job.server_id == server.id);
    assert_eq!(
        prop(&page(&app, &owner, &server).await, "security.looking"),
        json!(true)
    );
    drop(queue);

    let runner = answers(&app, &facts());
    look(&app, &server).await;
    assert!(looks(&runner)[0].ends_with(" certificates"));
    let there = page(&app, &owner, &server).await;
    assert_eq!(prop(&there, "security.looking"), json!(false));

    // A server that does not answer does not keep the page waiting.
    let mut row = ServerSecurity::query().first_or_fail().await?;
    update!(row {
        requested_at: Some(laravel::now().timestamp())
    })
    .await?;
    app.travel(1.minute());
    support::FakeRemote::new().refusing("no route to host").install(&app);
    app.job(LookAtSecurity { server_id: server.id }).await.assert_failed();
    let there = page(&app, &owner, &server).await;
    assert_eq!(prop(&there, "security.looking"), json!(false));
    assert!(!prop(&there, "security.failed_at").is_null());
    Ok(())
}

#[laravel::test]
async fn the_page_of_all_servers_puts_the_same_thing_together(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let servers = [
        server(&team, "0.15.0").await?,
        server(&team, "0.15.0").await?,
        server(&team, "0.14.0").await?,
    ];
    let foreign = support::owner().await?.1;
    let foreign = server(&foreign, "0.15.0").await?;
    answers(&app, &open_port());
    for server in servers.iter().chain([&foreign]) {
        look(&app, server).await;
    }
    let page = app.get("/servers/security").acting_as(&owner).await;
    let things = prop(&page, "fleet.things");
    let port = things.as_array().unwrap().iter().find(|thing| thing["title"] == PORT);
    assert_eq!(port.unwrap()["servers"].as_array().unwrap().len(), 2);
    let rows = prop(&page, "fleet.servers");
    let rows = rows.as_array().unwrap();
    assert_eq!(rows.len(), 3);
    let old = rows
        .iter()
        .find(|row| row["id"] == json!(servers[2].public_id))
        .unwrap();
    assert_eq!((&old["supported"], &old["looked_at"]), (&json!(false), &Value::Null));
    Ok(())
}

#[laravel::test]
async fn a_site_with_its_database_elsewhere_counts_once(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    let mut web = Server::find_or_fail(site.server_id).await?;
    let mut data = server(&team, "0.15.0").await?;
    update!(data {
        role: ServerRole::Database
    })
    .await?;
    update!(web {
        ssh_user: "sokmo",
        agent_private_key: "fake key",
        host_key: Some("[192.0.2.1]:22 ssh-ed25519 AAAA"),
        agent_version: Some("0.15.0".to_owned()),
    })
    .await?;
    update!(site {
        database_server_id: Some(data.id),
        database_network: Some("private"),
    })
    .await?;
    create!(SiteDatabase {
        site_id: site.id,
        name: "shop",
        username: "shop"
    })
    .await?;
    answers(&app, &facts());
    look(&app, &web).await;
    look(&app, &data).await;
    let page = app.get("/servers/security").acting_as(&owner).await;
    let things = prop(&page, "fleet.things");
    let title = format!("{} has no backup schedule", site.name);
    let backups = things
        .as_array()
        .unwrap()
        .iter()
        .find(|thing| thing["title"] == json!(title));
    assert_eq!(backups.unwrap()["servers"].as_array().unwrap().len(), 2, "{things}");
    Ok(())
}

#[laravel::test]
async fn a_site_without_a_restore_test_that_worked_is_found(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let mut web = Server::find_or_fail(site.server_id).await?;
    update!(web {
        ssh_user: "sokmo",
        agent_private_key: "fake key",
        host_key: Some("[192.0.2.1]:22 ssh-ed25519 AAAA"),
        agent_version: Some("0.15.0".to_owned()),
    })
    .await?;
    create!(SiteDatabase {
        site_id: site.id,
        name: "shop",
        username: "shop"
    })
    .await?;
    let ago = |days: i64| laravel::now().minus(days.days()).timestamp();
    let mut plan = create!(BackupPlan {
        team_id: team.id,
        site_id: site.id,
        every: BackupEvery::Daily,
        keep_days: 14,
        time_zone: "UTC",
        turned_on_at: Some(ago(5)),
    })
    .await?;
    let test = async |days: i64, status: RestoreStatus| {
        let passed = status == RestoreStatus::Passed;
        create!(BackupRestore {
            team_id: team.id,
            site_id: Some(site.id),
            server_id: Some(web.id),
            site_name: &site.name,
            domain: &site.domain,
            restored_name: "",
            database_name: "shop",
            actor: "The schedule",
            purpose: RestorePurpose::WeeklyTest,
            status,
            error: (!passed).then(|| "The backup is damaged.".to_owned()),
            backup_at: ago(days),
            backup_bytes: 1_i64,
            ready_at: passed.then(|| ago(days)),
            finished_at: Some(ago(days)),
        })
        .await
    };
    answers(&app, &facts());
    let found = async || {
        look(&app, &web).await;
        let page = app.get("/servers/security").acting_as(&owner).await;
        let things = prop(&page, "fleet.things");
        let things = things.as_array().unwrap().iter();
        let of_tests = things.filter(|thing| thing["check"] == "restore_tests");
        of_tests.map(|thing| thing["title"].clone()).collect::<Vec<_>>()
    };
    let untested = json!(format!("No backup of {} was tested for 3 weeks", site.name));
    let broken = json!(format!("The last backup of {} could not be restored", site.name));

    // A new schedule has time, and then a site that had no test at all is found too.
    assert_eq!(found().await, [] as [Value; 0]);
    update!(plan {
        turned_on_at: Some(ago(22))
    })
    .await?;
    assert_eq!(found().await, [untested]);

    // Tests that fail every week are found, once.
    for days in [22, 15, 8, 1] {
        test(days, RestoreStatus::Failed).await?;
    }
    update!(plan {
        test_failing_since: Some(ago(22))
    })
    .await?;
    assert_eq!(found().await, [broken]);

    test(0, RestoreStatus::Passed).await?;
    update!(plan {
        test_failing_since: None::<laravel::time::Timestamp>
    })
    .await?;
    assert_eq!(found().await, [] as [Value; 0]);
    Ok(())
}

#[laravel::test]
async fn the_key_of_sokmo_is_not_a_person(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let mut server = server(&team, "0.15.0").await?;
    let keys = app::services::ssh_keys::generate("sokmo@test")?;
    update!(server {
        agent_private_key: keys.private_key
    })
    .await?;
    let mut facts = facts();
    facts["keys"].as_array_mut().unwrap().push(json!({
        "user": "sokmo", "fingerprint": app::services::ssh_keys::fingerprint(&keys.public_key),
        "kind": "ssh-ed25519", "comment": "sokmo@test", "file": "/home/sokmo/.ssh/authorized_keys",
    }));
    answers(&app, &facts);
    look(&app, &server).await;
    let people = prop(&page(&app, &owner, &server).await, "security.detail.picture.people");
    assert_eq!(people.as_array().unwrap().len(), 1, "{people}");
    assert_eq!(people[0]["name"], "maria@laptop");
    Ok(())
}

#[laravel::test]
async fn an_agent_reads_what_the_person_behind_the_token_may_read(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let server = server(&team, "0.15.0").await?;
    let runner = answers(&app, &open_port());
    look(&app, &server).await;
    let deployer = User::factory().create().await?;
    deployer
        .teams()
        .attach((
            team.id,
            joined!(Membership {
                role: TeamRole::Deployer
            }),
        ))
        .await?;
    let asked = looks(&runner).len();

    for (user, sees) in [(&owner, true), (&deployer, false)] {
        let mut user = user.clone();
        update!(user {
            current_team_id: team.id
        })
        .await?;
        let token = AccessToken::issue(&user, "look", TokenScope::Read).await?;
        let body = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "server_security", "arguments": {"server_id": server.id}},
        });
        let answer = app
            .post("/mcp")
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", "2025-06-18")
            .token(&token.plain_text)
            .body(body.to_string())
            .await
            .json();
        let data = &answer["result"]["structuredContent"];
        assert_eq!(data["to_look_at"], 1, "{answer}");
        assert_eq!(data["things"][0]["title"] == PORT, sees);
        assert_eq!(answer.to_string().contains("8080"), sees);
    }
    assert_eq!(looks(&runner).len(), asked, "it never asks the server");
    Ok(())
}
