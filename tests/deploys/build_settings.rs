//! Where a site is built and with what: its page, the Composer of its server, new sites and agents.

use app::actions::{server_builds, server_composers};
use app::jobs::{ChangeComposer, RemoveSite, RunDeployment};
use app::models::{
    AccessToken, AuditLog, BuildState, BuildsOn, DeploymentStatus, Membership, NextPush, PhpChangeState, Release,
    Server, ServerComposer, ServerMetric, Site, SiteBuild, SitePhpChange, StepStatus, Team, TeamRole, TokenScope, User,
};
use app::services::jobs::Next;
use laravel::db::Json;
use laravel::http::client;
use laravel::model::{create, joined, update};
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;
use sokmo_engine::FakeResponse;
use sokmo_engine::job::{JobRequest, JobWork};

use crate::server_builds::{
    FIRST, SECOND, answer, build_of, code, count, deploy_of, github, head, now, on_agent, props, queued,
    server_that_builds, shop, team,
};
use crate::support::SignsIn as _;

pub async fn someone(team: &Team, role: TeamRole) -> laravel::Result<User> {
    let mut user = User::factory().create().await?;
    user.teams().attach((team, joined!(Membership { role }))).await?;
    update!(user {
        current_team_id: team.id
    })
    .await?;
    Ok(user)
}

pub async fn save(app: &Application, user: &User, site: &Site, body: Value) -> TestResponse {
    app.put(format!("/sites/{}/build", site.public_id))
        .acting_as(user)
        .json(body)
        .await
}

async fn memory(server_id: u64) -> laravel::Result<()> {
    create!(ServerMetric {
        server_id,
        mem_total_bytes: Some(1024 * 1024 * 1024),
        mem_available_bytes: Some(700 * 1024 * 1024),
        swap_total_bytes: Some(1024 * 1024 * 1024),
        captured_at: laravel::now(),
    })
    .await?;
    Ok(())
}

#[laravel::test]
async fn each_setting_of_a_build_is_saved_and_goes_back(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    memory(site.server_id).await?;
    let url = format!("/sites/{}/build", site.public_id);
    let before = props(&app, &user, &url).await["build"].clone();
    let suggested = before["commands"]["install"]["suggestion"].as_str().unwrap().to_owned();
    assert!(suggested.starts_with("composer install"), "{suggested}");
    assert_eq!(before["builds_on"], "server");
    assert_eq!(before["refusal"], Value::Null);
    assert_eq!(before["commands"]["install"]["custom"], false);
    assert_eq!(before["composer"]["installs_first"], true);
    assert_eq!(before["last"], json!([]));

    let auth = "{\n  \"http-basic\": { \"repo.example.com\": { \"username\": \"a\", \"password\": \"hush-1\" } }\n}";
    save(
        &app,
        &user,
        &site,
        json!({
            "memory_mib": 800, "install": "composer install --no-dev\r\nphp artisan about", "composer_auth": auth,
            "before_live": "API=hush-2 php artisan migrate --force", "after_live": "php artisan queue:restart",
        }),
    )
    .await
    .assert_redirect_to(&url);
    let saved = Site::find_or_fail(site.id).await?;
    let own = saved.build_commands.as_ref().unwrap();
    assert_eq!(
        own.install.as_deref(),
        Some("composer install --no-dev\nphp artisan about")
    );
    assert_eq!(saved.build_memory_mib, Some(800));
    assert!(!saved.composer_auth.as_deref().unwrap().contains('\n'));

    let page = props(&app, &user, &url).await;
    assert_eq!(page["build"]["has_composer_auth"], true);
    assert_eq!(page["build"]["memory"]["limit_mib"], 800);
    assert_eq!(page["build"]["commands"]["after_live"]["custom"], true);
    assert!(!page.to_string().contains("hush-1"));
    // Who may change a command reads it, because it can hold a password.
    let deployer = someone(&team, TeamRole::Deployer).await?;
    let page = props(&app, &deployer, &url).await;
    assert_eq!(page["build"]["commands"]["before_live"]["value"], Value::Null);
    assert_eq!(page["build"]["commands"]["before_live"]["custom"], true);
    assert!(!page.to_string().contains("hush-2"));

    let told = AuditLog::query()
        .filter(AuditLog::action.eq("site.build"))
        .order_by(AuditLog::id.desc())
        .first_or_fail()
        .await?;
    let told = serde_json::to_string(&told.meta)?;
    assert!(told.contains("the command before going live") && told.contains("the sign-in for packages"));
    assert!(!told.contains("hush"), "{told}");

    // A field that is not there stays. The suggested command is no own one.
    save(&app, &user, &site, json!({ "install": suggested, "memory_mib": null }))
        .await
        .assert_redirect();
    let saved = Site::find_or_fail(site.id).await?;
    assert_eq!(saved.build_memory_mib, None);
    let own = saved.build_commands.as_ref().unwrap();
    assert!(own.install.is_none() && own.before_live.is_some() && saved.composer_auth.is_some());
    save(
        &app,
        &user,
        &site,
        json!({ "before_live": "", "after_live": null, "composer_auth": null }),
    )
    .await
    .assert_redirect();
    let saved = Site::find_or_fail(site.id).await?;
    assert!(saved.build_commands.is_none() && saved.composer_auth.is_none());
    // Nothing new, so the Diary says nothing.
    let entries = AuditLog::query().count().await?;
    save(&app, &user, &site, json!({ "builds_on": "server" }))
        .await
        .assert_redirect();
    assert_eq!(AuditLog::query().count().await?, entries);
    Ok(())
}

#[laravel::test]
async fn a_setting_that_cannot_work_is_refused_with_the_reason(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    memory(site.server_id).await?;
    for (field, value) in [
        ("memory_mib", json!(300)),
        ("memory_mib", json!(4000)),
        ("install", json!("x".repeat(4097))),
        ("before_live", json!("a\u{0}b")),
        ("composer_auth", json!("not json")),
        ("composer_auth", json!("[1]")),
        ("builds_on", json!("elsewhere")),
    ] {
        let response = save(&app, &user, &site, json!({ field: value.clone() })).await;
        response.assert_status(422);
        assert!(
            response.json()["errors"][field].is_array(),
            "{field} {value}: {}",
            response.json()
        );
    }
    for role in [TeamRole::Deployer, TeamRole::Viewer] {
        let person = someone(&team, role).await?;
        save(&app, &person, &site, json!({ "builds_on": "github" }))
            .await
            .assert_forbidden();
    }
    let (stranger, _) = crate::support::owner().await?;
    save(&app, &stranger, &site, json!({ "builds_on": "github" }))
        .await
        .assert_not_found();
    let saved = Site::find_or_fail(site.id).await?;
    assert_eq!(saved.updated_at, site.updated_at);

    // An old agent: GitHub Actions goes on, and the choice says what is needed.
    on_agent(site.server_id, "0.12.0").await?;
    save(&app, &user, &site, json!({ "builds_on": "github" }))
        .await
        .assert_redirect();
    let url = format!("/sites/{}/build", site.public_id);
    let refusal = props(&app, &user, &url).await["build"]["refusal"].clone();
    assert!(refusal.as_str().unwrap().contains("0.17.0"), "{refusal}");
    for body in [
        json!({ "builds_on": "server" }),
        json!({ "before_live": "php artisan about" }),
    ] {
        save(&app, &user, &site, body).await.assert_invalid(&["build"]);
    }

    let (other, _) = crate::support::site_with_releases(&team, 1).await?;
    save(&app, &user, &other, json!({ "builds_on": "server" }))
        .await
        .assert_invalid(&["build"]);
    app.get(format!("/sites/{}/build", other.public_id))
        .acting_as(&user)
        .await
        .assert_not_found();
    Ok(())
}

#[laravel::test]
async fn composer_is_changed_between_builds_and_goes_back(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        host_key: "ssh-ed25519 AAAA"
    })
    .await?;
    let url = format!("/servers/{}/composer", server.public_id);
    let ask = async |who: &User, version: &str| app.put(&url).acting_as(who).json(json!({ "version": version })).await;
    // The first build brings it.
    ask(&user, "newest").await.assert_invalid(&["composer"]);
    create!(ServerComposer {
        server_id: server.id,
        version: "2.9.3",
        before: Some("2.8.12".to_owned()),
        chosen: false,
    })
    .await?;
    // Somebody else went back meanwhile, so the page shows other versions than there are.
    ask(&user, "2.9.3").await.assert_invalid(&["composer"]);
    let deployer = someone(&team, TeamRole::Deployer).await?;
    ask(&deployer, "newest").await.assert_forbidden();

    let updates = format!("/servers/{}/updates", server.public_id);
    let shown = props(&app, &user, &updates).await["composer"].clone();
    assert_eq!(
        (&shown["version"], &shown["before"]),
        (&json!("2.9.3"), &json!("2.8.12"))
    );
    assert_eq!(
        (&shown["sites"], &shown["changing"]),
        (&json!([site.name]), &Value::Null)
    );

    let build = queued(&site, FIRST).await?;
    code(&http);
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Ask);
    ask(&user, "2.8.12").await.assert_redirect();
    ask(&user, "newest").await.assert_invalid(&["composer"]);
    queue.assert_pushed_times::<ChangeComposer>(1);
    // The build that runs ends first.
    assert_eq!(server_composers::advance(&remote, server.id).await?, Next::Later);
    assert_eq!(count(&remote, "build.start"), 1);
    now(
        &remote.runner,
        [("build.status", answer("stopped", "getting_code", json!({})))],
    );
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Over);

    now(&remote.runner, []);
    assert_eq!(server_composers::advance(&remote, server.id).await?, Next::Ask);
    let sent = remote.runner.history();
    let sent = sent.iter().rev().find(|ran| ran.key == "build.start").unwrap();
    let request: JobRequest = serde_json::from_slice(sent.stdin.as_deref().unwrap())?;
    let JobWork::SetComposer { version, .. } = &request.work else {
        panic!("not a change of Composer")
    };
    assert_eq!(version.as_deref(), Some("2.8.12"));
    // A build waits for it.
    let next = queued(&site, SECOND).await?;
    assert_eq!(server_builds::advance(&remote, &hub, next.id).await?, Next::Later);
    assert_eq!(count(&remote, "build.start"), 2);

    let done = json!({ "composer": { "now": "2.8.12", "before": "2.9.3", "chosen": true } });
    // It says so before it does it. After a power cut now, the server has the one from before.
    now(
        &remote.runner,
        [("build.status", answer("running", "starting", done.clone()))],
    );
    assert_eq!(server_composers::advance(&remote, server.id).await?, Next::Ask);
    let shown = props(&app, &user, &updates).await["composer"].clone();
    assert_eq!(
        (&shown["version"], &shown["before"]),
        (&json!("2.9.3"), &json!("2.8.12"))
    );
    now(
        &remote.runner,
        [("build.status", answer("succeeded", "starting", done))],
    );
    assert_eq!(server_composers::advance(&remote, server.id).await?, Next::Over);
    let shown = props(&app, &user, &updates).await["composer"].clone();
    assert_eq!(
        (&shown["version"], &shown["before"]),
        (&json!("2.8.12"), &json!("2.9.3"))
    );
    assert_eq!((&shown["changing"], &shown["error"]), (&Value::Null, &Value::Null));
    assert_eq!(shown["chosen"], true);
    now(&remote.runner, []);
    code(&http);
    server_builds::advance(&remote, &hub, next.id).await?;
    assert_eq!(count(&remote, "build.start"), 3);
    Ok(())
}

#[laravel::test]
async fn an_answer_of_a_newer_agent_does_not_end_a_change_of_composer(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let remote = server_that_builds();
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        host_key: "ssh-ed25519 AAAA"
    })
    .await?;
    create!(ServerComposer {
        server_id: server.id,
        version: "2.9.3",
        before: Some("2.8.12".to_owned()),
        chosen: false,
    })
    .await?;
    app.put(format!("/servers/{}/composer", server.public_id))
        .acting_as(&user)
        .json(json!({ "version": "2.8.12" }))
        .await
        .assert_redirect();
    let newer = crate::support::backups::from_the_future;
    now(
        &remote.runner,
        [
            ("build.start", newer()),
            ("build.status", FakeResponse::ok().stdout(r#"{"answer":"unknown"}"#)),
        ],
    );
    assert_eq!(server_composers::advance(&remote, server.id).await?, Next::Ask);

    let updates = format!("/servers/{}/updates", server.public_id);
    now(&remote.runner, [("build.status", newer())]);
    for hours in [0, 3, 3] {
        app.travel(hours.hours());
        assert_eq!(server_composers::advance(&remote, server.id).await?, Next::Silent);
        let shown = props(&app, &user, &updates).await["composer"].clone();
        assert_eq!(shown["changing"], "before");
        let note = shown["error"].as_str().unwrap();
        assert!(
            note.contains("is newer than this Sokmo") && note.contains("Update Sokmo"),
            "{note}"
        );
    }
    now(&remote.runner, []);
    assert_eq!(server_composers::advance(&remote, server.id).await?, Next::Ask);
    let shown = props(&app, &user, &updates).await["composer"].clone();
    assert_eq!((&shown["changing"], &shown["error"]), (&json!("before"), &Value::Null));
    Ok(())
}

#[laravel::test]
async fn the_page_knows_the_newest_composer_2_and_who_decides(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let mut composer = create!(ServerComposer {
        server_id: site.server_id,
        version: "2.9.3",
        before: Some("2.8.12".to_owned()),
        chosen: false,
    })
    .await?;
    let stable = ["3.0.0", "2.2.34", "2.9.4", "2.8.12"].map(|version| json!({ "version": version }));
    let list = json!({ "stable": stable, "preview": [{ "version": "2.10.0" }] });
    let _http = client::fake().with("https://getcomposer.org/versions", list);
    server_composers::move_along().await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        host_key: "ssh-ed25519 AAAA"
    })
    .await?;
    let updates = format!("/servers/{}/updates", server.public_id);
    let shown = props(&app, &user, &updates).await["composer"].clone();
    assert_eq!((&shown["newest"], &shown["chosen"]), (&json!("2.9.4"), &json!(false)));

    // A build found a newer one before the panel looked again.
    update!(composer {
        version: "2.9.5",
        chosen: true
    })
    .await?;
    let shown = props(&app, &user, &updates).await["composer"].clone();
    assert_eq!((&shown["newest"], &shown["chosen"]), (&json!("2.9.5"), &json!(true)));
    Ok(())
}

#[laravel::test]
async fn a_site_that_builds_can_be_removed(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let build = queued(&site, FIRST).await?;
    code(&http);
    server_builds::advance(&remote, &hub, build.id).await?;
    let runner = remote.install(&app);
    let remove = async || {
        app.delete(format!("/sites/{}", site.public_id))
            .signed_in_as(&user)
            .form([("confirmation", site.name.as_str()), ("forget", "false")])
            .await
    };
    remove().await.assert_redirect();
    queue.assert_pushed_times::<RemoveSite>(1);
    // A server that does not say that the build ended keeps the site.
    let removal = async || -> laravel::Result<RemoveSite> {
        let removal_id = Site::find_or_fail(site.id).await?.removal_id.unwrap();
        Ok(RemoveSite {
            site_id: site.id,
            removal_id,
            instead: None,
        })
    };
    now(&runner, [("build.stop", FakeResponse::exit(1))]);
    let _ = Box::pin(app.job(removal().await?).into_future()).await;
    let kept = Site::find_or_fail(site.id).await?;
    assert!(
        kept.removal_error
            .as_deref()
            .unwrap()
            .contains("Could not stop the build")
    );
    assert!(!runner.keys().contains(&"site.remove".to_owned()));
    assert_eq!(build_of(&site).await?.state, BuildState::Running);

    now(&runner, []);
    remove().await.assert_redirect();
    let started = runner.keys().len();
    Box::pin(app.job(removal().await?).into_future())
        .await
        .assert_succeeded();
    app.assert_model_missing(&site).await;
    let keys = runner.keys().split_off(started);
    let at = |key: &str| keys.iter().position(|ran| ran == key);
    assert!(at("build.stop") < at("build.drop"), "{keys:?}");
    assert!(
        at("build.drop").is_some() && at("build.drop") < at("site.remove"),
        "{keys:?}"
    );
    assert_eq!(SiteBuild::query().count().await?, 0);
    Ok(())
}

/// Each of them would take the ground from under a build.
#[laravel::test]
async fn php_and_the_server_stay_while_a_site_builds(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let build = queued(&site, FIRST).await?;
    let php = async || {
        app.put(format!("/sites/{}/php-version", site.public_id))
            .acting_as(&user)
            .json(json!({ "version": "8.4" }))
            .await
    };
    php().await.assert_invalid(&["version"]);
    let mut server = Server::find_or_fail(site.server_id).await?;
    let gone = laravel::now().minus(1.hours()).timestamp();
    update!(server {
        metrics_failed_at: Some(gone),
        metrics_failures: 2
    })
    .await?;
    app.delete(format!("/servers/{}", server.public_id))
        .signed_in_as(&user)
        .json(json!({ "confirmation": server.name }))
        .await
        .assert_invalid(&["server"]);

    // The other way round, the build waits until PHP has changed.
    let mut change = create!(SitePhpChange {
        site_id: site.id,
        actor: "Ada",
        from_version: "8.5",
        to_version: "8.4",
    })
    .await?;
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Later);
    assert_eq!(count(&remote, "build.start"), 0);
    update!(change {
        state: PhpChangeState::Done
    })
    .await?;
    code(&http);
    server_builds::advance(&remote, &hub, build.id).await?;
    assert_eq!(count(&remote, "build.start"), 1);
    php().await.assert_invalid(&["version"]);
    Ok(())
}

/// It is code of the branch that the person just left.
#[laravel::test]
async fn a_push_that_waits_goes_with_its_branch(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    queued(&site, FIRST).await?;
    let push = NextPush {
        sha: SECOND.to_owned(),
        message: "Two".to_owned(),
        unsure_since: None,
    };
    update!(site {
        next_push: Some(Json(push))
    })
    .await?;
    let to = async |branch: &str| {
        app.put(format!("/sites/{}/branch", site.public_id))
            .acting_as(&user)
            .json(json!({ "branch": branch }))
            .await
            .assert_redirect();
        Site::find_or_fail(site.id).await
    };
    let branch = site.branch.clone();
    assert!(to(&branch).await?.next_push.is_some(), "nothing changed");
    assert!(to("next").await?.next_push.is_none());
    Ok(())
}

#[laravel::test]
async fn a_waiting_build_does_not_begin_on_a_site_that_goes_away(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let mut site = shop(&team).await?;
    let (hub, http) = github(&app);
    let remote = server_that_builds();
    let build = queued(&site, FIRST).await?;
    update!(site {
        removing_at: laravel::now(),
        removal_id: laravel::str::uuid()
    })
    .await?;
    code(&http);
    assert_eq!(server_builds::advance(&remote, &hub, build.id).await?, Next::Ask);
    assert_eq!(count(&remote, "build.start"), 0);
    Ok(())
}

#[laravel::test]
async fn a_new_site_builds_where_the_form_says(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let old = shop(&team).await?;
    let server = on_agent(old.server_id, "0.17.0").await?;
    let form = |name: &str, more: Value| {
        let mut form = json!({
            "server_id": server.public_id, "name": name, "domain": format!("{name}.example.com"),
            "repository": "acme/shop", "branch": "main", "runtime": "php", "php_version": "8.4"
        });
        for (key, value) in more.as_object().into_iter().flatten() {
            form[key] = value.clone();
        }
        form
    };
    let make = async |form: Value| app.post("/sites").acting_as(&user).json(form).await;
    make(form("one", json!({ "builds_on": "server" })))
        .await
        .assert_redirect();
    make(form("two", json!({}))).await.assert_redirect();
    let on = async |name: &str| {
        Site::first_where(Site::name.eq(name))
            .await
            .map(|site| site.unwrap().builds_on)
    };
    assert_eq!(
        (on("one").await?, on("two").await?),
        (BuildsOn::Server, BuildsOn::Github)
    );

    let go = json!({ "builds_on": "server", "runtime": "go", "php_version": null, "binary_name": "shop" });
    make(form("three", go)).await.assert_invalid(&["builds_on"]);
    on_agent(server.id, "0.16.0").await?;
    let body = form("four", json!({ "builds_on": "server" }));
    make(body).await.assert_invalid(&["builds_on"]);
    let page = props(&app, &user, "/sites/create").await;
    let options = page["servers"].as_array().unwrap();
    let option = options.iter().find(|one| one["id"] == json!(server.public_id)).unwrap();
    assert!(option["build_problem"].as_str().unwrap().contains("0.17.0"), "{option}");
    // The card of the build and those of the databases say the same about how a newer agent comes.
    let way = "Servers install a new agent by themselves within a day of its release. If this one did not, see \
               Updates on its server page.";
    for said in [&option["build_problem"], &option["guest_refusals"]["mariadb"]] {
        assert!(said.as_str().unwrap().ends_with(way), "{option}");
    }
    Ok(())
}

#[laravel::test]
async fn a_warning_after_going_live_is_on_the_page_of_the_deploy(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    save(&app, &user, &site, json!({ "after_live": "php artisan about" }))
        .await
        .assert_redirect();
    site = Site::find_or_fail(site.id).await?;
    let build = queued(&site, FIRST).await?;
    let mut deployment = deploy_of(&build).await?;
    let steps = deployment.steps().get().await?;
    let mut last = steps.into_iter().find(|step| step.key == "after_live").unwrap();
    update!(last {
        status: StepStatus::Failed
    })
    .await?;
    // The second went live too, and only its visitors did not reach it.
    for (status, cause, warned) in [
        (DeploymentStatus::Succeeded, None, true),
        (DeploymentStatus::Failed, Some("domain"), true),
        (DeploymentStatus::Failed, Some("app"), false),
    ] {
        update!(deployment { status, cause }).await?;
        let page = props(&app, &user, &format!("/deployments/{}", deployment.public_id)).await;
        // Another release can be live by the time somebody reads it.
        let warning = "The command after going live failed. The release went live. The log says why.";
        assert_eq!(page["warnings"][0] == warning, warned, "{cause:?}");
        assert_eq!(page["deployment"]["status"], json!(status));
        let list = props(&app, &user, "/deployments").await;
        let row = &list["deployments"][0];
        assert_eq!(row["id"], json!(deployment.public_id));
        assert_eq!(row["failed_after_live_step"], json!(warned.then_some(last.position)));
    }
    Ok(())
}

/// An agent's call, and what it got.
pub async fn call(app: &Application, token: &str, tool: &str, arguments: Value) -> Value {
    let call = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": arguments }
    });
    app.post("/mcp")
        .token(token)
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-06-18")
        .body(call.to_string())
        .await
        .json()["result"]
        .clone()
}

#[laravel::test]
async fn an_agent_reads_and_sets_the_build_and_starts_one(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    memory(site.server_id).await?;
    save(
        &app,
        &user,
        &site,
        json!({ "before_live": "KEY=hush-2 true", "composer_auth": "{\"bearer\":{\"a.example.com\":\"hush-1\"}}" }),
    )
    .await
    .assert_redirect();
    site = Site::find_or_fail(site.id).await?;
    let (_, http) = github(&app);
    let admin = AccessToken::issue(&user, "agent", TokenScope::Admin).await?.plain_text;
    let reader = AccessToken::issue(&user, "reader", TokenScope::Read).await?.plain_text;

    let told = call(&app, &reader, "get_build", json!({ "site_id": site.id })).await;
    let build = &told["structuredContent"];
    assert_eq!(
        (&build["builds_on"], &build["last"]),
        (&json!("server"), &Value::Null),
        "{told}"
    );
    assert_eq!(build["own_commands"], json!(["before_live"]));
    assert_eq!(build["has_sign_in"], true);
    assert!(!told.to_string().contains("hush"), "{told}");

    let wish = json!({ "site_id": site.id, "memory_mib": 700 });
    let refused = call(&app, &reader, "set_build", wish.clone()).await;
    assert_ne!(refused["structuredContent"]["memory_mib"], 700);
    assert_eq!(Site::find_or_fail(site.id).await?.build_memory_mib, None);
    let told = call(&app, &admin, "set_build", wish).await;
    assert_eq!(told["structuredContent"]["memory_mib"], 700, "{told}");
    let told = call(
        &app,
        &admin,
        "set_build",
        json!({ "site_id": site.id, "memory_mib": 4000 }),
    )
    .await;
    assert_eq!(told["isError"], true, "{told}");

    // Only the newest commit of the branch, so an agent does not put old code live.
    head(&http, SECOND);
    let wish = json!({ "site_id": site.id, "sha": FIRST });
    let told = call(&app, &admin, "deploy_site", wish.clone()).await;
    assert_eq!(told["isError"], true, "{told}");
    assert_eq!(SiteBuild::query().count().await?, 0);
    head(&http, FIRST);
    let told = call(&app, &admin, "deploy_site", wish).await;
    assert_ne!(told["isError"], true, "{told}");
    let build = build_of(&site).await?;
    let deployment = deploy_of(&build).await?;
    assert_eq!(Release::find_or_fail(deployment.release_id).await?.sha, FIRST);
    queue.assert_not_pushed::<RunDeployment>();
    let told = call(&app, &reader, "get_build", json!({ "site_id": site.id })).await;
    assert_eq!(told["structuredContent"]["last"]["state"], "waiting", "{told}");
    assert_eq!(told["structuredContent"]["last"]["builds_on"], "server");
    Ok(())
}

/// GitHub answers for a Laravel app with these scripts in its `package.json`.
fn holds(app: &Application, site: &Site, scripts: Value, lock: u64) {
    let (_, http) = github(app);
    let token = r#"{"token":"ghs_test","expires_at":"2026-12-25T12:00:00Z"}"#;
    http.always("/access_tokens", 201, token);
    let repository = json!({
        "full_name": site.repository, "private": true, "default_branch": "main",
        "pushed_at": "2026-12-19T00:00:00Z", "owner": { "type": "Organization" },
    });
    let catalog = json!({ "total_count": 1, "repositories": [repository] });
    http.always("/installation/repositories", 200, catalog.to_string());
    // The last rule that fits wins.
    let files = [("composer.json", 90), ("package.json", 90), ("composer.lock", lock)]
        .map(|(name, size)| json!({ "type": "file", "name": name, "size": size }));
    http.always("/contents", 200, json!(files).to_string());
    http.always("/contents/.github", 404, "");
    let composer = json!({ "require": { "php": "^8.3", "laravel/framework": "^13.0" } });
    http.always("/contents/composer.json", 200, composer.to_string());
    http.always("/contents/composer.lock", 200, "{}");
    http.always("/contents/package.json", 200, json!({ "scripts": scripts }).to_string());
}

/// What a new site may not choose, a site that is there may not either.
#[laravel::test]
async fn a_site_moves_to_its_server_only_when_that_can_build_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    update!(site {
        builds_on: BuildsOn::Github
    })
    .await?;
    let admin = AccessToken::issue(&user, "agent", TokenScope::Admin).await?.plain_text;
    let branch = format!("/sites/{}/branch?branch={}", site.public_id, site.branch);
    let known = async || app.get(&branch).acting_as(&user).await.json()["server_build"]["possible"].clone();

    // Its lock file is too large to read, and has nothing to do with it.
    holds(&app, &site, json!({ "build": "vite build" }), 2_000_000);
    assert_eq!(known().await, true);
    // Its frontend needs a newer agent than the app itself.
    let refused = save(&app, &user, &site, json!({ "builds_on": "server" })).await;
    let said = refused.json()["errors"]["build"][0]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(
        said.contains("needs sokmo-agent 0.19.0 to build an app with a frontend"),
        "{said}"
    );
    let wish = json!({ "site_id": site.id, "builds_on": "server" });
    let told = call(&app, &admin, "set_build", wish.clone()).await;
    assert!(
        told["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .contains("0.19.0"),
        "{told}"
    );
    assert_eq!(Site::find_or_fail(site.id).await?.builds_on, BuildsOn::Github);

    holds(&app, &site, json!({ "lint": "eslint", "build": " " }), 90);
    assert_eq!(known().await, true);
    let told = call(&app, &admin, "set_build", wish).await;
    assert_eq!(told["structuredContent"]["builds_on"], "server", "{told}");

    // GitHub does not answer. The build says it then.
    let mut site = Site::find_or_fail(site.id).await?;
    update!(site {
        builds_on: BuildsOn::Github
    })
    .await?;
    let (_, http) = github(&app);
    http.always("", 500, "");
    save(&app, &user, &site, json!({ "builds_on": "server" }))
        .await
        .assert_redirect();
    assert_eq!(Site::find_or_fail(site.id).await?.builds_on, BuildsOn::Server);
    Ok(())
}

#[laravel::test]
async fn a_site_with_a_frontend_moves_to_a_server_with_the_new_agent(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    update!(site {
        builds_on: BuildsOn::Github
    })
    .await?;
    on_agent(site.server_id, "0.19.0").await?;
    holds(&app, &site, json!({ "build": "vite build" }), 90);
    save(&app, &user, &site, json!({ "builds_on": "server" }))
        .await
        .assert_redirect();
    let moved = Site::find_or_fail(site.id).await?;
    assert_eq!(moved.builds_on, BuildsOn::Server);
    // The page has it from the same answer.
    assert!(moved.frontend_found.as_ref().unwrap().builds);
    Ok(())
}

#[laravel::test]
async fn an_agent_hears_that_the_push_that_waited_is_gone(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    let push = NextPush {
        sha: SECOND.to_owned(),
        message: "Two".to_owned(),
        unsure_since: None,
    };
    update!(site {
        next_push: Some(Json(push))
    })
    .await?;
    let admin = AccessToken::issue(&user, "agent", TokenScope::Admin).await?.plain_text;
    let wish = json!({ "site_id": site.id, "builds_on": "github" });
    let told = call(&app, &admin, "set_build", wish).await;
    let build = &told["structuredContent"];
    assert_eq!(
        (&build["builds_on"], &build["next_sha"]),
        (&json!("github"), &Value::Null),
        "{told}"
    );
    Ok(())
}

#[laravel::test]
async fn a_push_that_waits_is_on_the_page_and_github_drops_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    let push = NextPush {
        sha: SECOND.to_owned(),
        message: "Two\n\nlines".to_owned(),
        unsure_since: None,
    };
    update!(site {
        next_push: Some(Json(push))
    })
    .await?;
    let url = format!("/sites/{}/build", site.public_id);
    assert_eq!(
        props(&app, &user, &url).await["build"]["waiting_push"],
        json!({ "sha": SECOND, "message": "Two" })
    );
    // Only GitHub knows whether it is the newest one, and the page may not promise it.
    let asked = laravel::now().timestamp();
    let unsure = NextPush {
        unsure_since: Some(asked),
        ..site.next_push.as_ref().unwrap().0.clone()
    };
    update!(site {
        next_push: Some(Json(unsure))
    })
    .await?;
    assert_eq!(
        props(&app, &user, &url).await["build"]["waiting_push"],
        json!({ "sha": SECOND, "message": "Two", "unsure_since": asked })
    );
    let saved = save(&app, &user, &site, json!({ "builds_on": "github" })).await;
    saved.assert_redirect();
    app.get(format!("/sites/{}", site.public_id))
        .acting_as(&user)
        .with_cookies_from(&saved)
        .await
        .assert_inertia()
        .flash(
            "success",
            "GitHub Actions builds this site now. If the push that waited for the server does not go live, press \
             Deploy now.",
        );
    let page = props(&app, &user, &url).await;
    assert_eq!(page["build"]["waiting_push"], Value::Null);
    assert_eq!(page["site"]["builds_on"], "github");
    assert_eq!(SiteBuild::query().count().await?, 0);
    Ok(())
}
