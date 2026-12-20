# Commercial panels compared with Sokmo

> Researched 2026-12-19 from each product's official site, docs, pricing page and changelog (fetched live that day). The docs pages carry no "last updated" date, so "as of 2026-12-19" applies to them. Changelog items are dated. Anything not found in an official source is marked **?** (not verified). Prices are list prices on 2026-12-19, before tax.
>
> Products: Laravel Forge (new, launched 2025-10), Laravel Cloud, Ploi, RunCloud, Cleavr, ServerPilot, Laravel Envoyer. Sokmo is read from `docs/prd/sokmo-v0.1.md`, `docs/roadmap.md`, `docs/mcp.md`, `docs/build/CONTRACT.md`, `src/routes/`, `src/console/`, `ops/` and `resources/js/pages/`.

## 1. What changed this month

Two things break the PRD's "why now" (section 2: "None of them knows the steps above for these binaries"):

- **Laravel Cloud, 2026-12-01:** supports every framework, Laravel for Rust and Laravel for Go included, with health-check-gated zero-downtime deploys and an official MCP server ([changelog](https://laravel.com/cloud/docs/changelog)).
- **Ploi, 2026-12-08, "The Rust and Go update":** Rust and Go became project types next to PHP. Ploi recognises Laravel for Rust/Go from `Cargo.toml`/`go.mod`, fills `APP_KEY` and `APP_URL`, runs `npm ci`, `npm run build` and the migrations, and toggles the queue worker and scheduler with one click. It is available through the API and MCP too ([post](https://ploi.io/news/the-rust-and-go-update)).

Sokmo is still different from both:

- **Laravel Cloud** bills by usage, which is what the PRD is avoiding.
- **Ploi** installs rustup or Go on every server and **builds on the server** (`cargo build --release --locked` / `go build`). Supervisor then restarts the binary. The post mentions no health-checked rollback.
- **Sokmo** builds in CI, ships only the artifact, checks `/up` and rolls back on its own. It is also open source and self-hosted.

The PRD's "why now" and the risk row "Forge or Laravel Cloud adds cheap Rust/Go self-hosting" should be updated. Ploi at €8/month is that risk, today.

## 2. Feature matrix

Key: ✓ yes · ◐ partial or plan-gated · ✗ no · ? not verified · **v0.x** = on Sokmo's roadmap for that version.

### Servers & provisioning

| | Forge | Cloud | Ploi | RunCloud | Cleavr | ServerPilot | Envoyer | Sokmo |
|---|---|---|---|---|---|---|---|---|
| Creates VMs via provider API | ✓ Laravel VPS, DO, Akamai, Vultr, AWS, Hetzner | n/a (managed AWS) | ✓ UpCloud, Hetzner, Scaleway, Hostinger, DO, AWS, Vultr, Linode | ✓ Linode, Vultr, UpCloud, Lightsail, Hetzner, DO | ✓ Vultr, Linode, DO, AWS, Hetzner, UpCloud | ✗ | ✗ | ✗ (DO in **v0.2**) |
| Bring your own server | ✓ Ubuntu 24.04/26.04 | ✗ | ✓ | ✓ | ✓ Ubuntu 22–26.04 | ✓ Ubuntu 20–26.04 | ✓ Ubuntu/FreeBSD | ✓ Ubuntu 24.04 only |
| Server types | app, web, worker, DB, cache, Meilisearch, LB | app + worker clusters | web, LB, DB, Redis/Valkey, worker, storage, search, Docker | ? (one type) | app, DB, LB | one | n/a | one |
| Runtimes | PHP, Node (Next/Nuxt) | PHP, Node, Python, Ruby, Go, Rust, Laravel Rust/Go | PHP 7.0–8.6, Node, **Rust, Go** | PHP, Node (guide), Docker beta | PHP, Node, generic port | PHP, static | PHP | **Laravel Rust, Go**; PHP **v0.2** |
| Server import / migration | Envoyer→Forge (single server) | ✗ | ✓ incl. from Forge | ? | server transfer | ✓ app migration | ✗ | ✗ |

### App deploy

| | Forge | Cloud | Ploi | RunCloud | Cleavr | ServerPilot | Envoyer | Sokmo |
|---|---|---|---|---|---|---|---|---|
| Git providers | GitHub, GitLab (+self-hosted), Bitbucket, custom | GitHub, GitLab, Bitbucket | GitHub, GitLab (+self), Bitbucket, Forgejo/Codeberg, custom | GitHub, GitLab, Bitbucket | GitHub, GitLab (+EE), Bitbucket | ✗ | GitHub, GitLab (+self), Bitbucket | GitHub only (GitHub App) |
| Push-to-deploy | ✓ | ✓ | ✓ | ✓ | ✓ | ✗ | ✓ | ✓ (after CI artifact) |
| Deploy hook URL (curl/CI) | ✓ | ✓ | ✓ Basic+ | ✓ | ✓ | ✗ | ✓ | ✗ |
| Editable deploy script / hooks | ✓ bash script | ✓ build/deploy/post-deploy commands | ✓ | ✓ | ✓ ordered hooks | ✗ | ✓ ordered hooks | ✗ fixed 8 steps |
| Zero-downtime (atomic releases) | ✓ default for new sites, one server | ✓ | ◐ Pro+ | ◐ Business+ | ✓ release dirs (not stated as zero-downtime) | ✗ | ✓ | ◐ atomic symlink, but `systemctl restart` leaves a gap (see gap G1) |
| Rollback | ◐ keeps 4 releases; button **?** | ◐ previous deploy only, dashboard only | ? | ✓ revert (atomic) | ✓ any release | ✗ | ✓ | ✓ any of last 5, **automatic on failed `/up`** |
| Post-deploy health check | ✓ from 3 regions | ✓ startup/readiness/liveness gate | ✓ reachability | ? | ✓ multi-location pings | ✗ | ✓ 3 regions | ✓ `/up` for 30 s, gates rollback |
| Build location | server | Cloud builder | **server** (incl. Rust/Go) | server | server or GitHub Actions (Node) | n/a | server | **CI only** (GitHub Actions artifact) |
| Preview / PR environments | ✗ (free domains for staging) | ✓ per PR, auto-delete, basic auth | ◐ staging sites | ◐ staging 1/10/∞ | ◐ staging sync | ✗ | ✗ | ✗ (**v0.3**) |
| Deploy webhooks out | ✓ (notification webhook) | ✓ signed, 5/env | ✓ | ✓ | ? | ✗ | ✓ | ✗ |
| Multi-server deploy | ✗ (use Envoyer) | ✓ replicas | ◐ clone sites | ✓ atomic to many | ✓ via LB | ✗ | ✓ | ✗ (**v0.3**) |

### Runtime ops

| | Forge | Cloud | Ploi | RunCloud | Cleavr | ServerPilot | Envoyer | Sokmo |
|---|---|---|---|---|---|---|---|---|
| Daemons | ✓ Supervisor | ✓ background processes | ✓ Supervisor | ✓ Supervisor | ✓ process monitors, PM2 | ✗ | ✗ | ✓ systemd (web, worker) |
| Queue workers / Horizon | ✓ builder + Horizon toggle | ✓ managed queues, Horizon | ✓ | ◐ via Supervisor | ✓ (Laravel) | ✗ | ✗ | ✓ one `queue:work` unit per site |
| Scheduler | ✓ toggle + cron UI | ✓ | ✓ | ✓ cron UI | ✓ cron UI | ✗ (crontab by SSH) | ✗ | ✓ cron `schedule:run` (fixed) |
| Logs | ✓ search, live tail, 500 lines | ✓ app/access/scheduler, 1–30 d | ✓ server/site/deploy, Laravel log parser | ✓ structured, searchable | ◐ Node only | ◐ Business+ | ✗ | ◐ last 200 journal lines per unit |
| Web SSH terminal | ◐ Laravel VPS only | ✓ console with replay | ? | ✓ collaborative | ✗ | ✗ | ✗ | ✗ |
| Run one-off command | ✓ site commands, recipes | ✓ API/CLI | ✓ site commands, scripts | ? | ✓ quick commands | ✗ | ✗ | ✗ (MCP `run_command` **v0.2**) |
| Web server config editing | ✓ Nginx templates | n/a | ✓ with history | ◐ Pro+ | ✓ | ✗ | ✗ | ✗ (Caddy template, fixed) |

### Databases & backups

| | Forge | Cloud | Ploi | RunCloud | Cleavr | ServerPilot | Envoyer | Sokmo |
|---|---|---|---|---|---|---|---|---|
| Engines | MySQL, MariaDB, PostgreSQL 13–18; managed PG/MySQL/Valkey | MySQL, Neon Postgres, Valkey, R2 | MySQL, MariaDB, PostgreSQL 15–19, Redis/Valkey | MariaDB, MySQL | MySQL, MariaDB, PostgreSQL | MySQL | ✗ | PostgreSQL 17–19 (18 by default) |
| Scheduled DB backups | ◐ Business only | ✓ daily / PITR | ◐ Pro+ | ✓ incl. files, incremental | ◐ Pro+ | ✗ | ✗ | ✗ (**v0.2**) |
| Restore | ✓ in place | ✓ to new cluster | ✓ one click | ✓ to any server | ? | ✗ | ✗ | ✗ (**v0.2**) |
| Destinations | S3, DO Spaces, Hetzner, Scaleway, OVH, any S3 | managed | S3, Spaces, GDrive, Dropbox, SFTP, FTP, rclone, local | S3, SFTP, Dropbox, pCloud, GDrive | S3, Spaces, B2, Wasabi, R2, SFTP, local | ✗ | ✗ | S3-compatible (**v0.2**) |
| File (storage/) backups | ✗ | n/a | ✓ | ✓ | ✓ | ✗ | ✗ | ✗ |

### Domains, SSL, redirects

| | Forge | Cloud | Ploi | RunCloud | Cleavr | ServerPilot | Envoyer | Sokmo |
|---|---|---|---|---|---|---|---|---|
| Auto TLS | ✓ LE HTTP-01/DNS-01 | ✓ | ✓ LE | ✓ LE | ✓ LE, ZeroSSL | ✓ AutoSSL | ✗ | ✓ Caddy (automatic) |
| Wildcard certs | ✓ DNS-01 via CNAME | ✓ | ✓ via DNS provider | ✓ | ? | ? | ✗ | ✗ |
| Free test domain | ✓ on-forge.com | ✓ *.laravel.cloud | ✓ ploi.website | ? | ✓ | ✗ | ✗ | ✗ |
| Aliases / www redirect | ✓ | ✓ | ✓ Basic+ | ✓ | ✓ | ✓ | ✗ | ✗ (one domain per site) |
| Redirect rules | ✓ CSV import | ✓ edge rules | ✓ | ✓ | ✓ 301/302 | ◐ HTTPS only | ✗ | ✗ |
| Basic auth / password protect | ✓ per path | ✓ Growth+ | ✓ | ? | ✓ | ✗ | ✗ | ✗ |
| DNS provider integration | ◐ Cloudflare/DNSimple/Route53 for wildcards | ✓ Cloud DNS, domain registration | ✓ Cloudflare | ◐ Cloudflare, Business+ | ✓ Cloudflare, Route53, DO, Porkbun | ✗ | ✗ | ✗ |

### Env, monitoring, teams, API, security

| | Forge | Cloud | Ploi | RunCloud | Cleavr | ServerPilot | Envoyer | Sokmo |
|---|---|---|---|---|---|---|---|---|
| `.env` editor | ✓ + optional `config:cache`/`queue:restart` | ✓ vars + Secrets Manager | ✓ | ? | ✓ + post-sync actions | ✗ | ✓ encrypted, synced to all servers | ✓ encrypted at rest, values never sent to the browser, offers restart |
| Server metrics | ◐ live metrics on VPS/DO/Hetzner; alerts Business only | ✓ | ◐ Pro+ | ✓ incl. slow scripts/queries | ✓ NetData, no alerts | ✓ by plan | ✗ | ✗ (**v0.2**) |
| Uptime checks | ✓ health checks | ✓ domain/SSL hourly | ◐ Unlimited only, every 5 min | ✗ | ? | ✗ | ✓ | ✓ `/up` every minute (pulse), **but no alert** |
| Heartbeats (cron) | ✓ | ✗ | ? | ✗ | ✗ | ✗ | ✓ | ✗ |
| Notification channels | email, Slack, Telegram, Discord, webhook | email, Slack | email, Slack, Discord, Telegram, Pushover, Teams, ntfy, webhook | email, Slack, Telegram, Discord, webhook | Slack, Discord, email, Telegram | ✗ | Slack, email, Discord, Teams | ✗ (none) |
| Teams / roles | ◐ Business: 5 roles + custom, teams per server | ✓ 6 roles, custom roles Business | ◐ Unlimited plan, per server/site | ◐ Business+, custom roles | ◐ Business, no fine roles | ? | ✓ free collaborators | ✗ one owner (schema has team + 4 roles; **v0.3**) |
| REST API | ✓ v2, scoped tokens | ✓ JSON:API, scoped tokens | ✓ Basic+ | ◐ Business+, metered | ◐ beta, Business | ✓ | ✓ | ✗ |
| CLI | ✓ (PHP) | ✓ brew/npm | ✓ (PHP) | ✗ | ✗ | ✗ | ✗ | ✗ |
| Official MCP | ✗ (community only) | ✓ OAuth, access levels | ✓ 78 tools, OAuth, Pro+, no deletes | ✗ | ✗ | ✗ | ✗ | ✓ 8 tools, scoped tokens, **every call audited** |
| Audit log | ? | ? | ◐ login history | ? | ? | ? | ? | ✓ UI + MCP + GitHub |
| Account 2FA | ? | ✓ (plan detail ?) | ✓ TOTP + passkeys, IP lock | ✓ | ? | ✓ | ✓ | ✓ TOTP |
| Firewall | ✓ UFW rules UI | managed WAF/DDoS | ✓ UFW UI | ✓ + 7G/ModSecurity WAF | ✓ UFW UI | ✓ on/off | ✗ | ◐ UFW 22/80/443 at provision, no UI |
| SSH key management | ✓ org/account/server keys, change alerts | n/a | ✓ | ✓ key vault | ✓ key bank | ? | ✓ | ✗ (only Sokmo's own key) |
| fail2ban | ? | n/a | ✓ | ✓ | ✓ | ? | ✗ | ✗ |
| Auto security updates | ✓ weekly unattended | managed | ✓ + Security center (CVE scan, Dec 2026) | ✓ patch manager | ✓ | ✓ backports | ✗ | ✓ unattended-upgrades |
| Per-site user isolation | ✓ | n/a | ✓ | ✓ | ◐ Pro | ✓ | ✗ | ✗ (all sites run as `sokmo`) |

### One-click apps, scale, pricing

| | Forge | Cloud | Ploi | RunCloud | Cleavr | ServerPilot | Envoyer | Sokmo |
|---|---|---|---|---|---|---|---|---|
| One-click apps | WordPress, Statamic, phpMyAdmin | starter kits | WordPress, Statamic, Craft, Nextcloud, Matomo, phpMyAdmin | WordPress toolkit, phpMyAdmin | WordPress, Strapi, Directus, Soketi, phpMyAdmin | WordPress | ✗ | ✗ (non-goal) |
| Load balancer | ✓ Nginx LB server | ✓ autoscale | ✓ | ? | ✓ HAProxy, Pro+ | ✗ | ✗ | ✗ (**v0.3**) |
| Private network | ✓ | ◐ Business add-on | ? | ? | ? | ✗ | ✗ | ✗ |
| Open source / self-host | ✗ | ✗ | ◐ Ploi Core (white-label, free) | ✗ | ✗ | ✗ | ✗ | ✓ MIT |
| Entry price | $12/mo | $5/mo + usage | €0 (1 server, 1 site, 5 deploys/mo) | $9/mo | $5.5/mo (yearly) | $5/server + $0.50/app | $10/mo | free (self-hosted) |

Sources for every cell are listed in section 7.

## 3. What Laravel developers expect from Forge or Ploi that Sokmo lacks

These come up across almost every product above, so a developer coming from Forge or Ploi will look for them in the first hour:

1. **A notification when something breaks.** Every panel except ServerPilot sends at least email plus Slack/Discord/Telegram/webhook on a failed deploy, and most send alerts too. Sokmo checks `/up` every minute (`src/console/mod.rs`) and rolls back, but tells nobody. A silent rollback is worse than a loud one: the developer thinks the push is live.
2. **Real zero-downtime.** Forge has made it the default for new sites since 2025-10. Sokmo swaps the symlink atomically, but then runs `systemctl restart <site>-web`. The old process drains for up to 20 s, then the new one binds. In that gap Caddy answers 502 because the Caddyfile has no upstream retry. For a single-binary app this is a short gap, but it is still a gap.
3. **Deploy hooks.** Forge, Envoyer, Cleavr, Ploi and Cloud all let you add commands before or after activation, such as `cache:warm` or `storage:link`, or a Sentry release call. Sokmo's 8 steps are fixed.
4. **Domain aliases, www redirect and redirect rules.** A site with one domain and no www redirect fails on day one for most real apps.
5. **Backups with restore, and a way to download them.** Sokmo plans these for v0.2. Forge gates them to the $39 Business plan, Ploi to Pro, Cleavr to Pro, so including them free is a selling point.
6. **A deploy trigger URL.** CI pipelines that are not GitHub (GitLab, Forgejo, a Makefile) use it, and it lets people deploy from scripts.
7. **A free test domain.** on-forge.com, ploi.website and laravel.cloud let you see the app before DNS is ready.
8. **Server metrics with alerts** (CPU, memory, disk), planned for v0.2.
9. **More SSH keys, firewall rules and fail2ban.** Developers still SSH in, and Sokmo gives them no way to add their own key to the `sokmo` user.
10. **Log search and live tail**, and access logs, not only the last 200 journal lines.
11. **An API and a CLI.** Every paid panel has a REST API, and Forge, Cloud and Ploi have CLIs. Sokmo has MCP only. That suits agents, but scripts and CI also want plain HTTP.
12. **Teams with roles**, gated to the top plan everywhere (Forge Business, Ploi Unlimited, RunCloud Business, Cleavr Business).

What Sokmo already does **better** than the commercial panels:

- **Automatic rollback on a failed health check**, to any of the last 5 releases. Cloud can roll back only to the previous deploy, and only by hand. Forge and Ploi check health but do not roll back on their own (not found in their docs).
- **CI-built artifacts.** The servers carry no toolchain, and a deploy does not compile Rust on a 1 GB droplet. Ploi compiles Rust on the server, which is slow and memory-hungry on small droplets.
- **MCP with an audit trail.** Forge has no official MCP. Ploi and Cloud have MCP but do not show a per-call audit log.
- **Open source, self-hosted, MIT.** Of these products, only Ploi Core is self-hostable, and it is a white-label front-end for Ploi.
- **Laravel Rust/Go details** that Ploi skips: `schedule:interrupt`, `queue:restart` for Go, `SERVER_SHUTDOWN_TIMEOUT` set below `TimeoutStopSec`, and shared `storage/` across releases.

## 4. Pricing benchmarks for Sokmo Cloud

What a panel costs on 2026-12-19 (the customer pays their VPS provider separately, except on Laravel Cloud):

| Product | Cheapest paid | "Unlimited servers" tier | Top tier | Notes |
|---|---|---|---|---|
| Forge | $12/mo (1 external server) | $19/mo (Growth) | $39/mo (Business: backups, monitoring, teams) | annual $120 / $199 / $399 |
| Ploi | €8/mo (5 servers) | €30/mo (Unlimited) | €30/mo | free tier: 1 server, 1 site, 5 deploys/mo; 10% off yearly |
| RunCloud | $9/mo (1 server) | $19/mo (50 servers) | $399/mo (Enterprise, 500 servers) | API and teams only from $49 |
| Cleavr | $5.5/mo yearly (1 server) | $15/mo yearly (Pro) | $30/mo yearly (Business: teams, API) | monthly about $8 / $18 / $36 (inferred) |
| ServerPilot | $5/server + $0.50/app | per server | $20/server + $2/app | billed hourly in arrears |
| Envoyer | $10/mo (10 projects) | $50/mo (unlimited projects) | $50/mo | deploy only |
| Laravel Cloud | $5/mo + usage ($5 credit) | n/a | $200/mo + usage | Flex 1 GiB always-on capped at $12/mo; Flex 512 MiB $6; Postgres $0.106 per CU-hour; their estimate for a SaaS MVP is $45.71/mo |

What this means for Sokmo Cloud (roadmap: "monthly subscription per connected server"):

- **The market price for one server is $5–12/month.** Under $5 looks like a toy, and over $12 is more than Forge Hobby. A DigitalOcean droplet at about $6 plus Sokmo Cloud at $5 is $11/month for a small Laravel Rust app. Laravel Cloud's own example for a blog is $6.23/month with scale to zero, so **the saving over Laravel Cloud shows on always-on apps with a database and a worker, not on idle side projects.** Say that honestly on the pricing page.
- **Per-server pricing fits the market.** ServerPilot ($5/server) and RunCloud's server limits show that customers accept it. A floor plus a per-server price ($5 for the first server, $3–4 for each extra) stays below Forge Growth ($19) up to about 4–5 servers. That is the solo developer the PRD is written for.
- **The usual upsells (backups, monitoring, teams, API) are all gated** in Forge, Ploi, RunCloud and Cleavr. The roadmap rule "the code has no paid-only features" means Cloud can only sell convenience (no panel to run, panel backups, uptime from outside the server, email delivery, a test domain). Price for that, and lean on "everything included" as the message against Forge's $39 Business gate.
- **Offer a free tier or trial.** Ploi has a free tier (1 server, 1 site), and Cleavr and Ploi offer 5-day trials with no card. Since the panel is free to self-host, a Cloud trial of 14 days or 1 server free is cheap to give.
- **Annual discounts run from 10% (Ploi) to about 17–20% (Forge, Cleavr).**

## 5. Prioritized gap list

Size: **S** = a day or two, **M** = about a week, **L** = several weeks. "Rationale" says who has it and why it matters for Sokmo.

### Must-have for v0.1 (own use, G1–G5)

| # | Gap | Rationale | Size |
|---|---|---|---|
| G1 | **No dropped requests during restart.** Add upstream retries to `Caddyfile.site` (`lb_try_duration`, `lb_try_interval`) so Caddy holds requests while the new process binds. Later: socket activation or two ports (blue/green) for true zero-downtime. | Forge (default), Cloud, Envoyer, and Ploi Pro all sell zero-downtime. Sokmo's restart leaves a 502 gap of a few seconds. | S (Caddy retry); M (blue/green, v0.2) |
| G2 | **Notifications for failed deploys, rollbacks and `/up` going down.** Start with a generic webhook plus Discord, Slack and Telegram presets (all are one HTTPS POST), then email. | Every competitor except ServerPilot has this. Sokmo already has the data (`health_checks`, `rolled_back`). Without it, G5 ("4 weeks without manual SSH fixes") can't be measured. | S–M |
| G3 | **Domain aliases and a www↔apex redirect** per site (Caddy `redir`). | All six panels with domains have it. Caddy makes it a few template lines. | S |
| G4 | **fail2ban (or sshguard) at provisioning**, as a new `ops/provision` step. | Ploi, RunCloud and Cleavr install it. Port 22 is open to the world. | S |
| G5 | **Generate the GitHub Actions workflow** for the user. The GitHub App can open a PR with `ops/github-actions/deploy-{rust,go}.yml`. | Ploi's Rust/Go path needs no CI setup at all. CI-only builds are Sokmo's strength, but only if setting up CI takes one click. | S–M |

### Must-have for v0.2 (first public release)

| # | Gap | Rationale | Size |
|---|---|---|---|
| G6 | **Backups with restore**: `pg_dump` to S3-compatible storage on a schedule, retention, restore into the same or a new database, download link, a failure alert through G2, and an optional `storage/` file backup. | Planned. Forge gates it to $39 Business and Ploi to Pro, so making it free sells Sokmo. Ploi's Dec 2026 changelog shows restore bugs are common, so test restore in CI. | M |
| G7 | **Server metrics and threshold alerts** (CPU, memory, disk, with a disk-full alert as the minimum), sent through G2. | Planned. Forge gates it to Business; RunCloud and Ploi Pro have it. | M |
| G8 | **Deploy hooks**: optional commands before and after activation, run as the `sokmo` user, shown as extra steps in the deployment log. | Forge, Envoyer, Cleavr, Ploi and Cloud all have them. Without them users fork the workflow or SSH in. | M |
| G9 | **Deploy trigger URL** (secret token, optional `sha`), plus outgoing deploy webhooks. | Every panel has one. It frees Sokmo from GitHub-only CI, and the artifact source can follow later. | S |
| G10 | **Run a one-off command** from the UI (allowlisted app commands such as `migrate:status` and `cache:clear`, output streamed), matching MCP `run_command`. | Forge site commands, Ploi site commands, Cloud console. It is planned for MCP in v0.2; the UI should have it too. | S |
| G11 | **SSH key management**: add or remove the user's own public keys for the `sokmo` user on chosen servers. | Forge, Ploi, Cleavr and RunCloud all have it. People still want to SSH in. | S |
| G12 | **Better logs**: live tail through the existing broadcasting, search, more than 200 lines, and Caddy access and error logs. | Forge's 2026-07 log upgrade; RunCloud has structured logs. | M |
| G13 | **Free test domain**: `<site>.<ip>.sslip.io` (or nip.io) for self-hosted, with a Sokmo-owned wildcard for Cloud. | on-forge.com, ploi.website and *.laravel.cloud let users see the app before DNS. sslip.io needs no Sokmo infrastructure. | S (sslip); M (own domain for Cloud) |
| G14 | **Ubuntu 26.04 LTS** support. | Forge stopped offering 22.04 and added 26.04 (2026-08-31). Ploi, Cleavr and ServerPilot support 26.04. A public release that refuses the current LTS looks dated. | S–M |
| G15 | **Firewall rules UI** (UFW allow/deny by port and IP). | Forge, Ploi and Cleavr have it. Needed once users run PostgreSQL for another host or Reverb. | S |
| G16 | **A panel self-backup and restore** (panel database plus `APP_KEY` export). | Losing the panel's `APP_KEY` makes every stored SSH key and `.env` unreadable. The roadmap lists it for Cloud; self-hosters need it on day one. | S |

### Later (v0.3 and Sokmo Cloud)

| # | Gap | Rationale | Size |
|---|---|---|---|
| G17 | **Teams and roles** (the schema already has `owner/admin/deployer/viewer`). | Needed for Cloud. Every competitor gates it to the top plan. | M |
| G18 | **REST API with scoped tokens, then a CLI.** Reuse the MCP `PanelApi` and token scopes. | Forge, Cloud and Ploi have both. MCP covers agents; scripts want HTTP. | M (API); M (CLI) |
| G19 | **Heartbeats** for scheduled tasks (a ping URL, alert when late). | Forge and Envoyer have them. They catch a dead cron that `/up` misses. | S–M |
| G20 | **Preview environments per PR.** | Cloud has full PR previews; the others have only staging. Planned for v0.3. Needs G13's wildcard domain. | L |
| G21 | **Several servers per site plus a load balancer.** | Forge, Ploi and Cleavr have LB servers. Planned for v0.3. `migrate` must run once (already in the architecture). | L |
| G22 | **More providers**: Hetzner Cloud first (cheap, popular with Laravel developers and supported by every panel), then Vultr. | Laravel VPS and Hetzner are where Forge users are. | M each |
| G23 | **GitLab and Forgejo/Codeberg sources** (artifacts from their CI). | Every panel supports GitLab. Ploi added Forgejo in 2026-10. | M each |
| G24 | **Security overview**: pending updates, reboot required, end-of-life OS. | Ploi's Security center (2026-12-08) and Forge's PHP advisories (2026-10-31). `apt list --upgradable` and `/var/run/reboot-required` are enough to start. | S–M |
| G25 | **Per-site Linux user isolation.** | Forge, Ploi, RunCloud and ServerPilot have it. It matters once one server hosts apps from several clients. | M |
| G26 | **Web SSH terminal.** | Cloud, RunCloud and Forge (VPS only) have one. It is risky in a panel that holds root keys, and MCP plus G10 cover most needs. | L |
| G27 | **Redis/Valkey install** for cache, sessions and queues. | Forge, Ploi and Cleavr offer it. Add it when users ask; the Laravel Rust/Go database drivers work without it. | S |
| G28 | **Import from Forge or Ploi.** | Ploi imports Forge servers (2026-09-15). For Laravel PHP sites in v0.2+, migrating is the main way users arrive. | M |
| G29 | **Status page** for a team's sites. | Ploi Unlimited has one. A good fit for Cloud using data Sokmo already collects. | S–M |

### Not doing

| Item | Why not |
|---|---|
| MySQL/MariaDB | PRD decision: PostgreSQL only. Every panel offers MySQL, so say this up front in the README. |
| Building on the server | Decision 0005. Ploi does this; Sokmo's difference is that it doesn't. G5 removes the setup cost instead. |
| WordPress and other one-click apps | Non-goal (Laravel apps only). Competitors spend much of their changelogs on WordPress. |
| Docker / Kubernetes / managed databases and queues | Decision 0002. Laravel Cloud and Forge's Laravel VPS managed services cover this market. |
| Selling a VPS (a "Sokmo VPS") | Forge's Laravel VPS resells DigitalOcean. That is a reseller business, not a panel, and conflicts with "customers pay their own VPS". |
| Paid-only features | Roadmap rule. Competitors gate backups, monitoring, teams and the API; Sokmo competes by not doing so. |
| Edge CDN / WAF | Cloud and RunCloud have it. Point users to Cloudflare in front of Caddy instead. |

## 6. Top 10 gaps, in order

1. **G2:** notifications (webhook, Discord, Slack, Telegram, email). v0.1. S–M.
2. **G1:** no 502 during restart (Caddy retries now, blue/green later). v0.1. S, then M.
3. **G6:** backups with tested restore, free on every install. v0.2. M.
4. **G3:** domain aliases and www redirect. v0.1. S.
5. **G5:** one-click GitHub Actions workflow through the GitHub App. v0.1. S–M.
6. **G8:** deploy hooks before and after activation. v0.2. M.
7. **G7:** server metrics with disk, CPU and memory alerts. v0.2. M.
8. **G9:** deploy trigger URL and outgoing webhooks. v0.2. S.
9. **G11 + G4 + G15:** SSH keys, fail2ban and firewall rules. v0.1–v0.2. S each.
10. **G13:** free test domain (sslip.io now, own wildcard for Cloud). v0.2. S.

## 7. Sources (all fetched 2026-12-19)

- **Laravel Forge:**
  - laravel.com/forge/pricing
  - laravel.com/forge/docs/changelog (latest entry 2026-10-31)
  - laravel.com/forge/docs pages: `/server-providers`, `/servers/types`, `/servers/laravel-vps`, `/servers/php`, `/sites/deployments`, `/sites/domains`, `/sites/network`, `/sites/logs`, `/sites/environment-variables`, `/resources/background-processes`, `/resources/scheduler`, `/resources/databases`, `/resources/database-backups`, `/resources/network`, `/servers/monitoring`, `/servers/real-time-metrics`, `/servers/security`, `/servers/load-balancing`, `/organizations`, `/teams`, `/ssh`, `/api`, `/cli`, `/integrations/envoyer`
  - Not found in the docs: an official MCP server (only community ones), account 2FA, fail2ban, a rollback button.
- **Laravel Cloud:**
  - laravel.com/cloud/pricing
  - laravel.com/cloud/docs/changelog
  - laravel.com/cloud/docs pages: `/applications`, `/compute`, `/deployments`, `/health-checks`, `/preview-environments`, `/workers`, `/queues`, `/environments`, `/logs`, `/resources/databases/*`, `/domains`, `/network`, `/secrets`, `/notifications`, `/rbac`, `/api/introduction`, `/api/cli`, `/mcp-server`, `/sso`, `/compliance`, `/spending-limits`
- **Envoyer:**
  - envoyer.io (pricing on the homepage; /pricing returns 404)
  - docs.envoyer.io pages: `/projects/servers`, `/projects/deployment-hooks`, `/projects/heartbeats`, `/projects/notifications`, `/projects/collaborators`, `/accounts/your-account`
  - Forge's pricing FAQ says Envoyer "will be maintained for the foreseeable future". New Forge sites can't be linked to it.
- **Ploi:**
  - ploi.io/pricing, /features, /features/mcp, /features/notifications, /features/site-monitoring, /features/database-backups, /security, /server-installation, /site-management
  - ploi.io/documentation/deployment
  - ploi.io/news (2025–2026), including /news/the-rust-and-go-update (2026-12-08)
- **RunCloud:**
  - runcloud.io/pricing, /features, /backup, /atomic-deployment
  - runcloud.io/docs (atomic deployment, web terminal, monitoring, API, teams)
  - community.runcloud.io/c/announcements/11. runcloud.io/changelog rendered empty, so the announcement dates are thread activity dates.
- **Cleavr:**
  - cleavr.io/pricing, /features (stale: lists Node 12–16)
  - docs.cleavr.io pages: `/deployments`, `/deployment-hooks`, `/rollbacks`, `/github-actions`, `/backups`, `/backup-profiles`, `/monitoring`, `/notification-profiles`, `/api`, `/security-measures`, `/load-balancer`
  - forum.cleavr.io. There is no public changelog, and the blog's last post is 2025-11-25.
- **ServerPilot:**
  - serverpilot.io/pricing (cache of 2026-12-18)
  - serverpilot.io/docs pages: `/features`, `/servers`, `/apps/*`, `/logs`, `/api`, `/assistant`
  - serverpilot.io/blog. It is actively maintained; the latest post is 2026-12-17.

Conflicts and unknowns:

- Forge's databases page still lists MySQL 8.0 and PostgreSQL 13, but its 2026-08-31 changelog retires both for new installs.
- RunCloud's backup page gives two different minimum intervals (12 hours and 30 minutes).
- Cleavr's pricing page puts teams on Business, but its docs say "Pro + per seat".
- Laravel Cloud's per-plan 2FA availability is shown only as icons, so it is not verified.
