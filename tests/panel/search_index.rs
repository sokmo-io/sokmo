//! GET /search: the sites and servers that the search and the site fields find.

use crate::support;

use app::models::{Deployment, Project, Server, ServerStatus, SiteStatus};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use serde_json::json;

#[laravel::test]
async fn it_lists_the_teams_sites_and_servers_and_no_others(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let (mut site, releases) = support::site_with_releases(&team, 1).await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        ssh_port: 2222,
        host_key: "ssh-ed25519 AAAAexample"
    })
    .await?;
    let server_project = Project::find_or_fail(server.project_id).await?;
    // Its own project, not the one of its server.
    let project = create!(Project {
        team_id: team.id,
        name: "Client"
    })
    .await?;
    update!(site { project_id: project.id }).await?;
    support::site_with_releases(&support::owner().await?.1, 1).await?;

    app.get("/search")
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_json(json!({
            "team": team.public_id,
            "sites": [{
                "project_id": project.public_id,
                "id": site.public_id,
                "name": site.name,
                "domain": site.domain,
                "runtime": site.runtime,
                "status": "up",
                "server_id": server.public_id,
                "release_sha": releases[0].short_sha(),
            }],
            "servers": [{
                "id": server.public_id,
                "name": server.name,
                "provider": server.provider,
                "role": server.role,
                "status": "ready",
                "unreachable": false,
                "open_alerts": [],
                "marks": {"down": 0, "slow": 0, "failed": 0, "disk_almost_full": false},
                "lists": {"sites": true, "databases": false, "backups": false},
                "ip_address": server.ip_address.to_string(),
                "ssh_port": 2222,
                "project_id": server_project.public_id,
            }],
        }));
    Ok(())
}

#[laravel::test]
async fn it_says_what_needs_a_look_as_the_counts_do(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let (mut site, releases) = support::site_with_releases(&team, 1).await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        metrics_failed_at: laravel::now().timestamp(),
        metrics_failures: 2,
    })
    .await?;
    // Queued: the site itself still says that it is up.
    Deployment::factory()
        .recycle(&team)
        .for_(Deployment::site, &site)
        .for_(Deployment::release, &releases[0])
        .create()
        .await?;
    let search = async || app.get("/search").acting_as(&owner).await;
    search()
        .await
        .assert_json_path("sites.0.status", "deploying")
        .assert_json_path("servers.0.unreachable", true);

    update!(site {
        status: SiteStatus::Down
    })
    .await?;
    update!(server {
        status: ServerStatus::Failed
    })
    .await?;
    search()
        .await
        .assert_json_path("sites.0.status", "down")
        .assert_json_path("servers.0.unreachable", false);
    Ok(())
}

#[laravel::test]
async fn it_needs_a_person_who_is_signed_in(app: Application) -> laravel::Result<()> {
    app.get("/search")
        .header("accept", "application/json")
        .await
        .assert_unauthorized();
    Ok(())
}
