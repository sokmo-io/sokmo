# What your panel sends out

Sokmo has no statistics, no error reports and no account with us: **nothing is sent to the people who make Sokmo.** One
of our addresses is used, `apt.sokmo.io`, where your servers get the agent from. Whoever gets a request also sees the
IP address it comes from. That is true for every line on this page.

This page names every other connection. `tests/panel/outside_hosts.rs` fails when the code names a host that is not here.

## The panel, by itself

| To | What is sent, and why | When | Turn it off |
|---|---|---|---|
| `api.github.com` | A question for Sokmo's newest release. It carries the word `sokmo` and nothing about you | Every three hours, and with **Check now** | **Settings → About** |
| `github.com` | A request for the signed checksums of that release. They say whether it closes a security problem | Once for each new release | The same |
| `api.cloudflare.com` | A question for the public list of Cloudflare's networks. It says nothing about you | Once a day, and only while a site has **Through Cloudflare** as the way its visitors arrive | Choose another way in the settings of the site |
| `github.com`, `1.1.1.1` | A connection that is closed at once, without a word. It shows whether the panel itself is online, before it says that a server or all sites are down | When a server or every site stops answering, and to find out whether IPv6 works | `SOKMO_NETWORK_CHECK=` in the panel's `.env`. Then a panel without a network calls your sites down |
| `getcomposer.org` | A question for the newest version of Composer. It carries the word `sokmo` and nothing about you | Twice a day, and only when a server has built a site | Build your sites with GitHub Actions. A server that built one before is still asked for |
| Your sites | A page request for the health path, as `sokmo-health`. Never to an address such as `127.0.0.1`, which only the panel's own machine can reach | Every minute | It cannot be turned off: it is how Sokmo knows that a site is up |
| Your sites | A page request for the home page and its icon | Once a day | It cannot be turned off |
| The domains of your sites and status pages | A DNS question through the panel's own resolver, and a page request | When you add a domain, look at its page or deploy its site. For a status page also every hour | Remove the domain |
| Your servers | SSH: the work you ask for, and a reading of load, memory and disk every 5 minutes | All the time | Remove the server |

Servers and sites may have an address in a private network, such as `10.0.0.5`. When strangers can sign in to your panel, set
`SOKMO_PRIVATE_SERVERS=false` in its `.env`, so that they cannot look around in its network. Servers that are set up
already keep working. Sites with a private address then count as not reachable.

The pages of the panel load everything from the panel itself: no fonts, scripts, pictures or counters from elsewhere. A
link to another website, such as a droplet at `cloud.digitalocean.com`, opens only when you press it.

**Read the guide** is such a link too. It opens a page of `sokmo.io/docs` in a new tab, and your browser does not say from
which panel you come. The panel never looks whether the guide is there.

The same is true for the sources on the [Security](security-checks.md) page: `ubuntu.com`, `github.com`,
`cheatsheetseries.owasp.org`, `man.openbsd.org`, `www.openssh.org`, `www.postgresql.org`, `dev.mysql.com`,
`mariadb.com`, `mariadb.org`, `www.php.net`, `laravel.com`, `letsencrypt.org` and `www.cisa.gov`. Your
servers and the panel never ask them.

## The panel, after you set it up

| To | What is sent, and why | Turn it off |
|---|---|---|
| GitHub: `github.com`, `api.github.com` | When you connect: a name for the GitHub App and the address of your panel. After that: questions for repositories, branches, commits and builds, with a key of your own app. GitHub sends the panel a message for each push and build | Uninstall the app on GitHub |
| DigitalOcean: `api.digitalocean.com` | Your token. A question for the private networks of a region, when you make an app server and a database server together. For a new droplet its name, region, size, image and private network, the public SSH keys, and a command with an address of your panel that works once, for an hour | Disconnect DigitalOcean, and delete the token there |
| Your backup storage | The keys you gave. The panel writes and deletes a small test file, looks at the size of each backup and deletes old ones. The backup itself comes from the server. When you turn on the copy of Sokmo itself, the panel sends that one every night, encrypted, and reads it back | Remove the storage |
| Slack: `hooks.slack.com` | Alerts and the daily summary, see [below](#what-an-alert-says) | Remove the channel |
| Discord: `discord.com`, `discordapp.com`, `ptb.discord.com`, `canary.discord.com` | The same | Remove the channel |
| Telegram: `api.telegram.org` | The same, with the token of your bot and the number of the chat | Remove the channel |
| Your own webhook | The same as JSON, signed | Remove the channel |
| Mail: `api.resend.com` | Alerts for an email channel, and invitations: the address, who invites, the team, the role and a link that works for 7 days. Someone new also gets a code that works for 10 minutes | `MAIL_MAILER=log`, as in a new panel. See [Mail](mail.md) |
| The address that you set for [when Sokmo is down](notifications.md#when-sokmo-is-down) | An empty request every minute. When it stops, the service at that address warns you | Remove the address |
| The website of an app that asks to connect over [MCP](mcp.md), such as `claude.ai`, `anthropic.com`, `chatgpt.com` or `openai.com` | A question for the app's name and return address. Nothing about you | Do not connect the app |

An app or agent that you connect over MCP asks the panel, not the other way round. What it reads goes to whoever runs it.

Passkeys and codes for two-step sign-in stay between your browser and the panel. Sokmo asks no other service about them.

### What an alert says

The name of the site or server, its domain or IP address, what happened and at which step, the short commit, who started
it, and a link to the panel. For a failed deploy the values of the site's `.env` are taken out of the reason first.
When the setup of a server fails, the reason can be the last line that the setup printed. Whole logs, files and keys are
never in an alert. You choose [which alerts](notifications.md) a channel gets.

## Your servers

| To | What is sent, and why | When | Turn it off |
|---|---|---|---|
| Your panel | Once: the server's name, addresses, provider, size, system, SSH port, host key, the public SSH keys of root, and the names and open ports of programs that were there before Sokmo | When you run the connect command | Do not run it. After that the panel calls the server |
| The Ubuntu mirrors in the server's own settings, and `security.ubuntu.com` | Questions for packages | During setup, and every day for security updates | The daily updates cannot be turned off in Sokmo |
| `getcomposer.org` | A question for Composer and its checksum | With the first build on the server, then with a build once a day, or once an hour while it does not answer, and when you change its version. When you chose a version, a build asks only if its file is damaged | Build with GitHub Actions |
| `nodejs.org` | A request for Node.js and its checksum | From agent 0.19.0 on, with the first build of a frontend on the server. Then a build asks once a day for a newer one, or gets a version that is not there yet | Build with GitHub Actions |
| `registry.npmjs.org` and the other places that the lock file of the frontend names | A request for the package manager and the packages. What these packages send by themselves, Sokmo does not know | While a frontend is built on the server | Build with GitHub Actions |
| GitHub, `repo.packagist.org` and the other places that `composer.lock` names | A request for the code of a commit, with a link that works for five minutes, and for its packages. The sign-in for private packages goes to the hosts it is for. What the code of your app and its packages sends by itself, Sokmo does not know | While a site is [built on the server](builds.md) | Build with GitHub Actions |
| `apt.sokmo.io` | A question for the newest agent | During setup, with the daily updates, and when the panel updates the agent | It cannot be turned off: an old agent gets no fixes |
| `apt.postgresql.org`, `www.postgresql.org` | Questions for PostgreSQL and its key | The same | Only on servers with PostgreSQL |
| `repo.mysql.com` | Questions for MySQL. Its key comes with the agent | The same | Only on servers with MySQL |
| `deb.mariadb.org` | Questions for MariaDB. Its key comes with the agent | The same | Only on servers with MariaDB |
| `dl.cloudsmith.io` | Questions for Caddy and its key | The same | Only on servers with Caddy |
| `nginx.org` | Questions for Nginx and its key | The same | Only on servers with Nginx |
| `packages.sury.org` | Questions for PHP | The same | Only on servers with PHP |
| Let's Encrypt, at `acme-v02.api.letsencrypt.org` | The domains that need a certificate, and `SOKMO_ACME_EMAIL` if you set it. With Caddy, ZeroSSL gets the same when Let's Encrypt refuses. Certificates are public, so anybody can read the names in them | For each new domain, and to renew | A site with HTTPS needs it |
| GitHub | The build of your site, or its code when the server builds it, from an address that GitHub gives for a short time | Each deploy | It cannot be turned off: it is how a site gets a new release |
| Your backup storage | The backup, locked with the key of your team before it leaves the server. For a restore or a restore test the server gets it back | On your schedule | Turn off the schedule |

The agent opens no other connections, except to a database server of yours that a site uses. Your own apps make theirs,
and Ubuntu has a few of its own, such as for the time.

## Installing and updating the panel

`sokmo.io/install.sh` is a short script on the website. It asks `api.github.com` for the newest version and gets
`ops/install.sh` of that version from `raw.githubusercontent.com`, which downloads the release from `github.com`. Before the
installation and at its end, the installer asks the server's own DNS for the domain of the panel. It does not ask another
service for the server's address. The panel's server then uses the same package servers and Let's Encrypt as the servers
above. An update starts only when somebody presses **Update now**. The panel itself never asks `sokmo.io`: it only shows
the command and links to the guides.
