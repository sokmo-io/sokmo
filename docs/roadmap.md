# Roadmap

> Draft, 2026-12-19. Each version is published only after it has been used on real apps.

## v0.1: own use

- Laravel for Rust and Go apps on one Ubuntu 24.04 server
- Provision, sites, deploy from GitHub Actions with a health-checked rollback
- `.env` editor, systemd units, scheduler cron, PostgreSQL databases
- MCP: read tools plus deploy, rollback and restart
- One owner account with 2FA, and an audit log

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
