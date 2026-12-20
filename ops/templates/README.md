# Site templates

The deploy engine renders these files for each site and writes them to the server. Each `{{name}}` is replaced with a plain string; nothing else in the files is templated.

## Placeholders

| Placeholder | Used in | Value | Must match |
|---|---|---|---|
| `{{site}}` | all | The site's slug: unit names, the Caddy file name, the cron file name, journal tags | `^[a-z0-9][a-z0-9-]{0,62}$` (no dots: cron ignores files in `/etc/cron.d` whose names contain one) |
| `{{domain}}` | all | The site's domain, such as `app.example.com`. The health check uses it | a lowercase hostname, `^([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}$` |
| `{{addresses}}` | `Caddyfile.site` | The domain, then its aliases, joined by `, `: `app.example.com, app.example.net` | each a hostname as for `{{domain}}` (no `*` wildcards), at most 20 aliases, no name twice |
| `{{redirects}}` | `Caddyfile.site` | Empty, or a second site block that sends the `www` counterpart of the domain (`www.` added, or removed when the domain starts with it) to the domain with a 301, keeping the path and query | the engine builds it from the checked domain; the counterpart must be a valid hostname that is not also an alias |
| `{{user}}` | units, cron | The site's own Unix user, `site_<id>`, created by site setup | `^site_[0-9]{1,18}$` |
| `{{base_dir}}` | units, cron | The site's directory, `/home/{{user}}/{{site}}` | an absolute path of `[A-Za-z0-9/_.-]` characters, no trailing slash |
| `{{binary}}` | units, cron | The binary's file name inside a release (`sites.binary_name`) | `^[A-Za-z0-9._-]+$`, not `.` or `..` |
| `{{port}}` | `site-web.service`, `Caddyfile.site` | The port the app listens on, on `127.0.0.1` | an integer from 1024 to 65535, unique on the server |
| `{{queue_args}}` | `site-worker.service` | Empty, or ` --queue=high,default`: the queues to work, in priority order | each name `^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$` (no `,`, no `:`, no `%`), at most 10, no name twice |
| `{{worker_stop_timeout}}` | `site-worker.service` | Seconds systemd waits for the worker to finish its jobs before killing it | an integer; `150` unless the app's longest job `timeout` is over 60 s, then more than twice that timeout |

Values are inserted unescaped, so the engine must check each against the pattern above before rendering, and must refuse to write a file that still contains `{{` after rendering.

## Where each file goes

| Template | Installed as | Owner, mode | Then |
|---|---|---|---|
| `site-web.service` | `/etc/systemd/system/{{site}}-web.service` | root, 644 | `systemctl daemon-reload && systemctl enable --now {{site}}-web` |
| `site-worker.service` | `/etc/systemd/system/{{site}}-worker@.service`, a template unit | root, 644 | `systemctl daemon-reload && systemctl enable {{site}}-worker@1.service … {{site}}-worker@N.service` for N workers (1 to 8); instances above N are stopped and disabled, and a `{{site}}-worker.service` left from before instances is removed |
| `Caddyfile.site` | `/etc/caddy/sites/{{site}}.caddy` | root, 644 | `caddy validate --config /etc/caddy/Caddyfile --adapter caddyfile && systemctl reload caddy` |
| `cron.scheduler` | `/etc/cron.d/sokmo-{{site}}` | root, 644 | nothing: cron reads `/etc/cron.d` every minute. The file must end with a newline. The line does nothing until the first deploy creates `current/` (`[ ! -d …/current ] ||`); after that, `MAILTO=""` and the `{ …; } 2>&1` group send all output to the journal |

Write each file to a temporary name in the same directory and `mv` it into place, so a half-written file is never read. For Caddy, validate before reloading; if validation fails, put the previous file back.

## Workers

Each site runs 1 to 8 queue workers, all instances of the one template unit: `{{site}}-worker@1.service`, `{{site}}-worker@2.service`, and so on (`%i` in the unit is the number). They share the same `ExecStart`, so they all work the same queues in the same order; each job is claimed by one worker only. A deploy and a rollback restart the web unit and every instance in one `systemctl restart`. For Laravel for Go, `queue:restart` runs once before that, not once per worker. Every instance logs under the same tag: `journalctl -t {{site}}-worker`.

## Restarts without 502s

A deploy switches `current`, then runs `systemctl restart` on the web unit. The old process finishes its requests for up to `SERVER_SHUTDOWN_TIMEOUT` (20 s) and exits, then the new one starts and binds the port. While nothing listens, Caddy cannot connect. `lb_try_duration 10s` and `lb_try_interval 250ms` make Caddy hold each such request and try again every 250 ms for up to 10 s instead of answering 502 at once:

- A request whose connection failed never reached the app, so Caddy always retries it, whatever its method.
- A request that reached the app and then failed (the old process closed the connection mid-request) is retried only for `GET`, Caddy's default `lb_retry_match`, so a `POST` never runs twice.
- A request still waiting after 10 s gets the 502. An app that needs longer to start than that still shows a gap; so does one that takes the full shutdown timeout to drain.

This is not blue/green: requests wait for the gap instead of failing. Running the new release on a second port and switching Caddy's upstream is planned for later.

Check the file after a change with `caddy adapt --validate --adapter caddyfile --config <file>`; the engine's tests do this with the real template where `caddy` is installed.

## Aliases and the www redirect

Caddy serves the aliases exactly like the domain and gets a certificate for each. The app itself must accept them: Laravel for Rust and Go answer only the host in `APP_URL` and its subdomains, and reject other hosts with a `400`. Add every alias that is not a subdomain of the domain to the app's trusted hosts (Rust: `middleware.trust_hosts([...])`; Go: replace `TrustHosts`). The `www` redirect never reaches the app, so it needs no change. The health check always uses the domain.

## What the units expect on the server

```
{{base_dir}}/
  releases/<sha>/{{binary}}       plus public/ (and resources/views/ for Rust)
  releases/<sha>/storage -> {{base_dir}}/shared/storage
  releases/<sha>/.env    -> {{base_dir}}/shared/.env
  current -> releases/<sha>
  shared/.env                     owner sokmo, mode 600
  shared/storage/                 owner sokmo; app/ and logs/ inside
```

- **The units are `Type=exec`.** `systemctl start` and `restart` fail at once when the binary cannot be run (missing, not executable, built for another architecture), so the deploy's restart step fails instead of the health check timing out.
- **`shared/storage` must exist before a unit starts.** It is listed in `ReadWritePaths=`, and systemd refuses to start a unit whose `ReadWritePaths=` directory is missing (status `226/NAMESPACE`).
- **The app runs from `current/`.** `WorkingDirectory=` is how Laravel finds `public/`, `resources/` and `storage/`, and the `.env` it reads itself. `APP_BASE_PATH` is not needed.
- **`.env` is read twice.** systemd loads it through `EnvironmentFile=`, and those values win over the app's own read of the `.env` link in its directory. The two parsers differ on some syntax: systemd does not strip a `# comment` after a value or expand `${OTHER_VAR}`. Write `.env` as plain `KEY=value` lines (double-quote a value only when it has spaces), with no inline comments or variable references. The scheduler and the commands the engine runs (`migrate`, `queue:restart`, `schedule:interrupt`, `key:generate`) see only the app's own read.
- **`SERVER_HOST` and `SERVER_PORT` are fixed by the unit** (`127.0.0.1` and `{{port}}`), whatever `.env` says, so Caddy always finds the app. `APP_ENV=production`, `APP_DEBUG=false` and `SERVER_SHUTDOWN_TIMEOUT=20` are defaults that `.env` may override. If an app raises `SERVER_SHUTDOWN_TIMEOUT`, `TimeoutStopSec` (30) must be raised above it.

## What the site's `.env` should hold

The engine writes this when it creates the site (US-2), then the owner edits it in the panel:

```ini
APP_ENV=production
APP_DEBUG=false
APP_KEY=base64:...                      # from `./{{binary}} key:generate --show` on the first deploy
APP_URL=https://{{domain}}              # https: session cookies become Secure, and TrustHosts uses this host
LOG_CHANNEL=stderr                      # logs go to the journal: journalctl -u {{site}}-web
DATABASE_URL=postgres://<user>:<password>@127.0.0.1:5432/<db>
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

The units use systemd sandboxing that a Laravel for Rust or Go app does not notice: a read-only file system except `shared/storage` (`ProtectSystem=strict`), a private `/tmp`, no new privileges, no capabilities, and a system call filter (`@system-service`, denied calls fail with `EPERM` instead of killing the process). `MemoryDenyWriteExecute=` is left off because it breaks JIT-compiling libraries.

If an app fails with "Operation not permitted" or "Read-only file system", check `journalctl -u {{site}}-web` and the `SystemCallFilter=` and `ReadWritePaths=` lines first.
