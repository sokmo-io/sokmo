use super::*;
use crate::support::SignsIn as _;
use app::actions::{after_restore, kept_databases, php_usage, php_versions, releases};
use app::models::{PhpChangeState, PhpLeftover, SitePhpChange, SitePhpUsage};
use app::services::remote::Remote as _;
use laravel::time::ToSpan;
use sokmo_engine::{FakeResponse, FakeRunner, RemoteCommand, Runner, RunnerError, RunningCommand};

#[laravel::test]
async fn a_return_finds_the_installation_and_forgets_only_the_old_rollback_places(
    _app: Application,
) -> laravel::Result<()> {
    let (user, mut site, to) = shop().await?;
    let from = Server::find_or_fail(site.server_id).await?;
    let mut release = Release::factory().for_(Release::site, &site).create().await?;
    update!(release { kept_position: 2 }).await?;
    update!(site {
        running_release: release.folder()
    })
    .await?;
    let row = site_move::begin(&site, &to, &user).await?;
    site_move::finish(&row).await?;
    site.refresh().await?;
    assert!(releases::kept(&site).await?.is_empty());
    assert_eq!(Release::find_or_fail(release.id).await?.site_id, site.id);
    let saved = Site::find_or_fail(site.id).await?;
    assert_eq!(saved.current_release_id, site.current_release_id);
    assert!(saved.running_release.is_none());
    let back = site_move::load(&site).await?.servers.pop().unwrap();
    assert!(back.has_installation);
    assert_eq!(back.state, site_move::State::Fits);
    let next = site_move::begin(&site, &from, &user).await?;
    update!(release { kept_position: 1 }).await?;
    site_move::call_off(&next, "Stay here.").await?;
    site_move::finish(&row).await?;
    assert_eq!(releases::kept(&site).await?.len(), 1);
    Ok(())
}

#[laravel::test]
async fn a_site_that_came_back_leaves_only_the_other_server_behind(_app: Application) -> laravel::Result<()> {
    let (user, mut site, to) = shop().await?;
    let from = Server::find_or_fail(site.server_id).await?;
    let stopped = site_move::begin(&site, &to, &user).await?;
    site_move::prepared(&stopped).await?;
    site_move::call_off(&stopped, "Stay here.").await?;
    let away = site_move::begin(&site, &to, &user).await?;
    site_move::finish(&away).await?;
    site.refresh().await?;
    assert!(kept_databases::names_on(to.id).await?.is_empty());
    assert!(!kept_databases::names_on(from.id).await?.is_empty());

    let back = site_move::begin(&site, &from, &user).await?;
    site_move::prepared(&back).await?;
    site_move::finish(&back).await?;
    site.refresh().await?;
    assert!(kept_databases::names_on(from.id).await?.is_empty());
    assert!(!kept_databases::names_on(to.id).await?.is_empty());
    Ok(())
}

#[laravel::test]
async fn a_place_is_made_once_and_only_for_an_open_move_of_that_server(_app: Application) -> laravel::Result<()> {
    let (user, mut site, to) = shop().await?;
    let from = site.server_id;
    let stopped = site_move::begin(&site, &to, &user).await?;
    site_move::call_off(&stopped, "Stay here.").await?;
    assert!(site_move::prepared(&stopped).await.is_err());
    assert!(kept_databases::names_on(to.id).await?.is_empty());

    let mut neighbour = Site::factory()
        .recycle(&Team::find_or_fail(site.team_id).await?)
        .recycle(&to)
        .create()
        .await?;
    update!(neighbour { port: site.port }).await?;
    let row = site_move::begin(&site, &to, &user).await?;
    let there = site_move::prepared(&row).await?;
    assert_ne!(there.port, site.port);
    assert_eq!(site_move::prepared(&row).await?, there);
    update!(site {
        server_id: to.id,
        port: there.port
    })
    .await?;
    assert!(site_move::finish(&row).await.is_err());
    assert_eq!(SiteMove::find_or_fail(row.id).await?.state, MoveState::Open);

    update!(site {
        server_id: from,
        port: 8001
    })
    .await?;
    site_move::finish(&row).await?;
    site.refresh().await?;
    assert_eq!((site.server_id, site.port), (to.id, there.port));
    let back = site_move::begin(&site, &Server::find_or_fail(from).await?, &user).await?;
    assert_eq!(site_move::prepared(&back).await?.port, 8001);
    Ok(())
}

#[laravel::test]
async fn a_port_and_a_domain_that_stay_behind_are_not_given_away(app: Application) -> laravel::Result<()> {
    let (user, mut site, to) = shop().await?;
    let from = Server::find_or_fail(site.server_id).await?;
    let (port, domain) = (site.port, site.domain.clone());
    let row = site_move::begin(&site, &to, &user).await?;
    site_move::finish(&row).await?;
    site.refresh().await?;
    update!(site {
        domain: "new.example.com"
    })
    .await?;
    let _queue = queue::fake();
    let body = json!({
        "server_id":from.public_id, "name":"blog", "domain":"blog.example.com",
        "repository":"acme/blog", "branch":"main", "runtime":"rust", "binary_name":"blog",
        "database":"local"
    });
    for (field, value) in [("port", json!(port)), ("domain", json!(domain))] {
        let mut request = body.clone();
        request[field] = value;
        app.post("/sites")
            .acting_as(&user)
            .json(request)
            .await
            .assert_invalid(&[field]);
    }
    app.post("/sites").acting_as(&user).json(body).await.assert_redirect();
    let blog = Site::query().filter(Site::name.eq("blog")).first_or_fail().await?;
    assert_ne!(blog.port, port);
    Ok(())
}

#[laravel::test]
async fn an_old_list_never_removes_a_server_that_a_site_came_back_to(app: Application) -> laravel::Result<()> {
    let (user, mut site, to) = shop().await?;
    let mut from = Server::find_or_fail(site.server_id).await?;
    let seen = [site.base_dir()];
    for target in [&to, &from] {
        let row = site_move::begin(&site, target, &user).await?;
        site_move::finish(&row).await?;
        site.refresh().await?;
    }
    update!(from {
        metrics_failed_at: laravel::now().timestamp().minus(3.hours()),
        metrics_failures: 9,
    })
    .await?;
    app.delete(format!("/servers/{}", from.public_id))
        .signed_in_as(&user)
        .json(json!({"confirmation":from.name, "installations":seen}))
        .await
        .assert_invalid(&["installations"]);
    assert!(Site::find(site.id).await?.is_some());
    Ok(())
}

#[laravel::test]
async fn a_php_question_from_before_the_move_changes_nothing(_app: Application) -> laravel::Result<()> {
    let (user, site, to) = shop().await?;
    let row = site_move::begin(&site, &to, &user).await?;
    site_move::finish(&row).await?;
    // The page read the site before it moved.
    let error = php_versions::change(&user, &site, "8.5").await.unwrap_err();
    assert!(
        error.to_string().contains("moved") || format!("{error:?}").contains("moved to another server"),
        "{error:?}"
    );
    assert!(!SitePhpChange::query().exists().await?);
    Ok(())
}

#[laravel::test]
async fn old_names_survive_a_change_deletion_and_panel_restore(app: Application) -> laravel::Result<()> {
    let (user, mut site, to) = shop().await?;
    let from = Server::find_or_fail(site.server_id).await?;
    update!(site {
        slug: "former",
        user_name: "merchant"
    })
    .await?;
    let row = site_move::begin(&site, &to, &user).await?;
    site_move::finish(&row).await?;
    site.refresh().await?;
    update!(site {
        php_version: "8.5",
        user_name: "seller",
        database_role: "sales"
    })
    .await?;
    let owner = site.public_id;
    site.delete().await?;
    after_restore::close_unfinished().await?;
    let _queue = queue::fake();
    app.get("/sites/create")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("servers.0.taken_slugs", ["former"])
        .equals("servers.0.taken_names", ["merchant", "shop"])
        .equals("servers.0.php_versions", ["8.4"]);
    let body = json!({
        "server_id":from.public_id, "name":"blog", "domain":"blog.example.com",
        "repository":"acme/blog", "branch":"main", "runtime":"rust", "binary_name":"blog",
        "database":"local"
    });
    for (field, name) in [
        ("name", "former"),
        ("user_name", "merchant"),
        ("database_user", "shop"),
        ("database_user", "merchant"),
        ("user_name", "shop"),
    ] {
        let mut request = body.clone();
        request[field] = json!(name);
        app.post("/sites")
            .acting_as(&user)
            .json(request)
            .await
            .assert_invalid(&[field]);
    }
    assert_eq!(php_versions::installed(from.id).await?, ["8.4"]);
    let mut saved = SiteMove::find_or_fail(row.id).await?;
    assert_eq!(saved.installation.as_ref().unwrap().owner, owner);
    update!(saved {
        removed_at: laravel::now()
    })
    .await?;
    assert!(php_versions::installed(from.id).await?.is_empty());
    assert!(kept_databases::taken_on(from.id, &[]).await?.is_empty());
    let mut request = body;
    request["name"] = json!("former");
    request["user_name"] = json!("merchant");
    request["database_user"] = json!("shop");
    app.post("/sites")
        .acting_as(&user)
        .json(request)
        .await
        .assert_redirect();
    Ok(())
}

#[laravel::test]
async fn only_preparation_leaves_a_destination_after_stop_or_restore(_app: Application) -> laravel::Result<()> {
    let (user, site, to) = shop().await?;
    let row = site_move::begin(&site, &to, &user).await?;
    site_move::call_off(&row, "Stay here.").await?;
    assert!(kept_databases::taken_on(to.id, &[]).await?.is_empty());
    for restore in [false, true] {
        let row = site_move::begin(&site, &to, &user).await?;
        site_move::prepared(&row).await?;
        if restore {
            after_restore::close_unfinished().await?;
        } else {
            site_move::call_off(&row, "Stay here.").await?;
        }
        let ended = SiteMove::find_or_fail(row.id).await?;
        assert_eq!(ended.state, MoveState::CalledOff);
        assert!(kept_databases::names_on(to.id).await?.contains(&site.unix_user()));
        assert!(php_versions::installed(to.id).await?.is_empty());
        assert!(site_move::load(&site).await?.servers[0].has_installation);
        let id = i64::try_from(row.id)?;
        db::query!("UPDATE site_moves SET state = 'cleaning' WHERE id = {id}")
            .update()
            .await?;
        assert!(kept_databases::names_on(to.id).await?.contains(&site.database_name()));
        let mut ended = SiteMove::find_or_fail(row.id).await?;
        update!(ended {
            state: MoveState::CalledOff,
            removed_at: laravel::now()
        })
        .await?;
    }
    Ok(())
}

#[laravel::test]
async fn php_is_used_and_the_dialog_must_name_what_stays(app: Application) -> laravel::Result<()> {
    let (user, mut site, to) = shop().await?;
    let from = Server::find_or_fail(site.server_id).await?;
    let row = site_move::begin(&site, &to, &user).await?;
    site_move::finish(&row).await?;
    site.refresh().await?;
    let mut change = create!(SitePhpChange {
        site_id: site.id,
        server_id: from.id,
        actor: "Owner",
        from_version: "8.3",
        to_version: "8.4",
        state: PhpChangeState::Failed,
        finished_at: laravel::now(),
        leftover: Some(PhpLeftover::Offered),
    })
    .await?;
    crate::php_sites::remove(&app, &user, &site)
        .await
        .assert_invalid(&["leftover"]);
    update!(change {
        leftover: Some(PhpLeftover::Queued)
    })
    .await?;
    let remote = support::FakeRemote::new();
    Box::pin(php_versions::advance(&remote, change.id)).await?;
    assert!(remote.asked.lock().unwrap().is_empty());
    assert_eq!(
        SitePhpChange::find_or_fail(change.id).await?.leftover,
        Some(PhpLeftover::Kept)
    );
    let path = format!("/servers/{}", from.public_id);
    app.get(format!("{path}/settings"))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("server.installations", [site.base_dir()]);
    for seen in [json!(null), json!([]), json!(["/home/other/blog"])] {
        app.delete(&path)
            .signed_in_as(&user)
            .json(json!({"confirmation":from.name, "installations":seen}))
            .await
            .assert_invalid(&["installations"]);
    }
    app.delete(&path)
        .signed_in_as(&user)
        .json(json!({"confirmation":from.name, "installations":[site.base_dir()]}))
        .await
        .assert_redirect_to("/servers");
    app.assert_model_missing(&from).await;
    assert!(SiteMove::find_or_fail(row.id).await?.removed_at.is_none());
    Ok(())
}

#[laravel::test]
async fn a_php_change_for_the_previous_server_cannot_overwrite_the_new_one(_app: Application) -> laravel::Result<()> {
    let (user, mut site, to) = shop().await?;
    let row = site_move::begin(&site, &to, &user).await?;
    let change = create!(SitePhpChange {
        site_id: site.id,
        server_id: site.server_id,
        actor: "Owner",
        from_version: "8.4",
        to_version: "8.5",
        state: PhpChangeState::Queued,
    })
    .await?;
    site_move::finish(&row).await?;
    site.refresh().await?;
    let remote = support::FakeRemote::new();
    Box::pin(php_versions::advance(&remote, change.id)).await?;
    assert!(remote.asked.lock().unwrap().is_empty());
    assert_eq!(
        SitePhpChange::find_or_fail(change.id).await?.state,
        PhpChangeState::Failed
    );
    Ok(())
}

/// The move ends while the server answers.
struct MovesAway {
    runner: FakeRunner,
    row: SiteMove,
}

#[async_trait::async_trait]
impl Runner for MovesAway {
    async fn run(&self, command: &RemoteCommand) -> Result<RunningCommand, RunnerError> {
        site_move::finish(&self.row)
            .await
            .map_err(|error| RunnerError::Refused(error.to_string()))?;
        self.runner.run(command).await
    }
}

#[laravel::test]
async fn what_php_used_on_the_previous_server_does_not_arrive_late(_app: Application) -> laravel::Result<()> {
    let (user, mut site, to) = shop().await?;
    let from = Server::find_or_fail(site.server_id).await?;
    let report = json!([{ "site": site.id, "read_at": 10_000_000, "since": 9_990_000, "requests": 1200 }]);
    let remote = support::FakeRemote::new();
    remote
        .runner
        .on_key("php.usage", FakeResponse::ok().stdout(report.to_string()));
    let mut connection = remote.connect(&from).await?;
    php_usage::refresh(&connection, &from).await?;
    assert_eq!(SitePhpUsage::query().count().await?, 1);
    SitePhpUsage::query().delete().await?;

    connection.runner = std::sync::Arc::new(MovesAway {
        runner: remote.runner(),
        row: site_move::begin(&site, &to, &user).await?,
    });
    php_usage::refresh(&connection, &from).await?;
    site.refresh().await?;
    assert_eq!(site.server_id, to.id);
    assert_eq!(SitePhpUsage::query().count().await?, 0);
    Ok(())
}

#[laravel::test]
async fn a_move_keeps_earlier_server_events_with_their_site(app: Application) -> laravel::Result<()> {
    use app::actions::what_changed::WhatChanged;
    use app::models::AuditLog;

    app.freeze_second();
    let (user, mut site, to) = shop().await?;
    let from = Server::find_or_fail(site.server_id).await?;
    for server in [&from, &to] {
        AuditLog::on_server(&user, server, "server.postgres_restart", "succeeded", None).await?;
    }
    app.travel(1.minutes());
    let before = laravel::now().timestamp();
    app.travel(1.minutes());
    let row = site_move::begin(&site, &to, &user).await?;
    site_move::finish(&row).await?;
    site.refresh().await?;
    app.travel(1.minutes());
    for since in [before, laravel::now().timestamp()] {
        let events = WhatChanged::before(&site, since).await?;
        assert_eq!(
            events
                .changes
                .iter()
                .filter_map(|event| event.server)
                .collect::<Vec<_>>(),
            [from.public_id]
        );
    }
    Ok(())
}

#[laravel::test]
async fn a_previous_php_offer_stays_with_the_old_server(_app: Application) -> laravel::Result<()> {
    let (user, mut site, to) = shop().await?;
    let old = site.server_id;
    let change = create!(SitePhpChange {
        site_id: site.id,
        actor: "Owner",
        from_version: "8.4",
        to_version: "8.5",
        state: PhpChangeState::Failed,
        finished_at: laravel::now(),
        leftover: Some(PhpLeftover::Offered),
    })
    .await?;
    let row = site_move::begin(&site, &to, &user).await?;
    site_move::finish(&row).await?;
    site.refresh().await?;
    assert_eq!(SitePhpChange::find_or_fail(change.id).await?.server_id, Some(old));
    Ok(())
}
