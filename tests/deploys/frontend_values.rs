//! The values of the environment that a build writes into the JavaScript: which ones a build of the server took, and
//! what the page says about them.

use app::models::{
    AuditLog, BuildState, Deployment, DeploymentStatus, DeploymentStep, FoundFrontend, Release, Site, SiteBuild,
    StepStatus, User,
};
use laravel::db::Json;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::{Dates, Timestamp, ToSpan};
use serde_json::Value;

use crate::frontend_builds::{REACT, frontend, holds, sent, takes};
use crate::server_builds::{FIRST, code, deploy_of, github, on_agent, props, queued, shop, team};
use crate::support::{self, FakeRemote, SignsIn as _};
use app::actions::server_builds;

async fn page(app: &Application, user: &User, site: &Site) -> Value {
    props(app, user, &format!("/sites/{}/environment", site.public_id)).await
}

async fn waiting(app: &Application, user: &User, site: &Site) -> Value {
    let page = page(app, user, site).await;
    let keys = page["env_next_build"].as_array().unwrap().iter();
    keys.map(|entry| entry["key"].clone()).collect()
}

async fn set(app: &Application, user: &User, site: &Site, key: &str, value: &str) {
    app.post(format!("/sites/{}/environment", site.public_id))
        .signed_in_as(user)
        .json(json!({ "key": key, "value": value }))
        .await
        .assert_redirect();
}

/// A live release that the server got in line an hour ago and began with half an hour later.
async fn built(site: &Site, with_a_frontend: bool) -> laravel::Result<Release> {
    let ago = |minutes: i64| Timestamp::now().minus(minutes.minutes());
    let mut release = create!(Release {
        site_id: site.id,
        sha: "e".repeat(40),
        build_id: Some(500_u64),
        built_here: true,
        message: "Live",
        path: format!("{}/releases/live", site.base_dir()),
    })
    .await?;
    update!(release { created_at: ago(60) }).await?;
    let deployment: Deployment = support::deployed(site, &release, DeploymentStatus::Succeeded).await?;
    for (position, key) in [(-1, "build_frontend"), (0, "build_pack")] {
        if with_a_frontend || key == "build_pack" {
            create!(deployment.steps() {
                position: position,
                key,
                label: key,
                command: "",
                status: StepStatus::Ok,
            })
            .await?;
        }
    }
    create!(SiteBuild {
        deployment_id: deployment.id,
        site_id: site.id,
        server_id: site.server_id,
        memory_mib: 1024,
        state: BuildState::Built,
        sent_at: Some(ago(30)),
    })
    .await?;
    support::is_live(site, &release).await?;
    Ok(release)
}

async fn has_a_frontend(site: &mut Site, builds: bool) -> laravel::Result<()> {
    let found = FoundFrontend {
        builds,
        ..FoundFrontend::default()
    };
    update!(site {
        frontend_found: Some(Json(found))
    })
    .await
}

/// The site can have another branch or another commit by now, with a frontend or without one.
#[laravel::test]
async fn the_release_itself_says_who_made_its_javascript(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    for (made_here, waits) in [(true, json!([])), (false, json!(["VITE_API_URL"]))] {
        for has_one_now in [true, false] {
            let mut site = shop(&team).await?;
            update!(site {
                environment: "VITE_API_URL=old"
            })
            .await?;
            has_a_frontend(&mut site, has_one_now).await?;
            built(&site, made_here).await?;
            // Between the push and the beginning of its build.
            set(&app, &user, &site, "VITE_API_URL", "new").await;
            let row = app::models::AuditLog::query().filter(app::models::AuditLog::target.eq(site.domain.as_str()));
            update!(row {
                created_at: Timestamp::now().minus(45.minutes())
            })
            .await?;
            let site = Site::find_or_fail(site.id).await?;
            assert_eq!(waiting(&app, &user, &site).await, waits, "{made_here} {has_one_now}");
        }
    }
    Ok(())
}

#[laravel::test]
async fn a_value_that_another_one_takes_waits_for_the_next_build_too(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let environment = "SHORT=Shop\nAPP_NAME=\"My ${SHORT}\"\nMAIL_FROM_NAME=\"${APP_NAME}\"\nOTHER=1\n\
                       VITE_APP_NAME=\"${APP_NAME}\"\nVITE_PRIVATE_TOKEN=\"${APP_NAME}\"\nVITE_FIXED='${APP_NAME}'";
    let with = async |made_here: bool| -> laravel::Result<Site> {
        let mut site = shop(&team).await?;
        update!(site {
            environment: environment,
            environment_config_keys: ["SHORT", "APP_NAME", "OTHER", "VITE_APP_NAME", "VITE_FIXED"]
                .map(str::to_owned)
                .to_vec(),
        })
        .await?;
        has_a_frontend(&mut site, made_here).await?;
        built(&site, made_here).await?;
        Site::find_or_fail(site.id).await
    };
    let site = with(true).await?;
    set(&app, &user, &site, "OTHER", "2").await;
    assert_eq!(waiting(&app, &user, &site).await, json!([]));
    set(&app, &user, &site, "SHORT", "Store").await;
    assert_eq!(waiting(&app, &user, &site).await, json!(["VITE_APP_NAME"]));

    // The files of the commit never had a value of this page.
    let site = with(false).await?;
    set(&app, &user, &site, "SHORT", "Store").await;
    assert_eq!(waiting(&app, &user, &site).await, json!([]));
    Ok(())
}

/// Each line names the one before twice, so a short text becomes a very long value.
fn grows() -> String {
    let mut lines = vec![format!("A0={}", "x".repeat(4000))];
    lines.extend((1..6).map(|step| format!("A{step}=\"${{A{0}}}${{A{0}}}\"", step - 1)));
    lines.join("\n")
}

#[laravel::test]
async fn what_is_not_in_the_build_is_named_in_its_log_and_on_the_page(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    on_agent(site.server_id, "0.19.0").await?;
    let long = format!("VITE_{}", "L".repeat(100));
    let environment = format!(
        "{}\nVITE_ENDLESS=\"${{A5}}\"\nVITE_AFTER=\"${{VITE_ENDLESS}}!\"\nVITE_MIDDLE=\"${{A1}}${{A0}}\"\n\
         {long}=1\nVITE_OK=1\nVITE_PRIVATE_TOKEN=hush",
        grows()
    );
    let config = ["VITE_ENDLESS", "VITE_AFTER", "VITE_MIDDLE", "VITE_OK", long.as_str()];
    update!(site {
        environment: environment,
        environment_config_keys: config.map(str::to_owned).to_vec(),
    })
    .await?;
    has_a_frontend(&mut site, true).await?;
    let (hub, http) = github(&app);
    let remote = FakeRemote::new();
    takes(&remote.runner, []);
    let build = queued(&site, FIRST).await?;
    code(&http);
    holds(&http, &["package.json"], Some(REACT), None);
    server_builds::advance(&remote, &hub, build.id).await?;
    let (request, text) = sent(&remote);
    let given: Vec<_> = frontend(&request).values.keys().map(String::as_str).collect();
    assert_eq!(given, ["VITE_MIDDLE", "VITE_OK"]);
    // 12,000 letters are fine: the build takes 32 KB.
    assert_eq!(frontend(&request).values["VITE_MIDDLE"].len(), 12_000);
    assert!(!text.contains("${"), "{text}");

    let steps = deploy_of(&build)
        .await?
        .steps()
        .filter(DeploymentStep::key.eq("build_frontend"));
    let log = steps.first_or_fail().await?.output;
    for name in ["VITE_ENDLESS", "VITE_AFTER", "VITE_PRIVATE_TOKEN", long.as_str()] {
        assert!(log.contains(name), "{name}: {log}");
    }
    assert!(!log.contains("hush") && !log.contains("VITE_OK"), "{log}");

    // The page says the same for each key, and nothing for the ones in the build.
    let told = page(&app, &user, &site).await["env_left_out"].clone();
    assert_eq!(
        told,
        json!({
            "VITE_ENDLESS": "size", "VITE_AFTER": "size", "VITE_PRIVATE_TOKEN": "secret", long.as_str(): "name",
        })
    );
    // Without a build of its own, nobody here knows it.
    has_a_frontend(&mut site, false).await?;
    assert_eq!(page(&app, &user, &site).await["env_left_out"], json!({}));
    Ok(())
}

/// The text stays the same, and still the next build has another JavaScript.
#[laravel::test]
async fn a_value_with_another_type_waits_for_the_next_build(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    for (made_here, waits) in [(true, json!(["VITE_APP_NAME"])), (false, json!([]))] {
        let mut site = shop(&team).await?;
        update!(site {
            environment: "VITE_APP_NAME=Shop\nVITE_SAME=1\nOTHER=1\n",
            environment_config_keys: vec!["VITE_SAME".to_owned()],
        })
        .await?;
        has_a_frontend(&mut site, made_here).await?;
        built(&site, made_here).await?;
        for (key, value) in [("VITE_APP_NAME", "Shop"), ("VITE_SAME", "1"), ("OTHER", "1")] {
            app.post(format!("/sites/{}/environment", site.public_id))
                .signed_in_as(&user)
                .json(json!({ "key": key, "value": value, "type": "config" }))
                .await
                .assert_redirect();
        }
        let site = Site::find_or_fail(site.id).await?;
        assert!(site.environment_config_keys.contains(&"VITE_APP_NAME".to_owned()));
        assert_eq!(waiting(&app, &user, &site).await, waits, "{made_here}");
        // Nobody wrote another value, so the deploy does not list one.
        let entries = AuditLog::query().filter(AuditLog::target.eq(site.domain.as_str()));
        for meta in entries.pluck(AuditLog::meta).await?.into_iter().flatten() {
            assert_eq!(meta["kinds"], json!({}), "{meta}");
        }
    }
    Ok(())
}

/// The page has it with the type from before: the live JavaScript has the value still.
#[laravel::test]
async fn a_value_that_became_secret_was_public_in_the_live_build(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    for made_here in [true, false] {
        let mut site = shop(&team).await?;
        update!(site {
            environment: "VITE_NAME=Shop\nVITE_LABEL=\"${VITE_NAME}\"\nVITE_CODE=1\nVITE_HIDDEN=1\n",
            environment_config_keys: ["VITE_NAME", "VITE_LABEL", "VITE_CODE"].map(str::to_owned).to_vec(),
        })
        .await?;
        has_a_frontend(&mut site, made_here).await?;
        built(&site, made_here).await?;
        let save = async |key: &str, value: &str, kind: &str| {
            app.post(format!("/sites/{}/environment", site.public_id))
                .signed_in_as(&user)
                .json(json!({ "key": key, "value": value, "type": kind }))
                .await
                .assert_redirect();
            let site = Site::find_or_fail(site.id).await.unwrap();
            page(&app, &user, &site).await["env_next_build"].clone()
        };
        let name = json!({ "key": "VITE_NAME", "type": "config" });
        // An empty one keeps the value. The label has the same text in the next build.
        assert_eq!(save("VITE_NAME", "", "secret").await, json!([name]), "{made_here}");
        // With another value at the same time.
        let code = json!({ "key": "VITE_CODE", "type": "config" });
        assert_eq!(save("VITE_CODE", "2", "secret").await, json!([code, name]));
        // This one was never in a build of the server.
        let hidden = json!({ "key": "VITE_HIDDEN", "type": "secret" });
        assert_eq!(save("VITE_HIDDEN", "2", "secret").await, json!([code, hidden, name]));
        // And back, as it is in the live build.
        assert_eq!(save("VITE_NAME", "Shop", "config").await, json!([code, hidden]));
    }
    Ok(())
}
