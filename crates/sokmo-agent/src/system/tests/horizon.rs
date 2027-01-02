//! Whether a site has Horizon stands beside its record.

use serde_json::Value;
use sokmo_engine::agent::SiteSpec;

use super::*;

/// The record as agent 0.18.0 knows it. One that it refuses stops its work on every site of the server.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
pub(super) struct OldRecord {
    site: OldSite,
    user: Option<Value>,
    uid: Value,
    installed: Option<Value>,
    coming: Option<Value>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct OldSite {
    id: Value,
    user: Option<Value>,
    database: Option<Value>,
    share_with: Option<Value>,
    owner: Value,
    slug: Value,
    domain: Value,
    aliases: Value,
    www_redirect: Value,
    port: Value,
    binary_name: Value,
    workers: Value,
    queues: Value,
    runtime: Option<Value>,
    php: Option<Value>,
    php_settings: Option<Value>,
    php_extensions: Option<Value>,
    php_extensions_until: Option<Value>,
    php_extensions_held: Option<Value>,
    redirects: Option<Value>,
    arrival: Option<Value>,
    web_server: Option<Value>,
    database_kind: Option<Value>,
}

fn wanted(horizon: bool) -> SiteSpec {
    SiteSpec { horizon, ..php_spec(1) }
}

fn server() -> Result<Machine> {
    let host = Machine::default();
    host.php.set(true);
    host.known.set(true);
    host.install("/var/lib/sokmo/role.json", Some("\"app\""))?;
    host.install(CADDY, Some(OLD_CADDY))?;
    Ok(host)
}

/// Every record here, also one of a setup that has begun, and how many there are.
fn readable_by_an_older_agent(host: &Machine) -> usize {
    let files = host.files.borrow();
    let in_registry = |end| {
        let files = files.iter();
        files.filter(move |(path, _)| path.starts_with(registry::DIR) && path.ends_with(end))
    };
    for (path, text) in in_registry(".json") {
        serde_json::from_str::<OldRecord>(text).unwrap_or_else(|error| panic!("{path}: {error}\n{text}"));
    }
    for (path, text) in in_registry(".creating") {
        serde_json::from_str::<OldSite>(text).unwrap_or_else(|error| panic!("{path}: {error}\n{text}"));
    }
    in_registry(".json").count() + in_registry(".creating").count()
}

fn unit(host: &Machine) -> String {
    host.config("/etc/systemd/system/app-1-worker@.service")
        .unwrap()
        .unwrap()
}

#[test]
fn an_older_agent_can_read_the_record_of_a_site_with_horizon() -> Result<()> {
    let host = server()?;
    crate::apply(&host, wanted(true), &[])?;
    assert_eq!(readable_by_an_older_agent(&host), 1);
    assert!(host.records()?[0].site.horizon && registry::one(&host, 1)?.unwrap().site.horizon);
    assert!(unit(&host).contains(" horizon; fi; "));

    // An update of the agent changes nothing.
    let before = unit(&host);
    configure_server(&host, ProvisionRole::App, Ok((host.records()?, None)));
    assert!(tuning_errors(&host).is_empty(), "{:?}", tuning_errors(&host));
    assert_eq!(unit(&host), before);

    // The older one writes the usual workers and leaves the word alone. A newer one after it brings Horizon back.
    let old = registry::Record::decode(&host.config(&registry::path(1))?.unwrap(), None)?;
    let beside = host.config(&registry::horizon_path(1))?;
    configure_server(&host, ProvisionRole::App, Ok((vec![old], None)));
    assert!(tuning_errors(&host).is_empty(), "{:?}", tuning_errors(&host));
    assert!(!unit(&host).contains("horizon"));
    host.install(&registry::horizon_path(1), beside.as_deref())?;
    configure_server(&host, ProvisionRole::App, Ok((host.records()?, None)));
    assert_eq!(unit(&host), before);

    crate::apply(&host, wanted(false), &host.records()?)?;
    assert!(!host.exists(&registry::horizon_path(1))? && !unit(&host).contains("horizon"));
    crate::apply(&host, wanted(true), &host.records()?)?;
    crate::remove_site(&host, &host.records()?, 1, crate::removal::When::Always, None, None)?;
    assert!(!host.exists(&registry::horizon_path(1))?);
    Ok(())
}

#[test]
fn a_change_to_horizon_can_be_cut_off_anywhere() -> Result<()> {
    for new in [true, false] {
        let mut seen = 0;
        for steps in 0.. {
            let host = server()?;
            if !new {
                crate::apply(&host, wanted(false), &[])?;
            }
            let records = host.records()?;
            host.steps.set(Some(steps));
            let done = crate::apply(&host, wanted(true), &records).is_ok();
            host.steps.set(None);
            seen += readable_by_an_older_agent(&host);
            crate::apply(&host, wanted(true), &host.records()?)?;
            assert!(host.records()?[0].site.horizon, "after {steps} steps");
            assert!(unit(&host).contains(" horizon; fi; "));
            if done {
                break;
            }
        }
        assert!(seen > 5, "{seen}");
    }
    Ok(())
}

/// Where the first call with this is.
fn place(host: &Machine, call: &str) -> usize {
    let calls = host.calls.borrow();
    let found = calls.iter().position(|one| one.contains(call));
    found.unwrap_or_else(|| panic!("no {call} in {calls:#?}"))
}

/// The agent can be killed at any moment, and anybody can let systemd load the file then. The first worker would
/// start again as Horizon beside the others.
#[test]
fn the_other_workers_end_before_the_file_changes() -> Result<()> {
    let (stop, file) = (
        "stop app-1-worker@2.service",
        "write /etc/systemd/system/app-1-worker@.service",
    );
    let host = server()?;
    crate::apply(&host, wanted(false), &[])?;
    host.calls.take();
    crate::apply(&host, wanted(true), &host.records()?)?;
    assert!(place(&host, stop) < place(&host, file));

    // An older agent was here, and the newer one configures the server.
    let old = registry::Record::decode(&host.config(&registry::path(1))?.unwrap(), None)?;
    let beside = host.config(&registry::horizon_path(1))?;
    configure_server(&host, ProvisionRole::App, Ok((vec![old], None)));
    host.exec(SYSTEMCTL, &["start", "app-1-worker@2.service"])?;
    host.install(&registry::horizon_path(1), beside.as_deref())?;
    host.calls.take();
    configure_server(&host, ProvisionRole::App, Ok((host.records()?, None)));
    assert!(place(&host, stop) < place(&host, file));
    assert!(unit(&host).contains(" horizon; fi; "));
    Ok(())
}

#[test]
fn a_change_to_horizon_that_fails_brings_the_other_workers_back() -> Result<()> {
    let host = server()?;
    crate::apply(&host, wanted(false), &[])?;
    let before = unit(&host);
    for fails in ["stop app-1-worker@2.service", "disable --now app-1-worker@2.service"] {
        host.calls.take();
        host.reject.set(fails);
        assert!(crate::apply(&host, wanted(true), &host.records()?).is_err());
        host.reject.set("");
        assert_eq!(unit(&host), before);
        assert!(!host.records()?[0].site.horizon);
        let failed = place(&host, fails);
        assert!(failed < place(&host, "enable app-1-worker@2.service"));
        assert!(failed < place(&host, "start app-1-worker@2.service"));
    }
    Ok(())
}

#[test]
fn another_site_with_the_same_number_does_not_get_horizon() -> Result<()> {
    let host = server()?;
    crate::apply(&host, wanted(true), &[])?;
    // An older agent removed the site, and an older copy of the panel gave its number again.
    host.install(&registry::horizon_path(1), Some("owner-2"))?;
    assert!(!host.records()?[0].site.horizon && !registry::one(&host, 1)?.unwrap().site.horizon);
    crate::apply(&host, wanted(true), &host.records()?)?;
    assert!(host.records()?[0].site.horizon);
    Ok(())
}
