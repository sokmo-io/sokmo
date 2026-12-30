# Build contract (parallel agents, 2026-12-19)

Several agents build Sokmo v0.1 at the same time. This file says who owns what, so nobody breaks anybody else's build. Read `docs/prd/sokmo-v0.1.md`, `docs/architecture.md`, `docs/mcp.md` and `docs/decisions/README.md` first.

## Ground rules

- **Only touch the paths you own** (table below). If you need something from another area, write it down under "Requests" in your final report. Do not edit their files.
- The repo is a Cargo **workspace**: the root crate `sokmo` (lib name `app`) plus independent crates in `crates/*`. Each crate in `crates/` must build and test **on its own**, with no dependency on the root crate.
- To avoid waiting on another agent's build lock, set your own target dir: `CARGO_TARGET_DIR=target/<your-area>` (for example `target/engine`). Cargo lives at `~/.cargo/bin/cargo`.
- Database: local PostgreSQL 18, `postgres://asyraf@127.0.0.1/<db>`, no password. **Only create or drop databases whose names start with `sokmo_`.** Never MySQL or MariaDB.
- Laravel for Rust **0.4.0** is the framework. Its docs are in `~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/laravel-rust-0.4.0/docs/`, and the official app skills are in `.agents/skills/`. Read the relevant ones before writing code. Do not guess APIs: check the docs or the crate source.
- No git commits, no pushes. Leave your work in the working tree.
- Keep code minimal and real: no placeholder TODO functions that pretend to work. If something cannot be finished, say so in your report.
- Write user-facing copy in plain, concise English. There is no mascot (decision 0021): no character voice, art or faces. See `docs/research/design.md`.

## Ownership

| Area | Owner | Paths |
|---|---|---|
| Backend core | agent **backend** | `src/**`, `database/**`, `tests/**`, `Cargo.toml` (root `[dependencies]` only), `.env.example`, `build.rs` |
| Frontend | agent **frontend** | `resources/js/**`, `resources/css/**`, `resources/views/**`, `public/images/**`, `package.json`, `package-lock.json`, `vite.config.ts`, `tsconfig.json` |
| Deploy engine | agent **engine** | `crates/sokmo-engine/**` |
| MCP server | agent **mcp** | `crates/sokmo-mcp/**` |
| GitHub App | agent **github** | `crates/sokmo-github/**` |
| Server scripts and templates | agent **ops** | `ops/**` (provision scripts, systemd and Caddy templates, the panel installer, the GitHub Actions template for apps) |
| Marketing site | agent **site** | `site/**` (static sokmo.io landing page) |

The workspace `[workspace]` table in the root `Cargo.toml` is already set (`members = ["crates/*"]`). The backend agent alone wires the crates into the root crate later. Crate agents must not edit the root `Cargo.toml`.

## Data model (backend owns; others read)

Every row belongs to a team (decision 0010).

- `teams`: id, name, created_at
- `users`: as the starter, plus `current_team_id`
- `team_user`: team_id, user_id, role (`owner` | `admin` | `deployer` | `viewer`)
- `servers`: id, team_id, name, ip_address, ssh_port, provider (`digitalocean` | `custom`), size_label, status (`provisioning` | `ready` | `failed`), provision_step (0–7), web_server (`caddy`), ssh_private_key (encrypted), created_at
- `sites`: id, team_id, server_id, domain, repository (`owner/name`), branch, runtime (`rust` | `go` | `php`), binary_name, port, current_release_id (nullable), health_path (default `/up`), status (`up` | `down` | `deploying` | `waiting`), created_at
- `releases`: id, site_id, sha, message, artifact_size_bytes, path, created_at
- `deployments`: id, team_id, site_id, release_id, trigger (`push` | `manual` | `mcp`), actor (text: user name, `GitHub`, or agent name), status (`queued` | `running` | `succeeded` | `failed` | `rolled_back`), started_at, finished_at
- `deployment_steps`: id, deployment_id, position, key, label, command, status (`pending` | `running` | `ok` | `failed` | `skipped`), output (text), duration_ms
- `site_databases`: id, site_id, name, username, created_at
- `daemons`: id, site_id, kind (`web` | `worker` | `scheduler`), unit_name, status
- `access_tokens`: id, team_id, user_id, name, scope (`read` | `deploy` | `admin`), token_hash, last_used_at, created_at
- `audit_logs`: id, team_id, actor_type (`user` | `agent` | `github` | `sokmo`), actor_name, action, target, result, meta (json), created_at
- `health_checks`: id, site_id, status_code, response_ms, checked_at (the last 60 per site drive the pulse)
- `site_answer_hours`: site_id, hour (UTC), checks, times (the answer times in ms of the checks that passed). Kept 30 days; `checks` minus the number of times is how many failed

## Inertia pages and props (backend sends, frontend renders)

The shared records in `resources/js/types/models.ts` include `ServerMemory` and `ProgramMemory` beside the database programs. Page props in `pages.ts` use those records.

The site and deployment pages both get `SiteDetail` from `src/http/resources/sites.rs`. Only fields the resource can leave out have a `?`. For example, every site has `setup_status` and all five flags in `to_look_at`. The page gets `release_id` and `protection` even when their value is `null`. Page tests use `siteDetail()` in `resources/js/lib/siteTesting.ts` and supply just the values that differ.

Shared props on every page: `auth.user {id, name, email}`, `team {id, name}`, `flash {success?, error?}`, `fleet {overall: "ok"|"deploying"|"failing"|"recovered"}` (the overall state: ok = every site up, deploying = a deploy is running, failing = a site is down or a server failed, recovered = a failed deploy was rolled back in the last 30 min; named `fleet`, not `status`, because `status` is already the session notice on the login page and the code on the error page).

| Page component | Route | Props |
|---|---|---|
| `Auth/Login` | GET /login | `errors?` |
| `Overview` | GET / | `summary {sites_up, sites_total, servers_total, servers_provisioning, deploys_today, rollbacks_today, last_check_seconds}`, `servers[] {id, name, ip_address, size_label, status, provision_step, cpu_percent?, sites[] {id, domain, runtime, status, release_sha?, response_ms?, note}}`, `diary[] {id, actor_type, actor_name, text, time, meta?}` |
| `Servers/Index` | GET /servers | `servers[]` (as above, and `marks {down, slow, failed, disk_almost_full, measured_at?}`: what `lib/serverState.ts` turns into the state that the server's own page shows; `/search` sends it too) |
| `Servers/Create` | GET /servers/create | none |
| `Servers/Show` | GET /servers/{server} and /servers/{server}/{sites, databases, backups, access, updates, settings} | On every tab: `tab` (null while there is one page: the server is not set up, or its host key is not known), `server`, `sites[]`, `disk? {used_percent, almost_full, grew_bytes?, over_days?, full_at?}`, `updates?`, `reading? {at, reboot_required?, services_need_restart?, uptime_seconds?}` (of the last reading, however old), `metric_limits`, `can_manage`, `lists {sites, databases, backups}` (which of these pages have a row; a visit to one without goes to the Overview, and `/search` sends it for every server). Sites: `sites[]` are the rows of `Sites/Index`, with `sites_total` and `read_at` for its poll. Databases: `databases[]`. Backups: `backups` with the props of `Backups/Index` that belong to sites. Overview: `metrics?`, `metrics_week` (on request), `outage?`, `databases[]`. Updates: `snapshot?`, `installs {agent_needed?, list[] {id, at, restarted, automatic, programs[] {name, from, to, packages}, more_programs, sites, stopped[] {name, id?}, more_stopped, unchecked?, services[]}, more}` (the newest 30. `sites` counts sites that answered before and the agent checked after, including stops. `unchecked` counts those it still missed, omitted at zero and by older agents. A regular look can finish the latest check for up to one hour from `at`. After that the count stays. The agent names up to 100 stops and counts the rest in `more_stopped`. The panel adds sites its own checks found down to `stopped`, even if the agent missed them). Settings: `steps[] {position, label, status, duration_ms?, restarts?}`, `databases[]`, `visitors? {agent_needed?, waiting, address?, domain?, sites[] {id, name, domain}}`, each answer `{answer: "page"\|"site"\|"send"\|"nothing", site?, to?, page? {title, text, logo?}}` and null while nobody has chosen. PUT /servers/{server}/visitors takes `address` and `domain`, each optional; POST /servers/{server}/visitors/logos answers `{logo}` in base64. Without tabs: all of them |
| `Sites/Index` | GET /sites | `sites[] {id, domain, runtime, server_name, status, deploy_failed?, release_sha?, last_deploy_at?, response_ms?}`. The page filters by itself and keeps it in the address: `?q=`, `?status=`, `?project=`, `?kind=` (`php`, `rust` or `go`, offered when the team has more than one) |
| `Sites/Create` | GET /sites/create | `servers[] {id, name, status, sites, unreachable, read_at, room}`, `php_sites`. `room` is `{memory, disk}`, each `{free_bytes, used_percent}` or null, and is null itself unless the newest reading is at most 20 minutes old and the server answers. What a repository holds comes from GET /sites/create/source: `project`, each answer as `{value, certainty: found, guessed or not_found, file}`, with `other` for an app that Sokmo cannot run, such as `nextjs`. Without an app at the top also `apps {list[] {folder, kind, other}, more, unread}`: the apps in its folders. `&folder=apps/shop` reads one of them. `build_files[] {runtime, text}` is the build workflow to add when `workflow` is false: one, or one for each language when Sokmo could not read what the app is. GET /sites/{site}/branch?branch= has it as `build_file` |
| `Sites/Show` | GET /sites/{site} | `site` (`default_for[]`: `address` and `domain`, what visitors without a site see it for), `instead_sites[]` (what can take its place), `deployments[] {id, sha, message, trigger, actor, status, duration_ms?, created_at}`, `daemons[] {kind, unit_name, status}`, `live_logs` (the agent can follow a log), `pulse[] {status_code, response_ms, checked_at}` (last 60), `releases_kept`, `arrival` (how visitors arrive: `{how: "direct"\|"cloudflare"\|"proxies", proxies[] {network, private}, domains[] {name, main, behind?: "cloudflare"\|"other"}, suggested?, mixed, blocked?}`; `PUT /sites/{site}/arrival` takes `{how, proxies[]?}`), `what_changed?` (only on the overview of a site that is down: `{since, hours, changes[] {kind, what, note?, by?, agent, at, good_minutes?, deployment?, server?}, more, sees_updates}`, the nearest first), `where_it_stops?` (only there too, and only when asked for, because it asks the server: `{asked_at?, silence?: "old_agent"\|"no_answer", web_server, parts[] {kind: "visitors"\|"web_server"\|"app"\|"database", state: "ok"\|"bad"\|"unknown", fact, since?, line, cut?}, reason? {part, text}, server {id, name}, room? {cpu_percent?, mem_used_percent?, disk_used_percent?, at}, database_server? {id, name}, database_elsewhere, log_read, said? {line, count, more, first?, last}}`; `line` is the way to a part from the one before it), `failed_build?` (the newest build that failed on GitHub and has no newer release: `{site {id, name}, sha, message, reason: "failed"\|"timed_out"\|"not_started", url, failed_at, live_sha?, live_unknown}`), `app_news?` (what the app asks for since its last deploy and the site does not give it: `{sha, live, php {runs, asked?, blocked_by?, suggested?}?, extensions[] {id?, name, by?}, queue {workers, sync}?}`; an `id` of null is one that Sokmo does not offer), `php_extensions?` (only on the PHP page, null for a site that is not Laravel PHP: `{list[] {id, called, modules[], name, about, note, group, kind: "needed"\|"optional"\|"temporary"\|"octane", needs[], on, everywhere, available, failing, needed_by[], needed_more}, built_in[], until?, app {sha, live, packages, missing[] {id?, name, by?}}?, problem?}`; `app` is null while Sokmo has not read the app). `PUT /sites/{site}/php-extensions` takes `{add[]?, remove[]?, minutes?}`; `php.choices[].lacks[]?` and `php.change.extensions? {added[], removed[]}` belong to it |
| `Sites/Protection` | GET /sites/protection?mode=&needs=&page= | `counts {on, watch, off}`, `needs {alerts, to_look_at, ready}` (each `{total, sites[] (at most 3)}`), `sites {rows[] {id, name, domain, mode, server {name, provider}}, page, pages}`, `only?` (`{site {id, name, runtime, favicon_url?}, protection?}` for whoever sees exactly one site). `Sites/Show` has the same `protection?` on its Protection tab: `{mode, since, web_server, watch? {started_at, ends_at, over}, scanners {on, has[], unread}, limits {on, needs?: "real_address"\|"nginx", behind?, sign_in, site}, hours[] {at, through?, wordpress?, secret_files?, database_tools?, sign_in?, site?}, counted_at?, allowed[], alert?}`. Addresses of visitors come only from `GET /sites/{site}/protection/seen?zone=`, and are not saved |
| `Sites/Environment` | GET /sites/{site}/environment | `site`, `keys[] {key, masked}` (values never sent) |
| `Deployments/Index` | GET /deployments?site=&result=&cursor= | `active[]` (running, then waiting; first page only), `failed_builds[]` (as on `Sites/Show`; first page only, without a filter or with `failed`), `deployments[]` (finished, newest first): `{id, site {id, name, domain, branch, runtime, favicon_url?}, sha, message, trigger, actor, status, restored_healthy?, serving, started_at?, duration_ms?, created_at}`, `newer_page?`, `older_page?`, `filters {site?, result?}` |
| `Deployments/Show` | GET /deployments/{deployment} | `deployment`, `site`, `steps[]`, `log[] {t, msg, kind: "info"|"warn"|"err"|"ok"}`, `cause?`, `newest`, for a deploy that went live `changes` (`{source, commits[] {sha, title, author}, total, files {total, app, pages, tests, database, more}?, keys[] {name, what, by, agent, at}, more_keys, php[] {what, by, at}, migrations {names[], count}, compare_url?, before {sha, message, deployment?, live_ms?}?, live, live_from, live_until?, next {id, sha, message}?, health {verdict, before, now}?}`; `source` is `listed` or why there is no list of commits; names of keys, never a value; a page view never asks GitHub), for the newest deploy when it failed and for the one that is live `rollback_sha?`, and for a failed one `env_keys[]` (names only). `GET /sites/{site}/rollback` answers what a rollback takes away and what stays: `{commits?, titles[], deploys, migrations {names[], count}, keys[], more_keys, php[]}` or null |
| `Connections/Index` | GET /connections | `github? {registered, installed}`, `storage {buckets, untested, failed[] {name, error}}`, `ai {apps, tokens, waiting?, expired?}`, `digitalocean? {connected, problem?}`, `can_manage`; `github` and `digitalocean` only for owners and admins |
| `Agents/Index` | GET /agents | `tokens[] {id, name, scope, last_used_at?, created_at}`, `mcp_url`, `tools[] {name, scope, description}` |
| `Audit/Index` | GET /audit | `entries[] {id, actor_type, actor_name, action, target, result, created_at}` |
| `Error` | errors | `status` |

Site logs, `source` is `web`, `worker` or `scheduler`:

- `GET /sites/{site}/logs?source=&lines=&since=`: `{lines[] {t, msg}, cursor?, missing}`.
- `GET /sites/{site}/logs/stream?source=&after=`: server-sent events for as long as the page listens. `after` or `Last-Event-ID` is the last entry the page has.
  - `lines`: `{lines[] {t, msg}, skipped, start: "gone"|"behind"|null}`, with the entry's cursor as event ID. `start` means that the page begins again from these lines.
  - `state`: `{state: "opening"|"live"|"silent"|"unreadable"|"missing", waiting, partial}`.
  - `end`: `{reason: "renew"|"access"|"removed"|"agent"|"limit-logs"|"limit-person"}`. Only after `renew` the page opens the next stream by itself; after `access` it asks why.
  - With `probe=1` it answers 204 after the same checks, because an `EventSource` cannot see why a stream did not open.

Form posts: `POST /login`, `POST /logout`, `POST /servers`, `POST /sites`, `POST /sites/{site}/deploy`, `POST /sites/{site}/rollback`, `POST /sites/{site}/environment`, `POST /agents/tokens`, `DELETE /agents/tokens/{token}`.

## Crate interfaces (crate agents own; backend wires later)

- **sokmo-engine** exposes:
  - `ProvisionPlan` (7 steps: connect, packages, sokmo user, SSH keys only, PostgreSQL (15 to 19), firewall, Caddy) and `DeployPlan` (8 steps: download, link shared, migrate, switch current, restart, schedule:interrupt, health check, rollback-if-failed). Both are built from plain structs: `ServerTarget {host, port, user, key_path}` and `SiteTarget {domain, runtime, binary_name, base_dir, port, health_path}`.
  - `WebServer`: the one web server of a server (`caddy` today), with its paths, templates, check, reload unit and tuning. `ServerTarget`, `SiteTemplates`, `ProvisionScripts` and the agent's `SiteSpec` carry it. A `SiteSpec` names it only when it is not Caddy. See [decision 0028](../decisions/0028-web-servers.md).
  - A `Runner` trait: run a remote command over SSH and stream its output lines. `follow` starts a command that goes on; its input stays open and ends with the panel.
  - The database programs of a server: `DatabaseKind` (`postgresql`, `mysql`, `mariadb`) and `DatabaseProgram`. The job `install_database {program, version}` installs one, `sokmo-agent database status` lists them as JSON, `database answers` says as `DatabaseAnswers` whether they take connections, `database start <kind>` starts one and gives a `DatabaseStart`, and `agent::database_restart(kind)` restarts one that waits for it. `version` prints `database_restart_pending=true|false` on a server with MySQL. `php::room::database_fits` says whether one more fits, for the panel and the agent. `RemoteDatabase`, `SiteSpec`, `SiteKeys` and `SiteDatabaseRequest` name the kind only when it is not PostgreSQL, and `mysql` makes the statements for a site. `RemoteDatabase::Open` and `Close {kind, source, address, public}` open a port for a test. See [MySQL on a server](../architecture.md#mysql-on-a-server).
  - `run_deploy(plan, runner, observer) -> DeployOutcome`, where the `observer` callback receives step updates.
- **sokmo-mcp** exposes an `rmcp` server built over a `PanelApi` trait (async methods: list_servers, list_sites, site_status, deploy_log, app_log, deploy_site, rollback_site, restart_daemon), plus `authorize(token_scope, tool) -> bool`. It ships an in-memory `PanelApi` for tests and returns a hyper/tower service that can be mounted at `/mcp`.
- **sokmo-github** exposes webhook signature verification (`X-Hub-Signature-256`), push-event parsing, the GitHub App manifest JSON builder, app JWT creation (RS256), the installation-token exchange (HTTP client behind a trait), and the Actions-artifact download URL lookup.
- **ops** provides the scripts that the engine's provision steps run (`ops/provision/NN-name.sh`, idempotent, Ubuntu 24.04) and the templates (`ops/templates/{site-web.service, site-worker.service, Caddyfile.site, cron.scheduler}`, with `{{placeholders}}` the engine fills).
