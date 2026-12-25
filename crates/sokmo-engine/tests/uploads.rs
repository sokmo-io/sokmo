//! The check of uploaded files on a real PHP, with the file that the engine writes for a site. `SOKMO_PHP` names
//! another PHP than the one in the path. Without any, there is nothing to run.

#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use sokmo_engine::php::PhpVersion;
use sokmo_engine::php::room::PhpPool;
use sokmo_engine::protection::{Mode, Protection, Uploads};
use sokmo_engine::{Runtime, SiteTarget, SiteTemplates, WORKER_STOP_SECS, WebServer, Workers, uploads};

fn php() -> Option<Command> {
    let program = std::env::var("SOKMO_PHP").unwrap_or_else(|_| "php".into());
    if Command::new(&program).arg("-v").output().is_err() {
        eprintln!("No PHP here, so the check of uploaded files did not run.");
        return None;
    }
    let mut php = Command::new(program);
    // As on a server, where a warning goes to the log and not into the page.
    php.args([
        "-d",
        "display_errors=stderr",
        "-d",
        "error_reporting=-1",
        "-d",
        "memory_limit=128M",
    ]);
    Some(php)
}

/// The file of a site that refuses, in a folder of its own, with its log beside it.
fn site_file(name: &str) -> (PathBuf, PathBuf, PathBuf) {
    let site = SiteTarget {
        id: 1,
        database: "site_1".into(),
        domain: "shop.example.com".into(),
        runtime: Runtime::Php,
        php: Some(PhpVersion::V8_5),
        php_settings: Default::default(),
        php_extensions: Default::default(),
        binary_name: "app".into(),
        user: "site_1".into(),
        base_dir: "/home/site_1/shop-example-com".into(),
        port: 8001,
        health_path: "/up".into(),
        aliases: Vec::new(),
        www_redirect: false,
        redirects: Vec::new(),
        arrival: Default::default(),
        protection: Protection {
            mode: Mode::On,
            uploads: Some(Uploads {
                arrive: true,
                open: true,
                paths: vec!["/import/*".into()],
            }),
            ..Protection::default()
        },
        workers: Workers::default(),
    };
    let templates = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ops/templates");
    let pool = PhpPool {
        processes: 4,
        ready: true,
    };
    let files = SiteTemplates::from_dir(&templates, WebServer::Nginx)
        .unwrap()
        .render(&site, WORKER_STOP_SECS, Some(pool))
        .unwrap();
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    let (file, log) = (folder.join("site.php"), folder.join("uploads.log"));
    let text = files.php.unwrap().uploads.unwrap().contents;
    let live = uploads::log_path(site.slug());
    assert_eq!(text.matches(&live).count(), 1);
    fs::write(&file, text.replace(&live, log.to_str().unwrap())).unwrap();
    (folder, file, log)
}

#[test]
fn every_example_ends_as_it_should() {
    let Some(mut php) = php() else { return };
    let (_, file, log) = site_file("examples");
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/uploads/check.php");
    let done = php.arg(script).args([file, log]).output().unwrap();
    let said = String::from_utf8_lossy(&done.stdout);
    assert!(
        done.status.success(),
        "{said}\n{}",
        String::from_utf8_lossy(&done.stderr)
    );
    println!("{said}");
}

/// PHP takes one such file, so the site's one loads what the whole server had.
#[test]
fn a_file_of_the_whole_server_goes_on() {
    let Some(mut php) = php() else { return };
    let (folder, file, _) = site_file("whole-server");
    let (first, page) = (folder.join("first.php"), folder.join("page.php"));
    fs::write(&first, "<?php $first = 'yes';").unwrap();
    // The command names the file of the server as php.ini does. PHP-FPM then takes the one of the pool instead.
    fs::write(
        &page,
        format!(
            "<?php unset($first); require '{}'; echo $first ?? 'no';",
            file.display()
        ),
    )
    .unwrap();
    let setting = format!("auto_prepend_file={}", first.display());
    let done = php.args(["-d", &setting]).arg(page).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&done.stdout), "yes");
}
