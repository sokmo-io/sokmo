use super::*;

#[test]
fn postgresql_that_started_before_its_address_waits_for_a_restart() -> Result<()> {
    let host = Machine::default();
    host.listen.set("localhost,10.8.2.8");
    host.preload.set("pg_stat_statements");
    host.early.set(true);
    // Nobody comes over the address.
    assert!(!pending(&host)?);
    remote(&host, grant("shop"))?;
    // Its settings name the address, so for PostgreSQL itself nothing waits.
    host.pending.set(false);
    assert!(pending(&host)?);
    restart(&host)?;
    assert!(!pending(&host)?);
    assert!(
        restart(&host)
            .unwrap_err()
            .to_string()
            .contains("No PostgreSQL restart")
    );
    Ok(())
}

const GRANTS: &str = "/var/lib/sokmo/databases.json";

fn active(name: &str) -> serde_json::Value {
    let mut entry = grant(name);
    let fields = entry.as_object_mut().unwrap();
    fields.remove("password");
    fields.remove("operation");
    entry["access"] = "Active".into();
    entry
}

fn server() -> Result<Machine> {
    let host = Machine::default();
    host.install("/var/lib/sokmo/role.json", Some("\"database\""))?;
    host.listen.set("localhost,10.8.2.8");
    configure_server(&host, ProvisionRole::Database, Ok((vec![], None)));
    remote(&host, grant("shop"))?;
    host.calls.take();
    host.pending.set(false);
    Ok(host)
}

fn changes(host: &Machine) -> Vec<String> {
    host.calls
        .take()
        .into_iter()
        .filter(|call| call.contains("ALTER SYSTEM") || call.ends_with("main reload") || call.ends_with("main restart"))
        .collect()
}

fn with_panel() -> Result<Machine> {
    let host = Machine::default();
    host.install("/etc/systemd/system/sokmo-web.service", Some("SERVER_PORT=8000"))?;
    host.install(CADDY, Some(OLD_CADDY))?;
    Ok(host)
}

#[test]
fn the_panel_keeps_postgresql_running_before_the_first_site() -> Result<()> {
    let host = with_panel()?;
    configure_server(&host, ProvisionRole::AppDatabase, Ok((host.records()?, Some(8000))));
    assert!(tuning_errors(&host).is_empty(), "{:?}", tuning_errors(&host));
    assert!(host.config(PG)?.unwrap().contains("shared_buffers = "));
    assert_eq!(changes(&host), ["/usr/bin/pg_ctlcluster 18 main reload"]);
    assert!(pending(&host)?);
    Ok(())
}

#[test]
fn a_stopped_panel_keeps_a_pending_postgresql_restart_for_the_owner() -> Result<()> {
    let host = with_panel()?;
    host.install("/var/lib/sokmo/role.json", Some("\"database\""))?;
    host.unused.set(Some(true));
    postgres_config::configure(&host, &Tuning::detect(&host)?)?;
    host.calls.take();
    configure_server(&host, ProvisionRole::Database, Ok((vec![], None)));
    assert!(tuning_errors(&host).is_empty(), "{:?}", tuning_errors(&host));
    assert!(changes(&host).is_empty());
    assert!(pending(&host)?);
    Ok(())
}

#[test]
fn adding_mysql_beside_the_panel_only_reloads_postgresql() -> Result<()> {
    let host = with_panel()?;
    postgres_config::configure(&host, &Tuning::detect(&host)?)?;
    let before = host.config(PG)?.unwrap();
    host.pending.set(false);
    host.calls.take();
    host.save("/var/lib/sokmo/database.json", br#"{"kind":"mysql","version":"9.7"}"#)?;
    share_with_databases(&host)?;
    assert_ne!(host.config(PG)?.unwrap(), before);
    assert_eq!(changes(&host), ["/usr/bin/pg_ctlcluster 18 main reload"]);
    assert!(pending(&host)?);
    Ok(())
}

#[test]
fn the_panel_leaves_unchanged_postgresql_settings_alone() -> Result<()> {
    let host = with_panel()?;
    postgres_config::configure(&host, &Tuning::detect(&host)?)?;
    for waiting in [false, true] {
        host.pending.set(waiting);
        host.calls.take();
        configure_server(&host, ProvisionRole::AppDatabase, Ok((host.records()?, Some(8000))));
        assert!(tuning_errors(&host).is_empty(), "{:?}", tuning_errors(&host));
        assert!(!host.calls.borrow().contains(&format!("write {PG}")));
        assert!(changes(&host).is_empty());
        assert_eq!(pending(&host)?, waiting);
    }
    Ok(())
}

#[test]
fn a_private_site_keeps_its_address_at_the_next_start() -> Result<()> {
    let host = server()?;
    host.next_listen.replace(Some("localhost".into()));
    assert!(!pending(&host)?);
    let warnings = tuning_errors(&host);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("PostgreSQL") && !warnings[0].contains("10.8."));
    configure_server(&host, ProvisionRole::Database, Ok((vec![], None)));
    assert_eq!(host.next_listen.borrow().as_deref(), Some("localhost,10.8.2.8"));
    assert!(tuning_errors(&host).is_empty());
    assert_eq!(
        changes(&host),
        [
            "ALTER SYSTEM SET listen_addresses = 'localhost,10.8.2.8';",
            "/usr/bin/pg_ctlcluster 18 main reload",
        ]
    );
    configure_server(&host, ProvisionRole::Database, Ok((vec![], None)));
    assert!(changes(&host).is_empty());
    Ok(())
}

#[test]
fn an_address_missing_now_waits_for_the_owner_to_restart() -> Result<()> {
    let host = server()?;
    host.listen.set("localhost");
    host.early.set(true);
    host.unused.set(Some(true));
    for _ in 0..2 {
        configure_server(&host, ProvisionRole::Database, Ok((vec![], None)));
        assert_eq!(host.next_listen.borrow().as_deref(), Some("localhost,10.8.2.8"));
        assert!(pending(&host)?);
        assert_eq!(
            crate::database::unreachable(&host),
            [(DatabaseKind::Postgresql, "10.8.2.8".parse()?)]
        );
        assert!(changes(&host).iter().all(|call| !call.ends_with("restart")));
    }
    Ok(())
}

#[test]
fn a_manual_listener_stays_and_a_wildcard_already_covers_the_site() -> Result<()> {
    let host = server()?;
    for saved in ["*", "0.0.0.0", "localhost,::,0.0.0.0", "localhost,10.8.2.8"] {
        host.next_listen.replace(Some(saved.into()));
        crate::remote_db::configure(&host)?;
        assert!(changes(&host).is_empty());
        assert!(tuning_errors(&host).is_empty());
    }
    for saved in ["localhost,192.0.2.7", "localhost,db.example.com", "::"] {
        host.next_listen.replace(Some(saved.into()));
        crate::remote_db::configure(&host)?;
        assert_eq!(*host.next_listen.borrow(), Some(format!("{saved},10.8.2.8")));
    }
    Ok(())
}

#[test]
fn only_active_sites_with_an_address_on_this_server_count() -> Result<()> {
    let host = server()?;
    let mut entry = active("blog");
    entry["address"] = "10.8.2.9".into();
    host.listen.set("localhost");
    for state in ["Pending", "Revoking", "Revoked"] {
        let mut inactive = active("shop");
        inactive["access"] = state.into();
        host.save(GRANTS, &serde_json::to_vec(&[&inactive, &entry])?)?;
        crate::remote_db::configure(&host)?;
        assert!(changes(&host).is_empty());
    }
    host.install(GRANTS, None)?;
    crate::remote_db::configure(&host)?;
    assert!(changes(&host).is_empty());
    Ok(())
}

#[test]
fn an_unreadable_setting_leaves_the_list_alone_and_other_steps_run() -> Result<()> {
    let host = server()?;
    host.next_listen.replace(Some("localhost".into()));
    host.install("/etc/needrestart/conf.d/50-sokmo.conf", None)?;
    host.calls.take();
    host.reject.set("-XAtqw");
    configure_server(&host, ProvisionRole::Database, Ok((vec![], None)));
    assert!(host.calls.borrow().iter().any(|call| call.contains("needrestart")));
    assert!(changes(&host).is_empty());
    let warnings = tuning_errors(&host).join(" ");
    assert!(
        warnings.contains("PostgreSQL") && !warnings.contains("runuser"),
        "{warnings}"
    );
    host.reject.set("");
    host.install(GRANTS, Some(r#"[{"access":"203.0.113.99"}]"#))?;
    configure_server(&host, ProvisionRole::Database, Ok((vec![], None)));
    assert!(changes(&host).is_empty());
    let warnings = tuning_errors(&host).join(" ");
    assert!(
        warnings.contains("registry") && !warnings.contains("203.0.113.99"),
        "{warnings}"
    );
    Ok(())
}

#[test]
fn a_public_site_does_not_add_a_lost_interface_or_block_a_private_repair() -> Result<()> {
    let host = server()?;
    let mut public = active("blog");
    public["public"] = true.into();
    public["source"] = "203.0.113.3".into();
    public["address"] = "203.0.113.9".into();
    let shop = active("shop");
    let mut gone = active("away");
    gone["address"] = "10.8.2.9".into();
    host.save(GRANTS, &serde_json::to_vec(&[public, shop, gone])?)?;
    host.listen.set("localhost,203.0.113.9");
    host.next_listen.replace(Some("localhost".into()));
    host.reject.set("no authority key");
    configure_server(&host, ProvisionRole::Database, Ok((vec![], None)));
    let next = host.next_listen.borrow();
    let addresses: BTreeSet<_> = next.as_deref().unwrap().split(',').collect();
    assert_eq!(addresses, BTreeSet::from(["localhost", "203.0.113.9", "10.8.2.8"]));
    assert!(tuning_errors(&host).join(" ").contains("certificate"));
    let marker = host.config("/var/lib/sokmo/public-listener")?;
    assert_eq!(marker.as_deref(), Some("203.0.113.9"));
    Ok(())
}

#[test]
fn a_restored_list_keeps_the_text_that_runs() -> Result<()> {
    let host = server()?;
    for running in ["localhost, 10.8.2.8", "10.8.2.8,localhost"] {
        host.listen.set(running);
        host.next_listen.replace(Some("localhost".into()));
        crate::remote_db::configure(&host)?;
        assert_eq!(host.next_listen.borrow().as_deref(), Some(running));
    }
    // Another entry runs, so a restart changes something in any case.
    host.listen.set("localhost, 10.8.2.8, 192.0.2.7");
    host.next_listen.replace(Some("".into()));
    crate::remote_db::configure(&host)?;
    assert_eq!(host.next_listen.borrow().as_deref(), Some("10.8.2.8"));
    Ok(())
}

#[test]
fn a_list_that_cannot_be_read_does_not_stop_the_certificate() -> Result<()> {
    let host = server()?;
    let mut sites = [active("shop"), active("blog")];
    for (site, address) in sites.iter_mut().zip(["203.0.113.9", "203.0.113.10"]) {
        site["public"] = true.into();
        site["source"] = "203.0.113.3".into();
        site["address"] = address.into();
    }
    host.save(GRANTS, &serde_json::to_vec(&sites)?)?;
    host.next_listen.replace(Some("localhost,\"192.0.2.7\"".into()));
    host.calls.take();
    assert!(crate::remote_db::configure(&host).is_err());
    let calls = host.calls.take();
    let made = calls
        .iter()
        .find(|call| call.contains("pg-tls"))
        .expect("no certificate");
    assert!(made.contains("203.0.113.9") && made.contains("203.0.113.10"), "{made}");
    assert!(!calls.iter().any(|call| call.contains("ALTER SYSTEM")));
    Ok(())
}

/// Each has its own warning. A script or an address of the server is in neither.
#[test]
fn the_list_and_the_certificate_fail_apart() -> Result<()> {
    let host = server()?;
    let mut site = active("shop");
    site["public"] = true.into();
    site["source"] = "203.0.113.3".into();
    site["address"] = "203.0.113.9".into();
    host.save(GRANTS, &serde_json::to_vec(&[site])?)?;
    host.next_listen.replace(Some("localhost,\"192.0.2.7\"".into()));
    host.reject.set("pg-tls");
    configure_server(&host, ProvisionRole::Database, Ok((vec![], None)));
    let warnings = tuning_errors(&host);
    for step in ["PostgreSQL addresses: ", "PostgreSQL TLS: "] {
        let said = warnings.iter().filter(|line| line.starts_with(step)).count();
        assert_eq!(said, 1, "{warnings:?}");
    }
    for secret in ["openssl", "203.0.113.9", "192.0.2.7"] {
        assert!(!warnings.iter().any(|line| line.contains(secret)), "{warnings:?}");
    }
    Ok(())
}

#[test]
fn an_invalid_listener_does_not_reach_a_statement_or_a_warning() -> Result<()> {
    let host = server()?;
    host.next_listen.replace(Some("localhost,192.0.2.5'\ninvalid".into()));
    assert!(crate::remote_db::configure(&host).is_err());
    assert!(changes(&host).is_empty());
    let warnings = tuning_errors(&host);
    assert_eq!(warnings.len(), 1);
    assert!(!warnings[0].contains("192.0.2.5"));
    Ok(())
}

#[test]
fn wildcard_listeners_cover_only_their_address_family() -> Result<()> {
    let host = server()?;
    let mut site = active("shop");
    site["source"] = "2001:db8::3".into();
    site["address"] = "2001:db8::8".into();
    site["public"] = true.into();
    host.save(GRANTS, &serde_json::to_vec(&[site])?)?;
    host.listen.set("*");
    host.next_listen.replace(Some("*".into()));
    crate::remote_db::configure(&host)?;
    changes(&host);
    for saved in ["*", "::", "localhost,2001:0db8::8"] {
        host.next_listen.replace(Some(saved.into()));
        crate::remote_db::configure(&host)?;
        assert!(changes(&host).is_empty());
    }
    host.next_listen.replace(Some("0.0.0.0".into()));
    crate::remote_db::configure(&host)?;
    assert_eq!(host.next_listen.borrow().as_deref(), Some("0.0.0.0,2001:db8::8"));
    Ok(())
}
