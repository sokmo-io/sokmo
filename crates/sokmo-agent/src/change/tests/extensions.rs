use super::*;
use crate::php::extensions::look_after;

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
        at("ask /run/app-1-trial/web.sock"),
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
    assert_eq!(server.called("try-restart app-1-web.service"), 1);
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
