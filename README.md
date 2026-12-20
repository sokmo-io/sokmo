<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="design/logo/sokmo-logo-white.svg">
    <img src="design/logo/sokmo-logo.svg" alt="Sokmo" width="211" height="48">
  </picture>
</p>

<p align="center">
  <strong>An open-source, self-hosted server panel for Laravel apps.</strong><br>
  Deploy to your own servers, check every release, roll back by itself.
</p>

<p align="center">
  <a href="https://github.com/sokmo-io/sokmo/actions/workflows/ci.yml"><img src="https://github.com/sokmo-io/sokmo/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-028779.svg" alt="MIT licence"></a>
  <img src="https://img.shields.io/badge/status-v0.1%20in%20development-lightgrey.svg" alt="Status: v0.1 in development">
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/overview-dark.png">
    <img src="docs/images/overview-light.png" alt="The Sokmo fleet overview: site health, deploys per day, servers and the audit diary" width="900">
  </picture>
</p>

*Sokmo* means "always" in the Kelantan dialect of Malay, as in *always up*.

> [!WARNING]
> Sokmo is in active development and has not yet been used against a real server. Do not run it in production yet. The first public release is v0.2; see the [roadmap](#roadmap).

## Why Sokmo

- **Built for Laravel.** Laravel for Rust and Laravel for Go first, Laravel PHP next. Sokmo knows how each one builds, migrates, runs its queue workers and scheduler, and answers its `/up` health check.
- **Your servers, no Docker.** A DigitalOcean droplet, a Hetzner or AWS server, or any x86-64 VPS running Ubuntu 24.04 or 26.04 LTS. Apps run under systemd behind Caddy, with PostgreSQL 17, 18 or 19 (18 by default) on the same machine, and its minor releases install themselves.
- **Deploys that check themselves.** Every release is health-checked on `/up` after it goes live. If the check fails, Sokmo puts the last good release back on its own and records why.
- **Made for agents too.** A built-in [MCP](https://modelcontextprotocol.io) server lets coding agents list sites, read logs, deploy, roll back and restart, with scoped tokens and every call in the audit log.
- **One binary.** The panel is built with Laravel for Rust and Inertia React, and ships as a single binary.

## Features

| Area | What you get |
|---|---|
| Servers | Provision an Ubuntu 24.04 or 26.04 LTS server over SSH in eight idempotent steps: packages, a locked-down `sokmo` login account, key-only SSH, PostgreSQL (17, 18 or 19, with automatic minor updates), ufw and fail2ban, Caddy with automatic HTTPS, and the Sokmo agent: the panel then logs in as `sokmo`, whose only root power is the signed `sokmo-agent` program from apt.sokmo.io, kept current on every server. Host keys are pinned. CPU, memory and disk are measured. |
| Sites | Laravel for Rust and Go sites, each with its own Unix user (sites cannot read each other's files), memory and task limits, systemd units, queue workers, scheduler and PostgreSQL database. A `.env` editor that never sends values back to the browser. |
| Deploys | Build in GitHub Actions and deploy the artifact through a GitHub App. Each deploy is a timeline of steps with live logs, a `/up` check and an automatic rollback. Deploy, roll back and restart by hand from the panel too. |
| Health | `/up` checked every minute, a 90-day uptime history, and alerts when a site goes down or a disk fills up. |
| Notifications | Email, Slack, Discord, Telegram and webhooks. |
| Agents (MCP) | `list_servers`, `list_sites`, `site_status`, `deploy_log`, `app_log`, `deploy_site`, `rollback_site` and `restart_daemon`, behind read or deploy tokens. See [`docs/mcp.md`](docs/mcp.md). |
| Accounts | Teams, two-factor authentication, and a diary (audit log) of every change made by a person, an agent or Sokmo itself. |
| Interface | A dense, keyboard-friendly dark interface, with a light theme. |

## How a deploy works

```
git push ─▶ GitHub Actions builds a release ─▶ Sokmo downloads the artifact
         ─▶ migrate ─▶ switch `current` ─▶ restart units ─▶ check /up
                                                  ├─ ok:   the release is live
                                                  └─ fail: roll back to the last good release
```

The build workflows for Laravel for Rust and Go apps are in [`ops/github-actions/`](ops/github-actions/). Everything Sokmo runs on a server is in [`ops/`](ops/README.md), and each script and template there can also be read or run by hand.

## Run it locally

Requirements: Rust 1.99 or later, Node.js with npm, and PostgreSQL.

```shell
git clone https://github.com/sokmo-io/sokmo.git
cd sokmo
cp .env.example .env          # set DATABASE_URL to your local PostgreSQL
npm install
cargo run -- key:generate
cargo run -- migrate
cargo run -- db:seed          # optional: a demo team with servers, sites and deploys
npm run dev                   # the server, the queue worker and Vite together
```

Open <http://localhost:8000>. With the demo data, sign in as `asyraf@example.com` with the password `password`.

Sokmo's own settings (health check timing, disk alerts, the panel's IP for fail2ban, notification timeouts) are the `SOKMO_*` keys in [`.env.example`](.env.example), each with a comment.

## Development

| Task | Command |
|---|---|
| Rust tests | `cargo test --workspace` |
| Rust lint and format | `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt` |
| Frontend types | `npm run types:check` |
| Frontend lint and format | `npm run check` (`npm run check:fix` to fix) |
| Frontend build | `npm run build` |

CI runs all of these, plus shellcheck on the server scripts and `systemd-analyze verify` on the rendered unit templates.

The code is a Cargo workspace:

| Path | What it holds |
|---|---|
| `src/`, `resources/js/` | The panel: Laravel for Rust handlers, models and jobs, and the Inertia React pages |
| `crates/sokmo-engine` | The deploy and provision engine: plans, SSH, steps and rollback |
| `crates/sokmo-mcp` | The MCP server and its tools |
| `crates/sokmo-github` | The GitHub App client for artifacts and webhooks |
| `ops/` | Provision scripts, health checks, systemd and Caddy templates, and the installer |
| `site/` | The sokmo.io website |
| `design/` | The logo and the icon set |

## Roadmap

| Version | Scope |
|---|---|
| **v0.1** (in development) | Laravel for Rust and Go on one Ubuntu 24.04 or 26.04 LTS server; provisioning, sites, and deploys from GitHub Actions with a health-checked rollback; `.env` editor, systemd units, scheduler and PostgreSQL; MCP read, deploy, rollback and restart; 2FA and an audit log |
| **v0.2** (first public release) | Laravel PHP sites, backups to S3-compatible storage with restore, monitoring and alerts, DigitalOcean droplets from the API, a one-line installer and self-update, and the rest of the MCP tools |
| **v0.3** | Several servers per site with a load balancer, a preview environment for each pull request, and teams with roles |

Details are in [`docs/roadmap.md`](docs/roadmap.md).

## Documentation

| Document | What it covers |
|---|---|
| [`docs/prd/sokmo-v0.1.md`](docs/prd/sokmo-v0.1.md) | Product requirements for the first version |
| [`docs/architecture.md`](docs/architecture.md) | How the panel, the servers and a deploy fit together |
| [`docs/mcp.md`](docs/mcp.md) | The MCP tools and how tokens authorize them |
| [`ops/README.md`](ops/README.md) | Every script and template that runs on a server |
| [`docs/decisions/`](docs/decisions/) | The decisions made so far, and why |
| [`design/logo/`](design/logo/) | The logo, its colours and how to use it |

## Security

Please do not open a public issue for a security problem. Report it privately through [GitHub security advisories](https://github.com/sokmo-io/sokmo/security/advisories/new).

## License

Sokmo is open-source software under the [MIT licence](LICENSE). Copyright (c) 2026 Asyraf Hussin.
