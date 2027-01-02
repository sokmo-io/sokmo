# ops

Everything Sokmo runs on a server, plus the build workflow for apps. The panel's deploy engine (`crates/sokmo-engine`) sends these scripts over SSH and fills in these templates; nothing here needs the panel to work, so each file can also be read or run by hand.

All of it targets **Ubuntu 24.04 LTS (noble) and 26.04 LTS (resolute) on x86_64**.

```
ops/
  provision/01-connect.sh … 08-agent.sh   one script per provision step
  provision/health/*.sh                    read-only checks the panel runs later (disk, memory, reboot)
  provision/site-account.sh                the Linux account of a site
  provision/sokmo-archive-keyring.asc      public key of apt.sokmo.io
  connect.sh                               the command that adds a server to the panel
  templates/                               systemd services, scheduler timer and the site files of each web server
  install.sh                               one-line installer for the panel itself
  update.sh                                the root half of "Update now" in the panel
  restore.sh                               takes the panel back to the backup of an upgrade
  sokmo-release-key.asc                    public key that signs the releases of the panel
  sync-ubuntu-check.sh                     copies the shared Ubuntu check into the other scripts
  github-actions/deploy-rust.yml           release build workflow for Laravel for Rust apps
  github-actions/deploy-go.yml             release build workflow for Laravel for Go apps
  github-actions/deploy-php.yml            release build workflow for Laravel PHP apps
```

## Provision scripts

Step 1 defines the Ubuntu check used by the panel's connect script, all eight steps and the panel installer. After changing the marked block in `01-connect.sh`, run `bash ops/sync-ubuntu-check.sh` to refresh the standalone scripts. The engine tests check that they agree. The same script copies the check for a PostgreSQL that Sokmo did not install from `05-postgresql.sh` to `install.sh`, and `scripts/test-installer.sh` compares the two. The mirror probe checks each distinct HTTP(S) mirror and suite for the host codename, including updates and security, in both deb822 and legacy sources.

Before the first SSH login, the panel pins the Ed25519 host key from the connect report. If you add the server by IP, run `ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub` on the provider console. A team owner pastes the `SHA256:…` fingerprint on the server page. The panel checks it against the result of `ssh-keyscan` before saving the key. Resetting a pin blocks logins until the key is verified again.

### Droplets created by the panel

**Servers → Add a server → Create a droplet** makes the machine in the team's own DigitalOcean account. Owners and admins connect the account once with a personal access token. The panel lists the custom scopes it needs. The token is encrypted in the database and never goes back to the browser, into a job, the logs or the Diary. Replace or remove it on the same page; neither touches a droplet.

- **Connecting.** The droplet gets a short start script as user data. It downloads the normal connect script from a one-time address and runs it, so everything after that is the same as with the install command. User data stays readable on the droplet, so the script holds no secret that lasts: the address works once and ends after an hour. The rest is public SSH keys: an owner's own keys from Settings are added to root.
- **Host key.** The droplet sends its host key in the connect report over HTTPS, before the first SSH login. The panel only accepts the report if it names the address that DigitalOcean's API gives for that droplet.
- **One order, one droplet.** The panel saves the order before it asks, and tags the droplet `sokmo-<id>`. If the answer gets lost, it looks for the tag and never asks again by itself. **Try again** looks for the tag first too.
- **It does not connect.** After 12 minutes the server page offers a new command to run in the droplet's console. `/var/log/cloud-init-output.log` on the droplet shows what the start script did.
- **Costs.** DigitalOcean bills the account owner. Removing a server from Sokmo does not delete its droplet.

`SOKMO_DIGITALOCEAN_API` points the panel at a stand-in API for development. It is ignored unless `APP_ENV` is `local` or `testing`.

The panel runs steps 1–7 as root using `ProvisionPlan`. Step 8 installs the Sokmo agent and then needs a second SSH connection, as `sokmo`, so the provisioning job runs it separately. A retry resumes at the failed step. A switched server cannot run provisioning through the agent.

Choose a role before setup starts. The panel keeps all eight positions and marks unused steps as skipped. The scripts read `SOKMO_SERVER_ROLE`. `SOKMO_WEB_SERVER` is the web server that was picked in **Add a server**, `nginx` (suggested) or `caddy`, for steps 1, 7 and 8. Nginx needs sokmo-agent 0.15.0: step 1 looks at apt.sokmo.io first and stops, before anything changes, when only an older one is there.

| Role | Services | Incoming ports added by ufw |
|---|---|---|
| `app_database` (default) | The web server and local PostgreSQL | SSH, HTTP, HTTPS |
| `app` | The web server, skips step 5 | SSH, HTTP, HTTPS |
| `database` | PostgreSQL, skips step 7 | SSH only |

The connect report records the first RFC1918 IPv4 address on an active interface without a default route. On a database-only server, step 5 adds this address (`SOKMO_PRIVATE_IPV4`) to localhost if available. The setup keeps client authentication local, and step 6 never opens port 5432. When a site on another server gets its database here, the agent allows that server only.

Step 8 saves the role in `/var/lib/sokmo/role.json` before installing the agent. App-only and database-only servers need sokmo-agent 0.7.5 or later. Upgrades on existing machines without this file keep the combined role. The agent applies PostgreSQL peer rules and tuning only on servers running PostgreSQL, and checks Caddy and the sites slice only on app hosts.

| Script | Step | What it does | Input |
|---|---|---|---|
| `01-connect.sh` | connect | Checks root, Ubuntu 24.04 or 26.04 LTS, x86_64, systemd, 1 GB RAM (900 MB usable), 2 GB free disk, the configured apt mirrors and the repositories of PostgreSQL and the web server. Warns about a container, an unsynchronized clock or a pending reboot. Prints the host's CPU, memory and disk. Stops when a web server, database or other program with an open port runs there that Sokmo did not install and nobody agreed to. For a role with PostgreSQL it also stops at what step 5 would refuse, whatever somebody agreed to: another PostgreSQL, or another program on port 5432. Stops as well when `ss`, `ps` or `dpkg-query` did not answer, and when the key of an earlier Sokmo is there that nobody agreed to replace. Changes nothing. | `SOKMO_AGREED_PROGRAMS` (optional: the names that a person has seen in the panel), `SOKMO_AGREED_KEYS` (optional: the fingerprints of the agent keys that may be there) |
| `02-packages.sh` | packages | Waits for cloud-init and for running `apt-daily` / `unattended-upgrades` jobs, runs `apt-get update` (3 tries) and `upgrade`, installs `sudo` on 24.04 or `sudo-rs` on 26.04, plus `ca-certificates curl gnupg tar unzip cron logrotate ufw unattended-upgrades needrestart fail2ban python3-systemd`. Then sets up the base system (see [Base system](#base-system-step-2)): daily unattended security upgrades with automatic reboot off, automatic needrestart with site and PostgreSQL exclusions, a 500 MB journal without syslog forwarding, and a swap file if needed. A new server then [restarts once](#the-restart-of-a-new-server-step-2) when Ubuntu asks for it. | `SOKMO_RESTART_NEW_SERVER` |
| `03-sokmo-user.sh` | sokmo user | Creates `sokmo`, the account the panel logs in as once the server runs through the Sokmo agent: no password, no key in its home (step 8 authorizes the agent key in a root-owned file), only its own group. Records its uid in `/var/lib/sokmo/agent-uid` so step 8 adopts nothing else. Sites run under separate managed accounts unless explicitly shared. | none |
| `04-ssh-keys-only.sh` | SSH keys only | Writes `/etc/ssh/sshd_config.d/00-sokmo.conf`: public keys enabled, passwords, empty passwords and keyboard-interactive login disabled, 30-second login grace, at most 10 open sign-ins from one address so that nobody can keep Sokmo out by guessing passwords, keepalives every 300 seconds with two unanswered probes allowed, and no X11 or agent forwarding. Root may log in with a key only (`PermitRootLogin prohibit-password`), even when the cloud image's `sshd_config` says `yes`; an administrator's `PermitRootLogin no` in any other file is kept. `MaxAuthTries` is left to the administrator. | |
| `05-postgresql.sh` | PostgreSQL | Adds the PGDG apt repository (the key file must hold exactly one key, with the published fingerprint), installs `postgresql-<version>`, refuses a server with a PostgreSQL that Sokmo did not install (also without a cluster) or with another program on port 5432, checks the `<version>/main` cluster answers on port 5432, checks the role’s listen addresses, stores SCRAM passwords, and `pg_hba.conf` allows only mapped peer login (`map=sokmo`) on the local socket and SCRAM from 127.0.0.1 and ::1, keeps the addresses and rules that the agent of an earlier Sokmo opened for sites on other servers, and lets unattended-upgrades install PGDG's minor releases (see [PostgreSQL versions](#postgresql-versions-step-5)). | `SOKMO_POSTGRES_VERSION`: 15 to 19 (18 when unset) |
| `06-firewall.sh` | firewall | ufw allows SSH and adds 80/tcp, 443/tcp and 443/udp (HTTP/3) on app hosts. Other incoming traffic is denied by default. Then fail2ban's `sshd` jail on the same SSH ports (see [fail2ban](#fail2ban-step-6)). `SOKMO_KEEP_OPEN` lists ports of an old database that one address still reaches, such as `3306@203.0.113.9`; their rules stand before the firewall closes the rest. | `SOKMO_PANEL_IP`, `SOKMO_PANEL_SEEN`, `SOKMO_KEEP_OPEN` (all optional) |
| `07-caddy.sh` | Caddy | Installs Caddy from its official apt repository (key fingerprint checked as in step 5, source line written by the script); `/etc/caddy/Caddyfile` imports `/etc/caddy/sites/*.caddy` and moves Caddy's admin API from `localhost:2019`, which every local process could reach, to the Unix socket `/run/caddy/admin.sock` in a directory only the `caddy` user can enter (a systemd drop-in, `RuntimeDirectory=caddy` mode 0700; the first run restarts Caddy once). Sets a 10 s grace period, 10 s header timeout and 2 min idle timeout. Creates `/var/log/caddy` and warns when logrotate also rotates it (see [Caddy logs](#caddy-logs-step-7)). | `SOKMO_ACME_EMAIL` (optional), `SOKMO_TLS_ASK` (optional, only on the panel's server: the URL on `127.0.0.1` that Caddy asks before it gets a certificate for a name without a site file; a rerun without it keeps the one that is there) |
| `07-nginx.sh` | Nginx | In place of `07-caddy.sh`. Installs Nginx (stable) and its JavaScript module from nginx.org (only the key with the checked fingerprint is kept, and only these two packages may come from there) and certbot from Ubuntu. Writes `/etc/nginx/nginx.conf`, which includes `/etc/nginx/sites/*.conf`, and `sokmo-certificates` with its units (see [Certificates with Nginx](#certificates-with-nginx-step-7)). A reload waits until the new processes run. unattended-upgrades installs new versions. | `SOKMO_ACME_EMAIL` (optional), `SOKMO_ACME_DIRECTORY` (optional: another certificate authority, for tests), `SOKMO_TLS_ASK` (optional, only for the panel's own server: the address on this machine that lists more names) |
| `08-agent.sh` | Agent | Adds https://apt.sokmo.io (its key is installed only if the fingerprint is `8597670E85292A56A2DAFC9F4B466E8DF9B596A7`), pins it to `sokmo-agent` alone, lets unattended-upgrades update it, installs `sokmo-agent`, creates the restricted agent account and key file, runs configure for server tuning and site migration, checks sudoers and validates SSH before reload. | `SOKMO_APT_KEY` (from `ops/provision/sokmo-archive-keyring.asc`), `SOKMO_AGENT_KEY`, optional `SOKMO_IMPORTS`, optional `SOKMO_REPLACE_KEY` (the fingerprint of the key of an earlier Sokmo that a person agreed to replace) |

Run one of steps 1–7 by streaming it to `bash` on the server, with any input in the environment:

```shell
ssh root@203.0.113.10 'bash -s' < ops/provision/02-packages.sh
ssh root@203.0.113.10 'bash -s' < ops/provision/03-sokmo-user.sh
```

The engine must quote input values for the remote shell (they pass through `ssh`'s command line).

apt runs without prompts: `DEBIAN_FRONTEND=noninteractive`, `--force-confdef --force-confold` and `UCF_FORCE_CONFFOLD=1` keep changed config files, and `NEEDRESTART_MODE=l` makes needrestart list services instead of asking which to restart (this override applies only during these provisioning commands). Each apt command waits up to 10 minutes for the dpkg lock.

The engine stops a step after 20 minutes, and a dropped SSH connection can leave apt running or cut off. So steps 2, 5 and 7 first finish what an earlier run left: `dpkg --configure -a` (retried while another apt holds the lock, up to 5 minutes), then a new copy of every package that was cut off while unpacking, then `apt-get -f install`. Step 2 also waits up to 10 minutes for cloud-init and 5 for a running `apt-daily` or `unattended-upgrades` job. On a slow droplet these waits plus the upgrade can pass 20 minutes; the rerun then picks up where the last one stopped. The wait for a restart of a new server has its own limit of 10 minutes.

### Agent enrollment and recovery

New servers switch automatically. On a ready server using root, an owner or admin can choose **Switch to the Sokmo agent**. Make sure you have your own working administrator key or console access. The switch restarts running services and retires the panel’s bootstrap key from the standard `authorized_keys` files for `root` and `sokmo`. Other keys stay in place. Enrollment and upgrades enforce the same key-only SSH policy as step 04, including the forwarding and timeout settings. An administrator’s `PermitRootLogin no` still takes precedence. If a provider supplies keys through another mechanism, check that mechanism separately.

`sokmo-agent` is a signed package from https://apt.sokmo.io (built and published by [sokmo-io/apt](https://github.com/sokmo-io/apt)), for amd64 and arm64. The panel never sends the binary. Each server trusts the repository key only after checking its fingerprint, only for `sokmo-agent` (an apt pin).

**Keeping every server current.** Three things keep the agent up to date on every server, with nobody running scripts by hand:

- The package's `postinst` runs `sokmo-agent configure` after every install and upgrade. It writes the SSH policy (`00-sokmo.conf`), the key file rule (`/etc/ssh/sshd_config.d/90-sokmo.conf`, put back if sshd rejects it), sudoers (checked with `visudo`) and the root-owned key directories, so a new helper always brings the settings it needs.
- unattended-upgrades installs new agent packages within a day.
- The panel needs at least the agent version in `sokmo_engine::agent::REQUIRED_AGENT`. Every five minutes, with the metrics, it reads each agent server's version and runs `sokmo-agent update` (apt, Sokmo's repository only) when it is older, at most once an hour per server. The server page shows the version and any failure, and the diary records each update.

Agent 0.5.0 keeps protocol 1. The `configured` stamp means the required security setup succeeded. This includes apt trust settings, SSH drop-ins, sudoers and removal of the legacy helper. From 0.7.0 the agent also reconciles PostgreSQL peer rules and the `sokmo` map before marking itself configured. Before reloading SSH, the agent checks the configuration, root public key authentication and the agent’s authorized keys path. A failed security change fails package configuration.

**Keys of package sources.** The agent brings the keys of the sources that Sokmo sets up, so a server gets a new one with a new agent. `scripts/check-source-keys.sh` runs every day and fails 180 days before a key ends, or when its maker publishes another one. To renew a key: read the announcement of its maker, compare the whole fingerprint with it, and publish an agent long before the old key ends. While the maker still signs with the old key, put both into the `.asc` file (`gpg --armor --export <old> <new>`): the agent never replaces a file with a valid key that it does not have itself. `ops/provision` and the keys of PHP and the databases take exactly one key, with its fingerprint in the code.

**Instance metadata.** Starting in 0.7.1, security setup requires `nftables`. The agent rejects traffic from site UIDs (including SSH shells and background jobs) to `169.254.169.254`, `100.100.100.200` and `fd00:ec2::254` to protect cloud credentials and user-data. Root, `sokmo` and other system accounts keep access. The agent maintains its own `inet sokmo_guard` table alongside ufw. At boot, `sokmo-guard.service` loads `/etc/sokmo-guard.nft`. For an AWS app that needs credentials, configure a dedicated, least-privilege access key instead of using the instance role.

**Loopback.** Agent 0.8.3 extends the same table to cover TCP on `lo` for IPv4 and IPv6. A site UID can initiate connections to its own registered ports, DNS (53) and PostgreSQL (5432). Sites sharing a UID share all its ports. Replies to Caddy pass through connection tracking. Caddy can reach all sites and the panel gets no site exception. Configure and every site apply or removal regenerate the rules under the registry lock.

**Tuning warnings.** Swap, sysctl, PostgreSQL, needrestart, journald, Caddy, the shared slice and each site run independently. A failed step prints a warning and leaves apt usable. The agent atomically replaces `/var/lib/sokmo/tuning.json` (root, 0600) with its version and the current failures. Run `sudo sokmo-agent tuning status` to read one warning per line. The panel reads `tuning_errors` from `version`, shows the details in **Server maintenance** and retries `configure` at most hourly. Correct the listed settings or restore edited files, then wait for the retry or run `sudo sokmo-agent configure`. Successful steps disappear from the report.

The agent checks each site’s account, unit collisions, overrides and file contents. If a site fails, its previous files stay in place and other sites continue. Normal operations accept a complete current rendering, the exact last installation recorded in the private registry, or the original 0.4.0 files with their matching cron job when no installation has been recorded. While `site apply` or `configure` replaces files, the registry holds the new ones beside the old ones, so that a run that was cut off can be repeated or taken back. A local edit still blocks that site. `site apply` installs current templates. During migration, the agent enables the timer and retires the matching cron job, restoring cron if startup fails. **`configure` leaves web and worker processes running.** Only a change of PHP that was cut off is taken back, and that restarts the site. New limits apply on the next deploy or restart. `site apply` restarts those of its site.

The agent requires `admin unix//run/caddy/admin.sock` and sets the global `grace_period` to 10 seconds. It adds the header and idle timeouts only when there is no `servers` block. It preserves custom blocks with a warning and keeps other options and imports. Caddy changes are validated before reload.

PostgreSQL tuning goes in `/etc/postgresql/<version>/main/conf.d/50-sokmo.conf` for the online main cluster on 5432. The agent reads `shared_preload_libraries` with `postgres -C`, keeps existing extensions in order, appends `pg_stat_statements` if needed and checks for its library. If a later file overrides the list, include `pg_stat_statements` there to clear the warning. The agent reloads changes and can restart a cluster with no registered sites. With registered sites, the five-minute version check reports pending changes from `pg_settings`. Owners and admins can choose **Restart PostgreSQL** during a quiet period or wait for a planned reboot. A restart disconnects clients. The agent checks the pending flag again and the panel audits the result. It refuses to restart when PostgreSQL's certificate and key do not belong together, because PostgreSQL would not start with them. On a database server that is reached over public addresses, `conf.d/90-sokmo-tls.conf` names Sokmo's certificate and key.

The database and app budgets share MemTotal. The nearest GiB selects the tier, so kernel reservations on a 4 GiB machine do not push it into the 2 GiB tier. Buffers use 15% through 2 GiB, 20% through 4 GiB and 25% above that, rounded down in 128 MiB blocks with a 128 MiB minimum. Cache is half of RAM. Maintenance memory is one sixteenth, capped at 1 GiB. Work memory uses a quarter of remaining RAM divided by connections, with the research table as the minimum per tier.

| RAM (GiB) | Buffers (MiB) | Connections | Work (MiB) | Site slice max (MiB) | New swap (GiB) |
|---|---|---|---|---|---|
| 1 | 128 | 100 | 4 | 512 | 2 |
| 2 | 256 | 100 | 4 | 1408 | 1 |
| 4 | 768 | 150 | 8 | 2944 | 2 |
| 8 | 2048 | 200 | 16 | 5760 | 2 |

The slice keeps 384 MiB plus shared buffers outside the site budget, with at least 256 MiB for sites and a high watermark at 90%. Each marked database role is limited to 31 concurrent connections. This is a per-role ceiling. When sizing a server, leave room for reserved connections, administration and other sites. The WAL target rises from 1 to 2 GiB at the 4 GiB tier if the PostgreSQL disk holds at least 50 GB.

The root script installs `/usr/sbin/sokmo-agent` (root, 0755, from the package; a copy left in `/usr/local/sbin` by an earlier version is removed), `/etc/sudoers.d/sokmo` (0440) and a restricted public key outside the agent’s home. The panel reconnects with a fresh per-server key, checks protocol 1, and applies the sites before committing the new login. The server page shows errors. Retry after fixing any collision or mismatch. Existing site imports require root approval by ID and owner, a matching account and home, and all five managed files matching current templates or the four files from 0.4.0 matching their frozen renderings. Review unexpected files with an administrator. Never grant the agent broader sudo to work around a failure.

If the connection drops during the final key removal, check which key is still authorized before retrying. Restore only the panel’s bootstrap public key from the server page if needed. The panel retains the encrypted candidate during this transition. Once switched, verify that the old key fails on both accounts, your own login still works, and `sudo -l -U sokmo` lists only the agent as root and dash as members of `sokmo-sites`. Keep that group exclusive to managed site users.

Server-level operations include `reboot-window on|off` and `postgres restart`. From 0.11.0, `job start` (a JSON `sokmo_engine::job::JobRequest` on stdin), `job status <id>` and `job stop <id>` handle [jobs](../docs/architecture.md#jobs-on-a-server); test them on a disposable server with `scripts/test-agent-jobs.sh`. From 0.12.0, jobs also install and remove [PHP versions](../docs/architecture.md#php-on-a-server). `php status` prints them as JSON; `php terminal <version>` (0.14.0) chooses what `php` is outside the folders of sites; `updates refresh` moves running sites to updated PHP files and is called by apt. Test those with `scripts/test-agent-php.sh`. From 0.15.0, jobs also restore a backup into a new database, switch to it and remove a copy; test them with `scripts/test-agent-restore.sh`. `scripts/test-postgresql-on-server.sh <version>` runs that and everything else that knows PostgreSQL with one version, from the setup on. Also from 0.15.0, `log web-server|postgresql|mysql|mariadb|system|agent <lines> json|follow [cursor]` reads a [log of the server](#logs-of-the-server); test it with `scripts/test-agent-logs.sh`. A job installs [MySQL](../docs/architecture.md#mysql-on-a-server), `database status` lists the database programs and `database restart postgresql|mysql|mariadb` restarts one that waits for it; test them with `scripts/test-agent-mysql.sh`. [The commands of the agent](../docs/agent-commands.md) says for each one what it changes and checks, and how much it reads. `site apply` accepts the settings in `sokmo_engine::agent::SiteSpec`. `db create <id>` accepts a JSON object containing a password. From 0.17.0, `db copies` (a `sokmo_engine::copies::AskCopies`) lists the databases beside the one of a site and changes nothing, and `job clear` (a `ClearJob`) removes the temporary database and login that one job left. Both compare the owner of the site. `version`, `unit <id> restart|start|stop|is-active web|workers|all` and `journal <id> web|worker|scheduler <lines>` take no stdin. `site remove <id>` takes none either; with `--drop-database` it needs the confirmed copies as a `DropDatabase` from 0.17.0, such as `{"copies":[]}` or `{"copies":[{"name":"shop_before_20261226_101500","job":"<id>"}]}`, and refuses without it or when there is another one. For PostgreSQL it prints the names that it deleted. From 0.17.0, a command that changes a site by its number takes `--owner <public ID>` before its name, as `sokmo-agent --owner <public ID> site remove <id>`. When the number belongs to another site, it changes nothing and says so. `sokmo-agent --owner <public ID> site owner <id>` only asks that. From 0.9.0, removal deletes the entire site directory, including shared storage and secrets. It also deletes the last site's Unix account, group and home. The optional flag permanently drops the owned local PostgreSQL database and role. Without it the database stays and login is disabled. No backup is made. The panel can update the agent package through this interface. It can install and remove the packages of PHP 8.3 to 8.6, and install MySQL. It cannot change other packages, except for what these need, or run arbitrary root scripts. In the firewall it opens and closes only the port of a database program, and for a moment a port from 61000 to 65000 to see whether two servers share a private network. Both are for one address at a time.

### Logs of the server

The agent reads these from the journal and no others. The filters are fixed in `crates/sokmo-agent/src/logs.rs`.

| Log | What is in it | What is left out |
|---|---|---|
| `web-server` | Caddy, or Nginx with the program that gets its certificates, and what systemd says about them | Visits: the web server does not log them |
| `postgresql` | Every version on the server | |
| `mysql` | MySQL, from 0.15.0 | Lines without a time, such as the statement that it writes when it crashes, and what stands in quotes after `password` or `identified` |
| `mariadb` | MariaDB, from 0.17.0 | The same as for MySQL |
| `system` | Errors of the kernel, notices and failures of systemd and SSH, and the lines of apt, fail2ban, the network, DNS and the clock | Packets that the firewall blocked, each start of a scheduler, sign-ins |
| `agent` | The units of the agent, and each `sudo` command of the `sokmo` login | `sudo` commands of other people |

From 0.15.0, PostgreSQL also writes to the journal: `log_destination = 'stderr,syslog'` in its `50-sokmo.conf`. Its files in `/var/log/postgresql` stay as they were.

### Live log lines

Every line a script prints itself starts with a tag the panel can map to a log kind; other lines are the output of the commands it runs (`apt-get`, `ufw`):

| Prefix | Log kind | Stream |
|---|---|---|
| `[info] ` | `info` | stdout |
| `[ok] ` | `ok` | stdout |
| `[warn] ` | `warn` | stdout |
| `[err] ` | `err` | stderr |

The last `[ok]` line of a successful step is its summary, such as `[ok] PostgreSQL 18 ready`. A command that fails unexpectedly prints `[err] <step>: line N: "<command>" exited with <code>`.

### Exit codes

| Code | Meaning | What the panel should do |
|---|---|---|
| 0 | The step is done (now or already). | Next step. |
| 1 | A command failed unexpectedly (apt, curl, systemctl). | Mark the step failed; a retry may work. |
| 2 | Precondition not met: not root, unsupported OS, bad input (such as a `SOKMO_PANEL_IP` that is not an address), a package an earlier step installs is missing (step 6 without `fail2ban`: rerun step 2), or (step 4) no authorized key yet. Nothing was changed. | Mark failed; a retry will not help until someone fixes the cause. |
| 3 | A check after a change failed: a service is not running, a config was rejected (the previous config is restored: sshd, Caddy, fail2ban), apt does not read the unattended-upgrades settings, a key fingerprint did not match. | Mark failed and show the `[err]` line. |
| 75 | Temporary: DNS or the package repositories cannot be reached (step 1). | Retry later. |

### Safety in step 4

Turning off SSH passwords is the one step that could lock someone out. The script:

1. stops with exit 2, changing nothing, unless the account running it has a valid key: root, or under `sudo` the user who ran it (`SUDO_USER`). It reads the key files from sshd's own `AuthorizedKeysFile`. A key for `sokmo` alone is not enough, because the person or panel running the step logs in as that account again;
2. writes `00-sokmo.conf`, which sorts before cloud-init's `50-cloud-init.conf` (sshd keeps the first value it reads for each option);
3. runs `sshd -t`, verifies `pubkeyauthentication yes` for root, then reads the effective config for that account with `sshd -T -C user=…,addr=…`, so `Match` blocks count. If either fails, if another file or a `Match` block still turns passwords on, or if `AuthenticationMethods` needs more than a key (such as `publickey,keyboard-interactive`, which would lock everyone out), it restores the previous file and exits 3. Any other failure after the write also restores it;
4. reloads `ssh.service` only when it is running and the file changed. A reload does not end open sessions.

### Base system (step 2)

Step 2 writes only its own files, each marked `Managed by Sokmo` and replaced on the next provision:

| File | What it sets |
|---|---|
| `/etc/apt/apt.conf.d/20auto-upgrades` | Package lists and unattended upgrades daily, autoclean weekly. |
| `/etc/apt/apt.conf.d/52-sokmo-unattended-upgrades` | `Automatic-Reboot "false"`, and removal of unused kernels and new unused dependencies (so `/boot` does not fill). Ubuntu's own `50unattended-upgrades` keeps the origins to the security pocket. The step checks with `apt-config dump` that apt reads the settings, and exits 3 when a later file overrides them. |
| `/etc/needrestart/conf.d/50-sokmo.conf` | Automatically restarts services using replaced libraries, excluding PostgreSQL, MySQL, MariaDB, the web, worker and scheduler units of sites, every unit of the panel, and the jobs and short services of the agent. |
| `/etc/apt/apt.conf.d/55sokmo-updates`, `sokmo-updates.timer` and `.service` | From the agent package (0.13.0), on every server. A look every 3 hours at which updates wait, and new files for running PHP sites after each update. See [Updates on a server](../docs/architecture.md#updates-on-a-server). |
| `sokmo-changes.timer` and `.service` | From the agent package (0.15.0), on every server. Asks the sites after a start of the server, and notes every 15 minutes which ones answer. See [Updates on a server](../docs/architecture.md#updates-on-a-server). |
| `sokmo-php-repair.service` | From the agent package (0.14.0), on servers with sites. When the server starts, it puts back a site whose change of PHP version was cut off. Without such a site it does not run. See [PHP on a server](../docs/architecture.md#php-on-a-server). |
| `/usr/lib/sokmo-php`, `/etc/sokmo-php` | From the agent package (0.14.0), on servers with PHP. `php` in a terminal: the version of the site in whose folder it runs, elsewhere the one in the second file. |
| `/usr/lib/sokmo-php-jobs/memory.ini` | From the agent (0.15.0), once a PHP site has a memory limit for its background work. PHP reads the number from the units of its workers and scheduler. |
| `/usr/lib/sokmo-php-cache/look.php` and `compile.php` | From the agent (0.19.0), with the first deploy of a PHP site that already serves one. The PHP of a site says with the first what it keeps in memory, and compiles the next release with the second. No web server shows them. |
| `/etc/systemd/journald.conf.d/60-sokmo.conf` | `SystemMaxUse=500M`, `SystemMaxFileSize=50M`, `ForwardToSyslog=no`. journald is restarted only when the file changes. `logrotate.timer` is turned on for `/var/log` (auth, fail2ban). |
| `/etc/sysctl.d/60-sokmo-swap.conf` | `vm.swappiness = 10`: swap only under real memory pressure. |
| `/swapfile` and its `/etc/fstab` line | Only when the server has **no active swap**. Allocate 1 GiB for 1500–2999 MiB of RAM, otherwise 2 GiB. Keep existing swap at its original size. Skipped, with a `[warn]`, when fewer than swap + 2 GB would stay free on `/`, or when the kernel refuses it (containers). Step 2 builds `/swapfile.sokmo-new` (mode 600) and renames it only when ready. An existing `/swapfile` that is not a swap file is left alone. |

The agent builds swap as `/swapfile.sokmo.tmp` (mode 600). Before checking free space, it removes unfinished
files even when swap is already on. It checks only that name and the old names in `/` with exactly eight
ASCII letters or digits after `swapfile.sokmo.`. It removes only regular files owned by root, skips links, files
with a second name and active swap, and never removes `/swapfile`. If it cannot read the list of active swap, it
removes nothing. A file that it cannot remove does not stop the setup. The page of the server then shows the
reason. Step 2 does the same for its own `/swapfile.sokmo-new`.

Automatic reboots default to off. On an enrolled server an owner or admin can opt in to 03:30 server time. The agent adds or removes `/etc/apt/apt.conf.d/53sokmo-reboot` and verifies apt’s effective policy. The panel audits each change. This follows Ubuntu’s reboot-required signal, which can include updates beyond kernels. The step prints a `[warn]` when `/var/run/reboot-required` exists and it does not restart the server itself. The panel can read the same state later with `health/reboot-required.sh`.

### The restart of a new server (step 2)

The updates of Ubuntu often ask for a restart, usually for `libc6`. A new server restarts for them once, at the end of step 2 and before anything of Sokmo is installed. The panel sets `SOKMO_RESTART_NEW_SERVER=1` only when nothing was found on the server. The script then restarts only when `/var/run/reboot-required` exists and all of this is true. Each doubt means no restart:

- Step 2 has not restarted it before (`/var/lib/sokmo-setup-restart`), and it has no `sokmo` account, so it was never in Sokmo.
- `/var/lib/cloud/instances` has exactly one folder, and every file in its `sem/` is less than 24 hours old. cloud-init writes them once, at the first start of a machine. A copy of a used disk has two folders, and a restored one has old files. A server without cloud-init is not restarted.
- No web server, database or container package is installed, also none that is stopped.
- Nobody has a crontab, no other login runs a program, and apt is not busy.

The script writes the boot ID to `/var/lib/sokmo-setup-restart`, prints `sokmo:restarting <boot ID>` for the engine and lets systemd restart the server 3 seconds later. The panel asks every 5 seconds until the server answers with another boot ID and has finished its start, for at most 10 minutes. After that the step fails and says what to do. A retry, also after the panel itself stopped, only waits for the server and goes on with step 3. `ops/install.sh` never sets the variable, so the panel's own server is not restarted.

### fail2ban (step 6)

`/etc/fail2ban/jail.d/sokmo.local` turns on the `sshd` jail (read after Ubuntu's `defaults-debian.conf`):

| Setting | Value | Why |
|---|---|---|
| `backend` | `systemd` | Reads sshd's log from the journal (`python3-systemd`), so it works without rsyslog. |
| `port` | the SSH ports the firewall found | A ban on 22 would not stop a server that listens on 2222. |
| `maxretry` / `findtime` / `bantime` | 5 / 10m / 1h | Five failed logins in ten minutes ban the address for an hour. |
| `bantime.increment` / `bantime.maxtime` | `true` / `1w` | An address that comes back is banned longer each time, up to a week. |
| `ignoreip` | `127.0.0.1/8 ::1` + the address of the panel | The panel is never banned. It opens a new SSH connection for every deploy step, and a broken key on its side must not lock it out of every server. |

`SOKMO_PANEL_IP` is optional: one or more IPv4 or IPv6 addresses or networks, separated by spaces or commas (`198.51.100.7` or `198.51.100.7,2001:db8::/64`). Anything else stops the step with exit 2 before it changes a thing. While it is empty, the step takes `SOKMO_PANEL_SEEN`: the address that this server sees the panel come from, which the panel reads from `SSH_CONNECTION` before `sudo` and sends along. Set `SOKMO_PANEL_IP` when the panel has several addresses or its address changes. Everyone behind the same address is spared too. The step never reads `SSH_CONNECTION` for this itself, so a person who runs it by hand is not taken for the panel. Without either value the list on the server stays, and when it has no address of the panel, the step prints a `[warn]`. A server that is set up already is not changed. The installer runs step 6 on the panel's own server without both; fail2ban's default `ignoreself` already skips the server's own addresses.

The step runs `fail2ban-client -t`, starts or reloads fail2ban, and waits up to 15 s for `fail2ban-client status sshd`. If the config is rejected or the jail does not come up, it puts the previous jail file back, reloads fail2ban, and exits 3. Bans use fail2ban's default `iptables-multiport` action, which sits in front of ufw's chains; `fail2ban-client set sshd unbanip <ip>` lifts one.

### PostgreSQL versions (step 5)

A server runs the PostgreSQL major version chosen when it was added: 15, 16, 17, 18 or 19, each supported upstream and packaged by PGDG for Ubuntu 24.04 and 26.04 LTS. 15 gets fixes until November 2027 and 16 until November 2028; both need sokmo-agent 0.15.0, and the first setup step says so before it changes anything. 14 had its last release in November 2026 and is not offered. Step 5 uses `VERSION_CODENAME` from `/etc/os-release` to select `noble-pgdg` or `resolute-pgdg`. New servers default to 18, the newest with a year of fixes; a `.0` release becomes the default once its first minor releases are out. The panel's installer uses 18 too.

Minor releases (18.7 to 18.8) keep the data format and carry the security fixes, so step 5 adds PGDG to unattended-upgrades in `/etc/apt/apt.conf.d/53-sokmo-postgresql-upgrades`. They install with Ubuntu's own security updates, and the cluster restarts for a moment. A major upgrade (18 to 19) is a new package and a new data directory, so it never happens by itself: it needs `pg_upgradecluster` and a backup first, and will be a separate, guided step in the panel.

The databases are in UTF-8, whatever the language of the server is ([#880](https://github.com/sokmo-io/sokmo/issues/880)). The package would take that language for its cluster: with `LANG=C` it gives SQL_ASCII, and with one that is not installed there is no cluster. So step 5 turns that off in `/etc/postgresql-common/createcluster.d/50-sokmo.conf` and makes `<version>/main` itself with `C.UTF-8`, which every Ubuntu has. After a run that was cut off, step 2 writes that file too, because its repair of the packages can configure PostgreSQL. A cluster that is there already stays as it is, with a warning in the output of the step when it is not in UTF-8. The databases that Sokmo makes in it, for a site (from sokmo-agent 0.17.0) and for the panel, are in UTF-8 all the same: they come from `template0` with `C.UTF-8`. In a cluster that is in UTF-8 they are copies of `template1` as always, with what a person added there. A database that a restore makes has the encoding and the locale of the one it can replace, from whichever of the three providers that is.

### Services that start again (steps 5 and 7)

The packages leave Caddy, Nginx and PostgreSQL down after a crash. `50-sokmo-restart.conf`, a systemd drop-in for each of them, starts them again. `sokmo-agent configure` writes the same files on servers from before, without a restart. MySQL and MariaDB have the pauses and the limit in their own drop-in; their packages already start them again.

| | Pauses between the tries | Ends |
|---|---|---|
| Caddy, Nginx | 2, 4, 8, 15, 30 and then 60 seconds | never: it has no data that a try could harm |
| PostgreSQL, MySQL, MariaDB | 2, 4, 8, 15 and then 30 seconds | after about 5 tries, because each start can repair data |

- **Only after a crash.** `systemctl stop` and `pg_ctlcluster <version> main stop` stay a stop, and a service that is masked or turned off is never started. Between two tries only `systemctl stop postgresql@<version>-main` ends them: `pg_ctlcluster` sees a cluster that is stopped already.
- **The next crash** of a web server waits 2 seconds again, because a start that works clears the count. For a database only a stop in order does that, so a crash after earlier tries can wait up to 30 seconds.
- **About five.** systemd counts 5 starts in 10 minutes, and the 10 minutes begin with a start, not with the crash. When they end in the middle of the tries, there can be up to nine. When each start fails only after about two minutes, the tries go on. `sokmo-agent configure`, which also runs by itself, gives MySQL no new tries unless it repaired one of its files.
- **After the last try** systemd refuses a start by hand too, until 10 minutes have passed. **Start** in the panel clears the count first. By hand: `systemctl reset-failed postgresql@18-main`, then `systemctl start postgresql@18-main`.
- **How a crash of PostgreSQL is seen.** Its unit starts it with `ExecStart=-`, so systemd counts any end as a good one, also `kill -9`. The rule therefore looks at how the main process ended (`ExecStopPost`): only exit 0 is a stop. That is what every stop gives, also `pg_ctl stop -m immediate` by the user `postgres`.
- **Full memory.** When Linux ends one connection of PostgreSQL, PostgreSQL repairs that itself in about a second (`OOMPolicy=continue`). With systemd's default, a stop comes in the middle of the repair, and PostgreSQL 18 then hangs until somebody kills it.

`scripts/test-agent-start-again.sh all` proves this on a server that you can throw away.

### Caddy logs (step 7)

Caddy logs to stderr by default, so into the journal that step 2 caps. A site block that logs to a file should write under `/var/log/caddy/` (created by step 7, owned by `caddy`) and leave Caddy's own rolling on: 100 MiB per file, 10 files, 90 days, compressed. logrotate must not rotate the same files: it would rename the file Caddy holds open, and a `*.log` glob also matches Caddy's rolled backups (`access-<time>-size.log`). So step 7 adds no logrotate rule; it warns when a logrotate file mentions `/var/log/caddy`, and when a Caddy file uses `roll_disabled` with nothing else rotating it.

### Certificates with Nginx (step 7)

`/usr/local/sbin/sokmo-certificates` reads the names in `/etc/nginx/sites/*.conf` and asks Let's Encrypt for one certificate per name, with certbot. It starts when that folder changes, and every minute. `certbot.timer` renews. A certificate that expired all the same is ordered again like a missing one. Nginx reads a certificate at the handshake, so no reload is needed, and a name without one has no HTTPS while everything else goes on.

- **What it did:** `journalctl -u sokmo-certificates`.
- **Why a name has no certificate** stands in `/var/lib/sokmo-certificates/why/<name>`: whether the name leads here or Cloudflare answers in place of the server, whether the certificate has expired, the last try, what Let's Encrypt said and the time of the next try. Everybody on the server can read it, and it has no secret. The file goes away when the certificate is there. No certificate waits for this file: when it cannot be written, `journalctl -u sokmo-certificates` says so and the orders go on. sokmo-agent 0.17.0 reads it for the **Domains** card of a site.
- **A name that does not lead to this server** is noticed over HTTP first, without asking Let's Encrypt. It is asked again every minute, and Let's Encrypt only every 6 hours.
- **A failed order** waits 15 minutes, then 30, and so on up to 6 hours, so that the limits of Let's Encrypt are never reached. A name that leads here again is ordered at the next look, whatever failed before. To try at once, remove `/var/lib/sokmo-certificates/tried/<name>`. This helps only when the server reaches itself under the name. Otherwise it waits six hours from then.
- **A name that no site has any more** loses its certificate after an hour.
- **On the panel's server** it also asks the panel, every minute, for the own domains of status pages, and gets a certificate for each.

### Root access before enrollment

Provisioning uses the panel key in root’s `authorized_keys`. Step 04 verifies key access before tightening authentication. TCP forwarding remains available under the existing SSH policy. The agent key remains restricted. From sokmo-agent 0.7.3, site keys allow local forwarding only to 127.0.0.1:5432 for the Database tab. Package configuration updates existing site grants. Remote forwarding and Unix socket forwarding stay disabled. On older servers still using root, existing cron rows keep their names until the switch reapplies the sites. New site setup via root installs the same timer and service and checks any old cron job before removing it. The shared memory budget and maintenance controls arrive with enrollment.

### Firewall and SSH rate limits

Step 6 uses `ufw allow` for SSH, not `ufw limit`: Sokmo opens a new SSH connection for each deploy step, and `limit` blocks an address after six connections in 30 seconds. It allows every SSH port it can find on the server itself: the `Port` lines from `sshd -T` (or straight from `sshd_config` when that fails), the ports `ssh.socket` listens on (when socket activation is enabled), and the TCP ports an `sshd` process listens on (`ss`). The port of the current session (`SSH_CONNECTION`) is added when present, but nothing depends on it, because `sudo` drops it. Only when all of these come back empty does it fall back to 22. So a server on a non-standard SSH port is not cut off. It adds the allow rules before it sets the deny policy, so an already active ufw never blocks SSH in between. Rules someone added by hand are kept and listed as `[warn]` lines, with an extra warning for a `limit`, `deny` or `reject` rule.

## Health scripts

`provision/health/` holds read-only checks for the panel to run on a provisioned server, over SSH without sudo. Under `sokmo` the full needrestart inspection is unavailable, so the service count is unknown. They change nothing, take no input, need nothing beyond Ubuntu's base system, and are not provision steps: the engine's `01-` to `08-` lookup does not see this directory.

Output contract, the same for all three:

- stdout is only `key=value` lines, `\n`-separated: the key is `[a-z0-9_]+`, the value is everything after the first `=` up to the end of the line (it may be empty and may hold spaces, as a mount point can). No `[info]` lines.
- The first line is `schema=1`. A later version only adds keys while it stays `1`; it changes when a key is renamed, removed or changes meaning. Ignore keys you do not know.
- Every key listed below is printed on exit 0, in this order. Sizes are bytes, percents whole numbers, times Unix seconds. `-1` means unknown, where noted.
- On failure: nothing on stdout (the report is printed at once at the end), one or more `[err] ` lines on stderr, and exit 1 (unexpected) or 2 (not a Linux system with GNU coreutils; retrying will not help).

**`disk.sh`** — the file systems holding `/` and `/home` (from GNU `df`):

| Key | Value |
|---|---|
| `schema` | `1` |
| `root_mount` | Mount point of the file system holding `/` (so `/`) |
| `root_total_bytes` | Size of that file system |
| `root_used_bytes` | Used |
| `root_free_bytes` | Free for ordinary users (`df`'s Avail; root's 5% reserve not counted) |
| `root_used_percent` | `df`'s Use%: used / (used + free), rounded up |
| `root_inodes_total` | Inodes; `0` when the file system has no fixed count (btrfs) |
| `root_inodes_used` | |
| `root_inodes_free` | |
| `root_inodes_used_percent` | `0` when `root_inodes_total` is `0` |
| `home_mount` … `home_inodes_used_percent` | The same nine keys for `/home` |
| `home_same_fs` | `1` when `/home` is on the same file system as `/` (then the `home_` numbers repeat the `root_` ones), else `0` |

**`memory.sh`** — from `/proc/meminfo`, `/proc/loadavg` and `nproc`:

| Key | Value |
|---|---|
| `schema` | `1` |
| `mem_total_bytes` | MemTotal |
| `mem_available_bytes` | MemAvailable: what new work can use without swapping |
| `mem_used_bytes` | total − available |
| `mem_used_percent` | used × 100 / total, rounded down |
| `swap_total_bytes` | `0` when there is no swap |
| `swap_free_bytes` | |
| `swap_used_bytes` | |
| `swap_used_percent` | `0` when there is no swap |
| `swappiness` | `vm.swappiness` (step 2 sets 10) |
| `load_1m`, `load_5m`, `load_15m` | Load averages, decimals as the kernel prints them (`0.52`) |
| `cpus` | Online CPUs, to judge the load against |

**`reboot-required.sh`** — pending reboot, updates and stale services:

| Key | Value |
|---|---|
| `schema` | `1` |
| `reboot_required` | `1` when `/var/run/reboot-required` exists (Ubuntu writes it after an update that needs a reboot, such as a new kernel or libc), else `0` |
| `reboot_required_packages` | Comma-separated packages that asked for it, from `reboot-required.pkgs`, each once; empty when none |
| `reboot_required_since` | Unix time the flag file was written; `0` when none |
| `kernel_running` | `uname -r` |
| `updates_pending` | For servers whose agent is older than 0.13.0; newer ones answer `updates status`. Upgradable packages, from `update-notifier`'s `apt-check` on the lists apt last downloaded (no network, no lock); `-1` when unknown |
| `security_updates_pending` | Of those, from Ubuntu's security pocket, so without PHP and PostgreSQL; `-1` when unknown |
| `services_need_restart` | Services still running replaced libraries (`needrestart -b -r l`, which only lists); `-1` when unknown: not root, or needrestart missing |
| `uptime_seconds` | Whole seconds since boot |
| `os_version` | The Ubuntu release, such as `26.04`; empty when unknown. Agents before 0.14.0 do not print it |
| `region` | The provider's code of the place the server stands in, such as `fsn1-dc14` or `sgp1`, as cloud-init wrote it down at the first boot; empty when unknown. Agents before 0.14.0 do not print it |
| `public_ipv4`, `public_ipv6` | The server's public addresses of that family, comma-separated, at most 8, those on the default route first. Temporary, deprecated and unconfirmed ones are left out. Empty when it sees none, `-1` when unknown. Behind NAT `public_ipv4` is what the provider told cloud-init, or empty; never the private address. The panel keeps the one of the family it does not connect over, checks it again itself, and goes on without these keys when a server does not print them |

Example:

```shell
$ ssh root@203.0.113.10 'bash -s' < ops/provision/health/reboot-required.sh
schema=1
reboot_required=1
reboot_required_packages=linux-image-6.8.0-50-generic,linux-base
reboot_required_since=1766140000
kernel_running=6.8.0-49-generic
updates_pending=12
security_updates_pending=3
services_need_restart=2
uptime_seconds=1209600
os_version=24.04
region=fsn1-dc14
public_ipv4=203.0.113.10
public_ipv6=2001:db8::10
```

Suggested panel thresholds: warn at `root_used_percent` ≥ 80 or `root_inodes_used_percent` ≥ 80, alert at ≥ 90 or `root_free_bytes` under 1 GB (a deploy unpacks a release and keeps five).

## Templates

See [`templates/README.md`](templates/README.md) for the placeholders, where each rendered file goes, the directory layout the units expect, the `.env` baseline, and what the app must configure (trusting Caddy as a proxy).

| Template | Becomes |
|---|---|
| `site-web.service` | `<site>-web.service`: the app's HTTP server on `127.0.0.1:<port>`, restarted always, stopped with `SIGTERM` and 30 s to finish (the framework's own limit is 20 s) |
| `site-worker.service` | `<site>-worker@.service`: `queue:work`, restarted always (including after `queue:restart`), with a stop timeout above twice the longest job timeout |
| `Caddyfile.site` | `/etc/caddy/sites/<site>.caddy`: automatic HTTPS, compression, `reverse_proxy` with upstream keep-alive below the app's 75 s idle timeout, HSTS and `Referrer-Policy` |
| `nginx-site.conf`, `nginx-php.conf` | `/etc/nginx/sites/<site>.conf`: the same for a server with Nginx |
| `site-hold.socket`, `site-hold.service` | Behind Nginx only: where visitors wait while an app on a port restarts |
| `site-scheduler.service`, `site-scheduler.timer` | Run `schedule:run` once per minute under the worker sandbox when a current release exists. |

## Panel installer

### Install

`install.sh` installs the panel on an empty server. Sites can run on other servers, or on [this one](#on-this-server) (decisions 0008 and 0043):

```shell
curl -fsSL https://sokmo.io/install.sh | sudo bash
```

That script is `public/install.sh` of the [website](https://github.com/sokmo-io/website). It finds the newest panel release, downloads `ops/install.sh` of exactly that tag and runs it with the same options. Without a published release it says so and changes nothing.

`install.sh` looks at the server and then asks for the domain, the email and the web server. The questions are on `/dev/tty`, because standard input can be the script itself. Until the last answer, and after Ctrl+C at a question, nothing has changed on the server.

- **Server.** A PostgreSQL that Sokmo did not install, or another program on port 5432, is refused before the first question and also with `--domain`, by the same lines as in step 5. The programs that only connect to a PostgreSQL are fine. A panel that is here and a run that was cut off are not refused. When `dpkg-query` or `ss` does not answer, the installer stops and names the command that shows why. Less than 900 MB of memory or 2 GB of free disk is refused, as in step 1. With less than 4 GB of disk it asks first, because step 2 may then leave out the swap file. It also asks before it replaces the configuration of an Nginx or Caddy that runs there, and refuses when another program has port 80 or 443.
- **Domain.** The A and AAAA records are compared with the public addresses of the server's interfaces, each family by itself. Where the server has no public address of that family, for example behind NAT, it says where the domain leads and asks to compare that at the provider, without a verdict. A domain behind Cloudflare's proxy gets no verdict either. Only an answer of the DNS counts, never `/etc/hosts`. Without `systemd-resolved` a missing record and a missing answer look the same, and both are "could not be checked". A person can look again, go on or type another domain.
- **Later runs.** With `/var/lib/sokmo-installer/settings` there are no questions: the domain and the email come from there, and the run is an update. When a run with another `--domain` was cut off, the next one finishes that change. A first install that did not finish offers its answers again (`settings.asked`, root only). With another domain than before, which a person typed or gave with `--domain`, `APP_URL` in `.env` follows once the new release is healthy. Settings without a usable domain count as missing.
- **Web server.** The question says in two sentences what differs, that it is only for the panel, and that it cannot be changed later.

At the end of a first install stand one line for the panel and one for its address, from a new look at the DNS: it leads to this server, it does not lead here yet, or Sokmo could not check it. The last one is for a DNS that did not answer, a domain behind Cloudflare's proxy and an address of a family of which the server knows no public one. It never says to remove a record. The certificate usually takes a minute. When Let's Encrypt or the check before it failed, the next try can be up to six hours later, so the end names the log with the reason: `journalctl -u sokmo-certificates` with Nginx, `journalctl -u caddy` with Caddy.

With `--domain` nothing is asked. Without it and without a terminal, the installer stops with exit code 2.

The terminal shows seven parts and their times. What the steps print goes to `/var/log/sokmo-install.log` (root only; the run before is in `sokmo-install.log.1`). The private link for the first owner is on the terminal and in `/root/sokmo-setup-link`, never in the log. It works once, for 24 hours, and the next run replaces it while there is no account yet. A link that no longer works opens a page with the two commands that help. That page is the same for a used, an old, a replaced and an invented link. Whoever makes the account with it is signed in. While a second factor is required, which is the default, the panel opens only the page for it until that is done. Without a terminal, only the name of that file is printed. `NO_COLOR` (as `sudo NO_COLOR=1 bash`), `TERM=dumb` and a small terminal give plain lines.

Options:

| Option | |
|---|---|
| `--domain` | The panel's domain. Required without a terminal. On a server that has the panel, it moves the panel to that domain |
| `--email` | Your contact address for Let's Encrypt. Optional. Since June 2025 it [sends no warning](https://letsencrypt.org/2025/06/26/expiration-notification-service-has-ended) before a certificate expires |
| `--web-server` | `nginx` (default) or `caddy`: what serves the panel. Only the first install can choose. Updates keep it. The installer refuses another one, one beside a web server that already runs, and, without this option, a server where Nginx runs already |
| `--version` | A release tag. Default: the newest release |

1. Resolves the release (`--version v0.1.0`, or the highest published `v<major>.<minor>.<patch>` that is not a prerelease; the agent's `agent-v*` releases in the same repository are ignored), downloads the archive, checksums and signature from GitHub Releases, and requires a valid signature, matching tag and matching SHA-256 digest.
2. Runs provision steps 01, 02, 05, 06 and 07 from the downloaded release, so the panel server gets the same packages, PostgreSQL, firewall and web server as app servers. Step 04 is skipped: the person installing may be logged in with a password. It prints how to run it.
3. Creates the `sokmo-panel` user and `/home/sokmo-panel/panel/{releases,shared}`, the same layout as a site. It stops (exit 3) if any of those paths, `shared/.env` or `current` is a symlink: the panel and the apps run as `sokmo`, and a root script that followed a planted link would change the file it points to.
4. Unpacks the release into `releases/<tag>-<first 12 digits of its checksum>/`, links `shared/storage`. A rebuilt archive of the same tag gets its own directory, so the running build is never replaced in place.
5. On the first install: gets `APP_KEY` from `./sokmo key:generate --show`, writes `shared/.env.installing` (mode 600, through `mktemp`) with `APP_ENV=production`, `APP_DEBUG=false` and `APP_URL=https://<domain>`, then creates the `sokmo` PostgreSQL role (random password, sent to `psql` on standard input, never on its command line) and database, and only then renames the file to `.env`. If the install stops in between, run it again: it finds `.env.installing` and continues with the same key and password. It refuses to continue if the database already exists without either file, or holds tables without its `.env`, because another key cannot decrypt the stored secrets.
6. On an upgrade, saves the database (see [Database backups](#database-backups)). Without a backup it stops here and changes nothing in the database. Then it runs `./sokmo migrate --force` from the new release, records the serving release and its units in `/var/lib/sokmo-installer/previous` (root only), then switches `current`.
7. Writes `sokmo-web.service`, `sokmo-worker.service`, `sokmo-maintenance.service`, `sokmo-background.service` and `/etc/cron.d/sokmo-panel`, and restarts the units. Within 30 s, `sokmo-web` must be active, run the binary of the new release, be the only program listening on `127.0.0.1:8000`, and answer `/up` with exactly `200`. If anything fails before that, or the run is stopped, it puts back the release that was live before (when there is one) with its units and restarts them; migrations are not reversed. If the run was killed outright, the record stays, and the next run that fails goes back to that release. If the server restarted, `sokmo-update-boot.service` goes back to it at boot.
8. Once the panel is healthy, deletes the record, writes the web server's file for the panel's domain and for the [own domains of status pages](../docs/status-pages.md#your-own-domain), and reloads the web server. If it refuses the new file, the previous one is put back. A name that no other file has gets a certificate only when the panel says so (`/internal/certificates`, which answers only this server). Then it installs the updater, and keeps the last five releases, plus the one it replaced.
9. Saves the domain, the email and the version in `/var/lib/sokmo-installer/settings` (root only). An update from the panel uses them.

Rerunning it upgrades the panel: `.env`, the database and storage are kept. Only one install or update can run at a time.

### On this server

The installer puts a root service beside the updater. Anyone who controls the panel can start it through `/run/sokmo-local-server.sock` and supply the first agent key. Whoever holds the matching private key then has the same rights the panel has on any other managed server. The service can retry with that key, but cannot replace it. It accepts only one public key line followed by the end of input. It uses the domain and web server that root saved, sets up an app and database server and runs only steps 03 and 08 from the root copy. It requires agent 0.23.0 or later to keep the owner’s password login and the panel’s PostgreSQL running as before. The panel can read the result and log in `/var/lib/sokmo-local-server/`. Older releases have no such socket.

Only an owner working in the first team can start setup with `POST /servers/local`. The server needs at least 900 MiB of memory, as the installer does, and a known address. The panel suggests 2 GB. The panel saves one server in the team’s default project and encrypts its agent key before asking the service to start. Another request returns the same server. There is no connect command or root login.

Setup has three steps. **Check this server** reads the local report. **Install the agent** sends the public key and waits for a report with its fingerprint. **Sign in** uses the saved host key and port to reach `sokmo@127.0.0.1`. Once the agent confirms its version and settings, waiting sites can start. Retry sends the same key, even after a worker stops. PostgreSQL stays on port 5432 because the panel uses it for sign-in, queued work and the cache.

Setup does not start on a server that already has the key of another agent, for example after an earlier copy of the panel was restored. Use that server from the list, or restore the copy that has its key. When neither exists, remove `/etc/ssh/sokmo/authorized_keys/sokmo` as root and try again.

After a restore, Sokmo keeps using loopback only when the machine’s Ed25519 host key matches the key saved for that server. Otherwise the server keeps its network address and loses the mark that says it runs the panel.

Before offering local setup, the panel can read `/var/lib/sokmo-local-server/status.json`. Older installations without the service and Docker have no file. The installer writes `ready` after starting the socket. Updates refresh only a missing or `ready` report. Root syncs the new file, renames it over the previous one and syncs the directory. The file belongs to `root:sokmo-panel` with mode `0640`, and the directory has mode `0750`.

Each version 1 report gives the installed `web_server` (`nginx` or `caddy`), `memory_mib` from MemTotal and the Linux `boot_id`. The installer checks the server's own public addresses, preferring IPv4. When it finds none, it omits `address`. A DNS answer alone cannot identify the server behind a proxy or NAT.

| `state` | What the panel knows |
| --- | --- |
| `ready` | The service is installed. The fields `step`, `reason`, `key`, `port` and `host_key` are null. |
| `running` | The service recorded the agent public key's OpenSSH SHA256 fingerprint in `key` and the current `step` before acknowledging the request. A different boot ID means the run was interrupted. |
| `done` | The agent answered and SSH on loopback presented this server's Ed25519 public `host_key` on `port`. Only this state has values for those two fields. |
| `failed` | The report keeps the run's facts, fingerprint and last step. Only this state has a `reason`, one of `provision`, `agent_unconfirmed`, `ssh_unverified` or `interrupted`. The log gives the next step. |

### Update from the panel

An owner of the first team starts it in Settings, About. The panel has no root rights: it sends a version number to a socket, and a root-owned updater does the rest.

| Part | What it is |
| --- | --- |
| `/run/sokmo-update.sock` | Only root and `sokmo-panel` can connect. Takes one line, such as `v0.2.0`, and answers `accepted`, `refused busy`, `refused version` or `refused setup` |
| `sokmo-update@.service` | Reads the line and answers it |
| `sokmo-update-run@.service` | The update. It goes on when the panel restarts or the connection is lost, and stops after 50 minutes at the latest |
| `sokmo-update-boot.service` | At boot, goes back to the old release if a restart cut an update or an install off, and finishes or undoes a [restore](#database-backups). It also ends the hold on the database packages that a cut-off run left |
| `sokmo-release-packages.service` | Only there when `apt` was busy at the end of a run. Tries every 10 minutes to end the hold on the database packages |
| `/usr/local/lib/sokmo-update/current/` | The updater and its own copy of the installer, with the signing key it trusts. Root only |
| `/var/lib/sokmo-update/status.json` | The progress, which the panel shows. The panel can read it, not change it |
| `/var/lib/sokmo-update/log` | Everything the last update printed |

- It installs only releases of `sokmo-io/sokmo`, and never a prerelease. The version must be newer than both the one that runs and the one saved in `/var/lib/sokmo-installer/settings`. The panel's user can change the `current` link, so the link alone cannot tell the updater which versions to allow.
- The installed copy of the installer downloads the release and checks its signature, tag and checksum before it unpacks anything. Then the installer inside the new release does the work, with the same steps as over SSH.
- If a step fails, the old release keeps serving, or serves again. Migrations are not reversed; the backup from just before them is kept.
- If the update stopped after the new release was healthy, the panel stays on the new release. The status then says `failed` and names the new version as `serving`. Update over SSH once to finish the last steps.

To see what happened on the server:

```sh
sudo cat /var/lib/sokmo-update/status.json /var/lib/sokmo-update/log
sudo journalctl -u 'sokmo-update*' -n 100
```

### Update over SSH

Use this when the panel does not open, or when it says that the server has no saved settings. Sign in to the server as an administrator and run the same line as at the first install:

```shell
curl -fsSL https://sokmo.io/install.sh | sudo bash
```

It takes the domain, the email and the web server of the first install. Without saved settings it asks for the domain and the email, and offers the domain in `.env`.

`Another run of the installer is still going` means that an update runs now. Wait for it to end.

### A lost password or second factor

`install.sh` writes `/usr/local/sbin/sokmo-rescue` (root, 0755) at each install and update. It is one command to open an account again ([how to use it](../docs/lost-sign-in.md)), not the start of a general `sokmo` command. It takes an email and `--second-factor`, and gives them as arguments to `sokmo:rescue` of the live release, which runs as the panel's user.

### Database backups

Every upgrade, from the panel or over SSH, saves the database before the migrations run. The files are in `/var/backups/sokmo` (root only), such as `sokmo-20261222T081500Z-v0.1.0.dump`: the time in UTC, and the version that ran. The last three stay, and so does the first one since the last upgrade that worked, because later copies can hold half of a failed migration. Its name is in `/var/lib/sokmo-installer/first-backup` until an upgrade works. The upgrade stops before the migrations if the disk has less free space than the size of the database plus 200 MB.

These copies are on the same disk and exist only for updates. They do not replace a backup of the server. For a lost server there is the nightly copy in your own storage, see [Sokmo itself](../docs/backups.md#sokmo-itself). The maintenance worker makes it with the `pg_dump` of the PostgreSQL that runs, in its own limits: a database of 1 GB took 46 seconds and 16 MB of memory for `pg_dump`, on a slice with 700 MB and one CPU. `restore.sh` takes such a copy too, once `age` opened it.

To go back to one, with the version in its name:

```sh
sudo bash /usr/local/lib/sokmo-update/current/restore.sh                                    # Lists the backups.
sudo bash /usr/local/lib/sokmo-update/current/restore.sh sokmo-20261222T081500Z-v0.1.0.dump
```

1. It restores the backup into a new database, `sokmo_restoring_<time>`, while the panel goes on. A backup that is not whole ends here.
2. It stops the panel and waits until its current jobs are done. From here on the panel is also off after a restart of the server, until the script is done.
3. It exchanges the two databases in one step and switches to the version of the backup. That version has to find all of its migrations and answer `/up` before a worker runs.
4. When anything fails, the database, the version and the update report from before are back, and the panel runs as it did. Once the checks pass, the script clears `/var/lib/sokmo-update/status.json` and saves the restored version in the installer settings before it starts the panel.

The root-owned updater stays in place. It reads the saved version on each request. After going back from `v0.3.0` to `v0.2.0`, you can use **Update now** for `v0.3.0` again without running the installer over SSH. Changing the `current` link by hand skips these steps.

If the copy was made while a panel update waited or ran, `sokmo:after-restore` marks that update as failed in the restored database. Older releases without this command leave it open. The script says when this applies.

That look happens on a port of its own (18000 to 18020), only from the server itself. People reach the restored panel only when it stays.

`/var/lib/sokmo-installer/restoring` says what the script is doing. After a power cut, `sokmo-update-boot.service` finishes or undoes the restore from it before the panel starts. When that is not possible, for example because PostgreSQL does not run, the panel stays off and `journalctl -u sokmo-update-boot` says why. Then repair that and run:

```sh
sudo bash /usr/local/lib/sokmo-update/current/restore.sh finish
```

Everything saved in the panel after the backup is lost there, so the database from before stays, as `sokmo_before_<time>`. The last line of the script says how to remove it when all is well.

The servers do not go back. After a restore:

- Sites and servers that were added after the backup still run, and the panel does not know them. Their numbers are not given to new sites, because the script takes the counters along.
- For each team that uses GitHub, open **Connections > GitHub**. If GitHub sends pushes elsewhere, check both addresses. Only when this panel replaces the old one should an owner or admin choose **Send pushes here** and confirm. The old address stops receiving pushes for every repository on that app. Leave it alone when testing a backup. After a move, push to a site’s branch and check that its commit appears in **Deployments**.
- The panel has the settings from the time of the backup. Compare the Environment tab of a site with its server before you save it.
- Work that ran or waited at the time of the backup, such as a deploy or a password change, does not go on. Before a worker starts, `./sokmo sokmo:after-restore` ends it as "not known", without touching a server or a bucket. The last lines of the script say how much there was. Look at the server before you start such work again. Why: [After a restore, nothing unfinished goes on](../docs/decisions/0039-a-copy-of-the-panel.md#after-a-restore-nothing-unfinished-goes-on). A version from before this command does go on with it, and the script says so. When a version does not even say which commands it has, the restore is undone.
- The copy has to open with the `APP_KEY` in `shared/.env`. When none of its secrets does, as on a new server without the keys of the recovery file, the script stops and says which lines to change. The panel then runs as it did.
- A panel with a nightly copy of itself makes a new one right away.
- The protection of a site is not sent to its server until somebody presses **Send these settings** on the Protection tab, because the server can have newer ones.
- People, passwords and access tokens are those of the time of the backup. Look at them, and remove again what you had removed since then.
- When a server has another site under a number, Sokmo leaves that one alone: a setup stops with the reason, and a removal takes the site out of the panel only. A removal needs sokmo-agent 0.17.0, which compares them.

`scripts/test-restore.sh` tries all of this with a PostgreSQL of its own.

### Panel queue workers

Use `QUEUE_CONNECTION=database` and `CACHE_STORE=database`. Run all three workers continuously. The scheduler runs `./sokmo schedule:run` every minute. Restart `npm run dev` to pick up the same workers locally.

| Unit | Command | Work |
| --- | --- | --- |
| `sokmo-worker.service` | `./sokmo queue:work --queue=high --concurrency=2 --sleep=1` | GitHub builds, deploys, rollbacks, environment updates, site setup and removal |
| `sokmo-maintenance.service` | `./sokmo queue:work --queue=maintenance --concurrency=4 --sleep=1` | Server setup, agent switches, agent updates and SSH key upkeep, up to four servers at a time, and the nightly copy of the panel |
| `sokmo-background.service` | `./sokmo queue:work --queue=default,background --concurrency=8 --sleep=1` | Notifications and older jobs on `default`, then metrics, uptime, favicons and live release checks on `background` |

Two site jobs share one process and one database pool. Different sites can deploy together. The panel locks the server and site while it checks for conflicts and queues a deploy. The queued or running record protects the site during SSH. A server must be ready and cannot switch agents during a deploy.

On a 1 GB panel, keep the two deploy slots and one maintenance slot. The managed server downloads and unpacks the build. The panel keeps up to 128 KiB of log text per step, about 1 MiB for eight steps per deploy, plus the models, temporary buffers and SSH processes. Check `free -h` and `systemctl show -p MemoryCurrent -p MemoryPeak sokmo-worker sokmo-maintenance sokmo-background` during two deploys and a provision before increasing concurrency. Include the web service, PostgreSQL and the OS in the budget.

A deploy or rollback has 150 minutes from the start of its job. It [checks the remaining time](../docs/architecture.md#time-to-switch-and-go-back) before changing the live release. Every minute, recovery checks deployments older than 155 minutes. A queued run fails only if its `deployments.run` message is gone from the database queue. Reserved and delayed messages count. A running deploy has its own 155 minutes from claim. A release that a server built, and whose deploy is not in the queue, is queued again after a minute. GitHub jobs can wait in the queue without using up attempts. A busy site retries every 30 seconds for up to 480 attempts (about four hours), with a separate limit of three errors.

After an interrupted deploy or rollback, the run stays failed. The background worker reads the site's `current` link as the site user, and asks again every five minutes for a day while it gets no clear answer. A confirmed release goes back into health polling. If the panel says **Live release unknown**, check where `current` points and verify the running service before deploying again. An HTTP response alone cannot identify the release.

Server setup and agent switches have 185 minutes from claim before recovery marks them failed. An upgrade gives work already in progress a fresh 185 minutes. Waiting jobs keep their place. After an interruption, check SSH access and retry from the server page. Setup keeps completed steps.

**Upgrades.** Use the updated installer. The migration moves waiting server jobs in the panel's `jobs` table to `maintenance`. It keeps their payloads and leaves reserved jobs alone. Keep all three workers enabled. Older jobs on `high`, `default` and `background` can still run.

The installer reloads the units before restarting them. `KillMode=mixed` sends SIGTERM to the worker so its SSH children can finish. The worker stops taking jobs and exits when its active jobs finish. The stop limits include failure handling and older jobs on their original queues. Both `high` and `maintenance` get 21,900 seconds (twice three hours plus five minutes). The background worker gets 6,900 seconds (twice 55 minutes plus five minutes). The installer waits for the web service and requests worker restarts asynchronously. A busy worker can show `deactivating` until its jobs finish. Check again after it drains.

For a manual upgrade, run `SOKMO_DB_STATEMENT_SECONDS=2400 ./sokmo migrate --force` (without it, an index that takes longer than 30 seconds is stopped), switch releases, install the units from `ops/install.sh` and run

```sh
sudo systemctl daemon-reload
sudo systemctl enable sokmo-worker sokmo-maintenance sokmo-background
sudo systemctl restart sokmo-web
sudo systemctl --no-block restart sokmo-worker sokmo-maintenance sokmo-background
systemctl is-active sokmo-web sokmo-worker sokmo-maintenance sokmo-background
```

Managed sites keep their own worker settings. Ready servers normally report every five minutes. After SSH failures the panel retries at intervals of 1, 2, 5, 15 and then 30 minutes. Two consecutive failures show **Unreachable** with the first failure time and latest error. Successful SSH polling clears the warning. HTTPS uptime checks continue independently every minute.

### Release asset contract

The installer expects each GitHub release of Sokmo to carry:

- `sokmo-linux-x86_64.tar.gz`, built on Ubuntu 24.04, holding at its top level `sokmo` (the binary), `public/` (with `public/build/` and `licences.txt`), `resources/views/` and `ops/` (this directory, with `install.sh` and `update.sh`);
- `sokmo-linux-x86_64.cdx.json`, the [list of parts](../docs/supported-versions.md#what-is-inside-a-release). The installer does not use it;
- `SHA256SUMS`, with a `# Sokmo <tag>` comment followed by a `sha256sum` line for the archive and one for the list, and one `# Security` comment for each security fix so far;
- `SHA256SUMS.sig`, a detached OpenPGP signature over the complete checksum file.

`.github/workflows/release.yml` builds and publishes all four files when a `v*` tag that matches `Cargo.toml`'s version is pushed. A tag with a hyphen (`v0.2.0-rc.1`) becomes a prerelease, which the installer skips unless it is named with `--version`. The workflow marks the highest panel version as "Latest" on GitHub. Agent releases are published by hand, with `gh release create --latest=false`. `.github/workflows/agent-parts.yml` then adds the agent's list of parts and its signed checksum.

**Running a release again** never replaces public files. [The publish script](../scripts/publish-release-files.sh) uploads only to a draft, and to a public agent release that has no list yet. For a public release it compares what it built with what is there. The same files: the run ends green. A missing or different file: it ends red and changes nothing. The public release still works. Make a new version only if you want to publish other files. Releases up to `v0.2.0-rc.13` and `agent-v0.21.0` were built before this rule, and running their workflows again would still replace files.

What may differ between two builds of one release: the serial number and the time in the list of parts, with its line in `SHA256SUMS`, and the signature, which holds the time of signing. The public signature must still be valid for the public checksums. The archive has to be the same byte for byte, so "Re-run all jobs" can end red when the compiler, Node.js or GitHub's build machine has changed since. "Re-run failed jobs" uses the archive that is already built, for up to 7 days.

If adding the files of an agent stops halfway, the next run asks you to delete the files that are there. Then it adds all four.

GitHub can also [lock the files of public releases](https://docs.github.com/en/code-security/concepts/supply-chain-security/immutable-releases). It is off. Before turning it on, agent releases must stay a draft until `agent-parts.yml` has added its files.

Before an agent is published, the last released panel must be able to read its answers: `scripts/check-panel-reads-agent.sh <panel tag> crates/sokmo-engine/tests/agent-answers/<agent version>`. Run it from the first panel release on; there is none yet. What it prints as `NOT UNDERSTOOD`, also a job with an end that this panel does not know, needs [a new command](../docs/architecture.md#what-an-answer-of-the-agent-may-change). The other way needs no step: CI reads the kept answers of the older agents with every change of the panel.

An installed updater has no terminal. It starts the next release's `ops/install.sh` with `--verified <folder> --version <tag> --domain <host> --email <addr>` and the installer's lock on file descriptor 9, and records the lines that the steps print. Keep these options, `status.json` and `/var/lib/sokmo-installer/settings` working in every release, or older panels cannot update.

The installer uses `gpgv` with the [pinned signing key](../SECURITY.md#panel-release-signatures).
You can also verify build provenance with `gh attestation verify sokmo-linux-x86_64.tar.gz --repo sokmo-io/sokmo`.

### Publish a security release

A release can say that it closes a security problem. The panel then shows a red notice until the update is there, and sends one message to the channels of its owner's team. Only panels that have the problem do this.

The mark is a comment in the signed `SHA256SUMS`:

```text
# Security v0.1.1 since v0.1.0: Anyone with a link could read the log of a deploy.
```

First the release that closes the problem, then the first version that has it, then one plain sentence. Every release carries all marks so far, so a panel that skips versions reads only the newest file. Words in the notes of a release, or lines that the signature does not cover, count for nothing. Keep this format in every release, or older panels cannot read it.

1. Fix the problem in private, in a [draft security advisory](https://docs.github.com/en/code-security/security-advisories). Find the first version that has it: `git tag --contains <commit that brought it in> 'v*' | sort -V | head -n 1`.
2. In the commit of the fix, raise the version in `Cargo.toml` and add a line to `scripts/security-releases.txt`. One line for each problem, and never remove an old one.
3. Say in the sentence what could happen and to whom, not how to do it: "Anyone with a link could read the log of a deploy." 20 to 200 letters, no names, no numbers of issues.
4. Run `bash scripts/security-releases.sh marks v0.1.1`. It prints what the release will say, and refuses a line that is not complete. The release workflow does the same before it builds anything.
5. Merge, and push the tag `v0.1.1` right after it: from the merge on, everybody can read what the problem was.
6. When the workflow is done, look at the end of `SHA256SUMS` in the release. Its notes begin with "Security fixes" and your sentence; keep that part when you write the notes yourself. Press **Check now** in a panel that has the problem. It has to show the red notice.
7. Publish the advisory with the same sentence, the versions and the command to update. Panels learn of the release by themselves within three hours.

`SHA256SUMS` may have at most 262,144 bytes, about a thousand marks, because a panel reads no more. The release workflow refuses a longer one.

A wrong line is corrected with the next release: change it, raise the version and tag again. The files of a release that is out are not replaced, because a panel reads them once.

A release that is taken back leaves the notice in every panel that has the problem, but without a way to update. Publish the next version soon.

What the owner reads in the message:

> **Update Sokmo: v0.1.1 closes a security problem.** Anyone with a link could read the log of a deploy. Your panel has this problem. Press Update now in the panel, or run the command on its server. Your apps keep running.

## App build workflows

`github-actions/deploy-rust.yml` and `deploy-go.yml` are for the **apps** Sokmo deploys, not for Sokmo. The panel fills them in for the app it finds in a repository (`src/services/build_file.rs`) and offers the file to add. By hand, copy one to `.github/workflows/sokmo.yml` in the app's repository and set `BINARY_NAME`.

`deploy-php.yml` is for Laravel PHP: set `PHP_VERSION` to the version of the site. See [below](#laravel-php).

Checked on 23 December 2026 with apps on Laravel for Rust 0.5 and Laravel for Go 0.5, on Ubuntu 24.04 and 26.04.

On each push to `main` (or a manual run), on `ubuntu-24.04` to keep the older glibc baseline, they:

1. build the frontend first (`npm ci`, `npm run build`, or `build:ssr`);
2. build the binary: `cargo build --release --locked`, or `GOOS=linux GOARCH=amd64 go build -trimpath`;
3. check the binary and the Vite manifest exist;
4. package `release.tar.gz` with the binary, `public/` (without `public/hot`), `resources/views/` and, when the app has translations, `lang/` for Rust, and `bootstrap/ssr/` if present, plus `.sokmo-built-with`, one line such as `Go 1.27.1`;
5. upload it as the artifact **`sokmo-<sha>`**, where `<sha>` is the pushed commit.

The artifact is a zip that holds `release.tar.gz`; the tarball inside keeps the binary's executable bit, which artifact zips lose. The deploy engine downloads the artifact, unzips it, and extracts the tarball into `releases/<sha>-<artifact-id>/`. The `.sokmo-release` marker holds the folder name. Older releases use the commit alone for both. Leave them in place.

The panel checks the complete folders after deploys and rollbacks and during server polls. The first poll after an upgrade replaces the initial estimate from deployment history. A failed read leaves the last list in place. The engine normally keeps the five most recently used folders and always protects the current and previous releases.

The version comes from the repository: `rust-toolchain.toml` wins over the stable Rust the workflow installs, and `go.mod` names the Go version. The download step reads `.sokmo-built-with` and the panel shows it when it is a plain Rust, Go or PHP version. A release without the file deploys as before. How to pin and raise a version is in [Rust, Go and PHP versions](../docs/build-versions.md). `cargo test --test build_workflows` runs the workflows' own steps with stand-in compilers.

A Laravel for Rust app reads its translations from `lang/` while it runs. A workflow copied before 23 December 2026 leaves that folder out, and the app then answers in English without an error. Add this line below the one that copies `resources/views`:

```sh
if [ -d lang ]; then cp -a lang "$release/lang"; fi
```

A Laravel for Go app has its translations inside the binary and needs nothing.

### Laravel PHP

`deploy-php.yml` runs `composer install --no-dev`, then `npm ci` and `npm run build`. An app without a `package.json` needs no Node: leave out the `setup-node` and **Build frontend** steps, as the create page does. The step that can read the optional `COMPOSER_AUTH` secret for private packages runs without scripts and plugins, so no code of the app or of a package can see it. The build stops when an app with a Vite config has no manifest in `public/build/`.

The archive holds the app with `vendor/`, and leaves out `.git`, `.github`, `node_modules`, `storage`, every `.env`, `auth.json` and `public/hot`. The server has its own `storage` and `.env`.

Sokmo does not run an Inertia SSR process yet; the workflows package `bootstrap/ssr/` so a later unit can.

### Your app sits behind the web server

Caddy or Nginx on the server ends HTTPS and passes each request to the app on `127.0.0.1`. Until the app trusts that proxy, it sees plain `http`: redirects and the URLs it builds start with `http://`, and `request.ip()` is `127.0.0.1` for every visitor (so rate limits key on one address). Trust loopback once in the app:

```rust
// Laravel for Rust: src/app.rs
.with_middleware(|middleware, _| {
    middleware.trust_proxies(["127.0.0.1", "::1"]);
})
```

```go
// Laravel for Go: bootstrap/app.go
Middleware: func(m *laravel.Middleware, cfg *config.Config) {
	m.Proxies = []string{"127.0.0.1", "::1"}
},
```

## Live check on a fresh Ubuntu 26.04 droplet

Use a disposable x86-64 droplet with at least 1 GB RAM and 2 GB free. Choose an SSH key you also register in the panel. Keep a root shell and provider console open until a second login works. Use a panel build with these scripts and confirm the configured Sokmo apt repository offers an agent built with these changes.

1. **Before connecting**, run the following in a root Bash shell. Expect `ubuntu 26.04 resolute x86_64`, sudo-rs, and an SSH port that matches your login. Check the configured `resolute`, `resolute-updates` and `resolute-security` suites.

   ```bash
   . /etc/os-release
   echo "$ID $VERSION_ID $VERSION_CODENAME $(uname -m)"
   sudo --version
   stat --version | head -1
   grep -E '^(URIs|Suites):' /etc/apt/sources.list.d/ubuntu.sources
   sshd -T -C user=root,host=localhost,addr=127.0.0.1 | grep -E '^(port|permitrootlogin|pubkeyauthentication) '
   systemctl show -p ActiveState -p Listen ssh.socket
   ```

2. **Connect** from Servers → Add a server. Leave PostgreSQL at 18 and the web server at Nginx. Run the one-time command on the droplet. Confirm the Ubuntu and mirror checks pass, all eight steps finish, step 2 says "Restarted once to use the updates" when Ubuntu asked for it, the server is Ready without "needs a restart", and the SSH user is `sokmo`. Open another SSH session with your original key before closing the first. Confirm your key remains and the temporary `sokmo@bootstrap` key is gone.

3. **Check the host** as root. Expect `resolute-pgdg`, PostgreSQL 18 on loopback, key-only SSH, an active SSH jail, the actual SSH port and web ports allowed, and a configured agent with zero tuning errors. Expect only the agent as root and dash as site users in the sudo listing. The sudoers file should be `0:440` and the key file `0:644`. Review any restart or clock warnings. The guard is a oneshot unit, so check its enabled state and live rules.

   ```bash
   grep '^Suites:' /etc/apt/sources.list.d/pgdg.sources
   apt-cache policy postgresql-18 sokmo-agent
   runuser -u postgres -- psql -XAtc 'SHOW server_version; SHOW listen_addresses'
   sshd -t
   sshd -T -C user=sokmo,host=localhost,addr=127.0.0.1 | grep -E '^(authorizedkeysfile|passwordauthentication|kbdinteractiveauthentication) '
   grep -c 'sokmo@bootstrap' /root/.ssh/authorized_keys
   ufw status
   fail2ban-client status sshd
   systemctl is-active ssh.service nginx cron unattended-upgrades postgresql@18-main
   systemctl is-enabled sokmo-guard.service
   nft list table inet sokmo_guard
   timedatectl show -p NTPSynchronized
   needrestart -b -r l
   visudo -c
   sudo -l -U sokmo
   stat -c '%u:%a %n' /etc/sudoers.d/sokmo /etc/ssh/sokmo/authorized_keys/sokmo
   runuser -u sokmo -- sudo -n /usr/sbin/sokmo-agent version </dev/null
   ```

4. **Deploy both runtimes**. Point two DNS names at the droplet. Create one Rust site and one Go site with separate managed users, one worker and the scheduler enabled. Deploy a build with a migration and a working `/up` endpoint to each. Repeat the following as root for each domain, replacing `rust.example.com` and using the folder name shown in Site settings. Expect HTTP 200, active services and timer, each site owned by its own account, a `750` release directory and `600` environment file. The first dash command must print the site username. The last two commands must be denied.

   ```bash
   domain=rust.example.com
   slug=rust-app
   user=$(systemctl show -p User --value "$slug-web.service")
   base="/home/$user/$slug"
   curl -fsS -o /dev/null -w '%{http_code}\n' "https://$domain/up"
   systemctl is-active "$slug-web.service" "$slug-worker@1.service" "$slug-scheduler.timer"
   units=/etc/systemd/system
   systemd-analyze verify "$units/$slug-web.service" "$units/$slug-worker@.service:$slug-worker@1.service" \
       "$units/$slug-scheduler.service" "$units/$slug-scheduler.timer" "$units/sokmo-guard.service"
   stat -Lc '%U:%G %a %n' "$base/current" "$base/shared/.env"
   id "$user"
   runuser -u sokmo -- sudo -n -u "$user" /usr/bin/dash -c 'id -un'
   runuser -u sokmo -- sudo -n -u root /usr/bin/dash -c 'id -un'
   runuser -u sokmo -- sudo -n -u postgres /usr/bin/dash -c 'id -un'
   ```

5. **Exercise recovery**. Save an environment change in the panel, restart the worker, read its journal and check that a scheduled job runs. Deploy a second build, roll back and verify the previous release and `/up`. Reboot the disposable host, reconnect and repeat the service, guard, agent and HTTP checks. Check that both site UIDs appear in the guard set. For panel installation, use a separate fresh host and the [panel installer](#panel-installer) with a release containing the updated steps. Verify `/up` and `systemctl is-active sokmo-web sokmo-worker sokmo-maintenance sokmo-background` there.

## Checks run on these files

- `bash -n` and ShellCheck 0.12.0 on every script: no findings with the default checks (`shellcheck ops/install.sh ops/provision/*.sh ops/provision/health/*.sh`). CI (`.github/workflows/ci.yml`, job "Server scripts and templates") runs both on every push, also for the health scripts.
- The health scripts' parsing was run on macOS against fixture `df`, `/proc/meminfo`, `/proc/loadavg`, `reboot-required.pkgs` and `apt-check` output (a `/home` mount with a space, btrfs-style `-` inode counts, duplicate and malformed package names). The needrestart file was checked with `perl -c`.
- The Caddy templates (`Caddyfile.site`, the main Caddyfile that step 7 writes with and without an email, with an empty `sites/` directory, and the installer's panel block): `caddy adapt --validate` and `caddy validate` with Caddy 2.11. A local run behind `reverse_proxy` confirmed that `?Referrer-Policy` keeps the app's own header, HSTS is added, and `Server` is removed.
- The systemd units: `systemd-analyze verify` runs in CI on Ubuntu 24.04 against the rendered templates (it cannot run on macOS, where these were written).
- `scripts/test-installer-recovery.sh` runs the panel installer and the updater in a temporary directory with stubbed `systemctl`, `psql`, `pg_dump`, `curl`, `caddy` and `nginx`. It stops a first install, an upgrade and an update from the panel at every command, with `KILL` and with `TERM`, and checks that a rerun finishes with the same credentials, that the previous build keeps running and that the update's status is final and true. It also covers an install behind Nginx, wrong requests, bad releases, failed backups, planted symlinks, somebody's own file beside the panel's site and a power cut, also one after which the web server refuses the new site. On Linux it also checks the health check against the real `ss` and `/proc`. CI runs it on Ubuntu 24.04 for every 10th command; it needs bash 5, flock, gpg and the GNU tools.
- The panel installer and the updater ran on two real servers, Ubuntu 24.04 and 26.04, with test releases signed by a test key (22 December 2026). That covers a first install, good updates, wrong requests, releases with a bad signature, a failing migration, a web server that does not start, a failed backup, a process killed or stopped while preparing, migrating and checking health, a reboot and a power cut during the migration and the health check, and restoring a backup. The previous release served again after every failure. The power cuts showed that the recorded step could be one behind, which is fixed.
- The scripts for managed servers ran as a whole on real servers with Ubuntu 24.04 and 26.04, set up through the panel (28 December 2026). `scripts/test-postgresql-on-server.sh` checks each version of PostgreSQL on such a server before a release. The panel installer runs only the provision steps it needs.
