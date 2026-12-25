//! Caddy gets, renews and serves the certificates by itself, so nothing here is about them.

use super::{Tuned, protection};
use crate::arrival::{Arrival, CloudflareNetworks, MAX_HOPS};
use crate::target::SiteTarget;
use crate::visitors::{PAGES, Question, Reply, SECURITY_POLICY, SiteAnswer, VisitorsError};

pub(super) const CONFIG: &str = "/etc/caddy/Caddyfile";
pub(super) const FOLDERS: [&str; 2] = ["/etc/caddy", "/etc/caddy/sites"];
pub(super) const CHECK: (&str, &[&str]) = (
    "/usr/bin/caddy",
    &["validate", "--config", CONFIG, "--adapter", "caddyfile"],
);

pub(super) const CLOUDFLARE: &str = "/etc/caddy/cloudflare.caddy";

/// No site has such a slug.
pub(super) const VISITORS: &str = "/etc/caddy/sites/_visitors.caddy";
/// `ops/install.sh` includes this folder in the panel's own block for `http://`, because Caddy takes
/// only one such block.
pub(super) const PANEL_VISITORS: &str = "/etc/caddy/visitors/answers.caddy";
/// A host with something else than the characters of an IP address in it. The rest is the IP address in
/// both kinds, and a visitor who sends no name.
const NAME: &str = r"^[^\[]*[^0-9.:\[]";

const SERVERS: &str = "\tservers {\n\t\ttimeouts {\n\t\t\tread_header 10s\n\t\t\tidle 2m\n\t\t}\n\t}\n";

pub(super) fn site_path(slug: &str) -> String {
    format!("{}/{slug}.caddy", FOLDERS[1])
}

pub(super) fn site_values(site: &SiteTarget) -> Vec<(&'static str, String)> {
    let addresses = std::iter::once(&site.domain)
        .chain(&site.aliases)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    // Browsers may keep a 301 forever. After the main domain changes, one that did would go round in
    // circles between the two names.
    let mut redirects = site.redirect_from().map_or_else(String::new, |from| {
        format!(
            "\n# {from} redirects to {domain}, keeping the path and query.\n{from} {{\n\theader Cache-Control no-cache\n\tredir https://{domain}{{uri}} permanent\n}}\n",
            domain = site.domain
        )
    });
    if !site.redirects.is_empty() {
        redirects.push_str(&format!(
            "\n# These redirect to {domain}, keeping the path and query.\n{from} {{\n\theader Cache-Control no-cache\n\tredir https://{domain}{{uri}} permanent\n}}\n",
            from = site.redirects.join(", "),
            domain = site.domain
        ));
    }
    let [arrival, headers, variables] = arrival(site);
    vec![
        ("addresses", addresses),
        ("redirects", redirects),
        ("arrival", arrival),
        ("arrival_headers", headers),
        ("arrival_variables", variables),
        ("protection", protection::caddy_site(site)),
    ]
}

pub(super) fn cloudflare(networks: &CloudflareNetworks) -> String {
    let networks: Vec<_> = networks.all().map(ToString::to_string).collect();
    format!("remote_ip {}\n", networks.join(" "))
}

/// The last address in a header, in group 2, 3 or 4, and what stands before it in group 1. Some proxies
/// add a port.
const LAST_HOP: &str = r"^(?:(.*),)?[ \t]*(?:\[([0-9A-Fa-f:.]+)\](?::[0-9]+)?|([0-9]{1,3}(?:\.[0-9]{1,3}){3})(?::[0-9]+)?|([0-9A-Fa-f]*:[0-9A-Fa-f:.]+))[ \t]*$";

/// What the site's block has, and what its app gets: headers, and variables for PHP.
///
/// Caddy's own `trusted_proxies` counts for every site on a port, and its walk through the header knows
/// one list. Two sites here can have different ones, so each site finds its visitor itself, and puts the
/// address where Caddy keeps it: `{client_ip}` is the visitor for everything in this file.
fn arrival(site: &SiteTarget) -> [String; 3] {
    let mut lines = match &site.arrival {
        Arrival::Direct => return Default::default(),
        Arrival::Cloudflare => {
            let mut lines: Vec<String> = [
                "# Visitors come through Cloudflare. Its header counts only from Cloudflare's own networks.",
                "@sokmo_front {",
            ]
            .map(str::to_owned)
            .into();
            lines.push(format!("\timport {CLOUDFLARE}"));
            lines.extend(
                [
                    "\theader_regexp visitor CF-Connecting-IP ^[0-9A-Fa-f:.]+$",
                    "}",
                    "route {",
                    "\tvars client_ip {remote_host}",
                    "\tvars @sokmo_front client_ip {re.visitor.0}",
                    "}",
                ]
                .map(str::to_owned),
            );
            lines
        }
        Arrival::Proxies(networks) => {
            let networks: Vec<_> = networks.iter().map(ToString::to_string).collect();
            let mut walk = Vec::new();
            for _ in 0..MAX_HOPS {
                let mut hop: Vec<String> = [
                    "vars {",
                    "\tclient_ip {re.hop.2}{re.hop.3}{re.hop.4}",
                    "\tsokmo_hops {re.hop.1}",
                    "}",
                ]
                .map(str::to_owned)
                .into();
                hop.append(&mut walk);
                walk = nested("route @sokmo_front {", hop);
            }
            let mut lines = vec![
                "# Visitors come through these proxies. The header counts only from them, and the last".into(),
                "# address in it that is none of them is the visitor. Each step takes one proxy off its end.".into(),
                "@sokmo_front {".into(),
                format!("\tclient_ip {}", networks.join(" ")),
                format!("\tvars_regexp hop {{vars.sokmo_hops}} `{LAST_HOP}`"),
                "}".into(),
            ];
            let mut route = vec![
                "vars {".into(),
                "\tclient_ip {remote_host}".into(),
                "\tsokmo_hops {header.X-Forwarded-For}".into(),
                "}".into(),
            ];
            route.append(&mut walk);
            lines.extend(nested("route {", route));
            lines
        }
    };
    lines.push(String::new());
    let arrival = lines.iter().map(|line| indent(line) + "\n").collect();

    let tabs = if site.php.is_some() { "\t\t\t" } else { "\t\t" };
    let mut headers = format!("{tabs}header_up X-Forwarded-For {{client_ip}}\n");
    if site.arrival == Arrival::Cloudflare {
        headers.push_str(&format!("{tabs}header_up CF-Connecting-IP {{client_ip}}\n"));
    }
    let variables = ["REMOTE_ADDR", "REMOTE_HOST"].map(|name| format!("{tabs}\tenv {name} {{client_ip}}\n"));
    [arrival, headers, variables.concat()]
}

pub(super) fn visitors(
    replies: &[(Question, Reply<'_>)],
    targets: &[String],
    panel: Option<u16>,
) -> Result<String, VisitorsError> {
    let mut blocks = String::new();
    for (question, reply) in replies {
        let mut lines = Vec::new();
        if matches!(reply, Reply::Send { .. }) {
            lines.push(format!("@sokmo_circle host {}", targets.join(" ")));
            lines.push("abort @sokmo_circle".into());
        }
        match reply {
            Reply::Page => lines.extend([
                // A form that somebody sends here gets the page too.
                "method GET".into(),
                format!("root * {PAGES}"),
                format!("rewrite * /{}.html", question.as_str()),
                "header {".into(),
                format!("\tContent-Security-Policy \"{SECURITY_POLICY}\""),
                "\tX-Content-Type-Options nosniff".into(),
                "\tX-Robots-Tag noindex".into(),
                "\tCache-Control no-store".into(),
                "}".into(),
                "file_server {".into(),
                "\tstatus 404".into(),
                "}".into(),
            ]),
            Reply::Send { to } => {
                lines.push("header Cache-Control no-store".into());
                lines.push(format!("redir * \"{to}\" 302"));
            }
            Reply::Site(site) => lines.extend(site_lines(site)?),
            Reply::Nothing => lines.push("abort".into()),
        }
        // Caddy would put them in its own order, and the circle has to be first.
        if matches!(reply, Reply::Send { .. }) {
            lines = nested("route {", lines);
        }
        if let (Question::Domain, Some(port)) = (question, panel) {
            lines = beside_panel(port, lines);
        }
        let (name, matcher) = match question {
            Question::Address => ("@sokmo_address", format!("not header_regexp Host {NAME}")),
            Question::Domain => ("@sokmo_domain", format!("header_regexp Host {NAME}")),
        };
        blocks.push_str(&format!("{name} {matcher}\n"));
        for line in nested(&format!("handle {name} {{"), lines) {
            blocks.push_str(&line);
            blocks.push('\n');
        }
    }
    if panel.is_some() {
        return Ok(format!(
            "# Managed by Sokmo: visitors who come to this server but not to a site. Edits are overwritten.\n\
             # Imported by the panel's own file, inside its block for http://.\n{blocks}"
        ));
    }
    let blocks: String = blocks.lines().map(|line| indent(line) + "\n").collect();
    Ok(format!(
        "# Managed by Sokmo: visitors who come to this server but not to a site. Edits are overwritten.\n\
         # Caddy answers the names of the sites, and the questions of certificate authorities, before this.\n\
         http:// {{\n{blocks}\thandle {{\n\t\tredir https://{{host}}{{uri}} 308\n\t}}\n\theader -Server\n}}\n"
    ))
}

fn indent(line: &str) -> String {
    if line.is_empty() {
        String::new()
    } else {
        format!("\t{line}")
    }
}

fn nested(open: &str, lines: Vec<String>) -> Vec<String> {
    let mut block = vec![open.to_owned()];
    block.extend(lines.iter().map(|line| indent(line)));
    block.push("}".into());
    block
}

/// The own domains of status pages are in no file. The panel knows them, and they go to `https://`.
fn beside_panel(port: u16, lines: Vec<String>) -> Vec<String> {
    let mut ask: Vec<String> = [
        "method GET",
        "rewrite /internal/certificates?domain={host}",
        "header_up Host 127.0.0.1",
        "header_up -X-Forwarded-*",
        "@sokmo_known status 2xx",
        "handle_response @sokmo_known {",
        "\tredir https://{host}{uri} 308",
        "}",
    ]
    .map(str::to_owned)
    .into();
    ask.extend(nested("handle_response {", lines));
    nested(&format!("reverse_proxy 127.0.0.1:{port} {{"), ask)
}

/// What stands in the site's own block, over plain HTTP. The app gets the site's own name: it may know
/// no other, and must not write a stranger's name into its links and emails.
fn site_lines(answer: &SiteAnswer<'_>) -> Result<Vec<String>, VisitorsError> {
    let (_, body) = answer.file.split_once(" {\n").ok_or(VisitorsError::SiteFile)?;
    let (body, _) = body.split_once("\n}\n").ok_or(VisitorsError::SiteFile)?;
    let mut lines = vec![format!("request_header Host {}", answer.site.domain)];
    let mut log = false;
    for line in body.lines() {
        // Only a site can have a log.
        log |= line == "\tlog {";
        if log {
            log = line != "\t}";
            continue;
        }
        // The file explains itself where the site is. And a stranger's name must not be bound to
        // https:// for a year, which a proxy in front of it could do.
        let text = line.trim_start();
        if !text.starts_with('#') && !text.starts_with("?Strict-Transport-Security") {
            lines.push(line.strip_prefix('\t').unwrap_or(line).to_owned());
        }
    }
    Ok(lines)
}

pub(super) fn tune(current: &str) -> Result<Tuned, &'static str> {
    let mut lines = current.split_inclusive('\n');
    let mut next = String::new();
    for line in lines.by_ref() {
        next.push_str(line);
        let code = line.split('#').next().unwrap_or_default().trim();
        if !code.is_empty() {
            if code != "{" {
                return Err("Missing Caddy global block");
            }
            break;
        }
    }
    let mut depth = 0usize;
    let mut admin = false;
    let mut grace = false;
    let mut servers = false;
    let mut custom = false;
    while let Some(line) = lines.next() {
        let code = line.split('#').next().unwrap_or_default().trim();
        if depth == 0 {
            match code.split_whitespace().next() {
                Some("}") => {
                    if !admin {
                        return Err("Expected Sokmo's Caddy admin socket");
                    }
                    if !grace {
                        next.push_str("\tgrace_period 10s\n");
                    }
                    if !servers {
                        next.push_str(SERVERS);
                    }
                    next.push_str(line);
                    next.extend(lines);
                    return Ok(Tuned {
                        config: next,
                        warning: custom.then_some("Caddy servers block managed by someone else; timeouts not applied"),
                    });
                }
                Some("admin") => admin = code == "admin unix//run/caddy/admin.sock",
                Some("grace_period") => {
                    next.push_str(&line.replacen(code, "grace_period 10s", 1));
                    grace = true;
                    continue;
                }
                Some("servers") => {
                    servers = true;
                    let mut block = std::iter::once(line).chain(lines.clone());
                    custom |= !SERVERS
                        .split_inclusive('\n')
                        .all(|expected| block.next() == Some(expected));
                }
                _ => {}
            }
        }
        // Only standalone braces open blocks. Caddy placeholders contain their own braces.
        for token in code.split_whitespace() {
            match token {
                "{" => depth += 1,
                "}" => depth = depth.checked_sub(1).ok_or("Unexpected Caddy closing brace")?,
                _ => {}
            }
        }
        next.push_str(line);
    }
    Err("Unexpected Caddy global block")
}
