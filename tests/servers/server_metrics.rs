use crate::support;

use app::actions::releases;
use app::jobs::{CollectServerMetrics, ServerUpkeep};
use app::models::{
    AuditLog, Daemon, DaemonKind, DaemonStatus, Deployment, DeploymentStatus, Release, Server, ServerMetric,
    ServerStatus, SetupStatus, Site, Team,
};
use app::notifications::{Channel, ChannelKind, ChannelSecrets, Delivery, EventType, Severity};
use app::services::health_report::{Disk, Memory, Reboot, ReportError};
use laravel::http::client::{self, HttpFake};
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::{Dates, Timestamp, ToSpan};
use sokmo_engine::{FakeResponse, FakeRunner};
use std::net::IpAddr;
use std::time::Duration;

const GB: i64 = 1_000_000_000;

/// What `disk.sh` prints for a 50 GB `/` that is `root_percent` full with `root_free` bytes free,
/// and `/home` on the same file system unless `home` gives its own percent and free bytes.
pub(super) fn disk(root_percent: i16, root_free: i64, home: Option<(i16, i64)>) -> String {
    let (home_percent, home_free, same) = match home {
        Some((percent, free)) => (percent, free, 0),
        None => (root_percent, root_free, 1),
    };
    let home_mount = if same == 1 { "/" } else { "/home" };
    format!(
        "schema=1\n\
         root_mount=/\nroot_total_bytes={total}\nroot_used_bytes={root_used}\nroot_free_bytes={root_free}\n\
         root_used_percent={root_percent}\nroot_inodes_total=3276800\nroot_inodes_used=163840\n\
         root_inodes_free=3112960\nroot_inodes_used_percent=5\n\
         home_mount={home_mount}\nhome_total_bytes={total}\nhome_used_bytes={home_used}\nhome_free_bytes={home_free}\n\
         home_used_percent={home_percent}\nhome_inodes_total=3276800\nhome_inodes_used=163840\n\
         home_inodes_free=3112960\nhome_inodes_used_percent=5\nhome_same_fs={same}\n",
        total = 50 * GB,
        root_used = 50 * GB - root_free,
        home_used = 50 * GB - home_free,
    )
}

const MEMORY: &str = "schema=1\nmem_total_bytes=2000000000\nmem_available_bytes=500000000\n\
    mem_used_bytes=1500000000\nmem_used_percent=75\nswap_total_bytes=1000000000\nswap_free_bytes=900000000\n\
    swap_used_bytes=100000000\nswap_used_percent=10\nswappiness=10\nload_1m=1.50\nload_5m=0.75\nload_15m=0.30\ncpus=2\n";

const REBOOT: &str = "schema=1\nreboot_required=1\nreboot_required_packages=linux-image-6.8.0-50-generic,linux-base\n\
    reboot_required_since=1766140000\nkernel_running=6.8.0-49-generic\nupdates_pending=12\n\
    security_updates_pending=3\nservices_need_restart=-1\nuptime_seconds=1209600\n";

/// Answers the health check `key` with `stdout`, one `FakeResponse` line per line.
fn answer(runner: &FakeRunner, key: &str, stdout: &str) {
    let response = stdout.lines().fold(FakeResponse::ok(), FakeResponse::stdout);
    runner.on_key(key, response);
}

pub(super) fn healthy(runner: &FakeRunner, disk_output: &str) {
    answer(runner, "health.disk", disk_output);
    answer(runner, "health.memory", MEMORY);
    answer(runner, "health.reboot_required", REBOOT);
}

async fn metrics(server: &Server) -> laravel::Result<Vec<ServerMetric>> {
    ServerMetric::query()
        .filter(ServerMetric::server_id.eq(server.id))
        .order_by(ServerMetric::id)
        .get()
        .await
}

async fn disk_channel(team: &Team) -> laravel::Result<Channel> {
    let secrets = ChannelSecrets::Slack {
        url: "https://hooks.slack.com/services/T0/B0/disk".to_owned(),
    };
    create!(Channel {
        team_id: team.id,
        kind: ChannelKind::Slack,
        name: "disk",
        target: "hooks.slack.com/…",
        secrets,
        events: vec![EventType::DiskLow],
    })
    .await
}

fn slack_fake() -> HttpFake {
    client::fake()
        .with("https://hooks.slack.com/services/T0/B0/*", "ok")
        .with("*", 500)
}

async fn deliveries(channel: &Channel) -> laravel::Result<Vec<Delivery>> {
    Delivery::query()
        .filter(Delivery::channel_id.eq(channel.id))
        .order_by(Delivery::id)
        .get()
        .await
}

#[laravel::test]
async fn the_three_scripts_run_on_stdin_and_fill_one_snapshot(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    healthy(&runner, &disk(42, 29 * GB, None));
    let server = Server::factory().create().await?;

    app.job(CollectServerMetrics { server: server.clone() })
        .await
        .assert_succeeded();

    queue.assert_pushed_where::<ServerUpkeep>(|job| job.queue() == "maintenance" && job.server_id == server.id);
    assert_eq!(
        runner.keys(),
        ["health.disk", "health.memory", "health.reboot_required"]
    );
    let base = laravel::config().app.base_path.join("ops/provision/health");
    for (command, file) in runner
        .history()
        .iter()
        .zip(["disk.sh", "memory.sh", "reboot-required.sh"])
    {
        assert_eq!(command.script, "exec bash -s\n");
        assert_eq!(
            command.stdin.as_deref(),
            Some(std::fs::read(base.join(file))?.as_slice())
        );
    }

    let stored = metrics(&server).await?;
    assert_eq!(stored.len(), 1);
    let metric = &stored[0];
    assert_eq!(metric.root_used_percent, Some(42));
    assert_eq!(metric.root_free_bytes, Some(29 * GB));
    assert_eq!(metric.root_total_bytes, Some(50 * GB));
    assert_eq!(metric.home_same_fs, Some(true));
    assert_eq!(metric.mem_used_percent, Some(75));
    assert_eq!(metric.swap_used_percent, Some(10));
    assert_eq!(metric.load_1m, Some(1.5));
    assert_eq!(metric.cpus, Some(2));
    assert_eq!(metric.cpu_percent(), Some(75.0));
    assert_eq!(metric.reboot_required, Some(true));
    assert_eq!(
        metric.reboot_required_packages.as_deref(),
        Some("linux-image-6.8.0-50-generic,linux-base")
    );
    assert_eq!(metric.updates_pending, Some(12));
    assert_eq!(metric.security_updates_pending, Some(3));
    assert_eq!(metric.services_need_restart, None, "-1 means unknown");
    assert_eq!(metric.uptime_seconds, Some(1_209_600));
    assert_eq!(metric.errors, None);
    // Agents before 0.14.0 do not say it.
    assert_eq!(Server::find_or_fail(server.id).await?.os_version, None);

    Ok(())
}

#[laravel::test]
async fn a_measurement_tells_which_ubuntu_a_server_runs_and_where_it_stands(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    answer(
        &runner,
        "health.reboot_required",
        &format!("{REBOOT}os_version=26.04\nregion=FSN1-dc14\n"),
    );
    healthy(&runner, &disk(42, 29 * GB, None));
    let server = Server::factory().create().await?;

    app.job(CollectServerMetrics { server: server.clone() })
        .await
        .assert_succeeded();

    let server = Server::find_or_fail(server.id).await?;
    assert_eq!(server.os_version.as_deref(), Some("26.04"));
    assert_eq!(server.region.as_deref(), Some("fsn1-dc14"));

    // Both stay when a later report does not say them, and a cloud's empty word is no place.
    let runner = support::FakeRemote::new().install(&app);
    answer(&runner, "health.reboot_required", &format!("{REBOOT}region=nova\n"));
    healthy(&runner, &disk(42, 29 * GB, None));
    app.job(CollectServerMetrics { server: server.clone() })
        .await
        .assert_succeeded();
    let server = Server::find_or_fail(server.id).await?;
    assert_eq!(server.os_version.as_deref(), Some("26.04"));
    assert_eq!(server.region.as_deref(), Some("fsn1-dc14"));
    Ok(())
}

/// Measures the server once, with `lines` at the end of the report, and gives the server and the
/// addresses the panel tried.
async fn measured(
    app: &Application,
    server: &Server,
    lines: &str,
    answers: Option<bool>,
) -> laravel::Result<(Server, Vec<IpAddr>)> {
    // One measurement every five minutes.
    app.travel(5.minutes());
    let mut remote = support::FakeRemote::new();
    remote.answers = answers;
    let tried = remote.tried.clone();
    let runner = remote.install(app);
    answer(&runner, "health.reboot_required", &format!("{REBOOT}{lines}"));
    healthy(&runner, &disk(42, 29 * GB, None));
    app.job(CollectServerMetrics {
        server: Server::find_or_fail(server.id).await?,
    })
    .await
    .assert_succeeded();
    assert_eq!(runner.keys().len(), 3);
    let tried = tried.lock().unwrap().clone();
    Ok((Server::find_or_fail(server.id).await?, tried))
}

fn ip(address: &str) -> IpAddr {
    address.parse().unwrap()
}

async fn address_entries() -> laravel::Result<Vec<Option<serde_json::Value>>> {
    let entries = AuditLog::query()
        .filter(AuditLog::action.eq("server.address"))
        .order_by(AuditLog::id)
        .get()
        .await?;
    Ok(entries.into_iter().map(|entry| entry.meta).collect())
}

#[laravel::test]
async fn a_measurement_finds_the_second_address_and_tries_it_about_once_a_day(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    assert!(server.ip_address.is_ipv4());
    let both = "public_ipv4=203.0.113.200\npublic_ipv6=2001:db8::10\n";

    let (seen, tried) = measured(&app, &server, both, Some(true)).await?;
    assert_eq!(tried, [ip("2001:db8::10")]);
    assert_eq!(seen.second_ip_address, Some(ip("2001:db8::10")));
    assert_eq!(seen.second_ip_answers, Some(true));
    assert!(seen.second_ip_checked_at.is_some());
    // The address Sokmo connects to is the owner's, whatever the server says.
    assert_eq!(seen.ip_address, server.ip_address);

    // Not again with every measurement, nor when the server gets one more or an old agent says nothing.
    for lines in [
        both,
        "public_ipv6=2001:db8::99,2001:db8::10\n",
        "",
        "public_ipv6=-1\n",
        "public_ipv6=fd00::1\n",
    ] {
        let (seen, tried) = measured(&app, &server, lines, Some(false)).await?;
        assert_eq!(tried, [] as [IpAddr; 0], "{lines}");
        assert_eq!(seen.second_ip_address, Some(ip("2001:db8::10")), "{lines}");
        assert_eq!(seen.second_ip_answers, Some(true), "{lines}");
    }

    // A day later, also with an agent that does not name it. A panel without IPv6 cannot tell.
    app.travel(24.hours());
    let (seen, tried) = measured(&app, &server, "", None).await?;
    assert_eq!(tried.len(), 1);
    assert_eq!(seen.second_ip_answers, None);
    assert!(seen.second_ip_checked_at.is_some());
    assert_eq!(address_entries().await?.len(), 0);

    // A new address is tried at once, and the diary says it.
    let (seen, tried) = measured(&app, &server, "public_ipv6=2001:db8::20\n", Some(false)).await?;
    assert_eq!(tried, [ip("2001:db8::20")]);
    assert_eq!(seen.second_ip_address, Some(ip("2001:db8::20")));
    assert_eq!(seen.second_ip_answers, Some(false));
    let (seen, tried) = measured(&app, &server, "public_ipv6=\n", Some(true)).await?;
    assert!(tried.is_empty());
    assert_eq!(
        (
            seen.second_ip_address,
            seen.second_ip_answers,
            seen.second_ip_checked_at
        ),
        (None, None, None)
    );
    assert_eq!(
        address_entries().await?,
        [
            Some(serde_json::json!({ "server": server.public_id, "from": "2001:db8::10", "to": "2001:db8::20" })),
            Some(serde_json::json!({ "server": server.public_id, "from": "2001:db8::20", "to": null })),
        ]
    );
    app.get("/audit")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("entries.0.actor_name", "Sokmo")
        .equals("entries.0.meta.from", "2001:db8::20")
        .equals("entries.1.meta.to", "2001:db8::20");
    Ok(())
}

#[laravel::test]
async fn behind_ipv6_the_second_address_is_the_public_ipv4_one(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let server = Server::factory()
        .state(|s, _| s.ip_address(ip("2001:db8::1")))
        .create()
        .await?;
    let (seen, _) = measured(&app, &server, "public_ipv4=10.0.0.4\npublic_ipv6=2001:db8::1\n", None).await?;
    assert_eq!(seen.second_ip_address, None);
    let (seen, _) = measured(&app, &server, "public_ipv4=203.0.113.44\n", Some(true)).await?;
    assert_eq!(seen.second_ip_address, Some(ip("203.0.113.44")));
    // Behind NAT the server does not see it itself.
    let (seen, _) = measured(&app, &server, "public_ipv4=\n", Some(true)).await?;
    assert_eq!(seen.second_ip_address, Some(ip("203.0.113.44")));
    Ok(())
}

#[laravel::test]
async fn an_address_edited_during_the_measurement_wins(_app: Application) -> laravel::Result<()> {
    let before = Server::factory().create().await?;
    let mut server = before.clone();
    update!(server {
        ip_address: ip("2001:db8::10")
    })
    .await?;
    let report = Reboot::parse(&format!("{REBOOT}public_ipv6=2001:db8::10")).unwrap();
    app::actions::server_addresses::follow(&before, &report, &support::FakeRemote::new()).await?;
    let server = Server::find_or_fail(server.id).await?;
    assert_eq!(server.ip_address, ip("2001:db8::10"));
    assert_eq!(server.second_ip_address, None);
    Ok(())
}

#[laravel::test]
async fn a_script_that_breaks_the_contract_leaves_only_its_part_empty(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    answer(&runner, "health.disk", &disk(42, 29 * GB, None));
    // A future schema the panel cannot read.
    answer(&runner, "health.memory", &MEMORY.replace("schema=1", "schema=2"));
    runner.on_key(
        "health.reboot_required",
        FakeResponse::exit(2).stderr("[err] /proc/uptime is not readable (this is not Linux)."),
    );
    let server = Server::factory().create().await?;

    app.job(CollectServerMetrics { server: server.clone() })
        .await
        .assert_succeeded();

    let stored = metrics(&server).await?;
    assert_eq!(stored.len(), 1);
    let metric = &stored[0];
    assert_eq!(metric.root_used_percent, Some(42));
    assert_eq!(metric.mem_used_percent, None);
    assert_eq!(metric.load_1m, None);
    assert_eq!(metric.reboot_required, None);
    assert_eq!(
        metric.errors.as_deref(),
        Some(
            "memory.sh: the first line is not schema=1\n\
             reboot-required.sh: exit status 2: [err] /proc/uptime is not readable (this is not Linux)."
        )
    );

    Ok(())
}

#[laravel::test]
async fn nothing_is_stored_when_no_script_reports(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    answer(&runner, "health.disk", "schema=1\nroot_used_percent=abc");
    answer(&runner, "health.memory", "");
    runner.on_key("health.reboot_required", FakeResponse::exit(1));
    let server = Server::factory().create().await?;

    app.job(CollectServerMetrics { server: server.clone() })
        .await
        .assert_succeeded();
    app.assert_database_count("server_metrics", 0).await;

    queue.assert_pushed_times::<ServerUpkeep>(1);
    assert_eq!(Server::find_or_fail(server.id).await?.metrics_failures, 0);
    app.travel(5.minutes());
    support::FakeRemote::new()
        .refusing("ssh: connect to host 203.0.113.10 port 22: Connection timed out")
        .install(&app);
    app.job(CollectServerMetrics { server: server.clone() })
        .await
        .assert_succeeded();
    assert_eq!(Server::find_or_fail(server.id).await?.metrics_failures, 1);
    app.assert_database_count("server_metrics", 0).await;

    Ok(())
}

#[test]
fn malformed_reports_are_refused() {
    let good = disk(42, 29 * GB, None);
    assert!(Disk::parse(&good).is_ok());
    assert!(Memory::parse(MEMORY).is_ok());
    assert!(Reboot::parse(REBOOT).is_ok());

    let cases: [(String, ReportError); 10] = [
        (String::new(), ReportError::Empty),
        (good.replacen("schema=1\n", "", 1), ReportError::Schema),
        (format!("root_mount=/\n{good}"), ReportError::Schema),
        (good.replace("root_mount=/", "root mount=/"), ReportError::Malformed(2)),
        (good.replace("root_mount=/", "ROOT_MOUNT=/"), ReportError::Malformed(2)),
        (
            good.replace("root_mount=/", "[info] checking /"),
            ReportError::Malformed(2),
        ),
        (
            format!("{good}root_used_percent=10\n"),
            ReportError::Repeated("root_used_percent".to_owned()),
        ),
        (
            good.replace("home_same_fs=1\n", ""),
            ReportError::Missing("home_same_fs"),
        ),
        (
            good.replace("root_used_percent=42", "root_used_percent=142"),
            ReportError::Invalid("root_used_percent"),
        ),
        (
            good.replace("root_free_bytes=29000000000", "root_free_bytes=-5"),
            ReportError::Invalid("root_free_bytes"),
        ),
    ];
    for (output, error) in cases {
        assert_eq!(Disk::parse(&output).unwrap_err(), error, "{output:?}");
    }

    assert_eq!(
        Disk::parse(&good.replace("home_same_fs=1", "home_same_fs=yes")).unwrap_err(),
        ReportError::Invalid("home_same_fs")
    );
    assert_eq!(
        Memory::parse(&MEMORY.replace("load_1m=1.50", "load_1m=1,50")).unwrap_err(),
        ReportError::Invalid("load_1m")
    );
    assert_eq!(
        Memory::parse(&MEMORY.replace("cpus=2", "cpus=0")).unwrap_err(),
        ReportError::Invalid("cpus")
    );
    assert_eq!(
        Reboot::parse(&REBOOT.replace("updates_pending=12", "updates_pending=-2")).unwrap_err(),
        ReportError::Invalid("updates_pending")
    );
    assert_eq!(
        Reboot::parse(&REBOOT.replace("kernel_running=6.8.0-49-generic", "kernel_running=6.8\u{1b}[2J")).unwrap_err(),
        ReportError::Invalid("kernel_running")
    );
}

#[test]
fn unknown_keys_are_ignored() {
    let output = format!("{MEMORY}psi_some_avg10=0.00\nnew_key=with = signs\n");

    assert_eq!(Memory::parse(&output), Memory::parse(MEMORY));
}

async fn poll_twice(app: &Application, server: Server, channel: &Channel) -> laravel::Result<()> {
    app.job(CollectServerMetrics { server: server.clone() })
        .await
        .assert_succeeded();
    assert!(deliveries(channel).await?.is_empty());
    app.travel(5.minutes());
    app.job(CollectServerMetrics { server }).await.assert_succeeded();
    Ok(())
}

#[laravel::test]
async fn a_full_disk_alerts_the_team(app: Application) -> laravel::Result<()> {
    let _http = slack_fake();
    let (_, team) = support::owner().await?;
    let channel = disk_channel(&team).await?;
    let server = Server::factory().recycle(&team).create().await?;
    let runner = support::FakeRemote::new().install(&app);
    healthy(&runner, &disk(91, 4 * GB, None));

    poll_twice(&app, server, &channel).await?;

    let sent = deliveries(&channel).await?;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].event, EventType::DiskLow);
    assert!(sent[0].message.text.contains("91% full, with 4.0 GB free"));

    Ok(())
}

#[laravel::test]
async fn little_free_space_alerts_whatever_the_percent(app: Application) -> laravel::Result<()> {
    let _http = slack_fake();
    let (_, team) = support::owner().await?;
    let channel = disk_channel(&team).await?;
    let server = Server::factory().recycle(&team).create().await?;
    let runner = support::FakeRemote::new().install(&app);
    healthy(&runner, &disk(60, GB * 3 / 2, None));

    poll_twice(&app, server, &channel).await?;

    let sent = deliveries(&channel).await?;
    assert_eq!(sent.len(), 1);
    assert!(sent[0].message.text.contains("60% full, with 1.5 GB free"));

    Ok(())
}

#[laravel::test]
async fn a_separate_home_is_checked_too(app: Application) -> laravel::Result<()> {
    let _http = slack_fake();
    let (_, team) = support::owner().await?;
    let channel = disk_channel(&team).await?;
    let server = Server::factory().recycle(&team).create().await?;
    let runner = support::FakeRemote::new().install(&app);
    healthy(&runner, &disk(40, 30 * GB, Some((88, 6 * GB))));

    poll_twice(&app, server, &channel).await?;

    let sent = deliveries(&channel).await?;
    assert_eq!(sent.len(), 1);
    assert!(sent[0].message.text.contains("88% full, with 6.0 GB free"));

    Ok(())
}

#[laravel::test]
async fn a_healthy_disk_stays_quiet(app: Application) -> laravel::Result<()> {
    let _http = slack_fake();
    let (_, team) = support::owner().await?;
    let channel = disk_channel(&team).await?;
    let server = Server::factory().recycle(&team).create().await?;
    let runner = support::FakeRemote::new().install(&app);
    healthy(&runner, &disk(84, 8 * GB, None));

    poll_twice(&app, server, &channel).await?;

    assert!(deliveries(&channel).await?.is_empty());

    Ok(())
}

fn alert_at_95() -> Application {
    app::testing::configure()
        .with_env("SOKMO_DISK_ALERT_PERCENT", "95")
        .create()
}

#[laravel::test(app = alert_at_95)]
async fn the_alert_threshold_comes_from_config(app: Application) -> laravel::Result<()> {
    let _http = slack_fake();
    let (_, team) = support::owner().await?;
    let channel = disk_channel(&team).await?;
    let server = Server::factory().recycle(&team).create().await?;
    let runner = support::FakeRemote::new().install(&app);
    healthy(&runner, &disk(91, 4 * GB, None));

    poll_twice(&app, server, &channel).await?;

    assert!(deliveries(&channel).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn the_schedule_queues_ready_servers_and_prunes_old_snapshots(app: Application) -> laravel::Result<()> {
    let ready = Server::factory().create().await?;
    let provisioning = Server::factory().provisioning(3).create().await?;
    let old = create!(ServerMetric {
        server_id: ready.id,
        captured_at: laravel::now(),
    })
    .await?;
    app.travel(2.days());
    let recent = create!(ServerMetric {
        server_id: ready.id,
        captured_at: laravel::now(),
    })
    .await?;
    app.travel(6.days());
    let queue = queue::fake();

    app::console::collect_server_metrics().await?;

    queue.assert_pushed_where::<CollectServerMetrics>(|job| job.queue() == "background" && job.server.id == ready.id);
    queue.assert_not_pushed_where::<CollectServerMetrics>(|job| job.server.id == provisioning.id);
    app.assert_model_missing(&old).await;
    app.assert_model_exists(&recent).await;

    Ok(())
}

#[laravel::test]
async fn a_server_that_is_no_longer_ready_is_skipped(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    let server = Server::factory().create().await?;
    let mut reset = server.clone();
    laravel::model::update!(reset {
        status: ServerStatus::Failed
    })
    .await?;

    app.job(CollectServerMetrics { server }).await.assert_succeeded();

    assert!(runner.keys().is_empty());

    Ok(())
}

async fn snapshot(server: &Server, root_used_percent: i16) -> laravel::Result<ServerMetric> {
    create!(ServerMetric {
        server_id: server.id,
        captured_at: laravel::now(),
        root_used_percent: Some(root_used_percent),
        root_free_bytes: Some(20 * GB),
        home_same_fs: Some(true),
        mem_used_percent: Some(64i16),
        swap_used_percent: Some(0i16),
        load_1m: Some(0.5),
        cpus: Some(2),
        reboot_required: Some(true),
        reboot_required_packages: Some("linux-base"),
        updates_pending: None::<i32>,
    })
    .await
}

#[laravel::test]
async fn the_server_page_shows_the_latest_snapshot_and_a_day_of_history(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    snapshot(&server, 30).await?;
    app.travel(20.hours());
    snapshot(&server, 40).await?;
    app.travel(5.hours());
    snapshot(&server, 50).await?;

    app.get(format!("/servers/{}", server.public_id))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Servers/Show")
        .equals("metrics.latest.root_used_percent", 50)
        .equals("metrics.latest.disk_used_percent", 50)
        .equals("metrics.latest.mem_used_percent", 64)
        .equals("metrics.latest.cpu_percent", 25.0)
        .equals("reading.cpu_percent", 25.0)
        .equals("reading.mem_used_percent", 64)
        .equals("reading.disk_used_percent", 50)
        .equals("metrics.latest.reboot_required", true)
        .equals("metrics.latest.reboot_required_packages", json!(["linux-base"]))
        .equals("metrics.latest.updates_pending", json!(null))
        .equals("metrics.latest.errors", json!([]))
        .has("metrics.latest.captured_at")
        .has_count("metrics.series", 2)
        .scope("metrics.series.0", |point| {
            point
                .has("captured_at")
                .equals("disk_used_percent", 40)
                .equals("mem_used_percent", 64)
                .equals("swap_used_percent", 0)
                .equals("load_1m", 0.5)
                .equals("cpu_percent", 25.0)
        });

    Ok(())
}

#[laravel::test]
async fn the_seven_days_are_sent_by_the_hour_when_asked_for(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let at = |time: &str| time.parse::<laravel::time::Timestamp>();
    app.travel_to(at("2026-12-20T09:05:00Z")?);
    snapshot(&server, 30).await?;
    app.travel_to(at("2026-12-20T09:59:00Z")?);
    snapshot(&server, 60).await?;
    app.travel_to(at("2026-12-20T15:00:00Z")?);
    snapshot(&server, 40).await?;
    app.travel_to(at("2026-12-20T17:30:00Z")?);

    let response = app.get(format!("/servers/{}", server.public_id)).acting_as(&user).await;
    let page = response.assert_ok().assert_inertia();
    page.missing("metrics_week")
        .equals("metrics.since", "2026-12-20T09:05:00Z")
        .equals("metrics.at", "2026-12-20T17:30:00Z");

    page.reload_only(&["metrics_week"])
        .await
        .equals("metrics_week.from", "2026-12-13T18:00:00Z")
        .equals("metrics_week.since", "2026-12-20T09:05:00Z")
        .has_count("metrics_week.hours", 168)
        // The average and the highest of the hour.
        .equals("metrics_week.hours.159.disk_used_percent", json!([45.0, 60.0]))
        .equals("metrics_week.hours.159.cpu_percent", json!([25.0, 25.0]))
        // The server did not answer from 10:00 to 15:00.
        .equals("metrics_week.hours.160", json!(null))
        .equals("metrics_week.hours.164", json!(null))
        .equals("metrics_week.hours.165.disk_used_percent", json!([40.0, 40.0]))
        .equals("metrics_week.hours.167", json!(null));
    Ok(())
}

#[laravel::test]
async fn a_server_without_snapshots_has_no_metrics_prop(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;

    app.get(format!("/servers/{}", server.public_id))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Servers/Show")
        .missing("metrics")
        .missing("reading");

    Ok(())
}

#[laravel::test]
async fn server_cards_summarise_a_fresh_snapshot_only(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let mut metric = snapshot(&server, 71).await?;
    update!(metric {
        root_used_bytes: Some(30 * GB),
        root_total_bytes: Some(50 * GB),
        home_used_percent: Some(20i16),
        home_used_bytes: Some(2 * GB),
        home_total_bytes: Some(10 * GB),
        mem_used_bytes: Some(GB),
        mem_total_bytes: Some(2 * GB),
    })
    .await?;

    app.get("/")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Overview")
        .has_count("servers", 1)
        .equals("servers.0.cpu_percent", 25.0)
        .equals("servers.0.disk_used_percent", 71)
        .equals("servers.0.mem_used_percent", 64)
        .equals("servers.0.disk_bytes", json!([30 * GB, 50 * GB]))
        .equals("servers.0.mem_bytes", json!([GB, 2 * GB]))
        .equals("servers.0.cpus", 2)
        .equals("servers.0.reboot_required", true)
        .has("servers.0.metrics_at");

    update!(metric {
        home_used_percent: Some(90i16)
    })
    .await?;
    app.get("/servers")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("servers.0.disk_used_percent", 90)
        .equals("servers.0.disk_bytes", json!([2 * GB, 10 * GB]));

    app.travel(21.minutes());

    app.get("/servers")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Servers/Index")
        .has_count("servers", 1)
        .missing("servers.0.cpu_percent")
        .missing("servers.0.disk_used_percent")
        .missing("servers.0.mem_used_percent")
        .missing("servers.0.disk_bytes")
        .missing("servers.0.mem_bytes")
        .missing("servers.0.reboot_required")
        .missing("servers.0.metrics_at")
        // Its page still says since when there are no readings.
        .has("servers.0.marks.measured_at");

    Ok(())
}

#[laravel::test]
async fn a_slow_metrics_connection_is_cancelled_in_seconds(app: Application) -> laravel::Result<()> {
    let mut remote = support::FakeRemote::new();
    remote.connect_delay = Some(Duration::from_secs(45));
    let runner = remote.install(&app);
    let server = Server::factory().create().await?;
    tokio::time::timeout(
        Duration::from_secs(5),
        app.job(CollectServerMetrics { server: server.clone() }),
    )
    .await?
    .assert_succeeded();
    let saved = Server::find_or_fail(server.id).await?;
    assert_eq!(saved.metrics_failures, 1);
    assert!(saved.metrics_error.as_deref().unwrap().contains("timed out"));
    assert!(runner.keys().is_empty());
    Ok(())
}

/// With hundreds of sites, reading them all can take longer than the job may run.
#[laravel::test]
async fn the_upkeep_does_not_wait_for_every_site(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let mut remote = support::FakeRemote::new();
    let _held = remote.pause("site.releases");
    let runner = remote.install(&app);
    healthy(&runner, &disk(42, 29 * GB, None));
    let server = Server::factory().create().await?;
    sites_with_releases(&server, 1).await?;
    let job = app.job(CollectServerMetrics { server }).into_future();
    assert!(
        tokio::time::timeout(Duration::from_secs(2), Box::pin(job))
            .await
            .is_err()
    );
    queue.assert_pushed_times::<ServerUpkeep>(1);
    Ok(())
}

async fn sites_with_releases(server: &Server, count: i32) -> laravel::Result<Vec<Site>> {
    let mut sites = Vec::new();
    for index in 0..count {
        sites.push(deployed(server, 8101 + index).await?.0);
    }
    Ok(sites)
}

/// The sites that each command asked for their releases.
fn asked_for_releases(runner: &FakeRunner, sites: &[Site]) -> Vec<Vec<u64>> {
    let history = runner.history();
    let asked = history.iter().filter(|command| command.key == "site.releases");
    asked
        .map(|command| {
            let of = |site: &&Site| command.script.contains(&format!("echo 'site {}'\n", site.id));
            sites.iter().filter(of).map(|site| site.id).collect()
        })
        .collect()
}

#[laravel::test]
async fn sites_that_do_not_answer_hold_back_no_reading_and_no_other_sites(app: Application) -> laravel::Result<()> {
    let _http = slack_fake();
    let (_, team) = support::owner().await?;
    let channel = disk_channel(&team).await?;
    let server = Server::factory().recycle(&team).create().await?;
    let sites = sites_with_releases(&server, 101).await?;
    let ids: Vec<_> = sites.iter().map(|site| site.id).collect();

    // Each run stands still at a command until its time is over. The second reading sends the alert.
    for readings in 1..=2 {
        let mut remote = support::FakeRemote::new();
        let held = remote.pause("site.releases");
        let runner = remote.install(&app);
        healthy(&runner, &disk(96, 2 * GB, None));
        let job = app.job(CollectServerMetrics { server: server.clone() }).into_future();
        let reached = async {
            tokio::select! {
                () = held.started.notified() => {}
                _ = Box::pin(job) => panic!("the job ended before it asked for releases"),
            }
        };
        let reached = tokio::time::timeout(Duration::from_secs(60), reached).await;
        assert!(reached.is_ok(), "the job never asked for releases");
        assert_eq!(metrics(&server).await?.len(), readings);
        app.travel(5.minutes());
    }
    assert_eq!(deliveries(&channel).await?.len(), 1);

    let runner = support::FakeRemote::new().install(&app);
    healthy(&runner, &disk(96, 2 * GB, None));
    app.job(CollectServerMetrics { server }).await.assert_succeeded();
    let first = [&ids[..49], &ids[100..]].concat();
    let asked = asked_for_releases(&runner, &sites);
    assert_eq!(asked, [first, ids[49..99].to_vec(), ids[99..100].to_vec()]);
    Ok(())
}

#[laravel::test]
async fn one_command_lists_the_releases_of_all_sites_once_an_hour(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let server = Server::factory().create().await?;
    let mut sites = sites_with_releases(&server, 4).await?;
    let ids: Vec<_> = sites.iter().map(|site| site.id).collect();
    // No command can name this one.
    update!(sites[3] {
        health_path: "/api/../up"
    })
    .await?;
    let kept = async |site: &Site| -> laravel::Result<usize> { Ok(releases::kept(site).await?.len()) };
    for site in &sites {
        update!(Release::query().filter(Release::site_id.eq(site.id)) { kept_position: 1 }).await?;
        assert_eq!(kept(site).await?, 1);
    }

    let runner = support::FakeRemote::new().install(&app);
    healthy(&runner, &disk(42, 29 * GB, None));
    // The list of the second site is not whole. The third has nothing left.
    let lists = format!("site {}\nend\nsite {}\nsite {}\nend", ids[0], ids[1], ids[2]);
    answer(&runner, "site.releases", &lists);
    let check = async || {
        app.job(CollectServerMetrics { server: server.clone() })
            .await
            .assert_succeeded();
    };
    check().await;
    assert_eq!(asked_for_releases(&runner, &sites), [ids[..3].to_vec()]);
    let mut left = Vec::new();
    for site in &sites {
        left.push(kept(site).await?);
    }
    assert_eq!(left, [0, 1, 0, 1]);

    app.travel(5.minutes());
    check().await;
    assert_eq!(asked_for_releases(&runner, &sites).len(), 1, "five minutes later");
    // A deploy that could not read its own list does this. While one runs, the list waits.
    releases::read_soon(ids[0]).await;
    let mut run = Deployment::factory()
        .for_(Deployment::site, &sites[0])
        .create()
        .status(DeploymentStatus::Running)
        .await?;
    app.travel(5.minutes());
    check().await;
    assert_eq!(asked_for_releases(&runner, &sites).len(), 1, "a deploy runs");
    update!(run {
        status: DeploymentStatus::Failed
    })
    .await?;
    app.travel(5.minutes());
    check().await;
    assert_eq!(asked_for_releases(&runner, &sites)[1..], [vec![ids[0]]], "asked for");
    app.travel(60.minutes());
    check().await;
    assert_eq!(
        asked_for_releases(&runner, &sites)[2..],
        [ids[..3].to_vec()],
        "an hour later"
    );
    Ok(())
}

/// Thirteen sites that hang use up the time of one command.
#[laravel::test]
async fn a_command_that_ends_early_goes_on_with_the_sites_it_did_not_reach(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let server = Server::factory().create().await?;
    let sites = sites_with_releases(&server, 50).await?;
    let ids: Vec<_> = sites.iter().map(|site| site.id).collect();
    let runner = support::FakeRemote::new().install(&app);
    healthy(&runner, &disk(42, 29 * GB, None));
    let reached = |answer: FakeResponse, id: &u64| answer.stdout(format!("site {id}"));
    runner.on_key("site.releases", ids[..13].iter().fold(FakeResponse::exit(124), reached));
    for _ in 0..2 {
        app.job(CollectServerMetrics { server: server.clone() })
            .await
            .assert_succeeded();
        app.travel(5.minutes());
    }
    let asked = asked_for_releases(&runner, &sites);
    assert_eq!(asked, [ids.clone(), ids[13..].to_vec()]);
    Ok(())
}

#[laravel::test]
async fn one_command_reads_the_units_of_all_sites(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let server = Server::factory().create().await?;
    let sites = sites_with_releases(&server, 3).await?;
    let mut web = Vec::new();
    for (site, status) in sites
        .iter()
        .zip([DaemonStatus::Inactive, DaemonStatus::Active, DaemonStatus::Active])
    {
        web.push(web_daemon(site, status).await?);
    }
    let runner = support::FakeRemote::new().install(&app);
    healthy(&runner, &disk(42, 29 * GB, None));
    let mut lines = Vec::new();
    for (site, state) in sites.iter().zip(["active", "failed", "activating"]) {
        let target = site.target()?;
        let mut units = target.app_units();
        units.push(target.scheduler_timer());
        // The answer for the last site is not whole, so nothing is known about it.
        if state == "activating" {
            units.pop();
        }
        for unit in units {
            lines.push(format!("Id={unit}\nActiveState={state}\n"));
        }
    }
    answer(&runner, "site.units", &lines.join("\n"));
    app.job(CollectServerMetrics { server }).await.assert_succeeded();

    assert!(!runner.keys().contains(&"site.status".to_owned()));
    assert_eq!(runner.keys().iter().filter(|key| *key == "site.units").count(), 1);
    let mut states = Vec::new();
    for daemon in &web {
        states.push(Daemon::find_or_fail(daemon.id).await?.status);
    }
    assert_eq!(
        states,
        [DaemonStatus::Active, DaemonStatus::Failed, DaemonStatus::Active]
    );
    Ok(())
}

#[laravel::test]
async fn a_site_that_the_engine_refuses_hides_no_other_site(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let server = Server::factory().create().await?;
    let mut sites = sites_with_releases(&server, 2).await?;
    update!(sites[0] {
        health_path: "/api/../up"
    })
    .await?;
    assert!(sites[0].target().is_err());
    let web = web_daemon(&sites[1], DaemonStatus::Active).await?;
    let runner = support::FakeRemote::new().install(&app);
    healthy(&runner, &disk(42, 29 * GB, None));
    let target = sites[1].target()?;
    let units = target.app_units().into_iter().chain([target.scheduler_timer()]);
    let lines: Vec<_> = units.map(|unit| format!("Id={unit}\nActiveState=failed\n")).collect();
    answer(&runner, "site.units", &lines.join("\n"));
    app.job(CollectServerMetrics { server }).await.assert_succeeded();
    assert_eq!(Daemon::find_or_fail(web.id).await?.status, DaemonStatus::Failed);
    Ok(())
}

#[laravel::test]
async fn units_that_answer_slowly_leave_time_for_the_releases(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let server = Server::factory().create().await?;
    // Three commands for the units.
    let sites = sites_with_releases(&server, 150).await?;
    let mut remote = support::FakeRemote::new();
    let held = remote.pause("site.units");
    let runner = remote.install(&app);
    healthy(&runner, &disk(42, 29 * GB, None));
    for _ in 0..2 {
        let mut job = Box::pin(app.job(CollectServerMetrics { server: server.clone() }).into_future());
        loop {
            tokio::select! {
                ended = &mut job => {
                    ended.assert_succeeded();
                    break;
                }
                () = held.started.notified() => {
                    app.travel(30.seconds());
                    held.resume.notify_one();
                }
            }
        }
        app.travel(5.minutes());
    }
    assert_eq!(asked_for_releases(&runner, &sites).len(), 6);
    // Two commands fit in a run, and the second run goes on after them.
    let history = runner.history();
    let asked: Vec<_> = history.iter().filter(|command| command.key == "site.units").collect();
    assert_eq!(asked.len(), 4);
    for (command, first) in asked.iter().zip([0, 50, 100, 0]) {
        let unit = sites[first].target()?.web_unit();
        assert!(command.script.contains(&unit), "{first}");
    }
    Ok(())
}

/// The panel saves a new number of workers before the server has it, and asks by that number.
#[laravel::test]
async fn a_site_whose_setup_did_not_end_well_keeps_its_states(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let server = Server::factory().create().await?;
    let mut site = deployed(&server, 8101).await?.0;
    let web = web_daemon(&site, DaemonStatus::Failed).await?;
    for (setup, status) in [
        (SetupStatus::Pending, DaemonStatus::Failed),
        (SetupStatus::Running, DaemonStatus::Failed),
        (SetupStatus::Failed, DaemonStatus::Failed),
        (SetupStatus::Ok, DaemonStatus::Active),
    ] {
        update!(site { setup_status: setup }).await?;
        let runner = support::FakeRemote::new().install(&app);
        healthy(&runner, &disk(42, 29 * GB, None));
        let target = site.target()?;
        let units = target.app_units().into_iter().chain([target.scheduler_timer()]);
        let lines: Vec<_> = units.map(|unit| format!("Id={unit}\nActiveState=active\n")).collect();
        answer(&runner, "site.units", &lines.join("\n"));
        app.job(CollectServerMetrics { server: server.clone() })
            .await
            .assert_succeeded();
        assert_eq!(Daemon::find_or_fail(web.id).await?.status, status, "{setup:?}");
        app.travel(5.minutes());
    }
    Ok(())
}

#[laravel::test]
async fn a_site_that_the_engine_refuses_hides_no_stopped_scheduler(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let channel = scheduler_channel(&server).await?;
    let mut refused = deployed(&server, 8101).await?.0;
    update!(refused {
        health_path: "/api/../up"
    })
    .await?;
    let (site, timer) = deployed(&server, 8102).await?;
    poll_schedulers(&app, &server, &scheduler(&site, "@9400", "@100")).await;
    poll_schedulers(&app, &server, &scheduler(&site, "@9100", "@100")).await;
    assert!(Daemon::find_or_fail(timer.id).await?.stopped_at.is_some());
    assert_eq!(deliveries(&channel).await?.len(), 1);
    Ok(())
}

async fn web_daemon(site: &Site, status: DaemonStatus) -> laravel::Result<Daemon> {
    create!(site.daemons() {
        kind: DaemonKind::Web,
        unit_name: DaemonKind::Web.unit_name(&site.slug),
        status,
    })
    .await
}

#[laravel::test]
async fn failed_ssh_polls_back_off_until_a_successful_connection(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let first = "2026-12-22T01:00:00Z".parse::<Timestamp>()?;
    app.travel_to(first);
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("health.disk", FakeResponse::exit(255).stderr("Connection refused"));
    let poll = || CollectServerMetrics { server: server.clone() };
    for (index, minutes) in [1, 2, 5, 5, 5, 5].into_iter().enumerate() {
        Box::pin(app.job(poll()).into_future()).await.assert_succeeded();
        let saved = Server::find_or_fail(server.id).await?;
        assert_eq!(saved.metrics_failures, index as i32 + 1);
        assert_eq!(saved.unreachable_since(), (index > 0).then_some(first));
        assert_eq!(saved.metrics_error.as_deref(), Some("Connection refused"));
        assert_eq!(
            saved.next_metrics_at,
            Some(laravel::now().plus(minutes.minutes()).timestamp())
        );

        app.travel((minutes * 60 - 1).seconds());
        let queue = queue::fake();
        Box::pin(app::console::collect_server_metrics()).await?;
        queue.assert_nothing_pushed();
        // Already queued copies also recheck the deadline.
        Box::pin(app.job(poll()).into_future()).await.assert_succeeded();
        assert_eq!(runner.keys(), vec!["health.disk"; index + 1]);
        app.travel(1.second());
        Box::pin(app::console::collect_server_metrics()).await?;
        queue.assert_pushed_times::<CollectServerMetrics>(1);
    }
    for (path, key) in [
        ("/servers".to_owned(), "servers.0"),
        (format!("/servers/{}", server.public_id), "server"),
    ] {
        app.get(path)
            .acting_as(&owner)
            .await
            .assert_ok()
            .assert_inertia()
            .equals(&format!("{key}.unreachable_since"), json!(first))
            .equals(&format!("{key}.metrics_error"), "Connection refused");
    }
    let runner = support::FakeRemote::new().install(&app);
    healthy(&runner, &disk(42, 29 * GB, None));
    Box::pin(app.job(poll()).into_future()).await.assert_succeeded();
    let saved = Server::find_or_fail(server.id).await?;
    assert_eq!(saved.metrics_failures, 0);
    assert_eq!(saved.metrics_error, None);
    assert_eq!(saved.unreachable_since(), None);
    // The team was told that it is down, so it is asked every minute until it is sure that the server stays.
    assert_eq!(saved.metrics_failed_at, Some(first));
    for minutes in [1, 1, 1, 5] {
        let saved = Server::find_or_fail(server.id).await?;
        assert_eq!(
            saved.next_metrics_at,
            Some(laravel::now().plus(minutes.minutes()).timestamp())
        );
        app.travel(minutes.minutes());
        Box::pin(app.job(poll()).into_future()).await.assert_succeeded();
    }
    assert_eq!(Server::find_or_fail(server.id).await?.metrics_failed_at, None);
    Ok(())
}

async fn deployed(server: &Server, port: i32) -> laravel::Result<(Site, Daemon)> {
    let mut site = Site::factory()
        .for_(Site::server, server)
        .create()
        .team_id(server.team_id)
        .port(port)
        .setup_status(SetupStatus::Ok)
        .await?;
    let release = Release::factory().for_(Release::site, &site).create().await?;
    update!(site {
        current_release: &release
    })
    .await?;
    let daemon = create!(site.daemons() {
        kind: DaemonKind::Scheduler,
        unit_name: DaemonKind::Scheduler.unit_name(&site.slug),
    })
    .await?;
    Ok((site, daemon))
}

async fn scheduler_channel(server: &Server) -> laravel::Result<Channel> {
    let address = "alerts@example.com";
    let secrets = ChannelSecrets::Email {
        address: address.into(),
    };
    create!(Channel {
        team_id: server.team_id,
        kind: ChannelKind::Email,
        name: "Schedulers",
        target: address,
        secrets,
        events: vec![EventType::SchedulerStopped],
    })
    .await
}

fn scheduler(site: &Site, start: &str, entered: &str) -> String {
    let slug = &site.slug;
    format!(
        "Id={slug}-scheduler.service\nLoadState=loaded\nActiveState=inactive\nActiveEnterTimestamp=\n\
         Result=success\nExecMainStartTimestamp={start}\nExecMainStatus=0\n\n\
         Id={slug}-scheduler.timer\nLoadState=loaded\nActiveState=active\nActiveEnterTimestamp={entered}"
    )
}

async fn poll_schedulers(app: &Application, server: &Server, units: &str) -> FakeRunner {
    app.travel(5.minutes());
    let runner = support::FakeRemote::new().install(app);
    healthy(&runner, &disk(42, 29 * GB, None));
    answer(&runner, "site.status", "active\nactive\nactive");
    answer(&runner, "site.schedulers", &format!("10000\n{units}"));
    app.job(CollectServerMetrics { server: server.clone() })
        .await
        .assert_succeeded();
    runner
}

#[laravel::test]
async fn one_command_checks_only_deployed_sites_and_uses_the_servers_clock(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let server = Server::factory().create().await?;
    let (first, first_timer) = deployed(&server, 8101).await?;
    let (second, second_timer) = deployed(&server, 8102).await?;
    let (mut removing, _) = deployed(&server, 8103).await?;
    update!(removing {
        removing_at: laravel::now()
    })
    .await?;
    let (mut pending, _) = deployed(&server, 8104).await?;
    update!(pending {
        setup_status: SetupStatus::Pending
    })
    .await?;
    let waiting = Site::factory()
        .for_(Site::server, &server)
        .create()
        .team_id(server.team_id)
        .port(8105)
        .setup_status(SetupStatus::Ok)
        .await?;

    let units = format!(
        "{}\n\n{}",
        scheduler(&second, "@9990", "@100"),
        scheduler(&first, "@9950", "@100")
    );
    let runner = poll_schedulers(&app, &server, &units).await;
    let history = runner.history();
    let commands: Vec<_> = history.iter().filter(|c| c.key == "site.schedulers").collect();
    assert_eq!(commands.len(), 1);
    let command = commands[0];
    assert_eq!(command.timeout, Duration::from_secs(30));
    assert!(command.script.starts_with("date +%s"));
    assert!(command.script.contains("systemctl show --timestamp=unix"));
    for site in [&first, &second] {
        assert!(command.script.contains(&format!("'{}-scheduler.service'", site.slug)));
        assert!(command.script.contains(&format!("'{}-scheduler.timer'", site.slug)));
    }
    for site in [&waiting, &removing, &pending] {
        assert!(!command.script.contains(&format!("'{}-scheduler.", site.slug)));
    }

    let now = laravel::now();
    for (timer, age) in [(first_timer, 50), (second_timer, 10)] {
        let saved = Daemon::find_or_fail(timer.id).await?;
        assert_eq!(saved.last_run_at, Some(now.minus(age.seconds()).timestamp()));
        assert_eq!(saved.last_run_failed, Some(false));
        assert_eq!(saved.checked_at, Some(now.timestamp()));
        assert_eq!(saved.silent_checks, 0);
        assert_eq!(saved.stopped_at, None);
    }
    Ok(())
}

#[laravel::test]
async fn failed_runs_long_runs_and_reboots_keep_the_scheduler_healthy(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let _queue = queue::fake();
    let server = Server::factory().create().await?;
    let channel = scheduler_channel(&server).await?;
    let (site, timer) = deployed(&server, 8101).await?;
    let failed = scheduler(&site, "@9990", "@100")
        .replace("Result=success", "Result=exit-code")
        .replace("Status=0", "Status=1");
    poll_schedulers(&app, &server, &failed).await;
    let saved = Daemon::find_or_fail(timer.id).await?;
    assert_eq!(saved.last_run_failed, Some(true));
    assert_eq!(saved.silent_checks, 0);
    let reboot = scheduler(&site, "", "@9995");
    poll_schedulers(&app, &server, &reboot).await;
    let after_reboot = Daemon::find_or_fail(timer.id).await?;
    assert_eq!(after_reboot.last_run_at, saved.last_run_at);
    assert_eq!(after_reboot.last_run_failed, Some(true));
    assert_eq!(after_reboot.checked_at, Some(laravel::now().timestamp()));
    assert_eq!(after_reboot.silent_checks, 0);

    let running = scheduler(&site, "@9520", "@100").replace("inactive", "activating");
    poll_schedulers(&app, &server, &running).await;
    let saved = Daemon::find_or_fail(timer.id).await?;
    assert_eq!(saved.last_run_at, Some(laravel::now().minus(8.minutes()).timestamp()));
    assert_eq!(saved.last_run_failed, Some(true));
    assert_eq!(saved.silent_checks, 0);
    assert!(deliveries(&channel).await?.is_empty());
    Ok(())
}

#[laravel::test]
async fn two_silent_checks_open_one_incident_and_recovery_closes_it_once(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let channel = scheduler_channel(&server).await?;
    let (site, timer) = deployed(&server, 8101).await?;
    let silent = scheduler(&site, "@9400", "@100");
    poll_schedulers(&app, &server, &silent).await;
    let first = Daemon::find_or_fail(timer.id).await?;
    assert_eq!(first.silent_checks, 1);
    assert_eq!(first.stopped_at, None);
    assert!(deliveries(&channel).await?.is_empty());

    poll_schedulers(&app, &server, &scheduler(&site, "@9100", "@100")).await;
    let stopped = Daemon::find_or_fail(timer.id).await?;
    assert_eq!(stopped.silent_checks, 2);
    assert_eq!(stopped.stopped_at, Some(laravel::now().timestamp()));
    let notices = deliveries(&channel).await?;
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].event, EventType::SchedulerStopped);
    let alert = &notices[0].message;
    assert_eq!(alert.severity, Severity::Warning);
    assert!(alert.text.contains("Scheduled tasks are not running"));
    assert!(alert.text.contains("last run was on"));
    assert!(alert.text.contains("The scheduler log can show why"));
    assert!(
        alert
            .url
            .as_deref()
            .unwrap()
            .ends_with(&format!("/sites/{}/logs?source=scheduler", site.public_id))
    );

    poll_schedulers(&app, &server, &scheduler(&site, "", "")).await;
    let still = Daemon::find_or_fail(timer.id).await?;
    assert_eq!(still.silent_checks, 3);
    assert_eq!(still.stopped_at, stopped.stopped_at);
    assert_eq!(deliveries(&channel).await?.len(), 1);

    // A restarted timer that has not run yet does not end the incident.
    poll_schedulers(&app, &server, &scheduler(&site, "", "@9995")).await;
    let still = Daemon::find_or_fail(timer.id).await?;
    assert_eq!(still.stopped_at, stopped.stopped_at);
    assert_eq!(deliveries(&channel).await?.len(), 1);

    app.get(format!("/sites/{}", site.public_id))
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Sites/Show")
        .equals("daemons.0.kind", "scheduler")
        .equals("daemons.0.last_run_at", first.last_run_at.unwrap().to_string())
        .equals("daemons.0.last_run_failed", false)
        .equals("daemons.0.checked_at", still.checked_at.unwrap().to_string())
        .equals("daemons.0.stopped_at", stopped.stopped_at.unwrap().to_string());

    for _ in 0..2 {
        poll_schedulers(&app, &server, &scheduler(&site, "@9995", "@100")).await;
        let saved = Daemon::find_or_fail(timer.id).await?;
        assert_eq!(saved.silent_checks, 0);
        assert_eq!(saved.stopped_at, None);
        let notices = deliveries(&channel).await?;
        assert_eq!(notices.len(), 2);
        assert_eq!(notices[1].event, EventType::SchedulerStopped);
        assert_eq!(notices[1].message.severity, Severity::Success);
        assert!(notices[1].message.text.contains("running again"));
    }
    Ok(())
}

#[laravel::test]
async fn a_bad_report_or_unreachable_server_changes_no_heartbeat(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let server = Server::factory().create().await?;
    let channel = scheduler_channel(&server).await?;
    let (first, timer) = deployed(&server, 8101).await?;
    let (second, other) = deployed(&server, 8102).await?;
    let silent = scheduler(&first, "", "");
    let reports = format!("{silent}\n\n{}", scheduler(&second, "@9990", "@100"));
    poll_schedulers(&app, &server, &reports).await;
    let before = Daemon::find_or_fail(timer.id).await?;
    assert_eq!(before.silent_checks, 1);
    let other_before = Daemon::find_or_fail(other.id).await?;
    poll_schedulers(&app, &server, &reports.replace("@9990", "@bad")).await;
    assert_eq!(metrics(&server).await?.len(), 2);
    app.travel(5.minutes());
    let runner = support::FakeRemote::new().install(&app);
    healthy(&runner, &disk(42, 29 * GB, None));
    runner.on_key("site.status", FakeResponse::exit(124));
    runner.on_key(
        "site.schedulers",
        FakeResponse::exit(124).stdout(format!("10000\n{reports}")),
    );
    app.job(CollectServerMetrics { server: server.clone() })
        .await
        .assert_succeeded();
    assert_eq!(metrics(&server).await?.len(), 3);
    app.travel(5.minutes());
    support::FakeRemote::new().refusing("connection refused").install(&app);
    app.job(CollectServerMetrics { server: server.clone() })
        .await
        .assert_succeeded();

    for previous in [before, other_before] {
        let saved = Daemon::find_or_fail(previous.id).await?;
        assert_eq!(saved.status, previous.status);
        assert_eq!(saved.checked_at, previous.checked_at);
        assert_eq!(saved.last_run_at, previous.last_run_at);
        assert_eq!(saved.last_run_failed, previous.last_run_failed);
        assert_eq!(saved.silent_checks, previous.silent_checks);
        assert_eq!(saved.stopped_at, None);
    }
    assert!(deliveries(&channel).await?.is_empty());
    Ok(())
}

#[laravel::test]
async fn upkeep_needs_a_remote_reply_and_only_one_copy_per_server(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let server = Server::factory().create().await?;
    let poll = || CollectServerMetrics { server: server.clone() };
    support::FakeRemote::new().refusing("connection refused").install(&app);
    app.job(poll()).await.assert_succeeded();
    queue.assert_nothing_pushed();

    app.travel(5.minutes());
    let runner = support::FakeRemote::new().install(&app);
    runner.on_key("health.disk", FakeResponse::exit(255));
    app.job(poll()).await.assert_succeeded();
    queue.assert_nothing_pushed();

    app.travel(5.minutes());
    let runner = support::FakeRemote::new().install(&app);
    runner.on(
        |_| true,
        FakeResponse {
            output: Vec::new(),
            code: None,
        },
    );
    app.job(poll()).await.assert_succeeded();
    queue.assert_nothing_pushed();

    let runner = support::FakeRemote::new().install(&app);
    healthy(&runner, &disk(42, 29 * GB, None));
    for _ in 0..2 {
        app.travel(5.minutes());
        app.job(poll()).await.assert_succeeded();
    }
    assert_eq!(metrics(&server).await?.len(), 2);
    queue.assert_pushed_times::<ServerUpkeep>(1);
    let other = Server::factory().create().await?;
    app.job(CollectServerMetrics { server: other }).await.assert_succeeded();
    queue.assert_pushed_times::<ServerUpkeep>(2);
    Ok(())
}

/// The queue can lose the end of a job, and its lock with it.
#[laravel::test]
async fn a_lock_that_was_left_behind_ends_after_the_job_would_have(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let site = Site::factory().create().await?;
    let upkeep = || ServerUpkeep {
        server_id: site.server_id,
    };
    let favicon = || app::jobs::FetchFavicon { site_id: site.id };
    assert!(upkeep().dispatch().await?.is_some() && favicon().dispatch().await?.is_some());

    app.travel(14.minutes());
    assert!(favicon().dispatch().await?.is_none());
    app.travel(2.minutes());
    assert!(favicon().dispatch().await?.is_some());
    // Three hours behind a server setup, and its own 55 minutes.
    app.travel(219.minutes());
    assert!(upkeep().dispatch().await?.is_none());
    app.travel(6.minutes());
    assert!(upkeep().dispatch().await?.is_some());
    Ok(())
}

#[path = "../../database/migrations/2026_12_23_000440_end_locks_without_an_end.rs"]
mod end_locks;

#[laravel::test]
async fn an_upgrade_removes_only_the_locks_that_never_end(_app: Application) -> laravel::Result<()> {
    use laravel::db;
    use laravel::time::Timestamp;

    let now = laravel::now().timestamp();
    for (key, ends) in [
        ("sokmo_cache_laravel:unique:14:servers.upkeep:7", Timestamp::MAX),
        (
            "sokmo_cache_laravel:unique:14:servers.upkeep:8",
            now + std::time::Duration::from_secs(14_400),
        ),
        ("sokmo_cache_deploy:7", Timestamp::MAX),
    ] {
        db::query!("INSERT INTO cache_locks (key, owner, expiration) VALUES ({key}, 'worker', {ends})")
            .statement()
            .await?;
    }

    db::transaction(async |tx| end_locks::migrate(tx).await).await?;

    let left: Vec<String> = db::table("cache_locks").order_by("key").pluck("key").await?;
    assert_eq!(
        left,
        ["sokmo_cache_deploy:7", "sokmo_cache_laravel:unique:14:servers.upkeep:8"]
    );
    Ok(())
}

#[laravel::test(app = support::unavailable_queue)]
async fn a_failed_upkeep_dispatch_keeps_the_snapshot(app: Application) -> laravel::Result<()> {
    let runner = support::FakeRemote::new().install(&app);
    healthy(&runner, &disk(42, 29 * GB, None));
    let server = Server::factory().create().await?;
    app.job(CollectServerMetrics { server: server.clone() })
        .await
        .assert_succeeded();
    assert_eq!(metrics(&server).await?[0].root_used_percent, Some(42));
    Ok(())
}

#[laravel::test]
async fn upkeep_skips_reset_and_deleted_servers(app: Application) -> laravel::Result<()> {
    let remote = support::FakeRemote::new();
    let connections = remote.connections.clone();
    remote.install(&app);
    let mut server = Server::factory().create().await?;
    let server_id = server.id;
    update!(server {
        status: ServerStatus::Waiting
    })
    .await?;
    app.job(ServerUpkeep { server_id }).await.assert_succeeded();
    server.delete().await?;
    app.job(ServerUpkeep { server_id }).await.assert_succeeded();
    assert_eq!(connections.load(std::sync::atomic::Ordering::Relaxed), 0);
    Ok(())
}

#[laravel::test]
async fn upkeep_rechecks_the_agent_for_pending_keys_and_continues_after_a_failed_write(
    app: Application,
) -> laravel::Result<()> {
    use std::sync::atomic::{AtomicBool, Ordering};

    let queue = queue::fake();
    let remote = support::FakeRemote::new();
    let connections = remote.connections.clone();
    let runner = remote.install(&app);
    let mut server = Server::factory().create().await?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: "fake key"
    })
    .await?;
    let (mut first, _) = deployed(&server, 8101).await?;
    let (mut second, _) = deployed(&server, 8102).await?;
    update!(first { ssh_keys_version: 1 }).await?;
    update!(second { ssh_keys_version: 1 }).await?;
    healthy(&runner, &disk(42, 29 * GB, None));

    app.job(CollectServerMetrics { server: server.clone() })
        .await
        .assert_succeeded();
    queue.assert_pushed_times::<ServerUpkeep>(1);
    assert_eq!(connections.load(Ordering::Relaxed), 1);
    assert!(
        !runner
            .keys()
            .iter()
            .any(|key| key.starts_with("agent.") || key == "site.keys")
    );

    let failed = AtomicBool::new(false);
    runner.on(
        move |cmd| cmd.key == "agent.version" && !failed.swap(true, Ordering::Relaxed),
        FakeResponse::exit(1),
    );
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.10.0 protocol 1 configured"),
    );
    runner.on_script(
        &format!("site keys {}", first.id),
        FakeResponse::exit(1).stderr("write failed"),
    );
    app.job(ServerUpkeep { server_id: server.id }).await.assert_succeeded();

    assert_eq!(connections.load(Ordering::Relaxed), 2);
    assert!(runner.keys().ends_with(&[
        "agent.version".into(),
        "site.app_key".into(),
        "site.app_key".into(),
        "agent.version".into(),
        "site.keys".into(),
        "site.keys".into()
    ]));
    let first = Site::find_or_fail(first.id).await?;
    assert_eq!(first.ssh_keys_synced_version, 0);
    assert!(first.ssh_keys_error.unwrap().contains("write failed"));
    assert_eq!(Site::find_or_fail(second.id).await?.ssh_keys_synced_version, 1);
    Ok(())
}

#[laravel::test]
async fn only_managers_on_this_team_can_save_valid_limits(app: Application) -> laravel::Result<()> {
    use app::models::TeamRole;
    let (owner, team) = support::owner().await?;
    let server = Server::factory().recycle(&team).create().await?;
    let url = format!("/servers/{}/metric-limits", server.public_id);
    let valid = json!({"cpu": 80, "memory": 0, "disk": 100});
    app.put(&url).await.assert_redirect_to("/login");
    let (other, _) = support::owner().await?;
    app.put(&url)
        .acting_as(&other)
        .json(valid.clone())
        .await
        .assert_not_found();
    for role in [TeamRole::Viewer, TeamRole::Deployer] {
        let (user, team) = support::member(role).await?;
        let theirs = Server::factory().recycle(&team).create().await?;
        app.put(format!("/servers/{}/metric-limits", theirs.public_id))
            .acting_as(&user)
            .json(valid.clone())
            .await
            .assert_forbidden();
    }
    for (body, field) in [
        (json!({"cpu":101,"memory":90,"disk":85}), "cpu"),
        (json!({"cpu":90,"memory":-1,"disk":85}), "memory"),
        (json!({"cpu":90,"memory":90,"disk":10.5}), "disk"),
        (json!({"cpu":90,"disk":85}), "memory"),
        (json!({"cpu":90,"memory":90,"disk":9}), "disk"),
    ] {
        app.put(&url)
            .acting_as(&owner)
            .json(body)
            .await
            .assert_invalid(&[field]);
    }
    app.get(format!("/servers/{}", server.public_id))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("metric_limits", json!({"cpu":90,"memory":90,"disk":85}));
    app.put(&url)
        .acting_as(&owner)
        .json(valid.clone())
        .await
        .assert_redirect();
    app.get(format!("/servers/{}", server.public_id))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("metric_limits", valid);
    Ok(())
}

#[laravel::test]
async fn metrics_skip_an_unknown_runtime(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let server = Server::factory().create().await?;
    let (future, left) = deployed(&server, 8101).await?;
    let (known, checked) = deployed(&server, 8102).await?;
    let id = future.id.cast_signed();
    laravel::db::query!("UPDATE sites SET runtime = 'future' WHERE id = {id}")
        .update()
        .await?;

    poll_schedulers(&app, &server, &scheduler(&known, "@9950", "@100")).await;
    queue.assert_pushed_times::<ServerUpkeep>(1);
    assert!(Daemon::find_or_fail(checked.id).await?.checked_at.is_some());
    assert!(Daemon::find_or_fail(left.id).await?.checked_at.is_none());
    Ok(())
}
