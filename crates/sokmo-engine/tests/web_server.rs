//! What each web server gets, byte for byte, for a wide set of sites on one server. The files in
//! `golden/` for Caddy come from the code before the `web_server` module, so a difference there
//! reaches every live server with the next agent. When that is the intention, write them again with
//! `SOKMO_GOLDEN=write` and read the diff.

#![allow(clippy::unwrap_used)]

use std::fmt::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use sokmo_engine::php::PhpVersion;
use sokmo_engine::php::room::PhpPool;
use sokmo_engine::protection::{Check, Mode, Protection, SignInLimit, SiteLimit, Uploads};
use sokmo_engine::provision::ProvisionRole;
use sokmo_engine::visitors::{self, Answer, OwnPage, SiteAnswer, Visitors};
use sokmo_engine::{
    Arrival, CloudflareNetworks, DeployOptions, DeployPlan, Network, Release, RemoteCommand, Runtime, ServerTarget,
    SitePlan, SiteTarget, SiteTemplates, WORKER_STOP_SECS, WebServer, Workers,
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
        arrival: Default::default(),
        protection: Default::default(),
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
                    horizon: false,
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

/// A proxy in front can send the certificate authority to HTTPS too. Then the renewal is asked on port 443, and
/// neither the app, a limit nor a redirect may answer in place of Nginx.
#[test]
fn every_server_of_nginx_answers_a_certificate_authority_itself() {
    const CHALLENGE: &str = "    location ^~ /.well-known/acme-challenge/ {
        js_header_filter sokmo.quiet;
        default_type text/plain;
        root /var/lib/sokmo-certificates/www;
    }
";
    let on = |site: SiteTarget| SiteTarget {
        arrival: Arrival::Cloudflare,
        protection: Protection {
            mode: Mode::On,
            pages: Check::PAGES.into(),
            sign_in: Some(SignInLimit {
                path: "/login".into(),
                per_minute: 5,
                only_watches: false,
                allowed: Vec::new(),
            }),
            site: Some(SiteLimit {
                per_minute: 300,
                allowed: Vec::new(),
                paths: Vec::new(),
            }),
            ..Protection::default()
        },
        ..site
    };
    let mut secure = 0;
    for site in sites().into_iter().chain(sites().into_iter().map(on)) {
        let pool = site.php.map(|_| PhpPool {
            processes: 8,
            ready: true,
        });
        let file = templates(WebServer::Nginx)
            .render(&site, WORKER_STOP_SECS, pool)
            .unwrap()
            .site
            .contents;
        for server in file.split("\nserver {\n").skip(1) {
            assert_eq!(server.matches(CHALLENGE).count(), 1, "{}\n{server}", site.domain);
            // What it does not know is an empty 404. Without this place, a redirecting name would send it on.
            assert_eq!(
                server.matches("    location = /.sokmo-error {\n").count(),
                1,
                "{server}"
            );
            secure += usize::from(server.contains("    listen 443 ssl;\n"));
        }

        // Visitors without a site who get this one. Nginx loads no file with the same place twice.
        let visitors = Visitors {
            address: Some(Answer::Site { id: site.id }),
            domain: Some(Answer::Site { id: site.id }),
        };
        let answer = |_| {
            Some(SiteAnswer {
                site: &site,
                file: &file,
            })
        };
        for (path, text) in visitors::files(WebServer::Nginx, &visitors, answer, None).unwrap() {
            for server in text.iter().flat_map(|text| text.split("\nserver {\n").skip(1)) {
                assert_eq!(server.matches("acme-challenge").count(), 1, "{path}\n{server}");
            }
        }
    }
    // The site itself, a `www` twin and other names that redirect.
    assert_eq!(secure, 2 * 3 * (7 + 3 + 2));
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

/// Sites behind a proxy, each with a list of its own. What the other sites get is in the files above, and
/// nothing in those is about proxies.
#[test]
fn what_sites_behind_a_proxy_get_stays_the_same() {
    for (web_server, name) in [
        (WebServer::Caddy, "caddy-arrival.txt"),
        (WebServer::Nginx, "nginx-arrival.txt"),
    ] {
        let own = |networks: &[&str]| {
            let networks = networks.iter().map(|network| Network::parse(network).unwrap());
            Arrival::Proxies(networks.collect())
        };
        let behind = |site: SiteTarget, arrival| SiteTarget { arrival, ..site };
        let sites = [
            behind(site(41, Runtime::Go, "cloudflare.example.com"), Arrival::Cloudflare),
            behind(site(42, Runtime::Php, "cloudflare.example.org"), Arrival::Cloudflare),
            behind(
                site(43, Runtime::Rust, "proxies.example.net"),
                own(&["203.0.113.7", "198.51.100.0/24", "2001:db8::/32"]),
            ),
            behind(site(44, Runtime::Php, "proxies.example.org"), own(&["203.0.113.9"])),
        ];
        let mut out = format!(
            "=== {}\n{}\n",
            web_server.cloudflare_path(),
            web_server.cloudflare(&CloudflareNetworks::default())
        );
        let mut files = Vec::new();
        for site in &sites {
            let pool = site.php.map(|_| PhpPool {
                processes: 8,
                ready: true,
            });
            let file = templates(web_server).render(site, WORKER_STOP_SECS, pool).unwrap().site;
            writeln!(out, "=== {}\n{}", file.path, file.contents).unwrap();
            files.push((site, file.contents));
        }
        // Visitors without a site who get one of these.
        for (address, domain) in [(41, 42), (44, 43)] {
            let visitors = Visitors {
                address: Some(Answer::Site { id: address }),
                domain: Some(Answer::Site { id: domain }),
            };
            let site = |id| {
                let (site, file) = files.iter().find(|(site, _)| site.id == id)?;
                Some(SiteAnswer { site, file })
            };
            for (path, content) in visitors::files(web_server, &visitors, site, None).unwrap() {
                if let Some(content) = content {
                    writeln!(out, "=== {path}\n{content}").unwrap();
                }
            }
        }
        golden(name, &out);
        for other in [WebServer::Caddy, WebServer::Nginx] {
            let files = files_of(other);
            assert!(!files.contains(other.cloudflare_path()) && !files.contains("client_ip"));
            assert!(!files.contains("real_ip"));
        }
    }
}

/// Three sites with limits of their own, and what they share. What the other sites get is in the files above.
#[test]
fn what_protected_sites_get_stays_the_same() {
    let networks = |networks: &[&str]| -> Vec<Network> {
        let networks = networks.iter().map(|network| Network::parse(network).unwrap());
        networks.collect()
    };
    let with = |site: SiteTarget, protection| SiteTarget { protection, ..site };
    let sign_in = |per_minute, only_watches, allowed: &[&str]| {
        Some(SignInLimit {
            path: "/login".into(),
            per_minute,
            only_watches,
            allowed: networks(allowed),
        })
    };
    let whole = |per_minute, paths: &[&str]| {
        Some(SiteLimit {
            per_minute,
            allowed: Vec::new(),
            paths: paths.iter().map(|path| (*path).to_owned()).collect(),
        })
    };
    let sites = [
        with(
            site(51, Runtime::Php, "on.example.org"),
            Protection {
                mode: Mode::On,
                pages: Check::PAGES.into(),
                sign_in: sign_in(5, false, &["203.0.113.80", "2001:db8:4f::/64"]),
                site: whole(300, &["/invoices/*", "/hooks/v1.2"]),
                ..Protection::default()
            },
        ),
        with(
            site(52, Runtime::Php, "watch.example.org"),
            Protection {
                mode: Mode::Watch,
                pages: vec![Check::SecretFiles],
                sign_in: sign_in(5, false, &[]),
                site: whole(300, &[]),
                ..Protection::default()
            },
        ),
        with(
            site(53, Runtime::Go, "app.example.com"),
            Protection {
                mode: Mode::On,
                pages: Check::PAGES.into(),
                health_path: Some("/healthz".into()),
                sign_in: sign_in(30, true, &[]),
                site: whole(1200, &[]),
                ..Protection::default()
            },
        ),
        with(
            SiteTarget {
                arrival: Arrival::Cloudflare,
                ..site(54, Runtime::Rust, "pages.example.net")
            },
            Protection {
                mode: Mode::On,
                pages: vec![Check::SecretFiles, Check::DatabaseTools],
                ..Protection::default()
            },
        ),
    ];
    for (web_server, name) in [
        (WebServer::Caddy, "caddy-protection.txt"),
        (WebServer::Nginx, "nginx-protection.txt"),
    ] {
        let mut out = String::new();
        let shared = web_server.protection(
            sites.iter().map(|site| &site.protection),
            &CloudflareNetworks::default(),
        );
        assert_eq!(shared.is_some(), web_server.protection_path().is_some());
        if let (Some(path), Some(text)) = (web_server.protection_path(), shared) {
            writeln!(out, "=== {path}\n{text}").unwrap();
        }
        let render = |site: &SiteTarget| {
            let pool = site.php.map(|_| PhpPool {
                processes: 8,
                ready: true,
            });
            templates(web_server).render(site, WORKER_STOP_SECS, pool).unwrap().site
        };
        for site in &sites {
            let file = render(site);
            writeln!(out, "=== {}\n{}", file.path, file.contents).unwrap();

            // Off, and nothing to check, are the file of before.
            let before = render(&with(site.clone(), Protection::default()));
            for off in [
                Protection {
                    mode: Mode::Off,
                    ..site.protection.clone()
                },
                Protection {
                    mode: Mode::On,
                    ..Protection::default()
                },
            ] {
                assert_eq!(render(&with(site.clone(), off)), before);
            }
        }
        // Visitors without a site who get one of these. A name that only the site's file has would stop the
        // web server when the site is Off.
        let visitors = Visitors {
            address: Some(Answer::Site { id: 51 }),
            domain: Some(Answer::Site { id: 53 }),
        };
        let files: Vec<_> = sites.iter().map(|site| (site, render(site).contents)).collect();
        let answer = |id| {
            let (site, file) = files.iter().find(|(site, _)| site.id == id)?;
            Some(SiteAnswer { site, file })
        };
        for (path, content) in visitors::files(web_server, &visitors, answer, None).unwrap() {
            if let Some(content) = content {
                assert!(!content.contains("$sokmo_free_sign_in_51"), "{content}");
                assert!(!content.contains("log {"), "{content}");
                writeln!(out, "=== {path}\n{content}").unwrap();
            }
        }
        golden(name, &out);
        assert!(
            web_server
                .protection([&Protection::default()], &CloudflareNetworks::default())
                .is_none()
        );
        let others = files_of(web_server);
        assert!(!others.contains("sokmo_requests") && !others.contains("sokmo_gone"));
    }
}

/// What a site has while files are checked: every file that is another one then. Everything else is the file of
/// before, and so is everything when it is off.
#[test]
fn what_a_site_that_checks_files_gets_stays_the_same() {
    let with = |site: SiteTarget, mode, arrive, open, paths: &[&str]| SiteTarget {
        protection: Protection {
            mode,
            uploads: Some(Uploads {
                arrive,
                open,
                paths: paths.iter().map(|path| (*path).to_owned()).collect(),
            }),
            ..Protection::default()
        },
        ..site
    };
    let php = || site(61, Runtime::Php, "shop.example.org");
    let sites = [
        with(php(), Mode::On, true, true, &["/plugins/upload", "/import/*"]),
        with(php(), Mode::Watch, true, true, &[]),
        with(site(62, Runtime::Rust, "app.example.org"), Mode::On, false, true, &[]),
    ];
    for (web_server, name) in [
        (WebServer::Caddy, "caddy-uploads.txt"),
        (WebServer::Nginx, "nginx-uploads.txt"),
    ] {
        let render = |site: &SiteTarget| {
            let pool = site.php.map(|_| PhpPool {
                processes: 8,
                ready: true,
            });
            let files = templates(web_server).render(site, WORKER_STOP_SECS, pool).unwrap();
            let php = files.php.map(|php| [Some(php.socket), Some(php.pool), php.uploads]);
            let all = [files.web, files.worker, files.scheduler, files.timer, files.site];
            let all = all.into_iter().chain(php.into_iter().flatten().flatten());
            all.collect::<Vec<_>>()
        };
        let mut out = String::new();
        let shared = web_server.protection(
            sites.iter().map(|site| &site.protection),
            &CloudflareNetworks::default(),
        );
        if let Some((_, stored)) = shared
            .as_deref()
            .and_then(|text| text.split_once("\n# A file that a visitor"))
        {
            writeln!(
                out,
                "=== at the end of what the sites share\n# A file that a visitor{stored}"
            )
            .unwrap();
        }
        for site in &sites {
            let before = render(&SiteTarget {
                protection: Protection::default(),
                ..site.clone()
            });
            writeln!(out, "##### {} {:?}", site.domain, site.protection.mode).unwrap();
            for file in render(site) {
                if before.contains(&file) {
                    continue;
                }
                let library = file
                    .contents
                    .split_once("\n/*\n")
                    .zip(file.contents.split_once("\n})([\n"));
                let shown = library.map(|((start, _), (_, end))| format!("{start}\n(the library)\n}})([\n{end}"));
                writeln!(out, "=== {}\n{}", file.path, shown.as_ref().unwrap_or(&file.contents)).unwrap();
            }
            let mut off = site.clone();
            off.protection.mode = Mode::Off;
            assert_eq!(render(&off), before);
        }
        golden(name, &out);

        // Whoever comes without a site and gets this one: a file opens there as it does at the site.
        let visitors = Visitors {
            address: Some(Answer::Site { id: 61 }),
            domain: None,
        };
        let file = templates(web_server)
            .render(
                &sites[0],
                WORKER_STOP_SECS,
                Some(PhpPool {
                    processes: 8,
                    ready: true,
                }),
            )
            .unwrap()
            .site
            .contents;
        let answer = |_| {
            Some(SiteAnswer {
                site: &sites[0],
                file: &file,
            })
        };
        let files = visitors::files(web_server, &visitors, answer, None).unwrap();
        assert!(
            files
                .iter()
                .any(|(_, text)| text.as_ref().is_some_and(|text| text.contains("sandbox")))
        );
    }
}

/// The agent can be missing, older, or hang. The two lines before a start then do as little as they can.
#[test]
fn a_start_of_php_waits_for_no_agent_and_leaves_other_files_alone() {
    let mut shop = site(61, Runtime::Php, "shop.example.org");
    shop.protection = Protection {
        mode: Mode::On,
        uploads: Some(Uploads {
            arrive: true,
            ..Uploads::default()
        }),
        ..Protection::default()
    };
    let pool = PhpPool {
        processes: 8,
        ready: true,
    };
    let unit = templates(WebServer::Nginx)
        .render(&shop, WORKER_STOP_SECS, Some(pool))
        .unwrap();
    let asks: Vec<_> = unit
        .web
        .contents
        .lines()
        .filter(|line| line.contains("sokmo-agent php "))
        .collect();
    assert_eq!(asks.len(), 3, "{asks:?}");
    assert!(
        asks.iter().all(|line| line.contains("/usr/bin/timeout -k 5 ")),
        "{asks:?}"
    );

    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("start-of-php");
    std::fs::create_dir_all(&folder).unwrap();
    let (file, conf) = (
        folder.join("shop-example-org-web.php"),
        folder.join("shop-example-org-web.conf"),
    );
    // From an earlier run.
    let _ = std::fs::remove_file(&file);
    let php = unit.php.as_ref().unwrap();
    assert!(
        php.pool.path.ends_with("/shop-example-org-web.conf"),
        "{}",
        php.pool.path
    );
    let line = unit.web.contents.lines().find(|line| line.contains("<?php")).unwrap();
    let command = line
        .strip_prefix("ExecStartPre=-+/usr/bin/dash -c '")
        .unwrap()
        .strip_suffix('\'')
        .unwrap();
    let command = command.replace("/etc/systemd/system", folder.to_str().unwrap());
    let named = php
        .pool
        .contents
        .replace("/etc/systemd/system", folder.to_str().unwrap());
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let start = || {
        let command = format!("umask 027; {command}");
        let ended = std::process::Command::new("sh").args(["-c", &command]).status();
        assert!(ended.unwrap().success());
    };
    // Nobody asks for it.
    std::fs::write(&conf, "[site]\n").unwrap();
    start();
    assert!(!file.exists());
    // PHP asks for it, and everybody can read the empty one.
    std::fs::write(&conf, &named).unwrap();
    start();
    assert!(std::fs::read_to_string(&file).unwrap().starts_with("<?php //"));
    assert_eq!(mode(&file), 0o644);
    // One that is there stays as it is.
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    for conf_text in [named.as_str(), "[site]\n"] {
        std::fs::write(&conf, conf_text).unwrap();
        start();
        assert_eq!(mode(&file), 0o600);
    }
}

/// Before the first deploy there is no app. A restart of the server would start them again and again.
#[test]
fn what_starts_with_the_server_waits_for_a_first_deploy() {
    for site in sites() {
        let pool = site.php.map(|_| PhpPool {
            processes: 8,
            ready: true,
        });
        let files = templates(WebServer::Nginx)
            .render(&site, WORKER_STOP_SECS, pool)
            .unwrap();
        let socket = files.php.map(|php| php.socket);
        let line = format!("\nConditionPathExists={}/current\n", site.base_dir);
        for file in [files.web, files.worker, files.scheduler].into_iter().chain(socket) {
            assert!(file.contents.contains(&line), "{}", file.path);
        }
    }
}

#[test]
fn the_answers_for_visitors_without_a_site_stay_the_same() {
    for (web_server, name) in [
        (WebServer::Caddy, "caddy-visitors.txt"),
        (WebServer::Nginx, "nginx-visitors.txt"),
    ] {
        golden(name, &answers_of(web_server));
    }
}

fn answers_of(web_server: WebServer) -> String {
    let own = Answer::Page {
        own: Some(OwnPage {
            title: "We open soon".into(),
            text: "Questions? <hello@example.com>".into(),
            logo: Some("iVBORw0KGgoAAA==".into()),
        }),
    };
    let send = |to: &str| Answer::Send { to: to.into() };
    let page = Answer::Page { own: None };
    let sites = sites();
    let mut out = String::new();
    for (title, address, domain, panel) in [
        ("the standard pages", Some(page.clone()), Some(page.clone()), None),
        (
            "a page of one's own, and no answer",
            Some(own),
            Some(Answer::Nothing),
            None,
        ),
        (
            "both send on",
            Some(send("https://www.example.com/")),
            Some(send("http://example.net/hello?from=%7B#top")),
            None,
        ),
        (
            "both send on to one name",
            Some(send("https://www.example.com/")),
            Some(send("https://www.example.com/hello")),
            None,
        ),
        ("an app on a port", None, Some(Answer::Site { id: 16 }), None),
        ("a PHP site", Some(Answer::Site { id: 32 }), None, None),
        ("beside the panel", Some(page.clone()), Some(page), Some(8000)),
        (
            "a site beside the panel",
            Some(Answer::Nothing),
            Some(Answer::Site { id: 21 }),
            Some(8000),
        ),
    ] {
        let visitors = Visitors { address, domain };
        let installed: Vec<_> = sites
            .iter()
            .map(|site| {
                let pool = site.php.map(|_| PhpPool {
                    processes: 8,
                    ready: true,
                });
                let files = templates(web_server).render(site, WORKER_STOP_SECS, pool).unwrap();
                (site, files.site.contents)
            })
            .collect();
        let site = |id| {
            let (site, file) = installed.iter().find(|(site, _)| site.id == id)?;
            Some(SiteAnswer { site, file })
        };
        writeln!(out, "##### {title}").unwrap();
        for (path, content) in visitors::files(web_server, &visitors, site, panel).unwrap() {
            writeln!(out, "=== {path}\n{}", content.as_deref().unwrap_or("(no file)\n")).unwrap();
        }
    }
    out
}

#[test]
fn without_answers_or_without_its_site_nothing_is_written() {
    for web_server in WebServer::ALL {
        let files = visitors::files(web_server, &Visitors::default(), |_| None, None).unwrap();
        assert_eq!(files.len(), 3);
        assert!(files.iter().all(|(_, content)| content.is_none()));
        let gone = Visitors {
            address: None,
            domain: Some(Answer::Site { id: 99 }),
        };
        assert!(visitors::files(web_server, &gone, |_| None, None).is_err());
    }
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

/// A site whose release GitHub builds gets the same commands, whatever its server can do besides.
#[test]
fn the_commands_of_a_deploy_from_github_stay_the_same() {
    let sites = sites();
    let mut out = String::new();
    for (site, tries) in [(&sites[0], false), (&sites[7], false), (&sites[7], true)] {
        let release = Release {
            sha: "4f2a9c1e".into(),
            artifact_url: Some("https://example.net/artifact.zip?signature=planted".into()),
            build_id: Some(7),
            artifact_sha256: Some("ab".repeat(32)),
        };
        let options = DeployOptions {
            try_release: tries,
            ..DeployOptions::default()
        };
        let server = server(sokmo_engine::agent::USER, WebServer::Nginx);
        let plan = DeployPlan::new(&server, site.clone(), release, options).unwrap();
        for command in plan.steps().iter().filter_map(|step| plan.command(step.key)) {
            show(&mut out, command);
            let input = command.stdin.as_deref().unwrap_or_default();
            writeln!(out, "--- stdin\n{}", String::from_utf8_lossy(input)).unwrap();
        }
    }
    golden("deploy-commands.txt", &out);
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

/// Browsers may keep a permanent answer for good, and then two names that changed places lead to
/// each other for ever.
#[test]
fn a_redirect_to_another_name_is_never_kept() {
    for (web_server, sends) in [
        (WebServer::Caddy, " permanent"),
        (WebServer::Nginx, "return 301 https://"),
    ] {
        let mut seen = 0;
        for site in sites() {
            let pool = site.php.map(|_| PhpPool {
                processes: 8,
                ready: true,
            });
            let files = templates(web_server).render(&site, WORKER_STOP_SECS, pool).unwrap();
            for block in files.site.contents.split("\n}\n") {
                if block.contains(sends) && !block.contains("https://$host") {
                    seen += 1;
                    assert!(block.contains("Cache-Control no-cache"), "{web_server:?}: {block}");
                }
            }
        }
        assert_eq!(seen, 15, "{web_server:?}");
    }
}

/// A stop of PHP right after a reload. `scripts/test-agent-php-sites.sh` does the same with systemd.
#[cfg(unix)]
#[test]
fn a_stop_asks_php_again_until_it_is_gone() {
    let unit = templates(WebServer::Nginx).php_web;
    let mut lines = unit.lines().filter_map(|line| line.strip_prefix("ExecStop="));
    let (Some(line), None) = (lines.next(), lines.next()) else {
        panic!("the unit has one ExecStop");
    };
    let ask = line
        .strip_prefix("-/usr/bin/timeout 12 /usr/bin/dash -c '")
        .and_then(|line| line.strip_suffix('\''))
        .unwrap();
    // systemd makes one dollar of two.
    let ask = ask.replace("$$", "$").replace("/proc/$MAINPID/status", "\"$STATUS\"");
    let status = std::env::temp_dir().join(format!("sokmo-ask-{}", std::process::id()));
    // Each sleep is one step in the life of PHP, and `steps` has what it listens to then.
    let asked = |steps: &[&str]| {
        let program = format!(
            r#"set -u
sleep() {{ if test $# = 1 && test "$1" = 0.1; then next; else echo "sleep $*"; exit 1; fi; }}
kill() {{ echo "$step $*"; }}
next() {{
    step=$((step + 1))
    if test $step -gt $COUNT; then rm -f "$STATUS"; else echo "$STEPS" | sed -n "${{step}}s/^/SigCgt:\t00000000000/p" >"$STATUS"; fi
}}
step=0; next
{ask}"#
        );
        let output = std::process::Command::new("sh")
            .args(["-c", &program])
            .env("STATUS", &status)
            .env("STEPS", steps.join("\n"))
            .env("COUNT", steps.len().to_string())
            .env("MAINPID", "77")
            .output()
            .unwrap();
        assert!(output.stderr.is_empty(), "{}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap().replace('\n', ", ")
    };
    // It is lost at the first step, then PHP starts again, and it is heard at the last one.
    assert_eq!(
        asked(&["10a04", "00000", "10a04", "10a04"]),
        "1 -QUIT 77, 3 -QUIT 77, 4 -QUIT 77, "
    );
    // SIGQUIT is the third signal.
    for digit in 0..16_u8 {
        let caught = if digit & 0b100 == 0 { "" } else { "1 -QUIT 77, " };
        assert_eq!(asked(&[&format!("1fff{digit:x}")]), caught, "{digit:x}");
    }
    // It is gone before anybody asks.
    assert_eq!(asked(&[]), "");
}
