//! Nginx gets no certificates by itself: `sokmo-certificates` on the server reads the names in the
//! site files and does that. See `docs/decisions/0029-nginx.md`.

use super::{Tuned, protection};
use crate::arrival::{Arrival, CloudflareNetworks};
use crate::target::SiteTarget;
use crate::visitors::{PAGES, Question, Reply, SECURITY_POLICY, SiteAnswer, VisitorsError};

pub(super) const CONFIG: &str = "/etc/nginx/nginx.conf";
pub(super) const FOLDERS: [&str; 2] = ["/etc/nginx", "/etc/nginx/sites"];
pub(super) const CHECK: (&str, &[&str]) = ("/usr/sbin/nginx", &["-q", "-t"]);

/// No site has such a slug. It sorts before every other file, so its names without a fixed text win over
/// those of the panel's own file.
pub(super) const VISITORS: &str = "/etc/nginx/sites/_visitors.conf";

pub(super) const CLOUDFLARE: &str = "/etc/nginx/cloudflare.conf";

/// The whole main file. `ops/provision/07-nginx.sh` writes the same.
const MAIN: &str = include_str!("nginx.conf");
const MARKER: &str = "# Managed by Sokmo.";

pub(super) fn site_path(slug: &str) -> String {
    format!("{}/{slug}.conf", FOLDERS[1])
}

pub(super) fn site_values(site: &SiteTarget) -> Vec<(&'static str, String)> {
    let names = std::iter::once(&site.domain)
        .chain(&site.aliases)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" ");
    let mut redirects = to_https(&site.hostnames().join(" "));
    if let Some(from) = site.redirect_from() {
        redirects.push_str(&redirect(&from, &site.domain));
    }
    if !site.redirects.is_empty() {
        redirects.push_str(&redirect(&site.redirects.join(" "), &site.domain));
    }
    let [arrival, headers] = arrival(site);
    let [maps, top, app, mut places] = protection::nginx_site(site, ERRORS);
    if site.php.is_none() && site.protection.for_web_server() && site.protection.sign_in.is_some() {
        // The place of the sign-in passes everything on, and only a place with a name takes it.
        places.push_str(&format!(
            "    location @sokmo_app {{\n        js_header_filter sokmo.quiet;\n{app}{headers}        \
             proxy_pass http://sokmo-{};\n    }}\n\n",
            site.slug()
        ));
    }
    vec![
        ("protection_maps", maps),
        ("protection", top),
        ("protection_app", app),
        ("protection_places", places),
        ("names", names),
        ("challenge", CHALLENGE.into()),
        ("redirects", redirects),
        ("arrival", arrival),
        ("arrival_headers", headers),
    ]
}

pub(super) fn cloudflare(networks: &CloudflareNetworks) -> String {
    let lines = networks.all().map(|network| format!("set_real_ip_from {network};\n"));
    lines.collect()
}

/// What the site's server has, and what its app gets beside the usual headers. From here on `$remote_addr`
/// is the visitor for everything in this file.
fn arrival(site: &SiteTarget) -> [String; 2] {
    match &site.arrival {
        Arrival::Direct => Default::default(),
        Arrival::Cloudflare => {
            let headers = if site.php.is_some() {
                "        fastcgi_param HTTP_CF_CONNECTING_IP $remote_addr;\n".into()
            } else {
                // One such line takes away all of the main file's.
                forwarded("        ", "$host") + "        proxy_set_header CF-Connecting-IP $remote_addr;\n"
            };
            let top = format!(
                "\n    # Visitors come through Cloudflare. Its header counts only from Cloudflare's own networks.\n    \
                 include {CLOUDFLARE};\n    real_ip_header CF-Connecting-IP;\n"
            );
            [top, headers]
        }
        Arrival::Proxies(networks) => {
            let mut top = String::from(
                "\n    # Visitors come through these proxies. The header counts only from them, and the last\n    \
                 # address in it that is none of them is the visitor.\n",
            );
            for network in networks {
                top.push_str(&format!("    set_real_ip_from {network};\n"));
            }
            top.push_str("    real_ip_header X-Forwarded-For;\n    real_ip_recursive on;\n");
            [top, String::new()]
        }
    }
}

/// Certificate authorities ask here, also for a name that has no certificate yet. They ask on port 80, but a proxy
/// in front can send them to HTTPS, so every server has it. With `^~` nothing else in a server comes before it.
const CHALLENGE: &str = "    location ^~ /.well-known/acme-challenge/ {
        js_header_filter sokmo.quiet;
        default_type text/plain;
        root /var/lib/sokmo-certificates/www;
    }
";
const EMPTY_ERROR: &str = "    location = /.sokmo-error {
        internal;
        js_header_filter sokmo.quiet;
        default_type text/html;
        return 200 \"\";
    }
";
/// Nginx takes this list from the main file only when a server has none of its own.
const ERRORS: &str =
    "    error_page 400 403 405 408 411 412 413 414 415 416 421 429 494 495 496 497 500 501 502 503 504 505 507
        /.sokmo-error;
";

/// A name that a site has never goes to the answers for visitors without one.
fn to_https(names: &str) -> String {
    format!(
        "\n# Port 80 of every name here.\nserver {{\n    listen 80;\n    listen [::]:80;\n    server_name {names};\n\n\
         {CHALLENGE}    location / {{\n        js_header_filter sokmo.quiet;\n        \
         return 301 https://$host$request_uri;\n    }}\n{EMPTY_ERROR}}}\n"
    )
}

pub(super) fn visitors(
    replies: &[(Question, Reply<'_>)],
    targets: &[String],
    panel: Option<u16>,
) -> Result<String, VisitorsError> {
    let mut out = String::from(
        "# Managed by Sokmo: visitors who come to this server but not to a site. Edits are overwritten.\n\
         # The names of the sites stand in their own files, and those come first.\n",
    );
    for (question, reply) in replies {
        let names = match question {
            Question::Address => r"~^[0-9.]+$ ~^\[",
            // Not an IP address: something else than its characters, before any bracket.
            Question::Domain => r"~^[^\[]*[^0-9.\[]",
        };
        let mut top = format!("    listen 80;\n    listen [::]:80;\n    server_name {names};\n");
        let mut places = CHALLENGE.to_owned();
        if *question == Question::Domain && panel.is_some() {
            top.push_str(BESIDE_PANEL);
            places.push_str(&status_page());
        }
        match reply {
            Reply::Page => {
                let page = question.as_str();
                top.push_str(ERRORS);
                top.push_str(&format!("    error_page 404 /.sokmo-{page};\n"));
                places.push_str(&format!(
                    "    location / {{\n        return 404;\n    }}\n    location = /.sokmo-{page} {{\n        internal;\n        \
                     js_header_filter sokmo.quiet;\n        default_type text/html;\n        charset utf-8;\n        \
                     alias {PAGES}/{page}.html;\n        \
                     add_header Content-Security-Policy \"{SECURITY_POLICY}\" always;\n        \
                     add_header X-Content-Type-Options nosniff always;\n        \
                     add_header X-Robots-Tag noindex always;\n        \
                     add_header Cache-Control no-store always;\n    }}\n{EMPTY_ERROR}"
                ));
            }
            Reply::Send { to } => {
                places.push_str("    location / {\n        js_header_filter sokmo.quiet;\n");
                for host in targets {
                    places.push_str(&format!(
                        "        if ($host = {host}) {{\n            return 444;\n        }}\n"
                    ));
                }
                places.push_str(&format!(
                    "        add_header Cache-Control no-store always;\n        return 302 \"{to}\";\n    }}\n{EMPTY_ERROR}"
                ));
            }
            Reply::Site(answer) => {
                let (site_top, site_places) = site_block(answer)?;
                top.push_str(&site_top);
                places.push_str(&site_places);
            }
            Reply::Nothing => {
                places.push_str(&format!(
                    "    location / {{\n        return 444;\n    }}\n{EMPTY_ERROR}"
                ));
            }
        }
        out.push_str(&format!("\nserver {{\n{top}\n{places}}}\n"));
    }
    Ok(out)
}

/// A name with a certificate is the panel's own, or a status page's: `sokmo-certificates` gets one only
/// for names that somebody here has. What must answer over plain HTTP still does.
const BESIDE_PANEL: &str = r#"
    set $sokmo_secure "";
    if (-f /etc/nginx/certificates/$host.pem) {
        set $sokmo_secure 1;
    }
    if ($uri ~ ^/\.well-known/(acme-challenge/|sokmo-status-page$)) {
        set $sokmo_secure "";
    }
    if ($sokmo_secure) {
        return 301 https://$host$request_uri;
    }
"#;

/// The panel looks here to tell a proxy in front of a domain from a wrong DNS record.
fn status_page() -> String {
    format!(
        "    location = /.well-known/sokmo-status-page {{\n        js_header_filter sokmo.quiet;\n{}        \
         proxy_pass http://sokmo-panel;\n    }}\n",
        forwarded("        ", "$host")
    )
}

/// What the main file sends to every app, with another name. One such line takes away all of the main
/// file's.
fn forwarded(indent: &str, host: &str) -> String {
    [
        ("Host", host),
        ("X-Forwarded-For", "$remote_addr"),
        ("X-Forwarded-Proto", "$scheme"),
        ("X-Forwarded-Host", host),
        ("Upgrade", "$sokmo_upgrade"),
        ("Connection", "$sokmo_connection"),
    ]
    .map(|(name, value)| format!("{indent}proxy_set_header {name} {value};\n"))
    .concat()
}

/// What stands in the site's own server, over plain HTTP. The app gets the site's own name: it may know
/// no other, and must not write a stranger's name into its links and emails.
fn site_block(answer: &SiteAnswer<'_>) -> Result<(String, String), VisitorsError> {
    let (_, block) = answer.file.split_once("\nserver {\n").ok_or(VisitorsError::SiteFile)?;
    let (block, _) = block.split_once("\n}\n").ok_or(VisitorsError::SiteFile)?;
    let domain = &answer.site.domain;
    // The server around it has its own.
    let block = block.replace(CHALLENGE, "");
    let block: String = block
        .lines()
        .filter(|line| {
            let line = line.trim_start();
            !(line.starts_with('#')
                || line.starts_with("listen ")
                || line.starts_with("server_name ")
                // A proxy in front could bind a stranger's name to https:// with it, for a year.
                || line.starts_with("add_header Strict-Transport-Security ")
                || line == "fastcgi_param HTTPS on;")
        })
        .map(|line| {
            // What this names is gone before this file is, when the site allows nobody any more.
            match line.split_once(" $sokmo_free_") {
                Some((start, _)) if start.ends_with("set") && line.matches("$sokmo_free_").count() == 2 => {
                    let name = line.split_whitespace().nth(1).unwrap_or_default();
                    format!("{start} {name} \"\";\n")
                }
                _ => line.replace("$host;", &format!("{domain};")) + "\n",
            }
        })
        .collect();
    let (top, places) = block.split_once("    location ").ok_or(VisitorsError::SiteFile)?;
    let mut top = top.trim_matches('\n').to_owned() + "\n";
    if answer.site.php.is_none() {
        top.push_str(&forwarded("    ", domain));
    }
    Ok((top, format!("    location {places}")))
}

/// Browsers may keep a 301 forever. After the main domain changes, one that did would go round in
/// circles between the two names.
fn redirect(from: &str, domain: &str) -> String {
    format!(
        "\n# To {domain}, keeping the path and query.\nserver {{\n    listen 443 ssl;\n    listen [::]:443 ssl;\n    \
         server_name {from};\n\n{CHALLENGE}    location / {{\n        js_header_filter sokmo.quiet;\n        \
         add_header Cache-Control no-cache;\n        return 301 https://{domain}$request_uri;\n    }}\n{EMPTY_ERROR}}}\n"
    )
}

pub(super) fn tune(current: &str) -> Result<Tuned, &'static str> {
    if !current.starts_with(MARKER) {
        return Err("Expected Sokmo's nginx.conf");
    }
    Ok(Tuned {
        config: MAIN.into(),
        warning: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_for_other_visitors_gets_every_header_of_the_main_file() {
        let of = |text: &str| -> Vec<String> {
            let lines = text.lines().map(str::trim);
            lines
                .filter(|line| line.starts_with("proxy_set_header"))
                .map(str::to_owned)
                .collect()
        };
        assert_eq!(of(&forwarded("", "$host")), of(MAIN));
    }

    /// `scripts/test-web-server.sh` and `scripts/test-agent-php-sites.sh` show on a real server what each one is for.
    #[test]
    fn the_main_file_keeps_what_a_visitor_misses_first() {
        for (line, without) in [
            (
                "ssl_reject_handshake on;",
                "a name whose site is gone still answers, with the certificate that stays for an hour",
            ),
            ("proxy_buffer_size 32k;", "an app that sets many cookies answers 502"),
            (
                "fastcgi_buffer_size 32k;",
                "a PHP app that sets many cookies answers 502",
            ),
            (
                "server_names_hash_bucket_size 512;",
                "Nginx does not start with a long name",
            ),
            (
                "server_names_hash_max_size 16384;",
                "Nginx warns, and later refuses, with hundreds of sites",
            ),
            ("text/javascript mjs;", "a browser refuses to run an .mjs file"),
        ] {
            let found = MAIN.lines().filter(|have| have.trim() == line).count();
            assert_eq!(found, 1, "Without `{line}`, {without}.");
        }
    }

    #[test]
    fn the_provision_script_writes_the_same_main_file() {
        let script = include_str!("../../../../ops/provision/07-nginx.sh");
        let (_, rest) = script.split_once("# BEGIN NGINX CONFIG\n").unwrap();
        let (block, _) = rest.split_once("# END NGINX CONFIG\n").unwrap();
        let (_, config) = block.split_once("<<'EOF' && changed=1\n").unwrap();
        assert_eq!(config.strip_suffix("EOF\n").unwrap(), MAIN);
    }

    /// The panel's own name, and the domains of status pages.
    #[test]
    fn the_installer_answers_a_certificate_authority_in_every_server() {
        let script = include_str!("../../../../ops/install.sh");
        let (_, rest) = script.split_once("\nnginx_site() {\n").unwrap();
        let (file, _) = rest.split_once("\nEOF\n").unwrap();
        let servers: Vec<_> = file.split("\nserver {\n").skip(1).collect();
        assert_eq!(servers.len(), 4);
        for server in servers {
            assert_eq!(server.matches(CHALLENGE).count(), 1, "{server}");
        }
    }

    #[test]
    fn only_a_main_file_of_sokmo_is_replaced() {
        let tuned = tune("# Managed by Sokmo. An older one.\nevents {}\n").unwrap();
        assert_eq!((tuned.config.as_str(), tuned.warning), (MAIN, None));
        assert_eq!(tune(MAIN).unwrap().config, MAIN);
        assert!(tune("user www-data;\n").is_err());
        assert!(tune("").is_err());
    }
}
