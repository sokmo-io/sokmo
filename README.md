<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/banner-dark.png">
    <source media="(prefers-color-scheme: light)" srcset="docs/images/banner-light.png">
    <img src="docs/images/banner-light.png" alt="Sokmo: your servers, your apps, one panel. Deploy Laravel apps in PHP, Rust and Go. Free and open source." width="900">
  </picture>
</p>

# Sokmo

[![CI](https://github.com/sokmo-io/sokmo/actions/workflows/ci.yml/badge.svg)](https://github.com/sokmo-io/sokmo/actions/workflows/ci.yml) [![MIT licence](https://img.shields.io/badge/licence-MIT-028779.svg)](LICENSE)

Sokmo is a self-hosted server panel for Laravel applications. It sets up Ubuntu servers over SSH, deploys applications from GitHub and monitors their health. It supports Laravel (PHP), Laravel for Rust and Laravel for Go.

Applications run as systemd services behind Nginx or Caddy, without containers. A small agent on each server performs the tasks that need root access.

[Website](https://sokmo.io) · [User guide](https://sokmo.io/docs/) · [Developer documentation](docs/README.md) · [Roadmap](docs/roadmap.md) · [Changelog](CHANGELOG.md)

> [!WARNING]
> Sokmo is under development and is not ready for production. Nobody outside the project has reviewed its security yet.
> The first public release will be 1.0.

## Features

- **Servers:** setup of existing servers and new DigitalOcean droplets, with key-only SSH, a firewall and fail2ban. Sites can also run on the [same server as Sokmo](docs/connect-servers.md#the-same-server-as-sokmo)
- **Deployments:** [builds on your own server](docs/builds.md) for Laravel (PHP), also with a React, Vue or Svelte frontend, or with GitHub Actions, health checks and automatic rollback
- **Sites:** live logs, environment variables, queue workers, scheduled tasks, PHP 8.3 to 8.6 with settings and extensions, and SSH access
- **Databases:** PostgreSQL, MySQL or MariaDB, on the application server or a separate database server
- **[Redis](docs/redis.md):** a separate Redis for each site, for the cache and the queue, and Laravel Horizon in place of the usual queue workers
- **[Backups](docs/backups.md):** encryption on the server, storage in your own S3-compatible bucket and weekly restore tests
- **Monitoring:** health checks, server metrics and [status pages](docs/status-pages.md)
- **[Notifications](docs/notifications.md):** email, Slack, Discord, Telegram and webhooks
- **Security:** a separate Linux account for each site by default, [hourly server checks](docs/security-checks.md) and optional [request protection](docs/protection.md)
- **Teams:** roles, passkeys, two-factor authentication and an audit log
- **[MCP server](docs/mcp.md):** access to logs, deployments and rollbacks for AI clients, with permissions

## How deployments work

1. The server downloads the build from GitHub, or builds the app itself, and unpacks the release next to the current one.
2. Sokmo runs the database migrations. If one fails, the deployment stops and the current release stays active.
3. For Laravel (PHP), Sokmo starts the new release beside the current one and requests its health check path. If it does not answer, the deployment stops and visitors never see it. A server with very little free memory leaves this step out.
4. The site switches to the new release.
5. Sokmo requests the health check path (`/up` by default) on the server itself, then at the public address of the site.

If this last health check fails, Sokmo restores the previous release, unless the server itself has a problem, such as a full disk, or the new release works and only the way to it is broken, such as a DNS record that leads elsewhere. A rollback does not reverse database migrations, so write them to work with the previous release as well.

## Limitations

- Managed servers must run Ubuntu 24.04 or 26.04 on x86-64. See the [server requirements](docs/connect-servers.md#what-the-server-needs).
- Repositories must be hosted on GitHub.
- Backups of MySQL and MariaDB cannot be restored from the panel yet. A server has one of the two, not both.
- Backups contain databases only, not uploaded files.

## Try the demo

With [Docker](https://docs.docker.com/get-started/get-docker/), one command opens Sokmo with example servers and sites. It connects to no server and needs no account.

```shell
docker run --rm -p 127.0.0.1:8000:8000 -e SOKMO_DEMO=true ghcr.io/sokmo-io/sokmo:next
```

Open <http://localhost:8000>. Press Ctrl+C to end the demo and remove its data. The [guide](https://sokmo.io/docs/try-sokmo) says what to look at.

Without `SOKMO_DEMO` the same image opens an empty panel of your own, which keeps its data in a volume and connects to your servers: see [Run the panel in Docker](docs/docker.md).

## Install it on a server

There is no stable release yet. To test a candidate, take an empty server with Ubuntu 24.04 or 26.04 and name a tag from the [releases](https://github.com/sokmo-io/sokmo/releases), such as `v0.2.0-rc.17`:

```shell
curl -fsSL https://sokmo.io/install.sh | sudo bash -s -- --version <tag>
```

The [installation guide](https://sokmo.io/docs/install) explains each question.

## Running Sokmo locally

To run Sokmo from source, you need Rust 1.99 or later, Node.js 24.11 (or 26 and later) and PostgreSQL.

```shell
git clone https://github.com/sokmo-io/sokmo.git
cd sokmo
cp .env.example .env          # set DATABASE_URL
npm install
cargo run -- key:generate
cargo run -- migrate
cargo run -- db:seed          # demo data
npm run dev
```

Open <http://localhost:8000> and sign in as `asyraf@example.com` with the password `password`. The first sign-in requires a passkey or an authenticator app.

For an empty panel with your own account, replace `cargo run -- db:seed` with `cargo run -- sokmo:install`. You can then [connect a server](docs/README.md#connecting-a-server-to-a-local-panel).

## Contributing

Read the [contributing guide](https://github.com/sokmo-io/.github/blob/main/CONTRIBUTING.md) before opening a pull request. [Architecture](docs/architecture.md) and [Design decisions](docs/decisions/) describe how Sokmo works. Use [Discussions](https://github.com/sokmo-io/sokmo/discussions) for questions.

Set `DATABASE_URL` in `.env.testing` to a separate test database, then run the checks:

```shell
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
npm run types:check
npm run check
npx vp test run
```

[AGENTS.md](AGENTS.md#commands) lists every check.

## Security

[Report a vulnerability privately](https://github.com/sokmo-io/sokmo/security/advisories/new). See the [security policy](SECURITY.md).

## Licence

Sokmo is released under the [MIT licence](LICENSE).
