# Open-source competitors: Coolify, Dokploy, CapRover, Dokku, Kamal

> Research, 2026-12-19. Each project's official site, docs and GitHub repo were fetched on this date (star counts and releases from `gh api`). Facts marked *unverified* could not be confirmed from an official page. Sokmo's column is from `docs/prd/sokmo-v0.1.md`, `docs/roadmap.md`, `docs/mcp.md`, `docs/build/CONTRACT.md`, `src/routes/`, `src/console/` and `resources/js/pages/` as they are today.

## Versions seen

| Project | Latest release (date) | Stars | License | Shape |
|---|---|---|---|---|
| Coolify | v4.7.13 (2026-12-19); v4.8.0-rc.2 pre-release | 68,456 | Apache-2.0 | Web panel, Docker + Traefik/Caddy, Laravel PHP |
| Dokploy | v0.31.13 (2026-12-19) | 39,129 | Apache-2.0 **plus a proprietary `/proprietary` folder** (Enterprise features) | Web panel, Docker Swarm + Traefik |
| Dokku | v0.38.34 (2026-10-30) | 32,283 | MIT (Dokku Pro is paid) | CLI over SSH, Heroku-style, Docker |
| CapRover | v1.17.0 (2026-12-12) | 15,216 | Apache-2.0 (CapRover Pro is paid) | Web panel, Docker Swarm + nginx |
| Kamal | v2.13.0 (2026-12-18) | 14,818 | MIT | Ruby CLI, Docker + kamal-proxy, no server-side panel |
| **Sokmo** | v0.1 in progress, unpublished | n/a | MIT, no CLA (decision 0013) | Web panel + MCP, systemd + Caddy + PostgreSQL, no Docker |

## Feature matrix

Legend: **yes** = built in and free · **paid** = paid tier only · **diy** = possible but you wire it yourself · **no** = not offered · *planned vN* = on Sokmo's roadmap.

### Servers, deploys, runtime

| | Coolify | Dokploy | CapRover | Dokku | Kamal | Sokmo today |
|---|---|---|---|---|---|---|
| Add server | SSH (root/sudo), localhost, Cloudflare Tunnel | SSH key + "Setup Server" + validate | Install script on an existing host | `bootstrap.sh` on an existing host | List of IPs; `kamal server bootstrap` | By IP, root key, 7 resumable steps |
| Create cloud VMs | yes (Hetzner, DO, Vultr, Hostinger) | Cloud plan only | DO marketplace image | no | no | *planned v0.2* (DigitalOcean) |
| OS support | Most Linux families, amd64/arm64 | Ubuntu, Debian, Fedora, CentOS | Ubuntu 24.04 guide | Ubuntu/Debian | Ubuntu | Ubuntu 24.04 only |
| Hardening on provision | Host-key pinning, OS patching page, no firewall | Security checks (UFW, fail2ban, ports) advisory only | no | no | no | `sokmo` user, SSH keys only, `ufw` 22/80/443 |
| Sources | GitHub/GitLab/Gitea apps, public git, deploy keys, image | GitHub, GitLab, Bitbucket, Gitea, git, image, upload | CLI tarball, git webhook, image, Dockerfile | git push, image, tarball | Local/remote Docker build | GitHub Actions artifact via GitHub App |
| Build | Nixpacks, Railpack, Dockerfile, Compose, static | Dockerfile, Railpack, Nixpacks, Heroku/Paketo buildpacks, static | captain-definition, Dockerfile | herokuish, CNB, Dockerfile, Nixpacks, Railpack | Dockerfile (buildx) | CI only, never on the server (decision 0005) |
| Zero-downtime | yes for single apps with a health check; not Compose/mapped ports | diy (Swarm health check + start-first) | diy (Swarm override JSON) | yes (`app.json` checks, 60s retire) | yes (kamal-proxy `/up`) | Not true zero-downtime: symlink switch + unit restart |
| Auto-rollback on failed check | Failed build keeps old app | diy (Swarm `FailureAction`) | diy | yes (old containers keep serving) | yes (proxy only switches on healthy) | **yes, default**: `/up` within 30 s or symlink reverts |
| Manual rollback | yes (kept images, registry for more) | yes (needs registry) | yes (deployment history) | diy (redeploy old commit) | `kamal rollback` | yes, last 5 releases on disk |
| Preview deploys per PR | yes, with PR comment | yes (GitHub apps only, 3 per app) | no | via GitHub Action | no (destinations only) | *planned v0.3* |
| Deploy queue / cancel | yes | yes, concurrency 1–100, cancel | *unverified* | deploy lock | `kamal lock` | Workflows; no explicit cancel |
| Workers / processes | Supervisor inside the container | Separate app/service | Replicas per app | Procfile `ps:scale` | Roles (`workers`) | One `queue:work` unit per site |
| Logs | Live runtime + deploy, drains (Axiom, New Relic) | Live, Vector shipping to ~9 targets | Build + app logs | `dokku logs`, Vector | `kamal app logs` | Deploy step logs; last 200 journal lines |
| Web terminal | yes (servers + containers) | yes (servers + containers) | no | `dokku enter` (SSH) | `kamal app exec` | no |
| Cron / scheduled tasks | yes, per container, history | yes, 4 types, history | no | `app.json` cron, concurrency policy | diy (cron role) | `schedule:run` cron per site (Laravel scheduler) |

### Data, edge, config

| | Coolify | Dokploy | CapRover | Dokku | Kamal | Sokmo today |
|---|---|---|---|---|---|---|
| Databases | Postgres, MySQL, MariaDB, Mongo, Redis, Dragonfly, KeyDB, ClickHouse, SQLite | Postgres, MySQL, MariaDB, Mongo, Redis, libSQL | One-click apps | Official plugins (Postgres etc.) | Accessories | PostgreSQL per site, `DATABASE_URL` written |
| Scheduled backups | yes: S3, SFTP, FTPS, WebDAV, local; retention by count/days/GB | yes: S3-compatible, retention, encryption, volumes | Config tar only, no DB, no S3 | Plugin: S3, cron, GPG | no | *planned v0.2* (`pg_dump` to S3 + restore) |
| Restore from UI | yes | yes | no | CLI import | no | *planned v0.2* |
| Panel self-backup | yes | yes | Config tar | no | n/a | Listed as a Cloud prerequisite only |
| Proxy | Traefik (default) or Caddy | Traefik | nginx (editable template) | nginx, Caddy, Traefik, HAProxy, OpenResty | kamal-proxy | Caddy |
| Auto TLS | Let's Encrypt, DNS challenge, wildcard | Let's Encrypt; wildcard by upload only | Let's Encrypt | Plugin, DNS-01 wildcard | Single server only | Caddy automatic HTTPS |
| Extra domains / redirects | yes, basic auth, middlewares | yes, redirects, headers | yes, 301/302 | yes | `hosts` list | One domain per site |
| Env vars | Build/runtime, shared at 4 levels, locked vars | Project/environment/service levels | Per app | `config:set` | `.kamal/secrets` | `.env` editor, mode 600, values never sent to the browser, encrypted at rest |
| External secret managers | Doppler, Infisical, Vault | Vault/OpenBao, Infisical, AWS SM + SSM, Doppler, Azure KV, Scaleway, Phase | no | no | 1Password, LastPass, Bitwarden (+SM), AWS SM, Doppler, GCP SM, Passbolt | no |

### Ops, people, agents, business

| | Coolify | Dokploy | CapRover | Dokku | Kamal | Sokmo today |
|---|---|---|---|---|---|---|
| Metrics | Sentinel: CPU, mem, disk, net, load | Per-service; full server metrics on Cloud | NetData, GoAccess | no | `metrics_port` only | `/up` every minute (pulse of last 60); *metrics planned v0.2* |
| Alert channels | Email (SMTP/Resend), Discord, Telegram, Slack, Mattermost, Pushover, webhook (+Gotify in 4.8 rc) | Slack, Mattermost, Telegram, Discord, Lark, Teams, Email, Resend, Gotify, Ntfy, Pushover, webhook | NetData: SMTP, Slack, Telegram, Pushbullet; Pro: email/webhook | Email on cron failure | no | **none** (Oyen's mood in the UI only) |
| Threshold / uptime alerts | Needs an external tool | CPU/memory thresholds | NetData | no | no | no (`/up` is checked but nobody is told) |
| Teams / roles | Owner/Admin/Member + per-resource grants | Owner/Admin/Member; custom roles **paid** | One password | SSH keys; Pro "team management" | None | Schema has teams + 4 roles; one owner in v0.1, *roles planned v0.3* |
| SSO / OAuth | OIDC, Authentik, Clerk, Zitadel + 7 OAuth providers | **paid** (OIDC/SAML, SCIM) | no | *unverified* | no | no |
| 2FA | TOTP + passkeys | TOTP + passkeys | **paid** (Pro) | SSH keys | n/a | TOTP |
| Audit log | yes, 90 days, UI/API/MCP/webhook | **paid** | no | no | `kamal audit` | yes, every UI and MCP change |
| REST API | yes, scoped tokens, IP allowlist | yes, OpenAPI + TS SDK | Undocumented | Pro only | no | no (MCP only) |
| CLI | yes (Go, multi-instance) | yes | yes (npm) | yes (it is the product) | yes (it is the product) | no |
| MCP | **built in**, ~80 tools, Streamable HTTP, token scopes | Official `@dokploy/mcp` package, all endpoints as tools, secret redaction | Community only | Community only | no | **built in** (`rmcp`), 8 tools in v0.1, 3 scopes, audited, no secrets returned |
| AI assistant | no (MCP only) | yes: BYO model, compose generation, log analysis | no | no | no | no |
| One-click templates | ~300–400 | ~500–800 | ~370 | Plugins, no catalog | no | no (by design) |
| Multi-server / scaling | Many servers, build servers; Swarm deprecated | Swarm cluster, build servers | Swarm | k3s scheduler + KEDA | Multi-host roles | One server per site; *LB planned v0.3* |
| Security record | 79 GitHub advisories (23 critical), several on 2026-12-01 | *unverified* | *unverified* | Small surface (SSH) | Small surface | New; holds root keys for every server (PRD risk) |
| Hosted offer | Cloud $5/mo for 2 servers, +$3/server | Connect $4.50/server; Cloud $19.99–159.99 with server | Pro subscription (price *unverified*) | Pro $849 lifetime | none | Sokmo Cloud after v0.2, per server, no paid-only features |

## What each does best

- **Coolify**: the widest free panel. Six build packs, four git providers, ~400 templates, previews with PR comments, backups to five kinds of storage, fine-grained roles and many SSO options, all without a paywall. Its built-in MCP server (~80 tools, Laravel `laravel/mcp`, token-scoped, audited) is the closest thing to what Sokmo wants to be for agents. Weak spots: security advisories, Compose apps get no zero-downtime, no threshold or uptime alerts, workers run under Supervisor inside the app container.
- **Dokploy**: Swarm clusters, build servers and remote servers as first-class free features, the most notification channels (12), eight external secret managers, and the most complete agent tooling (API + SDK + CLI + MCP + an AI assistant). Weak spots: zero-downtime and auto-rollback need hand-written Swarm JSON, and SSO, custom roles and the audit log are paid and not open source.
- **CapRover**: the friendliest UI for "click an app, get it running" on a Swarm, with per-app nginx editing and image rollback without a registry. Weak spots: one admin password, 2FA paid, backups skip databases and volumes, undocumented API.
- **Dokku**: Heroku compatibility done right (git push, buildpacks, Procfile, `app.json` health checks and cron), mature Postgres plugin with S3 + GPG backups, a small issue backlog and a path to k3s with autoscaling. Weak spots: no UI or API without the paid Pro, no monitoring, no first-class rollback.
- **Kamal**: the smallest moving parts. Zero-downtime via kamal-proxy, `kamal rollback`, roles for workers, the best secret-manager adapters, and nothing to secure on the server besides the proxy. Weak spots: no UI, backups, monitoring, cron or alerts; auto TLS on one server only.

## Where Sokmo already differs

- **It knows the Laravel steps.** Migrate, symlink switch, `queue:restart`, `schedule:interrupt`, shared `storage/`, `schedule:run` cron, `APP_KEY` generation. Every competitor leaves this to the user (Coolify's Laravel guide puts Supervisor inside a Nixpacks container).
- **Health check and rollback are the default**, not something you configure. Dokploy and CapRover need hand-written Swarm JSON for this.
- **No Docker.** It fits a 1 GB droplet next to the app; Coolify and Dokploy ask for 2 GB just for the panel. Servers keep running from plain files when the panel is down.
- **Agent access with guardrails**: three token scopes, every call audited, and no tool returns secrets. Coolify matches this; Dokploy's audit log is paid.
- **Nothing paid-only**: 2FA, audit log and (later) roles are free. CapRover charges for 2FA, Dokploy charges for audit logs, roles and SSO.
- **The Oyen UI.** No competitor has a mascot-led interface. Every panel above looks like a standard admin dashboard.

## Gap list for Sokmo

Size: **S** = a day or two, **M** = about a week, **L** = several weeks. Order inside each group is priority order.

### Must-have for v0.1 (needed for goal G5: two apps for four weeks without manual SSH fixes)

| # | Gap | Size | Why |
|---|---|---|---|
| 1 | **Alerts when `/up` fails or a deploy fails/rolls back**: email plus one chat webhook (Telegram, Discord or Slack), with recovery messages | S–M | `/up` is already checked every minute, but nobody is told. Every panel has this; Coolify has 7 channels and Dokploy 12. Without it, downtime is found by users. |
| 2 | **Disk space guard**: check free disk on each health tick, cap journald size at provision, alert under a threshold | S | Releases, logs and PostgreSQL growth fill small droplets. Coolify checks disk and CapRover Pro emails on low disk. A full disk breaks deploys and the database. |
| 3 | **Unattended security upgrades + fail2ban in provisioning** | S | A server that should need no manual SSH for 4 weeks must patch itself. Dokploy and Coolify only advise on this; Sokmo can just do it. |
| 4 | **SSH host-key pinning** (record on first connect, refuse on change) | S | The panel holds root keys for every server (PRD risk). Coolify added this; it stops a spoofed IP from receiving secrets. |
| 5 | **Deploy lock and cancel**: one deploy per site at a time, a cancel button for a stuck one | S | A push and a manual or MCP deploy can race on the `current` symlink. Dokploy, Coolify and Kamal all serialize deploys. |
| 6 | **Worker count and queue names** per site (e.g. `queue:work --queue=high,default`, N processes) | S | One worker unit is fine for a toy app, not for a real one. Dokku's `ps:scale` and Kamal roles are the bar. |

### v0.2 (first public release)

| # | Gap | Size | Why |
|---|---|---|---|
| 7 | **Backups with restore, retention and encryption**, plus a **backup of the panel itself** | L | Already planned. Coolify and Dokploy set the bar: S3 targets, keep-last-N, restore from the UI, optional encryption, panel self-backup. Without restore, a backup is unproven. |
| 8 | **Server metrics with threshold alerts** (CPU, memory, disk, load) | M | Planned. Reuses gap 1's channels. Dokploy alerts on thresholds; Coolify does not, so this is a chance to beat it. |
| 9 | **Allowlisted command runner** in the UI and MCP (`migrate --force`, `cache:clear`, `tinker` excluded) instead of a full web terminal | M | Coolify and Dokploy ship web terminals; a narrow runner covers most needs with far less risk on a panel that holds root keys. Already planned as `run_command` in MCP. |
| 10 | **More domains per site**: aliases, `www` redirect, Caddy basic auth | S | Every panel has this. Caddy makes it a few lines of template. |
| 11 | **GitHub deployment statuses** (and an optional PR/commit comment) | S | The GitHub App is already installed. Coolify posts PR comments. It tells the author in GitHub whether the push went live. |
| 12 | **REST API sharing the MCP token scopes**, then a small CLI | M | Public users will script Sokmo from CI. Coolify and Dokploy both ship an API, CLI and MCP; the MCP `PanelApi` trait can back all three. |
| 13 | **Panel IP allowlist and rate limit for `/mcp`** | S | Coolify gates its API and MCP behind an allowlist and rate limit. A leaked deploy token should not work from anywhere. |
| 14 | **Redis/Valkey as an optional per-server service** | M | Laravel PHP apps (v0.2) commonly use Redis for queues and cache. Competitors provide it as a one-click database. Check first whether the Rust/Go queue drivers need it. |
| 15 | **Passkeys** in addition to TOTP | M | Coolify and Dokploy offer them free. Lower priority than the items above. |

### Later (v0.3 and after)

| # | Gap | Size | Why |
|---|---|---|---|
| 16 | **Preview environments per PR** | L | Planned v0.3. Coolify does it best (wildcard domain, PR comment, cleanup on close). Needs per-preview databases and env. |
| 17 | **Teams and roles**, with per-site grants like Coolify's Read/Deploy/Write | M | Planned v0.3; the schema is ready (decision 0010). Required before Sokmo Cloud. |
| 18 | **Several servers per site behind a load balancer** | L | Planned v0.3. Kamal's multi-host roles are the closest model without Docker. |
| 19 | **SSO via OIDC (free)** | M | Dokploy charges for SSO; Coolify offers it free. Matters for Cloud teams, not solo users. |
| 20 | **External secret managers** (start with 1Password and Doppler) | M | Kamal and Dokploy show demand; read at deploy time, never stored. |
| 21 | **Log drains** (Better Stack, Axiom, Loki) and longer log search | M | Coolify and Dokploy ship them. The journal is enough until there are several servers. |
| 22 | **Zero-downtime deploys** (start the new binary on a second port, switch Caddy upstream, then stop the old) | M | Kamal and Dokku do true zero-downtime; Sokmo restarts in place. Small apps tolerate a second of restart; public users will ask. |
| 23 | **More OS targets** (Debian 12/13) | S–M | Coolify supports most Linux families. Ubuntu-only is fine until users ask. |
| 24 | **AI log explanation** (send a failed deploy log to the user's own model) | S | Dokploy has it; with MCP, the user's own agent already does this, so it is low priority. |

### Deliberately not doing

| Item | Why not |
|---|---|
| Docker, Compose, Swarm, Kubernetes | Decision 0002. Being Docker-free is the reason Sokmo exists; it keeps servers small and plain. |
| Building on the server (buildpacks, Nixpacks, Dockerfile) | Decision 0005. CI builds the binaries, so servers need no toolchain and deploys stay fast. PHP in v0.2 still needs `composer install`, which is the one exception. |
| One-click app catalog (hundreds of templates) | Non-goal: Sokmo runs Laravel apps only. Supporting services (PostgreSQL, maybe Redis) are enough. |
| MySQL/MariaDB/Mongo | PRD: PostgreSQL only. |
| Non-Laravel apps | PRD non-goal. |
| A full root web terminal | Too much power on a panel that holds every server's root key; the allowlisted runner (gap 9) covers the need. Revisit only with teams and per-role limits. |
| Paid-only features (SSO, audit, roles behind a licence key) | Roadmap: Cloud runs the same code with no paid-only features. This is a deliberate contrast with Dokploy and CapRover Pro. |
