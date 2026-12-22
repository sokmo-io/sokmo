//! Caddy gets, renews and serves the certificates by itself, so nothing here is about them.

use super::Tuned;
use crate::target::SiteTarget;

pub(super) const CONFIG: &str = "/etc/caddy/Caddyfile";
pub(super) const FOLDERS: [&str; 2] = ["/etc/caddy", "/etc/caddy/sites"];
pub(super) const CHECK: (&str, &[&str]) = (
    "/usr/bin/caddy",
    &["validate", "--config", CONFIG, "--adapter", "caddyfile"],
);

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
    let mut redirects = site.redirect_from().map_or_else(String::new, |from| {
        format!(
            "\n# {from} redirects to {domain}, keeping the path and query.\n{from} {{\n\tredir https://{domain}{{uri}} permanent\n}}\n",
            domain = site.domain
        )
    });
    if !site.redirects.is_empty() {
        // Browsers may keep a 301 forever. After the main domain changes back, one that did would
        // go round in circles between the two names.
        redirects.push_str(&format!(
            "\n# These redirect to {domain}, keeping the path and query.\n{from} {{\n\theader Cache-Control no-cache\n\tredir https://{domain}{{uri}} permanent\n}}\n",
            from = site.redirects.join(", "),
            domain = site.domain
        ));
    }
    vec![("addresses", addresses), ("redirects", redirects)]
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
