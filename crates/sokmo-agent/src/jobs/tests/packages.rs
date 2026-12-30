use super::*;

#[test]
fn a_job_with_packages_may_write_everywhere_and_dpkg_is_not_killed() {
    let args = unit_args(&php_request(&id(NEW, 1)), Path::new(DIR));
    for limit in [
        "RuntimeMaxSec=1800",
        "MemoryMax=1024M",
        "LimitFSIZE=1024M",
        "TasksMax=512",
        "KillMode=mixed",
        "TimeoutStopSec=600",
        "StandardError=null",
    ] {
        assert!(args.contains(&format!("--property={limit}")), "{limit}");
    }
    assert!(
        !args
            .iter()
            .any(|arg| arg.contains("Protect") || arg.contains("ReadWrite"))
    );
    const { assert!(APT_WAIT.as_secs() * 2 < JobLimits::PACKAGES.seconds as u64) };
}

#[test]
fn a_php_job_that_was_cut_off_repairs_apt_before_it_reports() {
    let fixture = Fixture::new();
    let jobs = fixture.jobs();
    let id = id(NEW, 1);
    let status = job(jobs.start(&serde_json::to_vec(&php_request(&id)).unwrap()).unwrap());
    assert_eq!((status.kind, status.state), (JobKind::InstallPhp, JobState::Running));
    fixture
        .server
        .cgroup
        .replace(format!("0::/system.slice/{}\n", Lane::Jobs.unit(&id)));
    let repairs = || {
        let calls = fixture.server.calls.borrow();
        calls.iter().filter(|call| call.contains("--configure -a")).count()
    };
    fixture.server.memory_events.set("oom 1\noom_kill 1\n");
    jobs.finish(&id, "oom-kill").unwrap();
    assert_eq!(repairs(), 1);
    let status = job(jobs.status(&id).unwrap());
    assert_eq!(status.problem, Some(JobProblem::MemoryLimit));
    jobs.finish(&id, "success").unwrap();
    assert_eq!(repairs(), 1);
}

fn change_request(id: &str) -> JobRequest {
    JobRequest {
        work: JobWork::ChangePhp {
            settings: None,
            extensions: None,
            site: 7,
            owner: "owner-7".into(),
            version: PhpVersion::V8_5,
            health_path: "/up".into(),
        },
        ..php_request(id)
    }
}

#[test]
fn a_change_of_an_unknown_site_starts_nothing_and_says_so() {
    let fixture = Fixture::new();
    let request = serde_json::to_vec(&change_request(&id(NEW, 1))).unwrap();
    let error = fixture.jobs().start(&request).unwrap_err();
    assert_eq!(error.to_string(), "This server has no such site");
    assert_eq!((fixture.started(), fixture.kept()), (0, String::new()));
}

#[test]
fn a_change_that_was_cut_off_puts_the_site_back_before_it_reports() {
    for (damaged, stop, step, state, problem) in [
        (
            false,
            false,
            JobStep::Changing,
            JobState::Failed,
            Some(JobProblem::TimeLimit),
        ),
        (false, true, JobStep::Changing, JobState::Stopped, None),
        // Also a requested stop must not hide a site that is still broken.
        (
            true,
            true,
            JobStep::Changing,
            JobState::Failed,
            Some(JobProblem::PhpNotRestored),
        ),
        (
            false,
            false,
            JobStep::Installing,
            JobState::Failed,
            Some(JobProblem::TimeLimit),
        ),
    ] {
        let fixture = Fixture::new();
        let jobs = fixture.jobs();
        let id = id(NEW, 1);
        let mut status = job(fixture.start(&id).unwrap());
        status.kind = JobKind::ChangePhp;
        status.step = step;
        jobs.write(&mut status).unwrap();
        if stop {
            fs::write(jobs.stopping(&id), "").unwrap();
        }
        fixture
            .server
            .cgroup
            .replace(format!("0::/system.slice/{}\n", Lane::Jobs.unit(&id)));
        fixture.server.damaged.set(damaged);
        jobs.finish(&id, "timeout").unwrap();
        let status = job(jobs.status(&id).unwrap());
        assert_eq!((status.state, status.problem), (state, problem));
        // apt was at work only in the first step.
        let calls = fixture.server.calls.borrow();
        let repaired = calls.iter().any(|call| call.contains("--configure -a"));
        assert_eq!(repaired, step == JobStep::Installing);
    }
}

#[test]
fn a_record_that_cannot_be_read_does_not_make_a_cut_off_change_of_another_site_look_broken() {
    let fixture = Fixture::new();
    let jobs = fixture.jobs();
    let id = id(NEW, 1);
    let mut status = job(fixture.start(&id).unwrap());
    status.kind = JobKind::ChangePhp;
    status.step = JobStep::Installing;
    jobs.write(&mut status).unwrap();
    fixture
        .server
        .cgroup
        .replace(format!("0::/system.slice/{}\n", Lane::Jobs.unit(&id)));
    fixture.server.neighbour.set(true);
    jobs.finish(&id, "timeout").unwrap();
    let status = job(jobs.status(&id).unwrap());
    assert_eq!(status.problem, Some(JobProblem::TimeLimit));
    // The repair of apt was left out too, as long as this counted as a site that stays broken.
    let calls = fixture.server.calls.borrow();
    assert!(calls.iter().any(|call| call.contains("--configure -a")));
}

#[test]
fn a_server_that_shuts_down_is_not_a_site_that_stays_broken() {
    let fixture = Fixture::new();
    let jobs = fixture.jobs();
    let id = id(NEW, 1);
    let mut status = job(fixture.start(&id).unwrap());
    status.kind = JobKind::ChangePhp;
    status.step = JobStep::Changing;
    jobs.write(&mut status).unwrap();
    fixture
        .server
        .cgroup
        .replace(format!("0::/system.slice/{}\n", Lane::Jobs.unit(&id)));
    fixture.server.shuts_down.set(true);
    // Nothing starts any more, so every check of the change fails too.
    for problem in [JobProblem::TrialFailed, JobProblem::PhpNotRestored] {
        assert_eq!(
            jobs.cause(&status, Some(problem)).unwrap(),
            Some(JobProblem::Interrupted)
        );
    }
    assert_eq!(jobs.cause(&status, None).unwrap(), None);
    fixture.server.damaged.set(true);
    jobs.finish(&id, "signal").unwrap();
    let status = job(jobs.status(&id).unwrap());
    assert_eq!(
        (status.state, status.problem),
        (JobState::Failed, Some(JobProblem::Interrupted))
    );
}

#[test]
fn what_a_change_reports_is_kept_for_the_panel() {
    let fixture = Fixture::new();
    let jobs = fixture.jobs();
    let id = id(NEW, 1);
    let mut status = job(fixture.start(&id).unwrap());
    let old = OldPhp {
        scheduler: 1,
        ..OldPhp::default()
    };
    for told in [
        Told::Step(JobStep::Trying),
        Told::Missing(vec!["gmp".into()]),
        Told::Health(Some(500)),
        Told::OldPhp(old),
    ] {
        jobs.tell(&mut status, told).unwrap();
    }
    let kept = jobs.read(&id).unwrap().unwrap();
    assert_eq!(
        (kept.step, kept.health, kept.old_php),
        (JobStep::Trying, Some(500), Some(old))
    );
    assert_eq!(kept.missing, ["gmp"]);
    jobs.end(&mut status, JobState::Failed, Some(JobProblem::SiteUnhealthy))
        .unwrap();
    keep("job-status.failed", &jobs.status(&id).unwrap());
}

#[test]
fn a_program_that_the_kernel_ended_for_memory_is_not_blamed() {
    let fixture = Fixture::new();
    let jobs = fixture.jobs();
    let status = job(jobs
        .start(&serde_json::to_vec(&php_request(&id(NEW, 1))).unwrap())
        .unwrap());
    let failed = Some(JobProblem::PackagesFailed);
    assert_eq!(jobs.cause(&status, failed).unwrap(), failed);
    fixture.server.calls.borrow_mut().clear();
    fixture.server.memory_events.set("oom 1\noom_kill 1\n");
    assert_eq!(jobs.cause(&status, None).unwrap(), None);
    assert!(fixture.server.calls.borrow().is_empty());
    assert_eq!(jobs.cause(&status, failed).unwrap(), Some(JobProblem::MemoryLimit));
    assert!(
        fixture
            .server
            .calls
            .borrow()
            .iter()
            .any(|call| call.contains("--configure -a"))
    );
}

#[test]
fn what_apt_says_is_in_the_status_while_it_works() {
    let fixture = Fixture::new();
    let jobs = fixture.jobs();
    let mut status = job(fixture.start(&id(NEW, 1)).unwrap());
    fixture
        .server
        .apt
        .set("echo 'Setting up first (1) ...'; sleep 3; echo 'Setting up second (1) ...'");
    let path = jobs.path(&status.id);
    let watcher = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(2200));
        serde_json::from_slice::<JobStatus>(&fs::read(path).unwrap()).unwrap()
    });
    let problem = jobs.packages(&mut status, |php| php.repair()).unwrap();
    assert_eq!(watcher.join().unwrap().output.lines, ["Setting up first (1) ..."]);
    jobs.end(&mut status, JobState::Succeeded, problem).unwrap();
    keep("job-status", &jobs.status(&status.id).unwrap());
    // The last line comes with the result, however soon after it that is.
    let kept = jobs.read(&status.id).unwrap().unwrap();
    assert_eq!(kept.output.lines.len(), 2);
}

#[test]
fn a_flood_from_a_package_leaves_a_small_status_without_its_secrets() {
    let fixture = Fixture::new();
    let jobs = fixture.jobs();
    let mut status = job(fixture.start(&id(NEW, 1)).unwrap());
    fixture.server.apt.set(
        r#"printf '\033]0;planted\007\033[31mE: \033[2J"\\https://acme:planted@apt.example.com/planted\033[0m\n'
        echo 'Your new password is planted'
        echo 'Setting up the password planted ...' >&2
        head -c 2000000 /dev/zero | tr '\0' '"'; echo
        i=0; while [ $i -lt 5000 ]; do i=$((i+1)); echo "Setting up a$i (1) ..."; done
        printf 'E: '; head -c 2000000 /dev/zero | tr '\0' '"'"#,
    );
    jobs.packages(&mut status, |php| php.repair()).unwrap();
    jobs.end(&mut status, JobState::Succeeded, None).unwrap();
    let kept = fixture.kept();
    assert!(!kept.contains("planted") && !kept.contains("u001b"), "{kept}");
    assert!(kept.len() < 32 * 1024, "{}", kept.len());
    let output = jobs.read(&status.id).unwrap().unwrap().output;
    assert_eq!(output.lines.len(), MAX_OUTPUT_LINES);
    assert_eq!(output.before as usize + output.lines.len(), 5002);
}

#[test]
fn a_status_that_cannot_be_written_does_not_stop_apt() {
    let fixture = Fixture::new();
    let mut status = job(fixture.start(&id(NEW, 1)).unwrap());
    let nowhere = Jobs {
        dir: fixture.dir.path().join("gone"),
        ..fixture.jobs()
    };
    fixture
        .server
        .apt
        .set("echo 'Setting up a (1) ...'; sleep 1.5; echo 'Setting up b (1) ...'");
    assert_eq!(nowhere.packages(&mut status, |php| php.repair()).unwrap(), None);
    assert_eq!(status.output.lines.len(), 2);
}
