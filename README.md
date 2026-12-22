<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/banner-dark.png">
    <source media="(prefers-color-scheme: light)" srcset="docs/images/banner-light.png">
    <img src="docs/images/banner-light.png" alt="Sokmo: the site list on a desktop and a site page on a phone" width="900">
  </picture>
</p>

<p align="center">
  <strong>An open-source, self-hosted server panel for Laravel apps</strong>, with health-checked deploys and rollbacks that happen by themselves.
</p>

<p align="center">
  <a href="https://github.com/sokmo-io/sokmo/actions/workflows/ci.yml"><img src="https://github.com/sokmo-io/sokmo/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-028779.svg" alt="MIT licence"></a>
  <a href="https://github.com/orgs/sokmo-io/projects/2"><img src="https://img.shields.io/badge/status-v0.1%20in%20development-lightgrey.svg" alt="Status: v0.1 in development"></a>
</p>

<p align="center">
  <a href="#features">Features</a> ·
  <a href="#how-a-deploy-works">How it works</a> ·
  <a href="#run-it-locally">Run it locally</a> ·
  <a href="https://github.com/orgs/sokmo-io/projects/2">Roadmap</a> ·
  <a href="docs/mcp.md">MCP</a> ·
  <a href="https://sokmo.io">sokmo.io</a>
</p>

> [!WARNING]
> Sokmo is in active development and not ready for production. Every feature is tested end to end on real servers, but the first public release is v0.2.

## Why Sokmo

- **Made for Laravel.** Laravel for Rust and Laravel for Go today, Laravel PHP next. Sokmo knows how each one builds, migrates, runs its queue workers and scheduler, and answers its `/up` health check.
- **Your own servers, no Docker.** Any x86-64 server on Ubuntu 24.04 or 26.04 LTS: DigitalOcean, Hetzner, AWS or your own. Apps run under systemd behind Caddy, with PostgreSQL on the same machine or on a separate database server.
- **Deploys that check themselves.** Every release is checked on `/up` once it is live. If the check fails, Sokmo puts the last good release back and tells you why.
- **Ready for coding agents.** A built-in [MCP](https://modelcontextprotocol.io) server lets Claude Code, Codex and other agents read logs, check queues, deploy and roll back. They connect with the URL and a browser sign-in, and every call is recorded.
- **Secure by default.** Each site runs as its own Unix user. The panel's only root access is a small, signed agent. Owners and admins sign in with a passkey or a second factor.

## Features

<p align="center">
  <img src="docs/images/overview.png" alt="Fleet overview: one site is down and named at the top, with counts of sites up and deploys today, site health by server and runtime, the Diary, and charts of response time, failed checks and deploys per day" width="900">
</p>

**Servers**
- Connect a server with one install command. Sokmo detects the provider, checks the machine, and confirms you can still log in before it turns password login off.
- Eight repeatable setup steps: packages, a locked-down login account, key-only SSH, PostgreSQL 17, 18 or 19 with automatic minor updates, a firewall with fail2ban, Caddy with automatic HTTPS, and the Sokmo agent.
- Server roles: **App + database** on one machine, or separate **App** and **Database** servers on a private network.
- CPU, memory and disk measured on every server, with an alert when a disk fills up.

<p align="center">
  <img src="docs/images/server.png" alt="A server page: CPU, memory, disk, load and uptime, with charts of the last 24 hours" width="900">
</p>

**Sites**
- Pick a repository and branch from GitHub. The site's name, such as `shop-api`, also names its folder and services.
- Every site has its own Unix user, memory limits, web service, queue workers, scheduler and database.
- Tabs for **Logs** (live, for the web server, workers and scheduler), **Environment** (Config values you can reveal, Secrets that stay hidden), **Database** (size, tables and an SSH tunnel) and **Queue** (pending, running and failed jobs, with retry).
- SSH access per site for team members, revoked from every server at once.

<p align="center">
  <img src="docs/images/sites.png" alt="The site list: nine sites with their status, recent health checks, response time, last deploy and server; one is down" width="900">
</p>

<p align="center">
  <img src="docs/images/site.png" alt="A site page: the last 60 health checks, 90 days of uptime, a deploy that was rolled back, the releases, and the web, worker and scheduler processes" width="900">
</p>

**Deploys**
- Push to deploy: GitHub Actions builds the release, and Sokmo deploys it through a GitHub App after checking the artifact's digest.
- Each deploy is a timeline of steps with live output, a health check and an automatic rollback.
- Deploy, roll back or restart by hand, from a desktop or a phone.

<p align="center">
  <img src="docs/images/phone.png" alt="Sokmo on a phone: the site list, a deploy that was rolled back, and a server page" width="900">
</p>

**Agents (MCP)**
- Read, Deploy and Admin access, by OAuth sign-in or an access token.
- Tools for servers, sites, logs, deploys, rollbacks, restarts, environment keys, queues, repositories and DNS checks. See [`docs/mcp.md`](docs/mcp.md).

**Team and accounts**
- Teams, passkeys (including passwordless sign-in), and authenticator codes with recovery codes.
- The Diary: a plain-language record of every change made by a person, an agent or Sokmo itself.
- Notifications by email, Slack, Discord, Telegram and webhooks.
- Light, dark, dim and black themes, designed for phones as well as desktops.

## How a deploy works

```
git push ─▶ GitHub Actions builds the release ─▶ Sokmo downloads and verifies it
         ─▶ migrate ─▶ switch to the new release ─▶ restart services ─▶ check /up
                                                           ├─ healthy: the release is live
                                                           └─ failing: roll back to the last good release
```

<p align="center">
  <img src="docs/images/deploy.png" alt="A deploy that failed its health check: the steps from download to rollback, the release that is serving again, and the log with the failing answers" width="900">
</p>

The build workflows for Laravel for Rust and Go apps are in [`ops/github-actions/`](ops/github-actions/). Every script and template Sokmo runs on a server is in [`ops/`](ops/README.md), readable and runnable by hand. [`docs/architecture.md`](docs/architecture.md) explains how the panel, the agent and the servers fit together.

## Run it locally

There is no installer yet; it comes in v0.2. To try Sokmo now, run it from source.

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

Open <http://localhost:8000>. With the demo data, sign in as `asyraf@example.com` with the password `password`. Sokmo's own settings are the `SOKMO_*` keys in [`.env.example`](.env.example), each with a comment.

## Development

| Task | Command |
|---|---|
| Rust tests | `cargo test --workspace` (needs PostgreSQL) |
| Rust lint and format | `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt` |
| Frontend types | `npm run types:check` |
| Frontend lint, format and tests | `npm run check`, `npx vp test run` |
| Frontend build | `npm run build` |

CI runs all of these, plus ShellCheck on the server scripts and `systemd-analyze verify` on the rendered unit files.

| Path | What it holds |
|---|---|
| `src/`, `resources/js/` | The panel: Laravel for Rust handlers, models and jobs, and the Inertia React pages |
| `crates/sokmo-engine` | Deploy and setup plans, SSH and rollback |
| `crates/sokmo-agent` | The root agent installed on every server |
| `crates/sokmo-mcp` | The MCP server and its tools |
| `crates/sokmo-github` | The GitHub App client for artifacts and webhooks |
| `ops/` | Setup scripts, health checks, and systemd and Caddy templates |
| `design/` | The logo, the icon set and this banner (the website lives in [sokmo-io/website](https://github.com/sokmo-io/website)) |

## Roadmap

| Version | Scope |
|---|---|
| **v0.1** (in development) | Laravel for Rust and Go, server setup and roles, health-checked deploys, site tabs, MCP with OAuth, passkeys and the Diary |
| **v0.2** (first public release) | Laravel PHP, S3-compatible storage and backups with restore, a one-line installer and one-click updates, servers created from the DigitalOcean API |
| **v0.3** | Builds without a workflow file, GitLab and other git providers, test and preview addresses, several servers per site |

Every planned feature is an issue on the public [roadmap board](https://github.com/orgs/sokmo-io/projects/2), also grouped [by version](https://github.com/orgs/sokmo-io/projects/2/views/3). What has shipped is in the [changelog](CHANGELOG.md).

## Documentation

| Document | What it covers |
|---|---|
| [Architecture](docs/architecture.md) | The panel, the agent, the servers and a deploy |
| [MCP](docs/mcp.md) | Connecting agents and the tools they can use |
| [Server scripts](ops/README.md) | Every script and template that runs on a server |
| [Decisions](docs/decisions/) | The design decisions so far, and why |
| [Changelog](CHANGELOG.md) | What has changed, including each agent version |

## Contributing

Bug reports, ideas and pull requests are welcome. Read the [contributing guide](https://github.com/sokmo-io/.github/blob/main/CONTRIBUTING.md), and ask questions in [Discussions](https://github.com/sokmo-io/sokmo/discussions).

To report a security problem, use [private reporting](https://github.com/sokmo-io/sokmo/security/advisories/new), never a public issue. See the [security policy](SECURITY.md).

## License

Sokmo is open-source software under the [MIT licence](LICENSE).
