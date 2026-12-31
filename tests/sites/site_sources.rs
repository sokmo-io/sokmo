use crate::support;

use app::models::{Membership, PHP_PROGRAM, Runtime, Server, Site, TeamRole};
use app::services::{dns::Resolver, github::GitHub};
use laravel::model::{joined, update};
use laravel::testing::prelude::*;
use sokmo_github::FakeHttpClient;
use std::{net::IpAddr, sync::Arc};

const TOKEN: &str = r#"{"token":"ghs_test","expires_at":"2026-12-19T12:00:00Z"}"#;
const REPOS: &str = "/sites/create/repositories";
const BRANCHES: &str = "/sites/create/branches?repository=acme%2Fshop";

fn repo(name: &str) -> serde_json::Value {
    json!({"full_name":name,"private":true,"default_branch":"trunk","pushed_at":"2026-12-19T00:00:00Z","owner":{"type":"Organization"}})
}

#[laravel::test]
async fn github_discovery_is_manager_only_and_requires_the_current_teams_installation(
    app: Application,
) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let (other, team) = support::owner().await?;
    support::github_app(&team).await?;
    let (viewer, _) = support::member(TeamRole::Viewer).await?;
    let http = Arc::new(FakeHttpClient::new());
    app.swap(GitHub::fake(http.clone()));
    for url in [
        REPOS,
        BRANCHES,
        "/sites/create/source?repository=acme%2Fshop&branch=trunk",
    ] {
        app.get(url)
            .header("accept", "application/json")
            .await
            .assert_status(401);
        app.get(url).acting_as(&viewer).await.assert_forbidden();
        app.get(url).acting_as(&user).await.assert_status(409);
    }
    assert!(http.requests().is_empty());
    http.respond(201, TOKEN).respond(
        200,
        json!({"total_count":1,"repositories":[repo("other/shop")]}).to_string(),
    );
    app.get(BRANCHES).acting_as(&other).await.assert_not_found();
    assert_eq!(http.requests().len(), 2);
    app.get("/sites/create")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("github_connected", false);
    app.get("/sites/create")
        .acting_as(&other)
        .await
        .assert_inertia()
        .equals("github_connected", true);
    Ok(())
}

#[laravel::test]
async fn repository_and_branch_pages_are_scoped_cached_and_refreshable(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let http = Arc::new(FakeHttpClient::new());
    app.swap(GitHub::fake(http.clone()));
    http.respond(201, TOKEN)
        .respond(
            200,
            json!({"total_count":2,"repositories":[repo("acme/blog")]}).to_string(),
        )
        .respond(
            200,
            json!({"total_count":2,"repositories":[repo("acme/shop")]}).to_string(),
        );
    app.get(REPOS)
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json_count_at("repositories", 2)
        .assert_json_path(
            "settings_url",
            "https://github.com/organizations/acme/settings/installations/77",
        );
    app.get(format!("{REPOS}?search=SHOP"))
        .acting_as(&user)
        .await
        .assert_json_count_at("repositories", 1)
        .assert_json_path("repositories.0.default_branch", "trunk");
    assert_eq!(http.requests().len(), 3);
    assert!(http.requests()[0].url.ends_with("/app/installations/77/access_tokens"));
    assert!(
        http.requests()[2]
            .url
            .ends_with("/installation/repositories?per_page=100&page=2")
    );
    let branches: Vec<_> = (0..100).map(|n| json!({"name":format!("feature/{n}")})).collect();
    http.respond(201, TOKEN)
        .respond(200, json!(branches).to_string())
        .respond(200, r#"[{"name":"trunk"}]"#);
    app.get(BRANCHES)
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json_count_at("branches", 101)
        .assert_json_path("branches.100", "trunk");
    assert!(
        http.requests()[5]
            .url
            .ends_with("/repos/acme/shop/branches?per_page=100&page=2")
    );

    http.respond(201, TOKEN)
        .respond(200, r#"[{"type":"file","name":"Cargo.toml","size":60}]"#)
        .respond(200, "[package]\nname='shop'\n[[bin]]\nname='release'")
        .respond(200, r#"[{"type":"file","name":"build.yml"}]"#)
        .respond(200, include_str!("../../ops/github-actions/deploy-rust.yml"));
    let source = app
        .get("/sites/create/source?repository=acme%2Fshop&branch=feature%2Fone")
        .acting_as(&user)
        .await;
    source
        .assert_ok()
        .assert_json(json!({"runtime":"rust","binary":"release","workflow":true,"build_files":[]}));
    assert!(
        http.requests()[10]
            .url
            .ends_with("/contents/.github/workflows/build.yml?ref=feature%2Fone")
    );
    http.respond(201, TOKEN)
        .respond(200, r#"{"total_count":0,"repositories":[]}"#)
        .respond(
            200,
            json!({
                "id":77,"account":{"login":"acme","id":3,"type":"Organization"},
                "repository_selection":"selected","app_id":4242
            })
            .to_string(),
        );
    app.get(format!("{REPOS}?refresh=true"))
        .acting_as(&user)
        .await
        .assert_json_count_at("repositories", 0)
        .assert_json_path(
            "settings_url",
            "https://github.com/organizations/acme/settings/installations/77",
        );
    app.get(BRANCHES).acting_as(&user).await.assert_not_found();
    Ok(())
}

const SOURCE: &str = "/sites/create/source?repository=acme%2Fshop&branch=trunk";

#[laravel::test]
async fn a_repository_says_what_the_app_is(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let http = Arc::new(FakeHttpClient::new());
    app.swap(GitHub::fake(http.clone()));
    let composer = r#"{"require":{"php":"^8.3 <8.5","laravel/framework":"^13.0","livewire/livewire":"^4.0"}}"#;
    http.respond(201, TOKEN)
        .respond(
            200,
            json!({"total_count":1,"repositories":[repo("acme/shop")]}).to_string(),
        )
        .respond(201, TOKEN)
        .respond(
            200,
            json!([
                {"type":"file","name":"composer.json","size":90},
                {"type":"file","name":"composer.lock","size":9_000_000},
                {"type":"file","name":".env","size":90},
                {"type":"symlink","name":"go.mod","size":9},
                {"type":"dir","name":"vendor","size":0},
            ])
            .to_string(),
        )
        .respond(200, composer)
        .respond(404, "");
    app.get(SOURCE).acting_as(&user).await.assert_ok().assert_json(json!({
        "runtime": "php",
        "binary": null,
        "workflow": false,
        "project": {
            "kind": {"value": "laravel_php", "certainty": "found", "file": "composer.json"},
            "laravel": {"value": "^13.0", "certainty": "guessed", "file": "composer.json"},
            "frontend": {"value": {"pages": "livewire", "library": null}, "certainty": "found"},
            "php": {"suggested": "8.4", "reason": "app"},
            "unread": ["composer.lock"],
        },
    }));
    let source: serde_json::Value = {
        http.respond(201, TOKEN)
            .respond(200, names(&[("file", "composer.json")]))
            .respond(200, composer)
            .respond(404, "");
        app.get(SOURCE).acting_as(&user).await.json()
    };
    // The file to add is written for this app and this branch.
    let files = source["build_files"].as_array().cloned().unwrap_or_default();
    assert_eq!(files.len(), 1, "{source}");
    assert_eq!(files[0]["runtime"], "php");
    let text = files[0]["text"].as_str().unwrap_or_default();
    assert!(
        text.contains("branches: ['trunk']") && text.contains("8.4") && !text.contains("setup-node"),
        "{text}"
    );
    // The names at the top, the one file that matters, and the workflows.
    let asked: Vec<_> = http.requests()[3..6]
        .iter()
        .map(|request| request.url.clone())
        .collect();
    assert_eq!(asked.len(), 3);
    assert!(asked[0].ends_with("/repos/acme/shop/contents?ref=trunk"));
    assert!(asked[1].ends_with("/contents/composer.json?ref=trunk"));

    // Without an answer, the page still gets one, and a person fills in the form.
    http.respond(201, TOKEN).respond(500, "").respond(500, "");
    app.get(SOURCE)
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json_path("runtime", serde_json::Value::Null)
        .assert_json_path("project", serde_json::Value::Null)
        .assert_json_path("workflow", serde_json::Value::Null);
    Ok(())
}

/// The token and the list of repositories, which is kept for the later questions.
fn connected(http: &FakeHttpClient) {
    let catalog = json!({"total_count":1,"repositories":[repo("acme/shop")]});
    http.respond(201, TOKEN).respond(200, catalog.to_string());
}

fn names(entries: &[(&str, &str)]) -> String {
    let entries = entries
        .iter()
        .map(|(kind, name)| json!({"type":kind,"name":name,"size":90}));
    json!(entries.collect::<Vec<_>>()).to_string()
}

fn objects(objects: &[serde_json::Value]) -> String {
    let named = objects
        .iter()
        .enumerate()
        .map(|(n, object)| (format!("p{n}"), object.clone()));
    json!({"data":{"repository": named.collect::<serde_json::Map<_, _>>()}}).to_string()
}

fn file(text: &str) -> serde_json::Value {
    json!({"__typename":"Blob","text":text,"isTruncated":false})
}

/// Also what builds its frontend there, before somebody chooses the server.
#[laravel::test]
async fn a_repository_says_whether_its_server_can_build_it(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let http = Arc::new(FakeHttpClient::new());
    app.swap(GitHub::fake(http.clone()));
    connected(&http);
    let composer = r#"{"require":{"php":"^8.4","laravel/framework":"^13.0"}}"#;
    let source = async |more: &str| -> serde_json::Value {
        app.get(format!("{SOURCE}{more}")).acting_as(&user).await.json()["server_build"].clone()
    };
    http.respond(201, TOKEN)
        .respond(200, names(&[("file", "composer.json")]))
        .respond(200, composer)
        .respond(404, "");
    assert_eq!(source("").await, json!({ "possible": true, "reason": null }));

    for (package, frontend) in [
        (
            r#"{"scripts":{"build":"vite build"},"dependencies":{"react":"^19.0"},"engines":{"node":"24.x"}}"#,
            json!({ "library": "react", "node": "24", "manager": "npm" }),
        ),
        // Only for the editor: nothing has to be built.
        (r#"{"devDependencies":{"prettier":"^3.0"}}"#, serde_json::Value::Null),
    ] {
        http.respond(201, TOKEN)
            .respond(200, names(&[("file", "composer.json"), ("file", "package.json")]))
            .respond(200, composer)
            .respond(200, package)
            .respond(404, "");
        let said = source("").await;
        assert_eq!(said["possible"], true, "{package}: {said}");
        assert_eq!(said["frontend"], frontend, "{package}: {said}");
    }

    http.respond(201, TOKEN)
        .respond(200, names(&[("file", "composer.json")]))
        .respond(200, composer)
        .respond(404, "");
    let said = source("&folder=apps%2Fshop").await;
    assert!(said["reason"].as_str().unwrap_or_default().contains("top"), "{said}");

    http.respond(201, TOKEN).respond(500, "").respond(500, "");
    assert_eq!(source("").await["possible"], false);
    Ok(())
}

#[laravel::test]
async fn an_app_that_sokmo_cannot_run_is_named(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let http = Arc::new(FakeHttpClient::new());
    app.swap(GitHub::fake(http.clone()));
    connected(&http);
    for (name, text, other) in [
        ("package.json", r#"{"dependencies":{"next":"^16.0"}}"#, "nextjs"),
        ("requirements.txt", "Django==5.2", "django"),
        (
            "composer.json",
            r#"{"require":{"symfony/framework-bundle":"^8.0"}}"#,
            "symfony",
        ),
    ] {
        let before = http.requests().len();
        http.respond(201, TOKEN)
            .respond(200, names(&[("file", name)]))
            .respond(200, text)
            .respond(404, "");
        let answer = app.get(SOURCE).acting_as(&user).await;
        answer
            .assert_ok()
            .assert_json_path("runtime", serde_json::Value::Null)
            .assert_json_path("project.kind.value", serde_json::Value::Null)
            .assert_json_path("project.other", other)
            .assert_json_path("apps", json!({"list":[],"more":0,"unread":false}));
        // The first answer also needed the list of repositories.
        let asked = http.requests().len() - before;
        assert!(asked == 4 || (before == 0 && asked == 6), "{asked}");
    }
    Ok(())
}

#[laravel::test]
async fn an_app_in_a_folder_is_found_and_read(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let http = Arc::new(FakeHttpClient::new());
    app.swap(GitHub::fake(http.clone()));
    let composer = r#"{"require":{"php":"^8.4","laravel/framework":"^13.0"}}"#;
    let folder = |names: &[&str]| {
        let entries: Vec<_> = names.iter().map(|name| json!({"name":name,"type":"blob"})).collect();
        json!({"entries":entries})
    };
    let apps = json!({"__typename":"Tree","entries":[
        {"name":"shop","type":"tree","object":folder(&["artisan", "composer.json"])},
        {"name":"web","type":"tree","object":folder(&["package.json"])},
    ]});
    let top = names(&[("dir", "apps"), ("dir", ".github"), ("file", "README.md")]);
    connected(&http);
    http.respond(201, TOKEN)
        .respond(200, top.clone())
        .respond(200, objects(&[apps]))
        .respond(
            200,
            objects(&[file(composer), file(r#"{"dependencies":{"next":"^16.0"}}"#)]),
        )
        .respond(404, "");
    app.get(SOURCE).acting_as(&user).await.assert_ok().assert_json_path(
        "apps",
        json!({
            "list": [
                {"folder": "apps/shop", "kind": "laravel_php", "other": null},
                {"folder": "apps/web", "kind": null, "other": "nextjs"},
            ],
            "more": 0,
            "unread": false,
        }),
    );
    let asked = http.requests();
    assert_eq!(asked.len(), 7);
    assert!(asked[4].url.ends_with("/graphql") && asked[5].url.ends_with("/graphql"));

    http.respond(201, TOKEN)
        .respond(200, names(&[("file", "composer.json")]))
        .respond(200, composer)
        .respond(404, "");
    app.get(format!("{SOURCE}&folder=apps%2Fshop"))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json_path("project.kind.value", "laravel_php")
        .assert_json_path("project.php.asked.value", "^8.4")
        .assert_json_path("build_files", json!([]))
        .assert_json_path("apps", serde_json::Value::Null);
    let asked = http.requests();
    assert!(asked[8].url.ends_with("/repos/acme/shop/contents/apps/shop?ref=trunk"));
    assert!(asked[9].url.ends_with("/contents/apps/shop/composer.json?ref=trunk"));

    // A path that leaves the repository asks GitHub nothing.
    for folder in ["..%2Fother", "apps%2F..%2F..", "%2Fetc", "main%3Aapps"] {
        let answer = app.get(format!("{SOURCE}&folder={folder}")).acting_as(&user).await;
        answer.assert_status(422);
    }
    assert_eq!(http.requests().len(), asked.len());

    // GitHub can fail for the folders alone, or say it in a body with status 200.
    let refused = r#"{"data":null,"errors":[{"type":"RATE_LIMITED","message":"No"}]}"#;
    for (status, body) in [(502, ""), (200, refused)] {
        http.respond(201, TOKEN)
            .respond(200, top.clone())
            .respond(status, body)
            .respond(404, "");
        app.get(SOURCE)
            .acting_as(&user)
            .await
            .assert_ok()
            .assert_json_path("apps", json!({"list":[],"more":0,"unread":true}));
    }
    Ok(())
}

#[laravel::test]
async fn a_branch_without_a_workflow_gets_the_file_for_its_site(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let http = Arc::new(FakeHttpClient::new());
    app.swap(GitHub::fake(http.clone()));
    connected(&http);
    let mut site = Site::factory().recycle(&team).create().await?;
    update!(site {
        repository: "acme/shop",
        runtime: Runtime::Php,
        php_version: "8.4",
        binary_name: PHP_PROGRAM
    })
    .await?;
    let url = format!("/sites/{}/branch?branch=next", site.public_id);
    http.respond(201, TOKEN)
        .respond(404, "")
        .respond(200, names(&[("file", "composer.json")]))
        .respond(200, r#"{"require":{"laravel/framework":"^13.0"}}"#);
    let answer = app.get(&url).acting_as(&user).await;
    answer.assert_ok().assert_json_path("workflow", false);
    // The version of the site, not the one Sokmo would suggest for a new one.
    let file = answer.json()["build_file"].as_str().unwrap_or_default().to_owned();
    assert!(file.contains("branches: ['next']") && file.contains("8.4"), "{file}");

    http.respond(201, TOKEN)
        .respond(200, r#"[{"type":"file","name":"build.yml"}]"#)
        .respond(200, include_str!("../../ops/github-actions/deploy-php.yml"));
    app.get(&url)
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json_path("workflow", true)
        .assert_json_path("build_file", serde_json::Value::Null);
    Ok(())
}

#[laravel::test]
async fn very_many_workflows_are_not_all_read(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let http = Arc::new(FakeHttpClient::new());
    app.swap(GitHub::fake(http.clone()));
    connected(&http);
    let files: Vec<String> = (0..30)
        .map(|n| format!("check-{n}.yml"))
        .chain(["release.yml".into()])
        .collect();
    let files: Vec<_> = files.iter().map(|name| ("file", name.as_str())).collect();
    http.respond(201, TOKEN).respond(200, "[]").respond(200, names(&files));
    for _ in 0..10 {
        http.respond(200, "on: push");
    }
    // Sokmo does not say that there is no workflow when it did not read them all.
    app.get(SOURCE)
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json_path("workflow", serde_json::Value::Null);
    let asked = http.requests();
    assert_eq!(asked.len(), 2 + 1 + 1 + 1 + 10);
    assert!(asked[5].url.ends_with("/workflows/release.yml?ref=trunk"));
    Ok(())
}

struct FakeDns;
#[async_trait::async_trait]
impl Resolver for FakeDns {
    async fn addresses(&self, domain: &str) -> laravel::Result<Vec<IpAddr>> {
        Ok(match domain {
            "shop.test" => vec!["2001:db8::1".parse()?],
            "mixed.test" => vec!["2001:db8::1".parse()?, "192.0.2.1".parse()?],
            "missing.test" => vec![],
            _ => return Err(laravel::Error::msg("lookup failed")),
        })
    }
}

#[laravel::test]
async fn dns_compares_all_answers_with_a_team_server(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    app.swap_as(Arc::new(FakeDns) as Arc<dyn Resolver>);
    let ip = IpAddr::from([0x2001, 0xdb8, 0, 0, 0, 0, 0, 1]);
    let server = Server::factory()
        .recycle(&team)
        .state(move |s, _| s.ip_address(ip))
        .create()
        .await?;
    let url = format!("/sites/create/dns?server_id={}&domain=", server.public_id);
    for (name, status) in [
        ("shop.test", "matches"),
        ("missing.test", "missing"),
        ("mixed.test", "elsewhere"),
    ] {
        app.get(format!("{url}{name}"))
            .acting_as(&user)
            .await
            .assert_ok()
            .assert_json(json!({
                "name":name,"status":status,"record_type":"AAAA","value":"2001:db8::1"
            }))
            .assert_json_path("records.0.record_type", "AAAA")
            .assert_json_path("records.0.optional", false)
            .assert_json_count_at("records", 1);
    }

    // With an IPv4 address too, that is the record that every visitor needs.
    let mut server = server;
    update!(server {
        second_ip_address: Some(IpAddr::from([192, 0, 2, 1]))
    })
    .await?;
    app.get(format!("{url}mixed.test"))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json(json!({"status":"matches","record_type":"A","value":"192.0.2.1","advice":null}))
        .assert_json_path("records.1.record_type", "AAAA")
        .assert_json_path("records.1.optional", true);
    app.get(format!("{url}error.test"))
        .acting_as(&user)
        .await
        .assert_status(502);
    let (other, _) = support::owner().await?;
    app.get(format!("{url}shop.test"))
        .acting_as(&other)
        .await
        .assert_not_found();
    Ok(())
}

#[laravel::test]
async fn dns_at_creation_agrees_with_domains_about_cloudflare(app: Application) -> laravel::Result<()> {
    use crate::site_changes::{ELSEWHERE, NEW, shop_with_agent};
    use app::models::CloudflareList;
    use laravel::db::Json;
    use sokmo_engine::{CloudflareNetworks, FakeHealth};

    let mut shop = shop_with_agent(&app, vec![FakeHealth::Status(200)], "0.16.0").await?;
    shop.with_names(&[NEW], &[]).await?;
    let server = &mut shop.server;
    update!(server {
        ip_address: IpAddr::from([203, 0, 113, 7])
    })
    .await?;
    let mut known = CloudflareList::current().await?;
    let mut networks = CloudflareNetworks::default();
    networks.ipv4.push("192.0.2.0/24".parse().unwrap());
    update!(known {
        networks: Some(Json(networks))
    })
    .await?;

    let proxy = IpAddr::from([192, 0, 2, 9]);
    let url = format!("/sites/create/dns?server_id={}&domain={NEW}", server.public_id);
    for (addresses, status) in [
        (vec![proxy], "proxied"),
        (vec![ELSEWHERE], "elsewhere"),
        (vec![proxy, ELSEWHERE], "elsewhere"),
    ] {
        shop.dns.says(NEW, Some(addresses));
        let create = app.get(&url).acting_as(&shop.owner).await;
        let domains = app
            .get(shop.path(&format!("/domains?name={NEW}")))
            .acting_as(&shop.owner)
            .await;
        let answer = create.assert_ok().json();
        let check = &domains.assert_ok().json()[0];
        assert_eq!(answer["status"], status);
        assert_eq!(answer["status"], check["state"]);
        assert_eq!(answer["records"], check["records"]);
        if status == "proxied" {
            assert_eq!(check["behind"], "cloudflare");
            assert_eq!(answer["wrong"], json!([]));
            assert!(answer["advice"].as_str().unwrap().contains("Cloudflare"));
        } else {
            assert_eq!(answer["wrong"], json!([{ "record_type": "A", "address": ELSEWHERE }]));
            assert_eq!(answer["advice"], check["advice"]);
        }
    }
    Ok(())
}

#[laravel::test]
async fn connecting_github_returns_to_the_original_server_and_domain(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let server = Server::factory().recycle(&team).create().await?;
    let params = format!("server={}&domain=shop.test", server.public_id);
    let first = app
        .get(format!("/github?new_site=true&{params}"))
        .acting_as(&user)
        .await;
    first.assert_ok().assert_session_present("github.new_site");
    let api = laravel::http::client::fake()
        .with("api.github.com/app/installations/77", json!({"id":77,"app_id":4242}))
        .with("*", 404);
    let link = first.assert_inertia().page().props["app"]["install_url"]
        .as_str()
        .unwrap()
        .to_owned();
    let state = link.split_once("?state=").unwrap().1;
    // The page asks a second time by itself, for what GitHub says.
    let second = app.get("/github").acting_as(&user).with_cookies_from(&first).await;
    assert_eq!(second.assert_inertia().page().props["app"]["install_url"], link);
    app.get(format!("/settings/github/installed?installation_id=77&state={state}"))
        .acting_as(&user)
        .with_cookies_from(&second)
        .await
        .assert_redirect_to(format!("/sites/create?{params}"))
        .assert_session_missing("github.new_site");
    api.assert_sent_count(1);
    Ok(())
}

/// Before the first deploy the page says which names of the example file the site does not have.
#[laravel::test]
async fn names_that_only_a_person_knows_come_from_the_branch_of_the_site(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let (mut viewer, _) = support::member(TeamRole::Viewer).await?;
    viewer
        .teams()
        .attach((team.id, joined!(Membership { role: TeamRole::Viewer })))
        .await?;
    update!(viewer {
        current_team_id: team.id
    })
    .await?;
    let http = Arc::new(FakeHttpClient::new());
    app.swap(GitHub::fake(http.clone()));
    let mut site = Site::factory().recycle(&team).create().await?;
    update!(site {
        repository: "acme/shop",
        branch: "next",
        environment: "APP_ENV=production\nEMPTY_ON_PURPOSE=\n"
    })
    .await?;
    let url = format!("/sites/{}/environment/asked", site.public_id);
    let ask = async || app.get(&url).acting_as(&user).await;

    app.get(&url).acting_as(&viewer).await.assert_forbidden();
    let example = "APP_KEY=\nDB_PASSWORD=\nMAIL_PASSWORD=null\nSTRIPE_SECRET=\nEMPTY_ON_PURPOSE=\nlower_case=\n\
        SHOP_CURRENCY=EUR\nPAY_TOKEN=tok_not_for_the_page\nMAPS_KEY= # ask Kim\n";
    http.respond(201, TOKEN).respond(200, example);
    let answer = ask().await;
    answer
        .assert_ok()
        .assert_json(json!({ "names": ["STRIPE_SECRET", "MAPS_KEY"], "more": 0 }));
    let body = answer.json().to_string();
    for hidden in ["tok_not", "EUR", "Kim", "PAY_TOKEN"] {
        assert!(!body.contains(hidden), "{hidden}");
    }
    let asked = http.requests().last().unwrap().url.clone();
    assert!(
        asked.ends_with("/repos/acme/shop/contents/.env.example?ref=next"),
        "{asked}"
    );

    // Saved, also without a value.
    update!(site {
        environment: "STRIPE_SECRET=\nMAPS_KEY=not-real\n"
    })
    .await?;
    http.respond(201, TOKEN).respond(200, example);
    ask()
        .await
        .assert_json(json!({ "names": ["EMPTY_ON_PURPOSE"], "more": 0 }));

    let many: String = (0..40).map(|n| format!("KEY_{n}=\n")).collect();
    http.respond(201, TOKEN).respond(200, many);
    let answer = ask().await;
    answer.assert_json_count_at("names", 8).assert_json_path("more", 32);

    // Without the file, and without an answer, nothing is said.
    http.respond(201, TOKEN).respond(404, "");
    ask().await.assert_ok().assert_json(json!({ "names": null, "more": 0 }));
    http.respond(201, TOKEN).respond(500, "");
    ask().await.assert_status(502);
    Ok(())
}

#[laravel::test]
async fn no_part_of_a_value_over_several_lines_is_offered_as_a_name(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let http = Arc::new(FakeHttpClient::new());
    app.swap(GitHub::fake(http.clone()));
    let site = Site::factory().recycle(&team).create().await?;
    http.respond(201, TOKEN).respond(
        200,
        "SIGNING_KEY=\"first\nABCDEFGHIJK=\nlast\"\nMAPS_KEY=\nOPEN='\nLMNOP=\n",
    );
    app.get(format!("/sites/{}/environment/asked", site.public_id))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json(json!({ "names": ["MAPS_KEY"], "more": 0 }));
    Ok(())
}

#[laravel::test]
async fn the_names_come_from_the_repository_with_the_number_of_the_site(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    support::github_app(&team).await?;
    let http = Arc::new(FakeHttpClient::new());
    app.swap(GitHub::fake(http.clone()));
    let mut site = Site::factory().recycle(&team).create().await?;
    update!(site {
        repository: "acme/shop",
        repository_id: Some(41)
    })
    .await?;
    // The owner renamed it, and another repository has the name now.
    http.always(
        "/access_tokens",
        201,
        r#"{"token":"ghs_test","expires_at":"2026-12-19T12:00:00Z","repositories":[{"id":41,"full_name":"acme/store"}]}"#,
    );
    http.always(
        "/installation/repositories",
        200,
        json!({"total_count":1,"repositories":[repo("acme/shop")]}).to_string(),
    );
    http.always("/repos/acme/store/contents/.env.example", 200, "STORE_KEY=\n");
    http.always("/repos/acme/shop/contents/.env.example", 200, "OTHER_KEY=\n");
    let url = format!("/sites/{}/environment/asked", site.public_id);
    app.get(&url)
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json(json!({ "names": ["STORE_KEY"], "more": 0 }));

    // It is gone. That is no error of the panel, and the name leads nowhere else.
    let http = Arc::new(FakeHttpClient::new());
    http.respond(
        422,
        r#"{"message":"There is at least one repository that does not exist."}"#,
    );
    app.swap(GitHub::fake(http.clone()));
    app.get(&url).acting_as(&user).await.assert_status(502);
    assert_eq!(http.requests().len(), 1);
    Ok(())
}
