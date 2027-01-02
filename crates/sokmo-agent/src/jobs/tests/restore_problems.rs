use super::*;

fn restore_request(kind: DatabaseKind, last: u8) -> JobRequest {
    JobRequest {
        work: JobWork::RestoreDatabase {
            allow_missing: false,
            database: DatabaseIdentity { kind, ..database() },
            download: Download {
                url: "https://s3.example.com/a?b".into(),
                bytes: 1,
                file_key: "0a".repeat(16),
            },
            keep_as: None,
        },
        ..request(&id(NEW, last))
    }
}

fn failure(kind: DatabaseKind, problem: &str, name: &str) {
    let fixture = Fixture::new();
    fixture.server.mariadb.set(kind == DatabaseKind::Mariadb);
    fixture.server.missing.set(problem == "database_missing");
    fixture.down(kind).set(problem == "database_unavailable");
    let request = restore_request(kind, 1);
    let answer = fixture.send(&request).unwrap();
    let status = job(answer.clone());
    assert_eq!((status.database, status.state), (kind, JobState::Failed));
    assert!(status.finished_at.is_some());
    assert_eq!(serde_json::to_value(status.problem).unwrap(), problem);
    assert_eq!(fixture.started(), 0);
    assert_eq!(fixture.jobs().status(&request.id).unwrap(), answer);
    if kind == DatabaseKind::Postgresql {
        keep(name, &answer);
    }
    fixture.down(kind).set(false);
    fixture.server.missing.set(false);
    assert_eq!(fixture.send(&request).unwrap(), answer);
    fixture.runs(restore_request(kind, 2));
}

#[test]
fn a_stopped_program_can_be_started_and_the_restore_tried_again() {
    for kind in DatabaseKind::ALL {
        failure(kind, "database_unavailable", "job-start.database-unavailable");
    }
}

#[test]
fn a_missing_postgres_database_has_its_own_reason() {
    failure(
        DatabaseKind::Postgresql,
        "database_missing",
        "job-start.database-missing",
    );
}

#[test]
fn a_postgres_restore_refuses_a_database_without_the_sites_mark() {
    let fixture = Fixture::new();
    fixture.server.owned.set(false);
    let request = restore_request(DatabaseKind::Postgresql, 1);
    let answer = fixture.send(&request).unwrap();
    let status = job(answer.clone());
    assert_eq!(status.state, JobState::Failed);
    assert_eq!(serde_json::to_value(status.problem).unwrap(), "database_not_owned");
    assert_eq!(fixture.started(), 0);
    assert_eq!(fixture.jobs().status(&request.id).unwrap(), answer);
    keep("job-start.database-not-owned", &answer);
}

#[test]
fn a_failed_psql_does_not_prove_the_database_is_missing() {
    let fixture = Fixture::new();
    fixture.server.missing.set(true);
    fixture.server.postgres_down.set(true);
    let status = job(fixture.send(&restore_request(DatabaseKind::Postgresql, 1)).unwrap());
    assert_eq!(status.problem, Some(JobProblem::DatabaseUnavailable));
    assert_eq!(fixture.started(), 0);
}

#[test]
fn a_missing_mysql_database_is_not_its_marked_account() {
    for kind in [DatabaseKind::Mysql, DatabaseKind::Mariadb] {
        failure(kind, "database_missing", "job-start.database-missing");
    }
}

#[test]
fn a_cluster_that_stops_after_admission_is_not_a_bad_backup() {
    let fixture = Fixture::new();
    let request = restore_request(DatabaseKind::Postgresql, 1);
    let id = &request.id;
    fixture.send(&request).unwrap();
    fixture
        .server
        .cgroup
        .replace(format!("0::/system.slice/{}\n", Lane::Jobs.unit(id)));
    fs::write(fixture.server.pipes.join(id), serde_json::to_vec(&request).unwrap()).unwrap();
    fixture.server.postgres_down.set(true);
    let jobs = fixture.jobs();
    jobs.run(id).unwrap();
    let status = jobs.read(id).unwrap().unwrap();
    assert_eq!(status.state, JobState::Failed);
    assert_eq!(status.problem, Some(JobProblem::DatabaseUnavailable));
}

#[test]
fn a_failure_while_reading_the_backup_keeps_its_reason_when_the_database_is_down() {
    for kind in DatabaseKind::ALL {
        let fixture = Fixture::new();
        let jobs = fixture.jobs();
        let mut status = restore::tests::status(&id(NEW, 1));
        status.database = kind;
        fixture.down(kind).set(true);
        let problem = Some(JobProblem::BackupDamaged);
        jobs.end(&mut status, JobState::Failed, problem).unwrap();
        assert_eq!(jobs.read(&status.id).unwrap().unwrap().problem, problem);
    }
}

#[test]
fn a_timeout_while_reading_the_backup_needs_no_cleanup() {
    let fixture = Fixture::new();
    let jobs = fixture.jobs();
    let mut status = restore::tests::status(&id(NEW, 1));
    jobs.write(&mut status).unwrap();
    fixture.server.postgres_down.set(true);
    fixture
        .server
        .cgroup
        .replace(format!("0::/system.slice/{}\n", Lane::Jobs.unit(&status.id)));
    jobs.finish(&status.id, "timeout").unwrap();
    assert_eq!(
        jobs.read(&status.id).unwrap().unwrap().problem,
        Some(JobProblem::TimeLimit)
    );
}

#[test]
fn a_missing_database_needs_no_cleanup_but_an_attempted_copy_does() {
    for kind in DatabaseKind::ALL {
        let fixture = Fixture::new();
        fixture.server.mariadb.set(kind == DatabaseKind::Mariadb);
        let mut status = job(fixture.send(&restore_request(kind, 1)).unwrap());
        fixture.down(kind).set(true);
        let jobs = fixture.jobs();
        status.step = JobStep::ReadingBackup;
        jobs.end(&mut status, JobState::Failed, Some(JobProblem::DatabaseMissing))
            .unwrap();
        assert_eq!(status.problem, Some(JobProblem::DatabaseMissing));
        fixture.down(kind).set(false);
        let mut status = job(fixture.send(&restore_request(kind, 2)).unwrap());
        status.step = JobStep::RestoringData;
        fixture.down(kind).set(true);
        let problem = Some(JobProblem::DatabaseSetupFailed);
        assert!(jobs.end(&mut status, JobState::Failed, problem).is_err());
        fixture.down(kind).set(false);
        jobs.end(&mut status, JobState::Failed, problem).unwrap();
        assert_eq!(jobs.read(&status.id).unwrap().unwrap().problem, problem);
    }
}

#[test]
fn a_restore_still_starting_needs_no_cleanup() {
    for kind in DatabaseKind::ALL {
        let fixture = Fixture::new();
        fixture.server.mariadb.set(kind == DatabaseKind::Mariadb);
        let status = job(fixture.send(&restore_request(kind, 1)).unwrap());
        assert_eq!(status.step, JobStep::Starting);
        fixture.down(kind).set(true);
        fixture.server.state.set("inactive");
        let ended = job(fixture.jobs().status(&status.id).unwrap());
        assert_eq!(ended.problem, Some(JobProblem::Interrupted));
    }
}

#[test]
fn a_late_start_checks_the_saved_restore_step() {
    let fixture = Fixture::new();
    let jobs = fixture.jobs();
    let mut starting = job(fixture.send(&restore_request(DatabaseKind::Postgresql, 1)).unwrap());
    let mut running = starting.clone();
    running.step = JobStep::RestoringData;
    jobs.write(&mut running).unwrap();
    fixture.server.postgres_down.set(true);
    let fail = |status: &mut JobStatus| jobs.end(status, JobState::Failed, Some(JobProblem::NotStarted));
    assert!(fail(&mut starting).is_err());
    fixture.server.postgres_down.set(false);
    fail(&mut starting).unwrap();
    assert_eq!(jobs.read(&starting.id).unwrap().unwrap().step, JobStep::RestoringData);
}

#[test]
fn only_a_marked_postgres_login_can_restore_without_a_database() {
    for (missing, owned, expected) in [
        (true, true, None),
        (true, false, Some(JobProblem::DatabaseNotOwned)),
        (false, false, Some(JobProblem::DatabaseNotOwned)),
        (false, true, None),
    ] {
        let fixture = Fixture::new();
        fixture.server.missing.set(missing);
        fixture.server.owned.set(owned);
        let mut request = serde_json::to_value(restore_request(DatabaseKind::Postgresql, 1)).unwrap();
        assert!(request["work"].get("allow_missing").is_none());
        request["work"]["allow_missing"] = true.into();
        let answer = fixture.jobs().start(&serde_json::to_vec(&request).unwrap()).unwrap();
        assert_eq!(job(answer).problem, expected);
        assert_eq!(fixture.started(), usize::from(expected.is_none()));
    }
}

#[test]
fn only_postgres_can_request_a_restore_without_a_database() {
    for kind in [DatabaseKind::Mysql, DatabaseKind::Mariadb] {
        let fixture = Fixture::new();
        let mut request = restore_request(kind, 1);
        let JobWork::RestoreDatabase { allow_missing, .. } = &mut request.work else {
            unreachable!()
        };
        *allow_missing = true;
        assert!(fixture.send(&request).is_err());
        assert_eq!(fixture.started(), 0);
    }
}

#[test]
fn a_switch_into_a_missing_name_needs_permission_and_the_marked_login() {
    for (missing, owned, problem) in [
        (true, true, None),
        (true, false, Some(JobProblem::DatabaseNotOwned)),
        (false, false, Some(JobProblem::DatabaseNotOwned)),
        (false, true, None),
    ] {
        let fixture = Fixture::new();
        fixture.server.missing.set(missing);
        fixture.server.owned.set(owned);
        let mut request: serde_json::Value = serde_json::from_slice(&switch(&id(NEW, 1))).unwrap();
        assert!(request["work"].get("allow_missing").is_none());
        if missing {
            assert!(fixture.jobs().start(&serde_json::to_vec(&request).unwrap()).is_err());
        }
        request["work"]["allow_missing"] = true.into();
        let answer = fixture.jobs().start(&serde_json::to_vec(&request).unwrap()).unwrap();
        assert_eq!(job(answer).problem, problem);
        assert_eq!(fixture.started(), usize::from(problem.is_none()));
    }
}

/// The name of the copy comes from the request to the part that makes it, and no copy is made twice.
#[test]
fn a_kept_mysql_restore_is_refused_beside_a_copy_with_its_name() {
    let (object, key) = restore::tests::seal(&mysql::tests::packed(script::DUMP));
    let storage = restore::tests::Storage::new(object.clone(), []);
    let fixture = Fixture::new();
    let mut request = restore_request(DatabaseKind::Mysql, 1);
    let JobWork::RestoreDatabase { download, keep_as, .. } = &mut request.work else {
        unreachable!()
    };
    *download = restore::tests::download(&storage.url, object.len(), &key);
    *keep_as = Some("planted_name_restored_20270103_040506".into());
    let id = &request.id;
    fixture.send(&request).unwrap();
    fixture
        .server
        .cgroup
        .replace(format!("0::/system.slice/{}\n", Lane::Jobs.unit(id)));
    fs::write(fixture.server.pipes.join(id), serde_json::to_vec(&request).unwrap()).unwrap();
    let jobs = fixture.jobs();
    jobs.run(id).unwrap();
    assert_eq!(jobs.read(id).unwrap().unwrap().problem, Some(JobProblem::CopyExists));
    assert!(!fixture.server.calls.borrow().join("\n").contains("CREATE"));
}
