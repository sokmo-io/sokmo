---
title: Sokmo v0.1
status: draft
author: Asyraf Hussin
created: 2026-12-19
updated: 2026-12-19
---

# Sokmo v0.1: PRD

## 1. Executive summary

Laravel Cloud is the official way to run Laravel for Rust and Laravel for Go apps. It bills by usage, though, and for one developer running a few small apps that costs more than a fixed-price VPS. A VPS has the opposite problem: provisioning, deploys, workers, the scheduler, HTTPS and rollbacks all have to be set up and kept working by hand.

Sokmo v0.1 is a self-hosted panel, written in Laravel for Rust, that does this work over SSH:

- provision a fresh Ubuntu droplet;
- deploy Laravel Rust and Go apps to it, with a health-checked rollback;
- manage `.env`, the queue workers, the scheduler and the PostgreSQL databases;
- expose all of this to coding agents through MCP.

v0.1 is for the author's own apps. It is not published.

## 2. Problem statement

- **What:** a Laravel Rust or Go app on a VPS needs many manual steps.
  - Build the binary and the frontend.
  - Copy `public/` (and `resources/views/` for Rust) next to the binary.
  - Run `migrate --force` before the new build serves requests.
  - Restart the server and the workers.
  - Run `queue:restart` (Go) and `schedule:interrupt` when there are sub-minute tasks.
  - Keep a cron entry for `schedule:run`.
  - Keep `storage/` across deploys.

  The official deployment guides (laravel-rust 0.4.0 and go.laravel.com 0.4.0, `docs/deployment.md`) describe each step, but no tool runs them.
- **Who:** a developer who runs their own Laravel Rust and Go apps and wants fixed hosting costs.
- **Evidence:** the author runs apps on Laravel Cloud and finds hourly billing too expensive for small apps.
- **Why now:** Laravel for Rust and Laravel for Go reached 0.4.0 on 16 December 2026. Existing panels (Forge, RunCloud, Coolify) are built around PHP or Docker. None of them knows the steps above for these binaries.

## 3. Goals and success metrics

| # | Goal | Measure | Target |
|---|---|---|---|
| G1 | A fresh droplet becomes ready to deploy | Time from entering the IP to the "ready" state | under 10 minutes, with no SSH by hand |
| G2 | Deploys are safe | A deploy whose `/up` check fails rolls back automatically | 100% in tests; the previous release keeps serving |
| G3 | Deploys are quick | Time from a GitHub push to the new release serving, after CI has built the binary | under 60 seconds for a release of 50 MB or less |
| G4 | Agents can operate the server | An MCP client can list sites, deploy, read the last 200 log lines and roll back | all 4 work end to end from Claude Code |
| G5 | The author's own apps move off Laravel Cloud | Apps running on Sokmo | at least 2 apps for 4 weeks without manual SSH fixes |

## 4. User personas

**Primary: the solo Laravel developer (the author)**
- Runs a few Laravel Rust and Go apps, with PostgreSQL.
- Goals: fixed monthly cost, one-click or push-to-deploy, quick rollback, and an agent that can check logs.
- Pain points: hourly cloud bills; doing systemd, Caddy and cron by hand; nobody checks `/up` after a deploy.

**Secondary (from v0.2): other self-hosting Laravel developers**
- They install Sokmo from the public repo on their own droplet.
- Out of scope for v0.1 except where a v0.1 decision would block them later.

## 5. User stories and acceptance criteria

**US-1: provision a server.** As the owner, I want to add a droplet by IP and have it set up, so that I never configure a server by hand.
- [ ] Given a fresh Ubuntu 24.04 droplet with Sokmo's public key in `root`'s `authorized_keys`, when I add it by IP, then Sokmo:
  - creates a `sokmo` user;
  - disables SSH password login;
  - enables `ufw` with 22, 80 and 443 open;
  - installs Caddy and PostgreSQL.
- [ ] Each step streams its output to the server page as it runs.
- [ ] If a step fails, the server is marked "failed" at that step. Running provision again continues from the failed step and does not redo the completed ones.

**US-2: create a site.** As the owner, I want to create a site with a domain, a GitHub repository and an app type (Rust or Go), so that it can be deployed.
- [ ] Creating a site writes a Caddy site block. HTTPS works once the domain's DNS points to the server.
- [ ] Sokmo creates three systemd units: the web server, `queue:work` and the scheduler.
- [ ] Sokmo creates a PostgreSQL database and user for the site and writes `DATABASE_URL` into the site's `.env`.
- [ ] Sokmo generates `APP_KEY` with the app's own `key:generate --show` on the first deploy.

**US-3: deploy.** As the owner, I want to deploy a release built by GitHub Actions, so that the server never compiles code.
- [ ] A deploy:
  1. downloads the release artifact (binary, `public/`, and `resources/views/` for Rust) into `releases/<sha>/`;
  2. links the shared `storage/` and `.env`;
  3. runs `migrate --force`;
  4. switches the `current` symlink;
  5. restarts the units, plus `queue:restart` for Go;
  6. runs `schedule:interrupt`;
  7. checks `/up`.
- [ ] If `/up` does not answer `200` within 30 seconds, the symlink returns to the previous release, the units restart, and the deploy is marked "rolled back".
- [ ] A push to the configured branch triggers a deploy after CI publishes the artifact (webhook).
- [ ] The last 5 releases are kept; older ones are deleted.

**US-4: roll back.** As the owner, I want to roll back to any kept release in one action.
- [ ] Rolling back switches the symlink and restarts the units. Migrations are not reversed, and the confirmation says so.

**US-5: manage env and daemons.** As the owner, I want to edit `.env` and restart the units from the panel.
- [ ] Saving `.env` writes the file with mode 600 and offers a restart.
- [ ] Each unit shows its status (`systemctl is-active`) and its last 200 log lines (`journalctl`).

**US-6: agents.** As the owner, I want a coding agent to inspect and deploy my sites through MCP.
- [ ] The MCP tools in [`../mcp.md`](../mcp.md) (v0.1 set) work with a personal token.
- [ ] Every MCP call is written to the audit log.

## 6. Functional requirements

- **FR-1:** Servers: add a server by IP, provision it as in US-1, show its status and remove it. Removing a server deletes Sokmo's record only, never the server.
- **FR-2:** Sites: create, edit and delete a site, with domain, repository, branch, app type (`rust` or `go`) and binary name.
- **FR-3:** Releases: deploy from a GitHub Actions artifact as in US-3, with each step's logs, its status and how long it took.
- **FR-4:** Rollback to any of the last 5 releases (US-4).
- **FR-5:** Environment editor and unit controls: start, stop, restart, status and logs (US-5).
- **FR-6:** Databases: create a PostgreSQL database and user for each site, and show the connection string once.
- **FR-7:** Scheduler: a cron entry for each site that runs `schedule:run` every minute, as the official guides describe.
- **FR-8:** MCP server over HTTP, using personal access tokens (see `mcp.md`).
- **FR-9:** Audit log of every change, from the UI or MCP, with who, what, when and the result.
- **FR-10:** Authentication: one owner account, with two-factor authentication (TOTP) and the built-in login throttle.
- **FR-11:** GitHub App: the owner registers a Sokmo GitHub App from the panel (GitHub's manifest flow), installs it on chosen repositories, and Sokmo uses installation tokens for webhooks and artifact downloads. No personal token is ever pasted.

## 7. Non-functional requirements

- **Security:**
  - SSH private keys and `.env` contents are stored encrypted (Laravel encryption, `APP_KEY`).
  - The panel answers only on HTTPS.
  - `APP_DEBUG=false` in production.
  - MCP tokens can be revoked and are stored hashed.
- **Reliability:**
  - Provisioning and deploys run as Workflows, so a panel restart resumes them where they stopped.
  - A deploy never leaves `current` pointing at a half-copied release.
- **Team scoping:** every record belongs to a team from the first migration, even though v0.1 has one owner (decision 0010).
- **Footprint:** the panel runs on a 1 GB droplet next to its own PostgreSQL.
- **Server state:** Sokmo-managed servers keep working when the panel is down. All state on a server is plain files: systemd units, the Caddyfile, `.env` and the releases.
- **Supported OS:** Ubuntu 24.04 LTS only in v0.1.

## 8. Technical specifications

- **Panel stack:**
  - Laravel for Rust 0.4.x and Inertia React.
  - PostgreSQL.
  - Queues and Workflows for long operations.
  - Broadcasting for live log output.
- **SSH:** the system `ssh` binary through Laravel Processes, with output streamed as it arrives. The `russh` crate is a later option (see `decisions/0003`).
- **MCP:** the `rmcp` crate (the official Rust SDK), mounted in the same binary.
- **Data model (first cut):**
  - `servers`
  - `sites` (belongs to a server)
  - `releases` (belongs to a site)
  - `deployments` (one release, with step logs)
  - `databases` (belongs to a site)
  - `daemons` (belongs to a site)
  - `access_tokens`
  - `audit_logs`
- **Integrations:** a GitHub App (repository access, push webhooks and Actions artifact downloads, using short-lived installation tokens), Let's Encrypt through Caddy, and the DigitalOcean API (v0.2).
- **On each server:**

  ```
  /home/sokmo/<site>/releases/<sha>/
  /home/sokmo/<site>/current -> releases/<sha>
  /home/sokmo/<site>/shared/{.env, storage/}
  ```

  - Caddy handles HTTPS and proxies to the app on `127.0.0.1:<port>`.
  - There are three systemd units for each site: web, worker and the scheduler cron.

## 9. Out of scope (v0.1)

- **Laravel PHP sites:** these come in v0.2 (php-fpm, Composer).
- **Building on the server:** CI builds the binaries.
- **More than one server per site, load balancers, preview environments:** these come in v0.3.
- **Docker, Kubernetes:** not planned.
- **MySQL/MariaDB:** PostgreSQL only.
- **Teams and roles:** one owner in v0.1.
- **The public installer and auto-update:** these come in v0.2.

## 10. Non-goals

- Feature parity with Forge or Coolify.
- Running non-Laravel apps.
- A polished marketing site or docs site before v0.2.

## 11. Dependencies and risks

| Risk | Impact | Mitigation |
|---|---|---|
| Laravel for Rust is 0.x and changes weekly | Upgrade work for the panel | Pin minor versions and upgrade with each release (the author already tracks releases for the skills) |
| The panel holds root SSH keys for every server | One compromise reaches all servers | Encrypted keys, 2FA, IP allowlist or Tailscale for the panel, provisioning drops to the `sokmo` user, audit log |
| GitHub Actions artifacts expire (90 days by default) | An old release cannot be redeployed | Keep the last 5 releases on the server; rollback never needs the artifact |
| A migration is not backward-compatible with the previous release | Rollback after `migrate` serves errors | The rollback warning says so; link to the rolling-deploy rule in the laravel-go/rust-database skills |
| Forge or Laravel Cloud adds cheap Rust/Go self-hosting | Less reason to publish Sokmo | v0.1 is for own use first; publishing is decided after v0.1 |

## 12. Open questions

| # | Question | Owner | Due |
|---|---|---|---|
| Q1 | ~~License~~ **Decided:** MIT, no CLA (decision 0013) | Asyraf | done |
| Q2 | ~~Scheduler~~ **Decided:** cron, as the official guides show (decision 0014) | Asyraf | done |
| Q3 | ~~Where the panel runs~~ **Decided:** its own small droplet (decision 0008) | Asyraf | done |
| Q4 | ~~GitHub access~~ **Decided:** a GitHub App from v0.1 (decision 0015) | Asyraf | done |
| Q5 | ~~v0.2 order~~ **Decided:** v0.2 ships PHP sites, backups and the installer together (decision 0016) | Asyraf | done |
