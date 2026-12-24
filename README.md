<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/banner-dark.png">
    <source media="(prefers-color-scheme: light)" srcset="docs/images/banner-light.png">
    <img src="docs/images/banner-light.png" alt="Sokmo: a site with its health, uptime and last deploy on a desktop, and the site list on a phone" width="900">
  </picture>
</p>

<p align="center">
  <strong>An open-source, self-hosted server panel for Laravel apps in PHP, Rust and Go</strong>, with health-checked deploys and rollbacks that happen by themselves.
</p>

<p align="center">
  <a href="https://github.com/sokmo-io/sokmo/actions/workflows/ci.yml"><img src="https://github.com/sokmo-io/sokmo/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-028779.svg" alt="MIT licence"></a>
  <a href="https://github.com/orgs/sokmo-io/projects/2"><img src="https://img.shields.io/badge/status-v0.2%20in%20development-lightgrey.svg" alt="Status: v0.2 in development"></a>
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
> Sokmo is in active development and not ready for production. The first public release is v0.2.
>
> The newest published `sokmo-agent` is 0.12.0. Laravel PHP sites, Nginx, PostgreSQL 15 and 16, and restoring or testing a backup need 0.15.0, which is in this repository and not published yet.

## Why Sokmo

- **Made for Laravel.** Laravel PHP, Laravel for Rust and Laravel for Go. Sokmo knows how each one builds, migrates, runs its queue workers and scheduler, and answers its `/up` health check.
- **Your own servers, no Docker.** Any x86-64 server on Ubuntu 24.04 or 26.04 LTS: DigitalOcean, Hetzner, AWS or your own. Apps run under systemd behind Caddy or Nginx, with PostgreSQL on the same machine or on a separate database server.
- **Deploys that check themselves.** Every release is checked on `/up` once it is live. If the check fails because of the new release, Sokmo puts the last good release back and tells you why. If the server itself has the problem, such as a full disk, the new release stays, because the old one would fail too.
- **Ready for coding agents.** A built-in [MCP](https://modelcontextprotocol.io) server lets Claude Code, Codex and other agents read logs, check queues, deploy and roll back. They connect with the URL and a browser sign-in, and every call is recorded.
- **Secure by default.** Each site runs as its own Unix user. The panel's only root access is a small, signed agent. Owners and admins sign in with a passkey or a second factor.

## Features

**Servers**
- Connect a server with one install command. Sokmo detects the provider, checks the machine, and confirms you can still log in before it turns password login off.
- Or let Sokmo create a droplet in your own DigitalOcean account. You pick the region and size and see the monthly price first; the droplet then connects itself.
- Or make an app server and a database server together, in the same region and private network, and follow both on one page.
- Or connect two servers that you have already, one for your sites and one for their databases. Sokmo proves a private network between them before it uses it, and encrypts the connection without one.
- Eight repeatable setup steps with live output: packages, a locked-down login account, key-only SSH, PostgreSQL 15 to 19 with automatic minor updates, a firewall with fail2ban, Caddy or Nginx with automatic HTTPS, and the Sokmo agent.
- Server roles: **App + database** on one machine, or separate **App** and **Database** servers on a private network.
- One place for everything on a server: how busy and how full it is over time, its sites, databases, backups, access and updates.
- **Security** of a server: 14 checks once an hour, each with what was seen, why it matters and its source. A risk that is there on purpose can be accepted until a day. See [`docs/security-checks.md`](docs/security-checks.md).
- Per-server alerts for sustained high CPU load, high memory use and low disk space, with a message on recovery.

**Sites**
- Pick a repository and branch from GitHub. Sokmo reads what the app is and what it uses, such as its PHP version, queue and scheduler, and fills in the form.
- Every site has its own Unix user, memory limits, web service, queue workers, scheduler and database.
- Tabs for **Logs** (live, for the web server, workers and scheduler), **Environment** (Config values you can reveal, Secrets that stay hidden), **Database** (size, tables and an SSH tunnel) and **Queue** (pending, running and failed jobs, with retry).
- **PHP** 8.3 to 8.6 for each site. Change the version, memory, processes, upload size and time limits of a live site: Sokmo tries the new values beside the running site first, and shows what the site really used in the last 7 days.
- Encrypted database backups to your own S3-compatible bucket, on a schedule or by hand. Restore one from the panel, and let Sokmo prove every week that the newest one can be restored. See [`docs/backups.md`](docs/backups.md).
- Public status pages with uptime and incidents, on your own domain. See [`docs/status-pages.md`](docs/status-pages.md).
- Projects that group sites and servers, and one search over all of them.
- SSH access per site for team members. Remove a person once, and Sokmo takes their keys off every site. A server that does not answer gets the change when it is back.

**Deploys**
- Push to deploy: GitHub Actions builds the release, and Sokmo deploys it through a GitHub App after checking the artifact's digest.
- Each deploy is a timeline of steps with live output, a health check and an automatic rollback.
- Deploy, roll back or restart by hand, from a desktop or a phone.

**Agents (MCP)**
- Read, Deploy and Admin access, by OAuth sign-in or an access token.
- Tools for servers, sites, logs, deploys, rollbacks, restarts, environment keys, queues, repositories and DNS checks. See [`docs/mcp.md`](docs/mcp.md).

**Team and accounts**
- Teams, passkeys (including passwordless sign-in), and authenticator codes with recovery codes.
- The Diary: a plain-language record of every change made by a person, an agent or Sokmo itself.
- Notifications by email, Slack, Discord, Telegram and webhooks, with quiet hours, a daily summary and a second alert when nobody reacts.
- Light, dark, dim and black themes, designed for phones as well as desktops.

## How a deploy works

```
git push ─▶ GitHub Actions builds the release ─▶ Sokmo downloads and verifies it
         ─▶ migrate ─▶ switch to the new release ─▶ restart services ─▶ check /up
                                                           ├─ healthy: the release is live
                                                           └─ failing: back to the last good release,
                                                              unless the server is the cause or there is none
```

The build workflows for Laravel PHP, Rust and Go apps are in [`ops/github-actions/`](ops/github-actions/). Every script and template Sokmo runs on a server is in [`ops/`](ops/README.md), readable and runnable by hand. [`docs/architecture.md`](docs/architecture.md) explains how the panel, the agent and the servers fit together.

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
cargo run -- sokmo:install    # your account: name, email, team and password
npm run dev                   # the server, three queue workers and Vite together
```

Open <http://localhost:8000> and sign in. Sokmo first asks you for a passkey or an authenticator app, and then shows your empty panel.

Or, in place of `sokmo:install`, a demo team:

```shell
cargo run -- db:seed          # servers, sites and deploys to look at
cargo run -- db:seed fleet    # optional: a large team too, with 20 servers and 400 sites
```

With the demo data, sign in as `asyraf@example.com` with the password `password`.

To connect a real server, the panel needs a public `https://` address in `APP_URL`. It also needs the scheduler for health checks and backups, and `npm run dev` does not start it. Run `cargo run -- schedule:work` in a second terminal. Leave it off with the demo data: those sites do not exist, so the checks could show them as down.

Sokmo's own settings are the `SOKMO_*` keys in [`.env.example`](.env.example), each with a comment.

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
| `ops/` | Setup scripts, health checks, and systemd, PHP-FPM, Caddy and Nginx templates |
| `design/` | The logo, the icon set and this banner (the website lives in [sokmo-io/website](https://github.com/sokmo-io/website)) |

## Roadmap

| Version | Scope |
|---|---|
| **v0.1** (done) | Laravel for Rust and Go, server setup and roles, health-checked deploys, site tabs, MCP with OAuth, passkeys and the Diary |
| **v0.2** (in development, first public release) | Laravel PHP with settings for each site, Caddy or Nginx, backups with restore and a weekly test, status pages, servers created through the DigitalOcean API, a one-line installer and one-click updates |
| **v0.3** | Move your app in: MySQL and MariaDB beside PostgreSQL, Redis, uploads in the backups, any Git address with a deploy key, builds on your own server |
| **v0.3.5** | More Git providers, a separate build server, domains through Cloudflare, and more control over each site |
| **v0.4** | Servers from more providers, several servers for one site with a load balancer, preview environments |
| **v0.5** | Custom roles, log search, errors from your app |

Every planned feature is an issue on the public [roadmap board](https://github.com/orgs/sokmo-io/projects/2), also grouped [by version](https://github.com/orgs/sokmo-io/projects/2/views/3). What has shipped is in the [changelog](CHANGELOG.md).

## Documentation

| Document | What it covers |
|---|---|
| [Architecture](docs/architecture.md) | The panel, the agent, the servers and a deploy |
| [Rust, Go and PHP versions](docs/build-versions.md) | Pinning and raising the version that builds an app |
| [Connect servers](docs/connect-servers.md) | What a server needs, and what happens to programs that run there already |
| [The domains of a site](docs/domains.md) | The main domain, redirects, and what to do when `www` and the bare domain change places |
| [Backups](docs/backups.md) | Backing up databases on a schedule, what gets deleted, the key that opens a backup, and restoring by hand |
| [The security checks of a server](docs/security-checks.md) | The 14 checks, who recommends them, and what is left out |
| [What your panel sends out](docs/connections.md) | Every connection to the outside, why it is made and how to turn it off |
| [What your panel keeps](docs/data.md) | How long each kind of data stays, and what is left after a site or a person is removed |
| [Versions that get fixes](docs/supported-versions.md) | Which versions get fixes, and the list of parts in each release |
| [Status pages](docs/status-pages.md) | Public pages with uptime and incidents, and what they never show |
| [MCP](docs/mcp.md) | Connecting agents and the tools they can use |
| [Notifications](docs/notifications.md) | Channels, quiet hours, the daily summary and the sign of life |
| [Mail for the panel](docs/mail.md) | Sending invitations and alerts by email |
| [Server scripts](ops/README.md) | Every script and template that runs on a server |
| [Checking the layout](docs/responsive.md) | Finding layout problems on phones, tablets and zoomed pages |
| [Decisions](docs/decisions/) | The design decisions so far, and why |
| [Changelog](CHANGELOG.md) | What has changed, including each agent version |

## Contributing

Bug reports, ideas and pull requests are welcome. Read the [contributing guide](https://github.com/sokmo-io/.github/blob/main/CONTRIBUTING.md), and ask questions in [Discussions](https://github.com/sokmo-io/sokmo/discussions).

Never send us a copy of a database or raw logs, not even in private: they hold data of your users. The error message and the few lines around it are enough, without names, addresses, keys and domains.

To report a security problem, use [private reporting](https://github.com/sokmo-io/sokmo/security/advisories/new), never a public issue. See the [security policy](SECURITY.md).

## License

Sokmo is open-source software under the [MIT licence](LICENSE).
