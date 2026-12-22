# Roadmap

> Updated 2026-12-22. Each version is published only after it has been used on real apps. Each item is tracked as an issue on the [roadmap board](https://github.com/orgs/sokmo-io/projects/2).

## v0.1: own use

- Laravel for Rust and Go apps on Ubuntu 24.04 or 26.04 LTS servers
- Provision, sites, deploy from GitHub Actions with a health-checked rollback
- Site tabs: logs (live), environment (Config and Secret), database, queue (failed jobs), settings
- Separate database servers: servers are App + database, App only or Database only, and a site can use a database server (in progress)
- MCP for agents, with OAuth sign-in or access tokens (read, deploy, admin)
- Accounts with passkeys and 2FA, teams, and an audit log (the Diary)

## v0.2: first public release (PHP, backups and the installer ship together)

- Laravel PHP sites (php-fpm, Composer, `artisan migrate`, workers, scheduler)
- Backups: scheduled `pg_dump` to S3-compatible storage (DigitalOcean Spaces), with restore
- Monitoring: CPU, memory and disk, plus `/up` alerts
- Create droplets through the DigitalOcean API
- A one-line installer and self-update for the panel
- The rest of the MCP tools

## v0.3

- Several servers per site, with a load balancer
- Preview environments for each pull request
- Teams and roles

## Sokmo Cloud (after v0.2 is stable)

- A panel hosted by us; customers connect their own servers (they still pay their own VPS provider)
- Monthly subscription per connected server (Stripe); pricing TBD
- The same code as the open-source version; the code has no paid-only features
- Needs first: teams and roles, per-team encryption of SSH keys, billing, usage limits, status page, and backups of the panel itself

## Mobile app (later)

- A native app for Android and iOS: status, deploys, rollback and push notifications ([#168](https://github.com/sokmo-io/sokmo/issues/168))
- In the App Store and Google Play for Sokmo Cloud. If you host your own panel, you build the app from the same open source code
- Needs first: a versioned API
