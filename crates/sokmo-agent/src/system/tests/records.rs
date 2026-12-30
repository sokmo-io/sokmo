use super::*;
use crate::registry::{arrival_path, for_command, one, path};

#[test]
fn an_old_record_learns_the_site_runtime_on_the_next_apply() -> Result<()> {
    let (host, _) = upgrade();
    let old = one(&host, 1)?.unwrap();
    assert_eq!(old.site.runtime, None);
    let mut site = old.site.target()?;
    site.runtime = sokmo_engine::Runtime::Go;
    let apply = sokmo_engine::agent::apply(None, old.site.owner.clone(), &site, WebServer::Caddy, Some((0, 22, 0)))?;
    crate::apply(&host, serde_json::from_slice(&apply.stdin.unwrap())?, &[old])?;
    let updated = one(&host, 1)?.unwrap();
    assert_eq!(updated.site.runtime, Some(site.runtime));

    let mut older = updated.site.clone();
    older.runtime = None;
    crate::apply(&host, older, &[updated])?;
    assert_eq!(one(&host, 1)?.unwrap().site.runtime, Some(site.runtime));
    Ok(())
}

fn three() -> Result<Machine> {
    let host = Machine::default();
    host.php.set(true);
    host.known.set(true);
    host.install("/var/lib/sokmo/role.json", Some("\"app\""))?;
    for id in 1..=3 {
        let mut spec = php_spec(id);
        spec.share_with = (id != 1).then(|| "owner-1".into());
        let records = registry::for_apply(&host, &spec)?;
        crate::apply(&host, spec, &records)?;
    }
    Ok(host)
}

fn refused<T>(result: Result<T>, file: &str) {
    let error = result.err().expect("must refuse");
    let message = format!("{error:#}");
    assert!(message.contains("site 2") && message.contains(file), "{message}");
    assert!(
        message.contains("Check") && !message.contains("test-content"),
        "{message}"
    );
}

fn change(host: &Machine, id: u64) -> Result<()> {
    let mut spec = php_spec(id);
    spec.share_with = (id != 1).then(|| "owner-1".into());
    let records = registry::for_apply(host, &spec)?;
    spec.domain = format!("changed{id}.example.com");
    crate::apply(host, spec, &records)
}

#[test]
fn damaged_neighbour_keeps_its_site_and_firewall_when_the_other_two_change() -> Result<()> {
    let host = three()?;
    let file = arrival_path(2);
    let front = WebServer::Caddy.site_path("app-2");
    let before = host.config(&front)?.unwrap();
    host.install(&file, Some("\"test-content\""))?;
    for id in [1, 3] {
        change(&host, id)?;
        let front = WebServer::Caddy.site_path(&format!("app-{id}"));
        assert!(
            host.config(&front)?
                .unwrap()
                .contains(&format!("changed{id}.example.com"))
        );
    }
    let records = for_command(&host, &["site", "remove", "3"], 3)?;
    crate::unregister(&host, &records, 3, false)?;
    assert!(!host.exists(&path(3))?);
    assert!(host.live_rules.borrow().contains("8102"));
    assert_eq!(host.config(&front)?.unwrap(), before);
    assert_eq!(host.config(&file)?.as_deref(), Some("\"test-content\""));
    Ok(())
}

#[test]
fn damaged_neighbour_keeps_all_its_names() -> Result<()> {
    let host = three()?;
    host.install(&arrival_path(2), Some("{"))?;
    let new = crate::tests::spec(4);
    let records = registry::for_apply(&host, &new)?;
    registry::validate(&new, &records, None)?;
    let other = php_spec(2);
    for field in ["slug", "domain", "aliases", "port", "database", "user", "owner"] {
        let mut spec = serde_json::to_value(&new)?;
        spec[field] = serde_json::to_value(&other)?[field].clone();
        let result = registry::validate(&serde_json::from_value(spec)?, &records, None);
        assert!(result.is_err(), "{field}");
    }
    let mut redirect = new;
    redirect.redirects.push(format!("www.{}", other.domain));
    assert!(registry::validate(&redirect, &records, None).is_err());
    Ok(())
}

#[test]
fn damaged_neighbour_does_not_stop_existing_services() -> Result<()> {
    let host = three()?;
    host.install(&path(2), Some("{"))?;
    for id in [1, 3] {
        let records = for_command(&host, &["unit", &id.to_string(), "restart", "web"], id)?;
        let (_, site, _, _) = crate::registered(&host, &records, id)?;
        crate::unit(&host, &site, "restart", "web")?;
    }
    assert_eq!(host.config(&path(2))?.as_deref(), Some("{"));
    Ok(())
}

#[test]
fn damaged_neighbour_blocks_new_claims_and_shared_writes_before_any_change() -> Result<()> {
    let host = three()?;
    let file = path(2);
    for bad in ["{\"test-content\":1}", "\u{fffd}"] {
        host.install(&file, Some(bad))?;
        let before = host.files.borrow().clone();
        for args in [
            &["site", "apply"][..],
            &["site", "remove", "1"],
            &["site", "keys", "1"],
            &["db", "create", "1"],
            &["db", "login", "1", "add"],
            &["protection", "apply", "1"],
        ] {
            refused(for_command(&host, args, 1), &file);
        }
        refused(for_command(&host, &["site", "apply"], 4), &file);
        refused(host.records(), &file);
        refused(share_with_databases(&host), &file);
        assert_eq!(*host.files.borrow(), before);
    }
    Ok(())
}

#[test]
fn damaged_neighbour_is_never_replaced_or_removed() -> Result<()> {
    for file in [path(2), arrival_path(2)] {
        let host = three()?;
        host.install(&file, Some("\"test-content\""))?;
        let before = host.files.borrow().clone();
        refused(one(&host, 2), &file);
        refused(registry::removal(&host, 2, Some("owner-2")), &file);
        refused(change(&host, 2), &file);
        refused(for_command(&host, &["site", "remove", "2"], 2), &file);
        refused(for_command(&host, &["unit", "2", "restart", "web"], 2), &file);
        refused(crate::protection::seen(&host, 2), &file);
        assert_eq!(*host.files.borrow(), before);
    }
    Ok(())
}

#[test]
fn damaged_neighbour_names_the_file_on_permission_and_disk_errors_but_not_when_gone() -> Result<()> {
    use std::io::ErrorKind;
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir()?;
    let host = three()?;
    for id in 1..=3 {
        let file = dir.path().join(format!("{id}.json"));
        fs::write(&file, host.config(&path(id))?.unwrap())?;
        fs::set_permissions(file, fs::Permissions::from_mode(0o600))?;
    }
    for name in ["2.json", "2.arrival", "2.horizon"] {
        for kind in [ErrorKind::PermissionDenied, ErrorKind::Other] {
            let file = dir.path().join(name);
            let entries = registry::entries(dir.path(), |path| {
                if file == std::path::Path::new(path) {
                    return Err(std::io::Error::new(kind, "test-content").into());
                }
                Ok(fs::read_to_string(path).ok())
            })?;
            assert_eq!(entries.iter().filter(|(_, record)| record.is_ok()).count(), 2);
            let bad = entries.into_iter().find(|(_, record)| record.is_err()).unwrap();
            refused(bad.1, file.to_str().unwrap());
        }
    }
    let entries = registry::entries(dir.path(), |path| {
        if path.ends_with("/2.json") {
            fs::remove_file(path)?;
            return Ok(None);
        }
        Ok(fs::read_to_string(path).ok())
    })?;
    assert_eq!(entries.len(), 2);
    assert!(entries.iter().all(|(_, record)| record.is_ok()));
    Ok(())
}

#[test]
fn damaged_neighbour_can_still_reserve_its_names_when_its_saved_files_are_invalid() -> Result<()> {
    let host = three()?;
    let mut value: serde_json::Value = serde_json::from_str(&host.config(&path(2))?.unwrap())?;
    value["installed"] = false.into();
    let damaged = value.to_string();
    host.install(&path(2), Some(&damaged))?;
    refused(change(&host, 2), &path(2));
    change(&host, 1)?;
    change(&host, 3)?;
    let records = for_command(&host, &["site", "apply"], 1)?;
    let mut spec = php_spec(1);
    spec.aliases = php_spec(2).aliases;
    assert!(registry::validate(&spec, &records, None).is_err());
    assert_eq!(host.config(&path(2))?, Some(damaged));
    Ok(())
}

#[test]
fn damaged_neighbour_is_not_a_reason_to_lose_the_page_for_visitors() -> Result<()> {
    use sokmo_engine::visitors::{Answer, Visitors};
    let host = three()?;
    let visitors = Visitors {
        address: None,
        domain: Some(Answer::Site { id: 1 }),
    };
    host.save(crate::visitors::STATE, &serde_json::to_vec(&visitors)?)?;
    crate::visitors::refresh(&host, &host.records()?, None, None)?;
    let file = "/etc/caddy/sites/_visitors.caddy";
    let before = host.config(file)?.unwrap();
    host.install(&path(2), Some("{"))?;
    let mut record = one(&host, 1)?.unwrap();
    record.site.domain = "changed.example.com".into();
    record.save(&host)?;
    crate::visitors::follow(&host, 1);
    let next = host.config(file)?.unwrap();
    assert_ne!(before, next);
    assert!(next.contains("changed.example.com"));
    host.install(&arrival_path(1), Some("{"))?;
    crate::visitors::follow(&host, 1);
    assert_eq!(host.config(file)?.unwrap(), next);
    Ok(())
}

#[test]
fn damaged_neighbour_does_not_hide_a_damaged_arrival_file_left_without_a_record() -> Result<()> {
    let host = three()?;
    host.install(&path(2), None)?;
    host.install(&arrival_path(2), Some("{"))?;
    refused(for_command(&host, &["site", "apply"], 2), &arrival_path(2));
    Ok(())
}

#[test]
fn damaged_neighbour_does_not_interrupt_removal_after_the_services_stop() -> Result<()> {
    let host = three()?;
    let mut value: serde_json::Value = serde_json::from_str(&host.config(&path(2))?.unwrap())?;
    value["coming"] = false.into();
    host.save(&path(2), &serde_json::to_vec(&value)?)?;
    let records = for_command(&host, &["site", "remove", "3"], 3)?;
    crate::unregister(&host, &records, 3, false)?;
    assert!(!host.exists(&path(3))? && !host.exists(&registry::removing(3))?);
    assert_eq!(host.config(&path(2))?.unwrap(), value.to_string());
    Ok(())
}

#[test]
fn damaged_neighbour_needed_for_the_other_visitor_page_stops_removal_before_it_begins() -> Result<()> {
    use sokmo_engine::visitors::{Answer, Visitors};
    let host = three()?;
    let visitors = Visitors {
        address: Some(Answer::Site { id: 2 }),
        domain: Some(Answer::Site { id: 3 }),
    };
    host.save(crate::visitors::STATE, &serde_json::to_vec(&visitors)?)?;
    host.install(&arrival_path(2), Some("{"))?;
    let before = host.files.borrow().clone();
    let remove = || {
        let records = for_command(&host, &["site", "remove", "3"], 3)?;
        crate::unregister(&host, &records, 3, false)
    };
    refused(remove(), &arrival_path(2));
    assert!(!host.exists(&registry::removing(3))?);
    assert_eq!(*host.files.borrow(), before);
    Ok(())
}

#[test]
fn damaged_neighbour_is_not_a_source_for_a_new_shared_account() -> Result<()> {
    let host = three()?;
    host.install(&arrival_path(2), Some("{"))?;
    let mut spec = php_spec(4);
    spec.share_with = Some("owner-2".into());
    refused(registry::for_apply(&host, &spec), &arrival_path(2));
    Ok(())
}

#[test]
fn damaged_neighbour_that_vanishes_while_opening_is_absent() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("2.json");
    fs::write(&file, "")?;
    let entries = registry::entries(dir.path(), |name| {
        fs::remove_file(name)?;
        Ok(Some(fs::read_to_string(name)?))
    })?;
    assert!(entries.is_empty());
    Ok(())
}

#[test]
fn damaged_neighbour_keeps_its_tunnel_on_a_shared_account() -> Result<()> {
    let host = three()?;
    let grants = r#"{"version":1,"keys":["ssh-ed25519 ExampleOnlyForSiteTwo"],"database_address":"192.0.2.7"}"#;
    host.install(&crate::grants_path(2), Some(grants))?;
    host.install(&arrival_path(2), Some("{"))?;
    let records = for_command(&host, &["site", "keys", "1"], 1)?;
    let site = one(&host, 1)?.unwrap().site.target()?;
    let keys = serde_json::from_str(r#"{"version":1,"keys":[]}"#)?;
    crate::site_keys(&host, &records, &site, 1236, keys)?;
    let file = host.config("/etc/ssh/sokmo/authorized_keys/shop")?.unwrap();
    assert!(file.contains("ExampleOnlyForSiteTwo") && file.contains("192.0.2.7:5432"));
    assert_eq!(host.config(&crate::grants_path(2))?.as_deref(), Some(grants));
    Ok(())
}

#[test]
fn damaged_neighbour_keeps_its_nginx_limits_when_another_turns_them_off() -> Result<()> {
    let host = nginx_server()?;
    host.known.set(true);
    for id in 1..=3 {
        let mut spec = php_spec(id);
        spec.web_server = WebServer::Nginx;
        spec.share_with = (id != 1).then(|| "owner-1".into());
        let records = registry::for_apply(&host, &spec)?;
        crate::apply(&host, spec, &records)?;
    }
    for id in [1, 2] {
        let records = host.records()?;
        crate::protection::apply(&host, id, &protected::all_on(), &records, None)?;
    }
    let front = WebServer::Nginx.site_path("app-2");
    let shared = WebServer::Nginx.protection_path().unwrap();
    let before = host.config(&front)?.unwrap();
    let limits = host.config(shared)?.unwrap();
    host.install(&arrival_path(2), Some("{"))?;
    let records = for_command(&host, &["protection", "apply", "1"], 1)?;
    crate::protection::apply(&host, 1, &Default::default(), &records, None)?;
    assert_eq!(host.config(shared)?.unwrap(), limits);
    assert_eq!(host.config(&front)?.unwrap(), before);
    Ok(())
}

/// Everything that belongs to one site, for a comparison to the byte.
fn of_site(host: &Machine, id: u64) -> Vec<(String, String)> {
    let mark = [path(id), arrival_path(id), registry::horizon_path(id)];
    let slug = format!("app-{id}");
    let files = host.files.borrow();
    files
        .iter()
        .filter(|(name, _)| mark.contains(name) || name.contains(&slug))
        .map(|(name, text)| (name.clone(), text.clone()))
        .collect()
}

#[test]
fn healthy_neighbour_keeps_every_byte_of_its_files_when_others_change_and_go() -> Result<()> {
    let host = three()?;
    let mut record = one(&host, 2)?.unwrap();
    record.site.arrival = Some(sokmo_engine::Arrival::Cloudflare);
    record.site.horizon = true;
    record.save(&host)?;
    let before = of_site(&host, 2);
    assert!(before.len() > 3 && before.iter().any(|(name, _)| *name == arrival_path(2)));
    change(&host, 1)?;
    let records = for_command(&host, &["site", "remove", "3"], 3)?;
    crate::unregister(&host, &records, 3, false)?;
    assert_eq!(of_site(&host, 2), before);
    Ok(())
}

#[test]
fn damaged_neighbour_does_not_leave_the_whole_server_unfinished_after_an_update() -> Result<()> {
    let role = ProvisionRole::App;
    let host = three()?;
    host.install(CONFIGURED_STAMP, None)?;
    host.install(&arrival_path(2), Some("{"))?;
    let mut value: serde_json::Value = serde_json::from_str(&host.config(&path(3))?.unwrap())?;
    value["installed"] = false.into();
    host.install(&path(3), Some(&value.to_string()))?;
    restrict(&host, role)?;
    assert!(stamped(&host));
    for port in ["8101", "8102", "8103"] {
        assert!(host.live_rules.borrow().contains(port), "{port}");
    }

    // Without its user, nobody can say what the firewall has to let through.
    host.install(CONFIGURED_STAMP, None)?;
    host.install(&path(2), Some("{"))?;
    let rules = host.live_rules.borrow().clone();
    refused(restrict(&host, role), &path(2));
    assert!(!stamped(&host));
    assert_eq!(*host.live_rules.borrow(), rules);
    Ok(())
}

#[test]
fn the_report_of_the_server_names_the_damaged_file_and_the_sites_keep_theirs() -> Result<()> {
    let host = three()?;
    host.install(&arrival_path(2), Some("{"))?;
    let before: Vec<_> = (1..=3).flat_map(|id| of_site(&host, id)).collect();
    let sites = host.records().map(|records| (records, None));
    configure_server(&host, ProvisionRole::App, sites);
    let report = host.config(TUNING_STATUS)?.unwrap();
    assert!(
        report.contains("registry: ") && report.contains(&arrival_path(2)),
        "{report}"
    );
    assert!(!report.contains(UNFINISHED), "{report}");
    let after: Vec<_> = (1..=3).flat_map(|id| of_site(&host, id)).collect();
    assert_eq!(after, before);
    Ok(())
}

#[test]
fn damaged_neighbour_without_php_takes_no_memory_from_the_pools() -> Result<()> {
    let host = three()?;
    let mut plain = one(&host, 3)?.unwrap();
    (plain.site.runtime, plain.site.php) = (None, None);
    plain.save(&host)?;
    assert_eq!(registry::php_sites(&host, None)?, 2);
    host.install(&arrival_path(3), Some("{"))?;
    host.install(&arrival_path(2), Some("{"))?;
    assert_eq!(registry::php_sites(&host, None)?, 2);
    // Now it could be anything.
    host.install(&path(3), Some("{"))?;
    assert_eq!(registry::php_sites(&host, None)?, 3);
    assert_eq!(registry::php_sites(&host, Some(3))?, 2);
    Ok(())
}

#[test]
fn a_site_whose_removal_broke_off_cannot_stop_another_removal_halfway() -> Result<()> {
    use sokmo_engine::visitors::{Answer, Visitors};
    let host = three()?;
    let visitors = Visitors {
        address: Some(Answer::Site { id: 2 }),
        domain: Some(Answer::Site { id: 3 }),
    };
    host.save(crate::visitors::STATE, &serde_json::to_vec(&visitors)?)?;
    // It has a user of its own, so the check of a shared account does not see it.
    let mut other = one(&host, 2)?.unwrap();
    other.site.user = Some("blog".into());
    other.user = "blog".into();
    other.save(&host)?;
    host.install(&registry::removing(2), Some(""))?;
    let records = for_command(&host, &["site", "remove", "3"], 3)?;
    host.calls.borrow_mut().clear();
    let error = crate::unregister(&host, &records, 3, false).unwrap_err();
    assert!(error.to_string().contains("Site 2 is being removed"), "{error}");
    assert!(!host.calls.borrow().iter().any(|call| call.contains("stop")));
    assert!(!host.exists(&registry::removing(3))?);
    Ok(())
}

#[test]
fn an_unreadable_record_says_whether_its_owner_or_its_contents_are_wrong() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("2.json");
    fs::write(&file, three()?.config(&path(2))?.unwrap())?;
    let look = |mode| -> Result<String> {
        fs::set_permissions(&file, fs::Permissions::from_mode(mode))?;
        let mut entries = registry::entries(dir.path(), |path| Ok(fs::read_to_string(path).ok()))?;
        Ok(entries
            .remove(0)
            .1
            .err()
            .map(|error| error.to_string())
            .unwrap_or_default())
    };
    // As a copy that somebody put back.
    assert!(look(0o644)?.contains("needs the mode 0600"));
    assert_eq!(look(0o600)?, "");
    fs::write(&file, "{")?;
    assert!(look(0o600)?.contains("cannot read what is in it"));
    Ok(())
}

fn damage_spec(host: &Machine, field: &str) -> Result<()> {
    let mut value: serde_json::Value = serde_json::from_str(&host.config(&path(2))?.unwrap())?;
    value["site"][field] = "test-content".into();
    host.save(&path(2), &serde_json::to_vec(&value)?)
}

#[test]
fn damaged_neighbour_only_blocks_builds_when_a_name_could_be_taken() -> Result<()> {
    use crate::jobs::build;
    let host = three()?;
    let build = |site| {
        build::known(
            &host,
            &sokmo_engine::build::BuildWork {
                site,
                owner: format!("owner-{site}"),
                code: "https://example.com/app".into(),
                sign_in: None,
                install: None,
                used_mib: None,
                frontend: None,
                fresh: false,
            },
        )
    };
    host.install(&arrival_path(2), Some("{"))?;
    for id in [1, 3] {
        build(id)?;
    }
    refused(build(2), &arrival_path(2));
    damage_spec(&host, "workers")?;
    for id in [1, 3] {
        build(id)?;
    }
    refused(build(2), &path(2));
    damage_spec(&host, "port")?;
    for id in [1, 3] {
        refused(build(id), &path(2));
    }
    Ok(())
}

fn database_command(host: &Machine, id: u64, command: &[&str]) -> Result<()> {
    let records = for_command(host, command, id)?;
    let (record, _, _, _) = crate::registered(host, &records, id)?;
    let site = record.site.database_identity();
    let password = "a".repeat(32);
    let name = format!("{}_report", site.name);
    let (verb, body) = match command {
        ["db", "login", _, "add"] => (
            "add",
            serde_json::json!({"name": name, "password": password, "access":"read"}),
        ),
        ["db", "login", _, "remove"] => ("remove", serde_json::json!({"name": name})),
        _ => {
            return crate::create_database(
                host,
                record,
                &serde_json::to_vec(&serde_json::json!({"password": password}))?,
            );
        }
    };
    crate::logins::execute(host, &site, &records, verb, &serde_json::to_vec(&body)?)
}

fn database_with_damaged_neighbour(operation: &[&str]) -> Result<()> {
    let host = three()?;
    host.install("/var/lib/sokmo/role.json", None)?;
    let run = |id: u64| {
        let number = id.to_string();
        let mut args = vec!["db", operation[0], &number];
        args.extend_from_slice(&operation[1..]);
        database_command(&host, id, &args)
    };
    host.install(&arrival_path(2), Some("{"))?;
    damage_spec(&host, "workers")?;
    for id in [1, 3] {
        host.calls.borrow_mut().clear();
        run(id)?;
        assert!(host.calls.borrow().iter().any(|line| line.contains("/usr/bin/psql")));
    }
    refused(run(2), &path(2));
    for field in ["database", "owner", "user", "port", "aliases"] {
        let mut value = serde_json::to_value(php_spec(2))?;
        value["queues"] = false.into();
        value[field] = false.into();
        let broken = serde_json::json!({"site": value, "user":"shop", "uid":1236});
        host.save(&path(2), &serde_json::to_vec(&broken)?)?;
        host.calls.borrow_mut().clear();
        for id in [1, 3] {
            refused(run(id), &path(2));
        }
        assert!(host.calls.borrow().is_empty());
    }
    Ok(())
}

#[test]
fn damaged_neighbour_only_blocks_database_creation_when_a_name_could_be_taken() -> Result<()> {
    database_with_damaged_neighbour(&["create"])
}

#[test]
fn damaged_neighbour_only_blocks_adding_a_login_when_a_name_could_be_taken() -> Result<()> {
    database_with_damaged_neighbour(&["login", "add"])
}

#[test]
fn damaged_neighbour_only_blocks_removing_a_login_when_a_name_could_be_taken() -> Result<()> {
    database_with_damaged_neighbour(&["login", "remove"])
}

#[test]
fn damaged_neighbour_keeps_its_database_name_when_another_site_adds_a_login() -> Result<()> {
    let host = three()?;
    let mut second = one(&host, 2)?.unwrap();
    second.site.database = Some("shop_report".into());
    second.save(&host)?;
    damage_spec(&host, "workers")?;
    host.calls.borrow_mut().clear();
    let result = database_command(&host, 1, &["db", "login", "1", "add"]);
    assert!(result.unwrap_err().to_string().contains("site 2"));
    assert!(!host.calls.borrow().iter().any(|line| line.contains("/usr/bin/psql")));
    Ok(())
}

/// A name that was taken for "not set" would let another site have it.
#[test]
fn damaged_neighbour_with_a_misspelt_setting_name_blocks_new_names() -> Result<()> {
    let host = three()?;
    let whole: serde_json::Value = serde_json::from_str(&host.config(&path(2))?.unwrap())?;
    for (field, wrong) in [
        ("/site", "databse"),
        ("/site", "redirect"),
        ("/site", "usr"),
        ("/site", "second_database"),
        ("", "usr"),
    ] {
        let mut value = whole.clone();
        value.pointer_mut(field).unwrap()[wrong] = "shop_report".into();
        host.save(&path(2), &serde_json::to_vec(&value)?)?;
        host.calls.borrow_mut().clear();
        refused(database_command(&host, 1, &["db", "login", "1", "add"]), &path(2));
        refused(registry::reservations(&host, None).map(drop), &path(2));
        assert!(host.calls.borrow().is_empty(), "{wrong}");
    }
    Ok(())
}

#[test]
fn damaged_neighbour_reserves_its_names_whatever_is_wrong_with_its_other_settings() -> Result<()> {
    let host = three()?;
    for field in [
        "binary_name",
        "workers",
        "queues",
        "share_with",
        "horizon",
        "runtime",
        "php",
        "php_settings",
        "php_extensions",
        "php_extensions_until",
        "php_extensions_held",
        "arrival",
        "web_server",
        "database_kind",
    ] {
        damage_spec(&host, field)?;
    }
    let mut reserved: Vec<_> = registry::reservations(&host, Some(1))?
        .iter()
        .map(|record| record.site.id)
        .collect();
    // A folder lists its files in no order.
    reserved.sort_unstable();
    assert_eq!(reserved, [2, 3]);
    Ok(())
}

#[test]
fn damaged_neighbour_keeps_its_account_name_when_another_site_adds_a_login() -> Result<()> {
    let host = three()?;
    let mut second = one(&host, 2)?.unwrap();
    second.site.user = Some("shop_report".into());
    second.user = "shop_report".into();
    second.save(&host)?;
    damage_spec(&host, "workers")?;
    host.calls.borrow_mut().clear();
    let error = database_command(&host, 1, &["db", "login", "1", "add"]).unwrap_err();
    assert!(error.to_string().contains("reserved by site 2"), "{error}");
    assert!(!host.calls.borrow().iter().any(|line| line.contains("/usr/bin/psql")));
    Ok(())
}

#[test]
fn damaged_neighbour_keeps_its_redirects() -> Result<()> {
    let host = three()?;
    let domain = one(&host, 1)?.unwrap().site.domain;
    let mut second = one(&host, 2)?.unwrap();
    second.site.redirects = vec![domain];
    host.save(&path(2), &serde_json::to_vec(&second)?)?;
    damage_spec(&host, "workers")?;
    let records = for_command(&host, &["build"], 1)?;
    let own = records.iter().find(|record| record.site.id == 1).unwrap();
    assert!(registry::validate(&own.site, &records, None).is_err());
    Ok(())
}
