# Roadmap

> Updated 2026-12-23. Each version is published only after it has been used on real apps. Each item is tracked as an issue on the [roadmap board](https://github.com/orgs/sokmo-io/projects/2).

## v0.1: own use (done)

- Laravel for Rust and Go apps on Ubuntu 24.04 or 26.04 LTS servers
- Provision, sites, deploy from GitHub Actions with a health-checked rollback
- Site tabs: logs (live), environment (Config and Secret), database, queue (failed jobs), settings
- Separate database servers: servers are App + database, App only or Database only, and a site can use a database server
- MCP for agents, with OAuth sign-in or access tokens (read, deploy, admin)
- Accounts with passkeys and 2FA, teams with invitations and roles, and an audit log (the Diary)

## v0.2: first public release (PHP, backups and the installer ship together)

- Laravel PHP sites (php-fpm, Composer, `artisan migrate`, workers, scheduler), PHP 8.3 to 8.6 for each site ([#4](https://github.com/sokmo-io/sokmo/issues/4))
- PHP settings for each site, with what the site really used beside them ([#316](https://github.com/sokmo-io/sokmo/issues/316)), and PHP extensions ([#361](https://github.com/sokmo-io/sokmo/issues/361))
- Caddy or Nginx, chosen when you add a server ([#52](https://github.com/sokmo-io/sokmo/issues/52), [#373](https://github.com/sokmo-io/sokmo/issues/373))
- A new site filled in from its repository ([#237](https://github.com/sokmo-io/sokmo/issues/237))
- Backups to S3-compatible storage, with a restore test every week ([#5](https://github.com/sokmo-io/sokmo/issues/5))
- Deploys without a gap: the new release starts beside the old one ([#173](https://github.com/sokmo-io/sokmo/issues/173))
- Work that keeps running on the server when the panel is away ([#172](https://github.com/sokmo-io/sokmo/issues/172))
- Monitoring: CPU, memory and disk, plus `/up` alerts
- Site logs as one live stream, instead of asking the server every few seconds ([#294](https://github.com/sokmo-io/sokmo/issues/294))
- Public status pages for sites ([#87](https://github.com/sokmo-io/sokmo/issues/87))
- Create droplets through the DigitalOcean API
- A one-line installer and self-update for the panel
- The rest of the MCP tools

## v0.3: any repository, more control

- Code from any Git provider: GitLab, Bitbucket, Gitea and Forgejo, or any Git address with a deploy key and a Webhook URL ([#40](https://github.com/sokmo-io/sokmo/issues/40))
- Builds on your own server or a build server, without a workflow file ([#39](https://github.com/sokmo-io/sokmo/issues/39))
- MySQL and MariaDB beside PostgreSQL ([#50](https://github.com/sokmo-io/sokmo/issues/50))
- Move a site to another server ([#455](https://github.com/sokmo-io/sokmo/issues/455)), and bring an existing app in step by step ([#454](https://github.com/sokmo-io/sokmo/issues/454))
- Point a domain at a site through Cloudflare in one press ([#240](https://github.com/sokmo-io/sokmo/issues/240))
- More control over each site: web server settings ([#326](https://github.com/sokmo-io/sokmo/issues/326)), your own steps in a deploy ([#325](https://github.com/sokmo-io/sokmo/issues/325)), background processes, limits, a password, a pause
- Pages that update at once and cost nothing when nobody looks ([#46](https://github.com/sokmo-io/sokmo/issues/46)), over one shared connection to each server ([#47](https://github.com/sokmo-io/sokmo/issues/47))
- Run one command from the site page ([#210](https://github.com/sokmo-io/sokmo/issues/210))

## v0.4: more servers and providers

- Create servers at more providers ([#276](https://github.com/sokmo-io/sokmo/issues/276))
- Several servers per site, with a load balancer ([#10](https://github.com/sokmo-io/sokmo/issues/10))
- Preview environments for each pull request ([#11](https://github.com/sokmo-io/sokmo/issues/11))
- Copy a site, for staging or to try a change ([#208](https://github.com/sokmo-io/sokmo/issues/208))
- Bring a site from a server Sokmo does not manage ([#247](https://github.com/sokmo-io/sokmo/issues/247))

## v0.5: see more, bigger teams

- Custom roles ([#167](https://github.com/sokmo-io/sokmo/issues/167))
- Watch a new release and go back when visitors see errors ([#174](https://github.com/sokmo-io/sokmo/issues/174))
- Errors from your app, grouped and linked to the release ([#175](https://github.com/sokmo-io/sokmo/issues/175))
- Log search, with room for each site ([#177](https://github.com/sokmo-io/sokmo/issues/177))
- A terminal in the browser, as the site's own user ([#43](https://github.com/sokmo-io/sokmo/issues/43))
- What companies ask for: exports, time limits for data, privacy ([#257](https://github.com/sokmo-io/sokmo/issues/257))

## Later

- Put one site's database back to a chosen minute ([#178](https://github.com/sokmo-io/sokmo/issues/178))
- Follow one request from the visitor to the database ([#179](https://github.com/sokmo-io/sokmo/issues/179))
- SSH access that ends by itself ([#180](https://github.com/sokmo-io/sokmo/issues/180))
- [Pitu](https://github.com/sokmo-io/pitu), our own web server in Rust, as a third choice beside Caddy and Nginx ([#292](https://github.com/sokmo-io/sokmo/issues/292))

## Sokmo Cloud (after v0.2 is stable)

- A panel hosted by us; customers connect their own servers (they still pay their own VPS provider)
- Monthly subscription per connected server (Stripe); pricing TBD
- The same code as the open-source version; the code has no paid-only features
- Needs first: teams and roles, per-team encryption of SSH keys, billing, usage limits, status page, and backups of the panel itself

## Mobile app (later)

- A native app for Android and iOS: status, deploys, rollback and push notifications ([#168](https://github.com/sokmo-io/sokmo/issues/168))
- In the App Store and Google Play for Sokmo Cloud. If you host your own panel, you build the app from the same open source code
- Needs first: a versioned API
