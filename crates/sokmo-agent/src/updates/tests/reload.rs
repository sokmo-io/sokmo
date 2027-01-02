use super::*;

#[test]
fn a_process_belongs_to_a_service_a_site_or_nothing() {
    for (group, expected) in [
        (
            "0::/sokmo.slice/sokmo-sites.slice/shop-web.service\n",
            Some(("shop-web.service", true)),
        ),
        ("0::/system.slice/caddy.service\n", Some(("caddy.service", false))),
        (
            "0::/system.slice/system-postgresql.slice/postgresql@18-main.service\n",
            Some(("postgresql@18-main.service", false)),
        ),
        ("0::/system.slice/ssh.service/child\n", Some(("ssh.service", false))),
        ("0::/init.scope\n", Some(("init.scope", false))),
        ("0::/user.slice/user-1000.slice/session-3.scope\n", None),
        (
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/x.service\n",
            None,
        ),
        ("0::/system.slice/docker-1f2e.scope\n", None),
        ("0::/system.slice/run-r1.service\n", None),
        (
            "0::/system.slice/sokmo-job-019b4d3c-7a00-7c3e-9b1a-0123456789ab.service\n",
            None,
        ),
        (
            "0::/system.slice/sokmo-build-019b4d3c-7a00-7c3e-9b1a-0123456789ab.service\n",
            None,
        ),
        ("0::/system.slice/sokmo-build-step.service\n", None),
        (
            "0::/system.slice/sokmo-build-shop-web.service\n",
            Some(("sokmo-build-shop-web.service", false)),
        ),
        ("", None),
    ] {
        assert_eq!(unit(group), expected, "{group}");
    }
}

fn record(id: u64, php: bool) -> Record {
    let mut site = spec(id);
    if php {
        site.runtime = Some(sokmo_engine::Runtime::Php);
        site.php = Some(sokmo_engine::php::PhpVersion::V8_4);
    }
    Record {
        site,
        user: format!("site_{id}"),
        uid: 1000,
        installed: Default::default(),
        coming: Default::default(),
        asleep: false,
    }
}

#[test]
fn old_files_name_the_site_or_the_service() {
    let fixture = Fixture::new();
    let ssl = &["/usr/lib/x86_64-linux-gnu/libssl.so.3 (deleted)"][..];
    let records = [record(1, false), record(2, true)];
    let (rust, php) = (records[0].site.target().unwrap(), records[1].site.target().unwrap());
    fixture.process(10, &format!("{SLICE}/{}", rust.web_unit()), ssl);
    fixture.process(11, &format!("{SLICE}/{}", rust.worker_units()[0]), ssl);
    fixture.process(
        20,
        &format!("{SLICE}/{}", php.web_unit()),
        &["/usr/sbin/php-fpm8.4 (deleted)"],
    );
    fixture.process(
        30,
        "system.slice/system-postgresql.slice/postgresql@18-main.service",
        ssl,
    );
    fixture.process(40, "system.slice/caddy.service", ssl);
    fixture.process(50, "system.slice/dbus.service", ssl);
    // An old child of a service that was reloaded, and one with the new files.
    fixture.process(60, "system.slice/ssh.service", ssl);
    fixture.process(70, "system.slice/cron.service", &["/usr/sbin/cron"]);
    let mains = [
        (rust.web_unit(), 10),
        (rust.worker_units()[0].clone(), 11),
        (php.web_unit(), 20),
        ("postgresql@18-main.service".into(), 30),
        ("caddy.service".into(), 40),
        ("dbus.service".into(), 50),
        ("ssh.service".into(), 61),
    ];
    let text = mains
        .map(|(name, pid)| format!("MainPID={pid}\nId={name}\n"))
        .join("\n");
    fixture.server.mains.set(Box::leak(text.into_boxed_str()));

    let entry = |kind, site, unit: Option<&str>, php| OldFiles {
        kind,
        site,
        unit: unit.map(String::from),
        php,
    };
    assert_eq!(
        fixture
            .updates()
            .old_files(&registry::Inventory {
                records: records.into(),
                ..Default::default()
            })
            .unwrap(),
        [
            entry(OldFilesKind::PhpSite, Some(2), None, true),
            entry(OldFilesKind::Site, Some(1), None, false),
            entry(
                OldFilesKind::Postgresql,
                None,
                Some("postgresql@18-main.service"),
                false
            ),
            entry(OldFilesKind::Service, None, Some("caddy.service"), false),
            entry(OldFilesKind::Server, None, Some("dbus.service"), false),
        ]
    );
}

#[test]
fn a_refresh_reloads_php_sites_and_nothing_else() {
    let ssl = &["/usr/lib/x86_64-linux-gnu/libssl.so.3 (deleted)"][..];
    for (name, exec, expected) in [
        (
            "shop-web.service",
            "/usr/sbin/php-fpm8.4 --nodaemonize",
            Some("reload shop-web.service"),
        ),
        (
            "shop-worker@2.service",
            "/usr/bin/php8.4 /home/shop/shop/current/artisan queue:work",
            Some("--no-block try-restart shop-worker@2.service"),
        ),
        ("shop-scheduler.service", "/usr/bin/php8.4 artisan schedule:run", None),
        (
            "api-web.service",
            "/usr/bin/env SERVER_PORT=8101 /home/api/api/current/api",
            None,
        ),
        ("api-worker@1.service", "/home/api/api/current/api queue:work", None),
    ] {
        let fixture = Fixture::new();
        fixture.unit_file(&template(name), exec);
        fixture.process(50, &format!("{SLICE}/{name}"), ssl);
        fixture.process(51, "system.slice/caddy.service", ssl);
        let mains = format!("MainPID=50\nId={name}\n\nMainPID=51\nId=caddy.service\n");
        fixture.server.mains.set(Box::leak(mains.into_boxed_str()));
        fixture.updates().reload_sites().unwrap();
        assert_eq!(fixture.changes(), expected.into_iter().collect::<Vec<_>>(), "{name}");
    }
}

#[test]
fn nothing_reloads_while_dpkg_works() {
    let fixture = Fixture::new();
    let ssl = &["/usr/lib/x86_64-linux-gnu/libssl.so.3 (deleted)"][..];
    fixture.unit_file("shop-web.service", "/usr/sbin/php-fpm8.4 --nodaemonize");
    fixture.process(50, &format!("{SLICE}/shop-web.service"), ssl);
    fixture.server.mains.set("MainPID=50\nId=shop-web.service\n");
    let updates = fixture.updates();
    let changes = Changes::in_folder(&System, fixture.dir.path(), updates.dpkg_lock.clone(), Duration::ZERO);

    let dpkg = fs::File::create(&updates.dpkg_lock).unwrap();
    dpkg_works(&dpkg, true);
    // A refresh has this lock while it waits for dpkg, and the person at the button does not wait.
    let waits = host::lock(&updates.refresh_lock).unwrap();
    let refused = std::thread::scope(|scope| {
        let (tell, told) = std::sync::mpsc::channel();
        let locks = (updates.dpkg_lock.clone(), updates.refresh_lock.clone());
        scope.spawn(move || {
            let fixture = Fixture::new();
            let updates = Updates {
                dpkg_lock: locks.0,
                refresh_lock: locks.1,
                ..fixture.updates()
            };
            let _ = tell.send(
                updates
                    .restart(Duration::ZERO)
                    .map(drop)
                    .map_err(|error| error.to_string()),
            );
        });
        let answer = told.recv_timeout(Duration::from_secs(5));
        drop(waits);
        answer
    });
    assert_eq!(refused.unwrap().unwrap_err(), sokmo_engine::updates::INSTALLING);
    assert_eq!(
        updates.restart(Duration::ZERO).map(drop).unwrap_err().to_string(),
        sokmo_engine::updates::INSTALLING
    );
    fixture.dpkg_begins(1_798_000_000)();
    assert!(updates.refresh(&changes).is_err(), "the wait is over");
    // dpkg begins between the look at its lock and this.
    assert!(updates.reload_sites().is_err());
    fixture.dpkg_begins(1_798_000_060)();
    updates.reload_left().unwrap();
    assert_eq!(fixture.changes(), Vec::<String>::new());

    dpkg_works(&dpkg, false);
    fixture.unit_file("blog-web.service", "/usr/sbin/php-fpm8.4 --nodaemonize");
    fixture.started(&[("blog-web.service", 1_798_000_030)]);
    updates.restart(Duration::ZERO).unwrap().1.unwrap();
    assert_eq!(
        fixture.changes(),
        ["reload blog-web.service", "reload shop-web.service"]
    );
    updates.reload_left().unwrap();
    assert_eq!(fixture.changes(), ["reload shop-web.service"]);
    // Whether the sites answer afterwards is not part of this.
    let _ = updates.refresh(&changes);
    assert_eq!(fixture.changes(), ["reload shop-web.service"]);
}

#[test]
fn a_php_site_that_started_while_dpkg_worked_reloads_afterwards() {
    const BEGAN: u64 = 1_798_000_000;
    let fixture = Fixture::new();
    for name in ["shop", "late", "old", "last"] {
        fixture.unit_file(&format!("{name}-web.service"), "/usr/sbin/php-fpm8.4 --nodaemonize");
    }
    fixture.unit_file("shop-worker@.service", "/usr/bin/php8.4 artisan queue:work");
    fixture.unit_file("api-web.service", "/home/api/api/current/api");
    fixture.unit_file("reports-web.service", "/usr/sbin/php-fpm8.4");
    fixture.started(&[
        ("shop-web.service", BEGAN + 30),
        ("shop-worker@1.service", BEGAN + 30),
        ("api-web.service", BEGAN + 30),
        // Its open requests kept the new PHP waiting until dpkg worked.
        ("late-web.service", BEGAN - 5),
        ("old-web.service", BEGAN - 3600),
        ("last-web.service", BEGAN + 125),
    ]);
    let other = "\nId=reports-web.service\nActiveState=active\nStateChangeTimestamp=@1798000030\nSlice=system.slice\n";
    let off =
        "\nId=last-worker@1.service\nActiveState=inactive\nStateChangeTimestamp=@1798000030\nSlice=sokmo-sites.slice\n";
    fixture.server.states.borrow_mut().push_str(&format!("{other}{off}"));
    let updates = fixture.updates();
    updates.reload_sites().unwrap();
    assert_eq!(fixture.changes(), Vec::<String>::new(), "dpkg did not work");

    fixture.dpkg_begins(BEGAN)();
    // unattended-upgrades works in steps.
    fixture.dpkg_begins(BEGAN + 60)();
    fixture.dpkg_ends(BEGAN + 120);
    updates.reload_sites().unwrap();
    let expected = [
        "reload late-web.service",
        "reload shop-web.service",
        "--no-block try-restart shop-worker@1.service",
    ];
    assert_eq!(fixture.changes(), expected);
    updates.reload_sites().unwrap();
    assert_eq!(fixture.changes(), Vec::<String>::new(), "once is enough");
}

#[test]
fn a_site_that_reloads_when_dpkg_begins_again_reloads_once_more() {
    const BEGAN: u64 = 1_798_000_000;
    let fixture = Fixture::new();
    let ssl = &["/usr/lib/x86_64-linux-gnu/libssl.so.3 (deleted)"][..];
    fixture.unit_file("shop-web.service", "/usr/sbin/php-fpm8.4 --nodaemonize");
    fixture.process(50, &format!("{SLICE}/shop-web.service"), ssl);
    fixture.server.mains.set("MainPID=50\nId=shop-web.service\n");
    fixture.started(&[("shop-web.service", BEGAN - 3600)]);
    fixture.dpkg_begins(BEGAN)();
    fixture.dpkg_ends(BEGAN + 10);

    // The look at dpkg's lock was before this.
    *fixture.server.meanwhile.borrow_mut() = Some(Box::new(fixture.dpkg_begins(BEGAN + 60)));
    let updates = fixture.updates();
    updates.reload_sites().unwrap();
    assert_eq!(fixture.changes(), ["reload shop-web.service"]);

    // It has the new library, and perhaps not each extension.
    fixture.process(50, &format!("{SLICE}/shop-web.service"), &[]);
    fixture.started(&[("shop-web.service", BEGAN + 60)]);
    fixture.dpkg_ends(BEGAN + 90);
    updates.reload_sites().unwrap();
    assert_eq!(fixture.changes(), ["reload shop-web.service"]);
    fixture.started(&[("shop-web.service", BEGAN + 91)]);
    updates.reload_sites().unwrap();
    assert_eq!(fixture.changes(), Vec::<String>::new());
}

#[test]
fn an_installation_that_begins_during_a_restart_stops_it() {
    let fixture = Fixture::new();
    let ssl = &["/usr/lib/x86_64-linux-gnu/libssl.so.3 (deleted)"][..];
    let mut mains = String::new();
    for (pid, name) in (50..).zip(["blog-web.service", "shop-web.service"]) {
        fixture.unit_file(name, "/usr/sbin/php-fpm8.4 --nodaemonize");
        fixture.process(pid, &format!("{SLICE}/{name}"), ssl);
        mains += &format!("MainPID={pid}\nId={name}\n\n");
    }
    fixture.process(60, "system.slice/redis-server.service", ssl);
    mains += "MainPID=60\nId=redis-server.service\n";
    fixture.server.mains.set(Box::leak(mains.into_boxed_str()));
    let updates = fixture.updates();
    let dpkg = fs::File::create(&updates.dpkg_lock).unwrap();
    let begins = dpkg.try_clone().unwrap();
    *fixture.server.meanwhile.borrow_mut() = Some(Box::new(move || dpkg_works(&begins, true)));

    let error = updates.restart(Duration::ZERO).map(drop).unwrap_err().to_string();
    assert_eq!(error, INSTALLING);
    assert_eq!(fixture.changes(), ["reload blog-web.service"]);

    // The rest is for the refresh after it.
    dpkg_works(&dpkg, false);
    fixture.process(50, &format!("{SLICE}/blog-web.service"), &[]);
    updates.reload_sites().unwrap();
    assert_eq!(fixture.changes(), ["reload shop-web.service"]);

    // A site that cannot reload holds up no service.
    fixture.server.reject.set("reload shop-web.service");
    assert!(updates.restart(Duration::ZERO).unwrap().1.is_err());
    assert_eq!(
        fixture.changes(),
        ["reload shop-web.service", "restart redis-server.service"]
    );
}

#[test]
fn an_installation_that_begins_between_two_services_stops_the_restart() {
    let ssl = &["/usr/lib/x86_64-linux-gnu/libssl.so.3 (deleted)"][..];
    for (names, only) in [
        (["caddy.service", "redis-server.service"], "restart caddy.service"),
        (
            ["sokmo-web.service", "sokmo-worker.service"],
            "--no-block restart sokmo-web.service",
        ),
    ] {
        let fixture = Fixture::new();
        let mut mains = String::new();
        for (pid, name) in (50..).zip(names) {
            fixture.process(pid, &format!("system.slice/{name}"), ssl);
            mains += &format!("MainPID={pid}\nId={name}\n\n");
        }
        fixture.server.mains.set(Box::leak(mains.into_boxed_str()));
        let updates = fixture.updates();
        let dpkg = fs::File::create(&updates.dpkg_lock).unwrap();
        *fixture.server.meanwhile.borrow_mut() = Some(Box::new(move || {
            dpkg_works(&dpkg, true);
            // The lock ends with the file.
            std::mem::forget(dpkg);
        }));
        let error = updates.restart(Duration::ZERO).map(drop).unwrap_err().to_string();
        assert_eq!((error.as_str(), fixture.changes()), (INSTALLING, vec![only.to_owned()]));
    }
}

#[test]
fn a_person_does_not_wait_for_a_refresh_and_hears_what_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("refresh");
    let _refresh = host::lock(&path).unwrap();
    let (tell, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let fixture = Fixture::new();
        let updates = Updates {
            refresh_lock: path,
            ..fixture.updates()
        };
        let refused = updates.restart(Duration::ZERO).map(drop);
        let _ = tell.send(refused.map_err(|error| error.to_string()));
    });
    let answer = told.recv_timeout(Duration::from_secs(5));
    assert_eq!(
        answer.expect("it waits").unwrap_err(),
        sokmo_engine::updates::RESTARTING
    );
}

#[test]
fn a_site_that_could_not_reload_after_dpkg_gets_another_try() {
    const BEGAN: u64 = 1_798_000_000;
    let fixture = Fixture::new();
    for name in ["blog-web.service", "shop-web.service"] {
        fixture.unit_file(name, "/usr/sbin/php-fpm8.4 --nodaemonize");
    }
    fixture.started(&[("blog-web.service", BEGAN + 30), ("shop-web.service", BEGAN + 30)]);
    fixture.dpkg_begins(BEGAN)();
    fixture.dpkg_ends(BEGAN + 60);
    let updates = fixture.updates();
    fixture.server.reject.set("reload shop-web.service");
    assert!(updates.reload_sites().is_err());
    assert_eq!(
        fixture.changes(),
        ["reload blog-web.service", "reload shop-web.service"]
    );

    // A reload that fails also moves the time of the state.
    let states = |shop: u64| {
        let unit = |name: &str, started: u64| {
            format!(
                "Id={name}-web.service\nActiveState=active\nStateChangeTimestamp=@{}\nActiveEnterTimestamp=@{started}\n\
                 ExecMainStartTimestamp=@{started}\nSlice=sokmo-sites.slice\n",
                BEGAN + 80
            )
        };
        *fixture.server.states.borrow_mut() = [unit("blog", BEGAN + 30), unit("shop", shop)].join("\n");
    };
    states(BEGAN + 30);
    assert!(updates.reload_left().is_err());
    assert_eq!(fixture.changes(), ["reload shop-web.service"]);
    fixture.server.reject.set("");
    updates.reload_left().unwrap();
    assert_eq!(fixture.changes(), ["reload shop-web.service"]);
    updates.reload_left().unwrap();
    assert_eq!(fixture.changes(), Vec::<String>::new());

    // A new process since then needs nothing.
    fixture.started(&[("blog-web.service", BEGAN + 80), ("shop-web.service", BEGAN + 30)]);
    fixture.dpkg_begins(BEGAN)();
    fixture.server.reject.set("reload shop-web.service");
    assert!(updates.reload_sites().is_err());
    fixture.changes();
    fixture.server.reject.set("");
    states(BEGAN + 70);
    updates.reload_left().unwrap();
    assert_eq!(fixture.changes(), Vec::<String>::new());
    assert!(!updates.began.with_extension("seen").exists() && !updates.began.with_extension("failed").exists());
}

#[test]
fn php_that_still_starts_when_dpkg_is_done_reloads_later() {
    const BEGAN: u64 = 1_798_000_000;
    let fixture = Fixture::new();
    fixture.unit_file("shop-web.service", "/usr/sbin/php-fpm8.4 --nodaemonize");
    let state = |state: &str, changed: u64, active: u64| {
        *fixture.server.states.borrow_mut() = format!(
            "Id=shop-web.service\nActiveState={state}\nStateChangeTimestamp=@{changed}\n\
             ActiveEnterTimestamp=@{active}\nExecMainStartTimestamp=@{}\nSlice=sokmo-sites.slice\n",
            BEGAN + 59
        );
    };
    fixture.dpkg_begins(BEGAN)();
    fixture.dpkg_ends(BEGAN + 60);
    let updates = fixture.updates();
    state("activating", BEGAN + 59, BEGAN - 3600);
    updates.reload_sites().unwrap();
    assert_eq!(fixture.changes(), Vec::<String>::new());

    // PHP reads its extensions when it starts, and not when it is ready.
    state("active", BEGAN + 70, BEGAN + 70);
    updates.reload_sites().unwrap();
    assert_eq!(fixture.changes(), ["reload shop-web.service"]);
    updates.reload_sites().unwrap();
    assert_eq!(fixture.changes(), Vec::<String>::new());

    // Somebody else reloaded it before the refresh.
    fixture.dpkg_begins(BEGAN)();
    state("active", BEGAN + 75, BEGAN + 70);
    updates.reload_sites().unwrap();
    assert_eq!(fixture.changes(), Vec::<String>::new());
}

#[test]
fn a_mark_that_comes_at_the_same_moment_is_not_lost() {
    let fixture = Fixture::new();
    let updates = fixture.updates();
    let seen = updates.began.with_extension("seen");
    for _ in 0..5000 {
        let apt = std::thread::spawn({
            let mark = updates.began.clone();
            move || fs::write(mark, "").unwrap()
        });
        while !apt.is_finished() {
            updates.take_mark().unwrap();
        }
        apt.join().unwrap();
        assert!(updates.began.exists() || seen.exists());
        let _ = fs::remove_file(&updates.began);
        let _ = fs::remove_file(&seen);
    }
}

#[test]
fn a_restart_renews_services_and_leaves_the_rest_alone() {
    let fixture = Fixture::new();
    let ssl = &["/usr/lib/x86_64-linux-gnu/libssl.so.3 (deleted)"][..];
    let names = [
        "sokmo-web.service",
        "caddy.service",
        "postgresql@18-main.service",
        "systemd-logind.service",
        "redis-server.service",
        "mariadb.service",
    ];
    let mut mains = String::new();
    for (pid, name) in (50..).zip(names) {
        fixture.process(pid, &format!("system.slice/{name}"), ssl);
        mains += &format!("MainPID={pid}\nId={name}\n\n");
    }
    fixture.process(1, "init.scope", ssl);
    fixture.server.mains.set(Box::leak(mains.into_boxed_str()));
    // It is no reason to restart the MySQL of Sokmo.
    let old = |kind| fixture.updates().is_old(kind).unwrap();
    assert!(old(DatabaseKind::Mariadb) && old(DatabaseKind::Postgresql) && !old(DatabaseKind::Mysql));
    fixture.updates().restart_services().unwrap();
    assert_eq!(
        fixture.changes(),
        [
            "restart caddy.service",
            "restart redis-server.service",
            "--no-block restart sokmo-web.service",
        ]
    );
    fixture.server.reject.set("restart caddy.service");
    let error = fixture.updates().restart_services().unwrap_err().to_string();
    assert!(error.contains("caddy.service") && fixture.changes().len() == 3);
}

#[test]
fn a_deploy_between_installations_needs_no_reload() {
    const FIRST: u64 = 1_798_000_000;
    let fixture = Fixture::new();
    let updates = fixture.updates();
    for name in ["shop", "blog", "news"] {
        fixture.unit_file(&format!("{name}-web.service"), "/usr/sbin/php-fpm8.4");
    }
    fixture.dpkg_begins(FIRST)();
    fixture.dpkg_ends(FIRST + 60);
    fixture.started(&[("shop-web.service", FIRST + 30)]);
    fixture.server.reject.set("reload shop-web.service");
    assert!(updates.reload_sites().is_err());
    assert_eq!(fixture.changes(), ["reload shop-web.service"]);

    fixture.server.reject.set("");
    fixture.dpkg_begins(FIRST + 300)();
    fixture.dpkg_ends(FIRST + 360);
    fixture.started(&[
        ("shop-web.service", FIRST + 30),
        ("blog-web.service", FIRST + 180),
        ("news-web.service", FIRST + 330),
    ]);
    updates.reload_sites().unwrap();
    assert_eq!(
        fixture.changes(),
        ["reload news-web.service", "reload shop-web.service"]
    );
    updates.reload_left().unwrap();
    assert!(fixture.changes().is_empty());
}

#[test]
fn a_new_process_between_installations_cancels_its_own_retry() {
    const FIRST: u64 = 1_798_000_000;
    let fixture = Fixture::new();
    let updates = fixture.updates();
    fixture.unit_file("shop-web.service", "/usr/sbin/php-fpm8.4");
    fixture.dpkg_begins(FIRST)();
    fixture.dpkg_ends(FIRST + 60);
    fixture.started(&[("shop-web.service", FIRST + 30)]);
    fixture.server.reject.set("reload shop-web.service");
    assert!(updates.reload_sites().is_err());
    assert_eq!(fixture.changes(), ["reload shop-web.service"]);

    fixture.server.reject.set("");
    fixture.started(&[("shop-web.service", FIRST + 180)]);
    fixture.dpkg_begins(FIRST + 300)();
    fixture.dpkg_ends(FIRST + 360);
    updates.reload_left().unwrap();
    assert!(fixture.changes().is_empty());
}

#[test]
fn an_older_agents_time_and_the_retry_names_work_in_both_directions() {
    const FIRST: u64 = 1_798_000_000;
    let fixture = Fixture::new();
    let updates = fixture.updates();
    let seen = updates.began.with_extension("seen");
    fs::write(&seen, "").unwrap();
    time(&seen, FIRST);
    fixture.dpkg_ends(FIRST + 60);
    fixture.unit_file("shop-web.service", "/usr/sbin/php-fpm8.4");
    fixture.started(&[("shop-web.service", FIRST + 30)]);
    *fixture.server.states.borrow_mut() = fixture.server.states.take().replace("=active", "=activating");
    updates.reload_left().unwrap();
    assert!(fixture.changes().is_empty());

    // Older agents read only the modification time and one unit name per line.
    assert!(seen.metadata().unwrap().modified().is_ok());
    assert_eq!(
        fs::read_to_string(updates.began.with_extension("failed")).unwrap(),
        "shop-web.service\n"
    );
    fixture.started(&[("shop-web.service", FIRST + 30)]);
    updates.reload_left().unwrap();
    assert_eq!(fixture.changes(), ["reload shop-web.service"]);
}

#[test]
fn a_damaged_note_or_a_name_from_an_older_agent_keeps_no_reload_away() {
    const FIRST: u64 = 1_798_000_000;
    for damaged in [true, false] {
        let fixture = Fixture::new();
        let updates = fixture.updates();
        for name in ["blog-web.service", "shop-web.service"] {
            fixture.unit_file(name, "/usr/sbin/php-fpm8.4");
        }
        fixture.dpkg_begins(FIRST)();
        fixture.dpkg_ends(FIRST + 60);
        fixture.started(&[("shop-web.service", FIRST + 30)]);
        fixture.server.reject.set("reload shop-web.service");
        assert!(updates.reload_sites().is_err());
        fixture.changes();

        fixture.server.reject.set("");
        if damaged {
            fs::write(updates.began.with_extension("seen"), "{\"shop").unwrap();
        }
        // An older agent leaves `.seen` as it is, and writes a second name only here.
        let names = "blog-web.service\nshop-web.service\n";
        fs::write(updates.began.with_extension("failed"), names).unwrap();
        fixture.started(&[("blog-web.service", FIRST + 330), ("shop-web.service", FIRST + 30)]);
        fixture.dpkg_ends(FIRST + 360);
        updates.reload_left().unwrap();
        assert_eq!(
            fixture.changes(),
            ["reload blog-web.service", "reload shop-web.service"],
            "damaged: {damaged}"
        );
        assert!(!updates.began.with_extension("seen").exists());
    }
}

#[test]
fn restart_counts_a_starting_php_site_once_even_with_a_worker() -> Result<()> {
    const FIRST: u64 = 1_798_000_000;
    let fixture = Fixture::new();
    let updates = fixture.updates();
    fixture.unit_file("shop-web.service", "/usr/sbin/php-fpm8.4");
    fixture.unit_file("shop-worker@.service", "/usr/bin/php8.4 artisan queue:work");
    fixture.unit_file("api-web.service", "/home/api/api/current/api");
    fixture.dpkg_begins(FIRST)();
    fixture.dpkg_ends(FIRST + 60);
    fixture.started(&[
        ("shop-web.service", FIRST + 30),
        ("shop-worker@1.service", FIRST + 30),
        ("api-web.service", FIRST + 30),
    ]);
    let active = fixture.server.states.take();
    fixture.server.states.replace(active.replace("=active", "=activating"));
    let restart = || -> Result<UpdatesStatus> {
        let (_lock, restarted) = updates.restart(Duration::ZERO)?;
        let status = updates.after_restart(Default::default(), &restarted)?;
        restarted?;
        Ok(status)
    };
    let status = restart()?;
    assert!(fixture.changes().is_empty());
    assert!(status.old_files.is_empty());
    assert_eq!(serde_json::to_value(&status)?["php_sites_starting"], 1);
    keep("updates-status.starting", &status);

    fixture.server.states.replace(active);
    assert_eq!(serde_json::to_value(restart()?)?["php_sites_starting"], 0);
    assert_eq!(
        fixture.changes(),
        [
            "reload shop-web.service",
            "--no-block try-restart shop-worker@1.service"
        ]
    );
    Ok(())
}
