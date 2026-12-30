use super::*;
use crate::php::extensions::{end_all_temporary, look_after};

const WEB: &str = "/etc/systemd/system/app-1-web.service";

fn choice(names: &[&str], until: Option<u64>) -> Option<Chosen> {
    Some(Chosen {
        on: PhpExtensions::of(names.iter().copied()).unwrap(),
        until,
    })
}

/// The same version with these extensions.
fn with(names: &[&str]) -> Wanted<'static> {
    Wanted {
        version: OLD,
        extensions: choice(names, None),
        ..wanted()
    }
}

fn missing(told: &[Told]) -> Vec<String> {
    let names = told.iter().filter_map(|what| match what {
        Told::Missing(names) => Some(names.clone()),
        _ => None,
    });
    names.flatten().collect()
}

fn on_now(server: &Server) -> Vec<&'static str> {
    server.record().site.php_extensions.into()
}

fn in_an_hour() -> u64 {
    now().as_secs() + 3600
}

#[test]
fn an_extension_is_tried_by_name_and_reaches_web_pages_and_workers() {
    let server = Server::new();
    let (told, problem) = server.run_to(&with(&["imagick"]));
    assert_eq!(problem, None);
    assert_eq!(
        steps(&told),
        [
            JobStep::Checking,
            JobStep::Trying,
            JobStep::Changing,
            JobStep::RestartingWorkers
        ]
    );
    assert!(!told.iter().any(|what| matches!(what, Told::OldPhp(_))));
    server.whole(OLD);
    assert_eq!(on_now(&server), ["imagick"]);
    let folder = server.web_reads.borrow().clone().unwrap();
    assert_eq!(
        server.links.borrow()[&folder],
        BTreeMap::from([(
            "25-imagick.ini".to_owned(),
            "/etc/php/8.4/mods-available/imagick.ini".to_owned()
        )])
    );
    let calls = server.calls.borrow().clone();
    let at = |text: &str| calls.iter().position(|call| call.contains(text)).expect(text);
    let order = [
        at("link /etc/sokmo-php.d/app-1/"),
        at("/usr/sbin/php-fpm8.4 -m"),
        at("/usr/bin/php8.4 -m"),
        at("ask /run/app-1_trial/web.sock"),
        at("write /var/lib/sokmo/sites/1.changing"),
        at("restart app-1-web.service"),
        at("restart app-1-worker@1.service"),
        at("write /var/lib/sokmo/sites/1.json"),
    ];
    assert!(order.is_sorted(), "{order:?} in {calls:#?}");
    // The trial itself reads them too, in the sandbox of the site.
    let trial = calls.iter().find(|call| call.contains("--fpm-config")).unwrap();
    assert!(trial.contains(&format!("--setenv=PHP_INI_SCAN_DIR=:{folder} ")));
    let question = &calls[at("/usr/sbin/php-fpm8.4 -m")];
    for part in [
        "--uid=site_1",
        "--pipe --wait",
        "--property=NoNewPrivileges=yes",
        &folder,
    ] {
        assert!(question.contains(part), "{part}");
    }
    // Each command of a release too.
    let records = [server.record()];
    let (_, site, files, _) = crate::registered(&server, &records, 1).unwrap();
    let task = release::prepare(&server, &site, &files, "0000000ccccccc-3", "check").unwrap();
    assert!(task.unwrap().contains(&format!("--setenv=PHP_INI_SCAN_DIR=:{folder}")));

    assert!(check(&server, &with(&["imagick"])).is_err(), "it has it already");
    // Without any, the site is exactly as it was before.
    assert_eq!(server.run_to(&with(&[])).1, None);
    server.whole(OLD);
    assert!(!server.file(WEB).contains("PHP_INI_SCAN_DIR") && on_now(&server).is_empty());
    let text = server.file(&registry::path(1));
    assert!(!text.contains("php_extensions"), "{text}");
}

#[test]
fn a_site_with_trial_in_its_name_is_in_nobodys_way() {
    let server = Server::new();
    let unit = "/etc/systemd/system/app-1-trial-web.service".to_owned();
    server
        .files
        .borrow_mut()
        .insert(unit, "the web pages of app-1-trial".into());
    let (told, problem) = server.run_to(&with(&["imagick"]));
    assert_eq!((problem, missing(&told)), (None, Vec::new()));
    assert_eq!(on_now(&server), ["imagick"]);
    assert_eq!(server.called("app-1-trial-"), 0);
}

#[test]
fn a_trial_that_systemd_does_not_start_blames_no_extension() {
    for name in ["web", "terminal"] {
        let server = Server::new();
        let unit = format!("/etc/systemd/system/app-1_trial-{name}.service");
        server.files.borrow_mut().insert(unit, "in use".into());
        let (told, problem) = server.run_to(&with(&["imagick"]));
        assert_eq!(
            (problem, missing(&told)),
            (Some(JobProblem::TrialNotStarted), Vec::new())
        );
        assert_eq!(server.called("write /etc/") + server.called(" restart "), 0);
        assert!(on_now(&server).is_empty());
    }
}

#[test]
fn a_page_trial_that_systemd_does_not_start_blames_no_health_page() {
    let server = Server::new();
    let unit = "/etc/systemd/system/app-1_trial.service".to_owned();
    server.files.borrow_mut().insert(unit, "in use".into());
    let (told, problem) = server.run_to(&with(&["imagick"]));
    assert_eq!((problem, health(&told)), (Some(JobProblem::TrialNotStarted), None));
    assert_eq!(server.called("write /etc/") + server.called(" restart "), 0);
    assert!(on_now(&server).is_empty());
    // Whoever has the name keeps running.
    assert_eq!(server.called("stop "), 0);
    assert!(!server.files.borrow().contains_key("/run/app-1_trial.conf"));
}

#[test]
fn a_trial_that_cannot_be_prepared_blames_no_health_page() {
    let server = Server::new();
    server.run_is_full.set(true);
    let (told, problem) = server.run_to(&with(&["imagick"]));
    assert_eq!((problem, health(&told)), (Some(JobProblem::TrialNotStarted), None));
    assert_eq!(server.called("stop "), 0);
}

#[test]
fn a_php_that_cannot_be_run_blames_no_extension() {
    for code in [126, 127] {
        let server = Server::new();
        server.exit_code.set(code);
        let (told, problem) = server.run_to(&with(&["imagick"]));
        assert_eq!(
            (problem, missing(&told)),
            (Some(JobProblem::TrialNotStarted), Vec::new())
        );
        server.untouched();
    }
}

#[test]
fn a_list_of_modules_from_a_php_that_failed_does_not_count() {
    let server = Server::new();
    server.exit_code.set(1);
    let (told, problem) = server.run_to(&with(&["imagick"]));
    assert_eq!(problem, Some(JobProblem::ExtensionsNotLoaded));
    assert_eq!(missing(&told), ["imagick"]);
    server.untouched();
}

#[test]
fn a_trial_that_was_cut_off_is_taken_away_also_one_of_an_older_agent() {
    for name in ["app-1-trial", "app-1_trial"] {
        let server = Server::new();
        let pool = format!("/run/{name}.conf");
        server.files.borrow_mut().insert(pool.clone(), "trial".into());
        server.trial.set(Some(NEW));
        repair_all(&server).unwrap();
        assert_eq!(server.called(&format!("stop {name}.service")), 1, "{name}");
        assert!(!server.files.borrow().contains_key(&pool), "{name}");
        server.whole(OLD);
    }
}

#[test]
fn an_extension_that_does_not_load_never_reaches_the_live_site() {
    // PHP-FPM or only the PHP of the workers and the terminal.
    for program in ["php-fpm8.4", "bin/php8.4"] {
        let server = Server::new();
        server.broken.set((program, "imagick"));
        let (told, problem) = server.run_to(&with(&["imagick", "soap"]));
        assert_eq!(problem, Some(JobProblem::ExtensionsNotLoaded));
        assert_eq!(missing(&told), ["imagick"]);
        assert_eq!(steps(&told), [JobStep::Checking, JobStep::Trying]);
        assert_eq!(server.called("--fpm-config"), 0);
        server.untouched();
    }
}

#[test]
fn extensions_that_break_the_live_site_go_away_again() {
    let server = Server::new();
    let broken = |what: Told| {
        if matches!(what, Told::Step(JobStep::Changing)) {
            server.live.set([500, 500]);
        } else if matches!(what, Told::Step(JobStep::Restoring)) {
            server.live.set([200, 200]);
        }
        Ok(())
    };
    let error = server.change().run(&with(&["imagick"]), &mut { broken }).unwrap_err();
    assert_eq!(error.downcast::<JobProblem>().unwrap(), JobProblem::PhpUndone);
    server.whole(OLD);
    assert!(on_now(&server).is_empty());
}

#[test]
fn another_version_brings_the_extensions_along_or_says_so_first() {
    let server = Server::new();
    assert_eq!(server.run_to(&with(&["imagick"])).1, None);
    let (told, problem) = server.run();
    assert_eq!(problem, None);
    assert!(missing(&told).is_empty());
    server.whole(NEW);
    assert_eq!(on_now(&server), ["imagick"]);
    assert!(server.web_reads.borrow().as_ref().unwrap().contains("/8.5-"));

    let server = Server::new();
    assert_eq!(server.run_to(&with(&["imagick", "soap"])).1, None);
    server.forget_calls();
    let error = check(&server, &wanted()).unwrap_err().to_string();
    assert_eq!(error, "The server cannot install soap for PHP 8.5. Nothing was changed");
    assert!(server.calls.borrow().is_empty());
    // Without the one that is missing, both change together.
    let both = Wanted {
        extensions: choice(&["imagick"], None),
        ..wanted()
    };
    check(&server, &both).unwrap();
    assert_eq!(server.run_to(&both).1, None);
    server.whole(NEW);
    assert_eq!(on_now(&server), ["imagick"]);
}

#[test]
fn one_that_is_on_for_every_site_is_not_read_twice() {
    let server = Server::new();
    server.everywhere.set(&["imagick"]);
    assert_eq!(server.run_to(&with(&["imagick", "soap"])).1, None);
    let links = server.links.borrow();
    let names: Vec<_> = links.values().next().unwrap().keys().collect();
    assert_eq!(names, ["25-soap.ini"]);
}

#[test]
fn one_whose_package_is_gone_is_named() {
    let server = Server::new();
    let lost = Wanted {
        version: NEW,
        extensions: choice(&["imagick", "soap"], None),
        ..wanted()
    };
    let (told, problem) = server.run_to(&lost);
    assert_eq!(problem, Some(JobProblem::ExtensionsNotLoaded));
    assert_eq!(missing(&told), ["soap"]);
    server.untouched();
}

#[test]
fn a_site_without_a_release_can_have_extensions_for_its_first_deploy() {
    let server = Server::new();
    server.current.set("");
    server.web.set(None);
    let (told, problem) = server.run_to(&with(&["imagick"]));
    assert_eq!(problem, None);
    assert_eq!(on_now(&server), ["imagick"]);
    assert!(server.file(WEB).contains("PHP_INI_SCAN_DIR"));
    assert_eq!(steps(&told).last(), Some(&JobStep::RestartingWorkers));
    // It is still asked for by name, and no unit starts.
    assert_eq!((server.called(" -m"), server.called("ask ")), (2, 0));
    assert_eq!(server.called("try-restart app-1-worker@1.service"), 1);
    assert_eq!(server.called("try-restart app-1-web.service"), 1);

    let server = Server::new();
    server.current.set("");
    server.broken.set(("php", "imagick"));
    assert_eq!(
        server.run_to(&with(&["imagick"])).1,
        Some(JobProblem::ExtensionsNotLoaded)
    );
    assert!(on_now(&server).is_empty());
}

#[test]
fn an_extension_that_the_live_release_needs_stays() {
    let server = Server::new();
    assert_eq!(server.run_to(&with(&["imagick", "soap"])).1, None);
    // The health page answers without any of them.
    server.release_needs.set(&["gmp", "imagick"]);
    for left in [&["soap"][..], &[]] {
        server.forget_calls();
        let (told, problem) = server.run_to(&with(left));
        assert_eq!(problem, Some(JobProblem::MissingExtensions));
        assert_eq!(missing(&told), ["imagick"], "it lacked gmp before");
        assert_eq!(steps(&told), [JobStep::Checking]);
        server.untouched();
        assert_eq!(on_now(&server), ["imagick", "soap"]);
    }
    // What it lacks anyway keeps no other one.
    assert_eq!(server.run_to(&with(&["imagick"])).1, None);
    // A check that was killed says nothing about the release.
    server.release_needs.set(&[]);
    for says in ["planted: killed\n", "\n"] {
        server.check.set(says);
        server.forget_calls();
        assert_eq!(server.run_to(&with(&[])).1, Some(JobProblem::CheckFailed));
        server.untouched();
        assert_eq!(on_now(&server), ["imagick"]);
    }
    server.check.set("");
    assert_eq!(server.run_to(&with(&[])).1, None);
    server.whole(OLD);
    assert!(on_now(&server).is_empty());
}

#[test]
fn only_a_lasting_extension_that_goes_away_is_asked_about() {
    let server = debugged();
    server.release_needs.set(&["xdebug", "gmp"]);
    // Without Xdebug, and with another one.
    assert_eq!(server.run_to(&with(&["imagick"])).1, None);
    assert_eq!(server.run_to(&with(&["imagick", "soap"])).1, None);
    assert_eq!(server.called("app-1-artisan.service"), 0);
    // Before the first deploy there is no release to ask.
    server.current.set("");
    assert_eq!(server.run_to(&with(&["imagick"])).1, None);
    assert_eq!(server.called("--unit=app-1-artisan.service"), 0);
}

#[test]
fn a_change_of_extensions_that_was_cut_off_at_any_moment_is_repaired() {
    let last = {
        let server = Server::new();
        server.run_to(&with(&["imagick"]));
        server.count.get()
    };
    let mut ended = [0, 0];
    for moment in 1..=last + 1 {
        let server = Server::new();
        server.kill_at.set(moment);
        let _ = server.change().run(&with(&["imagick"]), &mut |_| Ok(()));
        server.trial.set(None);
        for again in 1.. {
            server.forget_calls();
            server.kill_at.set(again);
            if repair_all(&server).is_ok() {
                break;
            }
        }
        server.revive();
        server.whole(OLD);
        ended[on_now(&server).len()] += 1;
    }
    assert!(ended[0] > 0 && ended[1] > 0, "{ended:?}");
}

#[test]
fn xdebug_needs_a_time_and_keeps_it() {
    let server = Server::new();
    let error = check(&server, &with(&["xdebug"])).unwrap_err().to_string();
    assert_eq!(error, "Xdebug and PCOV need a time after which they end");
    let until = in_an_hour();
    let timed = |until| Wanted {
        extensions: choice(&["xdebug"], Some(until)),
        ..with(&[])
    };
    assert_eq!(server.run_to(&timed(until)).1, None);
    assert_eq!(server.record().site.php_extensions_until, Some(until));
    // Another one beside it does not change the time, and a new time is a change of its own.
    assert_eq!(server.run_to(&with(&["xdebug", "imagick"])).1, None);
    assert_eq!(server.record().site.php_extensions_until, Some(until));
    assert_eq!(server.run_to(&timed(until + 60)).1, None);
    assert_eq!(server.record().site.php_extensions_until, Some(until + 60));
    // It goes with the last one that needs it.
    assert_eq!(server.run_to(&with(&["imagick"])).1, None);
    assert_eq!(server.record().site.php_extensions_until, None);
    server.whole(OLD);
}

/// Xdebug for some time, and imagick for good.
fn debugged() -> Server {
    let server = Server::new();
    let both = Wanted {
        extensions: choice(&["imagick", "xdebug"], Some(in_an_hour())),
        ..with(&[])
    };
    assert_eq!(server.run_to(&both).1, None);
    server.forget_calls();
    server
}

#[test]
fn a_temporary_extension_goes_without_a_trial_and_the_others_stay() {
    let server = debugged();
    // Nobody can keep it on by breaking the page.
    server.live.set([500, 500]);
    end_temporary(&server, 1).unwrap();
    server.whole(OLD);
    assert_eq!(on_now(&server), ["imagick"]);
    assert_eq!(server.record().site.php_extensions_until, None);
    assert_eq!(server.called("ask ") + server.called("trial"), 0);
    assert_eq!(server.called("systemctl try-restart app-1-web.service"), 1);
    assert_eq!(server.called("--no-block try-restart app-1-worker@1.service"), 1);
}

#[test]
fn the_end_waits_for_a_deploy_and_for_another_change() {
    let server = debugged();
    deploy_goes_on(&server, 1, BETWEEN_COMMANDS).unwrap();
    end_temporary(&server, 1).unwrap();
    assert_eq!(on_now(&server).len(), 2);
    server.files.borrow_mut().remove(&registry::deploying(1));
    let running = try_hold(&server, 1).unwrap();
    end_temporary(&server, 1).unwrap();
    assert_eq!(on_now(&server).len(), 2);
    drop(running);
    let restarts = crate::host::own_lock(&server, 1).unwrap();
    end_temporary(&server, 1).unwrap();
    assert_eq!(on_now(&server).len(), 2);
    drop(restarts);
    end_temporary(&server, 1).unwrap();
    server.whole(OLD);
    assert_eq!(on_now(&server), ["imagick"]);
    // A site that is gone by then is not a problem.
    end_temporary(&server, 2).unwrap();
}

#[test]
fn the_time_is_over_after_it_and_with_a_clock_that_was_set_back() {
    let at = now();
    let hours = |count: u64| Duration::from_secs(count * 3600);
    for (now, left) in [(at, 2), (at + hours(2), 1), (at - hours(20), 2), (at - hours(48), 1)] {
        let server = debugged();
        look_after(&server, now).unwrap();
        server.whole(OLD);
        assert_eq!(on_now(&server).len(), left);
        // The folder with Xdebug goes too.
        assert_eq!(server.links.borrow().len(), 1);
    }
    // A job is at work.
    let server = debugged();
    let _job = php::extensions::lock(&server).unwrap();
    look_after(&server, at + hours(2)).unwrap();
    assert_eq!(on_now(&server).len(), 2);
}

#[test]
fn an_end_that_was_cut_off_at_any_moment_comes_a_minute_later() {
    let last = {
        let server = debugged();
        end_temporary(&server, 1).unwrap();
        server.count.get()
    };
    assert!(last > 5, "{last}");
    for moment in 1..=last {
        let server = debugged();
        server.kill_at.set(moment);
        let _ = end_temporary(&server, 1);
        server.revive();
        end_temporary(&server, 1).unwrap();
        repair_all(&server).unwrap();
        server.whole(OLD);
        assert_eq!(on_now(&server), ["imagick"], "{moment}");
    }
}

#[test]
fn a_site_that_goes_takes_its_folders_along_and_no_other() {
    let server = debugged();
    let other = "/etc/sokmo-php.d/app-12/8.4-1".to_owned();
    let links = server.links.borrow().values().next().unwrap().clone();
    server.links.borrow_mut().insert(other.clone(), links);
    forget(&server, &server.record().site.target().unwrap()).unwrap();
    assert_eq!(server.links.borrow().keys().collect::<Vec<_>>(), [&other]);
}

/// The same choice, and these are tried again.
fn again(on: &[&str], names: &[&str]) -> Wanted<'static> {
    Wanted {
        again: PhpExtensions::of(names.iter().copied()).unwrap(),
        ..with(on)
    }
}

fn held(server: &Server) -> Vec<&'static str> {
    server.record().site.php_extensions_held.into()
}

/// A live site with these extensions, of which `bad` does not load any more.
fn broken_site(names: &[&str], bad: &'static str) -> Server {
    let server = Server::new();
    assert_eq!(server.run_to(&with(names)).1, None);
    server.broken.set(("", bad));
    server.restart_web();
    server.forget_calls();
    server
}

impl Server {
    fn restart_web(&self) {
        systemctl(self, &["restart"], &["app-1-web.service".into()]).unwrap();
    }

    /// The whole job. `packages` is what apt does in its middle.
    fn retry(&self, wanted: &Wanted, packages: impl FnOnce()) -> (Vec<Told>, Option<JobProblem>) {
        assert!(self.change().hold_back(wanted).unwrap());
        packages();
        self.run_to(wanted)
    }
}

#[test]
fn one_that_is_tried_again_comes_back_after_a_trial_of_its_own() {
    let server = broken_site(&["imagick", "soap"], "imagick");
    let wanted = again(&["imagick", "soap"], &["imagick"]);
    check(&server, &wanted).unwrap();
    assert!(server.change().hold_back(&wanted).unwrap());
    // Whatever apt brings now, the live site does not read it: also not after a restart.
    server.whole(OLD);
    assert_eq!((on_now(&server).len(), held(&server)), (2, vec!["imagick"]));
    assert_eq!(server.called("restart") + server.called("write /etc/"), 0);
    server.broken.set(("", ""));
    server.restart_web();
    assert!(!server.web_has.borrow().contains("IMAGICK") && server.web_has.borrow().contains("SOAP"));

    server.forget_calls();
    let (told, problem) = server.run_to(&wanted);
    assert_eq!(problem, None);
    assert_eq!(
        steps(&told),
        [
            JobStep::Checking,
            JobStep::Trying,
            JobStep::Changing,
            JobStep::RestartingWorkers
        ]
    );
    assert_eq!(health(&told), None);
    server.whole(OLD);
    assert!(held(&server).is_empty() && server.web_has.borrow().contains("IMAGICK"));
    let trial = "--setenv=PHP_INI_SCAN_DIR=:/etc/sokmo-php.d/app-1/trial ";
    assert_eq!(server.called(trial), 3);
    assert_eq!(server.links.borrow().len(), 1);
    // A press on an old page finds nothing to do.
    assert!(!server.change().hold_back(&wanted).unwrap());
    server.whole(OLD);
}

#[test]
fn one_that_still_does_not_work_leaves_the_site_as_it_was() {
    let wanted = again(&["imagick", "soap"], &["imagick"]);
    // It does not load.
    let server = broken_site(&["imagick", "soap"], "imagick");
    let (told, problem) = server.retry(&wanted, || {});
    assert_eq!(problem, Some(JobProblem::ExtensionsNotLoaded));
    assert_eq!(missing(&told), ["imagick"]);
    server.untouched();
    assert_eq!((on_now(&server).len(), held(&server)), (2, vec!["imagick"]));
    // It loads, and the page breaks with it: in the trial, or only live.
    let server = broken_site(&["imagick", "soap"], "imagick");
    let (told, problem) = server.retry(&wanted, || {
        server.broken.set(("", ""));
        server.tried.set(500);
    });
    assert_eq!(problem, Some(JobProblem::TrialFailed));
    assert_eq!(health(&told), Some(Some(500)));
    server.untouched();
    let server = broken_site(&["imagick", "soap"], "imagick");
    assert!(server.change().hold_back(&wanted).unwrap());
    server.broken.set(("", ""));
    let bad = |what: Told| {
        match what {
            Told::Step(JobStep::Changing) => server.live.set([500, 500]),
            Told::Step(JobStep::Restoring) => server.live.set([200, 200]),
            _ => {}
        }
        Ok(())
    };
    let error = server.change().run(&wanted, &mut { bad }).unwrap_err();
    assert_eq!(error.downcast::<JobProblem>().unwrap(), JobProblem::PhpUndone);
    server.whole(OLD);
    assert_eq!(held(&server), ["imagick"]);
    assert!(!server.web_has.borrow().contains("IMAGICK"));
    // It is still in the status as one that does not load.
    let sites = Php::new(&server, Duration::ZERO)
        .site_extensions(&server.records().unwrap())
        .unwrap();
    assert_eq!(
        (sites[0].on, &sites[0].failing[..]),
        (wanted.extensions.unwrap().on, &["imagick".to_owned()][..])
    );
}

#[test]
fn a_page_that_is_broken_by_the_missing_extension_does_not_stop_the_retry() {
    let wanted = again(&["imagick"], &["imagick"]);
    // Every other change still refuses.
    let server = broken_site(&["imagick"], "imagick");
    server.page_needs.set("imagick");
    assert_eq!(server.run_to(&with(&[])).1, Some(JobProblem::SiteUnhealthy));
    let (told, problem) = server.retry(&wanted, || server.broken.set(("", "")));
    assert_eq!((problem, health(&told)), (None, Some(None)));
    server.whole(OLD);
    assert!(held(&server).is_empty());

    // The page has another problem too. Both are as bad as before, and the extension is back.
    let server = broken_site(&["imagick"], "imagick");
    server.live.set([503, 503]);
    server.tried.set(503);
    let (told, problem) = server.retry(&wanted, || server.broken.set(("", "")));
    assert_eq!((problem, health(&told)), (None, Some(Some(503))));
    server.whole(OLD);
    assert!(held(&server).is_empty());

    // Another error than before is no repair, and no answer is worse than any.
    for tried in [500, 1] {
        let server = broken_site(&["imagick"], "imagick");
        server.live.set([503, 503]);
        server.tried.set(tried);
        let (_, problem) = server.retry(&wanted, || server.broken.set(("", "")));
        assert_eq!(problem, Some(JobProblem::TrialFailed));
        server.untouched();
    }
}

#[test]
fn a_php_that_ends_with_an_extension_comes_back_without_it() {
    let server = broken_site(&["imagick", "soap"], "");
    server.crashes.set("imagick");
    server.live.set([1, 1]);
    let wanted = again(&["imagick", "soap"], &["imagick"]);
    // The other one only looks broken.
    assert!(server.change().hold_back(&wanted).unwrap());
    assert_eq!(held(&server), ["imagick"]);
    assert!(!server.links.borrow().keys().any(|folder| folder.ends_with("trial")));
    assert_eq!(server.run_to(&wanted).1, Some(JobProblem::ExtensionsNotLoaded));
    server.restart_web();
    assert!(server.web_has.borrow().contains("SOAP"));
    // Any answer is better than none.
    server.crashes.set("");
    server.tried.set(500);
    let answers = |what: Told| {
        if matches!(what, Told::Step(JobStep::Changing)) {
            server.live.set([500, 500]);
        }
        Ok(())
    };
    server.change().run(&wanted, &mut { answers }).unwrap();
    server.whole(OLD);
    assert!(held(&server).is_empty());
}

#[test]
fn another_change_keeps_what_is_held_back() {
    let server = broken_site(&["imagick", "soap"], "imagick");
    let wanted = again(&["imagick", "soap"], &["imagick"]);
    assert_eq!(server.retry(&wanted, || {}).1, Some(JobProblem::ExtensionsNotLoaded));
    // Its settings, and another extension. The broken one stops neither.
    let settings = Wanted {
        settings: Some(CHOSEN),
        ..chosen()
    };
    assert_eq!(server.run_to(&settings).1, None);
    assert_eq!(server.run_to(&with(&["imagick", "soap", "gmp"])).1, None);
    server.whole(OLD);
    assert_eq!((on_now(&server).len(), held(&server)), (3, vec!["imagick"]));
    // It is no part of the choice any more, so a new one starts fresh.
    assert_eq!(server.run_to(&with(&["soap"])).1, None);
    assert!(held(&server).is_empty());
    server.whole(OLD);
    // Another version tries all of them.
    let server = broken_site(&["imagick"], "imagick");
    let wanted = again(&["imagick"], &["imagick"]);
    assert_eq!(server.retry(&wanted, || {}).1, Some(JobProblem::ExtensionsNotLoaded));
    let (told, problem) = server.run();
    assert_eq!(
        (problem, missing(&told)),
        (Some(JobProblem::ExtensionsNotLoaded), vec!["imagick".to_owned()])
    );
    assert_eq!(held(&server), ["imagick"]);
    server.broken.set(("", ""));
    assert_eq!(server.run().1, None);
    server.whole(NEW);
    assert!(held(&server).is_empty());
}

#[test]
fn a_retry_changes_nothing_else() {
    let server = broken_site(&["imagick"], "imagick");
    for wrong in [
        again(&["imagick", "soap"], &["imagick"]),
        again(&["imagick"], &["soap"]),
        Wanted {
            version: NEW,
            ..again(&["imagick"], &["imagick"])
        },
        Wanted {
            settings: Some(CHOSEN),
            ..again(&["imagick"], &["imagick"])
        },
    ] {
        assert!(check(&server, &wrong).is_err());
        let error = server.change().hold_back(&wrong).unwrap_err();
        assert_eq!(error.downcast::<JobProblem>().unwrap(), JobProblem::SiteChanged);
    }
    server.untouched();
    assert!(held(&server).is_empty());
}

#[test]
fn a_retry_that_was_cut_off_at_any_moment_is_repaired() {
    let wanted = again(&["imagick", "soap"], &["imagick"]);
    let try_it = |server: &Server| -> Result<()> {
        if server.change().hold_back(&wanted)? {
            server.broken.set(("", ""));
            server.change().run(&wanted, &mut |_| Ok(()))?;
        }
        Ok(())
    };
    let last = {
        let server = broken_site(&["imagick", "soap"], "imagick");
        try_it(&server).unwrap();
        server.count.get()
    };
    let mut ended = [0, 0];
    for moment in 1..=last + 1 {
        let server = broken_site(&["imagick", "soap"], "imagick");
        server.kill_at.set(moment);
        let _ = try_it(&server);
        server.trial.set(None);
        server.revive();
        repair_all(&server).unwrap();
        look_after(&server, now()).unwrap();
        server.whole(OLD);
        assert!(
            !server.links.borrow().keys().any(|folder| folder.ends_with("trial")),
            "{moment}"
        );
        let has = server.web_has.borrow().contains("IMAGICK");
        assert!(server.web_has.borrow().contains("SOAP"));
        assert!(!has || held(&server).is_empty(), "{moment}");
        ended[usize::from(has)] += 1;
    }
    assert!(ended[0] > 0 && ended[1] > 0, "{ended:?}");
}

#[test]
fn a_longer_time_asks_nothing_of_the_site() {
    let server = debugged();
    server.live.set([500, 500]);
    let until = in_an_hour() + 7200;
    let longer = Wanted {
        extensions: choice(&["imagick", "xdebug"], Some(until)),
        ..with(&[])
    };
    check(&server, &longer).unwrap();
    assert_eq!(server.run_to(&longer).1, None);
    assert_eq!(server.record().site.php_extensions_until, Some(until));
    assert_eq!(*server.calls.borrow(), ["write /var/lib/sokmo/sites/1.json"]);
    server.whole(OLD);
}

/// `site apply` comes from the panel, which only knows what it asked for last.
#[test]
fn only_a_job_changes_the_extensions_of_a_site() {
    let server = Server::new();
    let mut spec: sokmo_engine::agent::SiteSpec = SiteSpecOn(OLD).into();
    spec.id = 2;
    spec.php_extensions = PhpExtensions::of(["imagick"]).unwrap();
    let error = crate::apply(&server, spec, &server.records().unwrap()).unwrap_err();
    assert_eq!(
        error.to_string(),
        "PHP extensions come with a job, after the site is there"
    );
}

#[test]
fn removing_the_agent_ends_temporary_extensions_even_beside_a_damaged_site() -> Result<()> {
    let server = with_sites(2);
    let wanted = Wanted {
        extensions: choice(&["imagick", "xdebug", "pcov"], Some(in_an_hour())),
        ..with(&[])
    };
    assert_eq!(server.run_to(&wanted).1, None);
    server.forget_calls();
    let mut other = registry::one(&server, 2)?.unwrap();
    other.site.php_extensions = PhpExtensions::of(["pcov"])?;
    other.site.php_extensions_until = Some(in_an_hour());
    other.save(&server)?;
    let damaged = registry::arrival_path(2);
    server.set(&damaged, "{");
    let failure = end_all_temporary(&server).unwrap_err();
    let site = registry::one(&server, 1)?.unwrap().site;
    assert_eq!(site.php_extensions, PhpExtensions::of(["imagick"])?);
    assert_eq!(site.php_extensions_until, None);
    assert!(failure.to_string().contains("site 2"), "{failure}");
    assert_eq!(server.file(&damaged), "{");
    // A slow request of one site must not use up the time of the next one.
    assert_eq!(server.called("--no-block try-restart app-1-web.service"), 1);
    assert_eq!(server.called("--no-block try-restart app-1-worker@1.service"), 1);
    assert_eq!(server.called("apt-get"), 0);
    server.files.borrow_mut().remove(&damaged);
    assert_eq!(
        registry::one(&server, 2)?.unwrap().site.php_extensions,
        other.site.php_extensions
    );
    let _busy = host::own_lock(&server, 2)?;
    server.whole(OLD);
    assert!(
        end_all_temporary(&server)
            .unwrap_err()
            .to_string()
            .contains("app2.example.com")
    );
    assert_eq!(server.called("try-restart app-1-web.service"), 1);
    Ok(())
}

#[test]
fn removing_the_agent_names_each_site_that_is_busy() -> Result<()> {
    const SITE: &str = "a deploy or another change of this site is running";
    let server = with_sites(2);
    for id in [1, 2] {
        let mut record = registry::one(&server, id)?.unwrap();
        record.site.php_extensions = PhpExtensions::of(["xdebug"])?;
        record.site.php_extensions_until = Some(in_an_hour());
        record.save(&server)?;
    }
    let says = || end_all_temporary(&server).unwrap_err().to_string();
    let both = |why: &str| format!("app1.example.com: {why}. app2.example.com: {why}.");
    let job = php::extensions::lock(&server)?;
    assert_eq!(says(), "Another job is working with PHP on this server.");
    drop(job);
    for name in ["sokmo-agent.lock", "sokmo-configure.lock"] {
        let _lock = host::lock(server.lock_dir().join(name))?;
        assert_eq!(says(), both("another command of the agent is running"), "{name}");
    }
    let locks = (host::own_lock(&server, 1)?, host::own_lock(&server, 2)?);
    assert_eq!(says(), both(SITE));
    drop(locks);
    let changes = (try_hold(&server, 1)?.unwrap(), try_hold(&server, 2)?.unwrap());
    assert_eq!(says(), both(SITE));
    drop(changes);
    for id in [1, 2] {
        server.set(&registry::removing(id), "");
    }
    assert_eq!(says(), both(SITE));
    for id in [1, 2] {
        server.files.borrow_mut().remove(&registry::removing(id));
    }
    deploy_goes_on(&server, 1, BETWEEN_COMMANDS)?;
    assert!(says().starts_with(&format!("app1.example.com: {SITE}. ")));
    assert_eq!(server.called("systemctl"), 0);
    Ok(())
}

/// dpkg ends the command after a while, and then there is no agent for a long time.
#[test]
fn a_removal_that_was_cut_off_at_any_moment_leaves_an_app_that_starts() -> Result<()> {
    let last = {
        let server = debugged();
        end_all_temporary(&server)?;
        server.whole(OLD);
        server.count.get()
    };
    assert!(last > 5, "{last}");
    for moment in 1..=last {
        let server = debugged();
        server.kill_at.set(moment);
        let _ = end_all_temporary(&server);
        // The server starts again: every unit reads a folder that is there.
        for (path, text) in server.files.borrow().iter() {
            let folder = path.starts_with("/etc/systemd/system/").then(|| reads(text)).flatten();
            assert!(
                folder.is_none_or(|folder| server.links.borrow().contains_key(&folder)),
                "{path} after {moment}"
            );
        }
        assert_eq!(runs(&server.file(WEB)), Some(OLD));
        // A new agent comes. The time of a site that was not finished counts on.
        server.revive();
        repair_all(&server)?;
        server.whole(OLD);
        look_after(&server, now() + Duration::from_secs(2 * 3600))?;
        server.whole(OLD);
        assert_eq!(on_now(&server), ["imagick"], "{moment}");
    }
    Ok(())
}

#[test]
fn removing_the_agent_first_puts_back_a_change_that_was_cut_off() -> Result<()> {
    let last = {
        let server = debugged();
        assert_eq!(server.run_to(&chosen()).1, None);
        server.count.get()
    };
    for moment in 1..=last {
        let server = debugged();
        server.kill_at.set(moment);
        let _ = server.change().run(&chosen(), &mut |_| Ok(()));
        server.trial.set(None);
        server.revive();
        end_all_temporary(&server)?;
        server.whole(OLD);
        assert_eq!(on_now(&server), ["imagick"], "{moment}");
    }
    Ok(())
}
