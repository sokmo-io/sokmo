//! What the server says about the databases beside a site's own: which job made a copy, what a restore that was
//! cut off left there, and which copies go with the site.

use super::restores::{Restores, answer, forgetful, unreadable};
use crate::support::backups::*;
use crate::support::s3::local_storage;
use app::actions::{restore_leftovers, restore_tests, restores};
use app::jobs::ClearLeftovers;
use app::models::{
    AuditLog, BackupRestore, LeftoverReason, RestoreLeftover, RestorePurpose, RestoreStatus, Server, ServerRole, Site,
    VisitorAnswer, VisitorChoice, VisitorQuestion,
};
use app::services::public_http::Resolver;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use sokmo_engine::copies::{
    AskCopies, COPIES_NOT_CONFIRMED, ClearJob, DropDatabase, MOST_COPIES, NO_SUCH_DATABASE, OTHERS_OF_ROLE, RECORD_GONE,
};
use sokmo_engine::job::JobWork;
use sokmo_engine::{FakeResponse, FakeRunner};

const NEW: &str = "0.17.0";
/// The job that made the copies which no restore of these tests made.
const MADE_BY: &str = "019b4d3c-7a00-7c3e-9b1a-0123456789ab";

/// Its server has an agent that says which copies there are.
async fn on_new_agent(it: &Restores) -> laravel::Result<Server> {
    let mut server = Server::find_or_fail(it.world.site.server_id).await?;
    update!(server { agent_version: NEW }).await?;
    Ok(server)
}

#[laravel::test(app = local_storage)]
async fn only_a_copy_of_a_recent_agent_opens_to_people(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let mut old = Box::pin(it.ready_on("0.23.0")).await?;
    assert!(!old.opens_to_people);
    update!(old {
        status: RestoreStatus::Removed,
        finished_at: Some(laravel::now().timestamp())
    })
    .await?;
    let new = Box::pin(it.ready_on("0.24.0")).await?;
    assert!(new.opens_to_people);
    // A later job does not change what the copy is.
    Box::pin(it.switch(&new)).await.assert_redirect();
    Box::pin(it.sent()).await?;
    assert!(it.latest().await?.opens_to_people);
    Ok(())
}

/// Another job updates the agent for longer than a restore waits, so the version in the panel is the one from before.
#[laravel::test(app = local_storage)]
async fn a_copy_opens_to_people_by_the_agent_that_made_it(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    Box::pin(it.requested()).await?;
    let mut server = on_new_agent(&it).await?;
    update!(server {
        agent_version: "0.23.0"
    })
    .await?;
    let lock = laravel::cache::lock(&format!("server:{}:agent-update", server.id), 15.minutes())?;
    assert!(lock.acquire().await?);
    let runner = FakeRunner::new();
    let slow = "tuning_errors=1\nsokmo-agent 0.24.0 protocol 1 configured";
    runner.on_key("agent.version", FakeResponse::ok().stdout(slow));
    runner.on_key("db.copies", copies(json!({ "live": true, "copies": [] })));
    runner.on_key("job.start", answer("running", "preparing", r#","problem":null"#));
    let later = async {
        while !runner.keys().iter().any(|key| key == "agent.version") {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        tokio::time::pause();
        tokio::time::advance(std::time::Duration::from_mins(5)).await;
        tokio::time::resume();
    };
    let (sent, ()) = tokio::join!(Box::pin(it.advance(&runner)), later);
    let (restore, _) = sent?;
    assert!(restore.job_id.is_some(), "{:?}", restore.error);
    assert!(restore.opens_to_people);
    assert_eq!(
        Server::find_or_fail(server.id).await?.agent_version.as_deref(),
        Some("0.23.0")
    );
    Ok(())
}

fn copies(list: serde_json::Value) -> FakeResponse {
    FakeResponse::ok().stdout(list.to_string())
}

/// Its agent is new, and it has no record of the job any more.
fn new_and_forgetful() -> FakeRunner {
    let runner = server(NEW);
    runner.on_key("job.status", unknown());
    runner
}

/// A server with this one copy, which this job made.
fn has_copy(runner: FakeRunner, name: &str, job: &str) -> FakeRunner {
    let copy = json!({ "name": name, "job": job, "bytes": 2048 });
    runner.on_key("db.copies", copies(json!({ "live": true, "copies": [copy] })));
    runner
}

/// A copy as a dialog sends it back.
fn made(name: &str) -> serde_json::Value {
    json!({ "name": name, "job": MADE_BY })
}

/// What the agent answers to a removal: the names of the databases that are gone.
fn removed(names: &[&str]) -> FakeResponse {
    copies(json!({ "databases": names }))
}

fn stops_unreadable(runner: &FakeRunner) {
    let damaged = "Error: Damaged job status\n\nCaused by:\n    EOF while parsing a value at line 1 column 0";
    runner.on_key("job.stop", FakeResponse::exit(1).stderr(damaged));
}

fn read<T: serde::de::DeserializeOwned>(runner: &FakeRunner, key: &str) -> T {
    let history = runner.history();
    let command = history.iter().rfind(|command| command.key == key).expect(key);
    serde_json::from_slice(command.stdin.as_deref().expect("a request")).expect("a request")
}

async fn lost(it: &Restores) -> laravel::Result<BackupRestore> {
    Box::pin(it.requested()).await?;
    Box::pin(it.sent()).await?;
    it.world.app.travel(2.hours());
    it.latest().await
}

/// A person or another panel can give a database any name.
#[laravel::test(app = local_storage)]
async fn a_name_without_the_mark_of_this_job_ends_no_restore(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let restore = Box::pin(lost(&it)).await?;
    let (site, job) = (&it.world.site, restore.job_id.unwrap().to_string());
    let another = laravel::str::uuid7().to_string();
    for comment in [
        String::new(),
        "a note of a person".into(),
        format!("sokmo:{another}:{job}"),
        format!("sokmo:{}:{another}", site.public_id),
    ] {
        let runner = forgetful();
        let lines = FakeResponse::ok()
            .stdout(format!("{}|", site.database_name()))
            .stdout(format!("{}|{comment}", restore.restored_name));
        runner.on_key("site.database.names", lines);
        let (unsure, _) = Box::pin(it.advance(&runner)).await?;
        assert_eq!(unsure.status, RestoreStatus::Restoring, "{comment}");
        let error = unsure.error.unwrap();
        assert!(error.contains("does not know how it ended"), "{error}");
        assert!(error.contains("this restore did not make it"), "{error}");
    }

    // Stop leaves that database alone too.
    let runner = forgetful();
    runner.on_key("job.stop", unknown());
    let lines = FakeResponse::ok()
        .stdout(format!("{}|", site.database_name()))
        .stdout(format!("{}|", restore.restored_name));
    runner.on_key("site.database.names", lines);
    remote(&runner).install(&it.world.app);
    Box::pin(it.delete(&restore, "/run")).await.assert_redirect();
    let stopped = it.latest().await?;
    assert_eq!(stopped.status, RestoreStatus::Stopped);
    let error = stopped.error.unwrap();
    assert!(
        error.contains(&restore.restored_name) && error.contains("so it stays there"),
        "{error}"
    );
    assert!(!runner.keys().iter().any(|key| key == "job.start"));
    Ok(())
}

/// The login of a site cannot read the names on another server, and the agent there can.
#[laravel::test(app = local_storage)]
async fn a_database_server_says_which_job_made_a_copy(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let ready = Box::pin(it.ready()).await?;
    let server = Server::find_or_fail(it.world.site.server_id).await?;
    let mut site = Site::find_or_fail(it.world.site.id).await?;
    update!(site {
        database: "server",
        database_server_id: Some(server.id)
    })
    .await?;
    Box::pin(it.switch(&ready)).await.assert_redirect();
    Box::pin(it.sent()).await?;
    it.world.app.travel(2.hours());
    Box::pin(on_new_agent(&it)).await?;
    let switching = it.latest().await?;
    let (kept, job) = (switching.kept_name.unwrap(), switching.job_id.unwrap().to_string());

    let working = new_and_forgetful();
    let copy = json!({ "name": kept, "job": job, "bytes": null });
    let said = json!({ "live": true, "copies": [copy], "working": true });
    working.on_key("db.copies", copies(said));
    let (waits, _) = Box::pin(it.advance(&working)).await?;
    assert_eq!((waits.status, waits.unsure_since), (RestoreStatus::Switching, None));
    let asked: AskCopies = read(&working, "db.copies");
    assert_eq!(
        (asked.job, asked.database),
        (Some(job.clone()), site.database_identity())
    );

    let by_another = has_copy(new_and_forgetful(), &kept, &laravel::str::uuid7().to_string());
    let (unsure, _) = Box::pin(it.advance(&by_another)).await?;
    assert!(unsure.unsure_switch(), "{:?}", unsure.error);

    let (live, _) = Box::pin(it.advance(&has_copy(new_and_forgetful(), &kept, &job))).await?;
    assert_eq!((live.status, live.error), (RestoreStatus::Live, None));
    Ok(())
}

/// Nobody heard how the restore ended, so only the copy of this one may go.
#[laravel::test(app = local_storage)]
async fn stop_names_the_job_whose_copy_goes(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let restore = Box::pin(lost(&it)).await?;
    let runner = unreadable("failed");
    stops_unreadable(&runner);
    remote(&runner).install(&it.world.app);
    Box::pin(it.delete(&restore, "/run")).await.assert_redirect();
    let removing = it.latest().await?;
    assert_eq!(
        (removing.status, removing.made_by),
        (RestoreStatus::Removing, restore.job_id)
    );
    // An older agent cannot compare the job, so it is not asked, and the page says what is missing.
    for _ in 0..2 {
        let old = server("0.16.0");
        let (waits, _) = Box::pin(it.advance(&old)).await?;
        assert!(!old.keys().iter().any(|key| key == "job.start"));
        assert_eq!(
            (waits.status, waits.job_id, waits.claimed_at),
            (RestoreStatus::Removing, None, None)
        );
        let error = waits.error.unwrap();
        assert!(error.contains("0.17.0 or later"), "{error}");
        it.world.app.travel(1.minute());
    }
    let made_by = |runner: &FakeRunner| match sent_request(runner).work {
        JobWork::RemoveCopy { job, .. } => job,
        _ => panic!("not the removal of the copy"),
    };
    let new = server(NEW);
    new.on_key("db.copies", copies(json!({ "live": true, "copies": [] })));
    new.on_key("job.start", answer("running", "preparing", r#","problem":null"#));
    Box::pin(it.advance(&new)).await?;
    assert_eq!(made_by(&new), restore.job_id.map(|job| job.to_string()));
    Ok(())
}

/// Stop asked for it before Sokmo remembered the job, so nobody knows whether the copy is of this restore.
#[laravel::test(app = local_storage)]
async fn a_cleanup_without_the_number_of_its_job_removes_no_copy(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let mut restore = Box::pin(lost(&it)).await?;
    update!(restore {
        status: RestoreStatus::Removing,
        job_id: None::<laravel::str::Uuid>,
        sent_at: None::<laravel::time::Timestamp>
    })
    .await?;
    let old = server("0.16.0");
    let (waits, _) = Box::pin(it.advance(&old)).await?;
    assert_eq!(waits.status, RestoreStatus::Removing);
    assert!(waits.error.unwrap().contains("0.17.0 or later"));

    let new = server(NEW);
    let (stays, _) = Box::pin(it.advance(&new)).await?;
    for runner in [&old, &new] {
        assert!(!runner.keys().iter().any(|key| key == "job.start"));
    }
    assert_eq!(stays.status, RestoreStatus::Stopped);
    let error = stays.error.unwrap();
    assert!(
        error.contains(&restore.restored_name) && error.contains("stays there"),
        "{error}"
    );
    Ok(())
}

async fn left() -> laravel::Result<Vec<RestoreLeftover>> {
    RestoreLeftover::query().order_by(RestoreLeftover::id).get().await
}

/// What the minute's job hears from a server that answers this.
async fn cleared(it: &Restores, answer: Option<FakeResponse>) -> laravel::Result<FakeRunner> {
    let runner = FakeRunner::new();
    if let Some(answer) = answer {
        runner.on_key("job.clear", answer);
    }
    Box::pin(restore_leftovers::clear(&remote(&runner), it.world.site.server_id)).await?;
    Ok(runner)
}

fn state(word: &str) -> Option<FakeResponse> {
    Some(FakeResponse::ok().stdout(format!(r#"{{"state":"{word}"}}"#)))
}

#[laravel::test(app = local_storage)]
async fn what_a_lost_restore_left_is_asked_about_until_it_is_gone(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let restore = Box::pin(lost(&it)).await?;
    Box::pin(it.advance(&unreadable("failed"))).await?;
    Box::pin(it.advance(&unreadable("failed"))).await?;
    let rows = left().await?;
    assert_eq!(rows.len(), 1);
    assert_eq!((Some(rows[0].job_id), rows[0].reason), (restore.job_id, None));

    // It stays known after Stop.
    let runner = unreadable("failed");
    stops_unreadable(&runner);
    remote(&runner).install(&it.world.app);
    Box::pin(it.delete(&restore, "/run")).await.assert_redirect();
    assert_eq!(left().await?.len(), 1);
    Box::pin(restore_leftovers::move_along()).await?;
    it.world.queue.assert_pushed_times::<ClearLeftovers>(1);

    let page = async || {
        let page = it.world.app.get(format!("/sites/{}/backups", it.world.site.public_id));
        let page = Box::pin(page.acting_as(&it.world.owner).into_future()).await;
        page.assert_ok().assert_inertia().page().props["backups"]["leftovers"].clone()
    };
    assert_eq!(page().await, json!([]));
    // An older agent is not asked.
    let old = Box::pin(cleared(&it, None)).await?;
    assert!(old.history().is_empty());
    let name = format!("sokmo_restore_{}", restore.job_id.unwrap().simple());
    let server = Server::find_or_fail(it.world.site.server_id).await?.name;
    assert_eq!(
        page().await,
        json!([{ "name": name, "server": server, "reason": "old_agent" }])
    );

    Box::pin(on_new_agent(&it)).await?;
    for (answer, reason) in [
        (state("working"), LeftoverReason::Working),
        (state("unproven"), LeftoverReason::Unproven),
        (state("a word of tomorrow"), LeftoverReason::Unproven),
        (Some(FakeResponse::exit(255)), LeftoverReason::Silent),
    ] {
        let runner = Box::pin(cleared(&it, answer)).await?;
        let asked: ClearJob = read(&runner, "job.clear");
        assert_eq!(Some(asked.id), restore.job_id.map(|job| job.to_string()));
        assert_eq!(asked.database, it.world.site.database_identity());
        assert_eq!(left().await?[0].reason, Some(reason));
    }
    // After an hour it asks once an hour.
    it.world.app.travel(61.minutes());
    Box::pin(cleared(&it, state("unproven"))).await?;
    assert!(Box::pin(cleared(&it, None)).await?.history().is_empty());
    it.world.app.travel(61.minutes());
    Box::pin(cleared(&it, state("gone"))).await?;
    assert!(left().await?.is_empty() && page().await == json!([]));
    Ok(())
}

/// The server lost the record before the panel asked for the first time. The job can have begun all the same.
#[laravel::test(app = local_storage)]
async fn a_job_that_vanished_at_once_leaves_its_number_until_the_server_says_there_is_nothing(
    app: Application,
) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let vanished = async |said: Option<serde_json::Value>| -> laravel::Result<(BackupRestore, usize)> {
        RestoreLeftover::query().delete().await?;
        Box::pin(it.requested()).await?;
        Box::pin(it.sent()).await?;
        it.world.app.travel(4.minutes());
        let runner = if said.is_some() {
            new_and_forgetful()
        } else {
            forgetful()
        };
        if let Some(mut said) = said {
            let job = it.latest().await?.job_id.unwrap();
            if said["unfinished"] == true {
                said["unfinished"] = json!([job]);
            }
            Box::pin(on_new_agent(&it)).await?;
            runner.on_key("db.copies", copies(said));
        } else {
            let own = format!("{}|", it.world.site.database_name());
            runner.on_key("site.database.names", FakeResponse::ok().stdout(own));
        }
        let (restore, _) = Box::pin(it.advance(&runner)).await?;
        Ok((restore, left().await?.len()))
    };
    let (none, rows) = vanished(Some(json!({ "live": true, "copies": [] }))).await?;
    assert_eq!((none.status, rows), (RestoreStatus::Failed, 0));
    assert!(none.error.unwrap().contains("never started"));
    // An older agent does not say it.
    let (_, rows) = vanished(None).await?;
    assert_eq!(rows, 1);
    let (began, rows) = vanished(Some(json!({ "live": true, "copies": [], "unfinished": true }))).await?;
    assert_eq!(rows, 1);
    assert!(!began.error.unwrap().contains("never started"));
    Ok(())
}

/// Two workers can see at once that a job has no record.
#[laravel::test(app = local_storage)]
async fn two_that_remember_the_same_job_do_not_disturb_each_other(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let restore = Box::pin(lost(&it)).await?;
    let (lost, resolver) = (remote(&unreadable("failed")), Resolver::default());
    let ask = || Box::pin(restores::advance(&lost, &resolver, restore.id));
    let (one, two) = tokio::join!(ask(), ask());
    one?;
    two?;
    assert_eq!(left().await?.len(), 1);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn what_a_site_in_an_unknown_language_left_is_for_the_newer_version(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    Box::pin(lost(&it)).await?;
    Box::pin(it.advance(&unreadable("failed"))).await?;
    Box::pin(on_new_agent(&it)).await?;
    let id = it.world.site.id.cast_signed();
    let speaks = async |language: &str| {
        laravel::db::query!("UPDATE sites SET runtime = {language} WHERE id = {id}")
            .update()
            .await
    };
    speaks("future").await?;
    let runner = Box::pin(cleared(&it, state("gone"))).await?;
    assert!(runner.keys().is_empty());
    assert_eq!(left().await?.len(), 1);
    speaks("php").await?;
    Box::pin(cleared(&it, state("gone"))).await?;
    assert!(left().await?.is_empty());
    Ok(())
}

/// Its site went with the databases, so the server knows neither.
#[laravel::test(app = local_storage)]
async fn what_a_removed_site_left_is_forgotten_when_the_server_has_no_such_site(
    app: Application,
) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    Box::pin(lost(&it)).await?;
    Box::pin(it.advance(&unreadable("failed"))).await?;
    Box::pin(on_new_agent(&it)).await?;
    let refused = || Some(FakeResponse::exit(1).stderr(format!("Error: {NO_SUCH_DATABASE}")));
    Box::pin(cleared(&it, refused())).await?;
    assert_eq!(left().await?[0].reason, Some(LeftoverReason::Silent));
    update!(RestoreLeftover::query() { site_id: None::<u64> }).await?;
    Box::pin(cleared(&it, refused())).await?;
    assert!(left().await?.is_empty());
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_test_that_made_way_without_a_word_leaves_its_number(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    Box::pin(restore_tests::start_now(&it.world.owner, &it.world.site)).await?;
    Box::pin(it.sent()).await?;
    let job = it.latest().await?.job_id;
    let runner = FakeRunner::new();
    runner.on_key("job.stop", unknown());
    Box::pin(restore_tests::make_way(&remote(&runner), &[it.world.site.server_id])).await?;
    assert_eq!(it.latest().await?.job_id, None);
    assert_eq!(
        left().await?.iter().map(|left| Some(left.job_id)).collect::<Vec<_>>(),
        [job]
    );

    // The next one ends without a record.
    Box::pin(it.sent()).await?;
    it.world.app.travel(4.hours());
    let test = it.latest().await?;
    Box::pin(restores::advance(
        &remote(&unreadable("failed")),
        &Resolver::default(),
        test.id,
    ))
    .await?;
    assert_eq!(it.latest().await?.status, RestoreStatus::NotRun);
    assert_eq!(left().await?.len(), 2);
    Ok(())
}

/// Nobody knows whether the switch happened, and somebody made a database with the other name.
#[laravel::test(app = local_storage)]
async fn both_names_of_an_unclear_switch_are_confirmed_when_both_are_there(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let mut site = Site::find_or_fail(it.world.site.id).await?;
    update!(site { database: "local" }).await?;
    let ready = Box::pin(it.ready()).await?;
    Box::pin(it.switch(&ready)).await.assert_redirect();
    Box::pin(it.sent()).await?;
    it.world.app.travel(2.hours());
    Box::pin(it.advance(&forgetful())).await?;
    let unsure = it.latest().await?;
    assert!(unsure.unsure_switch());
    Box::pin(on_new_agent(&it)).await?;
    let names = [unsure.kept_name.clone().unwrap(), unsure.restored_name.clone()];
    let either = unsure.copies_named();
    // Before the switch one of them has the number of the restore, and after it the other has that of the switch.
    let made: serde_json::Map<_, _> = unsure
        .made()
        .into_iter()
        .map(|copy| (copy.name, json!(copy.job)))
        .collect();
    assert_eq!(made.len(), 2);
    assert_eq!(made[&names[0]], json!(unsure.job_id));
    let of = |names: &[String]| {
        let names = names.iter();
        names
            .map(|name| json!({ "name": name, "job": made[name] }))
            .collect::<Vec<_>>()
    };
    let has = |names: &[String]| {
        let one = |name: &String| json!({ "name": name, "job": made[name], "bytes": 1 });
        let runner = server(NEW);
        let list: Vec<_> = names.iter().map(one).collect();
        runner.on_key("db.copies", copies(json!({ "live": true, "copies": list })));
        runner
    };
    // One of them is what the page already says.
    assert_eq!(
        asked_by_the_dialog(&it, &has(&names[..1])).await,
        json!({ "copies": [], "known": { "bytes": 1 }, "both": false, "too_many": false })
    );
    let shown = asked_by_the_dialog(&it, &has(&names)).await;
    assert_eq!(shown["both"], true);
    assert_eq!(shown["copies"].as_array().unwrap().len(), 2, "{shown}");

    let delete = async |others: &[String]| {
        let body = json!({ "confirmation": site.name, "drop_database": true, "forget": false,
            "database_copy": either, "database_copies": of(others) });
        Box::pin(it.delete_with(&format!("/sites/{}", site.public_id), body)).await
    };
    // The answer of before said that there is one of the two.
    delete(&[]).await.assert_redirect();
    let runner = has(&names);
    let stays = Box::pin(it.removal_job(&runner))
        .await?
        .expect("the site is still there");
    let error = stays.removal_error.unwrap();
    assert!(names.iter().all(|name| error.contains(name.as_str())), "{error}");
    assert!(!runner.keys().iter().any(|key| key == "site.remove"));

    delete(&names).await.assert_redirect();
    let runner = has(&names);
    assert!(Box::pin(it.removal_job(&runner)).await?.is_none());
    let agreed: serde_json::Value = read(&runner, "site.remove");
    assert_eq!(agreed["copies"], json!(of(&names)));
    Ok(())
}

/// More of them do not fit into one request.
#[laravel::test(app = local_storage)]
async fn more_copies_than_the_limit_are_not_offered_and_not_taken(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let mut site = Site::find_or_fail(it.world.site.id).await?;
    update!(site { database: "local" }).await?;
    let ready = Box::pin(it.ready()).await?;
    Box::pin(on_new_agent(&it)).await?;
    let mut names: Vec<String> = (0..MOST_COPIES).map(|n| format!("shop_copy_{n}")).collect();
    let has = |names: &[String]| {
        let mut list: Vec<_> = names.iter().map(|name| made(name)).collect();
        list.extend(ready.made().iter().map(|copy| json!(copy)));
        list
    };
    let said = |list: Vec<serde_json::Value>| {
        let runner = server(NEW);
        runner.on_key("db.copies", copies(json!({ "live": true, "copies": list })));
        runner
    };
    assert_eq!(
        asked_by_the_dialog(&it, &said(has(&names))).await,
        json!({ "copies": null, "known": null, "both": false, "too_many": true })
    );

    let delete = async |others: &[String]| {
        let body = json!({ "confirmation": site.name, "drop_database": true, "forget": false,
            "database_copy": ready.restored_name, "database_copies": has(others) });
        Box::pin(it.delete_with(&format!("/sites/{}", site.public_id), body)).await
    };
    // With the one of the restore there is one too many.
    delete(&names)
        .await
        .assert_status(422)
        .assert_invalid(&["drop_database"])
        .assert_see("more than 1,000 copies");
    names.pop();
    delete(&names).await.assert_redirect();
    let runner = said(has(&names));
    assert!(Box::pin(it.removal_job(&runner)).await?.is_none());
    let agreed: DropDatabase = read(&runner, "site.remove");
    assert_eq!(agreed.copies.len(), MOST_COPIES);
    Ok(())
}

const ORPHAN: &str = "before_20261226_101500";

impl Restores {
    async fn delete_site(&self, names: Option<&[&str]>) -> laravel::testing::TestResponse {
        let site = &self.world.site;
        let mut body = json!({ "confirmation": site.name, "drop_database": true, "forget": false,
            "instead": { "answer": "page" } });
        if let Some(names) = names {
            body["database_copies"] = names.iter().map(|name| made(name)).collect();
        }
        if let Some(id) = Site::find_or_fail(site.id).await.unwrap().database_server_id {
            let server = Server::find_or_fail(id).await.unwrap().name;
            body["logins"] = json!([{ "site": site.public_id, "domain": site.domain, "server": server }]);
        }
        Box::pin(self.delete_with(&format!("/sites/{}", site.public_id), body)).await
    }
}

/// What the server of the site says when the dialog that deletes it opens.
async fn asked_by_the_dialog(it: &Restores, runner: &FakeRunner) -> serde_json::Value {
    let path = format!("/sites/{}/settings", it.world.site.public_id);
    remote(runner).install(&it.world.app);
    let request = || it.world.app.get(&path).acting_as(&it.world.owner);
    let first = Box::pin(request().into_future()).await;
    let first = first.assert_ok().assert_inertia();
    let page = first.page();
    // Nobody waits for the server before the dialog opens.
    assert!(page.props.get("database_copies").is_none());
    let asked = request()
        .header("x-inertia", "true")
        .header("x-inertia-version", page.version.as_str())
        .header("x-inertia-partial-component", page.component.as_str())
        .header("x-inertia-partial-data", "database_copies");
    let answer = Box::pin(asked.into_future()).await;
    answer.assert_ok();
    answer.json()["props"]["database_copies"].clone()
}

#[laravel::test(app = local_storage)]
async fn the_dialog_names_every_copy_that_the_server_has(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let ready = Box::pin(it.ready()).await?;
    let orphan = format!("{}_{ORPHAN}", it.world.site.database_name());
    let ask = async |runner: &FakeRunner| asked_by_the_dialog(&it, runner).await;
    // An older agent: the dialog is what it was.
    let old = server("0.16.0");
    assert_eq!(ask(&old).await, json!(null));
    assert!(!old.keys().iter().any(|key| key == "db.copies"));

    Box::pin(on_new_agent(&it)).await?;
    let runner = server(NEW);
    let one = |name: &str, job: &str| json!({ "name": name, "job": job, "bytes": 2048 });
    let own = &ready.made()[0];
    let said = json!({ "live": true, "copies": [one(&orphan, MADE_BY), one(&own.name, &own.job)],
        "unmarked": ["shop_before_x"] });
    runner.on_key("db.copies", copies(said));
    // The one of the restore is on the page already, with the size that it had then.
    assert_ne!(ready.restored_bytes, Some(2048));
    assert_eq!(
        ask(&runner).await,
        json!({ "copies": [one(&orphan, MADE_BY)], "known": { "bytes": 2048 }, "both": false, "too_many": false })
    );
    let silent = server(NEW);
    silent.on_key("db.copies", FakeResponse::exit(255));
    assert_eq!(
        ask(&silent).await,
        json!({ "copies": null, "known": null, "both": false, "too_many": false })
    );
    Ok(())
}

/// A site with its database on its own server, and the name of a copy there that no restore of the panel knows.
async fn beside_an_orphan(app: Application) -> laravel::Result<(Restores, Site, String)> {
    let it = Box::pin(Restores::new(app)).await?;
    Box::pin(on_new_agent(&it)).await?;
    let mut site = Site::find_or_fail(it.world.site.id).await?;
    update!(site { database: "local" }).await?;
    let orphan = format!("{}_{ORPHAN}", site.database_name());
    Ok((it, site, orphan))
}

/// A server with that copy, which says this too.
fn has_orphan(orphan: &str, more: serde_json::Value) -> FakeRunner {
    let runner = server(NEW);
    let mut said = json!({ "live": true, "copies": [{ "name": orphan, "job": MADE_BY, "bytes": 1 }] });
    said.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    runner.on_key("db.copies", copies(said));
    runner
}

impl Restores {
    /// Why the removal that is on its way stops on this server.
    async fn stops_removal(&self, runner: &FakeRunner) -> laravel::Result<String> {
        let stays = Box::pin(self.removal_job(runner)).await?;
        Ok(stays.expect("the site is still there").removal_error.unwrap())
    }
}

#[laravel::test(app = local_storage)]
async fn a_copy_that_nobody_confirmed_stops_the_removal_and_the_page_names_it(app: Application) -> laravel::Result<()> {
    let (it, site, orphan) = Box::pin(beside_an_orphan(app)).await?;
    Box::pin(it.delete_site(Some(&["another'database"])))
        .await
        .assert_status(422)
        .assert_invalid(&["drop_database"]);
    // Visitors without a site see this one, and something else after it.
    create!(VisitorAnswer {
        server_id: site.server_id,
        question: VisitorQuestion::Domain,
        answer: VisitorChoice::Site,
        site_id: Some(site.id),
        applied_at: Some(laravel::now()),
    })
    .await?;

    // The dialog whose server did not answer. Nothing goes to the server but the question.
    Box::pin(it.delete_site(None)).await.assert_redirect();
    let runner = has_orphan(&orphan, json!({}));
    let error = Box::pin(it.stops_removal(&runner)).await?;
    assert_eq!(runner.keys(), ["agent.version", "site.owner", "db.copies"]);
    assert!(
        error.contains(&orphan) && error.contains("Nothing of the site was changed"),
        "{error}"
    );
    // The dialog chose the page for later, and visitors still see the site.
    let now = VisitorAnswer::query().first_or_fail().await?;
    assert_eq!((now.answer, now.site_id), (VisitorChoice::Site, Some(site.id)));
    assert!(now.applied_at.is_some());

    // The same for something that a person made for the same user.
    Box::pin(it.delete_site(Some(&[&orphan]))).await.assert_redirect();
    let runner = has_orphan(&orphan, json!({ "others": ["shop_archive"] }));
    let error = Box::pin(it.stops_removal(&runner)).await?;
    assert_eq!(runner.keys(), ["agent.version", "site.owner", "db.copies"]);
    assert!(error.contains("also owns shop_archive"), "{error}");
    Ok(())
}

/// The agent compares once more. By then visitors see the other answer, so the page says only what is true.
#[laravel::test(app = local_storage)]
async fn a_copy_that_came_after_the_question_stops_the_removal_too(app: Application) -> laravel::Result<()> {
    let (it, _, orphan) = Box::pin(beside_an_orphan(app)).await?;
    for (words, says) in [
        (COPIES_NOT_CONFIRMED, "nobody agreed to delete"),
        (OTHERS_OF_ROLE, "also owns"),
    ] {
        Box::pin(it.delete_site(Some(&[]))).await.assert_redirect();
        let runner = server(NEW);
        let refused = FakeResponse::exit(1).stderr(format!("Error: {words}: {orphan}"));
        runner.on_key("site.remove", refused);
        let error = Box::pin(it.stops_removal(&runner)).await?;
        let agreed: DropDatabase = read(&runner, "site.remove");
        assert!(agreed.copies.is_empty());
        assert!(error.contains(&orphan) && error.contains(says), "{error}");
        assert!(
            error.contains("No database was deleted") && !error.contains("changed"),
            "{error}"
        );
    }
    Ok(())
}

/// The record of the site went in an earlier try, so the agent does not know the name of its database any more.
#[laravel::test(app = local_storage)]
async fn a_removal_says_how_to_finish_when_only_the_database_is_in_doubt(app: Application) -> laravel::Result<()> {
    let (it, site, _) = Box::pin(beside_an_orphan(app)).await?;
    Box::pin(it.delete_site(Some(&[]))).await.assert_redirect();
    let runner = server(NEW);
    runner.on_key(
        "site.remove",
        FakeResponse::exit(1).stderr(format!("Error: {RECORD_GONE}")),
    );
    let error = Box::pin(it.stops_removal(&runner)).await?;
    for says in ["is gone from", "cannot tell whether its database", "keep the database"] {
        assert!(error.contains(says), "{error}");
    }
    assert!(!error.contains("Check the agent"), "{error}");

    // That way out works.
    let body = json!({ "confirmation": site.name, "drop_database": false, "forget": false,
        "instead": { "answer": "page" } });
    Box::pin(it.delete_with(&format!("/sites/{}", site.public_id), body))
        .await
        .assert_redirect();
    assert!(Box::pin(it.removal_job(&server(NEW))).await?.is_none());
    Ok(())
}

/// What a cut off restore left goes first, and not while something works on it.
#[laravel::test(app = local_storage)]
async fn a_removal_clears_what_a_restore_left_before_anything_else(app: Application) -> laravel::Result<()> {
    let (it, site, orphan) = Box::pin(beside_an_orphan(app)).await?;
    let job = laravel::str::uuid7().to_string();
    Box::pin(it.delete_site(Some(&[&orphan]))).await.assert_redirect();
    let runner = has_orphan(&orphan, json!({ "unfinished": [job] }));
    runner.on_key("job.clear", state("working").unwrap());
    let error = Box::pin(it.stops_removal(&runner)).await?;
    assert!(error.contains("still works on a restore"), "{error}");
    assert!(!runner.keys().iter().any(|key| key == "site.remove"));

    Box::pin(it.delete_site(Some(&[&orphan]))).await.assert_redirect();
    let runner = has_orphan(&orphan, json!({ "unfinished": [job] }));
    runner.on_key("job.clear", state("gone").unwrap());
    runner.on_key("site.remove", removed(&[&site.database_name(), &orphan]));
    assert!(Box::pin(it.removal_job(&runner)).await?.is_none());
    let cleared: ClearJob = read(&runner, "job.clear");
    assert_eq!(cleared.id, job);
    let agreed: serde_json::Value = read(&runner, "site.remove");
    assert_eq!(agreed["copies"], json!([made(&orphan)]));
    let entry = AuditLog::query().order_by(AuditLog::id.desc()).first_or_fail().await?;
    assert_eq!(entry.meta.unwrap()["names"], json!([site.database_name(), orphan]));
    Ok(())
}

async fn database_server(it: &Restores) -> laravel::Result<Server> {
    let mut host = Server::factory()
        .recycle(&it.world.team)
        .create()
        .role(ServerRole::Database)
        .await?;
    update!(host {
        ssh_user: "sokmo",
        agent_private_key: app::services::ssh_keys::generate("agent@test")?.private_key,
    })
    .await?;
    Ok(host)
}

/// The access goes first there, so that is where the copies are compared.
#[laravel::test(app = local_storage)]
async fn a_database_server_compares_the_copies_before_it_deletes(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let mut site = Site::find_or_fail(it.world.site.id).await?;
    let host = Box::pin(database_server(&it)).await?;
    update!(site {
        database: "server",
        database_server_id: Some(host.id)
    })
    .await?;
    let orphan = format!("{}_{ORPHAN}", site.database_name());
    for confirmed in [None, Some(orphan.as_str())] {
        let names: Vec<&str> = confirmed.into_iter().collect();
        Box::pin(it.delete_site(confirmed.map(|_| &names[..])))
            .await
            .assert_redirect();
        let runner = has_copy(server(NEW), &orphan, MADE_BY);
        let stays = Box::pin(it.removal_job(&runner)).await?;
        if confirmed.is_none() {
            assert_eq!(
                runner.keys(),
                ["agent.version", "site.owner", "agent.version", "db.copies"]
            );
        } else {
            let sent: serde_json::Value = read(&runner, "database.revoke");
            assert_eq!(sent["copies"], json!([made(&orphan)]), "{sent}");
            assert!(runner.keys().iter().any(|key| key == "site.remove"));
        }
        let error = stays.and_then(|site| site.removal_error);
        assert_eq!(error.is_some_and(|error| error.contains(&orphan)), confirmed.is_none());
    }
    Ok(())
}

/// What the panel remembers can be wrong by now: an agent without the list would delete every copy.
#[laravel::test(app = local_storage)]
async fn a_removal_goes_by_the_version_that_each_server_says_now(app: Application) -> laravel::Result<()> {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let it = Box::pin(Restores::new(app)).await?;
    let mut site = Site::find_or_fail(it.world.site.id).await?;
    Box::pin(on_new_agent(&it)).await?;
    let host = Box::pin(database_server(&it)).await?;
    update!(site {
        database: "server",
        database_server_id: Some(host.id)
    })
    .await?;
    let agent = |version: &str| FakeResponse::ok().stdout(format!("sokmo-agent {version} protocol 1 configured"));
    for (says, words) in [
        (FakeResponse::exit(255), "did not say which sokmo-agent it has"),
        (agent("0.16.0"), "0.17.0 or later"),
    ] {
        update!(Server::query() { agent_version: Some(NEW.to_owned()) }).await?;
        Box::pin(it.delete_site(Some(&[]))).await.assert_redirect();
        let runner = FakeRunner::new();
        // The server of the site answers first.
        let asked = AtomicUsize::new(0);
        runner.on(
            move |command| command.key == "agent.version" && asked.fetch_add(1, Ordering::Relaxed) == 0,
            agent(NEW),
        );
        runner.on_key("agent.version", says);
        let stays = Box::pin(it.removal_job(&runner))
            .await?
            .expect("the site is still there");
        let error = stays.removal_error.unwrap();
        assert!(error.contains(words) && error.contains(&host.name), "{error}");
        for changes in ["database.revoke", "site.remove", "job.clear", "visitors.apply"] {
            assert!(!runner.keys().iter().any(|key| key == changes), "{changes}");
        }
    }
    Ok(())
}

/// What the page says about the copy that the panel remembers, and sends back with the removal.
async fn remembered(it: &Restores) -> serde_json::Value {
    let page = it.world.app.get(format!("/sites/{}/settings", it.world.site.public_id));
    let page = Box::pin(page.acting_as(&it.world.owner).into_future()).await;
    page.assert_ok().assert_inertia().page().props["database_copy"]["made"].clone()
}

/// Somebody gave the copy of another restore the name that the panel remembers.
#[laravel::test(app = local_storage)]
async fn a_name_that_was_confirmed_for_another_copy_deletes_nothing(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let mut site = Site::find_or_fail(it.world.site.id).await?;
    update!(site { database: "local" }).await?;
    let ready = Box::pin(it.ready()).await?;
    Box::pin(on_new_agent(&it)).await?;
    let name = &ready.restored_name;
    let runner = || has_copy(server(NEW), name, MADE_BY);
    let shown = asked_by_the_dialog(&it, &runner()).await;
    assert_eq!(shown["known"], json!(null), "{shown}");
    assert_eq!(
        shown["copies"],
        json!([{ "name": name, "job": MADE_BY, "bytes": 2048 }])
    );
    let first = remembered(&it).await;
    assert_eq!(first[0]["name"], json!(name));
    assert_ne!(first[0]["job"], json!(MADE_BY));

    let delete = async |copies: serde_json::Value| {
        let body = json!({ "confirmation": site.name, "drop_database": true, "forget": false,
            "database_copy": name, "database_copies": copies });
        Box::pin(it.delete_with(&format!("/sites/{}", site.public_id), body)).await
    };
    // The picture described the one of the restore.
    delete(first).await.assert_redirect();
    let stops = runner();
    let error = Box::pin(it.stops_removal(&stops)).await?;
    assert!(
        error.contains(name.as_str()) && error.contains("nobody agreed to delete"),
        "{error}"
    );
    assert!(!stops.keys().iter().any(|key| key == "site.remove"));

    let seen = json!([{ "name": name, "job": MADE_BY }]);
    delete(seen.clone()).await.assert_redirect();
    let goes = runner();
    assert!(Box::pin(it.removal_job(&goes)).await?.is_none());
    let sent: serde_json::Value = read(&goes, "site.remove");
    assert_eq!(sent["copies"], seen);
    Ok(())
}

/// The job goes on although its record is gone, and its copy comes last.
#[laravel::test(app = local_storage)]
async fn stop_leaves_a_job_that_still_works_its_number(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let restore = Box::pin(lost(&it)).await?;
    Box::pin(on_new_agent(&it)).await?;
    let stop = async |said: serde_json::Value| -> laravel::Result<BackupRestore> {
        let runner = new_and_forgetful();
        runner.on_key("job.stop", unknown());
        runner.on_key("db.copies", copies(said));
        remote(&runner).install(&it.world.app);
        Box::pin(it.delete(&restore, "/run")).await.assert_redirect();
        assert!(!runner.keys().iter().any(|key| key == "job.start"));
        it.latest().await
    };
    for _ in 0..2 {
        let works = stop(json!({ "live": true, "copies": [], "working": true })).await?;
        assert_eq!(
            (works.status, works.job_id, works.made_by),
            (RestoreStatus::Restoring, restore.job_id, None)
        );
        assert!(works.error.unwrap().contains("still works"));
    }
    let copy = json!({ "name": restore.restored_name, "job": restore.job_id, "bytes": 1 });
    let ready = stop(json!({ "live": true, "copies": [copy] })).await?;
    assert_eq!((ready.status, ready.error), (RestoreStatus::Ready, None));
    Ok(())
}

/// Nobody could say it when a person pressed Stop.
#[laravel::test(app = local_storage)]
async fn a_cleanup_begins_only_after_the_job_before_it_is_over(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let restore = Box::pin(lost(&it)).await?;
    Box::pin(on_new_agent(&it)).await?;
    let silent = new_and_forgetful();
    silent.on_key("job.stop", unknown());
    silent.on_key("db.copies", FakeResponse::exit(1));
    remote(&silent).install(&it.world.app);
    Box::pin(it.delete(&restore, "/run")).await.assert_redirect();
    assert_eq!(it.latest().await?.status, RestoreStatus::Removing);

    for (said, words) in [
        (
            copies(json!({ "live": true, "copies": [], "working": true })),
            "still works",
        ),
        (FakeResponse::exit(1), "did not say"),
    ] {
        let runner = server(NEW);
        runner.on_key("db.copies", said);
        let (waits, _) = Box::pin(it.advance(&runner)).await?;
        let asked: AskCopies = read(&runner, "db.copies");
        assert_eq!(asked.job, restore.job_id.map(|job| job.to_string()));
        assert!(!runner.keys().iter().any(|key| key == "job.start"));
        assert_eq!(
            (waits.status, waits.job_id, waits.claimed_at),
            (RestoreStatus::Removing, None, None)
        );
        let error = waits.error.unwrap();
        assert!(error.contains(words), "{error}");
    }
    let over = server(NEW);
    over.on_key("db.copies", copies(json!({ "live": true, "copies": [] })));
    over.on_key("job.start", answer("running", "preparing", r#","problem":null"#));
    let (removes, _) = Box::pin(it.advance(&over)).await?;
    assert!(removes.job_id.is_some() && removes.error.is_none());
    Ok(())
}

/// The agent can stay old for days.
#[laravel::test(app = local_storage)]
async fn a_cleanup_that_waits_for_an_agent_holds_up_no_test_and_stops_none(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let restore = Box::pin(lost(&it)).await?;
    let runner = unreadable("failed");
    stops_unreadable(&runner);
    remote(&runner).install(&it.world.app);
    Box::pin(it.delete(&restore, "/run")).await.assert_redirect();
    let old = || server("0.16.0");
    let (cleanup, _) = Box::pin(it.advance(&old())).await?;
    assert!(cleanup.error.unwrap().contains("0.17.0 or later"));

    let test = create!(BackupRestore {
        team_id: restore.team_id,
        backup_id: restore.backup_id,
        site_id: restore.site_id,
        server_id: restore.server_id,
        site_name: &restore.site_name,
        domain: &restore.domain,
        database_name: &restore.database_name,
        actor: "Sokmo",
        purpose: RestorePurpose::TestNow,
        status: RestoreStatus::Queued,
        backup_at: restore.backup_at,
        backup_bytes: restore.backup_bytes,
        restored_name: "",
    })
    .await?;
    Box::pin(it.sent()).await?;
    let runs = it.latest().await?;
    assert_eq!((runs.id, runs.status), (test.id, RestoreStatus::Restoring));

    it.world.app.travel(2.hours());
    let runner = old();
    Box::pin(restores::advance(&remote(&runner), &Resolver::default(), restore.id)).await?;
    assert!(
        !runner.keys().iter().any(|key| key == "job.stop"),
        "{:?}",
        runner.keys()
    );
    assert_eq!(it.latest().await?.job_id, runs.job_id);
    Ok(())
}

/// Its database server came back after the site was gone.
#[laravel::test(app = local_storage)]
async fn a_test_that_nobody_could_stop_leaves_its_number_when_its_site_goes(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    Box::pin(restore_tests::start_now(&it.world.owner, &it.world.site)).await?;
    Box::pin(it.sent()).await?;
    let job = it.latest().await?.job_id;
    Box::pin(on_new_agent(&it)).await?;
    let site = &it.world.site;
    let body = json!({ "confirmation": site.name, "drop_database": false, "forget": false });
    Box::pin(it.delete_with(&format!("/sites/{}", site.public_id), body))
        .await
        .assert_redirect();
    let runner = server(NEW);
    for key in ["job.stop", "job.status"] {
        runner.on_key(key, FakeResponse::exit(255));
    }
    assert!(Box::pin(it.removal_job(&runner)).await?.is_none());
    let rows = left().await?;
    assert_eq!(rows.len(), 1);
    assert_eq!((Some(rows[0].job_id), rows[0].site_id), (job, None));
    Ok(())
}

/// Between the question and the removal a person gave the copy to another user.
#[laravel::test(app = local_storage)]
async fn the_diary_names_only_the_databases_that_the_server_removed(app: Application) -> laravel::Result<()> {
    let (it, site, orphan) = Box::pin(beside_an_orphan(app)).await?;
    Box::pin(it.delete_site(Some(&[&orphan]))).await.assert_redirect();
    let runner = has_orphan(&orphan, json!({}));
    runner.on_key("site.remove", removed(&[&site.database_name()]));
    assert!(Box::pin(it.removal_job(&runner)).await?.is_none());
    let entry = AuditLog::query().order_by(AuditLog::id.desc()).first_or_fail().await?;
    let meta = entry.meta.unwrap();
    assert_eq!((&meta["database"], &meta["names"]), (&json!("dropped"), &json!(null)));
    Ok(())
}

/// The first try deleted them, and the server of the site failed after that.
#[laravel::test(app = local_storage)]
async fn the_diary_names_what_an_earlier_try_removed(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let mut site = Site::find_or_fail(it.world.site.id).await?;
    let host = Box::pin(database_server(&it)).await?;
    update!(site {
        database: "server",
        database_server_id: Some(host.id)
    })
    .await?;
    let orphan = format!("{}_{ORPHAN}", site.database_name());
    Box::pin(it.delete_site(Some(&[&orphan]))).await.assert_redirect();
    let runner = has_orphan(&orphan, json!({}));
    runner.on_key("database.revoke", removed(&[&site.database_name(), &orphan]));
    runner.on_key("site.remove", FakeResponse::exit(1));
    Box::pin(it.stops_removal(&runner)).await?;

    Box::pin(it.delete_site(Some(&[]))).await.assert_redirect();
    let runner = server(NEW);
    runner.on_key("database.revoke", removed(&[]));
    runner.on_key("site.remove", removed(&[]));
    assert!(Box::pin(it.removal_job(&runner)).await?.is_none());
    let entry = AuditLog::query().order_by(AuditLog::id.desc()).first_or_fail().await?;
    assert_eq!(entry.meta.unwrap()["names"], json!([site.database_name(), orphan]));
    Ok(())
}

/// The button on the Backups tab deletes the copy of this restore too, and none that has its name by now.
#[laravel::test(app = local_storage)]
async fn the_removal_of_a_ready_copy_names_its_job(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let ready = Box::pin(it.ready()).await?;
    assert!(ready.copy_job.is_some());
    Box::pin(it.remove(&ready, &ready.restored_name))
        .await
        .assert_redirect();
    let runner = server(NEW);
    runner.on_key("job.start", answer("running", "preparing", r#","problem":null"#));
    Box::pin(it.advance(&runner)).await?;
    let JobWork::RemoveCopy { job, .. } = sent_request(&runner).work else {
        panic!("not the removal of the copy");
    };
    assert_eq!(job, ready.copy_job.map(|job| job.to_string()));
    Ok(())
}

/// The site goes from the panel only, and its database server is still there.
#[laravel::test(app = local_storage)]
async fn a_forgotten_site_leaves_the_number_of_its_test(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let mut site = Site::find_or_fail(it.world.site.id).await?;
    Box::pin(restore_tests::start_now(&it.world.owner, &site)).await?;
    Box::pin(it.sent()).await?;
    let host = Box::pin(database_server(&it)).await?;
    let mut test = it.latest().await?;
    update!(test {
        server_id: Some(host.id)
    })
    .await?;
    update!(site {
        database: "server",
        database_server_id: Some(host.id)
    })
    .await?;
    update!(Server::query().filter(Server::id.eq(site.server_id)) {
        metrics_failed_at: Some(laravel::now().timestamp()),
        metrics_failures: 2
    })
    .await?;
    let body = json!({ "confirmation": site.name, "forget": true,
        "logins": [{ "site": site.public_id, "domain": site.domain, "server": host.name }] });
    Box::pin(it.delete_with(&format!("/sites/{}", site.public_id), body))
        .await
        .assert_redirect();
    assert!(Site::query().find(site.id).await?.is_none());
    let rows = left().await?;
    assert_eq!(rows.len(), 1);
    assert_eq!((Some(rows[0].job_id), rows[0].server_id), (test.job_id, host.id));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_lost_database_server_allows_replacement_without_guessing_the_switch(
    app: Application,
) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let mut site = Site::find_or_fail(it.world.site.id).await?;
    let mut host = Box::pin(database_server(&it)).await?;
    update!(site {
        database: "server",
        database_server_id: Some(host.id)
    })
    .await?;
    let ready = Box::pin(it.ready()).await?;
    Box::pin(it.switch(&ready)).await.assert_redirect();
    Box::pin(it.sent()).await?;
    it.world.app.travel(2.hours());
    update!(host {
        metrics_failed_at: Some(laravel::now().timestamp()),
        metrics_failures: 2
    })
    .await?;
    assert!(restores::switching(&site).await?);
    assert!(!restores::wait_for_switch(&site).await?);
    assert!(restores::before_removal(&site, true).await?.is_some());
    let login = json!({ "site": site.public_id, "domain": site.domain, "server": host.name });
    let body = json!({ "confirmation": site.name, "drop_database": false, "forget": false, "logins": [login] });
    Box::pin(it.delete_with(&format!("/sites/{}", site.public_id), body))
        .await
        .assert_redirect();
    let runner = server(NEW);
    assert!(Box::pin(it.removal_job(&runner)).await?.is_none());
    assert!(!runner.keys().iter().any(|key| key == "database.revoke"));
    Box::pin(restores::move_along()).await?;
    let gone = BackupRestore::find_or_fail(ready.id).await?;
    assert_eq!((gone.site_id, gone.status), (None, RestoreStatus::Removed));
    let replacement = crate::support::backups::site(&it.world.team).await?;
    assert!(!restores::switching(&replacement).await?);
    assert!(restores::wait_for_switch(&replacement).await?);
    Ok(())
}
