use super::*;

#[test]
fn recovery_states_hold_the_server_and_deploys_only_while_working() {
    for (word, moving, switches) in [
        ("missing", false, false),
        ("recovery_queued", true, false),
        ("recovering", true, false),
        ("recovered", false, false),
        ("promoting", true, true),
        ("promoted", false, false),
        ("discarding", true, false),
    ] {
        let state: RestoreStatus = serde_json::from_value(json!(word)).unwrap();
        assert_eq!(RestoreStatus::MOVING.contains(&state), moving);
        assert_eq!(RestoreStatus::SWITCHES.contains(&state), switches);
    }
}

const NEW: &str = "0.22.0";

async fn recover(it: &Restores, previous: &BackupRestore) -> laravel::testing::TestResponse {
    it.world
        .app
        .post(format!("/backups/{}/restore", it.backup.public_id))
        .acting_as(&it.world.owner)
        .json(json!({ "recover": previous.public_id }))
        .await
}

async fn missing(it: &Restores) -> laravel::Result<BackupRestore> {
    it.requested().await?;
    let first = Box::pin(it.sent_to(NEW)).await?;
    assert!(json!(first)["work"].get("allow_missing").is_none());
    let failed = answer("failed", "starting", r#","problem":"database_missing""#);
    let (ended, more) = Box::pin(it.told(failed)).await?;
    assert!(!more && ended.finished_at.is_some());
    assert!(restores::current(&it.world.site).await?.is_none());
    Ok(ended)
}

fn switch_answer(state: &str, problem: Option<&str>) -> FakeResponse {
    FakeResponse::ok().stdout(
        json!({
            "answer": "job", "id": "JOB", "kind": "switch_database", "state": state,
            "step": "switching_database", "started_at": 1, "updated_at": 9, "finished_at": 9,
            "bytes": 0, "problem": problem,
        })
        .to_string(),
    )
}

async fn copy(it: &Restores) -> laravel::Result<BackupRestore> {
    let ended = Box::pin(missing(it)).await?;
    recover(it, &ended).await.assert_redirect();
    let agent = server(NEW);
    agent.on_key("database.exists", FakeResponse::ok().stdout("false"));
    agent.on_key("job.start", answer("running", "preparing", ""));
    Box::pin(it.advance(&agent)).await?;
    let request = sent_request(&agent);
    request.validate()?;
    assert_eq!(json!(request)["work"]["allow_missing"], true);
    let (ready, _) = Box::pin(it.told(answer("succeeded", "counting_rows", RESTORED))).await?;
    assert!(ready.ready_at.is_some() && ready.live_tables.is_none());
    Ok(ready)
}

#[laravel::test(app = local_storage)]
async fn only_a_missing_database_allows_recovery(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    for problem in ["database_unreadable", "database_not_owned"] {
        it.requested().await?;
        let ordinary = Box::pin(it.sent_to(NEW)).await?;
        assert!(json!(ordinary)["work"].get("allow_missing").is_none());
        let failed = answer("failed", "starting", &format!(r#","problem":"{problem}""#));
        let (ended, _) = Box::pin(it.told(failed)).await?;
        assert_eq!(ended.status, RestoreStatus::Failed);
        recover(&it, &ended).await.assert_invalid(&["restore"]);
    }
    let ended = Box::pin(missing(&it)).await?;
    let mut wrong = ended.clone();
    wrong.public_id = laravel::str::uuid7();
    recover(&it, &wrong).await.assert_invalid(&["restore"]);
    let mut server = Server::find_or_fail(it.world.site.server_id).await?;
    update!(server {
        agent_version: "0.21.9"
    })
    .await?;
    recover(&it, &ended).await.assert_invalid(&["restore"]);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn recovery_checks_the_agent_again_before_sending(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let ended = Box::pin(missing(&it)).await?;
    recover(&it, &ended).await.assert_redirect();
    let old = server("0.21.9");
    let (failed, _) = Box::pin(it.advance(&old)).await?;
    assert!(sent_job(&old).is_none());
    assert!(failed.error.unwrap().contains("0.22.0"));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn switching_without_a_previous_database_finishes_the_restore(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let ready = Box::pin(copy(&it)).await?;
    it.switch(&ready).await.assert_redirect();
    let job = Box::pin(it.sent_to(NEW)).await?;
    job.validate()?;
    assert_eq!(json!(job)["work"]["allow_missing"], true);
    let done = switch_answer("succeeded", None);
    let (live, _) = Box::pin(it.told(done)).await?;
    assert!(live.switched_at.is_some() && live.finished_at.is_some());
    assert!(live.kept_name.is_none() && live.copy_job.is_none());
    assert!(live.log.iter().all(|line| !line.text.contains("kept as")));
    assert!(live.copies().is_empty() && live.made().is_empty());
    assert!(restores::current(&it.world.site).await?.is_none());
    assert!(restores::with_copy(&it.world.site).await?.is_none());
    it.delete(&live, "/switch").await.assert_invalid(&["restore"]);
    it.remove(&live, &ready.restored_name)
        .await
        .assert_invalid(&["restore"]);
    let entries = diary().await?;
    assert!(entries.ends_with(&["restore.switch succeeded".into(), "restore.switched succeeded".into()]));
    let page = it
        .world
        .app
        .get(format!("/sites/{}/backups", it.world.site.public_id))
        .acting_as(&it.world.owner)
        .await;
    page.assert_inertia()
        .equals("backups.restore.status", "live")
        .equals("backups.restore.without_previous", true)
        .equals("backups.restore.kept_name", json!(null));
    it.requested().await?;
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn an_appearing_database_never_turns_recovery_into_a_swap(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let ready = Box::pin(copy(&it)).await?;
    it.switch(&ready).await.assert_redirect();
    Box::pin(it.sent_to(NEW)).await?;
    let failed = switch_answer("failed", Some("database_appeared"));
    let (again, _) = Box::pin(it.told(failed)).await?;
    assert_eq!(again.status, ready.status);
    assert!(again.kept_name.is_none() && again.switched_at.is_none());
    assert!(again.error.as_ref().unwrap().contains("site's name"));
    it.switch(&again).await.assert_redirect();
    let old = server("0.21.0");
    let (refused, _) = Box::pin(it.advance(&old)).await?;
    assert_eq!(refused.status, ready.status);
    assert!(sent_job(&old).is_none());
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_lost_promotion_needs_the_same_jobs_proof(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let ready = Box::pin(copy(&it)).await?;
    it.switch(&ready).await.assert_redirect();
    let job = Box::pin(it.sent_to(NEW)).await?;
    let wrong = answer("succeeded", "counting_rows", RESTORED);
    assert!(Box::pin(it.told(wrong)).await?.0.switched_at.is_none());
    it.world.app.travel(2.hours());
    let absent = server(NEW);
    absent.on_key("job.status", unknown());
    absent.on_key("db.copies", FakeResponse::ok().stdout(r#"{"live":false,"copies":[]}"#));
    assert!(Box::pin(it.advance(&absent)).await?.0.unsure_switch());
    assert!(sent_job(&absent).is_none());
    let agent = server(NEW);
    agent.on_key("job.status", unknown());
    agent.on_key(
        "db.copies",
        FakeResponse::ok().stdout(r#"{"live":true,"copies":[],"promoted":false}"#),
    );
    let (seen, _) = Box::pin(it.advance(&agent)).await?;
    assert!(seen.unsure_switch() && seen.finished_at.is_none() && seen.switched_at.is_none());
    let commands = agent.history();
    assert!(commands.iter().all(|command| command.key != "job.start"));
    let ask = commands.iter().find(|command| command.key == "db.copies").unwrap();
    let asked: sokmo_engine::copies::AskCopies = serde_json::from_slice(ask.stdin.as_deref().unwrap())?;
    assert_eq!(asked.job, Some(job.id));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_lost_promotion_is_proved_after_eight_days(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let ready = Box::pin(copy(&it)).await?;
    it.switch(&ready).await.assert_redirect();
    Box::pin(it.sent_to(NEW)).await?;
    it.world.app.travel(8.days());
    let agent = server(NEW);
    agent.on_key("job.status", unknown());
    agent.on_key(
        "db.copies",
        FakeResponse::ok().stdout(r#"{"live":true,"copies":[],"promoted":true}"#),
    );
    let (seen, _) = Box::pin(it.advance(&agent)).await?;
    assert_eq!(seen.status, RestoreStatus::Promoted);
    assert!(seen.finished_at.is_some() && seen.switched_at.is_some() && seen.kept_name.is_none());
    assert!(sent_job(&agent).is_none());
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn only_a_negative_proof_and_the_marked_copy_rule_out_a_promotion(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let ready = Box::pin(copy(&it)).await?;
    it.switch(&ready).await.assert_redirect();
    let job = Box::pin(it.sent_to(NEW)).await?;
    it.world.app.travel(2.hours());
    let marked = json!([{ "name": ready.restored_name, "job": ready.copy_job }]);
    let other = json!([{ "name": ready.restored_name, "job": job.id }]);
    for (answer, expected) in [
        (
            json!({"live":true,"copies":[],"working":true,"promoted":true}),
            RestoreStatus::Promoting,
        ),
        (json!({"live":false,"copies":marked}), RestoreStatus::Promoting),
        // The database went away again after the switch.
        (
            json!({"live":false,"copies":[],"promoted":true}),
            RestoreStatus::Promoting,
        ),
        (
            json!({"live":false,"copies":other,"promoted":false}),
            RestoreStatus::Promoting,
        ),
        (
            json!({"live":false,"copies":marked,"promoted":false}),
            RestoreStatus::Recovered,
        ),
    ] {
        let agent = server(NEW);
        agent.on_key("job.status", unknown());
        agent.on_key("db.copies", FakeResponse::ok().stdout(answer.to_string()));
        let (seen, _) = Box::pin(it.advance(&agent)).await?;
        assert_eq!(seen.status, expected, "{answer}");
        assert!(sent_job(&agent).is_none());
    }
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn promotion_refuses_an_app_using_another_database(app: Application) -> laravel::Result<()> {
    let it = Box::pin(Restores::new(app)).await?;
    let ready = Box::pin(copy(&it)).await?;
    let mut site = Site::find_or_fail(it.world.site.id).await?;
    let other = "DATABASE_URL=postgres://localhost/another_database";
    update!(site { environment: other }).await?;
    it.switch(&ready)
        .await
        .assert_invalid_messages(&[("restore", "Change its database settings back first.")]);
    assert_eq!(it.latest().await?.status, RestoreStatus::Recovered);

    update!(site {
        environment: "DATABASE_URL=${UNKNOWN}"
    })
    .await?;
    it.switch(&ready).await.assert_redirect();
    update!(site { environment: other }).await?;
    let agent = server(NEW);
    let (refused, _) = Box::pin(it.advance(&agent)).await?;
    assert_eq!(refused.status, RestoreStatus::Recovered);
    assert!(sent_job(&agent).is_none());
    Ok(())
}
