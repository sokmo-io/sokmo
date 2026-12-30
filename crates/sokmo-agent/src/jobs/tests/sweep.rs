use super::*;

#[test]
fn a_damaged_status_holds_up_the_next_job_only_until_the_unit_ends() {
    let fixture = Fixture::new();
    let (first, next) = (id(NEW, 1), id(NEW, 2));
    fixture.start(&first).unwrap();
    fs::write(fixture.jobs().path(&first), "damaged").unwrap();

    assert_eq!(fixture.start(&next).unwrap(), JobAnswer::Busy { running: first });
    assert_eq!(fixture.jobs().status(&next).unwrap(), JobAnswer::Unknown);
    assert_eq!(fixture.started(), 1);

    fixture.server.state.set("failed");
    assert_eq!(job(fixture.start(&next).unwrap()).state, JobState::Running);
}

#[test]
fn a_damaged_status_stays_when_systemd_cannot_confirm_the_end() {
    let fixture = Fixture::new();
    let old = id(DAY * 8, 1);
    let path = fixture.jobs().path(&old);
    fs::write(&path, "damaged").unwrap();
    let busy = JobAnswer::Busy { running: old };
    for state in ["unavailable", "", "unrecognized", "deactivating"] {
        fixture.server.state.set(state);
        assert_eq!(fixture.start(&id(NEW, 2)).unwrap(), busy, "{state}");
        assert_eq!(fs::read_to_string(&path).unwrap(), "damaged");
    }
    assert_eq!(fixture.started(), 0);
}

#[test]
fn a_damaged_build_status_checks_the_build_unit() {
    let fixture = Fixture::new();
    let builds = Jobs {
        lane: Lane::Builds,
        ..fixture.jobs()
    };
    let first = id(NEW, 1);
    fs::write(builds.path(&first), "damaged").unwrap();
    fixture.server.state.set("activating");
    assert!(matches!(
        builds.sweep(now(), &JobWork::SetComposer { version: None, newest: None }, Cleanup::locked()).unwrap(),
        super::super::sweep::Admission::Busy(running) if running == first
    ));
    let unit = format!("sokmo-build-{first}.service");
    assert!(fixture.server.calls.borrow().iter().any(|call| call.ends_with(&unit)));
}

#[test]
fn old_files_go_away_and_damaged_ones_do_not_block() {
    let fixture = Fixture::new();
    let folder = fixture.dir.path().join("jobs");
    let (old, recent) = (id(DAY * 8, 1), id(DAY * 6, 2));
    for name in [
        &format!("{old}.json"),
        &format!("{recent}.json"),
        ".tmpAbC",
        &format!("{old}.stop"),
        &format!("{old}.log"),
        &format!("{recent}.log"),
    ] {
        fs::write(folder.join(name), "damaged").unwrap();
    }
    let new = id(NEW, 3);
    fixture.start(&new).unwrap();
    let mut names: Vec<_> = fs::read_dir(&folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [format!("{recent}.json"), format!("{recent}.log"), format!("{new}.json")]
    );
    const { assert!(KEEP.as_secs() > JOB_ID_VALID.as_secs()) };
}

#[test]
fn a_job_file_that_cannot_be_read_is_never_swept_as_an_old_result() {
    let fixture = Fixture::new();
    let path = fixture.jobs().path(&id(NEW, 1));
    fs::create_dir(&path).unwrap();
    assert!(fixture.send(&php_request(&id(NEW, 2))).is_err());
    assert_eq!(fixture.started(), 0);
    assert!(path.is_dir());
}

thread_local! {
    pub(in crate::jobs) static TIME: Cell<Option<Instant>> = const { Cell::new(None) };
    static HANG: Cell<&'static str> = const { Cell::new("") };
}

fn hang(sql: &'static str) {
    TIME.set(Some(Instant::now()));
    HANG.set(sql);
}

pub(super) fn simulate_delay(program: &str, args: &[&str], input: &[u8]) -> Result<()> {
    if !input.is_empty() && !HANG.get().is_empty() && String::from_utf8_lossy(input).contains(HANG.get()) {
        assert_eq!(program, "/usr/bin/timeout", "a hung query must be killed");
        let seconds: u64 = args[1].parse().unwrap();
        assert!(seconds > 0);
        TIME.set(Some(TIME.get().unwrap() + Duration::from_secs(seconds)));
        bail!("planted private detail");
    }
    Ok(())
}

#[test]
fn a_hung_postgresql_never_answers_a_switch_or_confirms_cleanup() {
    for sql in [
        "pg_terminate_backend",
        "SELECT count(*) FROM pg_database WHERE",
        "DROP ROLE",
    ] {
        let fixture = Fixture::new();
        let jobs = fixture.jobs();
        let old = if sql == "DROP ROLE" {
            fixture.interrupted(DatabaseKind::Postgresql, 1)
        } else {
            let old = id(NEW, 1);
            jobs.start(&switch(&old)).unwrap();
            fixture.server.state.set("inactive");
            old
        };
        hang(sql);
        let before = TIME.get().unwrap();
        let error = jobs.status(&old).unwrap_err().to_string();
        assert!(error.contains("PostgreSQL") && !error.contains("planted"), "{error}");
        let elapsed = TIME.get().unwrap() - before;
        assert!(!elapsed.is_zero() && elapsed <= Duration::from_secs(15));
        fixture.pending(&old);
        fixture
            .server
            .cgroup
            .replace(format!("0::/system.slice/{}\n", Lane::Jobs.unit(&old)));
        let before = TIME.get().unwrap();
        assert!(jobs.finish(&old, "exit-code").is_err());
        assert_eq!(TIME.get().unwrap() - before, Duration::from_secs(60));
        fixture.pending(&old);
    }
}

#[test]
fn two_hung_cleanups_share_one_start_budget() {
    let fixture = Fixture::new();
    let first = fixture.interrupted(DatabaseKind::Mysql, 1);
    let second = fixture.interrupted(DatabaseKind::Postgresql, 2);
    hang("SELECT");
    let before = TIME.get().unwrap();
    fixture.runs(php_request(&id(NEW, 3)));
    let elapsed = TIME.get().unwrap() - before;
    assert!(!elapsed.is_zero() && elapsed <= Duration::from_secs(15), "{elapsed:?}");
    for old in [&first, &second] {
        fixture.pending(old);
    }
    fixture.refused(backup(DatabaseKind::Mysql, 4), DatabaseKind::Mysql);
    fixture.refused(backup(DatabaseKind::Postgresql, 5), DatabaseKind::Postgresql);
}

#[test]
fn a_hung_program_leaves_time_for_the_one_that_the_next_job_needs() {
    for (hangs, needed, sql) in [
        (DatabaseKind::Postgresql, DatabaseKind::Mysql, "pg_terminate_backend"),
        (DatabaseKind::Mysql, DatabaseKind::Postgresql, "mysql.user"),
    ] {
        for (first, second) in [(1, 2), (2, 1)] {
            let fixture = Fixture::new();
            let stuck = fixture.interrupted(hangs, first);
            let ready = fixture.interrupted(needed, second);
            fixture.down(needed).set(false);
            hang(sql);
            fixture.runs(backup(needed, 3));
            fixture.pending(&stuck);
            assert_eq!(job(fixture.jobs().status(&ready).unwrap()).state, JobState::Failed);
        }
    }
}

#[test]
fn an_unfamiliar_state_needs_the_end_of_its_unit() {
    for end in ["inactive", "failed"] {
        let fixture = Fixture::new();
        let first = id(NEW, 1);
        let mut status = job(fixture.start(&first).unwrap());
        status.state = JobState::Unknown;
        fixture.jobs().write(&mut status).unwrap();
        let next = id(NEW, 2);
        for state in ["active", "unavailable", "deactivating", ""] {
            fixture.server.state.set(state);
            assert_eq!(
                fixture.start(&next).unwrap(),
                JobAnswer::Busy { running: first.clone() }
            );
        }
        fixture.server.state.set(end);
        assert_eq!(job(fixture.start(&next).unwrap()).state, JobState::Running);
    }
}

#[test]
fn stop_while_cleanup_waits_is_remembered_until_it_succeeds() {
    let fixture = Fixture::new();
    let old = fixture.interrupted(DatabaseKind::Postgresql, 1);
    assert!(fixture.jobs().stop(&old).is_err());
    fixture.pending(&old);
    CLOCK.set(Some(now() + KEEP + DAY));
    fixture.runs(php_request(&id(NEW, 2)));
    fixture.server.postgres_down.set(false);
    assert_eq!(job(fixture.jobs().status(&old).unwrap()).state, JobState::Stopped);
}

#[test]
fn silence_is_no_proof_the_site_database_or_its_leftovers_are_gone() {
    for (kind, sql) in [
        (DatabaseKind::Mysql, "SELECT 'database'"),
        (DatabaseKind::Postgresql, "SELECT count(*) FROM pg_database d"),
        (DatabaseKind::Postgresql, "SELECT json_build_object"),
    ] {
        let fixture = Fixture::new();
        let request = ClearJob {
            id: id(NEW, 1),
            database: DatabaseIdentity { kind, ..database() },
        };
        hang(sql);
        let error = fixture
            .jobs()
            .clear(&serde_json::to_vec(&request).unwrap())
            .unwrap_err();
        assert!(!error.to_string().contains(NO_SUCH_DATABASE));
    }
}
