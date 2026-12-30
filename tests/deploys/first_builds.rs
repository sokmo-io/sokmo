use std::sync::Arc;

use app::models::{BuildsOn, PHP_PROGRAM, Release, Runtime, SetupStatus, Site, TeamRole, User};
use app::services::github::GitHub;
use laravel::model::update;
use laravel::testing::prelude::*;
use sokmo_github::FakeHttpClient;

use crate::support;

const SHA: &str = "4c1f9aa4c1f9aa4c1f9aa4c1f9aa4c1f9aa4c1f9";
const OTHER: &str = "9e107d9d372bb6826bd81d3542a419d6e107d9d3";
const PHP_FILE: &str = include_str!("../../ops/github-actions/deploy-php.yml");
const FILES: &str = r#"[{"type":"file","name":"sokmo.yml"}]"#;
const NEWEST: &str = "/actions/workflows/sokmo.yml/runs?branch=main&per_page=20";

/// A site that has no build yet, and its team's repository on GitHub.
async fn new_site(app: &Application, role: TeamRole) -> laravel::Result<(User, Site, Arc<FakeHttpClient>)> {
    let (user, team) = support::member(role).await?;
    support::github_app(&team).await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    update!(site {
        repository: "acme/shop",
        branch: "main",
        runtime: Runtime::Php,
        php_version: "8.4",
        binary_name: PHP_PROGRAM
    })
    .await?;
    Ok((user, site, github(app)))
}

fn github(app: &Application) -> Arc<FakeHttpClient> {
    let http = Arc::new(FakeHttpClient::new());
    support::github_branch(&http, "main", SHA);
    app.swap(GitHub::fake(http.clone()));
    http
}

fn url(site: &Site) -> String {
    format!("/sites/{}/first-build", site.public_id)
}

fn a_run(status: &str, conclusion: Option<&str>, head_repository: u64) -> serde_json::Value {
    let run = support::workflow_run_json(702, SHA, "main", "push", "success", head_repository);
    let mut run: serde_json::Value = serde_json::from_str(&run).unwrap();
    run["status"] = json!(status);
    run["conclusion"] = json!(conclusion);
    run
}

fn runs(status: &str, conclusion: Option<&str>, head_repository: u64) -> String {
    let run = a_run(status, conclusion, head_repository);
    json!({ "total_count": 1, "workflow_runs": [run] }).to_string()
}

fn artifacts(kept: bool) -> String {
    if kept {
        return support::artifacts_json(SHA);
    }
    json!({ "total_count": 0, "artifacts": [] }).to_string()
}

#[laravel::test]
async fn a_repository_without_the_file_gets_the_one_to_add(app: Application) -> laravel::Result<()> {
    let (user, site, http) = new_site(&app, TeamRole::Deployer).await?;
    http.always("/contents/.github/workflows?ref=main", 404, "")
        .always("/contents?ref=main", 200, r#"[{"type":"file","name":"composer.json"}]"#)
        .always(
            "/contents/composer.json?ref=main",
            200,
            r#"{"require":{"laravel/framework":"^13.0"}}"#,
        );
    let answer = app.get(url(&site)).acting_as(&user).await;
    answer
        .assert_ok()
        .assert_json_path("state", "no_file")
        .assert_json_path("branch", "main");
    let file = answer.json()["build_file"].as_str().unwrap_or_default().to_owned();
    assert!(file.contains("branches: ['main']") && file.contains("8.4"), "{file}");
    // Another branch can have it: only the one that the site deploys counts.
    let asked = http.requests();
    let folder = "/repos/acme/shop/contents/.github/workflows?ref=main";
    assert!(asked[1].url.ends_with(folder), "{}", asked[1].url);
    assert_eq!(asked.len(), 4);

    // GitHub does not say what the app is, so a file for it would be a guess.
    for part in ["/contents?ref=main", "/contents/composer.json?ref=main"] {
        http.always(part, 503, "{}");
        app.get(url(&site)).acting_as(&user).await.assert_status(502);
        http.always(part, 200, r#"[{"type":"file","name":"composer.json"}]"#);
    }
    Ok(())
}

/// The name of our file belongs to a workflow without our upload, so GitHub would refuse a new file.
#[laravel::test]
async fn a_file_with_the_name_that_builds_nothing_is_to_be_edited(app: Application) -> laravel::Result<()> {
    let (user, site, http) = new_site(&app, TeamRole::Deployer).await?;
    http.always("/contents/.github/workflows?ref=main", 200, FILES)
        .always(
            "/contents/.github/workflows/sokmo.yml?ref=main",
            200,
            "on: push\njobs: {}\n",
        )
        .always("/contents?ref=main", 200, r#"[{"type":"file","name":"composer.json"}]"#)
        .always(
            "/contents/composer.json?ref=main",
            200,
            r#"{"require":{"laravel/framework":"^13.0"}}"#,
        );
    let answer = app.get(url(&site)).acting_as(&user).await;
    answer
        .assert_ok()
        .assert_json_path("state", "other_file")
        .assert_json_path("file", "sokmo.yml");
    assert!(
        answer.json()["build_file"]
            .as_str()
            .unwrap()
            .contains("branches: ['main']")
    );
    Ok(())
}

/// Another repository can have the old name.
#[laravel::test]
async fn the_step_follows_the_repository_and_not_its_name(app: Application) -> laravel::Result<()> {
    let (user, mut site, http) = new_site(&app, TeamRole::Deployer).await?;
    update!(site { repository_id: 41u64 }).await?;
    let sees = |id: u64, name: &str| {
        let token = json!({
            "token": "ghs_test", "expires_at": "2026-12-19T12:00:00Z",
            "repositories": [{ "id": id, "name": "store", "full_name": name }],
        });
        http.always("/access_tokens", 201, token.to_string());
    };
    let none = json!({ "total_count": 0, "workflow_runs": [] }).to_string();
    http.always(NEWEST, 200, none)
        .always("/contents/.github/workflows?ref=main", 200, FILES)
        .always("/contents/.github/workflows/sokmo.yml?ref=main", 200, PHP_FILE);
    sees(41, "acme/store");
    app.get(url(&site))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json_path("repository", "acme/store");
    let asked = http.requests();
    let of_repository: Vec<_> = asked.iter().filter(|one| one.url.contains("/repos/")).collect();
    assert_eq!(of_repository.len(), 3);
    assert!(of_repository.iter().all(|one| one.url.contains("/repos/acme/store/")));

    // The app may read only the other one.
    http.always(
        "/access_tokens",
        422,
        r#"{"message":"There is at least one repository that does not exist"}"#,
    );
    app.get(url(&site)).acting_as(&user).await.assert_status(409);
    Ok(())
}

#[laravel::test]
async fn the_newest_run_says_how_the_first_build_goes(app: Application) -> laravel::Result<()> {
    let (user, site, _) = new_site(&app, TeamRole::Deployer).await?;
    let none = json!({ "total_count": 0, "workflow_runs": [] }).to_string();
    let elsewhere = PHP_FILE.replace("branches: [main]", "branches: [production]");
    assert_ne!(elsewhere, PHP_FILE);
    for (file, status, answer, state) in [
        (PHP_FILE, 200, none.clone(), "no_run"),
        // Actions does not know the workflow yet.
        (PHP_FILE, 404, String::new(), "no_run"),
        (elsewhere.as_str(), 200, none, "other_branch"),
        (PHP_FILE, 200, runs("queued", None, 4242), "running"),
        (PHP_FILE, 200, runs("in_progress", None, 4242), "running"),
        (PHP_FILE, 200, runs("completed", Some("failure"), 4242), "failed"),
        (
            PHP_FILE,
            200,
            runs("completed", Some("startup_failure"), 4242),
            "failed",
        ),
        (PHP_FILE, 200, runs("completed", Some("cancelled"), 4242), "stopped"),
        (PHP_FILE, 200, runs("completed", Some("success"), 4242), "built"),
        (PHP_FILE, 200, runs("completed", Some("success"), 4242), "empty"),
        // A push does not start it any more, whatever its last run did.
        (
            elsewhere.as_str(),
            200,
            runs("completed", Some("failure"), 4242),
            "other_branch",
        ),
        (elsewhere.as_str(), 200, runs("in_progress", None, 4242), "running"),
        // The run of a fork is no build of this site.
        (PHP_FILE, 200, runs("completed", Some("failure"), 9), "no_run"),
    ] {
        let http = github(&app);
        http.always(
            "/actions/runs/702",
            200,
            a_run("completed", Some("success"), 4242).to_string(),
        )
        .always(NEWEST, status, answer)
        .always("/contents/.github/workflows?ref=main", 200, FILES)
        .always("/contents/.github/workflows/sokmo.yml?ref=main", 200, file)
        .always("/actions/runs/702/artifacts", 200, artifacts(state == "built"));
        let found = app.get(url(&site)).acting_as(&user).await;
        found
            .assert_ok()
            .assert_json_path("state", state)
            .assert_json_path("file", "sokmo.yml")
            .assert_json_path("build_file", serde_json::Value::Null);
        let run = found.json()["run"].as_str().map(str::to_owned);
        let has_run = !matches!(state, "no_run" | "other_branch");
        assert_eq!(
            run,
            has_run.then(|| "https://github.com/acme/app/actions/runs/702".to_owned())
        );
        // One token, the folder, the file and the runs. Then the artifact, the run again and the branch.
        let more = match state {
            "built" => 3,
            "empty" => 1,
            _ => 0,
        };
        assert_eq!(http.requests().len(), 4 + more, "{state}");
    }
    Ok(())
}

/// "Done" is only what Deploy now takes.
#[laravel::test]
async fn a_build_counts_when_its_commit_and_its_attempt_still_do(app: Application) -> laravel::Result<()> {
    let (user, mut site, http) = new_site(&app, TeamRole::Deployer).await?;
    update!(site {
        setup_status: SetupStatus::Ok
    })
    .await?;
    http.always(NEWEST, 200, runs("completed", Some("success"), 4242))
        .always("/contents/.github/workflows?ref=main", 200, FILES)
        .always("/contents/.github/workflows/sokmo.yml?ref=main", 200, PHP_FILE);
    let run = |attempt: u64, status: &str, conclusion: Option<&str>| {
        let mut run = a_run(status, conclusion, 4242);
        run["run_attempt"] = json!(attempt);
        support::github_runs(&http, &[run.clone()], &[(702, 9001, "2026-12-19T12:00:00Z".into())]);
        // The list is from before the new attempt.
        let list = runs("completed", Some("success"), 4242);
        http.always("&event=push&status=success&", 200, list);
    };
    let both = async || {
        let step = app.get(url(&site)).acting_as(&user).await;
        step.assert_ok();
        let plan = app
            .get(format!("/sites/{}/deploy", site.public_id))
            .acting_as(&user)
            .await
            .json();
        (step.json(), plan["sha"] == SHA)
    };
    run(1, "completed", Some("success"));
    let (step, offered) = both().await;
    assert_eq!((step["state"].as_str(), offered), (Some("built"), true));

    // Somebody started it again after GitHub listed it. It has uploaded already, and can still fail.
    run(2, "in_progress", None);
    let (step, offered) = both().await;
    assert_eq!((step["state"].as_str(), offered), (Some("running"), false));

    // A forced push took the commit away.
    run(1, "completed", Some("success"));
    support::github_branch(&http, "main", OTHER);
    http.always("/compare/", 200, r#"{"status":"diverged"}"#);
    let (step, offered) = both().await;
    assert_eq!((step["state"].as_str(), offered), (Some("gone"), false));
    assert!(
        step["run"].is_null(),
        "to start it again would build the old commit: {step}"
    );

    // The same for a build that Sokmo knows. Its run is another one.
    let release = Release::factory().recycle(&site).create().await?;
    assert_ne!(release.sha, OTHER);
    let (step, _) = both().await;
    assert_eq!(step["state"], "gone");
    support::github_branch(&http, "main", &release.sha);
    let asked = http.requests().len();
    app.get(url(&site))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json_path("state", "built");
    assert_eq!(http.requests().len() - asked, 2, "a token and the branch");
    Ok(())
}

/// Twenty newer runs of other workflows stand before the build.
#[laravel::test]
async fn deploy_now_finds_the_build_that_the_step_calls_done(app: Application) -> laravel::Result<()> {
    let (user, mut site, http) = new_site(&app, TeamRole::Deployer).await?;
    update!(site {
        setup_status: SetupStatus::Ok
    })
    .await?;
    let run = |id: u64| {
        let run = support::workflow_run_json(id, SHA, "main", "push", "success", 4242);
        let mut run: serde_json::Value = serde_json::from_str(&run).unwrap();
        run["updated_at"] = json!(format!("2026-12-19T12:00:{:02}Z", id - 700));
        run
    };
    let all: Vec<_> = (702..=722).rev().map(run).collect();
    support::github_runs(&http, &all, &[(702, 9001, "2026-12-19T12:00:00Z".into())]);
    http.always(NEWEST, 200, runs("completed", Some("success"), 4242))
        .always("/contents/.github/workflows?ref=main", 200, FILES)
        .always("/contents/.github/workflows/sokmo.yml?ref=main", 200, PHP_FILE);
    app.get(url(&site))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json_path("state", "built");
    let deploy = format!("/sites/{}/deploy", site.public_id);
    let plan = app.get(&deploy).acting_as(&user).await.json();
    assert_eq!((&plan["sha"], &plan["artifact_id"]), (&json!(SHA), &json!(9001)));

    // Nothing stands behind the last run: no further question.
    support::github_runs(&http, &all[..3], &[]);
    let asked = http.requests().len();
    let plan = app.get(&deploy).acting_as(&user).await.json();
    assert_eq!((&plan["no_build"], &plan["can_manage"]), (&json!(true), &json!(false)));
    let new = &http.requests()[asked..];
    assert!(!new.iter().any(|one| one.url.contains("/contents/")));
    Ok(())
}

#[laravel::test]
async fn the_first_deploy_preview_names_the_saved_page(app: Application) -> laravel::Result<()> {
    let (user, mut site, _http) = new_site(&app, TeamRole::Deployer).await?;
    let release = Release::factory().for_(Release::site, &site).create().await?;
    let preview = format!("/sites/{}/deploy?release_id={}", site.public_id, release.id);
    for path in ["/", "/ready", "/up"] {
        update!(site {
            setup_status: SetupStatus::Ok,
            health_path: path
        })
        .await?;
        app.get(&preview)
            .acting_as(&user)
            .await
            .assert_ok()
            .assert_json_path("health_path", path);
    }
    Ok(())
}

#[laravel::test]
async fn a_site_built_on_its_server_asks_nothing(app: Application) -> laravel::Result<()> {
    let (user, mut site, http) = new_site(&app, TeamRole::Deployer).await?;
    update!(site {
        builds_on: BuildsOn::Server
    })
    .await?;
    let answer = app.get(url(&site)).acting_as(&user).await;
    answer.assert_ok();
    assert!(answer.json().is_null());
    assert!(http.requests().is_empty());

    let (other, _) = support::member(TeamRole::Deployer).await?;
    app.get(url(&site)).acting_as(&other).await.assert_not_found();
    Ok(())
}

#[laravel::test]
async fn a_silent_github_is_an_error_and_not_a_missing_file(app: Application) -> laravel::Result<()> {
    let (user, site, http) = new_site(&app, TeamRole::Deployer).await?;
    http.always("/contents/.github/workflows?ref=main", 503, "{}");
    app.get(url(&site)).acting_as(&user).await.assert_status(502);

    let http = github(&app);
    http.always(NEWEST, 503, "{}")
        .always("/contents/.github/workflows?ref=main", 200, FILES)
        .always("/contents/.github/workflows/sokmo.yml?ref=main", 200, PHP_FILE);
    app.get(url(&site)).acting_as(&user).await.assert_status(502);
    Ok(())
}
