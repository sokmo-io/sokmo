//! The last pushes to the repository of a site, and why one of them started nothing.

use app::actions::push_history::{self, PushState, SeenPush};
use app::models::{BuildsOn, PushDecision, Release, SetupStatus, Site, SiteBuild, SitePush, Team, User};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::{db, queue};
use serde_json::json;

use crate::server_builds::{FIRST, SECOND, build_of, deliver, github, head, push, shop, team};

/// Another site of the team with the same repository and branch.
pub async fn beside(site: &Site, team: &Team) -> laravel::Result<Site> {
    let mut other = shop(team).await?;
    update!(other {
        repository: site.repository.as_str(),
        branch: site.branch.as_str(),
    })
    .await?;
    Ok(other)
}

pub async fn seen(user: &User, site: &Site) -> laravel::Result<Vec<SeenPush>> {
    push_history::recent(user, &Site::find_or_fail(site.id).await?).await
}

pub async fn last(user: &User, site: &Site) -> laravel::Result<SeenPush> {
    Ok(seen(user, site).await?.remove(0))
}

fn short(sha: &str) -> Option<String> {
    Some(sha[..7].to_owned())
}

/// Long after `builds_since`, and after every push of a test that says a smaller number.
pub fn at(seconds: i64) -> i64 {
    laravel::now().timestamp().as_second() + 3_600 + seconds
}

#[laravel::test]
async fn each_site_of_a_repository_has_its_own_decision(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let mut on_github = beside(&site, &team).await?;
    update!(on_github {
        builds_on: BuildsOn::Github
    })
    .await?;
    let mut staging = beside(&site, &team).await?;
    update!(staging { branch: "staging" }).await?;
    let unrelated = shop(&team).await?;

    let body = push(&site, &site.branch, FIRST, at(0));
    deliver(&app, "p-1", &body).await.assert_status(202);
    deliver(&app, "p-1", &body).await.assert_ok();

    for (site, decision, state) in [
        (&site, PushDecision::Taken, PushState::Started),
        (&on_github, PushDecision::GithubBuilds, PushState::Nothing),
        (&staging, PushDecision::OtherBranch, PushState::Nothing),
    ] {
        let pushes = seen(&user, site).await?;
        assert_eq!(pushes.len(), 1, "{decision:?}");
        assert_eq!((pushes[0].decision, pushes[0].state), (decision, state));
        assert_eq!(pushes[0].ref_name, "main");
        assert_eq!(pushes[0].sha, short(FIRST));
    }
    assert_eq!(
        last(&user, &staging).await?.text,
        "This push went to main. The site deploys staging."
    );
    assert!(seen(&user, &unrelated).await?.is_empty());

    // Nothing that a person wrote, and no person.
    let rows: Vec<(String,)> = db::query!("SELECT lower(to_jsonb(site_pushes)::text) FROM site_pushes")
        .select_as()
        .await?;
    assert_eq!(rows.len(), 3);
    for (row,) in rows {
        assert!(
            !row.contains("ada") && !row.contains("change") && !row.contains("words"),
            "{row}"
        );
    }
    Ok(())
}

#[laravel::test]
async fn a_push_that_starts_nothing_says_why_and_counts_once(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let gone = |branch: &str| {
        let mut body: serde_json::Value = serde_json::from_str(&push(&site, branch, FIRST, at(0))).unwrap();
        body["deleted"] = json!(true);
        body["head_commit"] = json!(null);
        body["after"] = json!("0".repeat(40));
        body.to_string()
    };
    let tag = push(&site, "x", FIRST, at(0)).replace("refs/heads/x", "refs/tags/v1.0");
    for (delivery, body, name, decision, sha, text) in [
        (
            "other",
            push(&site, "feature/a", FIRST, at(0)),
            "feature/a",
            PushDecision::OtherBranch,
            short(FIRST),
            "The site deploys main.",
        ),
        (
            "gone",
            gone("main"),
            "main",
            PushDecision::BranchDeleted,
            None,
            "Push it again, or choose another branch",
        ),
        (
            "gone-other",
            gone("old"),
            "old",
            PushDecision::BranchDeleted,
            None,
            "The site deploys main.",
        ),
        (
            "tag",
            tag,
            "v1.0",
            PushDecision::Tag,
            short(FIRST),
            "Sokmo deploys the branch main.",
        ),
    ] {
        for _ in 0..2 {
            deliver(&app, delivery, &body).await.assert_ok();
        }
        let push = last(&user, &site).await?;
        assert_eq!((push.ref_name.as_str(), push.decision), (name, decision));
        assert_eq!((push.sha, push.state), (sha, PushState::Nothing));
        assert!(push.text.contains(text), "{}", push.text);
    }
    assert_eq!(seen(&user, &site).await?.len(), 4);
    assert_eq!(SiteBuild::query().count().await?, 0);
    Ok(())
}

#[laravel::test]
async fn late_and_repeated_commits_and_sites_that_take_none_are_told_apart(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    // A push that is told twice has the same second.
    let start = at(0);
    for (delivery, sha, seconds, decision) in [
        ("p-1", SECOND, 10, PushDecision::Taken),
        ("p-0", FIRST, 0, PushDecision::Older),
        ("p-2", SECOND, 10, PushDecision::Known),
    ] {
        deliver(&app, delivery, &push(&site, "main", sha, start + seconds)).await;
        assert_eq!(last(&user, &site).await?.decision, decision, "{delivery}");
    }

    update!(site {
        removing_at: Some(laravel::now().timestamp())
    })
    .await?;
    deliver(&app, "p-3", &push(&site, "main", FIRST, at(20)))
        .await
        .assert_ok();
    assert_eq!(last(&user, &site).await?.decision, PushDecision::Removing);

    update!(site {
        removing_at: None::<Timestamp>
    })
    .await?;
    let id = site.id.cast_signed();
    db::query!("UPDATE sites SET runtime = 'future' WHERE id = {id}")
        .update()
        .await?;
    deliver(&app, "p-4", &push(&site, "main", FIRST, at(30)))
        .await
        .assert_ok();
    assert_eq!(last(&user, &site).await?.decision, PushDecision::SiteUnknown);
    assert_eq!(SiteBuild::query().count().await?, 1);
    Ok(())
}

#[laravel::test]
async fn a_push_that_waits_says_for_what_and_then_what_came_of_it(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    update!(site {
        current_release_id: None::<u64>,
        setup_status: SetupStatus::Running,
    })
    .await?;
    deliver(&app, "p-1", &push(&site, "main", FIRST, at(0)))
        .await
        .assert_status(202);
    let waits = async |text: &str| -> laravel::Result<()> {
        let push = last(&user, &site).await?;
        assert_eq!(push.state, PushState::Waiting);
        assert!(push.text.contains(text), "{}", push.text);
        Ok(())
    };
    waits("The site is not set up yet.").await?;
    update!(Site::query().filter(Site::id.eq(site.id)) { setup_status: SetupStatus::Failed }).await?;
    waits("The setup of this site failed.").await?;

    // Another commit takes its place before it had its turn.
    deliver(&app, "p-2", &push(&site, "main", SECOND, at(10)))
        .await
        .assert_status(202);
    update!(Site::query().filter(Site::id.eq(site.id)) { setup_status: SetupStatus::Ok }).await?;
    waits("waits for its turn").await?;
    app::actions::server_builds::begin(site.id).await?;
    let pushes = seen(&user, &site).await?;
    assert_eq!(
        (pushes[0].sha.clone(), pushes[0].state),
        (short(SECOND), PushState::Started)
    );
    assert_eq!(
        (pushes[1].sha.clone(), pushes[1].state),
        (short(FIRST), PushState::Nothing)
    );
    assert!(
        pushes[1].text.contains("A newer commit took its place"),
        "{}",
        pushes[1].text
    );
    build_of(&site).await?;
    Ok(())
}

#[laravel::test]
async fn a_push_that_only_github_can_place_says_so(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    let now = laravel::now().timestamp();
    update!(site { builds_since: now }).await?;
    let (_, http) = github(&app);
    http.fail("offline");
    deliver(&app, "p-1", &push(&site, "main", FIRST, now.as_second()))
        .await
        .assert_status(202);
    let push = last(&user, &site).await?;
    assert_eq!(push.state, PushState::Waiting);
    assert!(push.text.contains("until GitHub says"), "{}", push.text);

    head(&http, FIRST);
    app::actions::server_builds::begin(site.id).await?;
    assert_eq!(last(&user, &site).await?.state, PushState::Started);
    Ok(())
}

#[laravel::test]
async fn a_build_of_github_actions_counts_from_the_push_on(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    update!(site {
        builds_on: BuildsOn::Github
    })
    .await?;
    let release = async |artifact_id: u64, created_at: Timestamp| {
        create!(Release {
            site_id: site.id,
            sha: FIRST,
            github_artifact_id: artifact_id,
            build_id: artifact_id,
            message: "A change",
            path: "/x",
            created_at,
        })
        .await
    };
    create!(SitePush {
        site_id: site.id,
        delivery_id: "before",
        ref_name: "other",
        decision: PushDecision::OtherBranch,
        received_at: laravel::now().minus(2.days()).timestamp(),
    })
    .await?;
    // The same commit from long ago is not what this push did.
    release(1, laravel::now().minus(1.days()).timestamp()).await?;
    deliver(&app, "p-1", &push(&site, "main", FIRST, at(0)))
        .await
        .assert_ok();
    let push = last(&user, &site).await?;
    assert_eq!(push.state, PushState::Nothing);
    assert!(push.text.contains("Check the Actions tab"), "{}", push.text);
    release(2, laravel::now().plus(1.minutes()).timestamp()).await?;
    assert_eq!(last(&user, &site).await?.state, PushState::Started);
    Ok(())
}

#[laravel::test]
async fn another_site_with_an_unreadable_environment_does_not_stop_a_push(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, team) = team().await?;
    let site = shop(&team).await?;
    let staging = beside(&site, &team).await?;
    let neighbour = beside(&site, &team).await?;
    let other = staging.id.cast_signed();
    let same = neighbour.id.cast_signed();
    db::query!("UPDATE sites SET branch = 'staging', environment = 'not a payload' WHERE id = {other}")
        .update()
        .await?;
    db::query!("UPDATE sites SET environment = 'not a payload' WHERE id = {same}")
        .update()
        .await?;

    deliver(&app, "p-1", &push(&site, "main", FIRST, at(0)))
        .await
        .assert_status(202);
    build_of(&site).await?;
    let ignored = SitePush::first_where(SitePush::site_id.eq(staging.id)).await?.unwrap();
    assert_eq!(ignored.decision, PushDecision::OtherBranch);
    let missed = SitePush::first_where(SitePush::site_id.eq(neighbour.id))
        .await?
        .unwrap();
    assert_eq!(missed.decision, PushDecision::Unreadable);
    Ok(())
}

#[laravel::test]
async fn the_build_is_there_before_history_is_written(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    db::query!(
        "CREATE FUNCTION after_build() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN
             IF NOT EXISTS (SELECT FROM site_builds WHERE site_id = NEW.site_id) THEN RETURN NULL; END IF;
             RETURN NEW;
         END $$"
    )
    .statement()
    .await?;
    db::query!("CREATE TRIGGER after_build BEFORE INSERT ON site_pushes FOR EACH ROW EXECUTE FUNCTION after_build()")
        .statement()
        .await?;

    deliver(&app, "p-1", &push(&site, "main", FIRST, at(0)))
        .await
        .assert_status(202);
    assert_eq!(last(&user, &site).await?.state, PushState::Started);
    Ok(())
}

#[laravel::test]
async fn a_second_delivery_keeps_the_time_and_the_build_from_github(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    update!(site {
        builds_on: BuildsOn::Github
    })
    .await?;
    let body = push(&site, "main", FIRST, at(0));
    deliver(&app, "p-1", &body).await.assert_ok();
    let received = last(&user, &site).await?.received_at;
    app.travel(5.minutes());
    create!(Release {
        site_id: site.id,
        sha: FIRST,
        github_artifact_id: 42_u64,
        build_id: 42_u64,
        message: "A change",
        path: "/x",
        created_at: laravel::now().timestamp(),
    })
    .await?;
    app.travel(5.minutes());
    deliver(&app, "p-1", &body).await.assert_ok();
    let again = last(&user, &site).await?;
    assert_eq!(again.received_at, received);
    assert_eq!(again.state, PushState::Started);
    assert!(again.text.contains("GitHub Actions built"), "{}", again.text);
    Ok(())
}

#[laravel::test]
async fn a_push_given_up_before_the_build_leads_to_its_deployment(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let (_, http) = github(&app);
    let second = at(0);
    deliver(&app, "p-1", &push(&site, "main", FIRST, second))
        .await
        .assert_status(202);
    http.fail("timed out");
    deliver(&app, "p-2", &push(&site, "main", SECOND, second))
        .await
        .assert_status(202);
    app.travel(121.minutes());
    http.fail("timed out");
    app::actions::server_builds::begin(site.id).await?;

    let build = build_of(&site).await?;
    assert!(build.problem.as_ref().unwrap().text.contains("nothing was built"));
    let push = last(&user, &site).await?;
    assert_eq!((push.sha, push.state), (short(SECOND), PushState::Started));
    assert!(push.text.contains("began a deploy"), "{}", push.text);
    Ok(())
}

#[laravel::test]
async fn a_server_build_does_not_count_as_a_build_from_github(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    update!(site {
        builds_on: BuildsOn::Github
    })
    .await?;
    deliver(&app, "p-1", &push(&site, "main", FIRST, at(0)))
        .await
        .assert_ok();
    update!(site {
        builds_on: BuildsOn::Server
    })
    .await?;
    crate::server_builds::queued(&site, FIRST).await?;
    let push = last(&user, &site).await?;
    assert_eq!(push.state, PushState::Nothing);
    assert!(!push.text.contains("GitHub Actions built"), "{}", push.text);
    Ok(())
}

#[laravel::test]
async fn a_push_on_an_unknown_server_needs_an_update(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let id = site.server_id.cast_signed();
    db::query!("UPDATE servers SET status = 'hibernating' WHERE id = {id}")
        .update()
        .await?;
    deliver(&app, "p-1", &push(&site, "main", FIRST, at(0)))
        .await
        .assert_status(202);
    let push = last(&user, &site).await?;
    assert_eq!(push.state, PushState::Waiting);
    assert!(push.text.contains("Update the panel first"), "{}", push.text);
    assert!(!push.text.contains("every minute"), "{}", push.text);
    Ok(())
}

#[laravel::test]
async fn a_push_with_an_unknown_setup_needs_an_update(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    let id = site.id.cast_signed();
    db::query!("UPDATE sites SET setup_status = 'dreaming' WHERE id = {id}")
        .update()
        .await?;
    deliver(&app, "p-1", &push(&site, "main", FIRST, at(0)))
        .await
        .assert_status(202);
    let site = Site::find_or_fail(site.id).await?;
    let push = last(&user, &site).await?;
    assert_eq!(push.state, PushState::Waiting);
    assert!(push.text.contains("Update Sokmo"), "{}", push.text);
    Ok(())
}

/// Git shortens a commit to seven characters, and two can begin with the same ones.
#[laravel::test]
async fn commits_that_begin_alike_are_told_apart(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let mut site = shop(&team).await?;
    update!(site {
        current_release_id: None::<u64>,
        setup_status: SetupStatus::Running,
    })
    .await?;
    let alike = format!("{}{}", &FIRST[..7], "f".repeat(33));
    for (delivery, sha, seconds) in [("p-1", FIRST, 0), ("p-2", alike.as_str(), 10)] {
        deliver(&app, delivery, &push(&site, "main", sha, at(seconds)))
            .await
            .assert_status(202);
    }
    // The page read the site before these pushes came.
    assert!(site.next_push.is_none());
    let states: Vec<_> = push_history::recent(&user, &site)
        .await?
        .iter()
        .map(|push| push.state)
        .collect();
    assert_eq!(states, [PushState::Waiting, PushState::Nothing]);
    Ok(())
}

#[laravel::test]
async fn the_deployments_page_shows_the_pushes_and_other_tabs_do_not_ask(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = team().await?;
    let site = shop(&team).await?;
    deliver(&app, "p-1", &push(&site, "next", FIRST, at(0)))
        .await
        .assert_ok();
    let page = format!("/sites/{}", site.public_id);
    app.get(format!("{page}/deployments"))
        .acting_as(&user)
        .await
        .assert_inertia()
        .has_count("pushes", 1)
        .equals("pushes.0.sha", &FIRST[..7])
        .equals("pushes.0.state", "nothing")
        .equals("pushes.0.text", "This push went to next. The site deploys main.");
    app.get(page)
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("pushes", json!(null));
    Ok(())
}
