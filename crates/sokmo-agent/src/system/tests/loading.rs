use super::*;

const LOG: &str = "/etc/systemd/journald.conf.d/60-sokmo.conf";
const LOG_MARK: &str = "/var/lib/sokmo/journald-loading";
const RELOAD: &str = "daemon-reload";
const RESTART: &str = "restart systemd-journald.service";

fn loads(host: &Machine) -> Vec<String> {
    host.calls
        .take()
        .into_iter()
        .filter_map(|call| call.strip_prefix("/usr/bin/systemctl ").map(str::to_owned))
        .filter(|call| call.contains("reload") || call.contains("restart") || call.starts_with("reenable "))
        .collect()
}

fn configure(host: &Machine) -> Result<Vec<String>> {
    host.calls.take();
    configure_server(host, ProvisionRole::App, Ok((vec![saved(host)?], None)));
    let errors = tuning_errors(host);
    ensure!(errors.is_empty(), "{errors:?}");
    Ok(loads(host))
}

fn server() -> Result<Machine> {
    let (host, _) = upgrade();
    host.install("/var/lib/sokmo/role.json", Some("\"app\""))?;
    configure(&host)?;
    Ok(host)
}

// Let just one write through at a time, up to and including the file the program reads.
fn cut_after(host: &Machine, path: &str, apply: impl Fn() -> Result<()>) -> Result<()> {
    let wanted = host.config(path)?;
    host.install(path, Some("previous version"))?;
    host.calls.take();
    for _ in 0..2 {
        host.power.set(Some(1));
        let result = apply();
        host.power.set(None);
        assert!(result.is_err(), "{path}");
        if host.config(path)? == wanted {
            assert!(loads(host).is_empty(), "{path}");
            return Ok(());
        }
    }
    bail!("did not reach {path}")
}

#[test]
fn configure_loads_the_sites_limit_once_after_a_cut() -> Result<()> {
    let host = server()?;
    cut_after(&host, SLICE, || limit_sites(&host))?;
    assert_eq!(configure(&host)?, [RELOAD]);
    assert!(configure(&host)?.is_empty());
    Ok(())
}

#[test]
fn configure_loads_the_log_limit_once_after_a_cut() -> Result<()> {
    let host = server()?;
    cut_after(&host, LOG, || journald(&host))?;
    assert_eq!(configure(&host)?, [RESTART]);
    assert!(configure(&host)?.is_empty());
    Ok(())
}

#[test]
fn a_failed_load_keeps_each_limit_marked() -> Result<()> {
    let host = server()?;
    for (path, mark, command) in [(SLICE, UNITS_LOADING, RELOAD), (LOG, LOG_MARK, RESTART)] {
        let apply = || {
            if path == SLICE {
                limit_sites(&host)
            } else {
                journald(&host)
            }
        };
        cut_after(&host, path, apply)?;
        host.reject.set(command);
        assert!(apply().is_err(), "{command}");
        assert!(host.exists(mark)?);
        assert_eq!(loads(&host), [command]);
        host.reject.set("");
        assert_eq!(configure(&host)?, [command]);
        assert!(!host.exists(mark)?);

        // A refusal on the first try also leaves a mark, even if the file was put back.
        host.install(path, Some("old"))?;
        host.reject.set(command);
        assert!(apply().is_err());
        assert!(host.exists(mark)?);
        assert_eq!(host.config(path)?.as_deref(), Some("old"));
        host.reject.set("");
        apply()?;
        assert!(!host.exists(mark)?);
    }
    Ok(())
}

#[test]
fn neither_limit_changes_if_its_mark_cannot_be_written() -> Result<()> {
    let host = server()?;
    for (path, mark) in [(SLICE, UNITS_LOADING), (LOG, LOG_MARK)] {
        host.install(path, Some("old"))?;
        host.reject.set(mark);
        assert!(configure(&host).is_err());
        assert_eq!(host.config(path)?.as_deref(), Some("old"));
        assert!(loads(&host).is_empty());
        host.reject.set("");
        configure(&host)?;
    }
    Ok(())
}

#[test]
fn a_stuck_log_mark_is_reported_and_names_the_file() -> Result<()> {
    let host = server()?;
    host.save(LOG_MARK, b"")?;
    host.stuck.set(LOG_MARK);
    let error = configure(&host).unwrap_err().to_string();
    assert!(error.contains(LOG_MARK), "{error}");
    assert_eq!(loads(&host), [RESTART]);
    host.stuck.set("");
    assert_eq!(configure(&host)?, [RESTART]);
    assert!(configure(&host)?.is_empty());
    Ok(())
}

#[test]
fn each_agent_timer_reloads_its_own_schedule_after_a_cut() -> Result<()> {
    let host = server()?;
    for name in ["updates", "changes", "php-usage", "php-extensions"] {
        let unit = format!("sokmo-{name}.timer");
        let path = format!("/etc/systemd/system/{unit}");
        cut_after(&host, &path, || match name {
            "updates" => crate::updates::configure(&host),
            "changes" => crate::changes::configure(&host),
            "php-usage" => crate::usage::configure(&host),
            _ => crate::php::extensions::configure(&host),
        })?;
        assert_eq!(
            configure(&host)?,
            [RELOAD.to_owned(), format!("reenable {unit}"), format!("restart {unit}")]
        );
        assert!(configure(&host)?.is_empty());
    }
    Ok(())
}

#[test]
fn a_stuck_systemd_mark_does_not_stop_the_work_after_a_reload() -> Result<()> {
    let host = server()?;
    host.save(UNITS_LOADING, b"")?;
    host.stuck.set(UNITS_LOADING);
    limit_sites(&host)?;
    assert_eq!(loads(&host), [RELOAD]);
    assert!(host.exists(UNITS_LOADING)?);
    host.stuck.set("");
    assert_eq!(configure(&host)?, [RELOAD]);
    assert!(configure(&host)?.is_empty());
    Ok(())
}

#[test]
fn a_stuck_timer_mark_is_reported() -> Result<()> {
    let host = server()?;
    let mark = "/var/lib/sokmo/sokmo-changes.timer-loading";
    host.save(mark, b"")?;
    host.stuck.set(mark);
    let error = configure(&host).unwrap_err().to_string();
    assert!(error.contains(mark), "{error}");
    assert_eq!(
        loads(&host),
        [RELOAD, "reenable sokmo-changes.timer", "restart sokmo-changes.timer"]
    );
    Ok(())
}

fn database_server() -> Result<Machine> {
    let host = Machine::default();
    let list = r#"[{"kind":"mysql","source":"192.0.2.1","address":"192.0.2.2","until":1}]"#;
    host.install("/var/lib/sokmo/openings.json", Some(list))?;
    host.install("/var/lib/sokmo/role.json", Some("\"database\""))?;
    Ok(host)
}

#[test]
fn the_test_port_timer_is_loaded_after_a_cut() -> Result<()> {
    let host = database_server()?;
    let watch = || crate::openings::configure(&host);
    watch()?;
    cut_after(&host, "/etc/systemd/system/sokmo-openings.timer", watch)?;
    watch()?;
    assert_eq!(loads(&host), [RELOAD]);
    watch()?;
    assert!(loads(&host).is_empty());
    Ok(())
}

#[test]
fn the_test_port_units_stay_when_systemd_refuses_to_enable_the_timer() -> Result<()> {
    let host = database_server()?;
    host.reject.set("enable --now sokmo-openings.timer");
    assert!(crate::openings::configure(&host).is_err());
    for kind in ["timer", "service"] {
        assert!(host.exists(&format!("/etc/systemd/system/sokmo-openings.{kind}"))?);
    }
    host.reject.set("");
    host.calls.take();
    crate::openings::configure(&host)?;
    assert!(
        host.calls
            .borrow()
            .iter()
            .any(|call| call.ends_with("enable --now sokmo-openings.timer"))
    );
    Ok(())
}

#[test]
fn the_removed_log_mount_is_forgotten_after_a_cut() -> Result<()> {
    let host = nginx_server()?;
    let path = "/etc/systemd/system/var-lib-sokmo-refused.mount";
    let finish = || crate::protection::refresh(&host, &[]);
    finish()?;
    host.install(path, Some("old mount"))?;
    for _ in 0..2 {
        host.power.set(Some(1));
        finish()?;
        host.power.set(None);
        if !host.exists(path)? {
            break;
        }
    }
    assert!(!host.exists(path)?);
    assert!(loads(&host).is_empty());
    finish()?;
    assert_eq!(loads(&host), [RELOAD]);
    finish()?;
    assert!(loads(&host).is_empty());
    Ok(())
}

fn unit(path: &str) -> bool {
    path.starts_with("/etc/systemd/system/") && path != POOL && path != CHECK
}

fn timer(path: &str) -> bool {
    path.starts_with("/etc/systemd/system/sokmo-") && path.ends_with(".timer")
}

impl Machine {
    pub(super) fn load_units(&self, args: &[&str]) {
        match args {
            ["daemon-reload"] => self.load(unit),
            ["restart", "systemd-journald.service"] => self.load(|path| path == LOG),
            ["restart", name] | ["enable", "--now", name] if name.ends_with(".timer") => {
                let path = format!("/etc/systemd/system/{name}");
                if let Some(text) = self.loaded.borrow().get(&path) {
                    self.schedules.borrow_mut().insert(path, text.clone());
                }
            }
            _ => {}
        }
    }

    fn still_to_load(&self) -> Vec<String> {
        let files = self.files.borrow();
        let loaded = self.loaded.borrow();
        let schedules = self.schedules.borrow();
        let paths: BTreeSet<_> = files.keys().chain(loaded.keys()).collect();
        paths
            .into_iter()
            .filter(|path| {
                let text = files.get(*path);
                ((unit(path) || *path == LOG) && loaded.get(*path) != text)
                    || (timer(path) && schedules.get(*path) != text)
            })
            .cloned()
            .collect()
    }
}

#[derive(Clone, Copy, Debug)]
enum Server {
    Caddy,
    Nginx,
    Database,
    UnusedMount,
}

fn apply(host: &Machine) -> Result<()> {
    let records = registry::one(host, 1)?.into_iter().collect();
    configure_server(host, role(host)?, Ok((records, None)));
    Ok(())
}

impl Server {
    fn prepare(self, previous: bool) -> Result<Machine> {
        let host = match self {
            Self::Caddy => {
                let (host, _) = upgrade();
                host.install("/var/lib/sokmo/role.json", Some("\"app\""))?;
                host
            }
            Self::Nginx | Self::UnusedMount => nginx_server()?,
            Self::Database => database_server()?,
        };
        if previous {
            apply(&host)?;
            for (path, text) in host.files.borrow_mut().iter_mut() {
                if (unit(path) && path.contains("sokmo")) || path == LOG {
                    *text = "previous version".into();
                }
            }
        }
        if matches!(self, Self::UnusedMount) {
            host.install("/etc/systemd/system/var-lib-sokmo-refused.mount", Some("old mount"))?;
            host.mounted.set(true);
            host.links.replace([("requests.log".into(), "/dev/null".into())].into());
        }
        host.load(|path| unit(path) || path == LOG);
        for (path, text) in host.loaded.borrow().iter().filter(|(path, _)| timer(path)) {
            host.schedules.borrow_mut().insert(path.clone(), text.clone());
        }
        host.calls.take();
        Ok(host)
    }
}

fn changes(host: &Machine) -> Vec<String> {
    host.calls
        .take()
        .into_iter()
        .filter(|call| {
            if let Some(path) = call.strip_prefix("write ") {
                return path != TUNING_STATUS;
            }
            let Some(command) = call.strip_prefix("/usr/bin/systemctl ") else {
                return false;
            };
            !command.starts_with("is-")
                && !command.starts_with("--no-block ")
                && command != "enable --now sokmo-openings.timer"
        })
        .collect()
}

#[test]
fn configure_finishes_after_a_cut_at_every_step() -> Result<()> {
    for server in [Server::Caddy, Server::Nginx, Server::Database, Server::UnusedMount] {
        for previous in [false, true] {
            let whole = server.prepare(previous)?;
            whole.steps.set(Some(usize::MAX));
            apply(&whole)?;
            let steps = usize::MAX - whole.steps.take().unwrap();
            assert!(tuning_errors(&whole).is_empty(), "{:?}", tuning_errors(&whole));
            assert_eq!(whole.still_to_load(), Vec::<String>::new());

            for cut in 0..=steps {
                let where_cut = format!("{server:?}, previous units {previous}, cut after {cut} of {steps}");
                let host = server.prepare(previous)?;
                host.steps.set(Some(cut));
                apply(&host)?;
                host.steps.set(None);
                apply(&host)?;
                assert_eq!(host.files, whole.files, "{where_cut}");
                assert_eq!(host.links, whole.links, "{where_cut}");
                assert_eq!(host.still_to_load(), Vec::<String>::new(), "{where_cut}");

                host.calls.take();
                apply(&host)?;
                assert_eq!(changes(&host), Vec::<String>::new(), "{where_cut}");
            }
        }
    }
    Ok(())
}

#[test]
fn postrm_removes_every_agent_unit_that_configure_writes() -> Result<()> {
    let script = include_str!("../../../debian/postrm");
    let off = script.lines().find(|line| line.trim().starts_with("for timer in "));
    let off = off.context("no list of timers")?;
    let removed: BTreeSet<_> = script
        .lines()
        .filter_map(|line| line.trim().strip_prefix("rm -f "))
        .flat_map(str::split_whitespace)
        .collect();
    let mut missing = BTreeSet::new();
    for role in [ProvisionRole::App, ProvisionRole::AppDatabase, ProvisionRole::Database] {
        // With an open port of a database server, whose timer comes only then.
        let host = database_server()?;
        host.install("/var/lib/sokmo/role.json", Some(&format!("\"{}\"", role.as_str())))?;
        if role.has_sites() {
            host.install(CADDY, Some(OLD_CADDY))?;
        }
        restrict(&host, role)?;
        configure_server(&host, role, Ok((vec![], None)));
        assert!(tuning_errors(&host).is_empty(), "{:?}", tuning_errors(&host));
        for path in host.files.borrow().keys() {
            let name = path.rsplit('/').next().unwrap();
            let kind = name.rsplit('.').next().unwrap();
            if name.starts_with("sokmo-")
                && matches!(kind, "timer" | "service" | "socket" | "path")
                && !removed.contains(path.as_str())
            {
                missing.insert(name.to_owned());
            }
            assert!(kind != "timer" || off.contains(&format!(" {name}")), "{name} stays on");
        }
    }
    assert!(missing.is_empty(), "{missing:?}");
    Ok(())
}
