//! Each page's props, checked against the demo data the seeder writes.

use crate::support;

use app::models::{
    BackupEvery, BackupPlan, Deployment, DeploymentStatus, ProtectionNeed, Server, Site, StepStatus, TeamRole, User,
};
use app::seeders;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

/// Seeds the demo team at a fixed noon (UTC), so "today" holds the same deploys on every run...
async fn demo_owner(app: &Application) -> laravel::Result<User> {
    let noon: Timestamp = "2026-12-19T12:00:00Z".parse()?;
    app.travel_to(noon);
    app.seed(seeders::demo).await;

    User::first_where(User::email.eq("asyraf@example.com"))
        .await?
        .or_abort(404)
}

/// The demo fleet: three sites up, sg-prod-2 still provisioning.
fn fleet_counts() -> serde_json::Value {
    json!({
        "sites_up": 3,
        "sites_down": 0,
        "sites_deploying": 0,
        "sites_waiting": 0,
        "sites_unchecked": 0,
        "servers_total": 2,
        "servers_waiting": 0,
        "servers_failed": 0,
        "servers_provisioning": 1,
        "servers_unreachable": 0,
    })
}

async fn site(domain: &str) -> laravel::Result<Site> {
    Site::first_where(Site::domain.eq(domain)).await?.or_abort(404)
}

#[laravel::test]
async fn the_overview_shows_the_fleet_and_the_diary(app: Application) -> laravel::Result<()> {
    let owner = demo_owner(&app).await?;

    app.get("/")
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Overview")
        .scope("auth", |auth| {
            auth.scope("user", |user| {
                user.has("id")
                    .equals("name", "Asyraf")
                    .equals("email", "asyraf@example.com")
            })
        })
        .scope("team", |team| team.has("id").equals("name", "Personal"))
        .equals("project", serde_json::Value::Null)
        .has_count("projects", 1)
        .equals("projects.0.name", "Default")
        .equals("fleet.overall", "recovered")
        .equals("fleet.counts", fleet_counts())
        .equals(
            "summary",
            json!({
                "sites": { "down": 0, "slow": 0, "deploying": 0, "unchecked": 0, "waiting": 0, "up": 3 },
                "servers": { "total": 2, "waiting": 0, "unreachable": 0, "failed": 0, "stopped": 0 },
                "last_check_seconds": 60,
            }),
        )
        .equals("went_back.site", "shop")
        .has_count("troubles", 0)
        .has_count("servers", 2)
        .first("servers", |server| {
            server
                .equals("open_alerts", json!([]))
                .has("id")
                .has("project_id")
                .equals("name", "sg-prod-1")
                .equals("ip_address", "203.0.113.10")
                .equals("size_label", "2 GB · 1 vCPU · 50 GB")
                .equals("region", "sgp1")
                .equals("provider", "digitalocean")
                .equals("role", "app_database")
                // The demo servers still connect as root: no agent version yet.
                .missing("agent_version")
                .equals("agent_needs_attention", false)
                // Without an agent nobody can say which updates wait.
                .equals("updates", "unknown")
                .equals("status", "ready")
                .equals("provision_step", 8)
        })
        .has_count("sites", 3)
        .first("sites", |site| {
            site.has("id")
                .has("server_id")
                .equals("name", "admin")
                .equals("domain", "admin.example.com")
                .equals("status", "up")
                .has("response_ms")
                .has("pulse")
                .etc()
        })
        .has_count("answer_times.points", 30)
        .has_count("diary", 5)
        .first("diary", |entry| {
            entry
                .has("id")
                .has("actor_type")
                .has("actor_name")
                .has("text")
                .has("time")
                .etc()
        });

    Ok(())
}

#[laravel::test]
async fn the_shop_card_says_it_was_rolled_back(app: Application) -> laravel::Result<()> {
    let owner = demo_owner(&app).await?;

    app.get("/servers")
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Servers/Index")
        .has_count("servers", 2)
        .equals("sites.2.domain", "shop.example.com")
        .equals("sites.2.release_sha", "b7e21d0c7943055e5d14a5213c39f6d7ed7098c7")
        .equals(
            "sites.2.note",
            "e19c3f4 failed its health check; rolled back to b7e21d0",
        )
        .missing("sites.2.deployed_at")
        .equals("servers.1.name", "sg-prod-2")
        .equals("servers.1.status", "provisioning")
        .has_count("sites", 3);

    Ok(())
}

#[laravel::test]
async fn the_shop_card_reports_the_failed_check_without_blaming_the_release(app: Application) -> laravel::Result<()> {
    let owner = demo_owner(&app).await?;
    let shop = site("shop.example.com").await?;
    let mut deployment = shop
        .deployments()
        .order_by(Deployment::id.desc())
        .first_or_fail()
        .await?;
    update!(deployment {
        restored_healthy: false
    })
    .await?;

    app.get("/servers")
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .equals(
            "sites.2.note",
            "Rolled back, but the check of the restored release failed",
        );
    Ok(())
}

#[laravel::test]
async fn a_provisioning_server_shows_its_steps(app: Application) -> laravel::Result<()> {
    let owner = demo_owner(&app).await?;
    let server = Server::first_where(Server::name.eq("sg-prod-2")).await?.or_abort(404)?;

    app.get(format!("/servers/{}", server.public_id))
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Servers/Show")
        .scope("server", |server| {
            server
                .equals("open_alerts", json!([]))
                .has("id").has("project_id")
                .equals("name", "sg-prod-2")
                .equals("ip_address", "203.0.113.24")
                .equals("second_ip_address", serde_json::Value::Null)
                .equals("second_ip_answers", serde_json::Value::Null)
                .equals("role", "app_database")
                .equals("ssh_port", 22)
                .equals("ssh_user", "root")
                .equals("switching_agent", false)
                .equals("agent_error", serde_json::Value::Null)
                .equals("agent_version", serde_json::Value::Null)
                .equals("agent_update_error", serde_json::Value::Null)
                .equals("tuning_error", serde_json::Value::Null)
                .equals("agent_required", "0.7.1")
                .equals("console_access", false)
                .equals("waits_for_sign_in", false)
                .has("connection")
                .equals("reboot_window", false)
                .equals("postgres_restart_pending", false)
                .equals(
                    "programs",
                    json!([{ "kind": "postgresql", "version": "18", "state": "ready" }]),
                )
                .equals("web_server", "caddy")
                .equals("provider", "digitalocean")
                .equals("size_label", "4 GB · 2 vCPU · 80 GB")
                .equals("region", "sgp1")
                .equals("status", "provisioning")
                .equals("provision_step", 4)
                .has("public_key")
                .equals("provision_started", true)
                .has("created_at")
        })
        .has_count("steps", 8)
        .equals(
            "steps.3",
            json!({ "position": 4, "label": "Allow SSH keys only", "status": "ok", "duration_ms": 2100, "output": "[ok] Allow SSH keys only\n" }),
        )
        .equals("steps.4.label", "Install PostgreSQL")
        .equals("steps.4.status", "running")
        .equals("steps.5.status", "pending")
        .has_count("sites", 0)
        .equals("can_manage", true);

    app.get("/servers/create")
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Servers/Create");

    Ok(())
}

#[laravel::test]
async fn the_lists_of_a_server_have_the_fields_of_the_page(app: Application) -> laravel::Result<()> {
    let owner = demo_owner(&app).await?;
    let server = Server::first_where(Server::name.eq("sg-prod-1")).await?.or_abort(404)?;
    let page = async |tab: &str| {
        let page = app
            .get(format!("/servers/{}/{tab}", server.public_id))
            .acting_as(&owner)
            .await;
        page.assert_ok()
            .assert_inertia()
            .component("Servers/Show")
            .equals("tab", tab)
            .equals("lists", json!({ "sites": true, "databases": true, "backups": true }));
        page
    };

    page("sites")
        .await
        .assert_inertia()
        .has_count("sites", 3)
        .equals("sites_total", 3)
        .has("read_at")
        .first("sites", |site| {
            site.has("id")
                .equals("name", "admin")
                .has("domain")
                .has("runtime")
                .has("project_id")
                .has("server_id")
                .equals("server_name", "sg-prod-1")
                .has("repository")
                .has("release_message")
                .has("setup_failed")
                .has("removing")
                .has("status")
                .has("release_sha")
                .has("last_deploy_at")
                .has("response_ms")
                .has("pulse")
        })
        .equals("sites.2.deploy_failed", true);

    page("databases")
        .await
        .assert_inertia()
        .has_count("databases", 3)
        .first("databases", |database| {
            database
                .has("name")
                .equals("kind", "postgresql")
                .has("site_id")
                .equals("site_name", "admin")
                .has("status")
                .has("response_ms")
                .equals("app_server", "sg-prod-1")
                .has("app_server_id")
                .equals("network", serde_json::Value::Null)
        });

    page("backups")
        .await
        .assert_inertia()
        .has_count("backups.sites", 3)
        .scope("backups", |backups| {
            backups
                .has("sites")
                .has("nights.dates")
                .has("nights.reasons")
                .equals("summary.sites", 3)
                .equals("summary.stored_bytes", serde_json::Value::Null)
                .equals("without_database", 0)
                .has("storage")
                .has("backup_key")
                .has("can_download_key")
                .has("can_plan")
                .has("can_manage")
        });
    Ok(())
}

#[laravel::test]
async fn the_sites_pages_list_and_show_sites(app: Application) -> laravel::Result<()> {
    let owner = demo_owner(&app).await?;
    let shop = site("shop.example.com").await?;
    // The newest deploy of the shop was rolled back, so the one before it is live.
    let live = shop
        .deployments()
        .filter(Deployment::status.eq(DeploymentStatus::Succeeded))
        .order_by(Deployment::id.desc())
        .first_or_fail()
        .await?;

    app.get("/sites")
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Sites/Index")
        .has_count("sites", 3)
        .first("sites", |site| {
            site.has("id")
                .equals("name", "admin")
                .equals("domain", "admin.example.com")
                .equals("runtime", "rust")
                .has("project_id")
                .equals("server_name", "sg-prod-1")
                .has("server_id")
                .has("repository")
                .has("release_message")
                .equals("setup_failed", false)
                .equals("removing", false)
                .equals("status", "up")
                .equals("release_sha", "2f8e6c18573ea6544c07a61893ea9e26bde2e9db")
                .has("last_deploy_at")
                .has("response_ms")
                .has_count("pulse.ms", 24)
                .missing("pulse.gaps")
        })
        .equals("sites.2.domain", "shop.example.com")
        .equals("sites.2.release_sha", "b7e21d0c7943055e5d14a5213c39f6d7ed7098c7")
        .equals("sites.2.last_deploy_at", json!(live.created_at));

    app.get("/sites/create")
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Sites/Create")
        .missing("php_sites")
        .has_count("servers", 2)
        .first("servers", |server| {
            server
                .has("id")
                .has("project_id")
                .equals("name", "sg-prod-1")
                .equals("status", "ready")
                .equals("role", "app_database")
                .equals("web_server", "caddy")
                .equals("databases.programs.0.kind", "postgresql")
                .equals("private_ip_address", serde_json::Value::Null)
                .has("ip_address")
                .equals("sites", 3)
                .equals("unreachable", false)
                .equals("read_at", serde_json::Value::Null)
                .equals("room", serde_json::Value::Null)
                .equals("php_versions", json!([]))
                // The demo server still works over root.
                .has("php_problem")
                .has("build_problem")
                .has("frontend_refusal")
                .equals("composer", serde_json::Value::Null)
                .has("users_refusal")
                .has("taken_names")
                .has("taken_slugs")
                .has("guest_refusals.mariadb")
                .has("redis.refusal")
                .has("site_users")
        });

    app.get(format!("/sites/{}", shop.public_id))
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Sites/Show")
        .scope("site", |site| {
            site.equals("id", shop.public_id)
                .equals("set_up", true)
                .equals("setup_waiting", false)
                .equals("app_key_kept", false)
                .equals("repository_lost", false)
                .equals("database_kind", "postgresql")
                .has("project_id")
                .equals("name", "shop")
                .equals("slug", "shop")
                .equals("environment_claimed", false)
                .equals("environment_restart", false)
                .equals("base_dir", shop.base_dir())
                .equals("domain", "shop.example.com")
                .equals("repository", "acme/shop")
                .equals("branch", "main")
                .equals("runtime", "rust")
                .equals("builds_on", "github")
                .equals("builds_frontend", false)
                .equals("binary_name", "shop")
                .equals("port", 8001)
                .equals("health_path", "/up")
                .equals("status", "up")
                .has("server_id")
                .equals("server_name", "sg-prod-1")
                .equals("server_provider", "digitalocean")
                .equals("server_ip", "203.0.113.10")
                .equals("server_unreachable", false)
                .equals("server_status", "ready")
                .equals("default_for", json!([]))
                .equals("removing", false)
                .equals("setup_status", "ok")
                .equals("release_unknown", false)
                .equals("release_id", shop.current_release_id)
                .equals("repeated_releases", json!([]))
                .equals("release_sha", "b7e21d0c7943055e5d14a5213c39f6d7ed7098c7")
                .has("response_ms")
                .equals("aliases", json!([]))
                .equals("redirects", json!([]))
                .equals("www_redirect", false)
                .equals("workers", 1)
                .equals("horizon", false)
                .equals("queues", json!([]))
                .equals("protection", json!(null))
                .has("to_look_at")
        })
        .has_count("deployments", 3)
        .first("deployments", |deployment| {
            deployment
                .has("id")
                .has("release_id")
                .equals("sha", "e19c3f4ca9ece4cb3afa8627c1a8f8485117d67a")
                .equals("message", "Cache the cart in Redis")
                .equals("trigger", "push")
                .equals("actor", "GitHub")
                .equals("status", "rolled_back")
                .equals("cause", json!(null))
                .equals("findings", json!(null))
                .equals("restored_healthy", json!(null))
                .equals("duration_ms", 7970)
                .has("went_back_at")
                .has("created_at")
        })
        .has_count("daemons", 3)
        .equals(
            "daemons.0",
            json!({
                "kind": "web", "unit_name": "shop-web.service", "status": "active",
                "last_run_at": null, "last_run_failed": null, "checked_at": null, "stopped_at": null
            }),
        )
        .has_count("pulse", 60)
        .scope("pulse.0", |check| {
            check.equals("status_code", 200).has("response_ms").has("checked_at")
        })
        .equals("pulse.47.status_code", 500)
        .equals("releases_kept", 3)
        .equals("can_manage", true)
        .equals("can_deploy", true);

    Ok(())
}

#[laravel::test]
async fn releases_link_to_a_failed_command_only_when_the_deploy_went_live(app: Application) -> laravel::Result<()> {
    let owner = demo_owner(&app).await?;
    let shop = site("shop.example.com").await?;
    let deployments = shop.deployments().order_by(Deployment::created_at.desc()).get().await?;
    let [rolled_back, live, older] = deployments.as_slice() else {
        panic!("Expected the shop's three deploys");
    };
    for (deployment, position, status) in [
        (rolled_back, 9, StepStatus::Failed),
        (live, 10, StepStatus::Failed),
        (older, 11, StepStatus::Ok),
    ] {
        create!(deployment.steps() {
            position,
            key: "after_live",
            label: "After going live",
            command: "",
            status,
        })
        .await?;
    }

    for tab in ["", "/deployments"] {
        app.get(format!("/sites/{}{tab}", shop.public_id))
            .acting_as(&owner)
            .await
            .assert_ok()
            .assert_inertia()
            .missing("deployments.0.failed_after_live_step")
            .equals("deployments.1.id", live.public_id)
            .equals("deployments.1.failed_after_live_step", 10)
            .missing("deployments.2.failed_after_live_step");
    }
    Ok(())
}

#[laravel::test]
async fn the_environment_page_shows_keys_but_never_values(app: Application) -> laravel::Result<()> {
    let owner = demo_owner(&app).await?;
    let shop = site("shop.example.com").await?;

    let response = support::assert_page_hides(
        &app,
        &owner,
        &format!("/sites/{}/environment?key=APP_ENV", shop.public_id),
        &["base64:", "postgres://"],
    )
    .await;
    response
        .assert_inertia()
        .component("Sites/Show")
        .scope("site", |site| {
            site.equals("id", shop.public_id)
                .equals("name", "shop")
                .equals("domain", "shop.example.com")
                .equals("port", 8001)
                .etc()
        })
        .has_count("env_keys", 8)
        .equals("env_keys.0", json!({ "key": "APP_NAME", "type": "secret" }))
        .equals("env_keys.5.key", "DATABASE_URL")
        .equals("can_manage", true);

    Ok(())
}

#[laravel::test]
async fn a_rolled_back_deployment_explains_the_cause(app: Application) -> laravel::Result<()> {
    let owner = demo_owner(&app).await?;
    let deployment = Deployment::first_where(Deployment::status.eq(DeploymentStatus::RolledBack))
        .await?
        .or_abort(404)?;
    let site_public_id = Site::find_or_fail(deployment.site_id).await?.public_id;

    app.get(format!("/deployments/{}", deployment.public_id))
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Deployments/Show")
        .scope("deployment", |detail| {
            detail
                .equals("id", deployment.public_id)
                .equals("release_id", deployment.release_id)
                .equals("previous_release_id", deployment.previous_release_id)
                .equals("status", "rolled_back")
                .equals("cause", json!(null))
                .equals("findings", json!(null))
                .equals("restored_healthy", json!(null))
                .equals("build_stopped", false)
                .equals("trigger", "push")
                .equals("actor", "GitHub")
                .equals("sha", "e19c3f4")
                .equals("full_sha", "e19c3f4ca9ece4cb3afa8627c1a8f8485117d67a")
                .equals("message", "Cache the cart in Redis")
                .has("started_at")
                .has("finished_at")
                .equals("duration_ms", 7970)
                .equals("previous_sha", "b7e21d0c7943055e5d14a5213c39f6d7ed7098c7")
                .has("created_at")
        })
        .scope("site", |site| {
            site.equals("id", site_public_id)
                .equals("name", "shop")
                .equals("domain", "shop.example.com")
                .etc()
        })
        .has_count("steps", 8)
        .scope("steps.6", |step| {
            step.equals("position", 7)
                .equals("key", "health_check")
                .equals("label", "Check the site is up")
                .has("command")
                .equals("status", "failed")
                .equals("duration_ms", 1150)
                .equals("started_at", "2026-12-19T11:46:05.18Z")
                .equals("finished_at", "2026-12-19T11:46:06.33Z")
                .equals("typical_duration_ms", None::<i64>)
        })
        .equals("steps.7.key", "rollback")
        .equals("steps.7.status", "ok")
        .equals("can_deploy", true)
        .scope("log.0", |line| {
            line.equals("n", 1)
                .equals("t", "2026-12-19T11:46:00Z")
                .has("msg")
                .equals("step_key", "download")
                .equals("kind", "info")
        })
        .scope("cause", |cause| {
            cause
                .equals("summary", "Check the site is up failed")
                .equals("error_line", json!(null))
                .equals("detail", "No 200 from https://shop.example.com/up within 30 seconds")
        });

    Ok(())
}

#[laravel::test]
async fn the_agents_and_audit_pages_render(app: Application) -> laravel::Result<()> {
    let owner = demo_owner(&app).await?;
    let sg2 = Server::first_where(Server::name.eq("sg-prod-2")).await?.or_abort(404)?;
    Server::factory().create().team_id(sg2.team_id).name(&sg2.name).await?;

    app.get("/agents")
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Agents/Index")
        .has_count("tokens", 1)
        .first("tokens", |token| {
            token.has("id").equals("name", "Claude Code").equals("scope", "deploy").equals("sites", json!(null)).has("last_used_at").has("expires_at").has("created_at").has_count("calls_per_day", 14)
        })
        .equals("mcp_url", format!("{}/mcp", laravel::config().app.url.trim_end_matches('/')))
        .has_count("tools", 32)
        .equals("tools.11.name", "inspect_repository")
        .equals("tools.11.scope", "read")
        .equals("tools.17.name", "queue_status")
        .equals("tools.17.scope", "read")
        .equals("tools.18.name", "retry_failed_job")
        .equals("tools.18.scope", "deploy")
        .equals("tools.19.name", "server_metrics")
        .equals("tools.19.scope", "read")
        .equals("tools.20.name", "server_security")
        .equals("tools.20.scope", "read")
        .equals("tools.21.name", "server_tuning")
        .equals("tools.21.scope", "read")
        .equals("tools.22.name", "apply_server_tuning")
        .equals("tools.22.scope", "admin")
        .equals("tools.23.name", "run_command")
        .equals("tools.23.scope", "deploy")
        .equals("tools.24.name", "create_database")
        .equals("tools.24.scope", "admin")
        .equals("tools.30.name", "get_build")
        .equals("tools.30.scope", "read")
        .equals("tools.31.name", "set_build")
        .equals("tools.31.scope", "admin")
        .equals("tools.5", json!({ "name": "deploy_site", "scope": "deploy", "description": "Deploy a recorded release by its full SHA" }))
        .equals("can_manage", true);

    app.get("/audit")
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Audit/Index")
        .has_count("entries", 20)
        .first("entries", |entry| {
            entry
                .has("id")
                .equals("actor_type", "sokmo")
                .equals("actor_name", "Sokmo")
                .equals("action", "server.provision")
                .equals("target", "sg-prod-2")
                .equals("result", "running")
                .has("created_at")
                .equals("target_type", "server")
                .equals("target_id", sg2.public_id)
                .equals("target_url", format!("/servers/{}", sg2.public_id))
        });

    Ok(())
}

/// `can_manage` (owner or admin) and `can_deploy` (deployer and up) follow the member's role. The
/// environment is readable by every member. GitHub setup is for managers.
#[laravel::test]
async fn the_pages_say_what_the_members_role_allows(app: Application) -> laravel::Result<()> {
    for (role, can_manage, can_deploy) in [
        (TeamRole::Viewer, false, false),
        (TeamRole::Deployer, false, true),
        (TeamRole::Admin, true, true),
    ] {
        let (user, team) = support::member(role).await?;
        let site = Site::factory().recycle(&team).create().await?;
        let deployment = Deployment::factory().recycle(&team).recycle(&site).create().await?;

        app.get(format!("/sites/{}", site.public_id))
            .acting_as(&user)
            .await
            .assert_ok()
            .assert_inertia()
            .equals("can_manage", can_manage)
            .equals("can_deploy", can_deploy);
        app.get(format!("/deployments/{}", deployment.public_id))
            .acting_as(&user)
            .await
            .assert_ok()
            .assert_inertia()
            .equals("can_deploy", can_deploy)
            .missing("can_manage");
        app.get(format!("/servers/{}", support::server_public_id(site.server_id).await?))
            .acting_as(&user)
            .await
            .assert_ok()
            .assert_inertia()
            .equals("can_manage", can_manage)
            .missing("can_deploy");
        app.get("/agents")
            .acting_as(&user)
            .await
            .assert_ok()
            .assert_inertia()
            .equals("can_manage", can_manage)
            .missing("can_deploy");

        let github = app.get("/github").acting_as(&user).await;
        if can_manage {
            github.assert_ok().assert_inertia().equals("can_manage", true);
        } else {
            github.assert_forbidden();
        }
    }

    Ok(())
}

#[laravel::test]
async fn old_settings_addresses_open_the_moved_pages(app: Application) -> laravel::Result<()> {
    let owner = demo_owner(&app).await?;

    for (old, new) in [
        ("/settings/storage", "/storage"),
        ("/settings/github", "/github"),
        ("/settings/notifications", "/notifications"),
        (
            "/settings/github?new_site=true&domain=shop.example.com",
            "/github?new_site=true&domain=shop.example.com",
        ),
    ] {
        app.get(old).acting_as(&owner).await.assert_redirect_to(new);
        app.get(new).acting_as(&owner).await.assert_ok();
    }
    app.get("/settings/storage").await.assert_redirect_to("/login");

    Ok(())
}

#[laravel::test]
async fn the_diary_reads_every_kind_of_entry_as_a_sentence(app: Application) -> laravel::Result<()> {
    use app::models::{ActorType, AuditLog};
    use laravel::model::create;

    let owner = demo_owner(&app).await?;
    app.travel_to("2026-12-19T12:30:00Z".parse::<Timestamp>()?);
    AuditLog::user(&owner, "two_factor.enable", &owner.email, "succeeded", None).await?;
    create!(AuditLog {
        team_id: owner.current_team_id,
        actor_type: ActorType::Agent,
        actor_name: "qa read",
        action: "deploy_site",
        target: "shop.example.com",
        result: "denied",
        meta: json!({ "via": "mcp" }),
    })
    .await?;

    let page = app.get("/").acting_as(&owner).await;
    let diary = page.assert_ok().assert_inertia().page().props["diary"].clone();
    let texts: Vec<&str> = diary
        .as_array()
        .or_abort(500)?
        .iter()
        .filter_map(|entry| entry["text"].as_str())
        .collect();

    assert!(
        texts.contains(&"tried to change shop.example.com over MCP, but its token may only read."),
        "{texts:?}"
    );
    assert!(texts.contains(&"turned on two-factor sign-in."), "{texts:?}");
    assert!(
        texts.iter().all(|text| !text.contains('(')),
        "raw action keys leaked: {texts:?}"
    );

    Ok(())
}

#[laravel::test]
async fn the_php_extensions_have_the_fields_of_the_page(app: Application) -> laravel::Result<()> {
    let owner = demo_owner(&app).await?;
    let mut site = site("shop.example.com").await?;
    update!(site {
        runtime: app::models::Runtime::Php,
        php_version: "8.4",
        binary_name: app::models::PHP_PROGRAM,
    })
    .await?;
    let props = async |tab: &str| {
        let page = app
            .get(format!("/sites/{}/{tab}", site.public_id))
            .acting_as(&owner)
            .await;
        page.assert_ok().assert_inertia().page().props.clone()
    };
    let shown = props("php").await["php_extensions"].clone();
    let keys = |value: &serde_json::Value| value.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    let mut fields = keys(&shown);
    fields.retain(|key| key != "problem");
    fields.sort();
    assert_eq!(fields, ["app", "built_in", "list"]);
    assert_eq!(shown["list"].as_array().unwrap().len(), 55);
    let mut fields = keys(&shown["list"][0]);
    fields.sort();
    assert_eq!(
        fields,
        [
            "about",
            "available",
            "called",
            "everywhere",
            "failing",
            "group",
            "id",
            "kind",
            "modules",
            "name",
            "needed_by",
            "needed_more",
            "needs",
            "note",
            "on",
            "others",
        ]
    );
    // The other pages of the site do not load the list.
    assert!(props("queue").await["php_extensions"].is_null());
    Ok(())
}

#[laravel::test]
async fn no_diary_entry_shows_its_internal_action_name(app: Application) -> laravel::Result<()> {
    use app::http::resources::DiaryEntry;
    use app::models::{ActorType, AuditLog};
    use laravel::model::create;

    let owner = demo_owner(&app).await?;
    let team_id = owner.current_team_id;
    let panel = [
        "agent.configure",
        "agent.update",
        "daemon.restart",
        "notification_channel.create",
        "notification_channel.delete",
        "notification_channel.test",
        "notification_channel.update",
        "server.database_install",
        "server.database_restart",
        "server.delete",
        "server.host_key.pin",
        "server.host_key.reset",
        "server.php_remove",
        "server.postgres_restart",
        "server.reboot_window",
        "server.root_key.add",
        "server.update",
        "site.php",
        "site.php_extensions",
        "site.php_settings",
        "site.queue.flush",
        "site.queue.forget",
        "site.queue.retry",
        "site.update",
        "team.invite",
        "team.invite.cancel",
        "team.join",
        "team.leave",
        "team.remove",
        "team.role",
        "ssh_access.grant",
        "ssh_access.revoke",
        "ssh_key.claim",
        "ssh_key.create",
        "ssh_key.delete",
    ];
    let tools = sokmo_mcp::ToolName::ALL.map(|tool| tool.to_string());
    let mut entries = Vec::new();
    for (actor_type, action) in panel
        .iter()
        .map(|action| (ActorType::User, (*action).to_owned()))
        .chain(tools.map(|tool| (ActorType::Agent, tool)))
    {
        for result in ["succeeded", "failed", "denied"] {
            entries.push(
                create!(AuditLog {
                    team_id,
                    actor_type,
                    actor_name: "Alex",
                    action: &action,
                    target: "shop.example.com",
                    result,
                    meta: json!({}),
                })
                .await?,
            );
        }
    }
    let actions: Vec<String> = entries.iter().map(|entry| entry.action.clone()).collect();
    let diary = DiaryEntry::for_team(team_id, entries, true).await?;
    for (entry, action) in diary.iter().zip(&actions) {
        assert!(!entry.text.contains(action.as_str()), "{action}: {}", entry.text);
    }

    let unknown = create!(AuditLog {
        team_id,
        actor_type: ActorType::Agent,
        actor_name: "Alex",
        action: "site_status",
        target: "site:4",
        result: "failed",
        meta: json!({}),
    })
    .await?;
    let diary = DiaryEntry::for_team(team_id, vec![unknown], true).await?;
    assert_eq!(diary[0].text, "tried to check an unknown site (#4) over MCP.");

    Ok(())
}

#[laravel::test]
async fn the_diary_says_what_happened_to_the_extensions_a_site_already_had(app: Application) -> laravel::Result<()> {
    use app::http::resources::DiaryEntry;
    use app::models::{ActorType, AuditLog};
    use laravel::model::create;

    let team_id = demo_owner(&app).await?.current_team_id;
    let mut entries = Vec::new();
    for (result, meta) in [
        ("done", json!({ "ended": "xdebug" })),
        ("started", json!({ "again": "imagick" })),
        ("failed", json!({ "again": "imagick" })),
        ("done", json!({ "again": "imagick" })),
        ("started", json!({ "longer": "xdebug for 4 hours" })),
        ("done", json!({ "longer": "xdebug" })),
    ] {
        entries.push(
            create!(AuditLog {
                team_id,
                actor_type: ActorType::User,
                actor_name: "Alex",
                action: "site.php_extensions",
                target: "shop",
                result,
                meta,
            })
            .await?,
        );
    }
    let diary = DiaryEntry::for_team(team_id, entries, true).await?;
    let said: Vec<&str> = diary.iter().map(|entry| entry.text.as_str()).collect();
    assert_eq!(
        said,
        [
            "turned off xdebug on shop, because the time was over.",
            "asked to try imagick again on shop.",
            "couldn’t bring imagick back on shop.",
            "brought imagick back on shop.",
            "asked to keep xdebug for 4 hours on shop.",
            "keeps xdebug on shop.",
        ]
    );
    Ok(())
}

#[laravel::test]
async fn deployment_and_site_show_the_saved_diagnosis(app: Application) -> laravel::Result<()> {
    let owner = demo_owner(&app).await?;
    let shop = site("shop.example.com").await?;
    let mut deployment = shop
        .deployments()
        .order_by(Deployment::created_at.desc())
        .first_or_fail()
        .await?;
    let findings = vec![sokmo_engine::Finding {
        message: "The disk is full".into(),
        action: "Free disk space.".into(),
    }];
    laravel::model::update!(deployment {
        cause: "server",
        findings,
        restored_healthy: false
    })
    .await?;
    for (url, key) in [
        (format!("/sites/{}", shop.public_id), "deployments.0"),
        (format!("/deployments/{}", deployment.public_id), "deployment"),
    ] {
        let response = app.get(url).acting_as(&owner).await;
        response
            .assert_ok()
            .assert_inertia()
            .equals(&format!("{key}.cause"), "server")
            .equals(&format!("{key}.findings.0.message"), "The disk is full")
            .equals(&format!("{key}.findings.0.action"), "Free disk space.")
            .equals(&format!("{key}.restored_healthy"), false);
    }
    Ok(())
}

#[laravel::test]
async fn all_site_tabs_hide_secrets_and_remote_credentials(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let runner = support::FakeRemote::new().install(&app);
    let mut site = Site::factory().recycle(&team).create().await?;
    support::seed_secrets(&mut site).await?;
    for tab in [
        "",
        "/deployments",
        "/logs",
        "/environment",
        "/database",
        "/queue",
        "/settings",
    ] {
        let path = format!("/sites/{}{tab}", site.public_id);
        let response = support::assert_page_hides(
            &app,
            &owner,
            &path,
            &[support::SECRET, support::DATABASE_URL, "remote-password"],
        )
        .await;
        response
            .assert_inertia()
            .component("Sites/Show")
            .equals("site.id", site.public_id)
            .equals("database_choice", "server")
            .equals("env_keys.0.key", "API_KEY")
            .equals("env_keys.1.key", "DATABASE_URL");
    }

    let name = site.database_name();
    laravel::model::create!(app::models::SiteDatabase {
        site: &site,
        name: &name,
        username: &name
    })
    .await?;
    runner.on_key(
        "site.database.status",
        sokmo_engine::FakeResponse::ok().stdout(
            json!({
                "version":18,"bytes":2048,"connections":1,"tables":1,
                "largest":[{"name": support::SECRET, "bytes":128}]
            })
            .to_string(),
        ),
    );
    runner.on_key(
        "site.queue.status",
        sokmo_engine::FakeResponse::ok().stdout(
            json!({
                "state":"ready","queues":[],"failed":[{"job_id":"42","queue":"default","name":"SendMail",
                "failed_at":"2026-12-01T00:00:00Z","error":support::DATABASE_URL}]
            })
            .to_string(),
        ),
    );
    let page = app.get(format!("/sites/{}", site.public_id)).acting_as(&owner).await;
    let data = page
        .assert_ok()
        .assert_inertia()
        .reload_only(&["database", "queue_status"])
        .await;
    data.equals("database.facts.largest.0.name", "[redacted]")
        .equals("queue_status.failed.0.error", "[redacted]");
    support::assert_no_secrets(&json!(data.page().props));
    Ok(())
}

#[laravel::test]
async fn every_part_of_a_site_has_an_address(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let (other, _) = support::owner().await?;
    let site = Site::factory().recycle(&team).create().await?;
    let url = format!("/sites/{}", site.public_id);
    app.get(&url)
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("tab", "overview");
    for tab in [
        "deployments",
        "logs",
        "environment",
        "database",
        "backups",
        "queue",
        "settings",
    ] {
        let path = format!("{url}/{tab}");
        app.get(&path)
            .acting_as(&owner)
            .await
            .assert_ok()
            .assert_inertia()
            .component("Sites/Show")
            .equals("tab", tab);
        app.get(&path).acting_as(&other).await.assert_not_found();
        // Links in old mails and messages.
        app.get(format!("{url}?tab={tab}"))
            .acting_as(&owner)
            .await
            .assert_redirect_to(&path);
    }
    for wrong in ["overview", "nope"] {
        app.get(format!("{url}/{wrong}"))
            .acting_as(&owner)
            .await
            .assert_not_found();
        app.get(format!("{url}?tab={wrong}"))
            .acting_as(&owner)
            .await
            .assert_redirect_to(&url);
    }
    app.get(format!("{url}?source=web&tab=logs&line=a%26b"))
        .acting_as(&owner)
        .await
        .assert_redirect_to(format!("{url}/logs?source=web&line=a%26b"));
    app.get(format!("{url}?tab=logs"))
        .acting_as(&other)
        .await
        .assert_not_found();
    Ok(())
}

#[laravel::test]
async fn the_schedule_of_a_site_has_the_fields_of_the_page(app: Application) -> laravel::Result<()> {
    let owner = demo_owner(&app).await?;
    let shop = site("shop.example.com").await?;
    create!(BackupPlan {
        team_id: shop.team_id,
        site_id: shop.id,
        every: BackupEvery::Daily,
        keep_days: 14,
        time_zone: "UTC",
        turned_on_at: Some(laravel::now().timestamp()),
    })
    .await?;
    app.get(format!("/sites/{}/backups", shop.public_id))
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .equals(
            "backups.plan",
            json!({
                "every": "daily", "keep_days": 14, "storage": null, "storage_name": null, "time_zone": "UTC",
                "next_run_at": null, "turned_on_by": null, "state": "pending", "failing": false,
                "failing_because": null, "keeps_old": null
            }),
        );
    Ok(())
}

#[laravel::test]
async fn a_site_says_which_of_its_parts_need_a_look(app: Application) -> laravel::Result<()> {
    let owner = demo_owner(&app).await?;
    let shop = site("shop.example.com").await?;
    let look = async |expected: serde_json::Value| {
        app.get(format!("/sites/{}", shop.public_id))
            .acting_as(&owner)
            .await
            .assert_inertia()
            .equals("site.to_look_at", expected);
    };
    // The demo shop: its last deploy was rolled back.
    look(json!({ "deploy": true, "backup": false, "restore_test": false, "worker": false, "protection": false })).await;

    let id = i64::try_from(shop.id)?;
    laravel::db::query!("UPDATE deployments SET status = 'succeeded' WHERE site_id = {id}")
        .update()
        .await?;
    laravel::db::query!("UPDATE daemons SET status = 'failed' WHERE site_id = {id} AND kind = 'worker'")
        .update()
        .await?;
    look(json!({ "deploy": false, "backup": false, "restore_test": false, "worker": true, "protection": false })).await;
    let mut shop = site("shop.example.com").await?;
    update!(shop {
        protection_needs: Some(ProtectionNeed::Alert)
    })
    .await?;
    look(json!({ "deploy": false, "backup": false, "restore_test": false, "worker": true, "protection": true })).await;
    Ok(())
}
