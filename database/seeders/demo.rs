//! Demo data matching the design mockups: one team, two servers in Singapore, three sites, a deploy
//! that failed its health check and was rolled back, and a deploy made by an agent over MCP.

use std::net::IpAddr;

use laravel::db::seeder;
use laravel::model::{create, joined};
use laravel::prelude::*;
use laravel::time::{Span, ZonedDateTime};
use serde_json::{Value, json};
use sokmo_engine::{DeployOptions, DeployPlan, Release as EngineRelease, ServerTarget};

use crate::actions::deployments::ROLLBACK_IF_FAILED;
use crate::models::{
    AccessToken, ActorType, AuditLog, DaemonKind, DaemonStatus, Deployment, DeploymentStatus, HealthCheck, Membership,
    PROVISION_STEPS, Provider, ProvisionStep, Release, Runtime, Server, ServerStatus, SetupStatus, Site, SiteStatus,
    StepStatus, Team, TeamRole, Trigger, User,
};
use crate::services::ssh_keys;

const SHOP_GOOD: &str = "b7e21d0c7943055e5d14a5213c39f6d7ed7098c7";
const SHOP_BAD: &str = "e19c3f4ca9ece4cb3afa8627c1a8f8485117d67a";
const SHOP_OLD: &str = "a41f9c2e12405d6d4802c56c0575e52f16f9aa06";
const API_CURRENT: &str = "4c9a1e22f7be145ba206a59d52a0c6c56caccb2e";
const API_OLD: &str = "91d3b7a687f0f02f30597154405afffd1549aa70";
const ADMIN_CURRENT: &str = "2f8e6c18573ea6544c07a61893ea9e26bde2e9db";

/// Seed the demo team. Sign in as `asyraf@example.com` with the password `password`.
#[seeder]
pub async fn demo() -> laravel::Result<()> {
    let now = laravel::now();

    let team = create!(Team {
        name: "Personal",
        created_at: now.minus(3.days())
    })
    .await?;
    let owner = create!(User {
        name: "Asyraf",
        email: "asyraf@example.com",
        password: "password",
        email_verified_at: now.minus(3.days()),
        current_team: &team,
        created_at: now.minus(3.days()),
    })
    .await?;
    owner
        .teams()
        .attach((&team, joined!(Membership { role: TeamRole::Owner })))
        .await?;

    let sg1 = create!(Server {
        team: &team,
        name: "sg-prod-1",
        ip_address: IpAddr::from([203, 0, 113, 10]),
        provider: Provider::Digitalocean,
        size_label: "2 GB · 1 vCPU · 50 GB",
        region: Some("sgp1"),
        status: ServerStatus::Ready,
        provision_step: PROVISION_STEPS.len() as i16,
        created_at: now.minus(3.days()),
    })
    .await?;
    let sg2 = create!(Server {
        team: &team,
        name: "sg-prod-2",
        ip_address: IpAddr::from([203, 0, 113, 24]),
        provider: Provider::Digitalocean,
        size_label: "4 GB · 2 vCPU · 80 GB",
        region: Some("sgp1"),
        status: ServerStatus::Provisioning,
        maintenance_claimed: true,
        provision_step: 4,
        created_at: now.minus(6.minutes()),
    })
    .await?;
    for server in [&sg1, &sg2] {
        let keys = ssh_keys::generate(&format!("sokmo@{}", server.name))?;
        laravel::model::update!(Server::query().filter(Server::id.eq(server.id)) {
            ssh_private_key: &keys.private_key,
            ssh_public_key: &keys.public_key,
        })
        .await?;
    }
    laravel::model::update!(Server::query().filter(Server::id.eq(sg1.id)) {
        host_key: "ssh-ed25519 AAAAexample",
        host_key_fingerprint: "SHA256:example",
        host_key_trusted_at: now.minus(3.days()),
    })
    .await?;
    provision_steps(&sg2).await?;

    let shop = site(&team, &sg1, "shop.example.com", Runtime::Rust, "shop", 8001, &now).await?;
    let api = site(&team, &sg1, "api.example.com", Runtime::Go, "api", 8002, &now).await?;
    let admin = site(&team, &sg1, "admin.example.com", Runtime::Rust, "admin", 8003, &now).await?;

    let shop_old = release(&shop, SHOP_OLD, "Show stock levels on product pages", &now, 2.days()).await?;
    let shop_good = release(&shop, SHOP_GOOD, "Add coupon codes at checkout", &now, 5.hours()).await?;
    let shop_bad = release(&shop, SHOP_BAD, "Cache the cart in Redis", &now, 14.minutes()).await?;
    let api_old = release(&api, API_OLD, "Paginate the orders endpoint", &now, 1.days()).await?;
    let api_current = release(
        &api,
        API_CURRENT,
        "Return 404 for unknown order IDs",
        &now,
        47.minutes(),
    )
    .await?;
    let admin_current = release(&admin, ADMIN_CURRENT, "Filter orders by status", &now, 3.hours()).await?;

    deployment(
        &shop,
        &shop_old,
        None,
        Trigger::Push,
        "GitHub",
        Outcome::Succeeded,
        &now,
        2.days(),
    )
    .await?;
    deployment(
        &shop,
        &shop_good,
        Some(&shop_old),
        Trigger::Push,
        "GitHub",
        Outcome::Succeeded,
        &now,
        5.hours(),
    )
    .await?;
    deployment(
        &shop,
        &shop_bad,
        Some(&shop_good),
        Trigger::Push,
        "GitHub",
        Outcome::RolledBack,
        &now,
        14.minutes(),
    )
    .await?;
    deployment(
        &api,
        &api_old,
        None,
        Trigger::Manual,
        "Asyraf",
        Outcome::Succeeded,
        &now,
        1.days(),
    )
    .await?;
    deployment(
        &api,
        &api_current,
        Some(&api_old),
        Trigger::Mcp,
        "Claude Code",
        Outcome::Succeeded,
        &now,
        47.minutes(),
    )
    .await?;
    deployment(
        &admin,
        &admin_current,
        None,
        Trigger::Manual,
        "Asyraf",
        Outcome::Succeeded,
        &now,
        3.hours(),
    )
    .await?;

    let mut shop = shop;
    let mut api = api;
    let mut admin = admin;
    update_current(&mut shop, &shop_good).await?;
    update_current(&mut api, &api_current).await?;
    update_current(&mut admin, &admin_current).await?;

    pulse(&shop, &now, 48, Some(12..=13)).await?;
    pulse(&api, &now, 21, None).await?;
    pulse(&admin, &now, 64, None).await?;

    create!(AccessToken {
        team: &team,
        user: &owner,
        name: "Claude Code",
        scope: crate::models::TokenScope::Deploy,
        token_hash: AccessToken::hash(&laravel::str::random(40)),
        last_used_at: now.minus(47.minutes()),
        created_at: now.minus(2.days()),
    })
    .await?;

    diary(&team, &sg1, &sg2, &now).await
}

async fn site(
    team: &Team,
    server: &Server,
    domain: &str,
    runtime: Runtime,
    binary_name: &str,
    port: i32,
    now: &ZonedDateTime,
) -> laravel::Result<Site> {
    let environment = format!(
        "APP_NAME={binary_name}\nAPP_ENV=production\nAPP_KEY=base64:{key}\nAPP_DEBUG=false\nAPP_URL=https://{domain}\n\
         DATABASE_URL=postgres://{binary_name}:{secret}@127.0.0.1/{binary_name}\nQUEUE_CONNECTION=database\nMAIL_MAILER=log\n",
        key = laravel::str::random(43),
        secret = laravel::str::random(24),
    );

    let site = create!(Site {
        team,
        server,
        name: binary_name,
        slug: binary_name,
        domain,
        repository: format!("acme/{binary_name}"),
        runtime,
        binary_name,
        port,
        status: SiteStatus::Up,
        setup_status: SetupStatus::Ok,
        environment,
        created_at: now.minus(3.days()),
    })
    .await?;

    for kind in DaemonKind::ALL {
        create!(site.daemons() {
            kind,
            unit_name: kind.unit_name(&site.slug),
            status: DaemonStatus::Active,
        })
        .await?;
    }

    create!(crate::models::SiteDatabase {
        site: &site,
        name: binary_name,
        username: binary_name
    })
    .await?;

    Ok(site)
}

/// sg-prod-2 is halfway: four steps done, PostgreSQL installing, two to go.
async fn provision_steps(server: &Server) -> laravel::Result<()> {
    let durations = [1_210, 48_300, 640, 2_100];
    for (position, (key, label)) in (1i16..).zip(PROVISION_STEPS) {
        let (status, output, duration_ms) = match position {
            1..=4 => (
                StepStatus::Ok,
                format!("[ok] {label}\n"),
                Some(durations[usize::try_from(position - 1).unwrap_or_default()]),
            ),
            5 => (
                StepStatus::Running,
                "[info] Adding the PostgreSQL apt repository\n[info] Installing postgresql-18\n".to_owned(),
                None,
            ),
            _ => (StepStatus::Pending, String::new(), None),
        };
        create!(ProvisionStep {
            server_id: server.id,
            position,
            key,
            label,
            command: format!("bash ops/provision/{position:02}-{}.sh", key.replace('_', "-")),
            status,
            output,
            started_at: (status == StepStatus::Running).then(laravel::now),
            duration_ms,
        })
        .await?;
    }

    Ok(())
}

async fn release(site: &Site, sha: &str, message: &str, now: &ZonedDateTime, ago: Span) -> laravel::Result<Release> {
    create!(Release {
        site,
        sha,
        message,
        kept_position: 1i32,
        artifact_size_bytes: 18_400_000,
        path: format!("{}/releases/{sha}", site.base_dir()),
        created_at: now.minus(ago),
    })
    .await
}

enum Outcome {
    Succeeded,
    RolledBack,
}

#[allow(clippy::too_many_arguments)]
async fn deployment(
    site: &Site,
    release: &Release,
    previous: Option<&Release>,
    trigger: Trigger,
    actor: &str,
    outcome: Outcome,
    now: &ZonedDateTime,
    ago: Span,
) -> laravel::Result<Deployment> {
    let started_at = now.minus(ago);
    let durations = [2_140, 38, 910, 12, 1_820, 260, 1_150, 1_640];
    let total: i64 = durations.iter().sum();

    let deployment = create!(Deployment {
        team_id: site.team_id,
        site,
        release,
        previous_release_id: previous.map(|previous| previous.id),
        trigger,
        actor,
        status: match outcome {
            Outcome::Succeeded => DeploymentStatus::Succeeded,
            Outcome::RolledBack => DeploymentStatus::RolledBack,
        },
        started_at: &started_at,
        finished_at: started_at.plus(total.milliseconds()),
        told_at: started_at.plus(total.milliseconds()),
        created_at: &started_at,
    })
    .await?;

    for (index, step) in demo_plan(site, release)?.steps().iter().enumerate() {
        let (status, output) = step_result(site, release, step.key, &outcome);

        create!(deployment.steps() {
            position: index as i16 + 1,
            key: step.key,
            label: step.label,
            command: &step.command,
            status,
            output,
            duration_ms: (status != StepStatus::Skipped).then_some(durations[index] as i32),
        })
        .await?;
    }

    let (action, result) = match outcome {
        Outcome::Succeeded => ("deploy", "succeeded"),
        Outcome::RolledBack => ("deploy", "rolled_back"),
    };
    log(
        site.team_id,
        actor_type(trigger),
        actor,
        "deploy",
        &site.domain,
        "queued",
        meta(release, &deployment),
        &started_at,
    )
    .await?;
    log(
        site.team_id,
        ActorType::Sokmo,
        "Sokmo",
        action,
        &site.domain,
        result,
        meta(release, &deployment),
        &started_at.plus(total.milliseconds()),
    )
    .await?;

    Ok(deployment)
}

/// The engine's plan for a demo deploy, so the seeded steps show the commands a real deploy runs...
fn demo_plan(site: &Site, release: &Release) -> laravel::Result<DeployPlan> {
    let server = ServerTarget {
        host: "203.0.113.10".to_owned(),
        port: 22,
        user: "root".to_owned(),
        key_path: "/var/lib/sokmo/demo-key".into(),
        web_server: Default::default(),
    };
    let release = EngineRelease {
        sha: release.sha.clone(),
        artifact_url: Some(format!(
            "https://api.github.com/repos/{}/actions/artifacts/1/zip",
            site.repository
        )),
        build_id: release.build_id,
        artifact_sha256: None,
    };

    Ok(DeployPlan::new(
        &server,
        site.target()?,
        release,
        DeployOptions::default(),
    )?)
}

fn step_result(site: &Site, release: &Release, key: &str, outcome: &Outcome) -> (StepStatus, String) {
    let health_url = format!("https://{}{}", site.domain, site.health_path);

    match (key, outcome) {
        ("download", _) => (
            StepStatus::Ok,
            format!(
                "Downloaded sokmo-{}.tar.gz (18.4 MB)\nUnpacked into releases/{}",
                release.short_sha(),
                release.short_sha()
            ),
        ),
        ("migrate", _) => (StepStatus::Ok, "Nothing to migrate.".to_owned()),
        ("health_check", Outcome::Succeeded) => (StepStatus::Ok, format!("GET {health_url} answered 200 in 48ms")),
        ("health_check", Outcome::RolledBack) => (
            StepStatus::Failed,
            format!(
                "GET {health_url} answered 500\nGET {health_url} answered 500\nNo 200 from {health_url} within 30 seconds"
            ),
        ),
        (ROLLBACK_IF_FAILED, Outcome::Succeeded) => (StepStatus::Skipped, String::new()),
        (ROLLBACK_IF_FAILED, Outcome::RolledBack) => (
            StepStatus::Ok,
            format!(
                "current is back on the previous release\nRestarted {0}-web and {0}-worker",
                site.slug
            ),
        ),
        _ => (StepStatus::Ok, String::new()),
    }
}

async fn update_current(site: &mut Site, release: &Release) -> laravel::Result<()> {
    laravel::model::update!(site {
        current_release: release
    })
    .await?;

    Ok(())
}

/// Sixty checks a minute apart, and the hours of the three days before. `failing` marks the minutes ago that answered 500...
async fn pulse(
    site: &Site,
    now: &ZonedDateTime,
    base_ms: i32,
    failing: Option<std::ops::RangeInclusive<i64>>,
) -> laravel::Result<()> {
    for minutes_ago in (1..=60_i64).rev() {
        let failed = failing.as_ref().is_some_and(|range| range.contains(&minutes_ago));

        create!(HealthCheck {
            site,
            status_code: if failed { 500 } else { 200 },
            response_ms: if failed {
                31
            } else {
                base_ms + ((minutes_ago * 7) % 23) as i32
            },
            checked_at: now.minus(minutes_ago.minutes()),
        })
        .await?;
    }

    let site_id = i64::try_from(site.id)?;
    let at = now.timestamp();
    laravel::db::query!(
        "INSERT INTO site_answer_hours (site_id, hour, checks, times)
         SELECT {site_id}, date_trunc('hour', at), COUNT(*),
            COALESCE(array_agg(ms::smallint) FILTER (WHERE ms IS NOT NULL), '{{}}')
         FROM (
            SELECT checked_at AS at, CASE WHEN status_code = 200 THEN response_ms END AS ms
            FROM health_checks WHERE site_id = {site_id}
            UNION ALL
            SELECT {at}::timestamp - m * interval '1 minute',
                {base_ms}::int + (m * 7) % 23 + (6 * sin(m / 229.0))::int
                    + CASE WHEN m % 19 = 0 THEN {base_ms}::int ELSE 0 END
            FROM generate_series(61, 4320) m
         ) checks
         GROUP BY date_trunc('hour', at)"
    )
    .statement()
    .await?;

    Ok(())
}

async fn diary(team: &Team, sg1: &Server, sg2: &Server, now: &ZonedDateTime) -> laravel::Result<()> {
    let entries = [
        (
            ActorType::User,
            "Asyraf",
            "server.create",
            sg1.name.as_str(),
            Some(sg1.id),
            "succeeded",
            3.days(),
        ),
        (
            ActorType::Sokmo,
            "Sokmo",
            "server.provision",
            sg1.name.as_str(),
            Some(sg1.id),
            "succeeded",
            3.days(),
        ),
        (
            ActorType::User,
            "Asyraf",
            "site.create",
            "shop.example.com",
            None,
            "succeeded",
            3.days(),
        ),
        (
            ActorType::User,
            "Asyraf",
            "site.create",
            "api.example.com",
            None,
            "succeeded",
            3.days(),
        ),
        (
            ActorType::User,
            "Asyraf",
            "site.create",
            "admin.example.com",
            None,
            "succeeded",
            3.days(),
        ),
        (
            ActorType::User,
            "Asyraf",
            "token.create",
            "Claude Code",
            None,
            "succeeded",
            2.days(),
        ),
        (
            ActorType::User,
            "Asyraf",
            "server.create",
            sg2.name.as_str(),
            Some(sg2.id),
            "succeeded",
            6.minutes(),
        ),
        (
            ActorType::Sokmo,
            "Sokmo",
            "server.provision",
            sg2.name.as_str(),
            Some(sg2.id),
            "running",
            6.minutes(),
        ),
    ];

    for (actor_type, actor_name, action, target, server_id, result, ago) in entries {
        log(
            team.id,
            actor_type,
            actor_name,
            action,
            target,
            result,
            server_id.map(|id| json!({ "server_id": id })),
            &now.minus(ago),
        )
        .await?;
    }

    Ok(())
}

fn actor_type(trigger: Trigger) -> ActorType {
    match trigger {
        Trigger::Push => ActorType::Github,
        Trigger::Mcp => ActorType::Agent,
        Trigger::Manual | Trigger::Unknown => ActorType::User,
    }
}

fn meta(release: &Release, deployment: &Deployment) -> Option<Value> {
    Some(json!({ "sha": release.short_sha(), "deployment_id": deployment.id }))
}

#[allow(clippy::too_many_arguments)]
async fn log(
    team_id: u64,
    actor_type: ActorType,
    actor_name: &str,
    action: &str,
    target: &str,
    result: &str,
    meta: Option<Value>,
    at: &ZonedDateTime,
) -> laravel::Result<()> {
    create!(AuditLog {
        team_id,
        actor_type,
        actor_name,
        action,
        target,
        result,
        meta,
        created_at: at
    })
    .await?;

    Ok(())
}
