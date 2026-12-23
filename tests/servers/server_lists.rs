//! Sites, databases and backups on the page of a server: the same rows as in the lists of the whole team, only of
//! this server. A list without a row has no page.

use crate::support;

use app::models::{
    Daemon, DaemonKind, DaemonStatus, Deployment, DeploymentStatus, Membership, Project, Server, ServerRole, Site,
    SiteDatabase, SiteStatus, Team, TeamRole, User,
};
use laravel::model::{create, joined, update};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// A server that is set up, with a host key that Sokmo trusts.
async fn server(team: &Team, project: &Project, role: ServerRole) -> laravel::Result<Server> {
    let mut server = Server::factory().recycle(team).recycle(project).create().await?;
    update!(server {
        role,
        host_key: "ssh-ed25519 AAAAexample",
        host_key_fingerprint: "SHA256:example"
    })
    .await?;
    Ok(server)
}

async fn site(team: &Team, on: &Server) -> laravel::Result<Site> {
    Site::factory().recycle(team).for_(Site::server, on).create().await
}

/// Gives the site a database, on its own server or on `keeper`.
async fn with_database(mut site: Site, keeper: Option<&Server>) -> laravel::Result<Site> {
    let name = format!("site_{}", site.id);
    create!(SiteDatabase {
        site: &site,
        name: &name,
        username: &name
    })
    .await?;
    if let Some(keeper) = keeper {
        update!(site {
            database_server_id: Some(keeper.id),
            database_network: Some("private")
        })
        .await?;
    }
    Ok(site)
}

/// Another person of the team.
async fn person(team: &Team, role: TeamRole) -> laravel::Result<User> {
    let mut user = User::factory().create().await?;
    user.teams().attach((team, joined!(Membership { role }))).await?;
    update!(user {
        current_team_id: team.id
    })
    .await?;
    Ok(user)
}

/// An app server with two sites, whose databases are here and on a database server, and a second one without.
struct Fleet {
    owner: User,
    team: Team,
    web: Server,
    keeper: Server,
    empty: Server,
    shop: Site,
    blog: Site,
}

async fn fleet() -> laravel::Result<Fleet> {
    let (owner, team) = support::owner().await?;
    let project = create!(Project {
        team_id: team.id,
        name: "Client"
    })
    .await?;
    let web = server(&team, &project, ServerRole::AppDatabase).await?;
    let keeper = server(&team, &project, ServerRole::Database).await?;
    let empty = server(&team, &project, ServerRole::AppDatabase).await?;
    let shop = with_database(site(&team, &web).await?, None).await?;
    let blog = with_database(site(&team, &web).await?, Some(&keeper)).await?;
    // Somebody else's, which no list may show.
    let (_, others) = support::owner().await?;
    let theirs = Server::factory().recycle(&others).create().await?;
    with_database(site(&others, &theirs).await?, None).await?;
    Ok(Fleet {
        owner,
        team,
        web,
        keeper,
        empty,
        shop,
        blog,
    })
}

async fn props(app: &Application, user: &User, path: &str) -> Value {
    let page = app.get(path).acting_as(user).await;
    page.assert_ok();
    json!(page.assert_inertia().page().props)
}

fn at(server: &Server, tab: &str) -> String {
    format!("/servers/{}{tab}", server.public_id)
}

fn ids(rows: &Value, key: &str) -> Vec<String> {
    let rows = rows.as_array().expect("rows");
    let mut ids: Vec<_> = rows
        .iter()
        .map(|row| row[key].as_str().expect("an id").to_owned())
        .collect();
    ids.sort();
    ids
}

fn sorted(sites: &[&Site]) -> Vec<String> {
    let mut ids: Vec<_> = sites.iter().map(|site| site.public_id.to_string()).collect();
    ids.sort();
    ids
}

/// The rows of the list of the whole team that these sites have there.
fn of_these(all: &Value, ids: &[String]) -> Vec<Value> {
    all.as_array()
        .expect("rows")
        .iter()
        .filter(|row| ids.iter().any(|id| row["id"] == json!(id)))
        .cloned()
        .collect()
}

#[laravel::test]
async fn a_list_without_a_row_has_no_page(app: Application) -> laravel::Result<()> {
    let fleet = fleet().await?;
    let plain = server(
        &fleet.team,
        &Project::find_or_fail(fleet.web.project_id).await?,
        ServerRole::App,
    )
    .await?;
    site(&fleet.team, &plain).await?;

    // Its host key is not known yet, so it has one page, whatever runs there.
    let unknown = Server::factory().recycle(&fleet.team).create().await?;
    with_database(site(&fleet.team, &unknown).await?, None).await?;

    let search: Value = app.get("/search").acting_as(&fleet.owner).await.json();
    for (server, sites, databases, backups) in [
        (&fleet.web, true, true, true),
        (&fleet.keeper, false, true, true),
        (&fleet.empty, false, false, false),
        (&plain, true, false, false),
        (&unknown, false, false, false),
    ] {
        let lists = json!({ "sites": sites, "databases": databases, "backups": backups });
        for (tab, there) in [("/sites", sites), ("/databases", databases), ("/backups", backups)] {
            let page = app.get(at(server, tab)).acting_as(&fleet.owner).await;
            if there {
                page.assert_ok().assert_inertia().equals("tab", &tab[1..]);
            } else {
                page.assert_redirect_to(at(server, ""));
            }
        }
        // Every page knows it for its menu, and the search for its pages.
        for tab in ["", "/access"] {
            if tab == "/access" && server.id == unknown.id {
                continue;
            }
            assert_eq!(props(&app, &fleet.owner, &at(server, tab)).await["lists"], lists);
        }
        let found = search["servers"].as_array().unwrap();
        let found = found
            .iter()
            .find(|row| row["id"] == json!(server.public_id))
            .expect("the server");
        assert_eq!(found["lists"], lists);
    }
    assert_eq!(search["servers"].as_array().unwrap().len(), 5);
    Ok(())
}

#[laravel::test]
async fn the_sites_are_the_rows_of_the_list_of_all_sites(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let mut fleet = fleet().await?;
    let other = site(&fleet.team, &fleet.empty).await?;
    let mut deploy = Deployment::factory()
        .recycle(&fleet.team)
        .for_(Deployment::site, &fleet.shop)
        .create()
        .await?;
    update!(deploy {
        status: DeploymentStatus::RolledBack
    })
    .await?;
    let blog = &mut fleet.blog;
    update!(blog {
        status: SiteStatus::Down
    })
    .await?;

    let all = props(&app, &fleet.owner, "/sites").await;
    let here = props(&app, &fleet.owner, &at(&fleet.web, "/sites")).await;
    let expected = sorted(&[&fleet.shop, &fleet.blog]);
    assert_eq!(ids(&here["sites"], "id"), expected);
    assert_eq!(json!(of_these(&all["sites"], &expected)), here["sites"]);
    assert_eq!(here["sites_total"], 2);
    assert!(ids(&all["sites"], "id").contains(&other.public_id.to_string()));
    let failed: Vec<_> = here["sites"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["deploy_failed"] == json!(true))
        .map(|row| row["id"].clone())
        .collect();
    assert_eq!(failed, [json!(fleet.shop.public_id)]);
    Ok(())
}

#[laravel::test]
async fn stopped_queue_workers_lead_to_their_sites(app: Application) -> laravel::Result<()> {
    let fleet = fleet().await?;
    let stop = async |site: &Site| {
        create!(Daemon {
            site_id: site.id,
            kind: DaemonKind::Worker,
            unit_name: format!("{}-worker", site.name),
            status: DaemonStatus::Failed,
        })
        .await
    };
    let stopped = async || {
        let list = props(&app, &fleet.owner, &at(&fleet.web, "/sites")).await;
        let rows = list["sites"].as_array().unwrap().clone();
        let mut ids: Vec<_> = rows
            .iter()
            .filter(|row| row["worker_failed"] == json!(true))
            .map(|row| row["id"].clone())
            .collect();
        ids.sort_by_key(Value::to_string);
        ids
    };
    assert_eq!(stopped().await, Vec::<Value>::new());

    // One of them is named, so its link can go straight to its queue.
    stop(&fleet.shop).await?;
    assert_eq!(stopped().await, [json!(fleet.shop.public_id)]);
    let contents = props(&app, &fleet.owner, &at(&fleet.web, "")).await["contents"].clone();
    assert_eq!(contents["workers_failed"], 1);
    assert_eq!(contents["worker_failed_site"], json!(fleet.shop.public_id));

    stop(&fleet.blog).await?;
    assert_eq!(stopped().await.len(), 2);
    let contents = props(&app, &fleet.owner, &at(&fleet.web, "")).await["contents"].clone();
    assert_eq!(contents["workers_failed"], 2);
    assert!(contents.get("worker_failed_site").is_none());
    Ok(())
}

#[laravel::test]
async fn an_open_list_gets_what_changed_and_stays_when_its_last_row_goes(app: Application) -> laravel::Result<()> {
    let mut fleet = fleet().await?;
    let mut sites = [&mut fleet.shop, &mut fleet.blog];
    for site in &mut sites {
        update!(site {
            updated_at: laravel::now().minus(2.hours()).timestamp()
        })
        .await?;
    }
    let path = at(&fleet.web, "/sites");
    let first = app.get(&path).acting_as(&fleet.owner).await;
    let version = first.assert_inertia().page().version.clone();
    let poll = async || {
        app.get(&path)
            .acting_as(&fleet.owner)
            .header("x-inertia", "true")
            .header("x-inertia-version", version.as_str())
            .header("x-inertia-partial-component", "Servers/Show")
            .header("x-inertia-partial-data", "sites,sites_total,read_at")
            .header(
                "x-sokmo-since",
                laravel::now().minus(1.hours()).timestamp().to_string().as_str(),
            )
            .await
    };
    let shop = &mut fleet.shop;
    update!(shop {
        status: SiteStatus::Down
    })
    .await?;
    let answer = poll().await;
    answer.assert_ok();
    let changed: Value = answer.json();
    assert_eq!(
        ids(&changed["props"]["sites"], "id"),
        [fleet.shop.public_id.to_string()]
    );
    assert_eq!(changed["props"]["sites_total"], 2);

    fleet.shop.delete().await?;
    fleet.blog.delete().await?;
    let empty = poll().await;
    empty.assert_ok();
    let empty: Value = empty.json();
    assert_eq!(empty["props"]["sites_total"], 0);
    // A visit goes to the overview.
    app.get(&path)
        .acting_as(&fleet.owner)
        .await
        .assert_redirect_to(at(&fleet.web, ""));
    Ok(())
}

#[laravel::test]
async fn the_databases_are_those_that_the_server_keeps(app: Application) -> laravel::Result<()> {
    let fleet = fleet().await?;
    for (server, site) in [(&fleet.web, &fleet.shop), (&fleet.keeper, &fleet.blog)] {
        let page = props(&app, &fleet.owner, &at(server, "/databases")).await;
        assert_eq!(
            ids(&page["databases"], "site_id"),
            [site.public_id.to_string()],
            "{}",
            server.name
        );
        assert_eq!(page["databases"][0]["app_server"], json!(fleet.web.name));
    }
    Ok(())
}

#[laravel::test]
async fn the_backups_are_the_rows_of_the_backups_page_with_the_rights_of_the_person(
    app: Application,
) -> laravel::Result<()> {
    let fleet = fleet().await?;
    let elsewhere = with_database(site(&fleet.team, &fleet.empty).await?, None).await?;
    site(&fleet.team, &fleet.web).await?;
    for role in [TeamRole::Owner, TeamRole::Admin, TeamRole::Deployer, TeamRole::Viewer] {
        let user = person(&fleet.team, role).await?;
        let all = props(&app, &user, "/backups").await;
        assert!(ids(&all["sites"], "id").contains(&elsewhere.public_id.to_string()));
        for (server, sites, without) in [
            (&fleet.web, sorted(&[&fleet.shop, &fleet.blog]), 1),
            (&fleet.keeper, sorted(&[&fleet.blog]), 0),
        ] {
            let here = props(&app, &user, &at(server, "/backups")).await["backups"].clone();
            assert_eq!(ids(&here["sites"], "id"), sites);
            assert_eq!(json!(of_these(&all["sites"], &sites)), here["sites"]);
            assert_eq!(here["without_database"], without);
            assert_eq!(here["summary"]["sites"], json!(sites.len()));
            for right in ["can_download_key", "can_plan", "can_manage", "backup_key", "storage"] {
                assert_eq!(here[right], all[right], "{right} for {role:?}");
            }
        }
    }
    Ok(())
}
