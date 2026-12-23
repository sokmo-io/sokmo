//! What each web server gets, byte for byte, for a wide set of sites on one server. The files in
//! `golden/` for Caddy come from the code before the `web_server` module, so a difference there
//! reaches every live server with the next agent. When that is the intention, write them again with
//! `SOKMO_GOLDEN=write` and read the diff.

#![allow(clippy::unwrap_used)]

use std::fmt::Write;
use std::path::Path;

use sokmo_engine::php::PhpVersion;
use sokmo_engine::php::room::PhpPool;
use sokmo_engine::provision::ProvisionRole;
use sokmo_engine::{
    DeployOptions, DeployPlan, Release, RemoteCommand, Runtime, ServerTarget, SitePlan, SiteTarget, SiteTemplates,
    WORKER_STOP_SECS, WebServer, Workers,
};

fn server(user: &str, web_server: WebServer) -> ServerTarget {
    ServerTarget {
        host: "203.0.113.10".into(),
        port: 22,
        user: user.into(),
        key_path: "/keys/server".into(),
        web_server,
    }
}

fn site(id: u64, runtime: Runtime, domain: &str) -> SiteTarget {
    SiteTarget {
        id,
        database: format!("site_{id}"),
        user: format!("site_{id}"),
        base_dir: format!("/home/site_{id}/{}", domain.replace('.', "-")),
        port: 8000 + id as u16,
        domain: domain.into(),
        php: (runtime == Runtime::Php).then_some(PhpVersion::V8_5),
        php_settings: Default::default(),
        php_extensions: Default::default(),
        runtime,
        binary_name: "shop".into(),
        health_path: "/up".into(),
        aliases: Vec::new(),
        www_redirect: false,
        redirects: Vec::new(),
        workers: Workers::default(),
    }
}

/// Every kind of site, all on one server.
fn sites() -> Vec<SiteTarget> {
    let names = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>();
    let mut sites = Vec::new();
    for (runtime, id, tld) in [
        (Runtime::Go, 10, "com"),
        (Runtime::Rust, 20, "net"),
        (Runtime::Php, 30, "org"),
    ] {
        let new = |n: u64, domain: &str| site(id + n, runtime, &format!("{domain}.{tld}"));
        sites.extend([
            new(1, "plain.example"),
            SiteTarget {
                aliases: names(&["acme.test", "shop.acme.test"]),
                ..new(2, "aliases.example")
            },
            SiteTarget {
                www_redirect: true,
                ..new(3, "apex.example")
            },
            SiteTarget {
                www_redirect: true,
                ..new(4, "www.main.example")
            },
            SiteTarget {
                redirects: names(&["old.example.info", "older.example.info"]),
                ..new(5, "moved.example")
            },
            SiteTarget {
                aliases: names(&["everything.example.info"]),
                www_redirect: true,
                redirects: names(&["before.example.info"]),
                workers: Workers {
                    count: 3,
                    queues: names(&["high", "default"]),
                },
                ..new(6, "everything.example")
            },
            // A temporary address.
            site(id + 7, runtime, &format!("shop{id}.203-0-113-10.sslip.io")),
        ]);
    }
    sites
}

fn templates(web_server: WebServer) -> SiteTemplates {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ops/templates");
    SiteTemplates::from_dir(&dir, web_server).unwrap()
}

fn golden(name: &str, actual: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden").join(name);
    if std::env::var("SOKMO_GOLDEN").is_ok_and(|mode| mode == "write") {
        std::fs::write(&path, actual).unwrap();
    }
    let expected = std::fs::read_to_string(&path).unwrap();
    for (number, (actual, expected)) in actual.lines().zip(expected.lines()).enumerate() {
        assert_eq!(actual, expected, "{name}:{}", number + 1);
    }
    assert!(actual == expected, "{name} has another length");
}

fn show(out: &mut String, command: &RemoteCommand) {
    let RemoteCommand {
        key, display, script, ..
    } = command;
    writeln!(out, "=== {key}: {display}\n{script}").unwrap();
}

#[test]
fn the_files_of_caddy_stay_the_same() {
    golden("caddy-files.txt", &files_of(WebServer::Caddy));
}

#[test]
fn the_files_of_nginx_stay_the_same() {
    golden("nginx-files.txt", &files_of(WebServer::Nginx));
}

fn files_of(web_server: WebServer) -> String {
    let mut out = String::new();
    for site in sites() {
        let pool = site.php.map(|_| PhpPool {
            processes: 8,
            ready: site.id != 31,
        });
        let files = templates(web_server).render(&site, WORKER_STOP_SECS, pool).unwrap();
        writeln!(out, "=== {}\n{}", files.site.path, files.site.contents).unwrap();
        // The other files that name the web server or its user.
        if [11, 31].contains(&site.id) {
            let php = files.php.map(|php| [php.socket, php.pool]);
            let hold = files.hold.map(|hold| [hold.socket, hold.service]);
            let files = [files.web, files.worker].into_iter();
            for file in files.chain(php.into_iter().flatten()).chain(hold.into_iter().flatten()) {
                writeln!(out, "=== {}\n{}", file.path, file.contents).unwrap();
            }
        }
    }
    out
}

#[test]
fn the_root_commands_for_caddy_stay_the_same() {
    let mut out = String::new();
    for role in [ProvisionRole::AppDatabase, ProvisionRole::App, ProvisionRole::Database] {
        writeln!(out, "=== {}", role.as_str()).unwrap();
        for (key, label) in role.steps(WebServer::Caddy) {
            writeln!(
                out,
                "{key}: {label}, {}",
                if role.needs(key) { "runs" } else { "skipped" }
            )
            .unwrap();
        }
    }
    let sites = sites();
    for user in ["root", "ubuntu"] {
        let site = &sites[5];
        let files = templates(WebServer::Caddy)
            .render(site, WORKER_STOP_SECS, None)
            .unwrap();
        let plan = SitePlan::new(&server(user, WebServer::Caddy), site, &files, None).unwrap();
        writeln!(out, "=== {}", plan.steps()[2].label).unwrap();
        show(&mut out, &plan.commands()[2]);
    }
    show(&mut out, &link_shared(WebServer::Caddy));
    golden("caddy-commands.txt", &out);
}

fn link_shared(web_server: WebServer) -> RemoteCommand {
    let release = Release {
        sha: "4f2a9c1e".into(),
        artifact_url: Some("https://example.net/artifact.zip".into()),
        build_id: Some(7),
        artifact_sha256: None,
    };
    let php = sites().into_iter().find(|site| site.php.is_some()).unwrap();
    let plan = DeployPlan::new(&server("sokmo", web_server), php, release, DeployOptions::default()).unwrap();
    plan.command("link_shared").unwrap().clone()
}

#[test]
fn a_release_on_nginx_differs_only_in_the_user_that_may_read_it() {
    let script = |web_server| link_shared(web_server).script;
    let caddy = script(WebServer::Caddy);
    assert!(caddy.contains("u:caddy:"));
    assert_eq!(script(WebServer::Nginx), caddy.replace("u:caddy:", "u:nginx:"));
}

#[test]
fn only_the_agent_sets_up_a_site_on_nginx() {
    let site = &sites()[0];
    let files = templates(WebServer::Nginx)
        .render(site, WORKER_STOP_SECS, None)
        .unwrap();
    let error = SitePlan::new(&server("root", WebServer::Nginx), site, &files, None).unwrap_err();
    assert_eq!(error.to_string(), "Sites on Nginx need the Sokmo agent on their server");
}
