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
    assert_eq!(builds.sweep(now()).unwrap().as_deref(), Some(first.as_str()));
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
