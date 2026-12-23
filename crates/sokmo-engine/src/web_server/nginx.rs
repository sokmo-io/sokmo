//! Nginx gets no certificates by itself: `sokmo-certificates` on the server reads the names in the
//! site files and does that. See `docs/decisions/0029-nginx.md`.

use super::Tuned;
use crate::target::SiteTarget;

pub(super) const CONFIG: &str = "/etc/nginx/nginx.conf";
pub(super) const FOLDERS: [&str; 2] = ["/etc/nginx", "/etc/nginx/sites"];
pub(super) const CHECK: (&str, &[&str]) = ("/usr/sbin/nginx", &["-q", "-t"]);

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
    let mut redirects = String::new();
    if let Some(from) = site.redirect_from() {
        redirects.push_str(&redirect(&from, &site.domain, ""));
    }
    if !site.redirects.is_empty() {
        // Browsers may keep a 301 forever. After the main domain changes back, one that did would
        // go round in circles between the two names.
        redirects.push_str(&redirect(
            &site.redirects.join(" "),
            &site.domain,
            "        add_header Cache-Control no-cache;\n",
        ));
    }
    vec![("names", names), ("redirects", redirects)]
}

fn redirect(from: &str, domain: &str, header: &str) -> String {
    format!(
        "\n# To {domain}, keeping the path and query.\nserver {{\n    listen 443 ssl;\n    listen [::]:443 ssl;\n    \
         server_name {from};\n\n    location / {{\n        js_header_filter sokmo.quiet;\n{header}        \
         return 301 https://{domain}$request_uri;\n    }}\n}}\n"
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
    fn the_provision_script_writes_the_same_main_file() {
        let script = include_str!("../../../../ops/provision/07-nginx.sh");
        let (_, rest) = script.split_once("# BEGIN NGINX CONFIG\n").unwrap();
        let (block, _) = rest.split_once("# END NGINX CONFIG\n").unwrap();
        let (_, config) = block.split_once("<<'EOF' && changed=1\n").unwrap();
        assert_eq!(config.strip_suffix("EOF\n").unwrap(), MAIN);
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
