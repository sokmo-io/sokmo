//! A panel that goes on with an older copy of its database. What was unfinished in the copy ended long ago, so
//! the panel must not go on with it, and must not reach a server or a bucket for it.

use crate::support;

use crate::support::FakeRemote;
use crate::support::backups::{World, job, server};
use crate::support::s3::local_storage;
use app::actions::{
    backup_retention, builds, database_passwords, droplets, missed_builds, panel_copies, protection_sums,
    server_agents, server_changes, server_pairs, server_visitors, site_keys, tuning,
};
use app::console;
use app::jobs::{CheckLiveRelease, SetUpSite};
use app::models::{
    AuditLog, BackupRestore, BackupStatus, BackupTrigger, BuildState, Deployment, DeploymentStatus, DeploymentStep,
    DomainChangeState, DomainRole, Droplet, DropletState, GitHubDelivery, NextPush, OwedNotice, PairState, PanelCopy,
    PanelCopyPlan, PanelUpdate, PanelUpdateStatus, PasswordChangeState, PendingBuild, PhpChangeState, PhpLeftover,
    ProgramState, ProtectionMode, ProvisionStep, Release, RestorePurpose, RestoreStatus, Server, ServerChange,
    ServerComposer, ServerDatabase, ServerPair, ServerStatus, ServerTuning, ServerTuningSite, SetupStatus, Site,
    SiteBuild, SiteDomainChange, SitePasswordChange, SitePhpChange, SiteStatus, StepStatus, Trigger, TunedState,
    TuningDirection, TuningState, VisitorAnswer, VisitorChoice, VisitorQuestion,
};
use app::notifications::{Channel, ChannelKind, ChannelSecrets, Delivery, EventType, Message, Notice, Severity};
use app::services::remote::Remote as _;
use laravel::crypt::Encrypter;
use laravel::db::Json;
use laravel::model::{create, update};
use laravel::testing::TestCommandResult;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

const LOST: &str = "Sokmo went back to an older copy of itself";

/// What `ops/restore.sh` runs before anything of the panel starts.
async fn after_restore(app: &Application) -> TestCommandResult {
    let result = app.command("sokmo:after-restore").await;
    result.assert_successful();
    result
}

async fn another_site(world: &World) -> laravel::Result<Site> {
    support::backups::site(&world.team).await
}

/// Everything that goes on with unfinished work by itself, as the schedule runs it.
async fn a_minute() -> laravel::Result<()> {
    Box::pin(console::recover_lost_runs()).await?;
    Box::pin(builds::finish_pending()).await?;
    Box::pin(app::actions::backups::move_along(&Default::default())).await?;
    Box::pin(panel_copies::move_along()).await?;
    Box::pin(panel_copies::tidy(&Default::default())).await?;
    Box::pin(console::move_restores_along()).await?;
    Box::pin(console::move_php_changes_along()).await?;
    Box::pin(console::move_builds_along()).await?;
    Box::pin(console::move_installations_along()).await?;
    Box::pin(backup_retention::delete_old()).await?;
    Box::pin(missed_builds::look_everywhere()).await?;
    Box::pin(droplets::follow_up()).await?;
    Box::pin(database_passwords::move_along()).await?;
    Box::pin(tuning::move_along()).await?;
    Box::pin(server_pairs::follow_up()).await
}

#[laravel::test(app = local_storage)]
async fn a_backup_that_ended_well_after_the_copy_stays_in_the_bucket(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (mut backup, _) = world.finished().await?;
    // The copy was made while it still ran.
    update!(backup {
        status: BackupStatus::Running,
        upload_open: true,
        upload_id: Some("the-upload-of-then"),
        bytes: None::<i64>,
        finished_at: None::<Timestamp>,
    })
    .await?;
    after_restore(&world.app).await.assert_output_contains("backups: 1");

    let asked = world.s3.seen().len();
    world.app.travel(1.day());
    // The server forgot the job long ago.
    let gone = job(&backup, "failed", 0, "\"interrupted\"");
    let (backup, _) = world.follow(&backup, gone).await?;
    a_minute().await?;
    assert_eq!(backup.status, BackupStatus::Failed);
    let error = backup.error.unwrap_or_default();
    assert!(error.starts_with(LOST) && error.contains("in the bucket"), "{error}");
    assert_eq!(world.s3.seen().len(), asked, "{:?}", world.s3.seen());
    let key = backup.object_key.unwrap();
    assert!(
        world.s3.contents().objects.keys().any(|object| object.ends_with(&key)),
        "the backup is gone"
    );
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn an_old_database_password_does_not_come_back(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let mut site = world.site.clone();
    update!(site {
        environment_pending_at: laravel::now(),
        environment_claimed: true,
    })
    .await?;
    for state in [
        PasswordChangeState::Queued,
        PasswordChangeState::Running,
        PasswordChangeState::Undoing,
    ] {
        create!(SitePasswordChange {
            site_id: site.id,
            password: Some("the-password-of-then".to_owned()),
            state,
        })
        .await?;
        after_restore(&world.app).await;
        let change = SitePasswordChange::query()
            .order_by(SitePasswordChange::id.desc())
            .first_or_fail()
            .await?;
        assert_eq!(
            (change.state, change.holds_site),
            (PasswordChangeState::Kept, false),
            "{state:?}"
        );
        assert!(change.password.is_none() && change.finished_at.is_some(), "{state:?}");
        assert!(change.error.unwrap().contains("Compare DATABASE_URL"), "{state:?}");
    }
    let remote = FakeRemote::new();
    let connections = remote.connections.clone();
    let runner = remote.install(&world.app);
    world.app.travel(1.hour());
    a_minute().await?;
    world.queue.assert_nothing_pushed();
    assert!(runner.history().is_empty() && connections.load(std::sync::atomic::Ordering::Relaxed) == 0);
    // The site takes changes again.
    let site = Site::find_or_fail(site.id).await?;
    assert!(site.environment_pending_at.is_none() && !site.environment_claimed);
    assert!(site.environment_error.is_none(), "the environment was not changed");
    Ok(())
}

/// One of every kind that the panel goes on with by itself, each at its own site.
async fn unfinished(world: &World) -> laravel::Result<()> {
    let team_id = world.team.id;
    let now = laravel::now().timestamp();
    for (status, purpose) in [
        (RestoreStatus::Queued, RestorePurpose::Keep),
        (RestoreStatus::Restoring, RestorePurpose::WeeklyTest),
        (RestoreStatus::Switching, RestorePurpose::Keep),
        (RestoreStatus::Returning, RestorePurpose::Keep),
        (RestoreStatus::Removing, RestorePurpose::Keep),
    ] {
        let site = another_site(world).await?;
        create!(BackupRestore {
            team_id,
            site_id: Some(site.id),
            server_id: Some(site.server_id),
            site_name: &site.name,
            domain: &site.domain,
            database_name: "shop",
            restored_name: "shop_restored_20261223_040506",
            actor: "Ada",
            status,
            purpose,
            backup_at: now,
            backup_bytes: 4096,
        })
        .await?;
    }
    create!(PanelCopy {
        storage_connection_id: Some(world.connection.id),
        trigger: BackupTrigger::Schedule,
        actor: "Sokmo",
        status: BackupStatus::Running,
        release: "v0.2.0",
        object_key: Some("sokmo/panel/then.age"),
        upload_id: Some("then"),
        upload_open: true,
    })
    .await?;

    let site = another_site(world).await?;
    let tuning = create!(ServerTuning {
        server_id: site.server_id,
        direction: TuningDirection::Use,
        actor: "Ada",
    })
    .await?;
    create!(ServerTuningSite {
        tuning_id: tuning.id,
        site_id: Some(site.id),
        name: &site.name,
        state: TunedState::Checking,
    })
    .await?;
    for (state, leftover) in [
        (PhpChangeState::Queued, None),
        (PhpChangeState::Running, None),
        (PhpChangeState::Done, Some(PhpLeftover::Queued)),
        (PhpChangeState::Done, Some(PhpLeftover::Removing)),
    ] {
        create!(SitePhpChange {
            site_id: another_site(world).await?.id,
            actor: "Ada",
            from_version: "8.5",
            to_version: "8.4",
            state,
            leftover,
        })
        .await?;
    }
    for state in [DomainChangeState::Queued, DomainChangeState::Running] {
        create!(SiteDomainChange {
            site: &another_site(world).await?,
            from_domain: "shop.example.com",
            to_domain: "shop.example.org",
            old_role: DomainRole::Redirect,
            new_role: DomainRole::Serve,
            state,
        })
        .await?;
    }
    deploys(world).await?;
    sites(world).await?;
    servers(world).await?;

    create!(PanelUpdate {
        from_version: "v0.1.0",
        to_version: "v0.2.0",
        status: PanelUpdateStatus::Running,
        started_at: Some(now),
    })
    .await?;
    let notice = Notice {
        team_id,
        event: EventType::SiteDown,
        also: None,
        message: message(),
    };
    create!(OwedNotice {
        team_id,
        notice: Json(notice.into())
    })
    .await?;
    Ok(())
}

fn message() -> Message {
    Message {
        title: "shop is down".to_owned(),
        text: "It was, then.".to_owned(),
        severity: Severity::Danger,
        url: None,
        facts: Vec::new(),
        picture: None,
    }
}

async fn deploys(world: &World) -> laravel::Result<()> {
    for (status, build) in [
        (DeploymentStatus::Queued, None),
        (DeploymentStatus::Running, None),
        (DeploymentStatus::Queued, Some(BuildState::Waiting)),
        (DeploymentStatus::Queued, Some(BuildState::Running)),
        (DeploymentStatus::Queued, Some(BuildState::Built)),
    ] {
        let mut site = another_site(world).await?;
        let release = Release::factory().for_(Release::site, &site).create().await?;
        update!(site {
            current_release: &release
        })
        .await?;
        let deployment = create!(Deployment {
            team_id: world.team.id,
            site: &site,
            release: &release,
            trigger: Trigger::Push,
            actor: "GitHub",
            status,
        })
        .await?;
        for (position, status) in [StepStatus::Ok, StepStatus::Running, StepStatus::Pending]
            .into_iter()
            .enumerate()
        {
            create!(DeploymentStep {
                deployment_id: deployment.id,
                position: i16::try_from(position)?,
                key: format!("step-{position}"),
                label: "Step",
                command: "",
                status,
            })
            .await?;
        }
        if let Some(state) = build {
            create!(SiteBuild {
                deployment_id: deployment.id,
                site_id: site.id,
                server_id: site.server_id,
                memory_mib: 600,
                state,
                finished_at: (state == BuildState::Built).then(|| laravel::now().timestamp()),
            })
            .await?;
        }
    }
    let mut site = another_site(world).await?;
    let push = NextPush {
        sha: "0".repeat(40),
        message: "A push of then".to_owned(),
        unsure_since: None,
    };
    update!(site {
        next_push: Some(Json(push))
    })
    .await?;
    let pending = PendingBuild {
        team_id: world.team.id,
        installation_id: 77,
        repository: site.repository.to_lowercase(),
        branch: site.branch.clone(),
        sha: "0".repeat(40),
        run_id: 555,
        run_attempt: 1,
        started_at: None,
        message: String::new(),
    };
    create!(GitHubDelivery {
        delivery_id: "of-then",
        event: "workflow_run",
        pending_build: Some(pending),
    })
    .await?;
    Ok(())
}

async fn sites(world: &World) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    for setup_status in [SetupStatus::Pending, SetupStatus::Running] {
        let mut site = another_site(world).await?;
        update!(site { setup_status }).await?;
    }
    let mut site = another_site(world).await?;
    update!(site {
        setup_status: SetupStatus::Failed,
        setup_error: "The address changed.",
        setup_error_code: "postgres_restart",
        setup_waiting_at: Some(now)
    })
    .await?;
    for claimed in [false, true] {
        let mut site = another_site(world).await?;
        update!(site {
            environment_id: Some(laravel::str::uuid()),
            environment_pending_at: Some(now),
            environment_claimed: claimed,
        })
        .await?;
        let mut site = another_site(world).await?;
        update!(site {
            removal_id: Some(laravel::str::uuid()),
            removing_at: Some(now),
            removal_claimed: claimed,
            drop_database: true,
        })
        .await?;
    }
    let mut site = another_site(world).await?;
    update!(site {
        database_revoking_at: Some(now)
    })
    .await?;
    Ok(())
}

async fn servers(world: &World) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    let team_id = world.team.id;
    let mut server = Server::factory().recycle(&world.team).create().await?;
    update!(server {
        status: ServerStatus::Provisioning,
        provision_started_at: Some(now),
        maintenance_id: Some(laravel::str::uuid()),
    })
    .await?;
    create!(ProvisionStep {
        server_id: server.id,
        position: 0,
        key: "check",
        label: "Check",
        command: "true",
        status: StepStatus::Running,
    })
    .await?;
    let mut server = Server::factory().recycle(&world.team).create().await?;
    update!(server {
        switching_agent: true,
        agent_switch_started_at: Some(now),
        maintenance_id: Some(laravel::str::uuid()),
        maintenance_claimed: true,
    })
    .await?;
    for state in DropletState::LIVE {
        let server = Server::factory().recycle(&world.team).create().await?;
        create!(Droplet {
            team_id,
            server_id: server.id,
            attempt: laravel::str::uuid(),
            state,
            region: "sgp1",
            region_name: "Singapore",
            size: "s-1vcpu-2gb",
            image: "ubuntu-24-04-x64",
            price_monthly: "12",
        })
        .await?;
    }
    for state in PairState::OPEN {
        let app = Server::factory().recycle(&world.team).create().await?;
        let database = Server::factory().recycle(&world.team).create().await?;
        create!(ServerPair {
            team_id,
            user_id: Some(world.owner.id),
            attempt: laravel::str::uuid(),
            app_server_id: app.id,
            database_server_id: database.id,
            database_kind: "postgresql",
            database_version: "18",
            state,
        })
        .await?;
    }
    create!(ServerDatabase {
        server_id: server.id,
        kind: "mysql",
        version: "9.7",
        state: ProgramState::Installing,
        actor: "Ada",
    })
    .await?;
    create!(ServerComposer {
        server_id: server.id,
        version: "2.9.3",
        chosen: true,
        changing: Some("2.8.12"),
    })
    .await?;
    create!(VisitorAnswer {
        server_id: server.id,
        question: VisitorQuestion::Domain,
        answer: VisitorChoice::Page,
    })
    .await?;
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn nothing_that_was_unfinished_goes_on(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let remote = FakeRemote::new();
    let connections = remote.connections.clone();
    let runner = remote.install(&world.app);
    unfinished(&world).await?;
    let asked = world.s3.seen().len();
    // The copies before an update hold what waited in the queue then.
    laravel::db::query!(
        "INSERT INTO jobs (queue, payload, available_at, created_at) VALUES ('maintenance', '{{}}', now(), now())"
    )
    .statement()
    .await?;
    laravel::db::query!("INSERT INTO cache_locks (key, owner, expiration) VALUES ('of-before', 'x', now())")
        .statement()
        .await?;

    let told = after_restore(&world.app).await;
    for table in ["jobs", "cache_locks"] {
        world.app.assert_database_empty(table).await;
    }
    for line in [
        "restores: 5",
        "tunings of a server: 1",
        "domain changes: 2",
        "PHP changes: 4",
        "deploys: 7",
        "site setups: 3",
        "environment changes: 2",
        "removals of a site: 2",
        "closings of a database's access: 1",
        "answers for visitors: 1",
        "server setups: 1",
        "agent switches: 1",
        "new droplets: 4",
        "connections of two servers: 2",
        "database installations: 1",
        "Composer changes: 1",
        "updates of the panel: 1",
        "messages: 1",
    ] {
        told.assert_output_contains(line);
    }
    assert!(
        !Site::query()
            .filter(Site::setup_error_code.is_not_null())
            .exists()
            .await?
    );
    // Each one says why at its place.
    let said = [
        BackupRestore::query().pluck(BackupRestore::error).await?,
        SiteDomainChange::query().pluck(SiteDomainChange::error).await?,
        ServerTuning::query().pluck(ServerTuning::error).await?,
        ServerPair::query().pluck(ServerPair::detail).await?,
        ServerDatabase::query().pluck(ServerDatabase::error).await?,
        ServerComposer::query().pluck(ServerComposer::error).await?,
        PanelUpdate::query().pluck(PanelUpdate::error).await?,
    ];
    for error in said.into_iter().flatten() {
        assert!(
            error.as_deref().is_some_and(|error| error.starts_with(LOST)),
            "{error:?}"
        );
    }
    let build = SiteBuild::first_where(SiteBuild::state.eq(BuildState::Failed))
        .await?
        .unwrap();
    assert!(build.problem.unwrap().text.starts_with(LOST));
    let steps = DeploymentStep::query().order_by(DeploymentStep::position).get().await?;
    for step in &steps {
        let expected = [StepStatus::Ok, StepStatus::Failed, StepStatus::Skipped][usize::try_from(step.position)?];
        assert_eq!(
            (step.status, step.output.starts_with(LOST)),
            (expected, step.position == 1)
        );
    }

    // Which release runs is only asked, see the end.
    let unknown = Site::query().filter(Site::status.eq(SiteStatus::Down) & Site::current_release_id.is_null());
    let unknown = unknown.pluck(Site::id).await?;
    assert_eq!(unknown.len(), 1);
    let say = async |status| update!(Site::query().filter(Site::id.eq(unknown[0])) { status }).await;
    say(SiteStatus::Waiting).await?;
    for wait in [2.minutes(), 3.hours(), 26.hours()] {
        world.app.travel(wait);
        a_minute().await?;
    }
    world.queue.assert_nothing_pushed();
    assert!(runner.history().is_empty(), "{:?}", runner.keys());
    assert_eq!(connections.load(std::sync::atomic::Ordering::Relaxed), 0);
    assert_eq!(world.s3.seen().len(), asked);

    // A person can try each of them again.
    assert_eq!(Site::query().filter(Site::removing_at.is_not_null()).count().await?, 0);
    let droplets = Droplet::query().get().await?;
    assert!(
        droplets
            .iter()
            .all(|one| one.state == DropletState::Failed && one.maybe_created)
    );
    let database = ServerDatabase::query().first_or_fail().await?;
    assert_eq!(database.state, ProgramState::Unclear);
    let tuned = ServerTuningSite::query().first_or_fail().await?;
    assert_eq!((tuned.state, tuned.holds_site), (TunedState::Left, false));
    assert_eq!(ServerTuning::query().first_or_fail().await?.state, TuningState::Stopped);

    say(SiteStatus::Down).await?;
    update!(Deployment::query() {
        finished_at: laravel::now()
    })
    .await?;
    a_minute().await?;
    world.queue.assert_pushed_times::<CheckLiveRelease>(1);

    // It ends once.
    let again = after_restore(&world.app).await;
    assert_eq!(again.output().trim(), "");
    let lines = AuditLog::query()
        .filter(AuditLog::action.eq("panel.restored"))
        .get()
        .await?;
    // The database promises no order.
    let with_details = lines.iter().filter(|line| line.meta.is_some()).count();
    assert_eq!((lines.len(), with_details), (2, 1));
    Ok(())
}

/// Every copy of the panel has itself in it, still on its way. So that is no news, and the next one starts at once.
#[laravel::test(app = local_storage)]
async fn a_panel_that_came_back_makes_a_new_copy_of_itself(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let copy = create!(PanelCopy {
        storage_connection_id: Some(world.connection.id),
        trigger: BackupTrigger::Schedule,
        actor: "The schedule",
        status: BackupStatus::Running,
        release: "v0.2.0",
    })
    .await?;
    let tomorrow = laravel::now().plus(20.hours()).timestamp();
    create!(PanelCopyPlan {
        storage_connection_id: Some(world.connection.id),
        public_key: "age1of",
        private_key: "AGE-SECRET-KEY-OF".to_owned(),
        time_zone: "UTC",
        // The first copy was made long ago, and it is the one that came back.
        turned_on_at: laravel::now().minus(9.days()),
        turned_on_by: "Ada",
        next_run_at: tomorrow,
    })
    .await?;

    let told = after_restore(&world.app).await;
    assert_eq!(told.output().trim(), "", "nobody has to look at a server for it");
    let copy = PanelCopy::find_or_fail(copy.id).await?;
    assert_eq!(copy.status, BackupStatus::Failed);
    // Until the schedule starts it, the page waits for it and shows no failure.
    let page = world.app.get("/backups").acting_as(&world.owner).await;
    let shown = json!(page.assert_inertia().page().props)["panel_copy"].clone();
    assert_eq!((&shown["active"], &shown["problem"]), (&json!(true), &json!(null)));
    assert!(copy.error.unwrap().ends_with("A new copy starts by itself."));

    panel_copies::move_along().await?;
    let new = PanelCopy::active().first_or_fail().await?;
    let page = world.app.get("/backups").acting_as(&world.owner).await;
    let shown = json!(page.assert_inertia().page().props)["panel_copy"].clone();
    assert_eq!((&shown["active"], &shown["problem"]), (&json!(true), &json!(null)));
    assert_eq!((new.trigger, new.attempt), (BackupTrigger::Schedule, 1));
    let plan = PanelCopyPlan::current().await?.unwrap();
    assert!(plan.next_run_at > laravel::now().timestamp());
    Ok(())
}

/// Somebody who comes back on a new server and forgets the old keys.
#[laravel::test(app = local_storage)]
async fn a_copy_whose_secrets_do_not_open_is_refused(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    unfinished(&world).await?;
    let other = Encrypter::new([7; 32], laravel::config().app.cipher)?.encrypt_string("of another panel")?;
    let other = other.as_str();
    laravel::db::query!("UPDATE storage_connections SET keys = {other}")
        .update()
        .await?;
    laravel::db::query!("UPDATE servers SET ssh_private_key = {other}, agent_private_key = {other}")
        .update()
        .await?;
    laravel::db::query!("UPDATE backup_keys SET private_key = {other}")
        .update()
        .await?;
    laravel::db::query!("UPDATE users SET two_factor_secret = NULL")
        .update()
        .await?;
    laravel::db::query!("UPDATE sites SET environment = NULL")
        .update()
        .await?;
    laravel::db::query!("UPDATE digitalocean_accounts SET token = {other}")
        .update()
        .await?;

    let told = world.app.command("sokmo:after-restore").await;
    told.assert_failed();
    let running = PanelCopy::query().filter(PanelCopy::status.eq(BackupStatus::Running));
    assert_eq!(running.count().await?, 1, "nothing was changed");

    // One damaged secret is no reason to stay away.
    let own = laravel::crypt::encrypt_string("of this panel")?;
    let own = own.as_str();
    laravel::db::query!("UPDATE servers SET ssh_private_key = {own} WHERE id = (SELECT min(id) FROM servers)")
        .update()
        .await?;
    after_restore(&world.app).await;

    // But the next copy of the panel needs its own key, which an earlier app key can have locked.
    create!(PanelCopyPlan {
        storage_connection_id: Some(world.connection.id),
        public_key: "age1of",
        private_key: "AGE-SECRET-KEY-OF".to_owned(),
        time_zone: "UTC",
        turned_on_at: laravel::now(),
        turned_on_by: "Ada",
        next_run_at: laravel::now(),
    })
    .await?;
    world.app.command("sokmo:after-restore").await.assert_failed();
    laravel::db::query!("UPDATE storage_connections SET keys = {own}")
        .update()
        .await?;
    // So does its recovery file, which has the backup key of the first team.
    world.app.command("sokmo:after-restore").await.assert_failed();
    laravel::db::query!("UPDATE backup_keys SET private_key = {own}")
        .update()
        .await?;
    after_restore(&world.app).await;
    Ok(())
}

/// Each of these can be the only secret of a panel that has no server yet.
#[laravel::test(app = local_storage)]
async fn one_secret_is_enough_to_know_the_wrong_key(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let other = Encrypter::new([7; 32], laravel::config().app.cipher)?.encrypt_string("of another panel")?;
    let (other, team) = (other.as_str(), world.team.id);
    laravel::db::query!("TRUNCATE storage_connections, backup_keys, servers CASCADE")
        .statement()
        .await?;
    laravel::db::query!("UPDATE users SET two_factor_secret = NULL")
        .update()
        .await?;
    after_restore(&world.app).await;

    laravel::db::query!(
        "INSERT INTO notification_channels (team_id, name, kind, target, events, secrets)
         VALUES ({team}, 'x', 'slack', 'x', '[]', {other})"
    )
    .statement()
    .await?;
    world.app.command("sokmo:after-restore").await.assert_failed();
    laravel::db::query!("DELETE FROM notification_channels")
        .delete()
        .await?;
    after_restore(&world.app).await;

    laravel::db::query!("UPDATE panel_heartbeats SET url = {other}")
        .update()
        .await?;
    world.app.command("sokmo:after-restore").await.assert_failed();
    Ok(())
}

/// The write that a person agreed to went out long ago, and the server can have the old key again since.
#[laravel::test(app = local_storage)]
async fn no_permission_to_replace_an_app_key_comes_back(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let asked = laravel::str::uuid();
    for pending in [true, false] {
        let mut site = another_site(&world).await?;
        update!(site {
            environment_id: Some(laravel::str::uuid()),
            environment_pending_at: pending.then(|| laravel::now().timestamp()),
            app_key_replaces: Some("0123abcd"),
            app_key_revision: Some(asked),
        })
        .await?;
    }
    after_restore(&world.app).await;
    for site in Site::query().get().await? {
        assert_eq!(site.app_key_replaces, None);
        // A question of before is no question about this key.
        assert!(site.app_key_revision.is_some_and(|now| now != asked));
    }
    Ok(())
}

/// The server can have newer settings and keys than the copy.
#[laravel::test(app = local_storage)]
async fn the_next_visit_sends_a_server_nothing_old(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let runner = server("0.17.0");
    let mut host = Server::find_or_fail(world.site.server_id).await?;
    update!(host {
        agent_version: Some("0.17.0")
    })
    .await?;
    let mut site = world.site.clone();
    update!(site {
        protection_mode: ProtectionMode::On,
        protection_since: laravel::now(),
        protection_unsure: true,
        ssh_keys_version: 7,
        ssh_keys_synced_version: 6,
    })
    .await?;
    create!(VisitorAnswer {
        server_id: host.id,
        question: VisitorQuestion::Address,
        answer: VisitorChoice::Page,
    })
    .await?;
    let told = after_restore(&world.app).await;
    for line in [
        "changes of a site's protection: 1",
        "changes of SSH access: 1",
        "answers for visitors: 1",
    ] {
        told.assert_output_contains(line);
    }

    let connection = support::backups::remote(&runner).connect(&host).await?;
    // What it counts is not asked for here, so this ends with an error.
    let _ = Box::pin(protection_sums::refresh(&connection, &host)).await;
    Box::pin(server_visitors::apply_waiting(&connection, &host)).await?;
    Box::pin(site_keys::reconcile(&connection, &mut host, Some((0, 17, 0)))).await?;
    let sent: Vec<_> = runner
        .keys()
        .into_iter()
        .filter(|key| key != "protection.sums")
        .collect();
    assert!(sent.is_empty(), "{sent:?}");
    let error = Site::find_or_fail(site.id).await?.ssh_keys_error.unwrap();
    assert!(error.starts_with(LOST), "{error}");

    // The server ignores a list whose number is not higher than that of its last one, and since the copy it
    // got many. So a key that somebody takes away now needs a higher number than all of them.
    let since_then = laravel::now().timestamp().as_second() - 1;
    for site in Site::query().get().await? {
        assert!(site.ssh_keys_version >= since_then, "{}", site.ssh_keys_version);
        assert_eq!(site.ssh_keys_version, site.ssh_keys_synced_version);
    }
    let mut site = Site::find_or_fail(site.id).await?;
    site_keys::changed(&mut site).await?;
    assert!(site.ssh_keys_synced_version < site.ssh_keys_version);
    Ok(())
}

/// News that waited in the copy is old. Somebody heard it long ago.
#[laravel::test(app = local_storage)]
async fn nobody_hears_old_news(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let site = &world.site;
    let long_ago = laravel::now().minus(30.minutes()).timestamp();
    create!(Channel {
        team_id: world.team.id,
        kind: ChannelKind::Slack,
        name: "Alerts",
        target: "hooks.slack.com/…",
        secrets: (ChannelSecrets::Slack {
            url: "https://hooks.slack.com/services/T0/B0/old".to_owned(),
        }),
        events: vec![
            EventType::DeployFailed,
            EventType::EnvironmentFailed,
            EventType::ServiceStopped
        ],
    })
    .await?;
    let (_, releases) = support::site_with_releases(&world.team, 1).await?;
    let mut run = support::deployed(site, &releases[0], DeploymentStatus::Failed).await?;
    update!(run {
        finished_at: Some(long_ago),
        told_at: None::<Timestamp>,
    })
    .await?;
    create!(SitePasswordChange {
        site_id: site.id,
        state: PasswordChangeState::Kept,
        to_tell: true,
        finished_at: Some(long_ago),
    })
    .await?;
    let tuning = create!(ServerTuning {
        server_id: site.server_id,
        direction: TuningDirection::Use,
        state: TuningState::Stopped,
        actor: "Ada",
        finished_at: Some(long_ago),
    })
    .await?;
    create!(ServerTuningSite {
        tuning_id: tuning.id,
        site_id: Some(site.id),
        name: "shop",
        state: TunedState::Left,
        to_tell: true,
        finished_at: Some(long_ago),
    })
    .await?;
    create!(ServerChange {
        server_id: site.server_id,
        record: 7,
        happened_at: long_ago,
        checked_at: long_ago,
        checked_by_server: 1u64,
        restarted: true,
        automatic: false,
        programs: Json(Vec::new()),
        more_programs: 0,
        sites: 0,
        stopped: Json(Vec::new()),
        more_stopped: 0,
        services: Json(serde_json::from_value(
            json!([{ "unit": "mysql.service", "site": null }])
        )?),
        told_services: Some(Json(Vec::new())),
        told_sites: Json(Vec::new()),
    })
    .await?;
    after_restore(&world.app).await;
    let lines = AuditLog::query().count().await?;
    a_minute().await?;
    server_changes::tell().await?;
    assert_eq!(Delivery::query().count().await?, 0);
    assert_eq!(OwedNotice::query().count().await?, 0);
    assert_eq!(AuditLog::query().count().await?, lines);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_new_agent_starts_no_old_setup(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let mut site = world.site.clone();
    update!(site {
        setup_status: SetupStatus::Failed
    })
    .await?;
    let mut host = Server::find_or_fail(site.server_id).await?;
    after_restore(&world.app).await;
    server_agents::finish(&mut host).await?;
    world.queue.assert_not_pushed::<SetUpSite>();
    // A person started it since, and it failed again.
    update!(Site::query().filter(Site::id.eq(site.id)) { setup_held: false }).await?;
    server_agents::finish(&mut host).await?;
    world.queue.assert_pushed_times::<SetUpSite>(1);
    Ok(())
}
