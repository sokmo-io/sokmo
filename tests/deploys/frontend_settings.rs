//! What a person and an agent can choose for the frontend of a site, and who may.

use app::models::{AccessToken, AuditLog, BuildCommands, BuildsOn, Site, TeamRole, TokenScope};
use laravel::model::update;
use laravel::queue;
use laravel::testing::prelude::*;
use serde_json::Value;

use crate::build_settings::{call, save, someone};
use crate::frontend_builds::{REACT, holds};
use crate::server_builds::{github, on_agent, props, shop, team};

const TOKEN: &str = r#"{"token":"ghs_test","expires_at":"2026-12-25T12:00:00Z"}"#;

#[laravel::test]
async fn the_page_asks_github_once_and_shows_where_each_value_comes_from(app: Application) -> laravel::Result<()> {
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    on_agent(site.server_id, "0.19.0").await?;
    let url = format!("/sites/{}/build", site.public_id);
    let (_, http) = github(&app);
    http.respond(500, "");
    // GitHub does not answer: nobody knows, and the page is there all the same.
    assert_eq!(
        props(&app, &user, &url).await["build"]["frontend"],
        json!({ "state": "unread" })
    );
    let asked = http.requests().len();
    assert_eq!(props(&app, &user, &url).await["build"]["frontend"]["state"], "unread");
    assert_eq!(http.requests().len(), asked, "it asks at most once a minute");

    let other = shop(&team).await?;
    on_agent(other.server_id, "0.19.0").await?;
    let url = format!("/sites/{}/build", other.public_id);
    http.respond(201, TOKEN);
    holds(&http, &["package.json", "yarn.lock"], Some(REACT), Some("24"));
    let page = props(&app, &user, &url).await["build"].clone();
    let frontend = &page["frontend"];
    assert_eq!(
        (&frontend["state"], &frontend["library"]),
        (&json!("found"), &json!("react"))
    );
    assert_eq!(frontend["node"]["automatic"], "24");
    assert_eq!(frontend["node"]["asked"], json!({ "text": "24", "file": ".nvmrc" }));
    let lines = frontend["node"]["lines"].as_array().unwrap();
    let versions: Vec<_> = lines.iter().map(|line| line["version"].as_str().unwrap()).collect();
    assert_eq!(versions, ["26", "24", "22"]);
    assert_eq!(
        frontend["manager"],
        json!({ "choice": null, "automatic": "yarn", "file": "yarn.lock" })
    );
    assert_eq!(frontend["managers"].as_array().unwrap().len(), 4);
    assert_eq!(page["memory"]["suggested_mib"], 1024);
    // From now on the site knows it.
    let asked = http.requests().len();
    props(&app, &user, &url).await;
    assert_eq!(http.requests().len(), asked);
    Ok(())
}

async fn with_npm(app: &Application, team: &app::models::Team) -> laravel::Result<Site> {
    let mut site = shop(team).await?;
    on_agent(site.server_id, "0.19.0").await?;
    let found = json!({
        "builds": true, "library": "vue", "node": null, "locks": ["package-lock.json"],
        "manager": { "name": "npm", "version": null, "file": "package-lock.json" },
    });
    update!(site {
        frontend_found: Some(laravel::db::Json(serde_json::from_value(found)?))
    })
    .await?;
    // Nothing here needs GitHub.
    github(app);
    Ok(site)
}

#[laravel::test]
async fn each_choice_is_saved_and_goes_back(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = with_npm(&app, &team).await?;
    let choice = async || -> laravel::Result<_> {
        let site = Site::find_or_fail(site.id).await?;
        Ok(site.build_commands.as_ref().map(|own| own.frontend.clone()))
    };
    save(
        &app,
        &user,
        &site,
        json!({
            "node": "24", "package_manager": "pnpm", "frontend_install": "KEY=hush-1 pnpm install\r\n",
            "frontend_build": "pnpm run build",
        }),
    )
    .await
    .assert_redirect();
    let own = choice().await?.unwrap();
    assert_eq!(own.node.as_deref(), Some("24"));
    assert_eq!(own.manager.unwrap().name(), "pnpm");
    assert_eq!(own.install.as_deref(), Some("KEY=hush-1 pnpm install"));
    // The command that Sokmo fills in is no own one.
    assert_eq!(own.build, None);
    let told = AuditLog::query()
        .filter(AuditLog::action.eq("site.build"))
        .first_or_fail()
        .await?;
    let told = serde_json::to_string(&told.meta)?;
    assert!(told.contains("the Node.js version") && !told.contains("hush"), "{told}");

    // A field that is not there stays, and a null follows the code again.
    save(&app, &user, &site, json!({ "node": null }))
        .await
        .assert_redirect();
    let own = choice().await?.unwrap();
    assert!(own.node.is_none() && own.manager.is_some() && own.install.is_some());
    let all = json!({ "package_manager": null, "frontend_install": "npm ci" });
    save(&app, &user, &site, all).await.assert_redirect();
    assert_eq!(choice().await?, None);

    for (field, wrong) in [
        ("node", json!("18")),
        ("node", json!("24.1.0")),
        ("node", json!("$(id)")),
        ("package_manager", json!("curl")),
        ("package_manager", json!("npm; id")),
        ("frontend_install", json!("x".repeat(5000))),
        ("frontend_build", json!("a\u{0}b")),
    ] {
        let refused = save(&app, &user, &site, json!({ field: wrong })).await;
        assert!(refused.json()["errors"][field][0].is_string(), "{field} {wrong}");
        assert_eq!(choice().await?, None);
    }
    Ok(())
}

#[laravel::test]
async fn a_viewer_sees_the_versions_and_changes_nothing(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = with_npm(&app, &team).await?;
    let own = json!({ "node": "22", "frontend_install": "TOKEN=hush-3 npm ci" });
    save(&app, &user, &site, own).await.assert_redirect();
    let url = format!("/sites/{}/build", site.public_id);
    for role in [TeamRole::Viewer, TeamRole::Deployer] {
        let member = someone(&team, role).await?;
        let page = props(&app, &member, &url).await;
        let frontend = &page["build"]["frontend"];
        assert_eq!(frontend["node"]["choice"], "22");
        assert_eq!(frontend["install"], json!({ "value": null, "custom": true }));
        assert!(!page.to_string().contains("hush-3"));
        save(&app, &member, &site, json!({ "node": "24" }))
            .await
            .assert_forbidden();
    }
    let saved = Site::find_or_fail(site.id).await?;
    let own = saved.build_commands.as_ref().unwrap();
    assert_eq!(own.frontend.node.as_deref(), Some("22"));
    let page = props(&app, &user, &url).await;
    assert_eq!(page["build"]["frontend"]["install"]["value"], "TOKEN=hush-3 npm ci");
    Ok(())
}

#[laravel::test]
async fn an_agent_reads_and_chooses_the_versions_but_no_command(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = with_npm(&app, &team).await?;
    save(
        &app,
        &user,
        &site,
        json!({ "frontend_build": "TOKEN=hush-4 npm run build" }),
    )
    .await
    .assert_redirect();
    let token =
        async |scope| -> laravel::Result<String> { Ok(AccessToken::issue(&user, "agent", scope).await?.plain_text) };
    let (admin, reader) = (token(TokenScope::Admin).await?, token(TokenScope::Read).await?);
    let set = async |token: &str, more: Value| {
        let mut wish = json!({ "site_id": site.id });
        wish.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        call(&app, token, "set_build", wish).await
    };

    let read = call(&app, &reader, "get_build", json!({ "site_id": site.id })).await;
    let build = &read["structuredContent"];
    assert_eq!(
        build["frontend"],
        json!({
            "node_version": "26", "node_chosen": false, "package_manager": "npm", "package_manager_chosen": false,
            "has_lock_file": true,
        })
    );
    assert_eq!(build["own_commands"], json!(["frontend_build"]));
    assert!(!read.to_string().contains("hush-4"));

    let told = set(&admin, json!({ "node_version": "24", "package_manager": "bun" })).await;
    let frontend = &told["structuredContent"]["frontend"];
    assert_eq!(
        (&frontend["node_version"], &frontend["node_chosen"]),
        (&json!("24"), &json!(true))
    );
    assert_eq!(frontend["package_manager"], "bun");
    assert_eq!(frontend["has_lock_file"], false);
    // The rest stays.
    let told = set(&admin, json!({ "memory_mib": 900 })).await;
    assert_eq!(told["structuredContent"]["frontend"]["node_version"], "24");
    let told = set(
        &admin,
        json!({ "node_version": "automatic", "package_manager": "automatic" }),
    )
    .await;
    assert_eq!(told["structuredContent"]["frontend"]["node_chosen"], false, "{told}");

    let saved = async || -> laravel::Result<_> {
        let site = Site::find_or_fail(site.id).await?;
        Ok(site.build_commands.as_ref().unwrap().frontend.clone())
    };
    let before = saved().await?;
    for (token, wish) in [
        (&reader, json!({ "node_version": "24" })),
        (&admin, json!({ "node_version": "17" })),
        (&admin, json!({ "package_manager": "curl" })),
        (&admin, json!({ "frontend_build": "id" })),
    ] {
        let told = set(token, wish.clone()).await;
        assert!(told["structuredContent"].is_null(), "{wish}: {told}");
        assert_eq!(saved().await?, before, "{wish}");
    }
    Ok(())
}

/// The code of another branch can say something else.
#[laravel::test]
async fn another_branch_is_read_again(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = with_npm(&app, &team).await?;
    update!(site {
        builds_on: BuildsOn::Github
    })
    .await?;
    let (_, http) = github(&app);
    http.always("/access_tokens", 201, TOKEN);
    let branch = json!({ "name": "next", "commit": { "sha": "a", "commit": { "message": "x" } } });
    http.always("/branches/next", 200, branch.to_string());
    app.put(format!("/sites/{}/branch", site.public_id))
        .acting_as(&user)
        .json(json!({ "branch": "next" }))
        .await
        .assert_redirect();
    let moved = Site::find_or_fail(site.id).await?;
    assert_eq!(moved.branch, "next");
    assert!(moved.frontend_found.is_none());
    Ok(())
}

/// Sokmo's own command can become the one that somebody wrote, once the code has a lock file.
#[laravel::test]
async fn a_command_that_was_not_sent_stays(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = with_npm(&app, &team).await?;
    let own = json!({ "install": "npm ci", "build": "npm run build" });
    update!(site {
        build_commands: Some(BuildCommands {
            frontend: serde_json::from_value(own)?,
            ..BuildCommands::default()
        })
    })
    .await?;
    let saved = async || -> laravel::Result<_> {
        let site = Site::find_or_fail(site.id).await?;
        let own = site.build_commands.as_ref().map(|own| own.frontend.clone());
        Ok(own.map(|own| (own.install, own.build)))
    };
    let both = Some((Some("npm ci".to_owned()), Some("npm run build".to_owned())));
    for other in [json!({ "memory_mib": 900 }), json!({ "node": "24" })] {
        save(&app, &user, &site, other).await.assert_redirect();
        assert_eq!(saved().await?, both);
    }
    // The one that is sent follows the code from now on, and the other one still stays.
    let sent = json!({ "frontend_install": "npm ci" });
    save(&app, &user, &site, sent).await.assert_redirect();
    assert_eq!(saved().await?, Some((None, Some("npm run build".to_owned()))));
    Ok(())
}
