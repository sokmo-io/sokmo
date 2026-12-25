//! What a protected site has in its file, and what all of them share. A site without protection has nothing
//! of it. See `docs/decisions/0033-protection.md`.

use crate::arrival::{CloudflareNetworks, Network};
use crate::protection::{Check, Mode, Protection, SIGN_IN_STEPS, SITE_STEPS, SiteLimit};
use crate::target::SiteTarget;

/// Before every site: a log format has to be known before a site uses it, and `-` comes before every letter
/// and digit. No site has such a slug.
pub(super) const NGINX_SHARED: &str = "/etc/nginx/sites/-protection.conf";
/// In memory, and small. See the agent's `protection` module.
pub(super) const NGINX_LOG: &str = "/var/lib/sokmo/refused/requests.log";
pub(super) const CADDY_LOG: &str = "/var/log/caddy/sokmo-refused.log";

const GONE: &str = "This page does not exist.";

fn html(text: &str) -> String {
    format!(
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><meta name=\"viewport\" \
         content=\"width=device-width\"><title>{text}</title><p>{text}</p></html>"
    )
}

/// The shared memory for one number. Two numbers are what most sites have. All of them together stay below
/// 10 MB, and 1 MB has room for 8,000 visitors.
fn zone_size(check: Check, per_minute: u32) -> &'static str {
    match (check, per_minute) {
        (Check::SignIn, 5) => "1m",
        (Check::SignIn, _) => "256k",
        (_, 300) => "4m",
        _ => "448k",
    }
}

/// What all protected sites of a server share. `None` when none of them needs it.
pub(super) fn nginx_shared<'a>(
    sites: impl IntoIterator<Item = &'a Protection>,
    cloudflare: &CloudflareNetworks,
) -> Option<String> {
    let sites: Vec<_> = sites.into_iter().filter(|site| site.for_web_server()).collect();
    if sites.is_empty() {
        return None;
    }
    let mut zones = String::new();
    // Nginx does not load a file in which a zone has got another key. So a new key needs a new name.
    for step in SIGN_IN_STEPS {
        if sites
            .iter()
            .any(|site| site.sign_in.as_ref().is_some_and(|limit| limit.per_minute == step))
        {
            let size = zone_size(Check::SignIn, step);
            zones.push_str(&format!(
                "limit_req_zone $sokmo_sign_in zone=sokmo_sign_in_{step}:{size} rate={step}r/m;\n"
            ));
        }
    }
    for step in SITE_STEPS {
        if sites
            .iter()
            .any(|site| site.site.as_ref().is_some_and(|limit| limit.per_minute == step))
        {
            let size = zone_size(Check::Site, step);
            zones.push_str(&format!(
                "limit_req_zone $sokmo_requests zone=sokmo_site_{step}:{size} rate={step}r/m;\n"
            ));
        }
    }
    let networks: String = cloudflare.all().map(|network| format!("    {network} 1;\n")).collect();
    let pages: String = Check::PAGES
        .iter()
        .filter_map(|kind| Some(format!("    \"~*{}\" {};\n", kind.pattern()?, kind.as_str())))
        .collect();
    Some(format!(
        r#"# Managed by Sokmo: what the protected sites share. Edits are overwritten.
# It is here only while a site needs it, and comes before the files of the sites.

# Each site sets these for itself.
map "" $sokmo_site {{ default ""; }}
map "" $sokmo_part {{ default ""; }}
map "" $sokmo_here {{ default ""; }}
map "" $sokmo_files {{ default ""; }}
map "" $sokmo_stop {{ default ""; }}
map "" $sokmo_free_sign_in {{ default ""; }}
map "" $sokmo_free_site {{ default ""; }}
map "" $sokmo_wait_sign_in {{ default ""; }}
map "" $sokmo_wait_site {{ default ""; }}

# One visitor. With IPv6 that is a /64, because everybody at home has a whole one.
map $binary_remote_addr $sokmo_visitor {{
    default $binary_remote_addr;
    "~^(?s)(?<sokmo_net>.{{8}}).{{8}}$" $sokmo_net;
}}
# An address of Cloudflare stands for thousands of visitors. It never counts, so a site that moves behind
# Cloudflare locks nobody out before Sokmo knows.
geo $sokmo_cloudflare {{
    default "";
{networks}}}

# Pages that only scanners ask for.
map $uri $sokmo_page {{
    default "";
{pages}}}
# A page loads many of these at once, and an app on a port answers them itself.
map $uri $sokmo_asset {{
    default "";
    "~^/(build|storage)/" 1;
    "~*\.(css|js|mjs|map|json|webmanifest|png|jpe?g|gif|webp|avif|svg|ico|woff2?|ttf|otf)$" 1;
}}

# What is empty has no limit.
map "$sokmo_free_sign_in:$sokmo_cloudflare:$sokmo_here:$request_method" $sokmo_sign_in {{
    default "";
    "::1:POST" "$sokmo_site:$sokmo_visitor";
}}
map "$sokmo_free_site:$sokmo_cloudflare:$sokmo_files" $sokmo_requests {{
    default "";
    "::" "$sokmo_site:$sokmo_part:$sokmo_visitor";
}}
{zones}
# The log has only what was refused, or would be: no query, no header and no body. Nginx's own log of errors
# would have the address and the whole line of each request.
limit_req_log_level info;
map $limit_req_status $sokmo_over {{ default ""; ~^REJECTED 1; }}
map "$sokmo_stop$sokmo_over" $sokmo_log {{ default 1; "" ""; }}
map $sokmo_sign_in $sokmo_limit {{ default sign_in; "" site; }}
map $sokmo_stop $sokmo_check {{ default $sokmo_stop; "" $sokmo_limit; }}
map $request_uri $sokmo_path {{ default ""; "~^(?<sokmo_start>[^?]{{1,500}})" $sokmo_start; }}
log_format sokmo_refused escape=json '{{"at":$msec,"site":"$sokmo_site","check":"$sokmo_check","path":"$sokmo_path","address":"$remote_addr"}}';

# The answers.
map $sokmo_sign_in $sokmo_wait {{ default $sokmo_wait_sign_in; "" $sokmo_wait_site; }}
map $http_accept $sokmo_json {{ default ""; "~*[/+]json" .json; }}
{}"#,
        if sites.iter().any(|site| site.opens_without_scripts()) {
            STORED
        } else {
            ""
        }
    ))
}

/// Goes by the type that is sent, so a file without an ending, or with one that nobody knows, is no page. An app
/// can answer below `/storage` too: a page of its own has no ending. An answer to "is this still the same?" has no
/// type, and a browser adds its headers to the file that it has.
const STORED: &str = r#"
# A file that a visitor sent opens without scripts, and as a page of nobody.
map $uri $sokmo_stored {
    default "";
    "~*^/storage/(.*/)?[^/]*\.(svgz?|x?html?|xht|shtml|xml|xslt?)$" page;
    "~^/storage/(.*/)?[^/]*\.[A-Za-z][A-Za-z0-9]*$" file;
    "~^/storage/" other;
}
map "$sokmo_stored:$status:$sent_http_content_type" $sokmo_sandbox {
    default "";
    "~*^(page|file):20[06]:(text/(html|xml|xsl)|application/xml|[^;]*\+xml)" sandbox;
    "~^[a-z]+:20[06]:$" sandbox;
    "~^page:304:" sandbox;
}
"#;

/// What stands before the site's server, at its top, in the place of its app, and beside that.
pub(super) fn nginx_site(site: &SiteTarget, errors: &str) -> [String; 4] {
    let protection = &site.protection;
    if !protection.for_web_server() {
        return Default::default();
    }
    let id = site.id;
    let watch = protection.mode == Mode::Watch;
    let mut maps = String::new();
    let mut free = |name: &str, allowed: &[Network]| {
        if allowed.is_empty() {
            return "\"\"".to_owned();
        }
        let networks: String = allowed.iter().map(|network| format!("    {network} 1;\n")).collect();
        maps.push_str(&format!(
            "geo $sokmo_free_{name}_{id} {{\n    default \"\";\n{networks}}}\n"
        ));
        format!("$sokmo_free_{name}_{id}")
    };
    let sign_in = protection.sign_in.as_ref();
    let whole = protection.site.as_ref();
    let free_sign_in = free("sign_in", sign_in.map_or(&[], |limit| &limit.allowed));
    let free_site = free("site", whole.map_or(&[], |limit| &limit.allowed));
    if !maps.is_empty() {
        maps.insert_str(0, "# Who has no limit here.\n");
        maps.push('\n');
    }

    let wait = |per_minute: Option<u32>| per_minute.map_or(2, |n| 60_u32.div_ceil(n).max(2));
    let files = if site.php.is_some() { "\"\"" } else { "$sokmo_asset" };
    let mut top = format!(
        "\n    # Protection. What all sites share is in {NGINX_SHARED}.\n    \
         set $sokmo_site {id};\n    set $sokmo_part \"\";\n    set $sokmo_here \"\";\n    set $sokmo_stop \"\";\n    \
         set $sokmo_files {files};\n    \
         set $sokmo_free_sign_in {free_sign_in};\n    set $sokmo_free_site {free_site};\n    \
         set $sokmo_wait_sign_in {};\n    set $sokmo_wait_site {};\n",
        wait(sign_in.map(|limit| limit.per_minute)),
        wait(whole.map(|limit| limit.per_minute)),
    );
    if let Some(paths) = whole.and_then(paths) {
        top.push_str(&format!(
            "    if ($uri ~ \"{paths}\") {{\n        set $sokmo_free_site 1;\n    }}\n"
        ));
    }
    top.push_str(&format!(
        "    # Whoever checks the site's health has a count of its own.\n    \
         if ($uri = \"{}\") {{\n        set $sokmo_part up;\n    }}\n",
        protection.health_path.as_deref().unwrap_or("/up")
    ));
    if !protection.pages.is_empty() {
        let kinds: Vec<_> = protection.pages.iter().map(|kind| kind.as_str()).collect();
        top.push_str(&format!(
            "    if ($sokmo_page ~ \"^({})$\") {{\n        set $sokmo_stop $sokmo_page;\n    }}\n",
            kinds.join("|")
        ));
        if !watch {
            top.push_str("    if ($sokmo_stop) {\n        rewrite ^ /.sokmo-gone$sokmo_json last;\n    }\n");
        }
    }
    if watch {
        top.push_str("    # It only counts.\n    limit_req_dry_run on;\n");
    } else {
        // The first one for a number counts, and with one of its own a server has none of the main file's.
        top.push_str(&format!(
            "    limit_req_status 429;\n    error_page 429 /.sokmo-busy$sokmo_json;\n{errors}    \
             error_page 404 /.sokmo-error;\n"
        ));
    }
    if protection.opens_without_scripts() {
        top.push_str("    add_header Content-Security-Policy $sokmo_sandbox always;\n");
    }
    top.push_str(&format!(
        "    access_log {NGINX_LOG} sokmo_refused buffer=64k flush=5s if=$sokmo_log;\n"
    ));

    let app = whole.map_or_else(String::new, |limit| {
        format!(
            "        limit_req zone=sokmo_site_{} burst={} nodelay;\n",
            limit.per_minute,
            limit.per_minute - 1
        )
    });
    let mut places = String::new();
    if let Some(limit) = sign_in {
        let dry = if limit.only_watches && !watch {
            "        limit_req_dry_run on;\n"
        } else {
            ""
        };
        let target = if site.php.is_some() { "@app" } else { "@sokmo_app" };
        places.push_str(&format!(
            "    # Only a POST here is a sign-in. Everything else goes on to the limit of the whole site.\n    \
             location = \"{}\" {{\n        set $sokmo_here 1;\n        \
             limit_req zone=sokmo_sign_in_{} burst={} nodelay;\n{dry}        try_files /.none {target};\n    }}\n\n",
            limit.path,
            limit.per_minute,
            limit.per_minute - 1
        ));
    }
    if !watch {
        for (name, kind, answer) in [
            ("gone", "text/html", format!("return 404 '{}';", html(GONE))),
            (
                "gone.json",
                "application/json",
                format!("return 404 '{{\"message\":\"{GONE}\"}}';"),
            ),
            ("busy", "text/html", format!("return 429 '{}';", html(BUSY))),
            (
                "busy.json",
                "application/json",
                format!("return 429 '{{\"message\":\"{BUSY}\"}}';"),
            ),
        ] {
            let again = if name.starts_with("busy") {
                "        add_header Retry-After $sokmo_wait always;\n"
            } else {
                ""
            };
            places.push_str(&format!(
                "    location = /.sokmo-{name} {{\n        internal;\n        js_header_filter sokmo.quiet;\n        \
                 default_type {kind};\n        \
                 add_header Strict-Transport-Security $sokmo_hsts always;\n        \
                 add_header X-Content-Type-Options nosniff always;\n        \
                 add_header Cache-Control no-store always;\n{again}        {answer}\n    }}\n"
            ));
        }
        places.push('\n');
    }
    [maps, top, app, places]
}

const BUSY: &str = "Too many requests. Try again in $sokmo_wait seconds.";

/// The pages without a limit as one pattern.
fn paths(limit: &SiteLimit) -> Option<String> {
    let pattern = |path: &String| {
        let (page, end) = match path.strip_suffix("/*") {
            Some(page) => (page, "(/|$)"),
            None => (path.as_str(), "$"),
        };
        page.replace('.', r"\.") + end
    };
    let all: Vec<_> = limit.paths.iter().map(pattern).collect();
    (!all.is_empty()).then(|| format!("^({})", all.join("|")))
}

/// The same as [`STORED`]. Caddy sends a file with an ending that it does not know without a type.
const CADDY_STORED: &str = "\t# Protection: a file that a visitor sent opens without scripts, and as a page of nobody.
\t@sokmo_file path_regexp ^/storage/(.*/)?[^/]*\\.[A-Za-z][A-Za-z0-9]*$
\theader @sokmo_file {
\t\t+Content-Security-Policy sandbox
\t\tmatch {
\t\t\tstatus 200 206
\t\t\theader Content-Type text/html*
\t\t\theader Content-Type text/xml*
\t\t\theader Content-Type text/xsl*
\t\t\theader Content-Type application/xml*
\t\t\theader Content-Type *+xml*
\t\t}
\t}
\theader /storage/* {
\t\t+Content-Security-Policy sandbox
\t\tmatch {
\t\t\tstatus 200 206
\t\t\theader !Content-Type
\t\t}
\t}
\t@sokmo_page path_regexp (?i)^/storage/(.*/)?[^/]*\\.(svgz?|x?html?|xht|shtml|xml|xslt?)$
\theader @sokmo_page {
\t\t+Content-Security-Policy sandbox
\t\tmatch status 304
\t}

";

/// Caddy has no limit built in, so only the pages of scanners are here. Its log has every request of the
/// site unless something leaves it out.
pub(super) fn caddy_site(site: &SiteTarget) -> String {
    let protection = &site.protection;
    let mut out = String::new();
    if protection.opens_without_scripts() {
        out.push_str(CADDY_STORED);
    }
    if protection.mode == Mode::Off || protection.pages.is_empty() {
        return out;
    }
    let kinds: Vec<_> = protection.pages.iter().filter_map(|kind| kind.pattern()).collect();
    let pages = format!("`(?i){}`", kinds.join("|"));
    out.push_str(&format!(
        "\t# Protection: pages that only scanners ask for. The log has only these, without query and headers.
\tlog {{
\t\toutput file {CADDY_LOG} {{
\t\t\troll_size 1MiB
\t\t\troll_keep 1
\t\t\troll_uncompressed
\t\t}}
\t\tformat filter {{
\t\t\trequest>headers delete
\t\t\trequest>tls delete
\t\t\tresp_headers delete
\t\t\trequest>uri regexp \\?.* \"\"
\t\t}}
\t}}
\t@sokmo_other not path_regexp {pages}
\tlog_skip @sokmo_other
"
    ));
    if protection.mode == Mode::On {
        out.push_str(&format!(
            "\troute {{
\t\t@sokmo_gone path_regexp {pages}
\t\troute @sokmo_gone {{
\t\t\theader Cache-Control no-store
\t\t\theader Content-Type \"text/html; charset=utf-8\"
\t\t\t@sokmo_json header_regexp Accept (?i)[/+]json
\t\t\theader @sokmo_json Content-Type application/json
\t\t\trespond @sokmo_json `{{\"message\":\"{GONE}\"}}` 404
\t\t\trespond `{}` 404
\t\t}}
\t}}
",
            html(GONE)
        ));
    }
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_the_shared_memory_stays_below_ten_megabytes() {
        let kilobytes = |size: &str| match size.strip_suffix('m') {
            Some(size) => size.parse::<u32>().unwrap() * 1024,
            None => size.strip_suffix('k').unwrap().parse().unwrap(),
        };
        let sign_in = SIGN_IN_STEPS.map(|step| kilobytes(zone_size(Check::SignIn, step)));
        let site = SITE_STEPS.map(|step| kilobytes(zone_size(Check::Site, step)));
        let all: u32 = sign_in.iter().chain(&site).sum();
        assert!(all <= 10 * 1024, "{all}");
    }
}
