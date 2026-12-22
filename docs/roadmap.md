# Roadmap

> Updated 2026-12-22. Each version is published only after it has been used on real apps. Each item is tracked as an issue on the [roadmap board](https://github.com/orgs/sokmo-io/projects/2).

## v0.1: own use

- Laravel for Rust and Go apps on Ubuntu 24.04 or 26.04 LTS servers
- Provision, sites, deploy from GitHub Actions with a health-checked rollback
- Site tabs: logs (live), environment (Config and Secret), database, queue (failed jobs), settings
- Separate database servers: servers are App + database, App only or Database only, and a site can use a database server
- MCP for agents, with OAuth sign-in or access tokens (read, deploy, admin)
- Accounts with passkeys and 2FA, teams with invitations and roles, and an audit log (the Diary)

## v0.2: first public release (PHP, backups and the installer ship together)

- Laravel PHP sites (php-fpm, Composer, `artisan migrate`, workers, scheduler)
- Backups to S3-compatible storage, with a restore test every week ([#5](https://github.com/sokmo-io/sokmo/issues/5))
- Work that keeps running on the server when the panel is away ([#172](https://github.com/sokmo-io/sokmo/issues/172))
- Monitoring: CPU, memory and disk, plus `/up` alerts
- Public status pages for sites ([#87](https://github.com/sokmo-io/sokmo/issues/87))
- Create droplets through the DigitalOcean API
- A one-line installer and self-update for the panel
- The rest of the MCP tools

## v0.3

- Deploys without a gap: the new release starts beside the old one ([#173](https://github.com/sokmo-io/sokmo/issues/173))
- Watch a new release and go back when visitors see errors ([#174](https://github.com/sokmo-io/sokmo/issues/174))
- Errors from your app, grouped and linked to the release ([#175](https://github.com/sokmo-io/sokmo/issues/175))
- Log search, with room for each site ([#177](https://github.com/sokmo-io/sokmo/issues/177))
- Several servers per site, with a load balancer ([#10](https://github.com/sokmo-io/sokmo/issues/10))
- Preview environments for each pull request ([#11](https://github.com/sokmo-io/sokmo/issues/11))
- Custom roles ([#167](https://github.com/sokmo-io/sokmo/issues/167))

## Later

- Put one site's database back to a chosen minute ([#178](https://github.com/sokmo-io/sokmo/issues/178))
- Follow one request from the visitor to the database ([#179](https://github.com/sokmo-io/sokmo/issues/179))
- SSH access that ends by itself ([#180](https://github.com/sokmo-io/sokmo/issues/180))
- Choose the web server at install: Caddy, Nginx or [Pitu](https://github.com/sokmo-io/pitu), our own server in Rust ([#52](https://github.com/sokmo-io/sokmo/issues/52))

## Sokmo Cloud (after v0.2 is stable)

- A panel hosted by us; customers connect their own servers (they still pay their own VPS provider)
- Monthly subscription per connected server (Stripe); pricing TBD
- The same code as the open-source version; the code has no paid-only features
- Needs first: teams and roles, per-team encryption of SSH keys, billing, usage limits, status page, and backups of the panel itself

## Mobile app (later)

- A native app for Android and iOS: status, deploys, rollback and push notifications ([#168](https://github.com/sokmo-io/sokmo/issues/168))
- In the App Store and Google Play for Sokmo Cloud. If you host your own panel, you build the app from the same open source code
- Needs first: a versioned API
