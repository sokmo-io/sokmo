# Roadmap

> Updated 2027-01-02. **The first public release will be 1.0.** Earlier versions are candidates for testing. An item can already be in a candidate while its issue is still open for the remaining work. Each item is tracked as an issue on the [roadmap board](https://github.com/orgs/sokmo-io/projects/2).

## v0.1: own use (done)

- Laravel for Rust and Go apps on Ubuntu 24.04 or 26.04 LTS servers
- Provision, sites, deploy from GitHub Actions with a health-checked rollback
- Site tabs: logs (live), environment (Config and Secret), database, queue (failed jobs), settings
- Separate database servers: servers are App + database, App only or Database only, and a site can use a database server
- MCP for agents, with OAuth sign-in or access tokens (read, deploy, admin)
- Accounts with passkeys and 2FA, teams with invitations and roles, and an audit log (the Diary)

## v0.2: PHP, backups and the installer (candidates are out)

- Laravel PHP sites (php-fpm, Composer, `artisan migrate`, workers, scheduler), PHP 8.3 to 8.6 for each site ([#4](https://github.com/sokmo-io/sokmo/issues/4))
- PHP settings for each site, with what the site really used beside them ([#316](https://github.com/sokmo-io/sokmo/issues/316)), and PHP extensions ([#361](https://github.com/sokmo-io/sokmo/issues/361))
- Caddy or Nginx, chosen when you add a server ([#52](https://github.com/sokmo-io/sokmo/issues/52), [#373](https://github.com/sokmo-io/sokmo/issues/373))
- A new site filled in from its repository ([#237](https://github.com/sokmo-io/sokmo/issues/237))
- Backups to S3-compatible storage, with a restore test every week ([#5](https://github.com/sokmo-io/sokmo/issues/5))
- Deploys without a gap for PHP sites: the new release answers before visitors get it
- Work that keeps running on the server when the panel is away ([#172](https://github.com/sokmo-io/sokmo/issues/172))
- Monitoring: CPU, memory and disk, plus `/up` alerts
- MySQL and MariaDB beside PostgreSQL ([#50](https://github.com/sokmo-io/sokmo/issues/50))
- Builds of Laravel PHP apps on their own server, without a workflow file, also with a React, Vue or Svelte frontend ([#39](https://github.com/sokmo-io/sokmo/issues/39), [#1082](https://github.com/sokmo-io/sokmo/issues/1082))
- Redis for each site, and Laravel Horizon ([#49](https://github.com/sokmo-io/sokmo/issues/49))
- [Protection](protection.md) of a site against scanners and too many requests
- [Security checks](security-checks.md) of each server, every hour
- When a site is down: what changed before it ([#457](https://github.com/sokmo-io/sokmo/issues/457)), and what is in each deploy ([#458](https://github.com/sokmo-io/sokmo/issues/458))
- What visitors see at the IP address of a server, or at a domain without a site (the first part of [#459](https://github.com/sokmo-io/sokmo/issues/459))
- Site logs as one live stream, instead of asking the server every few seconds ([#294](https://github.com/sokmo-io/sokmo/issues/294))
- Public status pages for sites ([#87](https://github.com/sokmo-io/sokmo/issues/87))
- Create droplets through the DigitalOcean API
- A one-line installer and self-update for the panel
- The rest of the MCP tools

## v0.3: move your app in, and sleep

- The panel and the sites on one server ([#493](https://github.com/sokmo-io/sokmo/issues/493)). The setup is ready. Updates and recovery are not finished
- Look at a restored database before you switch to it ([#1305](https://github.com/sokmo-io/sokmo/issues/1305))
- Sokmo in Docker, which is ready, and a public demo on the website ([#851](https://github.com/sokmo-io/sokmo/issues/851))
- Deploys without a gap for Rust and Go apps too: the new release starts beside the old one ([#173](https://github.com/sokmo-io/sokmo/issues/173))
- Restore MySQL and MariaDB from the panel ([#1004](https://github.com/sokmo-io/sokmo/issues/1004)), and move data in from another server ([#50](https://github.com/sokmo-io/sokmo/issues/50))
- A check of all sites after an automatic update, with what changed ([#453](https://github.com/sokmo-io/sokmo/issues/453))
- Uploaded files in the backups, not only the database ([#265](https://github.com/sokmo-io/sokmo/issues/265))
- Bring an existing app in step by step ([#454](https://github.com/sokmo-io/sokmo/issues/454)), from any Git address with a deploy key and a Webhook URL ([#287](https://github.com/sokmo-io/sokmo/issues/287))
- Test addresses below a name of your own, beside the temporary address of today ([#41](https://github.com/sokmo-io/sokmo/issues/41))
- Move a site to another server ([#455](https://github.com/sokmo-io/sokmo/issues/455))
- A plain answer when something breaks: which service stopped ([#253](https://github.com/sokmo-io/sokmo/issues/253)), and what uses the memory and the disk ([#211](https://github.com/sokmo-io/sokmo/issues/211))
- Waiting and failed queue jobs ([#299](https://github.com/sokmo-io/sokmo/issues/299)), and one command from the site page ([#210](https://github.com/sokmo-io/sokmo/issues/210))

## v0.3.5: any repository, more control

- More Git providers: GitLab, Bitbucket, Gitea and Forgejo ([#40](https://github.com/sokmo-io/sokmo/issues/40))
- A separate build server ([#39](https://github.com/sokmo-io/sokmo/issues/39))
- Point a domain at a site through Cloudflare in one press ([#240](https://github.com/sokmo-io/sokmo/issues/240))
- More control over each site: web server settings ([#326](https://github.com/sokmo-io/sokmo/issues/326)), your own steps in a deploy ([#325](https://github.com/sokmo-io/sokmo/issues/325)), background processes ([#215](https://github.com/sokmo-io/sokmo/issues/215)), limits ([#216](https://github.com/sokmo-io/sokmo/issues/216)), a password ([#209](https://github.com/sokmo-io/sokmo/issues/209)), a pause ([#266](https://github.com/sokmo-io/sokmo/issues/266))
- More choices for visitors at the IP address of a server, with a certificate for it ([#459](https://github.com/sokmo-io/sokmo/issues/459))
- Pages that update at once and cost nothing when nobody looks ([#46](https://github.com/sokmo-io/sokmo/issues/46)), over one shared connection to each server ([#47](https://github.com/sokmo-io/sokmo/issues/47))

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

## v1.0: first public release

- Most of the items above, used on real apps
- A review of the security by somebody outside the project

## Later

- Put one site's database back to a chosen minute ([#178](https://github.com/sokmo-io/sokmo/issues/178))
- Follow one request from the visitor to the database ([#179](https://github.com/sokmo-io/sokmo/issues/179))
- SSH access that ends by itself ([#180](https://github.com/sokmo-io/sokmo/issues/180))
- [Pitu](https://github.com/sokmo-io/pitu), our own web server in Rust, as a third choice beside Caddy and Nginx ([#292](https://github.com/sokmo-io/sokmo/issues/292))

## Sokmo Cloud (after v1.0)

- A panel hosted by us; customers connect their own servers (they still pay their own VPS provider)
- A monthly subscription. Prices are not decided
- The same code as the open-source version; the code has no paid-only features
- Needs first: teams and roles, per-team encryption of SSH keys, billing, usage limits, status page, and backups of the panel itself

## Mobile app (later)

- A native app for Android and iOS: status, deploys, rollback and push notifications ([#168](https://github.com/sokmo-io/sokmo/issues/168))
- In the App Store and Google Play for Sokmo Cloud. If you host your own panel, you build the app from the same open source code
- Needs first: a versioned API
