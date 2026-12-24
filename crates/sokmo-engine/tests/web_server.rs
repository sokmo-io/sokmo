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
