# Architecture

> Draft, 2026-12-19. This document follows the PRD ([`prd/sokmo-v0.1.md`](prd/sokmo-v0.1.md)).

## Parts

```
 you / agent ──HTTPS──▶ Sokmo panel (own droplet)
                         ├─ Laravel for Rust + Inertia React
                         ├─ PostgreSQL (panel data)
                         ├─ Queued jobs: provision, deploy, rollback
                         └─ MCP endpoint (rmcp)
                               │ SSH (pinned host key, per-server identity)
                               ▼
                         App server (Ubuntu 24.04)
                         ├─ Web server :443 ─▶ 127.0.0.1:<port>
                         ├─ systemd: <site>-web, <site>-worker@1…N
                         ├─ systemd timer → scheduler oneshot every minute
                         └─ PostgreSQL (app data)

 GitHub push ─▶ Actions builds binary + public/ ─▶ artifact
            └─▶ webhook to Sokmo ─▶ deploy job
```

## Server access

The server row selects a single SSH identity. Existing rows default to `root`. Provisioning ends with agent enrollment, also available as an audited owner/admin action on ready servers. Both connections use the same pinned host key. The panel stages an encrypted Ed25519 key per server, checks the agent version over the new connection, registers each site, retires its old bootstrap key and saves `ssh_user = sokmo`. A failed switch keeps root selected and reports the error. Enrollment and upgrades enforce key-only SSH, restrict forwarding, set login and keepalive timeouts and limit how many open sign-ins one address can have. The agent checks that root public key authentication remains enabled, sets root login to keys only unless an administrator already set `PermitRootLogin no`, and leaves `MaxAuthTries` to the administrator.

The agent runs health checks directly. It may run `/usr/bin/dash` as any member of `sokmo-sites`, which deliberately gives the panel control of all managed sites. Each managed account retains a private primary group. The agent can run only `/usr/sbin/sokmo-agent` (the signed `sokmo-agent` package from apt.sokmo.io) as root. Its typed operations validate site settings, derive paths and unit names, and serialize changes under `/run/sokmo-agent.lock`. From 0.16.0 `unit <id> restart`, `start` and `stop` wait for systemd without that lock, because a worker may need 150 seconds. They keep only `/run/sokmo-site-<id>.lock`, which every command that changes the units of the same site takes first. `site apply` and `site remove` still keep both while they wait, so a change of a domain holds up the other sites. When the number of PHP sites changes how each keeps its processes, a site that is busy gets its new pool within about five minutes, from `php count`. A root-only registry in `/var/lib/sokmo/sites/<id>.json` binds the UID, public ID, slug, hostnames, port and service settings. PostgreSQL uses the same ownership mark on both paths. Journal queries combine the site UID with trusted unit names or the scheduler tag.

Agent 0.5.0 keeps protocol 1. The package and panel run `configure` under a second lock shared with site operations. Bootstrap can hold the main lock across apt without deadlocking postinst. Required security setup controls the configured stamp and the package result. Tuning runs each step independently. The root-only `/var/lib/sokmo/tuning.json` records the version and one line per failure. It says that it is not finished until the run ends. The panel checks `tuning_errors` on the version response, fetches `tuning status` for the Updates tab of the server, clears `servers.tuning_error` at zero and shares the hourly retry limit with package updates.

Each site upgrades independently. The agent accepts the current files, its exact recorded installation or, for a 0.4.0 record without saved contents, the frozen units, Caddy site and matching cron job. A switch from root also accepts the web and worker units as they were before 0.16.0. With sites, it needs that version. A failed upgrade restores that site’s files. New limits apply on the next deploy or restart. Existing root-mode cron rows keep their names until enrollment reapplies the sites and switches the login. The timer never overlaps runs and the scheduler times out after ten minutes. All three services share a Unix user and leave its IPC objects intact on exit.

**Web server.** Each server with sites has one, chosen when it is added: Caddy, or Nginx ([decision 0029](decisions/0029-nginx.md)). It cannot be changed later. Its paths, templates, checks and tuning are behind `WebServer` in `crates/sokmo-engine/src/web_server.rs` ([decision 0028](decisions/0028-web-servers.md)). The panel keeps the choice in `servers.web_server`. The agent reads `/var/lib/sokmo/web_server.json`, takes Caddy when there is no such file, and refuses a site for another web server.

**Visitors without a site.** A server answers its IP address, and a domain that no site has, as the owner chose: a short page, one of its sites, an address to send to, or nothing ([decision 0031](decisions/0031-visitors-without-a-site.md)). `visitors apply` of the agent takes both answers at once, writes one file for the web server, asks its own server like a stranger, and puts the old files back when that fails. The panel keeps the answers in `visitor_answers`; without a row the server does what it does by itself.

Caddy tuning preserves other global options and warns about custom `servers` blocks. PostgreSQL tuning appends `pg_stat_statements` to the effective preload list and warns if a later setting overrides it.

The server owns the reboot policy and PostgreSQL restart state. The panel caches both from version checks. Owners and admins can opt in to unattended reboots at 03:30 server time or confirm a pending PostgreSQL restart. Turning reboots off needs no confirm: the toast’s Undo turns them on again. The panel records each result in the diary. Configure validates and reloads the running cluster. It can restart PostgreSQL automatically when the registry is empty. With registered sites, startup settings wait for manual confirmation or the next server restart.

See [agent enrollment and recovery](../ops/README.md#agent-enrollment-and-recovery) for the bootstrap trust model and upgrade checks.

## Jobs on a server

Agent 0.11.0 runs work that must not depend on the panel's connection ([decision 0025](decisions/0025-backups.md)). It measures a dump of a site's database. From 0.12.0 it also makes a [backup](backups.md), and installs and removes PHP versions. From 0.15.0 it also [installs MySQL](#mysql-on-a-server). From 0.14.0 it changes the PHP version of a site, and from 0.15.0 it [restores a backup](backups.md#restore-a-backup).

- **Start.** The panel sends an ID (a version 7 UUID), a kind and limits. The agent checks the ownership mark of the database or, for PHP, the server's role and Ubuntu version. It writes `/var/lib/sokmo/jobs/<id>.json` and starts `sokmo-job-<id>.service` with `systemd-run`. The request reaches the unit through a named pipe in `/run/sokmo-jobs`, never through arguments or a file.
- **Once.** Sending the same ID again only returns its status, so the panel can repeat a request after a lost connection. IDs more than a day from the server's clock are refused, and files are kept for 7 days. A second job gets the answer `busy`.
- **End.** The unit writes its own result. If it cannot, systemd calls `job finish` with the reason: time, memory or cut off. After a power loss, the next status, stop or start marks the job as interrupted.
- **Limits.** Time, memory and file size come with the request. The unit has low CPU and disk priority and can write only in the jobs folder. A job that installs or removes packages is the exception: apt and the packages' own scripts write everywhere, so it has the same rights as unattended-upgrades. The database program's own work for a dump is outside these limits.
- **Content.** A status has times, a size and words from fixed lists. It has no text from other programs, because that can hold names, URLs or data. The unit's output is thrown away for the same reason. There are three exceptions. One is the names of missing PHP extensions: at most 20, each short and of plain letters, digits, `-` and `_`. Another is the names of tables that are not in InnoDB: at most 20, without control characters. The third is what apt and dpkg say in a job that installs or removes PHP.
- **Output of apt.** Only lines of a known shape pass (`crates/sokmo-agent/src/php/said.rs`): a package that is unpacked, set up or removed, the sums, and errors of apt and dpkg. A package's own script can print a password it just made, so a list of what to hide would not be enough. An address in an error keeps only its host. The status holds the last 100 lines of at most 160 plain characters, and how many came before them, so the panel asks for a status and adds only what is new. The file is written at most once a second for this, and a failed write does not stop apt. An older agent sends no lines, and an older panel ignores them.
- **Backups.** The panel opens a multipart upload in the team's bucket and signs one URL per part, for 24 hours. The agent runs `pg_dump`, encrypts its output with the team's public age key and sends each part with `curl`, which gets the URL through a pipe. One part is in memory at a time. After the job succeeds, the panel compares the parts and the size and completes the upload. Otherwise it aborts it, and tries that again until storage confirms. `backups.move-along` runs every minute to start due and waiting backups and to go on with ones a restart cut off. `backups.tell` sends the alerts, and `backups.delete-old` marks what is past its time every hour. One job per bucket then deletes the marked files; a row goes only after storage confirmed.
- **Restores.** The panel reads the start of the backup file, opens its header with the team's key and sends the server only the key of that file, with a signed link to read it. The agent feeds the file through `age` to `pg_restore`, which signs in as a temporary login with the rights of the site's role. Until the job is done, the database is called `sokmo_restore_<job>`; then it becomes `<name>_restored_<time>`, with a comment that holds the site's mark and the job. A switch closes the app's connections and renames both databases in one transaction. `job finish` removes what an unfinished restore made, and tells a switch that happened from one that did not. `backup_restores` holds where a restore stands, and `restores.move-along` goes on with it every minute.
- **The same for MySQL** (`crates/sokmo-agent/src/jobs/mysql.rs`). `mysqldump --single-transaction --skip-lock-tables --quick` goes through a filter that looks at each line (`script.rs`), then through gzip, and on the same way. The filter takes out `DEFINER` and looks for `-- Dump completed`: without that line the backup failed, whatever the exit code says. Each job has its own account, named like the job, that only root of the server can use over the socket. For a dump it can read the one database and run its functions, which MySQL asks for to show some views. For a test it can only change `sokmo_restore_<job>`. MySQL's root never reads a table or a dump. The next job removes what a lost one left. `backups.database_kind` and `backups.database_release` say what made a backup.
- **Locks.** Jobs use `/run/sokmo-jobs.lock`, only while a command starts, stops or corrects one. They never take the main lock, so deploys go on. A change of PHP version takes it for moments: to begin, to write the units and to save the version.

## Database programs on a server

Every server has at most one PostgreSQL, and at most one of MySQL and MariaDB beside it ([#50](https://github.com/sokmo-io/sokmo/issues/50)). The version of PostgreSQL is in `servers.postgres_version`, because the setup of a server installs it. The other one has a row in `server_databases`, and the database itself refuses a second row for a server. `Server::programs` gives all of them as one list, and nothing else asks the two places apart.

- **Kind of a site.** `sites.database_kind` says which program a site's database is in, wherever that database is. When it is on another server, the kind must be a program of the server in `database_server_id`.
- **Install.** The panel refuses what it knows already: the other program, too little memory, an Arm processor, an agent before 0.15.0. Then `InstallDatabase` starts a job on the server and follows it, like the installation of a PHP version. The state and its message are saved together, so a lost connection never leaves one without the other.
- **Memory.** `php/room.rs` in the engine says what each program gets, for the panel and for the agent. Two programs on one server get a third more cache together than one alone, and the PHP sites get less room.
- **Readings.** The agent tells which programs run, their exact version, their memory and their connections. The panel asks every five minutes and keeps only the newest answer. Numbers older than half an hour are not shown.
- **The panel's own database** is always PostgreSQL. None of this changes it.

### Does the database answer

`/up` of a site often needs no data, so it stays 200 while the database is away. `src/jobs/ask_databases.rs` therefore asks once a minute ([#491](https://github.com/sokmo-io/sokmo/issues/491)). The code is in `src/actions/database_answers.rs` and `crates/sokmo-agent/src/database/answers.rs`.

- **What it costs.** One SSH connection and one small command per minute, for each server with a program that a site uses. Nothing else travels over SSH each minute: the checks of sites are HTTPS, and the reading of a server comes every 5 minutes. A connection held open would keep a session in the memory of each small server. `scripts/test-agent-database-down.sh cost` measures one question on a server.
- **What counts as running.** It takes connections: `pg_isready` and `mysqladmin ping`, over the socket. Both need no password and write nothing, and a program with all its connections in use still answers. systemd is asked only about a silent one, to tell a stopped program from one that hangs.
- **When it counts.** `database_monitors` has a row for a program that failed. Pages and messages wait for the same number of checks as for a site. A check does not count while the locks of the agent or of dpkg are held, for at most 10 minutes, or in the first 3 minutes of the server. After 5 minutes without an answer the count begins again.
- **One message.** The sites on that database stay quiet while its checks fail, and `server_changes` leaves the program out of its own message. It stays quiet only when a message has already named this program.
- **Start.** `POST /servers/{server}/databases/{kind}/start` runs `database start`, which waits 45 seconds. A program that runs and does not answer is restarted. The log lines pass the redactor of the server's sites.

## An app server and a database server together

"App and database on two servers" saves both servers, both droplets and one row in `server_pairs` in one transaction, so the same
attempt never makes them twice. From there each droplet goes its own way, with its own steps and its own retry.

- **The network.** Sokmo asks DigitalOcean for the default network of the region and names it for both droplets. When there is none
  yet, DigitalOcean chooses. What counts is the network that DigitalOcean reports for each droplet afterwards: only when both are
  known and equal is the connection private. Otherwise it goes over the public address, encrypted.
- **The order.** When both servers are ready, `ConnectServerPair` installs MySQL if it was chosen, opens the port of the database
  program for the address of the app server alone, connects from the app server to that port, and closes it again when no site
  uses it. `servers.follow-pairs` looks each minute for pairs that wait.
- **The proof.** Only an answer on that port makes a pair "connected". An agent that cannot open the port for the test leaves the
  pair "not tested", and never "connected".

PostgreSQL is part of the setup of every database server, so a server with MySQL has both.

**Two servers that somebody has already** use the same row and the same job. `POST /server-pairs/own` makes a draft with its own
command for each new half, or takes a server that is in Sokmo. The same attempt never makes them twice.

- **The network has to be proved.** Two networks can use the same private addresses, so equal ranges say nothing. The database
  server waits up to 20 seconds on its private address with a random word (`database.prove`, agent 0.15.0), its firewall is open for
  the private address of the app server alone, and the app server has to bring the word back. Sokmo tries at most three pairs of
  addresses, and saves the one that worked. An older agent on the database server cannot do this, and the pair is "not tested".
- **A site without a tested pair** does the same in its setup. When an update does not help an older agent, it takes the encrypted
  way. A pair whose saved addresses no longer fit is tested again there. A server has one saved private address: while a site or a
  tested pair uses it, a test with a third server does not change it, and that one takes the encrypted way in another network. The
  addresses are compared once more, with both servers locked, in the transaction that saves the way of a site.
- **Test again** does this once more for an encrypted pair, until a site uses it.
- **An old MySQL** changes the program of the pair to PostgreSQL. `SOKMO_KEEP_OPEN` carries the port and the address of the app
  server to step 6.

## PHP on a server

Agent 0.12.0 installs PHP 8.3 to 8.6 beside each other from packages.sury.org ([#4](https://github.com/sokmo-io/sokmo/issues/4)). Agent 0.13.0 sets up Laravel PHP sites on them, and 0.14.0 changes the version of a live one. The panel asks for both: the setup of a site installs its version first, and `site_php_changes` holds each change until the job on the server ends. Its log keeps our own sentences and the last 200 lines of apt between them.

- **Trust.** The agent carries the source's public key and checks its fingerprint before it writes anything. The key expires on 4 February 2028; an agent with the renewed key replaces it on every server. The pin in `/etc/apt/preferences.d/sokmo-php` lets in only `php8.*`, `php-common` and `libpcre2-*`. If apt cannot read the source, or another source clashes with it, all four files go away again.
- **Install.** A job, sent once per version. It first finishes what an interrupted run left, masks the package's own FPM service, downloads, then installs, and checks that PHP and PHP-FPM start. Nothing happens when the version is complete. It refuses if the package's own service already runs. It never removes a package.
- **Waiting.** While another program holds a lock of apt or dpkg, the job tries again for up to 10 minutes and then ends with "Another program is installing packages".
- **Cut off.** Only the agent's process hears of a stop or the time limit. During a download it ends at once. While dpkg works it lets dpkg finish, because a killed dpkg leaves apt broken. If the kernel ends apt because memory runs out, the job repairs apt before it reports. If everything is killed, systemd's call to `job finish` does.
- **Updates.** `/etc/apt/apt.conf.d/54sokmo-php` allows the origin `deb.sury.org` in unattended-upgrades. How a running site gets the new files is below.
- **Sites.** The request of a PHP site carries `runtime` and `php`; older agents refuse both, and Rust and Go sites send neither. It gets the files of any site plus `<site>-web.socket` and the PHP-FPM settings `<site>-web.conf`. What is Laravel's own is in `crates/sokmo-engine/src/laravel_php.rs`; the rest fits any PHP app. `crates/sokmo-agent/src/folders.sh` closes the folders to the web server, as the site's user.
- **Apply and removal.** Both hold `/run/sokmo-php-use.lock`. An apply does not wait for it: it says that a version is being removed. A removal waits, and then finds the new site.
- **Change of version.** A job, `change_php`, with the site, its owner, the version and the health page. The steps are in [decision 0026](decisions/0026-php-sites.md#5-changing-the-version-of-a-live-site), the code in `crates/sokmo-agent/src/change.rs`. `job start` refuses at once what cannot work. `site apply` with another version is refused and points to the job.
- **What a change leaves for others.** `/var/lib/sokmo/sites/<id>.changing` exists from the first unit file to the end, and `<id>.deploying` says until when a deploy may go on. With a `.changing` file and no running job, `sokmo-agent php repair` puts the site back. It also runs when the server starts.
- **How a change ends.** "Undone" means that the old version answers again. "Not restored" means that the site needs a person: the old units are back, but the health page does not answer. After a time limit or a stop, the agent puts the units back and restarts them, but does not ask for the health page again.
- **In the terminal.** `/usr/bin/php` leads through `update-alternatives` to `/usr/lib/sokmo-php`, a short shell program (`crates/sokmo-agent/src/php/terminal.sh`). In `/home/<user>/<site>` and below, links resolved, it reads the version from `<site>-web.service`; elsewhere from `/etc/sokmo-php`. Then it becomes `/usr/bin/php<version>`. The unit file is the only place that names a site's version, so a change and its undo need no step of their own. It runs with the rights of whoever types it and starts nothing else.
- **Background work.** A limit for the memory of one job stands in the units of the workers and the scheduler, and PHP takes it from there through `/usr/lib/sokmo-php-jobs/memory.ini` (`crates/sokmo-engine/src/php/jobs.rs`). `change_php` restarts only the workers for it.
- **The server's choice.** `php terminal <version>` writes `/etc/sokmo-php`. The first install, or the first agent from 0.14.0 on, writes what `php` was until then; no later install touches it. If `php` is already something else, such as `/usr/local/bin/php`, PHP 7.4 or a version set by hand with `update-alternatives`, it stays, and `php status` names it as `other_php`.
- **Web and terminal.** `php status` asks PHP-FPM and the command line of each version for `memory_limit`, `max_execution_time` and `date.timezone` and lists those that differ. The units and pools of sites set none of them, so the answer is the same for every site of a version.
- **Removal.** A job. It refuses while a unit file in `/etc/systemd/system` or a registered site names the version, any process runs it, or it is the choice for the terminal and another version is installed. It simulates first: if apt would remove any other package, it stops. The source stays, because `libpcre2` still gets its updates there.
- **After a failed change.** Before it sends a change, the panel asks which versions the server has. If the try fails and the version came with it, is still there and nothing uses it, the settings of the site offer to remove it (`src/actions/php_leftovers.rs`). The state is in the same row, `site_php_changes.leftover`. `sites.move-php-changes-along` starts a removal that a restart of the panel cut off, as it does for a change.

## MySQL on a server

Agent 0.15.0 installs MySQL 9.7 or 8.4 from repo.mysql.com ([#50](https://github.com/sokmo-io/sokmo/issues/50)). The code is in `crates/sokmo-agent/src/database.rs`. [MariaDB](#mariadb-on-a-server) goes the same way.

- **Trust.** As with PHP: the agent carries the key and checks its whole fingerprint. It expires on 23 October 2027. The pin lets in only `mysql-common`, `mysql-client` and `mysql-community-*`, and the source holds one main version only.
- **Closed from the start.** The settings and the unit's drop-in are on the disk before the package. MySQL listens on 127.0.0.1 and its socket, and the X protocol is off. The address stands alone in `/etc/mysql/conf.d/sokmo-listen.cnf`.
- **Cut off.** `/var/lib/sokmo/database-unfinished` exists from before the package until root has no open login. While it exists, systemd does not start MySQL, whoever asks. The next try removes the half-made data, which nobody has used, and begins again. It deletes only the names that MySQL makes by itself, in the folder and in its folders (`crates/sokmo-agent/src/database/first_data.rs`). If there is any other file, it deletes nothing, and the panel names that file.
- **Logins.** `root` signs in only as root of the server, over the socket. There is no account without a name and no test database. On 9.7 the agent adds `component_classic_hashing`, because apps use `MD5()` and `SHA1()`.
- **Settings.** `/etc/mysql/mysql.conf.d/sokmo.cnf`, from the memory of the server, whether PostgreSQL is beside it and whether it has sites. `configure` sets what MySQL takes while it runs. The rest waits for `database restart mysql`; `version` then says `database_restart_pending=true`. The agent restarts it by itself only while no app has a database there. It waits as well when the server got an address after the last start: `version` then also says `database_unreachable=mysql 10.0.0.5`, and the same for PostgreSQL.
- **Memory.** The unit has `OOMScoreAdjust=-900`, as PostgreSQL has, and below 8 GB `MALLOC_ARENA_MAX=2`, so MySQL gives memory back after a busy time. Its temporary files are in `/var/tmp`, because `/tmp` is a part of the memory on Ubuntu 26.04. After the installation, PostgreSQL's settings and the limit of the sites leave room for it. PostgreSQL gives its part back at its next restart.
- **Status.** `database status` prints a list of `DatabaseProgram`. Each question to a program ends after 5 seconds, and what it does not tell stays empty.

A site can have its database there, on its own server or on a database server. `sites.database_kind` says it, and `DatabaseKind` is in every request to the agent. It is left out for PostgreSQL, so an older agent understands those as before. It refuses the ones for MySQL, and the panel asks for 0.15.0 first. The SQL is in `crates/sokmo-engine/src/mysql.rs`, the rest in `crates/sokmo-agent/src/database/sites.rs`.

- **Whose it is.** MySQL has no owner of a database, and no rollback when one is made. The mark `sokmo:<owner>` stands in the comment of the accounts, which come first and go last. So a run that was cut off goes on the next time, and a database or an account without the mark is never taken.
- **Two accounts.** `'shop'@'127.0.0.1'`, or with the address of the app server, is the app: everything in its own database, 31 connections, a password. `'shop'@'localhost'` comes over the socket without one and can only read. The agent reads sizes and queues with it, so a view that a site made runs with the rights of that site. The site's own Unix user can use it too. In a grant, `_` is escaped: it stands for any character there.
- **On a database server.** The panel uses the private network when it is proved (as for a pair, above), then the public address with TLS, as with PostgreSQL. Each site has one account for one address, and each app server one firewall rule. A public one has `REQUIRE SSL`. `require_secure_transport` stays off, because it would also lock out the sites that come over the private network.
- **The certificate** is from the same authority of the server as PostgreSQL's, with a copy for MySQL in `/etc/mysql/sokmo-tls`. The key of the authority is not there. MySQL takes a new one without a restart.
- **A new address needs a restart.** Only while no app has a table in MySQL and none is connected, the agent does it by itself. Otherwise the setup stops with "Restart MySQL on …", and a person does it on the page of the server. Before each start, MySQL's unit calls `sokmo-agent database listen`: without it, one address that the server lost would stop MySQL for every site. MySQL can listen only on an address that the server has itself. Behind the address translation of a cloud, only the private network works.
- **A test before there is a site.** `db remote` with `open` lets one app server reach the port of PostgreSQL or MySQL, after the same checks as a grant and without a login. `close` takes the rule away, unless a site comes the same way. The program keeps listening on the address, because a site often comes next. `/var/lib/sokmo/openings.json` has the end of each, 10 minutes later. `sokmo-openings.timer` looks at it every minute, also after a restart of the server, and is on only while something is open.
- **What the app gets.** `mysql://…` in `DATABASE_URL` and `DB_URL`. Over TLS, `ssl-mode=verify_identity&ssl-ca=…` is in it for Rust. Laravel for PHP does not read those two from the address, so `.env` also gets `MYSQL_ATTR_SSL_CA`, which its `config/database.php` knows. Laravel for Rust needs its feature `database-mysql`, and Laravel for Go its package `db/mysql`: the app must have them. The driver for Go takes an authority only from code, so a Go app gets MySQL on another server only over the private network.
- **Not yet.** Restores and logins for people. The panel refuses them for such a site (`not_yet` in `src/actions/databases.rs`), and nothing asks PostgreSQL in its place. The database of the panel itself is always PostgreSQL.

`scripts/test-agent-mysql.sh` proves this on a server you can throw away. Its part `sites` makes databases for sites, and on a database server also a small network with an app server in it. Its part `backups` makes backups while an app writes, reads them back, cuts them off, fills the disk and tries dumps that do harm. It does the same for MariaDB: the version says which one.

## MariaDB on a server

Agent 0.17.0 installs MariaDB 12.3 or 11.8 from deb.mariadb.org, on amd64 and arm64 ([#50](https://github.com/sokmo-io/sokmo/issues/50)). Everything above counts for it too, with the same code. What differs is in `Program` (`crates/sokmo-agent/src/database/program.rs`) and in `crates/sokmo-engine/src/mysql.rs`. MySQL and MariaDB use the same folder and the same port, so a server never has both, and the agent refuses the second one.

- **Files.** `/etc/mysql/mariadb.conf.d/90-sokmo.cnf` and `90-sokmo-listen.cnf`, after the package's own. The log goes to the journal.
- **First data.** The package makes it only for a folder without anything in it. The agent makes it itself after an installation that was cut off (`first-data-mariadb.sh`), with a root that only root of the server is. The package also gives the Unix user `mysql` every right; the agent takes that account away.
- **Versions.** The maker has an address for each version, all on one server, and Ubuntu 26.04 has MariaDB 11.8 too. The pin lets only the chosen version of the maker in. For both programs the agent asks apt before it writes anything down: when another source could bring the package, also in the same version, it refuses with `package_source`. All files are then as before, also those of a first try with the other program.
- **The first start.** `/var/lib/sokmo/database-started` is there from before the first start until the account `mysql` is gone, or MySQL has its component. Until then no site gets the program and the panel does not see it. The next `configure` finishes it. Agents before 0.17.0 wrote nothing there, so `configure` also looks whether MySQL 9.7 has its component.
- **Nightly updates.** On a server where Ubuntu's were off, the setup turns them on and writes `51-sokmo-keep-database`, so a database that was there before stays as it is. When Sokmo has installed MySQL or MariaDB itself, the rule for that name goes. The others stay, and so does this one after an installation that failed.
- **Whose it is.** An account in MariaDB has no comment. The mark is a second way to sign in that nobody can use: `IDENTIFIED VIA mysql_native_password USING '<hash>' OR unix_socket AS 'sokmo:<owner>'`. No Unix user can have a name with a colon.
- **Passwords.** The agent makes the hash, so MariaDB never sees a password and cannot write one to its log. The client has `--skip-print-query-on-error`, or it would repeat a statement that failed.
- **TLS.** MariaDB takes a new certificate without a restart (`FLUSH SSL`), but reads the names of the files only at its start. So the first site that comes over the public address can need a restart.
- **Addresses.** MariaDB also starts with an address that the server does not have.
- **Memory.** `performance_schema` is off, so it needs about 100 MB less than MySQL. Its second cache, of Aria, is for temporary tables on the disk. It grows with the first one, and what Sokmo says about memory counts it (`database_beside_cache`).
- **Backups.** `mariadb-dump --dump-history` also writes the old rows of tables with system versioning. A test reads the dump with `mariadb --sandbox`, which starts no program and reads no file. A backup of one program is never read by the other.
- **AppArmor.** The maker's package has no profile. Ubuntu's own package on 26.04 has one, `mariadbd`, and the kernel keeps it after that package is gone. The maker's MariaDB cannot start with it, so the agent takes it out of the kernel before an installation. When its file `/etc/apparmor.d/mariadbd` is still there, the agent changes nothing and names it: a person moves it away and tries again.

## Updates on a server

Agent 0.13.0 says which updates wait and what still runs replaced files ([decision 0027](decisions/0027-server-updates.md)). It installs nothing itself: unattended-upgrades does. The code is in `crates/sokmo-agent/src/updates.rs` and `src/actions/updates.rs`.

- **Look.** `sokmo-updates.timer` runs `updates look` every 3 hours, at a random minute that stays the same on one server. It reads each file with package sources by itself, so a broken one cannot hide behind the others, and writes the result to `/var/lib/sokmo/updates.json`.
- **Beside apt.** A look holds the lock of apt's own daily work, and waits up to 10 minutes for it and for the other locks of apt. After that the source is "busy", and its last good time stays.
- **What waits.** Counted from apt's simulated upgrade, by origin: PHP, PostgreSQL, MySQL, Ubuntu security, kernel, other. Every line must be understood and the numbers must add up. Otherwise the answer is "unknown", never "nothing". Held packages count too. Packages that Ubuntu still gives to only a part of all servers do not.
- **Old files.** A process whose main program or library under `/usr` was replaced, from `/proc/<pid>/maps`. An apt hook starts `updates refresh` as a separate unit after each run of dpkg, so a failure there never reaches apt. It waits until dpkg is done, because an extension can be missing before that. From 0.16.0 another hook notes in `/run/sokmo-dpkg-began` when dpkg began. PHP that started or reloaded between that time and dpkg's end can lack an extension without any old file, so it counts as old too. While one of them still starts or does not reload, the note stays for the next look. After that `refresh` reloads `<site>-web` and restarts `<site>-worker@N` of PHP sites, for PHP itself and for libraries such as OpenSSL. When dpkg works for more than an hour it reloads nothing, and the next look does it. Rust and Go sites, PostgreSQL, MySQL and MariaDB are only named, because their restart is noticed. A MariaDB that was there before Sokmo gets no button. So are services that go only with a restart of the server, such as D-Bus.
- **Restart.** `updates restart` does the same and also restarts other services. It answers with the new state. While apt or dpkg works it changes nothing and says so (0.16.0).
- **Did the sites survive it.** Agent 0.15.0 keeps how the server was the last time all was calm in `/var/lib/sokmo/changes.json`: the packages, the running services and the sites that answered. `updates check` compares the present with it, after each run of dpkg (through the same hook), 2 minutes after a start of the server and every 15 minutes (`sokmo-changes.timer`). When packages or the start of the server differ, it asks the sites that answered before and writes one record. Nothing has to run before an update, so a restart in the middle of one is noticed too. Steps within 10 minutes are one record, until something stops: that step begins a record of its own, so packages after which all sites still answered are not named with it. The code is in `crates/sokmo-agent/src/changes.rs`.
- **One message.** The records come with the answer about updates, into `server_changes`. The panel's own checks decide that a site is down. When that begins next to a change of its server, `src/actions/server_changes.rs` sends one message for all sites of the server. While a site fails and nobody was told, the poll of the server asks for the records at once, and the alert waits for them at most 4 minutes after the first failed check. Then the ordinary alert goes out. An older agent is never waited for. The record keeps which services were named, so one that stops later in the same record gets its own message.
- **Panel.** `ServerUpkeep` asks `updates status` every 5 minutes and keeps the answer in `server_updates` as it came. The pages say "up to date" only if every source was read in the last 48 hours; without an answer, that time goes on. Entries a panel does not know are skipped and counted, and the server is then "unknown".
- **Older agents.** They are not asked. The page then shows Ubuntu's own count from the health script and says that PHP and PostgreSQL are not in it.

## Security of a server

Agent 0.15.0 answers `security look <since> [certificates]` with facts and no judgement: what sshd accepts, keys as fingerprints, who has full rights, what listens, the firewall, fail2ban, the setting for updates, and owner and mode of each site's folder and `.env`. The code is in `crates/sokmo-agent/src/security.rs`; what never leaves the server is in [The security checks](security-checks.md#what-the-server-is-asked).

- **Rules.** `crates/sokmo-engine/src/security` holds the 14 checks as plain functions. A rule can change without a new agent. A part that is missing in the answer gives "could not be read".
- **Panel.** `ServerUpkeep` asks once an hour, at a minute that differs from server to server, and with `certificates` once a day. `LookAtSecurity` asks at once, for a person who pressed **Check now**. `server_securities` keeps the newest answer, what the rules said, since when each finding is there, and when a key was last used, because the journal of a server forgets. The page reads only that row and judges again on each visit, so a new backup or a changed site counts at once. A look that a person asked for has a limit.
- **Accepted.** `security_acceptances` keeps the kind and the subjects, such as `8080/tcp`, with a reason and an end of at most a year. What is not in the list is new.
- **Proof.** `scripts/test-agent-security.sh` makes each weak spot on a server you can throw away, looks, and puts it right again.

## Server layout

Sites set up before per-site users were introduced must be set up again.

New sites default to a managed Unix account named after the first domain label. Existing sites keep `site_<id>`. Homes are mode 750 and units see only their account’s home under `/home` (`ProtectHome=tmpfs`). Sharing an account explicitly gives both sites access to that home, including each other’s `.env` files. Each site retains its own units, directory, database, role and password.

Agent 0.7.0 records the immutable account and database name. Missing names default to `site_<id>`. Each site’s versioned SSH grants live in a root-only `<id>.grants` file. Under the agent lock, sshd’s file for the account receives the union of those grants. PostgreSQL’s `sokmo` peer map permits only `postgres` as itself and each registered Unix account as its own site roles.

Removal writes `<id>.removing` before making changes. The agent disables the site role, ends its database sessions and drops the peer mapping. The panel revokes remote access separately. Both paths keep the database unless the user explicitly chooses to drop it and its role. The agent drops it as its last step, so a removal that fails before that can still keep it. The agent deletes the entire site directory as the shared user when siblings remain and rebuilds their SSH grants. For the last site it closes sessions and removes the account, private group and home. Retry `site remove <id>` with the same options to finish an interrupted removal. The panel records the domain and database decision in the Diary when it deletes the site row.

### Changing the main domain

The new main domain is always one the site already has, so its certificate is there before the change. The job `sites.change_main_domain` writes `APP_URL` if the person asked for it, runs `site apply`, and opens the health path on the new domain. If that does not answer, it writes the old values back and applies them again. The panel saves the new domain only after a good answer. For seven days it can be undone, by the same job the other way round.

The slug, folder, units, Unix user, database, port, releases and backups keep their names. `site_domain_changes` remembers the old domains, so the Diary still finds the site by them.

### How an app reaches PostgreSQL on its own server

`DATABASE_URL` of a new site is `postgres://shop:<password>@127.0.0.1:5432/shop?host=/var/run/postgresql`. The option `host` decides over the host before it: Laravel for PHP (it goes to libpq), Laravel for Rust and Laravel for Go (pgx) then use the socket of PostgreSQL. A program that does not know the option comes in at 127.0.0.1 with the password, as before.

- **Who gets in.** The rules are those that the server has since sokmo-agent 0.7.0. Over the socket PostgreSQL asks Linux for the user of the app and compares it with the `sokmo` peer map, so a site gets in only as its own role, and only into its own database. Two sites that share an account get in as both roles, as they can read each other's `.env` anyway. There is no `trust`.
- **The password stays** in the address: the SSH tunnel and the logins on a person's computer need it. PostgreSQL does not look at it over the socket, so a wrong one there goes unnoticed. That is why a new password is also tried at 127.0.0.1.
- **When.** The setup makes the database and then signs in over the socket as the site's own Linux user. Only when that works does the site get the option. A server that Sokmo still reaches as root has no entry for the site in the map, so its sites keep the network address. So do sites with a database on another server, in MySQL or in SQLite. Sites from before change on the page Tuning, see below.
- **Who reads the address.** `database_logins` in the panel knows both forms, also `/run/postgresql`, `DB_HOST=/var/run/postgresql` of PHP, and the folder written into the host. It is the database on this server only on port 5432: Sokmo looks after no other cluster. The last of several options with one name counts, as in the drivers. The agent reads them from 0.16.0 on. Older ones look at 127.0.0.1, so the panel takes what they say about the login of such an app as not known.
- **A socket that is not there.** A release can look for it at a wrong place, and then it has to go back. So a line in the app's log counts as a problem of the server only when it names the socket of the server's own PostgreSQL, and PostgreSQL did not answer the agent either.

### The page Tuning of a server

**Use the plan** on the page Tuning gives the sites from before the same address, and **Go back** takes the option away again. The job `servers.tune` takes one site, then it sends itself again for the next one. It first looks at the site, the app on its own server, the public address and the sign-in, then it writes `.env` over the one that the panel knows and over no other, brings it into use and asks the app. Until the app has answered, `sites.environment` keeps the old address, so the way out is always to write what the panel has. The site holds the lock of its environment meanwhile. When the server does not confirm the way back, the site is free for deploys, its settings wait, and Sokmo tries again. `server_tunings` and `server_tuning_sites` hold the state, with no address. Which sites are certain enough, and why nothing else is changed, is in [decision 0035](decisions/0035-tuning.md).

### A new database password

PostgreSQL knows one password per login, so the app must get a new one at the same moment. The job `sites.change_database_password` first looks: the agent, the health page, and the old password set once more, which shows that the way back works. Then it writes `.env`, and sets the password and restarts the app in one command, so nothing can come between them. With the database on another server these are two commands. The health page must answer, and `migrate:status` too when it worked before. PostgreSQL on the app's own server must also take the new password at 127.0.0.1: an app on the socket would not notice a wrong one. The new password replaces the old one as text, so Sokmo refuses to start when the address has it with `%` signs, or names a user or a password in its options.

Until then `sites.environment` keeps the old password, and `site_password_changes` holds the new one, encrypted. Whatever goes wrong, the way out is the same: the old password goes to every place again. A run says every 10 seconds that it is alive. When it is silent for 45 seconds, the minute's recovery takes over and goes back. When a server is away, the site is free for other work and Sokmo tries again. During the change the site holds the lock of its environment, so deploys, setups and other changes wait.

```
/home/<user>/<site>/
  releases/<sha>/        binary, public/, resources/views/ and lang/ (Rust only)
  current -> releases/<sha>
  shared/.env            mode 600
  shared/storage/        linked into every release
```

The app starts from `current/`. The official guides tell you to start the binary from the directory that holds `public/` and `storage/`, or to set `APP_BASE_PATH`.

## Builds that nobody told us about

GitHub tells the panel about a finished build with one message, and does not repeat it by itself. So every ten minutes one job for each connected app asks for builds ([#721](https://github.com/sokmo-io/sokmo/issues/721), `src/actions/missed_builds.rs`). It uses one token that may only read Actions, and one question for each repository, at most 90 in one check; the next check goes on where the one before ended. What it finds goes through `DeployWorkflowRun` like a message, and the run with its attempt lets a site deploy a build only once. The newest push wins, also when an older push finished its build later; a run that a person started again wins over both. A build counts when it is newer than `sites.builds_since` and not older than seven days. `builds_since` is the time when the site or its branch was chosen, or of the last rollback, and for sites from before the time of the update. The deploy checks this once more under the lock of the site, because a person can go back, or start an older run again, while the job waits. A message that comes after a later attempt of its run was deployed changes nothing. The job reads the newest 100 artifacts of a repository.

## Deploy steps

These follow `docs/deployment.md` in laravel-rust 0.5.0 and go.laravel.com 0.4.0.

1. Download the artifact into `releases/<sha>/`.
2. Link `shared/.env` and `shared/storage/` into it.
3. `./<bin> migrate --force`. Run it once, from one server. A migration can go on after its connection broke or its 15 minutes were over, so it keeps a lock on the folder `releases/` until it ends. Until then the next deploy of the site stops at this step and says that another command is still running.
4. Point `current` at the new release (an atomic `ln -sfn` plus a rename). Just before it, the release gets hard links to the files in `public/build/assets` of the other kept releases that were live, for pages that are still open. Only files with a hash in their name count. `.sokmo-older-files` lists them, and they are not handed on to the next release, so files of a release that is gone stay for a few deploys at most. When this fails, the deploy goes on. A release that never went live holds the file `.sokmo-not-live`, and only the newest of those stays. The five newest that did stay too: older ones go after the health check, so a release that is taken back pushes out no good one.
5. For Go, run `./<bin> queue:restart` once. Restart the web unit and all workers through the agent, or directly through systemctl on root servers.
6. `./<bin> schedule:interrupt`. This matters only when the app has sub-minute tasks, and is harmless otherwise.
7. Ask the app for `/up` on its own server, through the agent (0.15.0 or later), until it answers `200` three times in a row, for up to 30 seconds. Then `https://<domain>/up` has to answer `200` too: the domain alone proves nothing while it still leads to another server. The log says so when it does. With an older agent only the public address is asked, three times.
8. On failure after the switch, check the units, memory, disk, PostgreSQL and recent web journal. Agent 0.6.0 runs `site diagnose` for registered sites. Root connections run the same probes. PostgreSQL counts only for a site that has its data in PostgreSQL on this server: the panel decides that itself, so it holds for older agents too. A line of the log counts only with a sign of PostgreSQL. Save only findings and suggested actions.
9. If the server is the cause, leave `current` in place. Otherwise restore the previous release, restart the units and check its health. Diagnose again if it also fails. An unavailable diagnosis still allows rollback.

**Laravel PHP** sites follow the same steps, always through the agent (0.13.0 or later). What differs:

- Step 2 also checks the PHP version and the extensions the release needs, refuses links that lead out of the site, opens `public/` to the web server, and makes the first `APP_KEY` without the app.
- Step 3 runs `migrate --force`, `optimize` and `storage:link`, for up to 15, 5 and 5 minutes. The agent runs each as the site's user, in the sandbox of its scheduler. `migrate` never reads a cached configuration: when the live release is deployed again, its cache still has the settings of before. `optimize` then replaces that cache in one move. Compiled views are in the release, not in the shared `storage`.
- Between step 3 and step 4 the new release has to answer beside the live one (`try_release`, agent 0.16.0 or later). The agent starts a second PHP-FPM on a socket of its own, as the site's user and with the same sandbox, and asks `/up` there until it answers `200` three times in a row. Bad answers may go on for 15 seconds; a good one may take 10 seconds each time. The workers and the scheduler do not run in a trial. A release that fails gets the mark `.sokmo-not-live`, nothing is switched, and there is no rollback. A lost connection or an unreadable answer also stops the deploy, but gives no mark, because a mark lets a later deploy delete the release. The trial does not count, with a line in the log, when the server has less than 90 MB of free memory, when the second PHP-FPM does not start, or when the kernel ends it for its memory. Steps 4 to 9 stay as they are, because only they prove the public address, the workers and the live PHP-FPM.
- Step 5 restarts the workers. PHP-FPM reads the new release from the next request on, and reloads after step 7 to empty its cache of older ones. If that reload fails, the deploy shows a warning.
- A rollback runs `optimize` again before it reloads. One that a person starts also repeats the check and tries the release first; when that fails, the live release stays. Saving the environment with a restart does the same: `optimize`, then a reload.

When a deploy is cut off, nobody knows which release is live. The job `deployments.check_live_release` then reads where `current` points and the working folder of the web process and the workers. A part that still runs another release restarts once. If that does not help, `sites.running_release` keeps the folder, the site page says it, and the job looks again every five minutes. On a PHP site only the workers count.

The web server stops gracefully on `SIGTERM`. `SERVER_SHUTDOWN_TIMEOUT` defaults to 20 seconds and must stay below systemd's `TimeoutStopSec`.

## Panel internals

- **Long operations** are queued jobs. Setting up a server and deploying a site are made of steps, and each step is an SSH command. When the panel stops in the middle, the run does not go on by itself. 58 minutes after its start a deploy is marked as failed, and a person starts it again. A server setup is marked as failed after about three hours, and then offers **Retry**.
- **Live output:** the job reads output as it arrives and saves it in the log of the step. The page asks for it every 2 seconds while the deploy runs.
- **Logs of sites and servers:** see [Live logs](#live-logs).
- **Secrets:** SSH keys and `.env` contents are encrypted with the panel's `APP_KEY`.

### Live logs

`GET /sites/{site}/logs/stream` sends a site's log as server-sent events. It needs sokmo-agent 0.15.0; with an older agent the page reads `GET /sites/{site}/logs` every 3 seconds.

`GET /servers/{server}/logs/stream` sends a log of the server itself in the same way: `web-server`, `postgresql`, `system` or `agent`. These too need sokmo-agent 0.15.0. A request names a log, and the agent knows what to read for each name; nothing else reaches a command. What each log holds, and what is left out of it, is in the [agent’s README](../ops/README.md#logs-of-the-server).

- **One program for each log.** `services/live_logs.rs` starts `sokmo-agent journal … follow` for the first watcher and keeps the last 2,000 lines, or 2 MB, in memory. Everybody who watches the log reads from there. The program ends 10 seconds after the last watcher left.
- **Nothing stays behind on the server.** The panel keeps the program's input open and never writes to it. When the panel, its `ssh` or the connection ends, the input closes and the agent stops `journalctl`. When a machine vanishes without a word, the agent stops after 30 minutes. The panel starts it again from the last entry if somebody still watches.
- **The place in the log** is the journal's cursor, sent as the event ID. A page that comes back continues after it, from the buffer or with one short read of what it missed. A new page gets the newest 200 lines; when the buffer has fewer, one short read adds the older ones. When the entry is no longer in the journal, or more than 2,000 came after it, the page starts at the newest lines and says so.
- **Access** to a site's log is that of its page. The logs of a server are for owners and admins, who manage it. Access is checked when the stream opens and every 30 seconds after that: the session, the remembered device, the user, their team, and the site or the server. A stream lasts 30 minutes at most; then the page opens the next one.
- **Secrets** of the site are hidden in every line before it enters the buffer. In the log of a server, those of each site on it are hidden, and of each site that keeps its database there. A line that ends like the start of a secret waits up to 250 ms for the next line of the same process, so a secret in two pieces is hidden too. A value stays hidden after it was replaced or removed: the site keeps its last 400 old lines encrypted, only for this. `support/redact.rs` knows all forms of a value: with and without quotes, made of other keys, and as JSON or an address writes it.
- **Limits:** 20 logs for each panel and 6 streams for each person. A slow browser costs no memory: it has only a place in the buffer. The lines it missed are counted and shown. One entry shows 2,000 lines at most.

### Sign-in and sessions

- **Sessions** end after two idle hours by default, or earlier when the password, the authenticator app or a passkey changes: that ends every other session of the account. Access tokens and connected apps are separate and keep working.
- **Limits for sign-in** count before the password is checked: 5 a minute for an email address from one network, 20 an hour for the address from everywhere, and 60 a minute for a network. A network also has 30 failed tries a minute and 200 an hour, for all addresses together. An IPv6 network is a /64. A browser that signed in to the account before has an encrypted cookie for a year (`services/known_browsers.rs`) and counts for itself, 5 a minute and 20 an hour, so others cannot use up the tries of the owner. The cookie is no sign-in.
- **The second step** waits 10 minutes and belongs to the password and the sessions of that moment. A new password or "Sign out everywhere" ends it. A new authenticator app has 15 minutes for its first code, and its secret shows only in the browser that started the setup and confirmed a moment ago. When the confirmation is over before the setup is, the page offers to go on with the same secret after a new one.
- **Stay signed in for 30 days** is off by default. It gives this browser its own token, which starts a new session when the old one has ended. It is created only after the second factor is accepted, so a new device always goes through the full sign-in. The 30 days count from the sign-in and are never extended.
- **The token** is random and stored as a SHA-256 hash. Its cookie is encrypted, `Secure`, `HttpOnly`, `SameSite=Lax` and bound to the exact host (`__Host-`) on HTTPS. It is replaced each time it starts a session. For 60 seconds the previous one still works, for tabs that open together. An older one used after that signs the device out and adds a Diary entry.
- **Remembered devices** are listed on the Security page and can be signed out one by one, or all together. Signing out, or changing the password or a second factor, forgets them too. Someone who is in no team any more is not let back in by a device.
- **Sensitive actions** ask for the password, an authenticator code or a passkey again if the last confirmation is older than 15 minutes: showing or saving environment values, showing or changing the database password, keeping backups for a shorter time, adding SSH keys, changing two-factor sign-in or passkeys, creating a token or connecting an app, saving or removing the DigitalOcean token, creating a droplet, inviting someone, changing a member's role or removing them, and deleting a site or server. The `require_confirmation` middleware in `src/routes/web.rs` answers `423` until then; the panel asks once and sends the same request again. A session started by a remembered device does not count as a confirmation.

### Teams and invitations

- **Roles** are read from the membership on every request, in the panel, over MCP and for connected apps. Owners manage everyone. Admins manage deployers and viewers. A team always has an owner: every change of members first locks the team, so two requests at the same time take turns.
- **An invitation** is for one email address and one role, works once and ends after 7 days. Only a hash of its token is stored. The token sits after the `#` in the link, which browsers do not send, and never goes to the logs or the Diary. The link shows once to the person who invites, and goes out by email when the panel has a mail server. When someone joins, Sokmo checks again that the inviter may still give that role.
- **A new account for an invitation** needs a six-digit code from an email to the invited address, when the panel has a mail server. The person who invites also has the link, so the link alone does not show who opens it. The code works for 10 minutes and five tries, and ten codes a day go to one address for one team. Until the code is right nothing is stored but an encrypted value in the session of that browser, and the page is the same whether the address has an account or not. An address with an account signs in instead. When nobody had proved the address of that account, the person may also start over: it gets the new name and password, stays in its teams, and loses its sessions, keys, tokens and second factor, in one transaction with joining. Without a mail server the account is made at once, and its address counts as not proved.
- **Leaving or being removed** ends the membership, access tokens, connected apps, SSH access to the team's sites and invitations sent, all in one transaction. A job then updates each server. Until a server confirms, the Team page names its sites. SSH keys on the root account of a server stay; remove those on the server.
- **Deleting an SSH key**, or taking it off one site, works the same way: the grants, the new version of each site's list and the Diary are one transaction, and a job per site updates the servers. A site whose server missed it stays behind its version, and the upkeep of the server sends the list.
- **Someone in no team** can only create a team, open an invitation or sign out.
