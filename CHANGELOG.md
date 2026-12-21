# Changelog

All notable changes to Sokmo. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).
The panel has no tagged release yet; the server agent (`sokmo-agent`, from apt.sokmo.io) is versioned on its own
and its versions are noted where they changed.

## [Unreleased]

Work towards v0.1. Everything below has been tested end to end on DigitalOcean droplets.

### Servers

- Connect a server with one install command, on Ubuntu 24.04 or 26.04 LTS. The provider is detected
  (DigitalOcean, Hetzner, AWS, Alibaba Cloud and others), a key you already gave the server can be claimed,
  and Sokmo checks you can still log in before it turns passwords off.
- Eight idempotent provisioning steps: packages, a locked-down `sokmo` account, key-only SSH, PostgreSQL 17,
  18 or 19 with automatic minor updates (local only, SCRAM), ufw and fail2ban, Caddy with automatic HTTPS
  (admin API on a private socket), and the agent.
- `sokmo-agent`: the only root power the panel has, installed from the signed repository at apt.sokmo.io and
  kept current on every server.
  - 0.5.0 server tuning; 0.5.1 root SSH stays key-only.
  - 0.6.0 tells server problems from app problems before a rollback.
  - 0.7.0 friendly site user names and sites that share a user.
  - 0.7.1 site accounts cannot reach the cloud metadata service.
  - 0.7.2 Ubuntu 26.04 (OpenSSH 10, sudo-rs).
  - 0.7.3 SSH tunnels to a site's PostgreSQL only.
  - 0.7.4 log reading by cursor, for live logs.
  - 0.7.5 server roles survive upgrades; split-role servers skip absent services.
  - 0.8.0 databases for sites on other servers: grants, pg_hba, ufw and revoke.
- Server roles: App + database, App only, or Database only. A database server opens SSH only and listens on
  its private address.
- Add your SSH key to root from the server page, and remove a server from the panel.

### Sites

- Laravel for Rust and Go sites, picked from your GitHub repositories and branches.
- Each site runs as its own Unix user with memory and task limits; site names (like `shop-api`) name the
  folder and the systemd units.
- Site tabs: Overview, Deployments, Logs (live, coloured, smooth with long logs), Environment (Config values
  you can reveal and Secrets that stay hidden), Database (size, tables, an SSH tunnel), Queue (pending,
  running and failed jobs, with retry and delete) and Settings.
- Developer SSH access per site, revoked instantly.
- A site can keep its database on a database server, reached over the private network (or over the internet
  with TLS), with access limited to the app server's address.

### Deploys

- Build in GitHub Actions and deploy through a GitHub App; a push deploys when its build succeeds.
- Artifacts are downloaded in parallel ranges and their digest is verified.
- Each release is checked on `/up`; a failing release is rolled back by itself, and Sokmo says so when the
  old release is failing too. Interrupted deploys and setups are recovered.

### Agents (MCP)

- A built-in MCP server with read, deploy and admin tools: servers, sites, logs, deploys, rollbacks,
  restarts, environment keys, queues, repositories, DNS checks and creating sites.
- Sign in with OAuth from Claude Code, Codex and Claude, or use an access token.

### Accounts and interface

- Teams, passkeys (including passwordless sign-in), two-factor authentication required for owners and
  admins, and a Diary (audit log) written in plain sentences.
- Light, dark, dim and black themes; a phone layout with bottom tabs and sheets.
