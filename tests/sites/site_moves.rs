use crate::support;
use app::actions::{
    deployments::{self, Actor, SiteBusy},
    push_history::{self, PushState},
    server_builds, site_changes, site_move,
};
use app::jobs::{RunDeployment, SetUpSite};
use app::models::{
    BuildsOn, Deployment, MoveState, NextPush, PushDecision, Release, Runtime, Server, ServerMetric, Site, SiteBuild,
    SiteDatabase, SiteMove, SitePush, Team, Trigger, User,
};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::{db, queue};

mod backups;
mod requests;

const MESSAGE: &str = "shop is moving to web-2. Try again when it is done.";

async fn host(team: &Team, number: u8) -> laravel::Result<Server> {
    let mut server = Server::factory()
        .recycle(team)
        .create()
        .name(format!("web-{number}"))
        .ip_address(std::net::IpAddr::from([192, 0, 2, number]))
        .await?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: "unused by the fake",
        agent_version: "0.22.0",
        host_key: "ssh-ed25519 AAAA",
        postgres_version: 18_i16
    })
    .await?;
    create!(ServerMetric {
        server_id: server.id,
        captured_at: laravel::now(),
        mem_total_bytes: 4_i64 << 30,
        mem_available_bytes: 2_i64 << 30,
        root_free_bytes: 10_i64 << 30
    })
    .await?;
    Ok(server)
}

async fn shop() -> laravel::Result<(User, Site, Server)> {
    let (user, team) = support::owner().await?;
    let server = host(&team, 1).await?;
    let mut site = Site::factory().recycle(&team).recycle(&server).create().await?;
    let release = Release::factory().for_(Release::site, &site).create().await?;
    update!(site {
        name: "shop",
        runtime: Runtime::Php,
        binary_name: app::models::PHP_PROGRAM,
        php_version: "8.4",
        current_release: &release,
        database: "local",
        database_role: "shop",
        environment: "APP_KEY=base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\nDB_URL=postgres://127.0.0.1/shop\n",
        database_kind: "postgresql"
    })
    .await?;
    create!(SiteDatabase {
        site_id: site.id,
        name: "shop",
        username: "shop",
        bytes: 100_i64,
        measured_at: laravel::now()
    })
    .await?;
    Ok((user, site, host(&team, 2).await?))
}

#[test]
fn new_states_are_read_without_mistaking_them_for_an_end() {
    assert_eq!(
        serde_json::from_str::<MoveState>(r#""copying""#).unwrap(),
        MoveState::Unknown
    );
}

#[laravel::test]
async fn one_open_move_including_states_from_a_newer_panel(_app: Application) -> laravel::Result<()> {
    let (user, site, to) = shop().await?;
    let row = site_move::begin(&site, &to, &user).await?;
    assert_eq!(
        (
            row.site_id,
            row.team_id,
            row.from_server_id,
            row.to_server_id,
            row.user_id
        ),
        (site.id, site.team_id, Some(site.server_id), Some(to.id), Some(user.id))
    );
    assert_eq!(row.state, MoveState::Open);
    assert!(row.finished_at.is_none());
    assert_eq!(
        site_move::begin(&site, &to, &user).await.unwrap_err().to_string(),
        MESSAGE
    );
    let id = i64::try_from(row.id)?;
    db::query!("UPDATE site_moves SET state = 'copying' WHERE id = {id}")
        .update()
        .await?;
    assert!(site_changes::running(site.id).await?);
    assert_eq!(site_move::reason(&site).await?.as_deref(), Some(MESSAGE));
    let inserted = db::query!(
        "INSERT INTO site_moves (site_id, team_id, from_server_id, to_server_id, user_id, state, started_at, created_at, updated_at)
         SELECT site_id, team_id, from_server_id, to_server_id, user_id, 'open', started_at, created_at, updated_at
         FROM site_moves WHERE id = {id} ON CONFLICT DO NOTHING"
    ).update().await?;
    assert_eq!(inserted, 0);
    site_move::finish(&row).await?;
    assert!(site_changes::running(site.id).await?);
    db::query!("UPDATE site_moves SET state = 'open' WHERE id = {id}")
        .update()
        .await?;
    site_move::call_off(&row, "The owner asked to stop.").await?;
    site_move::finish(&row).await?;
    let ended = SiteMove::find_or_fail(row.id).await?;
    assert_eq!(ended.state, MoveState::CalledOff);
    assert_eq!(ended.reason.as_deref(), Some("The owner asked to stop."));
    assert!(ended.finished_at.unwrap() >= ended.started_at);
    let next = site_move::begin(&site, &to, &user).await?;
    site_move::finish(&next).await?;
    assert_eq!(SiteMove::find_or_fail(next.id).await?.state, MoveState::Done);
    assert!(!site_changes::running(site.id).await?);
    Ok(())
}

#[laravel::test]
async fn checks_both_ends_again(_app: Application) -> laravel::Result<()> {
    let (user, site, to) = shop().await?;
    let mut stale = to.clone();
    update!(stale {
        postgres_version: 16_i16
    })
    .await?;
    assert!(
        site_move::begin(&site, &to, &user)
            .await
            .unwrap_err()
            .to_string()
            .contains("PostgreSQL")
    );
    update!(stale {
        postgres_version: 18_i16
    })
    .await?;
    let mut changed = site.clone();
    update!(changed { horizon: true }).await?;
    assert!(
        site_move::begin(&site, &to, &user)
            .await
            .unwrap_err()
            .to_string()
            .contains("Horizon")
    );
    assert!(!SiteMove::query().exists().await?);
    Ok(())
}

#[laravel::test]
async fn a_deploy_and_move_cannot_pass_each_other(_app: Application) -> laravel::Result<()> {
    let (user, site, to) = shop().await?;
    let release = Release::factory().for_(Release::site, &site).create().await?;
    let queue = queue::fake();
    let deploy = || {
        Box::pin(deployments::deploy(
            &site,
            &release,
            Trigger::Manual,
            Actor::User(&user),
        ))
    };
    let begin = || Box::pin(site_move::begin(&site, &to, &user));
    let (moving, started) = tokio::join!(begin(), deploy());
    assert_ne!(moving.is_ok(), started.is_ok(), "{moving:?} {started:?}");
    if let Ok(row) = moving {
        let refused = deploy().await.unwrap_err();
        assert!(refused.is::<SiteBusy>());
        assert_eq!(refused.to_string(), MESSAGE);
        site_move::finish(&row).await?;
        deploy().await?;
    }
    assert!(begin().await.is_err());
    queue.assert_pushed_times::<RunDeployment>(1);
    Ok(())
}

#[laravel::test]
async fn a_push_waits_then_builds_once_on_the_new_server(_app: Application) -> laravel::Result<()> {
    let (user, mut site, to) = shop().await?;
    update!(site {
        builds_on: BuildsOn::Server
    })
    .await?;
    let _queue = queue::fake();
    let row = site_move::begin(&site, &to, &user).await?;
    let push = server_builds::Push {
        team_id: site.team_id,
        repository_id: 7,
        repository: site.repository.to_lowercase(),
        branch: site.branch.clone(),
        commit: NextPush {
            sha: "a".repeat(40),
            message: "Next".into(),
            unsure_since: None,
        },
        pushed_at: site.builds_since.as_second() + 600,
    };
    assert_eq!(server_builds::taken(&server_builds::take_push(&push).await?), [site.id]);
    create!(SitePush {
        site_id: site.id,
        delivery_id: "p-1",
        ref_name: &site.branch,
        sha: "a".repeat(40),
        decision: PushDecision::Taken,
        received_at: laravel::now(),
    })
    .await?;
    let seen = push_history::recent(&user, &site).await?.remove(0);
    assert_eq!(seen.state, PushState::Waiting);
    assert!(seen.text.contains("moving to another server"), "{}", seen.text);
    Box::pin(server_builds::begin(site.id)).await?;
    assert!(Site::find_or_fail(site.id).await?.next_push.is_some());
    assert!(!Deployment::query().exists().await?);
    update!(site { server_id: to.id }).await?;
    site_move::finish(&row).await?;
    for _ in 0..2 {
        Box::pin(server_builds::begin(site.id)).await?;
    }
    assert_eq!(Deployment::query().count().await?, 1);
    assert_eq!(SiteBuild::query().first_or_fail().await?.server_id, Some(to.id));
    assert!(Site::find_or_fail(site.id).await?.next_push.is_none());
    Ok(())
}

#[laravel::test]
async fn manual_deploys_refuse_and_queued_work_waits(app: Application) -> laravel::Result<()> {
    use app::models::DeploymentStatus;
    let (user, site, to) = shop().await?;
    let queue = queue::fake();
    let row = site_move::begin(&site, &to, &user).await?;
    let release = Release::factory().for_(Release::site, &site).create().await?;
    let error = deployments::deploy(&site, &release, Trigger::Manual, Actor::User(&user))
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), MESSAGE);
    queue.assert_nothing_pushed();
    app.job(SetUpSite { site_id: site.id }).await.assert_released();
    let deployment = support::deployed(&site, &release, DeploymentStatus::Queued).await?;
    let id = deployment.id;
    app.job(RunDeployment { deployment }).await.assert_succeeded();
    queue.assert_pushed_times::<RunDeployment>(1);
    assert_eq!(Deployment::find_or_fail(id).await?.status, DeploymentStatus::Queued);
    site_move::finish(&row).await?;
    Ok(())
}

#[laravel::test]
async fn a_workflow_delivery_waits_then_deploys_once(app: Application) -> laravel::Result<()> {
    use app::jobs::DeployWorkflowRun;
    use app::services::github::GitHub;
    use std::sync::Arc;

    let (user, mut site, to) = shop().await?;
    support::github_app(&Team::find_or_fail(site.team_id).await?).await?;
    let queue = queue::fake();
    let sha = "a".repeat(40);
    let http = Arc::new(sokmo_github::FakeHttpClient::new());
    support::github_branch(&http, &site.branch, &sha);
    support::github_runs(&http, &[], &[]);
    support::github_build(&http, 555, &sha);
    app.swap(GitHub::fake(http));
    let site_id = site.id;
    let branch = site.branch.clone();
    let job = || DeployWorkflowRun {
        site_id,
        sha: sha.clone(),
        run_id: 555,
        run_attempt: Some(1),
        started_at: None,
        received_at: None,
        installation_id: 77,
        message: "Next".to_owned(),
        branch: Some(branch.clone()),
        found: None,
    };
    let row = site_move::begin(&site, &to, &user).await?;
    app.job(job()).await.assert_released();
    assert!(!Deployment::query().exists().await?);
    update!(site { server_id: to.id }).await?;
    site_move::finish(&row).await?;
    app.job(job()).attempt(2).await.assert_succeeded();
    queue.assert_pushed_times::<RunDeployment>(1);
    // A second delivery sends the message of the same deployment again.
    app.job(job()).attempt(3).await.assert_succeeded();
    assert_eq!(Deployment::query().count().await?, 1);
    Ok(())
}

#[laravel::test]
async fn a_second_move_cannot_use_either_server(_app: Application) -> laravel::Result<()> {
    let (user, site, to) = shop().await?;
    let team = Team::find_or_fail(site.team_id).await?;
    let from = Server::find_or_fail(site.server_id).await?;
    let third = host(&team, 3).await?;
    let row = site_move::begin(&site, &to, &user).await?;
    for (source, target) in [(&third, &to), (&third, &from), (&from, &third), (&to, &third)] {
        let other = Site::factory().recycle(&team).recycle(source).create().await?;
        let error = site_move::begin(&other, target, &user).await.unwrap_err();
        assert_eq!(error.to_string(), MESSAGE);
    }
    site_move::finish(&row).await
}

#[laravel::test]
async fn a_restart_holds_off_a_move(_app: Application) -> laravel::Result<()> {
    use laravel::time::ToSpan;

    let (user, site, to) = shop().await?;
    let lock = laravel::cache::lock(&format!("site:restart:{}", site.id), 2.minutes())?;
    assert!(lock.acquire().await?);
    assert!(site_move::begin(&site, &to, &user).await.is_err());
    assert!(!SiteMove::query().exists().await?);
    lock.release().await?;
    site_move::begin(&site, &to, &user).await?;
    Ok(())
}

#[laravel::test]
async fn an_expired_domain_change_cannot_be_revived_by_a_move(app: Application) -> laravel::Result<()> {
    use app::jobs::ChangeMainDomain;
    use app::models::{DomainChangeState, DomainRole, SiteDomainChange};
    use laravel::time::ToSpan;

    let (user, mut site, to) = shop().await?;
    let queue = queue::fake();
    let alias = "alias.example.com";
    update!(site {
        aliases: vec![alias.to_owned()]
    })
    .await?;
    let mut change = create!(SiteDomainChange {
        site_id: site.id,
        from_domain: &site.domain,
        to_domain: alias,
        old_role: DomainRole::Serve,
        new_role: DomainRole::Serve,
        state: DomainChangeState::Queued,
    })
    .await?;
    update!(change {
        updated_at: laravel::now().minus(46.minutes()).timestamp()
    })
    .await?;
    let row = site_move::begin(&site, &to, &user).await?;
    let job = || ChangeMainDomain { change_id: change.id };
    app.job(job()).await.assert_succeeded();
    queue.assert_not_pushed::<ChangeMainDomain>();
    site_move::call_off(&row, "Stay here.").await?;
    app.job(job()).await.assert_succeeded();
    let ended = SiteDomainChange::find_or_fail(change.id).await?;
    assert_eq!(ended.state, DomainChangeState::Failed);
    assert_eq!(ended.error.as_deref(), Some(SiteDomainChange::TOO_LATE));
    assert_eq!(Site::find_or_fail(site.id).await?.domain, site.domain);
    Ok(())
}

#[laravel::test]
async fn recovery_sends_a_setup_after_a_long_move(app: Application) -> laravel::Result<()> {
    use app::actions::recovery::recover_lost_runs;
    use laravel::time::ToSpan;

    let (user, site, to) = shop().await?;
    let queue = queue::fake();
    let row = site_move::begin(&site, &to, &user).await?;
    app.job(SetUpSite { site_id: site.id })
        .attempt(640)
        .await
        .assert_succeeded();
    app.travel(5.hours());
    Box::pin(recover_lost_runs()).await?;
    queue.assert_not_pushed::<SetUpSite>();
    assert!(Site::find_or_fail(site.id).await?.setup_waiting_at.is_some());
    site_move::finish(&row).await?;
    app.travel(2.minutes());
    Box::pin(recover_lost_runs()).await?;
    queue.assert_pushed_where::<SetUpSite>(|job| job.site_id == site.id);
    assert_eq!(Site::find_or_fail(site.id).await?.setup_status, site.setup_status);
    Ok(())
}

#[laravel::test]
async fn a_long_move_keeps_the_whole_github_delivery_on_its_last_try(app: Application) -> laravel::Result<()> {
    use app::jobs::DeployWorkflowRun;

    let (user, site, to) = shop().await?;
    let queue = queue::fake();
    site_move::begin(&site, &to, &user).await?;
    let received = laravel::now().timestamp();
    app.job(DeployWorkflowRun {
        site_id: site.id,
        sha: "a".repeat(40),
        run_id: 555,
        run_attempt: Some(2),
        started_at: None,
        received_at: Some(received),
        installation_id: 77,
        message: "Next".to_owned(),
        branch: Some(site.branch.clone()),
        found: None,
    })
    .attempt(480)
    .await
    .assert_succeeded();
    queue.assert_pushed_where::<DeployWorkflowRun>(|job| {
        job.site_id == site.id && job.run_id == 555 && job.run_attempt == Some(2) && job.received_at == Some(received)
    });
    queue.assert_not_pushed::<RunDeployment>();
    Ok(())
}

#[laravel::test]
async fn a_delivery_during_a_move_stays_pending_until_recovery(app: Application) -> laravel::Result<()> {
    use app::actions::{builds, retention};
    use app::jobs::DeployWorkflowRun;
    use app::models::{GitHubDelivery, PendingBuild};
    use laravel::time::ToSpan;

    let (user, site, to) = shop().await?;
    let queue = queue::fake();
    let row = site_move::begin(&site, &to, &user).await?;
    let mut delivery = create!(GitHubDelivery {
        delivery_id: "workflow_run:555:1",
        event: "workflow_run",
        pending_build: Some(PendingBuild {
            team_id: site.team_id,
            installation_id: 77,
            repository: site.repository.to_lowercase(),
            branch: site.branch.clone(),
            sha: "a".repeat(40),
            run_id: 555,
            run_attempt: 1,
            started_at: None,
            message: "Next".into(),
        }),
    })
    .await?;
    assert_eq!(builds::schedule(&mut delivery).await?, 0);
    app.travel(31.days());
    Box::pin(retention::delete_old_history()).await?;
    builds::finish_pending().await?;
    queue.assert_not_pushed::<DeployWorkflowRun>();
    site_move::call_off(&row, "Stay here.").await?;
    builds::finish_pending().await?;
    builds::finish_pending().await?;
    queue.assert_pushed_times::<DeployWorkflowRun>(1);
    queue.assert_pushed_where::<DeployWorkflowRun>(|job| job.site_id == site.id && job.run_id == 555);
    Ok(())
}

#[laravel::test]
async fn panel_recovery_calls_off_only_moves_it_knows(_app: Application) -> laravel::Result<()> {
    use app::actions::after_restore::{WENT_BACK, close_unfinished};

    let (user, site, to) = shop().await?;
    let row = site_move::begin(&site, &to, &user).await?;
    let id = i64::try_from(row.id)?;
    db::query!("UPDATE site_moves SET state = 'copying' WHERE id = {id}")
        .update()
        .await?;
    close_unfinished().await?;
    let unknown = SiteMove::find_or_fail(row.id).await?;
    assert_eq!(unknown.state, MoveState::Unknown);
    assert!(unknown.finished_at.is_none());

    db::query!("UPDATE site_moves SET state = 'open' WHERE id = {id}")
        .update()
        .await?;
    assert!(close_unfinished().await?.contains(&("site moves", 1)));
    let ended = SiteMove::find_or_fail(row.id).await?;
    assert_eq!(ended.state, MoveState::CalledOff);
    assert_eq!(ended.reason.as_deref(), Some(WENT_BACK));
    assert!(ended.finished_at.unwrap() >= row.started_at);
    assert!(site_move::reason(&site).await?.is_none());
    assert!(!close_unfinished().await?.iter().any(|(kind, _)| *kind == "site moves"));
    Ok(())
}

#[laravel::test]
async fn an_uncertain_push_gets_its_full_retry_time_after_a_move(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let (user, mut site, to) = shop().await?;
    update!(site {
        builds_on: BuildsOn::Server
    })
    .await?;
    let row = site_move::begin(&site, &to, &user).await?;
    for sha in ["a", "b"] {
        let push = server_builds::Push {
            team_id: site.team_id,
            repository_id: 7,
            repository: site.repository.to_lowercase(),
            branch: site.branch.clone(),
            commit: NextPush {
                sha: sha.repeat(40),
                message: "Next".into(),
                unsure_since: None,
            },
            pushed_at: site.builds_since.as_second() + 600,
        };
        assert_eq!(server_builds::taken(&server_builds::take_push(&push).await?), [site.id]);
    }
    app.travel(3.hours());
    site_move::call_off(&row, "Stay here.").await?;
    let ended = SiteMove::find_or_fail(row.id).await?;
    let push = Site::find_or_fail(site.id).await?.next_push.unwrap();
    assert_eq!(push.sha, "b".repeat(40));
    assert_eq!(push.unsure_since, ended.finished_at);
    assert_eq!(push.unsure_since, Some(laravel::now().timestamp()));
    Ok(())
}

#[laravel::test]
async fn upkeep_defers_php_corrections_until_the_move_ends(_app: Application) -> laravel::Result<()> {
    use app::actions::php_extensions;
    use app::services::remote::Remote;

    let (user, site, to) = shop().await?;
    let row = site_move::begin(&site, &to, &user).await?;
    let source = Server::find_or_fail(site.server_id).await?;
    let remote = support::FakeRemote::new();
    let connection = remote.connect(&source).await?;
    let status = json!({
        "versions": [{"version":"8.5","release":"8.5.14","ready":true,"sites":[site.id],"in_use":true}],
        "terminal":null, "suggested":null,
        "site_extensions":[{"site":site.id,"on":["imagick"],"until":null,"failing":[]}]
    });
    remote.runner.on_key(
        "php.status",
        sokmo_engine::FakeResponse::ok().stdout(status.to_string()),
    );
    php_extensions::refresh(&connection, &source).await?;
    let held = Site::find_or_fail(site.id).await?;
    assert_eq!(held.php_version, site.php_version);
    assert!(held.php_extensions.is_none());
    site_move::call_off(&row, "Stay here.").await?;
    php_extensions::refresh(&connection, &source).await?;
    let corrected = Site::find_or_fail(site.id).await?;
    assert_eq!(corrected.php_version.as_deref(), Some("8.5"));
    assert!(corrected.php_extensions.is_some());
    Ok(())
}
