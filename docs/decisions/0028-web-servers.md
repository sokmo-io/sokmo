# 0028: One interface for web servers

2026-12-23. For [#291](https://github.com/sokmo-io/sokmo/issues/291). Nginx ([#52](https://github.com/sokmo-io/sokmo/issues/52)) and Pitu ([#292](https://github.com/sokmo-io/sokmo/issues/292)) come later, as choices beside Caddy.

**Decision.** Everything Sokmo knows about a web server is behind `WebServer`, an enum in `crates/sokmo-engine/src/web_server.rs`, with one module for each web server. Today that is only Caddy. A server has one web server, chosen when it is set up. No file and no command on a server changed.

**Why an enum and not a trait.** The list is short and ours, the name travels as data (database, request, file on the server), and the agent may accept only names it knows. A `match` without a catch-all arm makes the compiler name every place that a new web server has to fill in.

## What the interface has

| | Caddy's answer |
|---|---|
| `as_str`, `name` | `caddy`, `Caddy` |
| `user`, `unit` | `caddy`, `caddy` |
| `script`, `install_label`, `site_label` | `07-caddy.sh`, "Install Caddy", "Add the site to Caddy" |
| `templates` | `Caddyfile.site` for an app on a port, `Caddyfile.php` for PHP |
| `config`, `folders`, `site_path` | `/etc/caddy/Caddyfile`, its folder and `sites/`, `sites/<site>.caddy` |
| `site_values` | `addresses` and `redirects`, in Caddy's syntax |
| `check` | `caddy validate` on the whole configuration |
| `tune` | the main file with a grace period and timeouts; the rest of it stays |

The order of work is not in the interface, because it is the same for all: write the site's file, check the whole configuration, reload, and put the old file back when either fails. The agent's paths and commands come from this code, never from a request.

## What each web server must do

`scripts/test-web-server.sh <name> all` checks this on a real server. A web server is offered only when it passes on Ubuntu 24.04 and 26.04.

1. HTTPS for the domain, its aliases and the www redirect, renewed without help. HTTP goes to HTTPS, and redirects keep the path and query.
2. HTTP/2, compression and WebSockets.
3. The app gets the visitor's address, scheme and host, and a visitor cannot invent them.
4. **Visitors are held while the app restarts**, for up to 10 seconds, and no form is sent twice.
5. A configuration that it refuses changes nothing, and running sites go on. A reload loses no request.
6. The same security headers, where the app's own value wins, and no name of the web server.
7. For PHP: only files that visitors may see are served, no uploaded PHP runs, and the largest upload is 64 MB. `scripts/test-agent-php-sites.sh` checks this, for now only with Caddy.
8. Removing a site leaves nothing behind.

## What differs

| | Caddy | Nginx | Pitu |
|---|---|---|---|
| Certificates | By itself | To decide in #52: its ACME module or a separate client | By itself (planned) |
| Holding visitors | `lb_try_duration` in the site's file | Has no such wait. systemd can hold the port, as it does for PHP sites | Planned |
| User | `caddy` | `www-data` in Ubuntu's package | To decide |
| Check | `caddy validate` | `nginx -t` | Its own check, with line and column |

Two things have no method on purpose:

- **Certificates.** The panel reads them from outside, with a visit over HTTPS, so that works for any web server. If one needs a separate client, that is the moment to add a method, with a real case to shape it.
- **Holding visitors.** It is part of what the site's file must do. If Nginx needs a systemd socket for Rust and Go apps, that belongs in the site's units.

## What stays per server

- **The choice.** `servers.web_server` in the panel, `caddy` for all that exist. On the server the agent reads `/var/lib/sokmo/web_server.json`; without that file it is Caddy. Nothing writes the file yet: step 8 has to, as it does for the role.
- **The tuning.** `tune` works on the server's main file and leaves what others put there.
- **No change later.** A server that has sites cannot change its web server. That needs its own plan for certificates and downtime.

## Old and new versions together

- A request names the web server only when it is not Caddy. Agents before 0.15.0 refuse fields they do not know, so they keep working with this panel, and saved records stay the same.
- An agent that gets no name takes Caddy. It refuses a name it does not know, and one that is not the web server of its server.
- If `web_server.json` has an unknown name, the agent leaves the web server and the sites alone and reports it.
- A server with another web server needs agent 0.15.0 or later. The panel must check that before it offers the choice.

## How we know nothing changed

`crates/sokmo-engine/tests/golden/` and `crates/sokmo-agent/src/system/caddy-commands.txt` hold what the code before this change wrote and ran. The tests compare every byte. After a wanted change, `SOKMO_GOLDEN=write` writes them again, and the diff shows what servers will get.
