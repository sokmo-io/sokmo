use app::actions::site_domains::Domains;
use app::actions::{after_restore, health, recovery, site_redis};
use app::jobs::ChangeMainDomain;
use app::models::{
    DomainChangeState, DomainRole, HealthCheck, Server, SetupStatus, Site, SiteDomainChange, SiteStatus,
};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::{db, queue};
use sokmo_engine::FakeHealthChecker;

use crate::site_changes::{NEW, OLD, shop_with_agent};
use crate::support::{self, SignsIn as _};

#[test]
fn saved_state() {
    let state: DomainChangeState = serde_json::from_value(json!("future")).unwrap();
    assert_eq!(json!(state), "unknown");
}

#[test]
fn saved_role() {
    let role: DomainRole = serde_json::from_value(json!("future")).unwrap();
    assert_eq!(json!(role), "unknown");
    let mut domains = Domains {
        main: OLD.into(),
        aliases: vec![NEW.into()],
        redirects: vec![],
        www_redirect: true,
    };
    let before = domains.clone();
    domains.set(NEW, role);
    assert_eq!(domains, before);
    domains.make_main(NEW, role);
    assert_eq!(domains, before);
}

async fn change(site: &Site, state: &str, old: &str, new: &str) -> laravel::Result<i64> {
    let change = create!(SiteDomainChange {
        site_id: site.id,
        from_domain: NEW,
        to_domain: &site.domain,
        old_role: DomainRole::Serve,
        new_role: DomainRole::Redirect,
    })
    .await?;
    let id = change.id.cast_signed();
    db::query!("UPDATE site_domain_changes SET state = {state}, old_role = {old}, new_role = {new} WHERE id = {id}")
        .update()
        .await?;
    Ok(id)
}

async fn saved(id: i64) -> laravel::Result<(String,)> {
    db::query!("SELECT row_to_json(c)::text FROM site_domain_changes c WHERE id = {id}")
        .select_one_as()
        .await?
        .or_abort(404)
}

#[laravel::test]
async fn only_this_site_waits_for_45_minutes(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    app.freeze_second();
    let (owner, team) = support::owner().await?;
    let (_, other) = support::owner().await?;
    let (good, _) = support::site_with_releases(&other, 1).await?;
    let mut changes = Vec::new();
    for (state, old, new) in [
        ("future", "serve", "redirect"),
        ("queued", "future", "redirect"),
        ("running", "serve", "future"),
    ] {
        let (site, _) = support::site_with_releases(&team, 1).await?;
        let id = change(&site, state, old, new).await?;
        changes.push((site, id, saved(id).await?));
    }
    app.travel(44.minutes());
    for waiting in [true, false] {
        health::check_all(&FakeHealthChecker::always(200)).await?;
        assert!(
            HealthCheck::query()
                .filter(HealthCheck::site_id.eq(good.id))
                .exists()
                .await?
        );
        for (site, id, before) in &changes {
            let checked = HealthCheck::query()
                .filter(HealthCheck::site_id.eq(site.id))
                .exists()
                .await?;
            assert_eq!(checked, !waiting);
            let path = format!("/sites/{}", site.public_id);
            let page = app.get(format!("{path}/settings")).acting_as(&owner).await;
            let props = page.assert_ok().assert_inertia();
            if waiting {
                props
                    .equals("domains.change.state", "unknown")
                    .equals("domains.change.can_undo", false);
            } else {
                props.missing("domains.change");
            }
            app.job(ChangeMainDomain {
                change_id: id.cast_unsigned(),
            })
            .await
            .assert_succeeded();
            let result = app
                .post(format!("{path}/domains"))
                .acting_as(&owner)
                .json(json!({"domain": format!("extra-{}.example.com", site.id), "role": "serve"}))
                .await;
            if waiting {
                result.assert_invalid_messages(&[("domain", "Wait for the change of the main domain")]);
            } else {
                result.assert_redirect();
            }
            assert_eq!(&saved(*id).await?, before);
        }
        app.travel(1.minute());
    }
    Box::pin(recovery::recover_lost_runs()).await?;
    for (_, id, before) in &changes {
        assert_eq!(&saved(*id).await?, before);
    }
    after_restore::close_unfinished().await?;
    for (_, id, _) in changes {
        assert_eq!(
            SiteDomainChange::find_or_fail(id.cast_unsigned()).await?.state,
            DomainChangeState::Failed
        );
    }
    Ok(())
}

#[laravel::test]
async fn a_finished_change_with_a_new_role_is_left_alone(app: Application) -> laravel::Result<()> {
    let mut shop = shop_with_agent(&app, vec![], "0.14.0").await?;
    shop.with_names(&[NEW], &[]).await?;
    for (state, old, new) in [
        ("done", "serve", "future"),
        ("done", "future", "redirect"),
        ("failed", "serve", "future"),
    ] {
        let id = change(&shop.site, state, old, new).await?;
        let before = saved(id).await?;
        let last = SiteDomainChange::latest(shop.site.id).await?.unwrap();
        assert!(!last.unfinished());
        assert!(!last.can_undo(&shop.site));
        app.get(shop.path("/settings"))
            .acting_as(&shop.owner)
            .await
            .assert_ok()
            .assert_inertia()
            .missing("domains.change")
            .equals("site.domain", OLD);
        app.delete(shop.path("/main-domain"))
            .acting_as(&shop.owner)
            .json(json!({}))
            .await
            .assert_invalid(&["domain"]);
        after_restore::close_unfinished().await?;
        assert_eq!(saved(id).await?, before);
    }
    Ok(())
}

#[laravel::test]
async fn neither_an_unknown_role_nor_a_new_name_is_a_choice(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let mut shop = shop_with_agent(&app, vec![], "0.14.0").await?;
    shop.with_names(&[NEW], &[]).await?;
    for role in ["unknown", "future"] {
        app.post(shop.path("/domains"))
            .acting_as(&shop.owner)
            .json(json!({"domain":"more.example.com","role":role}))
            .await
            .assert_invalid(&["role"]);
        app.put(shop.path(&format!("/domains/{NEW}")))
            .acting_as(&shop.owner)
            .json(json!({"role":role}))
            .await
            .assert_invalid(&["role"]);
        shop.make_main(&app, NEW, role, false)
            .await
            .assert_invalid(&["old_role"]);
    }
    assert_eq!(shop.fresh().await?.aliases.0, [NEW]);
    assert!(SiteDomainChange::latest(shop.site.id).await?.is_none());
    queue.assert_nothing_pushed();
    Ok(())
}

#[laravel::test]
async fn a_lost_setup_does_not_fail_an_unfamiliar_domain_change(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = support::owner().await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    update!(site {
        setup_status: SetupStatus::Running,
        setup_started_at: laravel::now().minus(4.hours()),
    })
    .await?;
    let id = change(&site, "running", "future", "serve").await?;
    let before = saved(id).await?;
    Box::pin(recovery::recover_lost_runs()).await?;
    assert_eq!(Site::find_or_fail(site.id).await?.setup_status, SetupStatus::Failed);
    assert_eq!(saved(id).await?, before);
    Ok(())
}

#[laravel::test]
async fn a_pause_in_checks_is_expected_only_while_the_change_is_open(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    health::check_all(&FakeHealthChecker::always(200)).await?;
    let path = format!("/sites/{}", site.public_id);
    for (state, role, during, after) in [
        ("queued", "serve", "unchecked", "unchecked"),
        ("future", "serve", "up", "unchecked"),
        ("running", "future", "up", "unchecked"),
        ("running", "serve", "up", "up"),
    ] {
        change(&site, state, role, "redirect").await?;
        for (minutes, expected) in [(6, during), (40, after)] {
            app.travel(minutes.minutes());
            app.get(&path)
                .acting_as(&owner)
                .await
                .assert_ok()
                .assert_inertia()
                .equals("site.status", expected);
        }
    }
    Ok(())
}

#[laravel::test]
async fn only_running_pauses_checks_without_an_update_time(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let mut sites = Vec::new();
    for state in ["queued", "running", "done", "failed"] {
        let (site, _) = support::site_with_releases(&team, 1).await?;
        let id = change(&site, state, "redirect", "serve").await?;
        db::query!("UPDATE site_domain_changes SET updated_at = NULL WHERE id = {id}")
            .update()
            .await?;
        create!(HealthCheck {
            site: &site,
            status_code: 200,
            response_ms: 42,
            checked_at: laravel::now(),
        })
        .await?;
        sites.push((site.id, state));
    }
    app.travel(6.minutes());
    let unchecked = health::Unchecked::of_team(team.id).await?;
    for (id, state) in sites {
        let expected = if state == "running" {
            SiteStatus::Up
        } else {
            SiteStatus::Unchecked
        };
        assert_eq!(unchecked.status(id, SiteStatus::Up), expected);
    }
    Ok(())
}

#[laravel::test]
async fn the_other_changes_and_tuning_can_read_the_site(app: Application) -> laravel::Result<()> {
    use crate::php_sites::{ask, live};
    use app::jobs::TuneServer;
    use app::models::{ServerTuning, ServerTuningSite, TunedState, TuningDirection};

    let _queue = queue::fake();
    let runner = support::FakeRemote::new().install(&app);
    let (owner, team) = support::owner().await?;
    let mut site = live(&team, "0.19.0").await?;
    let name = site.database_name();
    let password = laravel::str::random(32);
    let url = format!("postgres://{name}:{password}@127.0.0.1:5432/{name}");
    update!(site {
        database: "local",
        environment: format!("APP_KEY=kept\nDATABASE_URL={url}\nDB_CONNECTION=pgsql\nDB_URL=\"${{DATABASE_URL}}\"\n"),
    })
    .await?;
    let server = Server::find_or_fail(site.server_id).await?;
    let id = change(&site, "future", "serve", "redirect").await?;
    let before = saved(id).await?;
    let busy = "A deploy or another change of this site is running.";
    ask(&app, &owner, &site, "8.6")
        .await
        .assert_invalid_messages(&[("version", busy)]);
    assert!(site_redis::held(&site, &server).await?.unwrap().contains(busy));
    app.post(format!("/sites/{}/database/password", site.public_id))
        .signed_in_as(&owner)
        .json(json!({}))
        .await
        .assert_invalid_messages(&[("password", busy)]);
    let run = create!(ServerTuning {
        server_id: site.server_id,
        direction: TuningDirection::Use,
        actor: "Ada",
    })
    .await?;
    let row = create!(ServerTuningSite {
        tuning_id: run.id,
        site_id: Some(site.id),
        name: &site.name,
    })
    .await?;
    app.job(TuneServer { tuning_id: run.id }).await.assert_succeeded();
    let row = ServerTuningSite::find_or_fail(row.id).await?;
    assert_eq!(row.state, TunedState::Left);
    assert!(row.reason.unwrap().contains("another change was running"));
    assert!(runner.keys().is_empty());
    let (_, other) = support::owner().await?;
    let good = live(&other, "0.19.0").await?;
    assert!(
        site_redis::held(&good, &Server::find_or_fail(good.server_id).await?)
            .await?
            .is_none()
    );
    app.travel(46.minutes());
    assert!(site_redis::held(&site, &server).await?.is_none());
    ask(&app, &owner, &site, "8.6").await.assert_redirect();
    assert_eq!(saved(id).await?, before);
    Ok(())
}
