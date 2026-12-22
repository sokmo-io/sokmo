# Plan: security, operations and UX after the first real-server test

> Draft, 2026-12-20. Built from four reviews of commit `aaaf8dd`: a code audit, a competitor study (Forge, Ploi, RunCloud, ServerPilot, Coolify, CloudPanel, Laravel Cloud), an independent Codex code review, and a Codex competitor study with web search. Where the reviews disagree, the decision is noted.

## Principles

Every item below is judged three ways, and ships only when it passes all three.

1. **Safe by default.** The default needs no setup and is the secure choice. Anything less safe is an explicit opt-in with a plain warning.
2. **A beginner can do it.** No Linux knowledge needed: guided steps, plain words, a clear result ("Root login is off ✓"). Advanced settings sit behind "Advanced".
3. **An agent can do it.** Every action in the panel is also an MCP tool, with a clear name, the right token scope, and a confirmation step for anything destructive (`confirm: true` plus a summary of what will happen).

Priorities: **P0** before anyone runs Sokmo in production, **P1** soon after, **P2** later.

## UX and flows (runs alongside every phase)

Security work must not make Sokmo harder to use. Each phase also gets these, and a UX review on a real droplet before it ships.

| Area | Improvement |
|---|---|
| First run | A setup wizard: connect a provider or bring a server, add it, create a site from a repository or a starter, and deploy. A checklist on the overview shows what is left ("Add a backup destination", "Download your recovery kit", "Turn on 2FA"). |
| Next steps everywhere | Server and site pages end each state with one clear next action, instead of a list of everything possible. Example: a new site says "Push to main or press Deploy now", a site without backups says "Set up backups". |
| Plain words | Every status, error and confirmation says what happened, why, and what to do, without Linux terms. Technical detail sits behind "Details". |
| Long tasks | Provisioning, deploys, backups, restores and upgrades share one progress pattern: steps, time so far, live log on demand, and a clear success or failure screen with the fix. |
| Safety without friction | Destructive actions name exactly what goes and offer the safe path first ("Back up and delete"). Reversible actions are undoable for a few seconds instead of asking first. |
| Agents | Every page shows the matching MCP prompt ("Ask your agent: deploy shop.example.com"), and the Agents page lists what agents may do with each token. |
| Mobile | Status, deploys, rollback and restart work well on a phone. |

## Performance (runs alongside every phase)

Sokmo is written in Rust, so it should feel instant and stay light on small servers. Every feature ships with a budget and a test that guards it.

- **Budgets:**
  - Panel pages under 100 ms p95 on the server, and the first screen under 1 s on a phone.
  - The panel process under 80 MB of memory when idle.
  - A deploy's overhead, outside the app's own build and migrations, under 10 s.
- **Database:**
  - Each page runs a fixed number of queries whatever the row count (extend the existing 3-row vs 30-row test to every page).
  - Indexes for every filter and sort on the tables that grow: audit logs, health checks, server metrics, deployment steps, deliveries.
  - Pruning jobs, so those tables stay small.
- **SSH:** reuse one multiplexed connection per server (OpenSSH `ControlMaster`) for metrics, unit states and deploy steps, instead of a new handshake for each command. Collect metrics from many servers in parallel, with a cap.
- **Live updates:** replace 2–3 s polling with server-sent events or a WebSocket, so open pages update at once and idle pages cost nothing.
- **GitHub:** cache installation tokens until shortly before they expire. Look up artifacts once per release.
- **Deploys:**
  - Parallel downloads (done).
  - Extract while downloading where the format allows.
  - Skip unchanged releases.
- **Frontend:** split code by page, keep the main bundle under a set size, check it in CI, and lazy-load heavy parts (charts, terminal, file editor).
- **Release binary:** LTO and `codegen-units = 1`. Strip symbols, and watch the size in CI.
- **Measure, then optimize:** a small benchmark suite (page render, deploy plan, metrics round) runs in CI and fails on a large regression.

## Phase 0: quick safety fixes (P0, small)

| # | Problem | Fix |
|---|---|---|
| 0.1 | Two sites on one server can get the same database name: `1.example.com` and `s-1.example.com` both become `s_1_example_com`, and the second setup resets the first role's password (`src/services/commands.rs:60`). | Name databases and roles from the site's immutable ID (`site_<id>`). Refuse to adopt a role or database that exists but is not recorded for this site. |
| 0.2 | Caddy's admin API listens on `localhost:2019`, so any app on the server can rewrite every site's routing (`ops/provision/07-caddy.sh`). | Serve the admin API on a Unix socket only root can use (`admin unix//run/caddy/admin.sock`), reload through `systemctl reload caddy`. |
| 0.3 | Deploys by commit or "latest build" pick an artifact by name without the checks webhooks make (`src/services/github.rs`). | Require the artifact's run to be from this repository, the Sokmo build workflow, a `push` on the site's branch, concluded `success`, with `head_sha` equal to the release SHA. Check the artifact digest when GitHub gives one. |
| 0.4 | A panel worker killed mid-deploy leaves the deployment `running` forever, blocking every later deploy. | Reconcile on worker start and every minute: a deployment running longer than its timeout is marked failed with a reason, and the site is unlocked. |
| 0.5 | Workers get 150 s to stop but restart commands time out after 120 s, so a normal drain can fail a deploy and trigger a rollback. | Derive the restart timeout from the stop grace (grace + 30 s). |
| 0.6 | App users are in `systemd-journal`, so apps can read every service's logs. | Drop the group. The panel reads journals through its management account. |
| 0.7 | PostgreSQL only warns when it listens beyond localhost. | Fail provisioning unless it listens on localhost (or the private network in the two-server mode), and write `pg_hba.conf` rules with `scram-sha-256` only. |
| 0.8 | 2FA is optional. | Require it for owners and admins, with a gentle first-login setup and recovery codes. |

## Phase 1: isolation and least privilege (P0)

**Decision on root.** Both Codex reviews agree that a management user with unrestricted sudo is still root. One review rates replacing root as P0, the other as P1. We do it in this phase, but properly: narrow privileges, not a renamed root.

### 1.1 One Unix user per site

- Each site runs as `site_<id>`: web, workers, scheduler, migrations and its files under `/home/site_<id>`, mode `750`.
- Caddy reads only `public/` through a shared group.
- Sites cannot read each other's `.env`, storage or logs.
- The panel never shares a user with sites. On a server that hosts the panel, sites are refused or run under their own users like anywhere else. The docs recommend the panel on its own small server.
- Per-unit limits on every unit: `MemoryMax`, `TasksMax` and `CPUQuota`, with defaults from the server size. Plus `ProtectHome=tmpfs` with the site's own directory bound back in.
- **Done (20 Dec 2026):** `site_<id>` users (same name as the site's database), homes at mode 750, units with `ProtectHome=tmpfs` and the site directory bound back read-only (storage read-write), `MemoryMax=75%` and `TasksMax=512`. Not done, on purpose: `CPUQuota` (a hard cap slows a site even on an idle server; systemd already shares CPU equally between units) and the Caddy group (Caddy only proxies, it reads no site files; this returns with PHP). Per-size defaults and a per-site setting come with the site settings work.

### 1.2 No permanent root SSH

**Stage 1 implemented and checked on an Ubuntu 24.04 droplet (20 Dec 2026):** the switch, a deploy, logs and restarts through the agent work; sudo refuses root, postgres, other users, other shells, `-E` and sudoedit; the agent refuses a taken domain or port, port 22, panel names, a changed identity, unknown fields and path tricks. Still to test: a fresh provision ending in the switch, an interrupted switch, and Caddy recovery. Root SSH stays enabled. New servers enroll at the end of provisioning. Owners and admins can use **Switch to the Sokmo agent** on existing servers. Until then those servers continue to use root.

| Identity | Used for |
|---|---|
| `root` | Bootstrap and recovery with an independent administrator key. Enrollment retires the panel’s old key from root and `sokmo`. |
| `sokmo` | Per-server SSH key with `restrict`, health checks, the fixed root program sokmo-agent, and dash as a member of `sokmo-sites`. |
| `site_<id>` | One site’s files, environment, releases and processes. The primary group stays private. |
| Developer accounts | Named people with their own keys, limited to the sites they are given, no sudo by default. |

The panel checks the pinned host key, agent protocol and every site registration before switching. The agent validates each operation against a root-owned registry, embeds its templates, and filters logs by UID. Confirm effective sudo and SSH restrictions, imported sites, interrupted enrollment, key retirement, deployment, rollback, file collisions and recovery on disposable Ubuntu 24.04 hosts before release.

**Stage 2 done (20 Dec 2026).** `sokmo-io/apt` builds `sokmo-agent` for amd64 and arm64 by hand-run workflow, signs the indexes with `Sokmo APT Signing Key` (fingerprint `8597670E85292A56A2DAFC9F4B466E8DF9B596A7`, private key only in that repository's secrets and the owner's password manager) and publishes to the R2 bucket behind `apt.sokmo.io` (packages cached 30 days, indexes 5 minutes, $5 budget alert). Servers install the key only after checking that fingerprint, with `signed-by` and an apt pin that allows `sokmo-agent` alone, and unattended-upgrades keeps it current. Checked on the test droplet. Every server keeps the agent current (20 Dec 2026): the package's postinst runs `sokmo-agent configure` (sshd rule, sudoers, key directories) on every upgrade, unattended-upgrades installs new versions daily, and the panel updates any agent server older than `REQUIRED_AGENT` through `sokmo-agent update`, at most hourly, recording it in the diary and on the server page.

Then add an optional **Turn off root login** button. Require a verified independent human administrator key and sudo access. Keep the original session open, schedule rollback, validate `sshd -t` and effective `sshd -T -C` settings, reload, then reconnect independently before cancelling rollback. Explain provider rescue requirements. Removing a server should revoke the agent key.

### 1.3 Developer SSH keys

- Each user can add their public keys in their profile.
- An owner grants a key access to a server or a site, which creates a developer account (or adds the key to the site user) and logs it in the audit log.
- Revoking a key removes it from every server.
- **Done (20 Dec 2026), for sites:** people add keys in Settings → SSH keys (parsed and fingerprinted; options, extra lines, DSA and RSA under 3072 bits refused). Owners and admins grant a team member's key on a site's SSH access card; the agent (`site keys`) writes it to a root-owned file that sshd reads for `sokmo-sites` members (`Match Group sokmo-sites`), so a site cannot add keys for itself, and gives the site user a login shell only while it has keys. Revoking, or deleting the key, rewrites the file on every affected server. Needs the server on the Sokmo agent. Server-level developer accounts (outside a site) are not built: no need found yet.

## Phase 2: backups and recovery (P0)

| Part | Default | Details |
|---|---|---|
| Destinations | — | The team's storage connections (see "Storage connections" below). |
| Database | Daily, keep 7 | `pg_dump -Fc` runs on the server and uploads straight to the destination, so data never passes through the panel. Encrypted with `age`; the panel keeps the key. |
| Files | Daily, with the database | `shared/storage` and the server's actual `.env`. |
| Health | — | A log for every run. Alert on failure. Pause after 5 failures in a row and say so. Warn when there is no off-server destination. |
| Restore | — | One click to restore into a new database first ("check it, then switch"), or in place with a backup taken first. A monthly automatic restore test into a scratch database, with the result on the site page. |
| The panel itself | Daily | The panel database to the same destinations. At install time, a "recovery kit" holding `APP_KEY` and the backup key, to download and keep offline. A reminder until it is downloaded. |
| Before risky steps | Always | A backup runs before a PostgreSQL major upgrade, a site deletion and a restore. |
| MCP | — | `backup_now`, `list_backups`, `restore_backup` (admin scope, confirmation). |

Later (P2): point-in-time recovery with WAL archiving through WAL-G or pgBackRest. No VPS panel documents this, so it would set Sokmo apart.

## Storage connections (P0 with backups, P1 for apps)

One place to connect S3-compatible object storage, used for backups and by apps.

**Done (#34):** connect, test, edit and remove on Settings → Storage, and attach from a site's Environment tab. The form takes any endpoint instead of a provider. Not done: creating buckets, the warning about keys that reach every bucket, and the agent tools.

- **Connect once per team**: DigitalOcean Spaces, Cloudflare R2, Backblaze B2, AWS S3, Wasabi or MinIO. The form asks for the provider, region, keys and bucket. "Test connection" writes, reads and deletes a small file, and says plainly what failed (wrong key, no bucket, no permission).
- **Create the bucket** from the panel where the provider's API allows it, private by default.
- **Attach to a site** in one step. Sokmo writes the right `.env` keys (`FILESYSTEM_DISK=s3`, `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_DEFAULT_REGION`, `AWS_BUCKET`, `AWS_ENDPOINT`, `AWS_USE_PATH_STYLE_ENDPOINT`) and offers to restart.
- **Least privilege**: guide the user to a key scoped to one bucket, and warn when a key can reach every bucket.
- **Agents**: `list_storage`, `attach_storage`, `test_storage`.

## Build options (P1)

Today every release is built in GitHub Actions and Sokmo deploys the artifact. That stays the default for Laravel for Rust, but the site settings get a choice:

| Option | Good for | Trade-offs |
|---|---|---|
| **GitHub Actions** (today, the default until Sokmo builds) | Rust apps, any server size | Needs the workflow file and a GitHub App. Builds do not touch the live server. Free minutes run out on private repositories. |
| **On the server** | Laravel for Go and PHP (quick, light builds), people without CI | Sokmo clones the repository with a deploy key and builds in a separate directory under `nice`/`ionice`, with caches kept between builds. A Rust release build needs 2–4 GB of memory and many minutes on a small droplet, so Sokmo warns, or refuses below a memory threshold, and suggests GitHub Actions or a build server. |
| **Any CI** | Teams on GitLab CI, Bitbucket Pipelines, CircleCI, Buildkite or Jenkins | The CI builds the same `release.tar.gz` and hands it to Sokmo with a site-scoped deploy token: `sokmo deploy --site shop.example.com release.tar.gz` (a small CLI), or one `curl` to a deploy endpoint that accepts an upload or an HTTPS URL plus a SHA-256 checksum. Sokmo checks the token, the checksum and the commit, then deploys as usual. Sokmo ships copy-paste templates for each CI. |
| **On a build server** | Several sites, or a small production server | A separate server with the build role builds and ships the artifact to the app servers over the private network. Production servers never spend CPU on builds. |

**The Laravel Cloud experience as the goal.** On Laravel Cloud you connect a repository and it builds by itself: no workflow file, no CI setup. Sokmo can offer the same:

- **Self-hosted:** the build server role (or the panel's own server, for small setups) *is* the builder. The user connects a repository, Sokmo detects the runtime, uses build commands it knows for Laravel for Rust, Go and PHP (editable under "Advanced"), and builds on push through the GitHub App webhook. No YAML in the user's repository.
- **Sokmo Cloud (paid):** managed builders run by us, so even the build server goes away. This is a strong reason to pay for Sokmo Cloud.
- GitHub Actions and any CI remain for teams who already have pipelines.

Notes:

- Every option produces the same release layout, so download, switch, health check and rollback stay one code path.
- Builds on a server run as the site's user, never as root, and get a memory limit so a build cannot take the live site down.
- **Git providers beyond GitHub** (P1): GitLab (gitlab.com and self-managed), Bitbucket (Cloud and Data Center), Gitea and Forgejo (self-hosted), and any plain git URL with a deploy key. Each provider gets a connection (OAuth app or access token, plus the instance URL for self-hosted ones), webhooks for pushes, and a per-repository deploy key that Sokmo creates and removes. Builds come from Sokmo's builders, the provider's own CI (GitLab CI, Bitbucket Pipelines, Gitea or Forgejo Actions, all through the "Any CI" path), or the server.
- For beginners, the site form picks the recommended option for the runtime and explains it in one line. For agents, the MCP tool is `deploy_site` with `build: "github" | "ci" | "server" | "build_server"`.

## Test and preview addresses (P1)

Sokmo owns **sokmo.app** (bought 20 Dec 2026, Cloudflare Registrar) for addresses Sokmo hands out, kept apart from sokmo.io so an app's cookies can never reach the project's own site.

- **Test address for every site:** a new site gets `<site>-<id>.sokmo.app` (wildcard DNS to its server) so it can be tried before the user points a real domain at it. `.app` is on the HSTS preload list, so these are HTTPS only; Caddy already issues certificates.
- **Preview deploys:** each pull request or branch can deploy to `pr-<n>-<site>.sokmo.app` and is removed when the pull request closes.
- **Public Suffix List:** submit sokmo.app before the first user address goes live, so browsers treat every subdomain as its own site (no shared cookies between users' apps).
- **Self-hosted panels** do not depend on our domain: they can set their own wildcard domain, or use none.
- How Sokmo creates the DNS records (a Cloudflare API token for sokmo.app on Sokmo Cloud, the user's own DNS provider for self-hosted) is decided when this is built.

## Phase 3: everyday operations (P1)

Each item comes with its UI and its MCP tools.

**Database tab**

- Connection details.
- "Copy SSH tunnel command" and "Open in TablePlus" links, using the developer's own key.
- Create extra users (read-only or full), rotate passwords, show each password once.
- Port 5432 is never public in the one-server mode.

**Environment editor**

- Bulk paste or import of `.env` with a preview of added, changed and removed keys. Existing secret values are never shown back.
- **Save and restart** as one job, with pending, applied and failed states.
- Re-authentication before changing `APP_KEY`, `DATABASE_URL` or turning `APP_DEBUG` on.
- A row lock against lost updates, plus size and key limits.
- Sync the server-generated `APP_KEY` back into the panel right after the first deploy.

**Queue workers**

- Worker groups: queue list, connection, processes (0 to N), sleep, memory limit and stop grace.
- A preview of the exact command each group runs.
- Status and logs per instance, crash-loop detection, and a failed-jobs view.

**Scheduler and cron**

- Implemented systemd scheduler timers and sandboxed oneshots on 20 Dec 2026.
- A heartbeat: last run, exit code, duration, and an alert when runs are missed.
- Custom jobs: a preset or custom schedule, "Run now", a timeout, overlap prevention and a history.

**Firewall**

- Rules UI: port, protocol, and allowed IPs or CIDRs, covering IPv4 and IPv6.
- The panel's own IP is always kept.
- Lockout protection: a rule that would cut the panel off rolls itself back after 60 s unless confirmed.
- A fail2ban list of current bans with unban.
- An option to allow SSH only from listed IPs.

**Logs**

- Web, worker, scheduler and Caddy access logs, with search and a live tail.

**Web terminal**

- In the browser (xterm.js over a WebSocket through the panel).
- Logs in as the site user by default. Root is for owners only and asks for 2FA.
- Every session is audited, with an idle timeout and optional session recording.

**File editor**

- Browse and edit `shared/storage` and `.env`, upload and download.
- Release files are read-only, with a "change it in git and deploy" note, since releases are rebuilt on every deploy.
- Every change is audited.

**Site deletion**

- Choose whether to keep or drop the database.
- A backup is taken first.
- Units, Caddy block, scheduler timer and files are removed.

**PostgreSQL major upgrade**

A button that applies what the 17 to 18 test taught us:

- Back up first.
- Clean locale.
- Drop the empty new cluster.
- Stop web, workers and the scheduler.
- Run `pg_upgradecluster`.
- Recover automatically if it fails (stop the stray postmaster, start the old cluster under systemd).
- Keep the old cluster until the user removes it.

**Monitoring**

- Alerts for memory, load, worker crash loops, failed deploys and missing metrics.
- An external check of the panel itself.

**MCP**

- Tokens that expire, can be limited to chosen sites, and are re-checked against team membership.
- A rate limit per token.
- Tools for every item in this phase.

## Notifications (P1)

Sokmo already sends to email, Slack, Discord, Telegram and webhooks (`src/http/handlers/notification_channels.rs`).

**WhatsApp**

Many owners in Malaysia and Southeast Asia live in WhatsApp, so it gets added. Two routes:

- **WhatsApp Business Cloud API (Meta):** no per-message reseller fee. It needs a Meta business account, a phone number and approved message templates, because messages outside a 24-hour reply window must use templates. Sokmo ships the templates (site down, site back up, deploy failed, rolled back, disk low, backup failed) and a guided setup.
- **Twilio or another provider:** simpler setup, paid per message.

Either way, the channel form tests the connection by sending a real message.

**Better routing for every channel**

- **Choose events per channel.** For example, WhatsApp only for "site down" and "backup failed", Slack for everything.
- **Severity, quiet hours and a daily digest**, so people are not woken for a successful deploy.
- **Escalation:** if "site down" lasts 10 minutes, also notify the next channel or person.
- **One-tap actions** where the channel allows: links to the deploy log, and "Roll back" or "Restart" through a signed, expiring link that still asks for a panel login.
- **Delivery history and retries**, already partly there. Show failures on the channel's card.
- **Agents:** `list_channels`, `add_channel`, `send_test`. Agents can also be a channel: a webhook to the user's agent runtime.

## Phase 4: topologies and extensions (P2)

- **Database on its own server.** Server roles: App, Database, or All-in-one (the default).
  - On a database server, PostgreSQL listens on the private (VPC) address only, `pg_hba.conf` and the firewall allow just the linked app servers' private IPs, and a site picks which database server it uses.
  - Managed databases, such as DigitalOcean Managed PostgreSQL, come later.
- **Redis/Valkey** as a private, password-protected service with a memory limit.
- **One-click installs**
  - The panel installer, with release attestation verified before anything runs as root.
  - A DigitalOcean Marketplace 1-Click image.
  - Starter apps: create a repository, build workflow and site in one go.
  - Services from a small catalogue.
- **Docker**, as an option next to systemd. It covers app containers (image, Dockerfile or compose) and services. Docker publishes ports past ufw, so Sokmo must manage the `DOCKER-USER` chain. "No Docker needed" stays the default.
- **Laravel PHP**, as already on the roadmap for v0.2.
- **MySQL and MariaDB** as a per-server database choice next to PostgreSQL: the same per-site databases and users, backups, tunnel instructions and upgrade path. Laravel PHP apps often expect it.
- **A Sokmo proxy built on Pingora** (long term, research first). A Rust reverse proxy in the Sokmo family could replace Caddy one day, with routing from the panel's own data, automatic TLS, HTTP/3, per-site rate limits and metrics. It is a large piece of work (TLS, ACME, HTTP/3 and logging written ourselves), so it starts as a prototype in its own repository once the basics above are stable, and Caddy stays until it is proven better on a real droplet.
- **Nginx as an option.** Caddy stays the default for its automatic HTTPS, HTTP/3 and simple, API-driven config (decided 2026-12-20, after comparing Nginx, Traefik and Pingora). Nginx becomes a per-server choice for people who know it or need it, with certbot (or acme.sh) and a renewal timer that Sokmo manages, and the same site template features. A benchmark on a real droplet decides whether it is worth recommending for any case.

## Project structure

- **Done (20 Dec 2026):** the repositories live in the GitHub organization `sokmo-io`.
- Repositories for the parts Sokmo builds itself, with plain names:
  - `sokmo-io/sokmo`: the panel, the engine, the agent and the MCP server (private until release).
  - `sokmo-io/apt`: public; builds, signs and publishes the `.deb` packages (the agent first) to `apt.sokmo.io`. Public, so servers download without a token and its Actions minutes are free.
  - `sokmo-io/proxy`: the Pingora web server (Phase 4), when work on it starts.
  - `sokmo-io/sokmo-hello`: the test app.
- Split reusable parts into their own crates and repositories when another project needs them, not before. Candidates are the deploy and provision engine, the GitHub App client, the MCP server and the future proxy. Until then they stay in this workspace, where changes are cheap.

## Order of work

UX and flows apply to every step below.

1. Phase 0, item by item, each with tests and a check on a real droplet.
2. Storage connections and Phase 2 backups, because everything after it (site deletion, upgrades, restores) leans on it.
3. Phase 1 isolation and least privilege, including the "Upgrade security" path for existing servers.
4. Phase 3, in this order: database tab, env editor, site deletion, logs, queues, scheduler, firewall, SSH keys, PostgreSQL upgrade, web terminal, file editor.
5. Phase 4.

Each step is tested on a fresh droplet as well as by the test suite, as in the first real-server test.

## Server tuning (20 Dec 2026)

Implemented in agent 0.5.0, pending fresh Ubuntu and in-place upgrade verification. Protocol 1 stays compatible. Postinst and panel retries reconcile server settings and registered site files. Running apps adopt service changes at the next deploy or restart.

- **P0-1** Web, worker and scheduler pools are 10, 2 and 2. The [role connection limit](https://www.postgresql.org/docs/current/sql-createrole.html) is 31. The Laravel for Rust and Go database guides describe the environment variable. Keep cluster headroom when adding sites.
- **P0-2 and P0-3** A shared slice reserves database and OS memory. Individual services keep a 75% cap, start reclaim at 70%, prefer app processes for OOM and block the metadata address. See [systemd resource control](https://www.freedesktop.org/software/systemd/man/latest/systemd.resource-control.html) and [PostgreSQL memory overcommit](https://www.postgresql.org/docs/current/kernel-resources.html#LINUX-MEMORY-OVERCOMMIT).
- **P0-4** PUBLIC database access was already revoked.
- **P1-1** The agent sizes memory, connections and WAL, sets SSD costs, timeouts, diagnostics, pg_stat_statements and JIT off. Only PostgreSQL 17 gets the concurrency override. A validated reload leaves startup settings pending for an audited operator restart. See [resources](https://www.postgresql.org/docs/current/runtime-config-resource.html), [planner](https://www.postgresql.org/docs/current/runtime-config-query.html), [logging](https://www.postgresql.org/docs/current/runtime-config-logging.html), [statistics](https://www.postgresql.org/docs/current/pgstatstatements.html) and [PostgreSQL 18 changes](https://www.postgresql.org/docs/18/release-18.html).
- **P1-2** Deferred [PgBouncer](https://www.pgbouncer.org/features.html). Rust and Go already pool connections.
- **P1-3** Automatic needrestart excludes site services and PostgreSQL. See [Ubuntu 24.04 release notes](https://documentation.ubuntu.com/release-notes/24.04/#services-restart-on-unattended-upgrade).
- **P1-4 and P1-5** A [timer](https://www.freedesktop.org/software/systemd/man/latest/systemd.timer.html) replaces site cron. Its oneshot shares worker hardening, file limits, weights and syscall restrictions. Web and workers get progressive restart delays. See [Ubuntu systemd.exec](https://manpages.ubuntu.com/manpages/noble/man5/systemd.exec.5.html), [systemd.service](https://www.freedesktop.org/software/systemd/man/latest/systemd.service.html) and [Go file limits](https://go.dev/doc/go1.19).
- **P1-6** Fill missing swap with 1 GiB on 2 GiB servers and 2 GiB elsewhere. Keep existing swap and set swappiness to 10. See [In defence of swap](https://chrisdown.name/2018/01/02/in-defence-of-swap.html).
- **P1-7** Bound Caddy drain, header and idle times while retaining the admin socket and ACME address. See [Caddy global options](https://caddyserver.com/docs/caddyfile/options) and [Let’s Encrypt OCSP retirement](https://letsencrypt.org/2024/12/05/ending-ocsp/).
- **P1-8** SSH limits login attempts and grace time, disables X11 and agent forwarding and checks idle connections. Keep TCP tunnels, developer logins and fail2ban. [Per-source penalties arrived in OpenSSH 9.8](https://www.openssh.com/txt/release-9.8).
- **P1-9** Keep journal size caps and stop forwarding a second copy to syslog. The Ubuntu droplet had both rsyslog and forwarding enabled.
- **P1-10** Owners and admins can enable audited unattended reboots at 03:30 server time. Default off. Ubuntu may request a reboot for packages besides the kernel. [Livepatch](https://ubuntu.com/security/livepatch) remains optional.
