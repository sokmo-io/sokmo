# 0028: One interface for web servers

2026-12-23. For [#291](https://github.com/sokmo-io/sokmo/issues/291). Nginx ([#52](https://github.com/sokmo-io/sokmo/issues/52)) is a choice beside Caddy when a server is added. Pitu ([#292](https://github.com/sokmo-io/sokmo/issues/292)) comes later.

**Decision.** Everything Sokmo knows about a web server is behind `WebServer`, an enum in `crates/sokmo-engine/src/web_server.rs`, with one module for each web server. At first that was only Caddy. Nginx came next ([decision 0029](0029-nginx.md)). A server has one web server, chosen when it is set up. No file and no command on a server changed.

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
| `visitors_path`, `visitors` | `sites/_visitors.caddy`: what visitors without a site get ([decision 0031](0031-visitors-without-a-site.md)) |
| `cloudflare_path`, `cloudflare` | `cloudflare.caddy`: the networks of Cloudflare, for the sites behind it ([decision 0032](0032-visitors-behind-a-proxy.md)) |
| `has_limits` | no: Caddy has no limit for visitors built in ([decision 0033](0033-protection.md)) |
| `protection_path`, `protection` | none. With Nginx `sites/-protection.conf`: what the protected sites share |
| `refused_path` | `/var/log/caddy/sokmo-refused.log`: the requests that it refused |
| `tune` | the main file with a grace period and timeouts; the rest of it stays |
| `holds_visitors` | yes: `lb_try_duration` in the site's file |

The order of work is not in the interface, because it is the same for all: write the site's file, check the whole configuration, reload, and put the old file back when either fails. The agent's paths and commands come from this code, never from a request.

## What each web server must do

`scripts/test-web-server.sh <name> all` checks this on a real server. A web server is offered only when it passes on Ubuntu 24.04 and 26.04.

1. HTTPS for the domain, its aliases and the www redirect, renewed without help. HTTP goes to HTTPS, and redirects keep the path and query.
2. HTTP/2, compression and WebSockets.
3. The app gets the visitor's address, scheme and host, and a visitor cannot invent them.
4. **Visitors are held while the app restarts**: while the old process finishes its requests, and up to 10 seconds more for the start of the new one. No form is sent twice.
5. A configuration that it refuses changes nothing, and running sites go on. A reload loses no request.
6. The same security headers, where the app's own value wins, and no name of the web server in an answer. Nginx cannot leave the `Server` header out, so there it says `-`.
7. For PHP: only files that visitors may see are served, no uploaded PHP runs, and the largest upload is 64 MB. `scripts/test-agent-php-sites.sh <name> all` checks this.
8. Removing a site leaves nothing behind.
9. Visitors without a site get what the owner chose, over IPv4 and IPv6, and the sites keep their names. `scripts/test-agent-visitors.sh <name> all` checks this.
10. A site behind a proxy sees the visitor's own address, and a made-up header changes nothing. `scripts/test-agent-cdn.sh <agent>` checks this.
11. A protected site refuses what it should and nothing else, and has its old file again when that ends. `scripts/test-agent-protection.sh <agent>` checks this.

## What differs

| | Caddy | Nginx | Pitu |
|---|---|---|---|
| Certificates | By itself | certbot, started by `sokmo-certificates` on the server | By itself (planned) |
| Holding visitors | `lb_try_duration` in the site's file | Has no such wait. While the app is away it passes them to a socket of systemd, `<site>-hold.socket` | Planned |
| User | `caddy` | `nginx`, from the packages of nginx.org | To decide |
| Check | `caddy validate` | `nginx -t` | Its own check, with line and column |

Two things have no method on purpose:

- **Certificates.** The panel reads them from outside, with a visit over HTTPS, so that works for any web server. Nginx has a separate client, and still needs no method: a service on the server reads the names in the site files, and the agent does nothing for it.
- **Holding visitors.** It is part of what the site's file must do. `holds_visitors` only says whether an app on a port needs two more units for it.

## What stays per server

- **The choice.** `servers.web_server` in the panel, `caddy` for all that exist. A person picks it in **Add a server**, and can still change it while the server waits for its set-up. A server without sites has none: its value stays `caddy` and no page shows it. On the server the agent reads `/var/lib/sokmo/web_server.json`; without that file it is Caddy. Step 8 writes it, as it does for the role, and only for another web server.
- **The tuning.** `tune` works on the server's main file and leaves what others put there.
- **No change later.** A server that has sites cannot change its web server. That needs its own plan for certificates and downtime.

## Old and new versions together

- A request names the web server only when it is not Caddy. Agents before 0.15.0 refuse fields they do not know, so they keep working with this panel, and saved records stay the same.
- An agent that gets no name takes Caddy. It refuses a name it does not know, and one that is not the web server of its server.
- If `web_server.json` has an unknown name, the agent leaves the web server and the sites alone and reports it.
- A server with another web server needs agent 0.15.0 or later. The panel checks it before anything of a site goes to that server, and says so. A new server is checked before anything changes on it ([decision 0029](0029-nginx.md#an-agent-that-is-too-old)).

## How we know nothing changed

`caddy-files.txt` and `caddy-commands.txt` in `crates/sokmo-engine/tests/golden/`, and `crates/sokmo-agent/src/system/caddy-commands.txt`, hold what the code before this change wrote and ran. Nginx has the same files of its own. The tests compare every byte. After a wanted change, `SOKMO_GOLDEN=write` writes them again, and the diff shows what servers will get.
