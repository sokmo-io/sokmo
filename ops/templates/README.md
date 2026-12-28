# Site templates

The agent embeds these templates and renders them locally on the server. For servers still using root the panel renders them with the same engine. Each `{{name}}` is replaced with a plain string; nothing else in the files is templated.

## Placeholders

| Placeholder | Used in | Value | Must match |
|---|---|---|---|
| `{{site}}` | all | The site's slug: unit names, the Caddy file name, the timer name, journal tags | `^[a-z0-9][a-z0-9-]{0,62}$` |
| `{{domain}}` | services and Caddy | The site's domain, such as `app.example.com`. The health check uses it | a lowercase hostname, `^([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}$` |
| `{{addresses}}` | `Caddyfile.site` | The domain, then its aliases, joined by `, `: `app.example.com, app.example.net` | each a hostname as for `{{domain}}` (no `*` wildcards), at most 20 aliases and redirecting names together, no name twice |
| `{{names}}` | `nginx-site.conf`, `nginx-php.conf` | The same names, joined by spaces | as above |
| `{{redirects}}` | site files of both web servers | Empty, or a second site block that sends the `www` counterpart of the domain (`www.` added, or removed when the domain starts with it) to the domain with a 301, keeping the path and query, and one more for the other names that redirect | the engine builds it from the checked domain; the counterpart must be a valid hostname that is not also an alias |
| `{{challenge}}` | `nginx-site.conf`, `nginx-php.conf` | Where Nginx answers a certificate authority by itself, also over HTTPS | the engine's own text, the same for every site |
| `{{protection}}`, `{{protection_maps}}`, `{{protection_app}}`, `{{protection_places}}` | site files of both web servers; Caddy has only the first | Empty while the site's protection is Off, so its file is as before. Otherwise what the web server refuses | `crates/sokmo-engine/src/web_server/protection.rs` builds it from checked values |
| `{{user}}` | services | Managed Unix account, possibly shared | `^[a-z][a-z0-9_-]{2,31}$` with reserved names excluded and legacy `site_<id>` retained |
| `{{base_dir}}` | services | The site's directory, `/home/{{user}}/{{site}}` | an absolute path of `[A-Za-z0-9/_.-]` characters, no trailing slash |
| `{{binary}}` | services | The binary's file name inside a release (`sites.binary_name`) | `^[A-Za-z0-9._-]+$`, not `.` or `..` |
| `{{port}}` | `site-web.service`, `Caddyfile.site`, `nginx-site.conf`, `site-hold.service` | The port the app listens on, on `127.0.0.1` | an integer from 1024 to 65535, unique on the server |
| `{{worker}}` | `site-worker.service` | What a worker runs: `{{app}} queue:work`, and ` --queue=high,default` when the site names its queues, in priority order. For a site with Horizon a line that starts Horizon, or the usual worker when the release has none | each queue name `^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$` (no `,`, no `:`, no `%`), at most 10, no name twice; `crates/sokmo-engine/src/horizon.rs` |
| `{{only_first}}` | `site-worker.service` | Empty. For a site with Horizon a condition that lets only the first instance start | built by the engine |
| `{{horizon_limits}}` | `site-worker.service` | Empty. For a site with Horizon the one call more that `nice` in its settings needs | built by the engine |
| `{{app}}` | worker and scheduler services | What runs the app's commands: `{{base_dir}}/current/{{binary}}`, or for PHP `/usr/bin/php8.5 {{base_dir}}/current/artisan` | built by the engine |
| `{{php_extensions}}` | `site-php-web.service` | Empty, except for a PHP site with extensions of its own: the folder where PHP finds them | built by the engine |
| `{{php_jobs}}` | worker and scheduler services | The same, and for a PHP site with a memory limit for its background work also that limit | `crates/sokmo-engine/src/php/jobs.rs` |
| `{{php_background}}`, `{{php_limits}}` | services | Empty, except for PHP: `KillMode=process` for the scheduler, and a system call filter without links | built by the engine |
| `{{php}}` | `site-php-web.service` | The PHP version, such as `8.5` | one of the versions in `crates/sokmo-engine/src/php.rs` |
| `{{processes}}` | `site-php-web.conf` | How many requests the site answers at once: 4 on 1 GB of memory, 8 on 2 GB, 16 from 4 GB. They always run, or start with a visitor when the server has many PHP sites (`php/room.rs` in the engine) | built by the agent |
| `{{max_requests}}` | `site-php-web.conf` | After how many requests a process starts fresh: 1000, or what somebody chose | `crates/sokmo-engine/src/php/more.rs` |
| `{{public}}`, `{{entry}}` | `Caddyfile.php`, `nginx-php.conf` | Laravel's `public` and `index.php` | `crates/sokmo-engine/src/laravel_php.rs` |
| `{{web_server}}`, `{{web_server_user}}` | services, `site-php-web.socket`, `site-php-web.conf`, `site-hold.socket` | The web server's name and its Unix user: `Caddy` and `caddy`, or `Nginx` and `nginx` | `crates/sokmo-engine/src/web_server.rs` |
| `{{arrival}}`, `{{arrival_headers}}`, `{{arrival_variables}}` | site files of both web servers | Empty for visitors who come straight to the server. Behind Cloudflare or own proxies: whose word about the visitor counts, and the headers and PHP values that carry the address of the visitor | built by the engine from checked addresses, `crates/sokmo-engine/src/arrival.rs` |
| `{{worker_stop_timeout}}` | worker and scheduler services | Seconds systemd waits for the worker to finish its jobs before killing it | an integer; `150` unless the app's longest job `timeout` is over 60 s, then more than twice that timeout |

Values are inserted unescaped, so the engine must check each against the pattern above before rendering, and must refuse to write a file that still contains `{{` after rendering.

## Where each file goes

| Template | Installed as | Owner, mode | Then |
|---|---|---|---|
| `site-web.service` | `/etc/systemd/system/{{site}}-web.service` | root, 644 | `systemctl daemon-reload && systemctl enable {{site}}-web` |
| `site-worker.service` | `/etc/systemd/system/{{site}}-worker@.service`, a template unit | root, 644 | `systemctl daemon-reload && systemctl enable {{site}}-worker@1.service … {{site}}-worker@N.service` for N workers (1 to 8); instances above N are stopped and disabled, and the agent refuses a conflicting legacy unit. Only the old root setup removes legacy units |
| `Caddyfile.site` | `/etc/caddy/sites/{{site}}.caddy` | root, 644 | `caddy validate --config /etc/caddy/Caddyfile --adapter caddyfile && systemctl reload caddy` |
| `site-php-web.service` | in place of `site-web.service` | root, 644 | as above, with the socket |
| `site-php-web.socket` | `/etc/systemd/system/{{site}}-web.socket` | root, 644 | `systemctl enable {{site}}-web.socket`. Stop it together with the web unit, or the next visitor starts that again |
| `site-php-web.conf` | `/etc/systemd/system/{{site}}-web.conf`, which systemd ignores | root, 644 | read by PHP-FPM at a start or reload |
| `Caddyfile.php` | in place of `Caddyfile.site` | root, 644 | as above |
| `nginx-site.conf`, `nginx-php.conf` | `/etc/nginx/sites/{{site}}.conf`, on a server with Nginx | root, 644 | `nginx -t && systemctl reload nginx` |
| `site-hold.socket` | `/etc/systemd/system/{{site}}-hold.socket`, only for an app on a port behind Nginx | root, 644 | `systemctl enable --now {{site}}-hold.socket` |
| `site-hold.service` | `/etc/systemd/system/{{site}}-hold.service` | root, 644 | the socket starts it |
| `site-scheduler.service` | `/etc/systemd/system/{{site}}-scheduler.service` | root, 644 | The timer starts this oneshot if `current` exists. Logs use `{{site}}-scheduler`. |
| `site-scheduler.timer` | `/etc/systemd/system/{{site}}-scheduler.timer` | root, 644 | `systemctl daemon-reload && systemctl enable --now {{site}}-scheduler.timer` |

The timer fires at second zero of each minute with one-second accuracy. A run longer than a minute delays the next run because the timer never starts a second copy. Missed minutes are skipped. The oneshot has `TimeoutStartSec=10min` to stop hung runs. Put long jobs on the queue. The panel reads the timer state. Deploys leave the timer alone. The agent removes a legacy cron file only when it matches the old rendering exactly. It records the rendered files in the private registry so future upgrades can distinguish its own previous output from local edits. Configure upgrades each site independently. If an upgrade fails, the previous files remain usable, including a matching 0.4.0 cron job. Configure enables services without restarting running applications. New service settings apply on their next deploy or restart.

Write each file to a temporary name in the same directory and `mv` it into place, so a half-written file is never read. For Caddy, validate before reloading; if validation fails, put the previous file back.

## Workers

Each site runs 1 to 8 queue workers, all instances of the one template unit: `{{site}}-worker@1.service`, `{{site}}-worker@2.service`, and so on (`%i` in the unit is the number). They share the same `ExecStart`, so they all work the same queues in the same order; each job is claimed by one worker only. A deploy and a rollback restart the web unit and every instance in one `systemctl restart`. For Laravel for Go, `queue:restart` runs once before that, not once per worker. Every instance logs under the same tag: `journalctl -t {{site}}-worker`.

## Restarts without 502s

A deploy switches `current`, then runs `systemctl restart` on the web unit. The old process finishes its requests for up to `SERVER_SHUTDOWN_TIMEOUT` (20 s) and exits, then the new one starts and binds the port. While nothing listens, Caddy cannot connect. `lb_try_duration 30s` and `lb_try_interval 500ms` make Caddy hold each such request and try again every 500 ms for up to 30 s instead of answering 502 at once. That is 20 s for the old process and 10 s for the start of the new one:

- A request whose connection failed never reached the app, so Caddy always retries it, whatever its method.
- A request that reached the app and then failed (the old process closed the connection mid-request) is not sent again: `lb_retry_match expression false`. With Caddy's default, a `GET` that the app cuts off runs again and again for all of that time. Caddy's own connection pool may still send a `GET` once more when the app closes a kept connection, and never a `POST`.
- A request still waiting after 30 s gets the 502. An app that takes the full shutdown timeout to drain and then more than 10 s to start still shows a gap.
- The other side: when an app is really down, its visitors wait 30 s for the 502, and more of them wait at the same time. Measured with 50 new visitors a second for 40 s at a stopped app on 2 processors:

  | Caddy waits | tries again every | processor time | memory before, and at most |
  |---|---|---|---|
  | 10 s | 250 ms | 18 s | 71 MB, 121 MB |
  | 30 s | 250 ms | 27 s | 95 MB, 225 MB |
  | 30 s | 500 ms | 19 s | 93 MB, 212 MB |

  So a try every 500 ms keeps the processor time where it was, and the first page after a restart comes at most 250 ms later. The memory is the price: Caddy grew by 119 MB instead of 50, because three times as many visitors wait at once. It is accepted, because an app is restarted at every deploy and is rarely down. The panel's own check gives up after 10 s and says "no answer", as it did before.

Nginx cannot wait like that. While it cannot connect, it passes the request to `{{site}}-hold.socket`. There systemd keeps it until `{{site}}-hold.service` sees the port open, and `systemd-socket-proxyd` passes it on. That service starts only after the new process, so its 10 s do not count while the old one finishes its requests. A failed connection may always go on. A request that reached the app may go on once, and a `POST` never ([decision 0029](../../docs/decisions/0029-nginx.md)).

This is not blue/green: requests wait for the gap instead of failing. Running the new release on a second port and switching Caddy's upstream is planned for later.

Check the file after a change with `caddy adapt --validate --adapter caddyfile --config <file>`; the engine's tests do this with the real template where `caddy` is installed.

## PHP sites

The agent renders these; the old root setup refuses them. systemd holds the socket, so a request waits during a restart, and `systemctl reload` replaces the processes after they finish what they have, for up to 10 s. At the end of a reload PHP can miss the signal to stop, so `ExecStop` sends it again until PHP is gone. A reload that waits for PHP would not help: systemd leaves `ExecStop` out while a reload runs. The worker and scheduler are the same templates as for other sites. Trusted hosts and proxies need no setting: PHP sees the visitor's address itself.

Caddy serves files, so its user gets ACLs: pass through the home, the site, `releases` and `shared`, and read `shared/storage/app/public`. A default ACL closes everything else, also files the app makes world-readable. `site apply` sets this up. A deploy then opens each release with `setfacl -m u:caddy:x <release>` and `setfacl -R -m u:caddy:rX,d:u:caddy:rx <release>/public`. It refuses a release with a link that leads out of the site, because Caddy would follow it. Nginx has the user `nginx` in these commands, and follows only links whose target has the same owner. Keep `shared/.env` at mode 600: the default ACL replaces the umask.

`scripts/test-agent-php-sites.sh <caddy|nginx> all` checks all of this on a real server. `scripts/test-agent-change-php.sh` does the same for a change of the PHP version, values and extensions, also when it is killed half way or the server restarts. `scripts/test-agent-php-terminal.sh` checks which version `php` is in a terminal.

## Aliases and the www redirect

Caddy serves the aliases exactly like the domain and gets a certificate for each. The app itself must accept them: Laravel for Rust and Go answer only the host in `APP_URL` and its subdomains, and reject other hosts with a `400`. Add every alias that is not a subdomain of the domain to the app's trusted hosts (Rust: `middleware.trust_hosts([...])`; Go: replace `TrustHosts`). The `www` redirect never reaches the app, so it needs no change. The health check always uses the domain.

Other names can redirect to the domain too, such as the one the site had before. Their 301 has `Cache-Control: no-cache`: browsers may keep a 301 for good, and would go in circles between the two names once the main domain changes back.

`scripts/test-agent-site-domains.sh` checks a change of the main domain under load on a real server. `scripts/test-web-server.sh <caddy|nginx> all` checks what every web server must do for a site.

## What the units expect on the server

```
{{base_dir}}/
  releases/<folder>/.sokmo-release  contains <sha>-<artifact-id> or the legacy <sha>
  releases/<folder>/{{binary}}       plus public/ (and resources/views/ and lang/ for Rust)
  releases/<folder>/storage -> {{base_dir}}/shared/storage
  releases/<folder>/.env    -> {{base_dir}}/shared/.env
  current -> releases/<folder>
  shared/.env                     owner {{user}}, mode 600
  shared/storage/                 owner {{user}}; app/ and logs/ inside
```

- **Web and worker services are `Type=exec`.** `systemctl start` and `restart` fail at once when the binary cannot be run (missing, not executable, built for another architecture), so the deploy's restart step fails instead of the health check timing out.
- **The site user creates storage.** Systemd binds only `/home/{{user}}` into its private view of `/home`. The mount source is an account home beneath root-owned `/home`. A site controls everything below that boundary, so the manager must never bind a storage path there.
- **The app runs from `current/`.** `WorkingDirectory=` is how Laravel finds `public/`, `resources/` and `storage/`, and the `.env` it reads itself. `APP_BASE_PATH` is not needed.
- **The app loads `.env` from its release as the site user.** The service manager must never read the site-owned link with `EnvironmentFile=`. Confirm both Rust and Go pick up the release link on startup.
- **`SERVER_HOST` and `SERVER_PORT` are fixed by the unit** (`127.0.0.1` and `{{port}}`), whatever `.env` says, so Caddy always finds the app. The web unit also sets `SERVER_SHUTDOWN_TIMEOUT=20`. The panel sets production and debug defaults in the application environment. If an app raises `SERVER_SHUTDOWN_TIMEOUT`, `TimeoutStopSec` (30) must be raised above it.

## What the site's `.env` should hold

The engine writes this when it creates the site (US-2), then the owner edits it in the panel:

```ini
APP_ENV=production
APP_DEBUG=false
APP_KEY=base64:...                      # from `./{{binary}} key:generate --show` on the first deploy
APP_URL=https://{{domain}}              # https: session cookies become Secure, and TrustHosts uses this host
LOG_CHANNEL=stderr                      # logs go to the journal: journalctl -u {{site}}-web
DATABASE_URL=postgres://<user>:<password>@127.0.0.1:5432/<db>?host=/var/run/postgresql   # over the socket of PostgreSQL on the same server
CACHE_STORE=database                    # queue:restart and schedule:interrupt signal through the cache
QUEUE_CONNECTION=database
SESSION_DRIVER=database
```

The panel should warn when someone saves `APP_DEBUG=true`: debug pages show errors, routes and request details to every visitor.

## What the app must do

- **Trust Caddy as a proxy.** Caddy connects from `127.0.0.1` and sets `X-Forwarded-For`, `-Proto` and `-Host`. Without a trusted proxy, `request.ip()` / `r.IP()` is `127.0.0.1` for every visitor (one shared rate-limit counter) and generated URLs start with `http://`. Because the app listens on `127.0.0.1` only and Caddy replaces any `X-Forwarded-*` headers a visitor sends, list Caddy's address:
  - Rust, `src/app.rs`: `middleware.trust_proxies(["127.0.0.1", "::1"]);`
  - Go, `bootstrap/app.go`: `m.Proxies = []string{"127.0.0.1", "::1"}`
- **Answer `GET /up` with `200`** (the framework default). The deploy's health check uses the site's `health_path`.
- **Keep uploads off local storage** where possible. `shared/storage` survives deploys on this server, but it belongs to this server only.

## Hardening notes

Web sets `DB_MAX_CONNECTIONS=10`. Each worker and scheduler gets 2. These process values override the app environment file. Eight workers, web and scheduler leave three spare connections under the site role limit of 31.

All three services share `sokmo-sites.slice` on agent servers. Each starts reclaiming memory at 70% of RAM and is capped at 75%, with OOM score adjustment +500. Web CPU and I/O weights are 100, background services 50. Web and worker restart delays grow from 5 to 60 seconds in five steps. Each service limits open files to 65536, hides other users’ processes and denies the metadata address 169.254.169.254/32. All three units share one Unix user, so stopping one must leave the others’ shared memory and IPC objects intact. Check that cgroup BPF is available on the target host.

The units use systemd sandboxing that a Laravel for Rust or Go app does not notice: a read-only system with write access to the site’s own home (`ProtectSystem=strict`), a private `/tmp`, no new privileges, no capabilities, and a system call filter (`@system-service` first, then subtract `@privileged` and `@resources`, denied calls fail with `EPERM` instead of killing the process). `MemoryDenyWriteExecute=` is left off because it breaks JIT-compiling libraries.

If an app fails with "Operation not permitted" or "Read-only file system", check `journalctl -u {{site}}-web` and the `SystemCallFilter=` and `ReadWritePaths=` lines first.
