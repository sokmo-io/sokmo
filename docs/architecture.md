# Architecture

## Parts

```
 you / agent ──HTTPS──▶ Sokmo panel (own server, or together with sites)
                         ├─ Laravel for Rust + Inertia React
                         ├─ PostgreSQL (panel data)
                         ├─ Queued jobs: provision, deploy, rollback
                         └─ MCP endpoint (rmcp)
                               │ SSH (pinned host key, per-server identity)
                               ▼
                         App server (Ubuntu 24.04 or 26.04)
                         ├─ Web server :443 ─▶ 127.0.0.1:<port>
                         ├─ systemd: <site>-web, <site>-worker@1…N
                         ├─ systemd timer → scheduler oneshot every minute
                         └─ PostgreSQL, MySQL or MariaDB (app data)

 GitHub push ─▶ Actions builds binary + public/ ─▶ artifact
            └─▶ webhook to Sokmo ─▶ deploy job
```

A Laravel PHP site, also one with a JavaScript frontend, can be built on its own server instead. The push then starts a job of the agent there, and
the deploy takes the release that it packed: [decision 0036](decisions/0036-builds-on-the-server.md).

**Panel and sites on one server.** The panel can also set up the server it runs on. That row has `servers.runs_panel`, and there is at
most one. The panel reaches it like every other server, as the user `sokmo` over SSH, on `127.0.0.1`. The agent knows such a server
by `sokmo-web.service`. There it waits with a restart of PostgreSQL until a person starts one, and limits only the login `sokmo`
to its key. The panel keeps memory for itself when it works out the limits of the sites, and it refuses to remove this server:
[decision 0043](decisions/README.md), [how the setup starts](../ops/README.md#on-this-server).

Only the server marked `runs_panel` can have `servers.allow_new_sites` turned off. It starts on. The new site form
and its suggestion, the server list and site creation over MCP, and the destinations for a move use
`Server::new_site_refusal`. Site creation checks again after locking the server. Turning it off leaves existing sites
alone and they can still move away. If a panel restore clears `runs_panel`, it resets this choice in the same write.

**In Docker.** One image holds the panel and its PostgreSQL. Sites never run in it, and it cannot set up its own machine:
[decision 0044](decisions/README.md), [the guide](docker.md).

## Server access

**While a site moves.** Sokmo refuses new SSH grants. Removing a grant, a key or a team member still raises the site's
key version and queues an update for the current server. Upkeep retries any pending update during the move.
A configured agent that can change keys may do so even when other features need a newer version. A reply
from the previous server cannot mark the new one as up to date. Changing a whole server's project only changes how
the panel groups it and its sites, so that stays available. A working agent's report clears an earlier error
even when tuning needs repair. The repair waits for the move to end.

A move takes the release lock, then the restart lock. Queue commands hold the restart lock from their last
check until the server answers. Each server can take part in one move at a time. Neither server can change its
pinned host key during the move. Maintenance checks again just before sending a command. New sites, personal
logins and setup retries leave the incoming site's names free. A queued backup or restore follows the managed
database. If the app has left that database, the queued work ends before it can interrupt a restore test.
Recovery of a missing database stays tied to the server where its absence was confirmed.

Upkeep corrects PHP settings, versions and extensions only for sites still on the reporting server, after any
move ends. It keeps what PHP used only for sites that are still there when the server answers. Neither server can start removing a PHP version during the move. Removal of a site checks both
server assignments again under lock. If visitors need a replacement, removal waits for the server to apply it.
Visitor changes check the hold again after connecting, under the server lock, before saving the choice.

The retry clocks for a waiting setup and an uncertain push start again when the move ends. Restoring a panel
backup calls off known open moves and leaves unfamiliar states alone. The scan for missed builds skips moving
sites and checks them again after the move. A new GitHub delivery keeps the moving site on its list of pending
builds until it can queue the deploy. A job already in the queue can hand the delivery to a fresh delayed job
before it ends.
The panel keeps pending deliveries until they have been scheduled.

**What a move leaves behind.** There is no way to start a move from the panel yet. Before anything is put on
the destination, `site_move::prepared` reserves the place there and answers with its port. Calling off the move,
also during a panel restore, keeps that record. `finish` switches the site to the destination in one transaction
with the record of what stays on the old server, so a panel backup holds either the one or the other. The site
keeps its live release and deploy history. Its rollback places were folders of the old server and are cleared.

The record keeps the site number and the public ID that identifies the owner on the server, and outlives the site.
Until `removed_at` is set, the Linux user, folder name, database name, port, domains and PHP version stay taken on
that server, because its agent would refuse them to another site. The folder name also identifies the services.
What was only prepared reserves its PHP version and does not say that the server has it. A move state that only a
newer panel knows protects both servers. A site that returns gets its own place back, and nothing counts as left
there from then on. Removing a server requires confirmation of the folders shown in the dialog, also when the list
became empty since. It clears the link to the server and does not say that the files were removed.

The server row selects a single SSH identity. Existing rows default to `root`. Provisioning ends with agent enrollment, also available as an audited owner/admin action on ready servers. Both connections use the same pinned host key. The panel stages an encrypted Ed25519 key per server, checks the agent version over the new connection, registers each site, retires its old bootstrap key and saves `ssh_user = sokmo`. A failed switch keeps root selected and reports the error. Enrollment and upgrades enforce key-only SSH, restrict forwarding, set login and keepalive timeouts and limit how many open sign-ins one address can have. The agent checks that root public key authentication remains enabled, sets root login to keys only unless an administrator already set `PermitRootLogin no`, and leaves `MaxAuthTries` to the administrator.

The SSH login runs the health scripts directly. It may run `/usr/bin/dash` as any member of `sokmo-sites`, which deliberately gives the panel control of all managed sites. Each managed account retains a private primary group. The agent can run only `/usr/sbin/sokmo-agent` (the signed `sokmo-agent` package from apt.sokmo.io) as root. Its typed operations validate site settings, derive paths and unit names, and serialize changes under `/run/sokmo-agent.lock`. From 0.16.0 `unit <id> restart`, `start` and `stop` wait for systemd without that lock, because a worker may need 150 seconds. They keep only `/run/sokmo-site-<id>.lock`, which every command that changes the units of the same site takes first. From 0.22.0 `site apply` and `site remove` do the same while the workers stop. An apply has saved everything by then. A removal takes the lock again afterwards and reads everything again; until then its record keeps the port, the user and the folder of the site. Some waits still hold up the other sites: the web unit of a site that gets another port (and its workers too, when that unit does not restart), the workers that stop when Horizon is turned on, and the removal of a site that shares its account, answers strangers, still owes a restart or has an unfinished change. When a busy PHP site needs a new pool after an agent update or a change in its share of memory, [the next count](#php-on-a-server) tries again every five minutes. A root-only registry in `/var/lib/sokmo/sites/<id>.json` binds the UID, public ID, slug, hostnames, port and service settings. PostgreSQL uses the same ownership mark on both paths. Journal queries combine the site UID with trusted unit names or the scheduler tag.

**When a server does not answer.** `ConnectionProblem::of` (`src/support/connection_problem.rs`) decides what an SSH error means: a changed host key, a refused key, a refused connection, no answer or unknown. The alert and the page of the server both ask it, and each has its own words. A changed host key also turns the card on the **Access** tab into a warning. **Check now** (`POST /servers/{server}/checks`, for who may manage the server, six times a minute) makes the check of the schedule due at once and queues the same job, `servers.metrics`, on its usual queue. No second one starts beside a check that is due. After six minutes the page says that it has not finished yet: the queue takes no second check for five (`CHECK_LOCK_MINUTES`), and the schedule looks every minute, so it starts the next one by itself. When an owner verifies a host key, a saved error about the host key goes, and any other one stays. A check that began with the key before counts for nothing, and stays due.

**When the agent does not answer.** The health scripts run over SSH without the agent. Each successful SSH poll can back one missed version check within 10 minutes. Only ready servers using the agent count, outside setup, switching, removal, an agent update or an SSH outage. Any failure to read the version counts. Only a readable version clears the count or ends the warning.

The server’s existing `metric_alerts` holds the count and times. The worker locks the server row and saves the change and the message together. A gap over 90 minutes restarts the count before a warning. After at least three misses spanning an hour, the team hears once and then once when the version is available again.

Agent 0.5.0 keeps protocol 1. The package and panel run `configure` under a second lock shared with site operations. Bootstrap can hold the main lock across apt without deadlocking postinst. Required security setup controls the configured stamp and the package result. Tuning runs each step independently. The root-only `/var/lib/sokmo/tuning.json` records the version and one line per failure. It says that it is not finished until the run ends. The panel checks `tuning_errors` on the version response, fetches `tuning status` for the Updates tab of the server, clears `servers.tuning_error` at zero and shares the hourly retry limit with package updates.

Each site upgrades independently. The agent accepts the current files, its exact recorded installation or, for a 0.4.0 record without saved contents, the frozen units, Caddy site and matching cron job. A switch from root also accepts the web and worker units as they were before 0.16.0. With sites, it needs that version. A failed upgrade restores that site’s files. New limits apply on the next deploy or restart. Existing root-mode cron rows keep their names until enrollment reapplies the sites and switches the login. The timer never overlaps runs and the scheduler times out after ten minutes. All three services share a Unix user and leave its IPC objects intact on exit.

Before saving a site change, the agent writes the owner to `<id>.restart` beside the site record. It removes the note when the app has restarted and the workers that are too many have stopped, or when all its services were stopped. While the note is there, the agent counts it under `tuning_errors`, so the panel runs `configure` within the hour. `configure`, or a `unit` command of the site before that, finishes the restart. A paused site stays stopped.

**Service states.** After a restart or deploy the panel reads states from standard output. A failed command still gives its diagnostics. If a restart returns anything except one known state, the panel keeps the last saved state until the next check.

**Saving the environment.** Web and worker restarts share a turn with environment saves, main domain changes and setup of sites that may be running. Each turn lasts eight minutes. Before another write, apply or restart, domain changes and setup renew the turn or wait for a new one. A lost write holds the turn for 90 seconds. A lost restart leaves it to expire. A failed domain change still tries to restore the old configuration.

Type a value on the **Environment** tab as it is, without quotes around it and without a `\` in front of anything. Only a name in `${…}` is filled in: `${APP_NAME}` becomes the value of `APP_NAME`. To keep even that as it is, put single quotes around the whole value. Double quotes become part of it. When you paste a `.env`, the browser takes the quotes off first.

When a key appears twice in the site’s `.env`, Laravel for Rust reads the first line. PHP and Go read the last. The **Environment** tab, **Reveal** and the import preview use that same line. The panel can only show what is in the file. A value already set in the server environment can take precedence. A new value goes into every copy. The value that is there already, saved again, leaves them as they are.

Changing the main domain replaces only the host in an existing `APP_URL`, keeping quotes, references and comments.
If Sokmo cannot read `DATABASE_URL` or writing it again could turn literal text into a reference, an unrelated edit
leaves the address alone and does not retry closing the old login.

From 0.22.0 the agent leaves out comments in `.env` before it fills in references for the database and debug mode checks. A `#` inside quotes stays. In `name#part`, only PHP starts a comment. In `"name"#part`, PHP and Go start a comment. Without a recorded runtime, the agent keeps `name#part` and reads `"name"#part` as `name`. It reads `APP_DEBUG=off` and `APP_DEBUG=no` as false only when it knows the site runs on Rust.

Sokmo writes typed and pasted values bare when that is safe, else in double quotes. Saving the same text as Config keeps a line written for the loader, such as `pa\$word`, or a pasted literal such as `it's ${NAME}`. This applies only if the key was already Config. A new Secret means what you type.

PHP can take `TITLE='a="'` or even `TITLE='#a="'` for the start of a value that continues on the next line. Saving or pasting the key again repairs it. For example, Sokmo writes `TITLE="a=\""`. The same rule applies to a pending database address.

Laravel for Go cannot read a value in double quotes that ends in `\` or `"`. For a Go app, Sokmo writes such a value bare or in single quotes. If neither works, it does not save the value and says why.

Before writing `DATABASE_URL` for a live site leaving its managed database, Sokmo marks the change open. A scheduled command can read the new address at once. A failed write closes the change only with proof the file stayed unchanged. If the first health check fails, Sokmo renews the turn or waits for a new one before restoring the old address. If the reply to a restart is lost, `DATABASE_URL` stays in the pending changes for a retry on the Environment tab. After the way back, a setup in between writes the old address, which is the one on the server. Closing it removes `DATABASE_URL` from the pending changes in the same update.

The old login closes last, and the answer to that can be lost. When the app then goes back to its own database (`database_login_open`), the job opens the login again with the password in the address before it writes `.env`. If it cannot, nothing is written and the change waits with the reason. An address without the login that Sokmo made is refused, because Sokmo would not know what to open. So is one with an older password, and any way back while the last switch is still open: every write to `.env` brings the pending address then. When the app does not work with its own database and restarted with the other address, the job closes the login once more. Without that restart it stays open, because the app may still use it. `database_login_open` stays for the next change. For a site without a release, the login is marked as unsure instead, and its next setup makes it again.

If either write fails, the Environment tab, the Diary and the alert say what the app may be using. If the first write is uncertain, the app may already have read the new settings. If Sokmo cannot put the old address back, the app may be without its database. For a full disk, a read-only file system or another write in progress, the message gives the reason and what to do. It never includes the server’s output, which can contain secrets.

**Web server.** Each server with sites has one, chosen when it is added: Caddy, or Nginx ([decision 0029](decisions/0029-nginx.md)). It cannot be changed later. Its paths, templates, checks and tuning are behind `WebServer` in `crates/sokmo-engine/src/web_server.rs` ([decision 0028](decisions/0028-web-servers.md)). The panel keeps the choice in `servers.web_server`. The agent reads `/var/lib/sokmo/web_server.json`, takes Caddy when there is no such file, and refuses a site for another web server.

**Visitors without a site.** A server answers its IP address, and a domain that no site has, as the owner chose: a short page, one of its sites, an address to send to, or nothing ([decision 0031](decisions/0031-visitors-without-a-site.md)). `visitors apply` of the agent takes both answers at once, writes one file for the web server, asks its own server like a stranger, and puts the old files back when that fails. The panel keeps the answers in `visitor_answers`; without a row the server does what it does by itself.

Caddy tuning preserves other global options and warns about custom `servers` blocks. PostgreSQL tuning appends `pg_stat_statements` to the effective preload list and warns if a later setting overrides it.

The server owns the reboot policy and PostgreSQL restart state. The panel caches both from version checks. Owners and admins can opt in to unattended reboots at 03:30 server time or confirm a pending PostgreSQL restart. Turning reboots off needs no confirm: the toast’s Undo turns them on again. The panel records each result in the diary. Configure validates and reloads the running cluster. It can restart PostgreSQL automatically when the registry is empty. With registered sites, startup settings wait for manual confirmation or the next server restart.

On a database server, `version` and `tuning status` check the private and public addresses that active sites on other servers use.
PostgreSQL can still be listening on an address that its files have lost. The last `listen_addresses` in the order
PostgreSQL reads the files wins. That includes `conf.d` where `postgresql.conf` includes it, then `postgresql.auto.conf`
last. If the setting is gone, PostgreSQL uses its default.

A missing address raises a tuning warning so the panel retries `configure` hourly. It adds only addresses still on a
network interface and keeps the rest of the list. `*` covers both families, `0.0.0.0` covers IPv4 and `::` covers IPv6.
`ALTER SYSTEM` saves the list in `postgresql.auto.conf`. The agent reloads PostgreSQL and leaves any restart to the
owner or an admin under **Updates**. If it cannot read the grants, settings or interfaces, it leaves the list alone
and reports what to check. An address that returns to the server counts again at the next check.

When the morning updates need a restart, `unattended-upgrade` requests it then with `shutdown -r 03:30`. Turning the setting on later, including with Undo, does not schedule a restart for that night. The next update run can do that. From agent 0.21.0, turning the setting off first reads `/run/systemd/shutdown/scheduled` and cancels the restart of the next night with `shutdown -c`. Then it removes the setting, so a change that was cut off can be sent again. Other times, other modes, unreadable plans and a restart typed in a terminal (`TTY=`) stay. One that a script requested for exactly 03:30 cannot be told apart. While apt looks for updates or installs them (`daily_lock`), the agent refuses the change, because that run could still plan a restart with the old setting.

The panel asks for `updates status` after a change. With an older agent it says that a planned restart stays. Its optional `reboot_plan` is `"none"` or `{"at": …}` in Unix seconds, including a restart planned by a person. An older agent or an unreadable schedule leaves it out. The page shows the time in the viewer’s time zone and stops showing it once it has passed.

See [the commands of the agent](agent-commands.md) for each of its commands: what it changes, what it checks and whether it is safe to send twice.

See [agent enrollment and recovery](../ops/README.md#agent-enrollment-and-recovery) for the bootstrap trust model and upgrade checks.

## What an answer of the agent may change

The agent of a server can be newer than the panel, because apt updates it on its own. So a change of an answer has to leave every released panel right.

| The agent wants to say | What it needs |
|---|---|
| One more field, or one more `key=value` line of `version` | Nothing. It can be missing, and an older panel does not see it. Something that must not be missed is no field |
| One more word in a list of words | A type that has a word for the unknown (`#[serde(other)]`), or that is read with `known::one`, `known::map` or `Known`. Every released panel must have that already |
| One more entry in a list | Nothing when the list is a `Known`: an older panel leaves the entry out and counts it |
| Another kind of answer, another form of a field, or another way in which a job ends | A new command, or a field in the request. The panel sends it only to an agent that has it, by its version |
| Something else with the same words, or without a field that was always there | A new number in `PROTOCOL`. A panel asks an agent that has a higher one only for its version, and says that Sokmo needs an update |

- **Unknown is not success, and not silence.** `known::read` tells an answer in a new form from one that was cut off. Then the panel says that the agent is newer and that Sokmo needs an update. It ends no job, backup, restore or deploy because of that, and goes on asking. A job that is over in a way the panel does not know counts as failed, with the same advice. Two waits keep their limit, as with a server that is away: a restore test ends here after a day, and the setup of a new site waits 15 minutes for PHP. The work on the server goes on.
- **A newer protocol is a state of the server.** Each version check saves the number in `servers.agent_protocol`. While it is higher than `PROTOCOL`, the connection holds back every command before it is sent, except the version check and the read-only health scripts. So the state ends by itself after an update of Sokmo, and no action has to look for it. `Server::newer_agent` has the one sentence for people.
- **What was left out is said.** An hour of the protection keeps `unknown`, and the list of who was refused has it too. Then no page and no message says that nobody was refused.
- **Errors are a part of it.** The panel looks for some sentences in the errors of the agent, such as `Unknown operation`, `Damaged job status` and the constants that both share. They stay as they are.
- **Requests are strict.** The agent refuses a field that it does not know, so the panel looks at the version before it sends a new one.
- **How it is checked.** The tests of the agent keep its real answers in `crates/sokmo-engine/tests/agent-answers`, one folder for each version from 0.16.0 on. A test fails when an answer changes, until somebody runs `KEEP_AGENT_ANSWERS=1 cargo test -p sokmo-agent`. The folder of a published version does not change any more. `agent_answers.rs` reads all of them with today's panel, and [before a release](../ops/README.md#release-asset-contract) an older panel reads those of the new agent. The agent gives each part of an answer a line of its own. So `tests/sites/agent_answers.rs` hands each kept answer to the code of the panel that asks for it, line by line, and the fake server of all tests of the panel (`tests/support/in_lines.rs`) speaks like that too. That check also fails on a job that is over in a way the older panel does not know: it could read the answer, and would call finished work a failure.

## Jobs on a server

Agent 0.11.0 runs work that must not depend on the panel's connection ([decision 0025](decisions/0025-backups.md)). It measures a dump of a site's database. From 0.12.0 it also makes a [backup](backups.md), and installs and removes PHP versions. From 0.15.0 it also [installs MySQL](#mysql-on-a-server). From 0.14.0 it changes the PHP version of a site, and from 0.15.0 it [restores a backup](backups.md#restore-a-backup).

- **Start.** The panel sends an ID (a version 7 UUID), a kind and limits. The agent checks the ownership mark of the database or, for PHP, the server's role and Ubuntu version. It writes `/var/lib/sokmo/jobs/<id>.json` and starts `sokmo-job-<id>.service` with `systemd-run`. The request reaches the unit through a named pipe in `/run/sokmo-jobs`, never through arguments or a file.
- **Once.** Sending the same ID again only returns its status, so the panel can repeat a request after a lost connection. IDs more than a day from the server's clock are refused, and results are kept for 7 days. While the unit runs, a second job gets the answer `busy`.
- **A lost answer.** The agent checks the request before it records the job. If the connection breaks or the start times out, the panel asks about the saved ID. For three minutes after sending it, the server can still say `unknown`. The backup keeps its upload open and a database switch still holds up deploys. A clear refusal ends the wait at once. During site setup the panel repeats the same PHP installation request with the same ID until it hears back. It gives up after 15 lost answers in a row, or after 15 minutes in all.
- **Damaged status.** A file read error stops a start. If the file can be read but its contents are damaged, the agent asks systemd about the unit of the earlier job. The new job gets `busy` until systemd says that unit is inactive or failed. Asking for the damaged status itself, stopping that job or sending its ID again still fails. The same rule applies to builds, which wait only for other builds.
- **End.** The unit writes its own result. If it cannot, systemd calls `job finish` with the reason: time, memory or cut off. After a power loss, the next status, stop or start checks what the job left before reporting an interruption.
- **An unfinished restore.** From 0.22.0, once the unit is inactive or failed, a failed clean-up holds up only work that needs the same database program. The agent keeps the job file and any stop request until it can write the result. A refused request gets its own failed result with a fixed reason. No unit starts for it. The [backup decision](decisions/0025-backups.md#8-the-agent-and-the-slices) explains the checks and their cost.
- **Limits.** Time, memory and file size come with the request. The unit has low CPU and disk priority and can write only in the jobs folder. A job that installs or removes packages is the exception: apt and the packages' own scripts write everywhere, so it has the same rights as unattended-upgrades. The database program's own work for a dump is outside these limits.
- **Content.** A status has times, a size and words from fixed lists. It has no text from other programs, because that can hold names, URLs or data. The unit's output is thrown away for the same reason. There are three exceptions. One is the names of missing PHP extensions: at most 20, each short and of plain letters, digits, `-` and `_`. Another is the names of tables that are not in InnoDB: at most 20, without control characters. The third is what apt and dpkg say in a job that installs or removes PHP.
- **Output of apt.** Only lines of a known shape pass (`crates/sokmo-agent/src/php/said.rs`): a package that is unpacked, set up or removed, the sums, and errors of apt and dpkg. A package's own script can print a password it just made, so a list of what to hide would not be enough. An address in an error keeps only its host. The status holds the last 100 lines of at most 160 plain characters, and how many came before them, so the panel asks for a status and adds only what is new. The file is written at most once a second for this, and a failed write does not stop apt. An older agent sends no lines, and an older panel ignores them.
- **Backups.** The panel opens a multipart upload in the team's bucket and signs one URL per part, for 24 hours. The agent runs `pg_dump`, encrypts its output with the team's public age key and sends each part with `curl`, which gets the URL through a pipe. One part is in memory at a time. After the job succeeds, the panel compares the parts and the size and completes the upload. Otherwise it aborts it, and tries that again until storage confirms. `backups.move-along` runs every minute to start due and waiting backups and to go on with ones a restart cut off. `backups.tell` sends the alerts, and `backups.delete-old` marks what is past its time every hour. One job per bucket then deletes the marked files; a row goes only after storage confirmed.
- **Restores.** The panel reads the start of the backup file, opens its header with the team's key and sends the server only the key of that file, with a signed link to read it. The agent feeds the file through `age` to `pg_restore`, which signs in as a temporary login with the rights of the site's role. Until the job is done, the database is called `sokmo_restore_<job>`; then it becomes `<name>_restored_<time>`, with a comment that holds the site's mark and the job. A switch closes the app's connections and renames both databases in one transaction. `job finish` removes what an unfinished restore made, and tells a switch that happened from one that did not. `backup_restores` holds where a restore stands, and `restores.move-along` goes on with it every minute.
- **Personal logins during a switch or return.** From 0.24.0, which is not out yet, the agent signs in as `postgres`, commits the withdrawal of `CONNECT` on the candidate, asks personal sessions there to end and checks again for any that remain. Preparing live rights on current and future objects gets the full time left in the switch job. Only then does it drain both databases for the rename. Both names, comments and changes to `CONNECT` commit together. At that instant the live database is ready and the old one is closed to personal logins. Recovery checks the job mark or promotion record alone, including for switches started by 0.23.0.
- **Reading a kept database.** This too needs 0.24.0. A restore publishes the name, job mark and `sokmo.preview` setting before looking up readers. A failed switch reopens the candidate, a successful switch reopens the old database and a new login refreshes eligible copies after the live grant commits. The login command starts the lookup and each opening only within its first 20 seconds. In the copy, `postgres` checks the owner, mark and setting, then uses `SET LOCAL ROLE` to run as the site. One transaction reads the current logins, revokes only the rights Sokmo can restore to writers (`INSERT`, `UPDATE` and `DELETE` on the site's tables and `USAGE` on its sequences), checks all personal logins for remaining writes, grants reads and finally grants `CONNECT`. The statement limit is 5 seconds and the lock limit is 500 ms. A failure rolls back the opening and sends one warning to the system log. It cannot change the result of the original work.
- **When the live name is missing.** The agent verifies the owner and full job mark and prepares live rights with personal connections closed. The rename, `CONNECT` grants and proof of promotion commit together. There is no old database to reopen. Removing an absent copy without a job ID succeeds even if an earlier switch used the same name.
- **The same for MySQL** (`crates/sokmo-agent/src/jobs/mysql.rs`). `mysqldump --single-transaction --skip-lock-tables --quick` goes through a filter that looks at each line (`script.rs`), then through gzip, and on the same way. The filter takes out `DEFINER` and looks for `-- Dump completed`: without that line the backup failed, whatever the exit code says. Each job has its own account, named like the job, that only root of the server can use over the socket. For a dump it can read the one database and run its functions, which MySQL asks for to show some views. For a test it can only change `sokmo_restore_<job>`. MySQL's root never reads a table or a dump. The next job removes what a lost one left. `backups.database_kind` and `backups.database_release` say what made a backup.
- **Locks.** Jobs use `/run/sokmo-jobs.lock`, only while a command starts, stops or corrects one. They never take the main lock, so deploys go on. A change of PHP version takes it for moments: to begin, to write the units and to save the version.
- **Packages that were cut off.** Before PHP, its extensions, MySQL, MariaDB or Valkey are installed, and when an update of the agent fails, `Php::repair` finishes what a killed apt or dpkg left. `dpkg --configure -a` and `apt-get --fix-broken` leave a package that was cut off while it was unpacked (`reinstreq`). So the agent asks dpkg for these packages and has apt install them again, without removing another package and with the settings that somebody changed. A package on hold is left as it is, because apt would forget the hold. The log of the job names it. When apt has no source for one, or cannot install it, the log of the job names it. The work goes on as far as apt lets it: a package that no source has stops apt for every other package too, until somebody installs or removes it on the server.
- **Removing a build server.** A waiting or running build for a site that moved blocks removal. Once the build ends, removing the server clears `site_builds.server_id` and keeps the result and log with the site.

## Database programs on a server

Every server has at most one PostgreSQL, and at most one of MySQL and MariaDB beside it ([#50](https://github.com/sokmo-io/sokmo/issues/50)). The version of PostgreSQL is in `servers.postgres_version`, because the setup of a server installs it. The other one has a row in `server_databases`, and the database itself refuses a second row for a server. `Server::programs` gives all of them as one list, and nothing else asks the two places apart.

- **Kind of a site.** `sites.database_kind` says which program a site's database is in, wherever that database is. When it is on another server, the kind must be a program of the server in `database_server_id`.
- **Install.** The panel refuses what it knows already: the other program, too little memory, an Arm processor, an agent before 0.15.0. Then `InstallDatabase` starts a job on the server and follows it, like the installation of a PHP version. The state and its message are saved together, so a lost connection never leaves one without the other. In `src/actions/database_programs.rs`, `ask` only looks at the job and at what the server has. In `database_programs/outcome.rs`, `save` writes what follows for the row, the version of the pair, the sites that wait and the Diary. The worker, a new try and the care of the server all use these two. When the server is silent for two hours, or does not say what a failed job left, the row is `unclear`, and pages read "failed". Then only the same program and version can be tried, until the server says what is there.
- **A failed site setup.** The page and MCP still show the sentence in `sites.setup_error`. Beside it, `setup_error_code` says when PostgreSQL needs a restart, when a later answer about an installation belongs to the site, or which server showed a different SSH host key. Only a missing code lets the panel use the old wording. An unknown code leaves the sentence on display without choosing an action from it. A retry clears both fields together when setup starts. A new result replaces both.
- **A late answer.** A new try asks about the previous job first. Once a worker confirms it is running, the locked row has a `sent_at` and a slower worker cannot end the try on an earlier answer. If the job record is gone, the list of programs can settle the result without erasing the reason the job gave. The pair shows even a partly installed version as soon as the server names it.
- **The Diary.** After a timeout, finding the other program explains why the requested installation failed. If the server refused a version, the Diary names the version it refused and the one already there. Sites can use the version that is ready. When the job record is missing, the Diary says what the server has without guessing who installed it.
- **Memory.** `php/room.rs` in the engine says what each program gets, for the panel and for the agent. Two programs on one server get a third more cache together than one alone, and the PHP sites get less room.
- **Readings.** The agent tells which programs run, their exact version, their memory and their connections. The panel asks every five minutes and keeps only the newest answer. Numbers older than half an hour are not shown.
- **The panel's own database** is always PostgreSQL. None of this changes it.

### Does the database answer

`/up` of a site often needs no data, so it stays 200 while the database is away. `src/jobs/ask_databases.rs` therefore asks once a minute ([#491](https://github.com/sokmo-io/sokmo/issues/491)). The code is in `src/actions/database_answers.rs` and `crates/sokmo-agent/src/database/answers.rs`.

- **What it costs.** One SSH connection and one small command per minute, for each server with a program that a site uses. Nothing else travels over SSH each minute: the checks of sites are HTTPS, and the reading of a server comes every 5 minutes. A connection held open would keep a session in the memory of each small server. `scripts/test-agent-database-down.sh cost` measures one question on a server.
- **What counts as running.** It takes connections: `pg_isready` and `mysqladmin ping`, over the socket. Both need no password and write nothing, and a program with all its connections in use still answers. The agent asks systemd when a program is silent or its check fails.
- **When the check fails.** Since agent 0.22.0, `database answers` always includes `unchecked`, even when empty. If systemd says the unit failed or stopped, the agent reports `answers: false` in `programs`, which older panels read too. Otherwise a failed check goes in `unchecked` with a fixed reason. PostgreSQL exits 1 and 2, a ping exit of 1 and the five-second timeout (124) still count as silence. PostgreSQL exit 3 means it never tried. Exits 125–127, a signal, a failure to start the check or an unknown cluster give no result. Other ambiguous exits still count as silence.
- **Missing programs.** Only a reply with `unchecked` lets the panel count an omitted program that sites use and the server lists as ready. Older agents can omit programs while a site waits for installation. The panel leaves those omissions alone. A lost connection gives no reply at all.
- **When it counts.** `database_monitors` has a row for a program that failed. Pages and messages wait for the same number of checks as for a site. A held or unreadable agent or dpkg lock excuses failures for up to 10 minutes. A server gets 3 minutes to start. A gap of more than 5 minutes between polls breaks a pending count. An unchecked reply neither increments nor clears the number of silent replies.
- **A separate warning.** `database_monitors.unchecked` holds the first and latest failed checks and the latest reason. The same 5-minute gap applies until Sokmo warns at 10 minutes. A silent reply hides the warning on the page. A successful connection ends the count, and the warning is armed again after 10 minutes without a failed check.
- **One outage.** Sites hold back their own alerts while the database is silent, because its message names them. Before that message, a check that failed itself does not hold them back. Failed checks keep an active outage on the page for 10 minutes and never open one. After 10 minutes of nothing else, Sokmo has lost sight of the database: the page shows the failed check instead, sites send their own alerts, and the outage waits for the next answer without escalating. The first successful connection clears the stopped state on the page.
- **Start.** `POST /servers/{server}/databases/{kind}/start` runs `database start`. A running program that does not answer gets a restart. If the check itself fails, the agent leaves a running program alone. It can still start a stopped program and retries failed checks within the 45-second wait, which ends early when systemd says that the start failed. The log lines pass the redactor of the server's sites.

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
- **Sites.** The panel sends `runtime` and `php` for PHP sites. For Rust and Go it sends `runtime` to agents from 0.13 on. When a key is twice in `.env`, an agent from 0.22 on reads the first line for a site on Rust, and the last for all others. A record without a runtime counts as one of the others until the next `site apply`. When an older panel leaves the runtime out, the recorded one stays. A PHP site gets the files of any site plus `<site>-web.socket` and the PHP-FPM settings `<site>-web.conf`. What is Laravel's own is in `crates/sokmo-engine/src/laravel_php.rs`; the rest fits any PHP app. `crates/sokmo-agent/src/folders.sh` closes the folders to the web server, as the site's user.
- **Apply and removal.** Both hold `/run/sokmo-php-use.lock`, an apply until its record names the version. An apply does not wait for it: it says that a version is being removed. A removal waits, and then finds the new site.
- **Sharing memory.** Adding or removing a PHP site, changing the space for Redis or installing MySQL or MariaDB can change [how many PHP processes stay ready](decisions/0026-php-sites.md#8-small-servers). Each site that waits keeps its old pool. After an addition it can still use more memory than planned. After a removal its visitors may still wait for a process to start. A change to the site itself reloads as before.
- **After an agent update.** Before updating a working pool, `configure` asks about running requests. A busy site keeps its old pool on disk and in its record, so a deploy in the meantime reloads that pool. The other files still change. Waiting counts as success once the agent has left the same note as for sharing memory.
- **What cannot wait.** `configure` reloads PHP at once if the pool is missing, a write was interrupted or PHP already owes a reload. It also reloads at once when the upload check changes or the pool starts or stops loading it. If PHP already runs without the check, the five-minute count can wait for requests before adding it back. It never waits to take a broken check out of use.
- **While a request runs.** Before replacing a working pool, the agent asks PHP-FPM for its status. PHP-FPM answers from a pool of its own, so the question is not one of the active processes. With one or more, the site waits. `php count` tries again every five minutes, and only that counts as a try: another change on the server, a lock or an unfinished PHP change does not. On the third try the agent reloads even with visitors. It also reloads if the answer is missing or unreadable. The sites share one second for these checks under the server lock. From 40 sites on each has 25 ms, because PHP-FPM starts a process for the answer. A request that starts after the check can still be cut off if it takes more than ten seconds after the reload signal.
- **After a stop.** Before the change the agent leaves `/var/lib/sokmo/php-memory-left`. It replaces the note atomically after each pass. In `{"7":2}` site 7 has waited twice for requests. A site drops out when it follows or is removed. When all are done the note goes away. After a power loss the next count checks the pools again, so a try that was not saved can be repeated. An empty old note or a damaged note starts the counts at zero. An older agent checks only for the file and can reload at once.
- **Change of version.** A job, `change_php`, with the site, its owner, the version and the health page. The steps are in [decision 0026](decisions/0026-php-sites.md#5-changing-the-version-of-a-live-site), the code in `crates/sokmo-agent/src/change.rs`. `job start` refuses at once what cannot work. `site apply` with another version is refused and points to the job.
- **What a change leaves for others.** `/var/lib/sokmo/sites/<id>.changing` exists from the first unit file to the end, and `<id>.deploying` says until when a deploy may go on. With a `.changing` file and no running job, `sokmo-agent php repair` puts the site back. It also runs when the server starts.
- **How a change ends.** "Undone" means that the old version answers again. "Not restored" means that the site needs a person: the old units are back, but the health page does not answer. After a time limit or a stop, the agent puts the units back and restarts them, but does not ask for the health page again.
- **In the terminal.** `/usr/bin/php` leads through `update-alternatives` to `/usr/lib/sokmo-php`, a short shell program (`crates/sokmo-agent/src/php/terminal.sh`). In `/home/<user>/<site>` and below, links resolved, it reads the version from `<site>-web.service`; elsewhere from `/etc/sokmo-php`. Then it becomes `/usr/bin/php<version>`. The unit file is the only place that names a site's version, so a change and its undo need no step of their own. It runs with the rights of whoever types it and starts nothing else.
- **Background work.** A limit for the memory of one job stands in the units of the workers and the scheduler, and PHP takes it from there through `/usr/lib/sokmo-php-jobs/memory.ini` (`crates/sokmo-engine/src/php/jobs.rs`). `change_php` restarts only the workers for it.
- **The server's choice.** `php terminal <version>` writes `/etc/sokmo-php`. The first install, or the first agent from 0.14.0 on, writes what `php` was until then; no later install of a version touches it. An upgrade or a plain removal of the agent leaves it in place. A `php` put there by hand or chosen with `update-alternatives` stays in use. `php status` names it as `other_php`.
- **Removing the agent.** Before removal, `php extensions end` turns off Xdebug and PCOV on each site, as when their time runs out. It leaves other extensions in place. It does not wait until PHP has restarted: a site can need 12 seconds to end its requests, and systemd goes on with that alone. A site that is busy keeps them, and a command that takes longer than a minute is stopped. An app runs whatever was finished by then. The removal gives a warning and continues, and a new agent ends what is left. A plain removal disables all timers of the agent until it is installed again. A purge also removes their files. An upgrade changes nothing here.
- **After a purge.** The package gives `php` back to Debian and moves the choice to `/var/lib/sokmo/php-terminal`. The next agent restores it once if there is no newer choice and the version is still supported and installed. If the file is missing, unreadable, a link or damaged, or the version is gone, the agent keeps what `php` runs now. A `php` of somebody else wins too, and the kept choice is then gone.
- **Web and terminal.** `php status` asks PHP-FPM and the command line of each version for `memory_limit`, `max_execution_time` and `date.timezone` and lists those that differ. The units and pools of sites set none of them, so the answer is the same for every site of a version.
- **Removal.** A job. It refuses while a unit file in `/etc/systemd/system` or a registered site names the version, any process runs it, or it is the choice for the terminal and another version is installed. It simulates first: if apt would remove any other package, it stops. The source stays, because `libpcre2` still gets its updates there.
- **After a failed change.** Before it sends a change, the panel asks which versions the server has. If the try fails and the version came with it, is still there and nothing uses it, the settings of the site offer to remove it (`src/actions/php_leftovers.rs`). The state is in the same row, `site_php_changes.leftover`. `sites.move-php-changes-along` starts a removal that a restart of the panel cut off, as it does for a change.
- **Where the version is.** Migration 000711 records the original server in `site_php_changes.server_id` so removing an unused PHP version only touches that server. If that server is gone, Sokmo ends the removal without contacting the new server. Fill any blanks left by older panels from the site's current server before allowing moves.

## MySQL on a server

Agent 0.15.0 installs MySQL 9.7 or 8.4 from repo.mysql.com ([#50](https://github.com/sokmo-io/sokmo/issues/50)). The code is in `crates/sokmo-agent/src/database.rs`. [MariaDB](#mariadb-on-a-server) goes the same way.

- **Trust.** As with PHP: the agent carries the key and checks its whole fingerprint. It expires on 23 October 2027. The pin lets in only `mysql-common`, `mysql-client` and `mysql-community-*`, and the source holds one main version only.
- **Closed from the start.** The settings and the unit's drop-in are on the disk before the package. MySQL listens on 127.0.0.1 and its socket, and the X protocol is off. The address stands alone in `/etc/mysql/conf.d/sokmo-listen.cnf`.
- **Cut off.** `/var/lib/sokmo/database-unfinished` exists from before the package until root has no open login. While it exists, systemd does not start MySQL, whoever asks. The next try removes the half-made data, which nobody has used, and begins again. It deletes only the names that MySQL makes by itself, in the folder and in its folders (`crates/sokmo-agent/src/database/first_data.rs`). If there is any other file, it deletes nothing, and the panel names that file. After the first start `/var/lib/sokmo/database-started` stays until the nightly updates include it and the others leave it its memory. PostgreSQL has to take its new settings for that, and its restart can wait. No site gets it before that.
- **Logins.** `root` signs in only as root of the server, over the socket. There is no account without a name and no test database. On 9.7 the agent adds `component_classic_hashing`, because apps use `MD5()` and `SHA1()`.
- **Settings.** `/etc/mysql/mysql.conf.d/sokmo.cnf`, from the memory of the server, whether PostgreSQL is beside it and whether it has sites. `configure` sets what MySQL takes while it runs. The rest waits for `database restart mysql`; `version` then says `database_restart_pending=true`. The agent restarts it by itself only while no app has a database there. It waits as well when the server got an address after the last start: `version` then also says `database_unreachable=mysql 10.0.0.5`, and the same for PostgreSQL.
- **Memory.** The unit has `OOMScoreAdjust=-900`, as PostgreSQL has, and below 8 GB `MALLOC_ARENA_MAX=2`, so MySQL gives memory back after a busy time. Its temporary files are in `/var/tmp`, because `/tmp` is a part of the memory on Ubuntu 26.04. After the installation, PostgreSQL's settings and the limit of the sites leave room for it. PostgreSQL gives its part back at its next restart.
- **Status.** `database status` prints a list of `DatabaseProgram`. Each question to a program ends after 5 seconds, and what it does not tell stays empty. An installation that ended halfway and binds the server to its program and version is one more entry, `{"kind","version","unfinished":true}`, from 0.17.0 on. It has no `running`, so an older panel skips it. The command fails when the agent cannot tell whether there is one, and the panel then keeps what it knew. The panel keeps it in `server_database_reports.unfinished`, and an answer that was asked for earlier never replaces a newer one.

A site can have its database there, on its own server or on a database server. `sites.database_kind` says it, and `DatabaseKind` is in every request to the agent. It is left out for PostgreSQL, so an older agent understands those as before. It refuses the ones for MySQL, and the panel asks for 0.15.0 first. The SQL is in `crates/sokmo-engine/src/mysql.rs`, the rest in `crates/sokmo-agent/src/database/sites.rs`.

- **Whose it is.** MySQL has no owner of a database, and no rollback when one is made. The mark `sokmo:<owner>` stands in the comment of the accounts, which come first and go last. So a run that was cut off goes on the next time, and a database or an account without the mark is never taken.
- **Two accounts.** `'shop'@'127.0.0.1'`, or with the address of the app server, is the app: everything in its own database, 31 connections, a password. `'shop'@'localhost'` comes over the socket without one and can only read. The agent reads sizes and queues with it, so a view that a site made runs with the rights of that site. The site's own Unix user can use it too. In a grant, `_` is escaped: it stands for any character there.
- **On a database server.** The panel uses the private network when it is proved (as for a pair, above), then the public address with TLS, as with PostgreSQL. Each site has one account for one address, and each app server one firewall rule. A public one has `REQUIRE SSL`. `require_secure_transport` stays off, because it would also lock out the sites that come over the private network.
- **A setup that did not end.** `sites.database_login_unsure` is saved before a setup asks the database server for a login. It goes in the transaction that makes the site ready, or when the server confirmed that the login is closed. An answer that got lost confirms nothing. While it is set, the page of a failed setup warns that the database may be open, and a setup makes the login again with the password that the panel has, whatever else it saved. A request to restart PostgreSQL ends it only for an address that is no longer asked for: the agent also asks for the restart while the login is active at the same address. A removal sets it before it closes the login, because the site stays when a later step fails. The answer of the server ends the saved placement at once. Unless the site's own server has begun removing it, `Site::login_missing` decides what follows. Without a placement, or with an unsure one, the setup makes the login, the page offers that setup, and a first deploy waits for it. It is never true for an app that has another database (`database_login_open`). A setup closes no login that an app may be using: `Site::may_be_running` also counts a release that nobody knows after a cut-off deploy. Overview checks the same first-deploy rule as the site page and the deploy itself. When the login is missing or unconfirmed, the first steps link to the existing site to run setup again. The database server has one address for each login, so when that is another one than the setup asks for, the setup tries its next address and then stops with a reason. The one exception is a login that this setup opened at an address that the app does not read. On one server no login is closed after a failure, so nothing has to be remembered there.
- **A live app with a new address.** During setup, `site.apply` restarts running Rust and Go units. A key that a person saved without a restart causes no additional restart. When setup changes the address or password of the site's own database, it saves the changed keys in `sites.environment_changes` and sets `sites.database_address_new` in the same transaction. After writing `.env`, setup requests a restart for that address, first caching the configuration for PHP. If the live release is unknown, the restart waits. A later setup retries once the release is known. A successful deploy or rollback also counts if setup confirmed the file was written. The flag and saved keys clear together. Setup does no health check, so the Environment tab does not mark the change as applied.
- **The certificate** is from the same authority of the server as PostgreSQL's, with a copy for MySQL in `/etc/mysql/sokmo-tls`. The key of the authority is not there. MySQL takes a new one without a restart.
- **Renewal.** Each database program gets a certificate for 730 days. With an active public grant, `version` and `tuning status` check its end date once per program, however many sites use it. Fewer than 60 days left, an expired certificate or a file that is missing or unreadable counts as a tuning error. The panel asks for `configure`, which renews certificates in their last 90 days. PostgreSQL reloads its settings, MySQL reloads TLS and MariaDB flushes SSL. Open connections stay open. If renewal fails, **Updates** shows why and the panel retries hourly. A new certificate has a file beside it, `pg-server.old` or `mysql-server.old`, with the end of the one before. It goes when the agent saw the program show the new one, so a reload that failed is not forgotten. The certificate also covers an address that the server lost, because the address can come back. MySQL and MariaDB read a copy of their own. A missing one counts as a tuning error too, and while it cannot be made again, Sokmo restarts neither of them. The authority itself lives for ten years and has no renewal yet ([#1228](https://github.com/sokmo-io/sokmo/issues/1228)).
- **A new address needs a restart.** Only while no app has a table in MySQL and none is connected, the agent does it by itself. Otherwise the setup stops with "Restart MySQL on …", and a person does it on the page of the server. Before each start, MySQL's unit calls `sokmo-agent database listen`: without it, one address that the server lost would stop MySQL for every site. MySQL can listen only on an address that the server has itself. Behind the address translation of a cloud, only the private network works.
- **A test before there is a site.** `db remote` with `open` lets one app server reach the port of PostgreSQL or MySQL, after the same checks as a grant and without a login. `close` takes the rule away, unless a site comes the same way. The program keeps listening on the address, because a site often comes next. `/var/lib/sokmo/openings.json` has the end of each, 10 minutes later. `sokmo-openings.timer` looks at it every minute, also after a restart of the server, and is on only while something is open. A purge of the package takes the timer away, so a new installation turns it on again when the list is not empty.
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

## Redis of a site

Agent 0.19.0 gives a site a Redis of its own ([#49](https://github.com/sokmo-io/sokmo/issues/49), [decision 0040](decisions/0040-redis-of-a-site.md)). The code is in `crates/sokmo-agent/src/redis.rs` with the folder beside it, and in `crates/sokmo-engine/src/redis.rs`. The panel's part is in `src/actions/site_redis/`, and the page is explained in [Redis for a site](redis.md).

- **Files.** `/etc/sokmo-redis/<site>.conf`, `/etc/systemd/system/<site>-redis.service`, `/var/lib/sokmo-redis/<site>` with the data, and `/run/<site>-redis/redis.sock`. What the site has stands in `/var/lib/sokmo/sites/<id>.redis`, which is written first and removed last. `/var/lib/sokmo/redis-packages` says that Sokmo installed the packages.
- **The package's own service** would open a port without a password. It is masked before the package comes.
- **Order.** The unit of Redis names the units of the app in `Before=`, so the files of the site say nothing of it. When the server stops, the workers end first and Redis last.
- **Another limit** needs no restart. For a larger one the record grows first, then the kernel's limit, then Redis. For a smaller one it goes the other way: Redis throws away what it may, then the files change, and the record says the larger limit until then, so no other site gets the room too early. After an error the old limit comes back.
- **A removal loses no job.** Redis takes no write for up to a minute (`CLIENT PAUSE … WRITE`), and in that time the agent counts the jobs and stops it. A write that waits gets no answer. The agent deletes only when Redis was down before the pause ended and was the same process all the time. Otherwise it goes on serving, and the removal fails. The mark `removing` is written after the stop. It says that a removal has begun, and not that the data is empty: somebody can start Redis between two tries. So a removal that goes on counts again as long as there is data (an empty folder is none once the settings are gone: systemd makes it at each start, also at one that fails without them), and the data goes away in one step (`redis::given_up`) before it is deleted. A Redis that runs again or has jobs serves on: the mark goes, and it starts with the server again. The agent writes the time of its own start for such a count to `/run/sokmo-<site>-redis.service.count`, so a Redis that a killed agent left running is not taken for one that somebody wanted. One that never ran gets the mark too, before anything of it is deleted.
- **After a job that was killed**, `job finish` looks at every Redis (`redis::settle`): it starts one that was stopped too early, and gives back the limit of the record and the writes. After a restart of the server, Redis starts with the settings on the disk. If it was stopped but not yet given up, the next question about that job starts it.
- **Jobs.** The names of the keys begin with a word of the app. So the agent looks for lists and sorted sets with `queues:` in their name, as Laravel makes them, in every database. A list `queues:<name>:notify` only wakes workers and has a `1` for each job. A queue can have such a name too, so the agent looks at both ends of the list and counts it when it has anything else. Before a removal it looks at the whole list, and what it cannot read counts as a job. When an app has too many long names that are no queue, a second look lets Redis leave them out by their type.
- **After a lost power** the file that Redis adds to can end in zeros: the disk knew the new size and not yet what was written. Valkey does not start with that. So the unit runs `redis mend` before each start (`redis/mend.rs`), as the user of the site. It takes only zeros off the end of the last file in the list of Valkey, which are never data. An earlier file, or one that is broken in the middle, needs a person.
- **Other keys** (`redis/keys.rs`). With a question from the panel the agent looks at all names outside the cache's database and counts those that are not of a queue, of Horizon or a lock of Laravel. Redis can name a key twice in one look, so the agent keeps a sum of each name, and never says more than there are keys. After a second, or a million of them, it stops and says "at least".
- **Horizon** ([decision 0041](decisions/0041-horizon.md)) runs in `<site>-worker@1.service` when the site has `horizon`. `Commands` in `crates/sokmo-engine/src/horizon.rs` writes the line of the unit: it takes Horizon when the live release has it, and the usual worker otherwise. The others end before the file changes (`excess.rs`), and only the first one passes its `ExecCondition`. The word itself stands in `/var/lib/sokmo/sites/<id>.horizon`, because an older agent refuses a record that has it. `crates/sokmo-agent/src/horizon.rs` reads from the processes of the unit which one runs, with how many processes and for which queues. In the panel, `src/actions/horizon.rs` says who can have it (`sites.horizon`), what is missing, and that the queue and Redis stay until the server has the usual workers (`keeps_redis` with `sites.horizon_there`, and `check_change` for the environment).
- **Whoever answers.** The user of the site can put another program at the socket. The agent takes only a socket of that user, and an answer has an end in time and in size.
- **Memory.** What the Redis of all sites may need comes off the share of the PHP sites (`PhpRoom::beside_redis`). Without one, nobody counts.
- **After an update** of Valkey or a library that it uses, `updates refresh` asks systemd to restart the workers of the site and Redis last. Then Redis waits until the workers ended, and they wait until it is back. The unit lets systemd mount a folder and not the program, because a replaced program that is a mount of its own cannot be seen.

In the panel:

- **One change at a time**, a row in `site_redis_changes`. Its step is saved before the work begins, and each step can be done twice. `ChangeSiteRedis` goes on with it, and the minute's check sends it again after a worker died.
- **Adding** goes `server`, `environment`. **Removing** goes `environment`, `server`, so the app never looks for a Redis that is gone. When the site does not answer with its new settings, the step `undo` writes the old lines back, each in its old place, because a line can use one above it.
- **With a new site** the change is saved together with the site and waits in the step `setup`. It holds its room on the server, and nothing else waits for it. The end of the setup sends it, and it goes on like any other. It takes the limit that the form showed. A value that differs from what Sokmo wrote for this site stays (`App::is_theirs`), and the queue stays unless `waiting` says that it is surely empty. The note of the change says both, and `note_about` its kind. While nobody knows which release runs, it waits.
- **Which lines** is decided in `settings.rs`, without a server or a database. It follows what Laravel for PHP, Rust and Go read. A line with a word for nothing, such as `REDIS_CACHE_DB=null`, gives PHP nothing, so a 0 or no name (`App::is_nothing`). The other two take the usual value there. The prefix has the name of the unit and the number of the site, so a new `APP_NAME` hides nothing.
- **After a stop on the way back**, the settings that were tried are worked out again from the saved old ones (`environment::tried`), so jobs that went there are still found and named.
- **The queue** moves only when the panel counted nothing in the old place: waiting, delayed and reserved, in every queue. It counts when somebody asks, again before the write, and once more afterwards, to name a job that came in between. Where that place is, only `Place::of` in `waiting.rs` says. When it is not sure, such as with a `DB_WRITE_URL` or a `REDIS_QUEUE_CONNECTION` of the app, the queue stays. It does not move into such a connection either (`App::queue_elsewhere`). The last count is made also before the first deploy, because an import can bring jobs.
- **Whether the app runs** is said only by `live.rs`: no deploy yet, a known release, or unknown after a deploy that was cut off. While it is unknown, no setting changes.
- **Whether the settings lead to this Redis** is said by `link.rs`. It compares the socket and not the text. A removal is refused while any other line may still lead there.
- **A request names the Redis that its dialog was about**, by the ID of its row, and the panel compares it under the lock. A dialog closes when a poll brings another ID, or none, or the first one (`useRedisDialog`), so a yes never reaches a new Redis. It also names only the places that change (`Moves`). The others are read under the lock, so an old page takes back nothing of somebody else.
- **An answer that got lost** (`site_redis.unsure`, in `doubt.rs`): when a job was sent and the change did not end well, the row stays, or comes for an addition, with the larger of the two limits. So the room is held. The panel asks the agent what is there, right away, every minute and before the next change. It also asks while a row has no version. The answer sets the limit, or takes the row away. An answer that comes after a newer doubt changes nothing: the row must still have the same `updated_at`. Until then every change is refused. A restored panel begins the same way, with the larger limit of each change that was open, also of an addition that waited for the setup of its site. Each minute 20 are asked, and each goes to the end of the line.
- **Work that was cut off on the server.** When the agent says `removing`, the panel asks it each minute to go on with that, and the row holds the room until the agent has nothing any more. That request has `only_begun`, and the agent compares it with its own mark under the lock of the site. So one that arrives late never takes a Redis that came after it. A row without a version never ran (`SiteRedis::ever_ran`): the page then offers **Finish setup**, which is the same request as **Add Redis** with the ID of that row and the places that were chosen.
- **Nearly full.** The five-minute readings of a server also ask each Redis (`src/actions/site_redis/full.rs`). After 30 seconds it asks no further one, and the next run goes on after the last site. `site_redis.memory_alert` says what the team was told. It goes with the row, so a removed Redis leaves nothing open. An answer with another limit than the row counts as one from before a change, and says nothing.
- **A change keeps the rules of now.** It can be older than an update of the panel. So `App::cannot_have` is asked when somebody asks for a change, and again before the first setting is written.
- **A secret** has no value on the page, in `site_redis_changes.wrote` or in the Diary. The type of the key decides, not its name.
- **While a change is open**, `site_changes::running` holds deploys, the setup and changes of PHP. The hourly look for lost work leaves the environment of such a site alone.

## Updates on a server

Agent 0.13.0 says which updates wait and what still runs replaced files ([decision 0027](decisions/0027-server-updates.md)). It installs nothing itself: unattended-upgrades does. The one exception is [Valkey on Ubuntu 24.04](decisions/0040-redis-of-a-site.md#updates-on-ubuntu-2404). The code is in `crates/sokmo-agent/src/updates.rs` and `src/actions/updates.rs`.

- **Look.** `sokmo-updates.timer` runs `updates look` every 3 hours, at a random minute that stays the same on one server. It reads each file with package sources by itself, so a broken one cannot hide behind the others, and writes the result to `/var/lib/sokmo/updates.json`.
- **Beside apt.** A look holds the lock of apt's own daily work, and waits up to 10 minutes for it and for the other locks of apt. After that the source is "busy", and its last good time stays.
- **What waits.** Counted from apt's simulated upgrade, by origin: PHP, PostgreSQL, MySQL, MariaDB, Nginx, Caddy, Ubuntu security, kernel, sokmo-agent, other. `by_hand` marks a fix that the server does not install by itself. It comes from the settings that apt has in force (`apt-config dump`): the nightly updates are off, no rule names the source, or the program is on the list of packages to leave alone. So Caddy is always by hand, unless somebody adds a rule for it. `WaitingUpdate::installer` is the one place where the panel reads who installs an update. Every line must be understood and the numbers must add up. Otherwise the answer is "unknown", never "nothing". Held packages count too. Packages that Ubuntu still gives to only a part of all servers do not.
- **Packages on hold.** From 0.20.0 the agent reads `apt-mark showhold` once per count, even if nothing waits. If the check fails, takes more than three seconds or returns more than 64 KiB, the report uses the same rules as an older agent. Only when a hold exists and apt plans to install packages does the agent simulate the upgrade again with holds in force. For both of these plans it asks for apt's older solver (`APT::Solver=internal`), because the new one of apt 3, on Ubuntu 26.04, leaves held packages alone even with `--ignore-hold`. An update that disappears from the plan or can no longer reach the same version waits for a hold to be lifted. An update already kept back in both plans does not count as blocked by that comparison. If either plan cannot be read, what waits is unknown. Neither simulation changes any package or hold.
- **How holds appear.** The agent names up to 50 waiting packages in `held`, giving priority to `sokmo-agent`. It groups the rest by program and sets `blocked_by_hold` for unnamed holds, other architectures of the same package and updates that need a held package. All these updates have `by_hand` set, so older panels can still flag them. The **Updates** page offers no install command for them. For a named hold, check why someone put it there before lifting it. Nightly rules still apply afterwards, so a database they skip still needs a person to install the update. The separate `agent_held` flag lets the dialog for a source key warn about a hold on `sokmo-agent` even when no update waits for it.
- **Databases already on the server.** When setup turns on nightly updates, it leaves the existing database alone. Before grouping Ubuntu security and PostgreSQL updates, the agent checks each package name against the active rules for MySQL, MariaDB, Percona and PostgreSQL. Excluded packages still count as security fixes. They have their own row with the names in `kept_database` and `by_hand` set. When nightly updates are off, the names stay and every security fix needs a person. An empty list means the check found no exclusion. If an older agent omits the list, the page still shows what waits and makes no promise about nightly installation.
- **Keys of the sources.** From 0.17.0 the agent brings the keys of all sources that Sokmo sets up (`crates/sokmo-agent/src/updates/keys.rs`). Each look and each configuration puts one back that is missing, that ended, or that ends before the built-in one. A file is never replaced when gpg could not read it, or when it has a valid key that the agent does not have. The source of somebody else stays too. The answer has the end of each key and whether the agent renews it, and the page warns from 60 days before.
- **Old files.** A process whose main program or library under `/usr` was replaced, from `/proc/<pid>/maps`. An apt hook starts `updates refresh` as a separate unit after each run of dpkg, so a failure there never reaches apt. It waits until dpkg is done, because an extension can be missing before that. From 0.16.0 another hook notes in `/run/sokmo-dpkg-began` when dpkg began. PHP that started or reloaded between that time and dpkg's end can lack an extension without any old file, so it counts as old too. After that `refresh` reloads `<site>-web` and restarts `<site>-worker@N` of PHP sites, for PHP itself and for libraries such as OpenSSL. When dpkg works for more than an hour it reloads nothing, and the next look does it. Rust and Go sites, PostgreSQL, MySQL and MariaDB are only named, because their restart is noticed. A MariaDB that was there before Sokmo gets no button. So are services that go only with a restart of the server, such as D-Bus.
- **PHP reloads left for later.** From 0.22.0 the agent keeps the name of each PHP service still starting or waiting for a retry, together with the end of its installation. A new process after that time needs no retry. The next installation has its own start time, so a deploy between the two does not cause another reload. An empty or damaged `/run/sokmo-dpkg-began.seen` still gives the start time through its modification time. After the check the file holds the names and end times. The same names stay one per line in `/run/sokmo-dpkg-began.failed` for an older agent.
- **Restart.** `updates restart` does the same and also restarts other services. It answers with the new state. From 0.22.0 a successful restart also reports how many PHP sites were still starting. Each site counts once, including its workers. Sokmo tries those reloads again at the next check. While apt or dpkg works it changes nothing and says so (0.16.0).
- **The dpkg lock.** A refresh, a check for changes or a restart can go ahead if the lock file is missing or nobody holds the lock. If the agent cannot open the file for any other reason or cannot check the lock, it stops and asks you to try again.
- **Did the sites survive it.** Agent 0.15.0 keeps how the server was the last time all was calm in `/var/lib/sokmo/changes.json`: the packages, the running services and the sites that answered. `updates check` compares the present with it, after each run of dpkg (through the same hook), 2 minutes after a start of the server and every 15 minutes (`sokmo-changes.timer`). When packages or the start of the server differ, it asks the sites that answered before and writes one record. Nothing has to run before an update, so a restart in the middle of one is noticed too. Steps within 10 minutes are one record, until something stops: that step begins a record of its own, so packages after which all sites still answered are not named with it. The code is in `crates/sokmo-agent/src/changes.rs`.
- **When time runs out.** From agent 0.22.0, four sites at most are asked at once. The agent starts requests for up to a minute, or 90 seconds after a restart. That includes retries. Each site it asks gets the full two seconds to answer, even at the end. Finding a PHP release takes none of those two seconds.
- **What the agent counts.** Of the sites that answered before the change, `sites` counts those checked afterwards, including those that stopped. The agent names up to 100 stops and counts the rest in `more_stopped`. It keeps the other IDs locally for the next step of the same run. A known stop stays a stop if that step runs out of time. An older record with only a count and no IDs for the extra stops stays separate. Sites still to check count in `unchecked`, and so do sites whose record cannot be read. Zero is omitted, as it is on older agents.
- **The next look.** The agent saves the record and the last answers together. It asks the sites it missed first on regular looks and fills in the latest record for up to an hour from the change. A removed site drops out. A new site has no earlier answer to compare. At the hour the agent drops the waiting list and leaves the count in the record. A later failure cannot join it.
- **The Diary.** The panel normally writes one line once ten minutes have passed since the check. While sites remain unchecked it waits for the result, at most until an hour after the change. At the next poll it writes what is known. Finishing a check sends no second message.
- **One message.** The records come with the answer about updates, into `server_changes`. The panel's own checks decide that a site is down. They can find a site the agent missed, so the alert about stopped sites leaves out the agent's unchecked count. When sites go down near a change on their server, `src/actions/server_changes.rs` sends one message for all sites of the server. While a site fails and nobody was told, the poll of the server asks for the records at once, and the alert waits for them at most 4 minutes after the first failed check. Then the ordinary alert goes out. An older agent is never waited for. The record keeps which services were named, so one that stops later in the same record gets its own message.
- **Panel.** `ServerUpkeep` asks `updates status` every 5 minutes and keeps the answer in `server_updates` as it came. The pages say "up to date" only if the last look could read every source, at most 48 hours ago; without an answer, that time goes on. While apt itself is at work, the look before counts, with the problem it had. Entries a panel does not know are skipped and counted, and the server is then "unknown".
- **Older agents.** They are not asked. The page then shows Ubuntu's own count from the health script and says that PHP and PostgreSQL are not in it.

## Why a certificate is missing

- **Server.** With Nginx, `sokmo-certificates` writes `/var/lib/sokmo-certificates/why/<name>` for each name without a certificate, and removes it when the certificate is there. A file that cannot be written stops no certificate. A reason belongs to one try: when its time is not the time of the counter file in `tried`, it is left out. `cloudflare=<status>` stands there when Cloudflare answered in place of the server, and `expired=yes` when there is a certificate whose last day is over. Caddy keeps nothing but its log. Agent 0.17.0 answers `certificates why` from the file, or from the last 12 hours of Caddy's journal. `gave_up` in the answer says that Caddy has stopped asking.
- **Reasons.** `crates/sokmo-engine/src/certificate.rs` sorts the texts of Let's Encrypt into the usual reasons, so a new text needs no new agent. The type that the authority names decides first, and words in quotes decide nothing, because they can be the answer of whoever is behind the name. An address is called another server only when the panel knows its own. The words of the sentences are in `src/actions/certificates.rs`.
- **Data from outside.** Whoever answers under a name can put words into these texts. The agent and the panel both cut them to one line of 600 bytes, without control characters and without the target of a link.
- **Panel.** `GET /sites/{site}/domains` asks the server only when DNS is right and HTTPS does not answer, or when Cloudflare is in front and the look finds no way to the server. In the second case only the statuses 525 and 526 count as a missing certificate, and a reason that the authority gave before stands beside them. When DNS no longer leads to Cloudflare, what the server saw there before is left out. It keeps the answer for 55 seconds for all open pages. A question ends after 12 seconds, before its lock does, so a slow answer never replaces a newer one. The panel's own server has no agent, so for the domain of a status page the panel reads the file itself, when root owns it and nobody else can write it.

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

Every command that changes a site by its number names the public ID of the site too (`Connection::of_site`), because a panel that went back to an older database can give a number a second time. The agent compares it with its record under the lock. Which agent the server has is asked on the same connection, because the saved version can be older. An agent before 0.17.0 gets the plain command. `db failures` changes nothing, but it needs the owner too, because an error can have data of the customers of a site. A removal and the SSH keys of a site whose setup did not finish need 0.17.0. A removal asks with `site owner` before anything goes to any server, and takes the site out of the panel only when the number belongs to another one.

After a failed deletion the panel asks the site's server for `site removal <id>` under the same lock as removal. It saves the answer in `sites.removal_begun` with the failure. An agent before 0.21.0 gets no question. A missing or failed answer leaves the field empty and both recovery options available when the login needs setup. Only a confirmed marker or a refusal of setup for that marker rules out setup and deploys. A site that was set up and that its server no longer knows counts as begun too: the removal reached its end and its answer was lost. A later attempt that does not get to the server keeps the last answer.

Removal writes `<id>.removing` before making changes. The agent disables the site role, ends its database sessions and drops the peer mapping. The panel revokes remote access separately. Both paths keep the database unless the user explicitly chooses to drop it and its role. The agent drops it as its last step, so a removal that fails before that can still keep it. A removal needs agent 0.17.0 on the site's server and on its database server, by what each one says at that moment. When the database goes too, the panel first asks for its copies (`db copies`), before anything changes, and stops when the person did not see one of them. It sends the list with the removal, also an empty one, and the agent compares it once more. A copy in the list is a name and the job that made it, so another database that has the name by now is one that nobody saw. Without a list the agent drops nothing. It answers with the names that it dropped, and the Diary has those. The agent deletes the entire site directory as the shared user when siblings remain and rebuilds their SSH grants. For the last site it closes sessions and removes the account, private group and home. Retry `site remove <id>` with the same options to finish an interrupted removal. The panel records the domain and database decision in the Diary when it deletes the site row.

If the reply from a separate database server is lost during the first setup, closing the login still leaves the database in doubt. Sokmo reserves the name for that site. A successful retry takes the name back. If the server says the name belongs to someone else, Sokmo clears the reservation. While setup is unfinished, the name stays out of **Kept without a site**.

If setup stops before it saves the reply, the next try starts with the login marked as unsure. An early failure on that try says nothing about what the first one made. Even if the retry closes the old login and never asks for a new one, or the server is the first to tell of that login, Sokmo checks which databases are still there when the server can tell it. It saves the reservation and clears the mark together. A confirmed absence frees the name. Silence keeps it reserved. Setup can make the main database again, so it can reserve that name again. It never makes a restore copy, so such a failure does not reserve the name of a missing one. An early failure on the first try reserves nothing.

An account on the app server can force a retry to choose a new database name. If the earlier setup was cut off, Sokmo closes the old login and asks the separate database server about the old name. Unless that server refused the name as someone else's or confirms the database is gone, Sokmo reserves the old name in the same transaction that changes it. The reservation prevents reuse. It gives no permission to delete a database. Removal uses the site's current name and public ID.

If a later step such as writing `.env` fails, Sokmo closes the new login and checks the main database and each restore copy before it saves the names. The questions run outside the transaction and have 20 seconds in all. A name confirmed gone stays off the list. Sokmo keeps the name without an answer, with an agent older than 0.21.0, when the time runs out before every answer is there, and when somebody edits the site meanwhile. The same site can use its database again on the next setup.

When you leave the database deletion box empty, an earlier attempt may already have deleted the database and lost its reply. The panel asks the server that held the database about each name separately, including a name reserved during setup and a copy left by a restore. From agent 0.21.0, `database exists` reads the catalogue of PostgreSQL, MySQL or MariaDB even after the site's login is gone. The panel asks before taking row locks. Only a confirmed absence takes a name off **Kept without a site**. With an older agent or no clear answer, removal continues and the name stays reserved. Check the server before relying on that database for a restore.

During upkeep, Sokmo checks up to 20 kept names per server once an hour, starting with the oldest check. The questions share 20 seconds. If a question goes unanswered, that name goes to the back of the list and the other names of the same database program wait for the next run. **Kept without a site** says **Still here at the last check** when the server confirmed it. Otherwise it says **Not confirmed by the server**.

Before freeing a name, the panel locks the server, the sites that could use the name and the reservation, in that order. It ignores a late reply if the reservation changed or a site took the name. The check never deletes a database.

When you remove an unreachable app server from the panel, Sokmo asks only the separate database servers. After the first unanswered question on one server, it skips the rest of the names on that server and continues with the others. All questions together take 20 seconds at most. Once the servers and sites are locked, Sokmo reads the sites again. An answer counts only when nothing about the site has changed since the question. Without a clear answer the name stays reserved. When you remove a single site from an unreachable app server, Sokmo does not ask, and the name stays reserved too.

If a retry gets no answer after an earlier attempt cleared the name, the Diary records the site removal without saying the database was kept. When the server confirms that the main database is gone, the Diary names any restore copies still listed under **Kept without a site**.

### Changing the main domain

The new main domain is always one the site already has, so its certificate is there before the change. The job `sites.change_main_domain` writes `APP_URL` if the person asked for it, runs `site apply`, and opens the health path on the new domain. If that does not answer, it writes the old values back and applies them again. The panel saves the new domain only after a good answer. For seven days it can be undone, by the same job the other way round.

The slug, folder, units, Unix user, database, port, releases and backups keep their names. `site_domain_changes` remembers the old domains, so the Diary still finds the site by them.

### Personal PostgreSQL logins after a lost answer

For one login, `database_people` records a request without an answer as `started` in the Diary. A command
that never ran or returned an error counts as `failed`. A lost answer to an add counts as `failed` once
cleanup confirms removal. Otherwise the reserved row stays. Retrying removal is safe because the agent
selects only matching roles in `pg_roles` for each step. A missing role leaves no command to run.

When the database server confirms that it closed a site’s login, `end_placement` deletes the personal login rows.
If that answer is lost, setup marks previously ready logins in `site_database_logins.problem` as `unconfirmed`
before it clears `sites.database_login_unsure`. Every successful setup retries pending checks. Owners and admins
can also check one row. Both ask under the lock used to add and remove logins. A busy lock or a failed check
leaves the question open and setup finishes independently.

From sokmo-agent 0.21.0, the PostgreSQL answer to `db copies` includes an optional `logins` array. It lists roles
with the site’s name prefix and owner mark that can sign in (`rolcanlogin`). A removal can stop after `NOLOGIN`
while the role still exists. Only a complete, valid list for the live database can mark an unchanged row `gone`.
An empty list confirms that none can sign in. An omitted list confirms nothing. The change to `gone` and its
Diary line share a transaction. The name stays reserved until removal.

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

When Sokmo cannot tell which `APP_KEY` the app reads, the Database tab names the line in `shared/.env`. Keep one `APP_KEY=value` line with the app’s existing key and nothing after it. If the file cannot be read, check its ownership. The message never quotes the file.

If this stops the old password going back, the app may be without its database. Sokmo keeps both passwords, blocks a second change and alerts the team once for each repair. A lost connection or a moving key leaves the current instruction in place. If the write fails because the disk is full, the file system is read-only or another write is in progress, the new instruction replaces the old one and the repair stays open. If the settings still differ after the repair, copy the settings from the server to the Environment tab and save them.

Sokmo tries again every 30 minutes, even with the page closed. An owner or admin can press **Try again** on the Database tab to bring the next attempt forward. It waits for any deploy to finish. After a switch to another database, finish the change on the Environment tab. The file may already be on the server while a restart or health check is still pending. Sokmo ends the password change once the environment update has succeeded and no settings are waiting to take effect.

```
/home/<user>/<site>/
  releases/<sha>/        binary, public/, resources/views/ and lang/ (Rust only)
  current -> releases/<sha>
  shared/.env            mode 600
  shared/storage/        linked into every release
```

The app starts from `current/`. The official guides tell you to start the binary from the directory that holds `public/` and `storage/`, or to set `APP_BASE_PATH`.

## Builds that nobody told us about

GitHub tells the panel about a finished build with one message, and does not repeat it by itself. So every ten minutes one job for each connected app asks for builds ([#721](https://github.com/sokmo-io/sokmo/issues/721), `src/actions/missed_builds.rs`). It uses one token that may read Actions and code, and asks for the runs of each branch that a site deploys, at most 90 branches in one check; the next check goes on where the one before ended. For each branch that is two questions, and a few more only when there is a new build. With every place taken that is about 1,100 questions an hour, and GitHub allows an app 5,000. What it finds goes through `DeployWorkflowRun` like a message, and the run with its attempt lets a site deploy a build only once. The newest push wins, also when an older push finished its build later; a run that a person started again wins over both. A build counts when it is newer than `sites.builds_since` and not older than seven days. `builds_since` is the time when the site or its branch was chosen, or of the last rollback, and for sites from before the time of the update. The deploy checks this once more under the lock of the site, because a person can go back, or start an older run again, while the job waits. A message that comes after a later attempt of its run was deployed changes nothing.

**Which build is one of the site.** The message, this search and **Deploy now** ask the same two things. The run was on the site's branch, and the commit is on that branch now: GitHub names a run after a tag in the same field, and a branch can be moved or renamed. When the commit is not there, the deploy is skipped and says so. When GitHub does not answer, the deploy waits and asks again a minute later, up to 480 times. That is eight hours, and longer when GitHub answers slowly. All questions about one build share 90 seconds, less than the two minutes of the job, so a slow answer counts as none. When a person chooses another branch meanwhile, the build of the branch before does not start.

GitHub lists the artifacts of all attempts of a run together. So the run is read once more after its artifact: it has to be the same attempt, and it has to have ended well. Otherwise the panel waits for the end of the newer attempt, or asks again after a minute when GitHub still shows an earlier one, or shows this one as running. What a run made is remembered for the seven days in which GitHub lists it, so a busy branch does not begin again with the same runs. When a deploy finds that the build is gone, the panel forgets it, with the release that it saved while the site was busy, and the next search goes on with the one before.

**Deploy now** also looks at the branch for a release that waits for its first deploy, before it offers it and once more when a person confirms. A commit that is gone from the branch is left out. When nobody can say it, because GitHub does not answer or the GitHub App is not connected, the window says so and offers nothing. The window sends the branch that it showed: when somebody chose another one before the deploy is queued, it has to be reviewed again. The live release, a release that a person picks from the list, and a rollback need no answer from GitHub.

Two limits are known. A tag with the name of the branch, on an older commit of that branch, still counts as a build of the branch; making one needs the right to push. And GitHub lists runs by the day they were created: a run that is older than seven days and is started again reaches the site only with GitHub's message. When that message is lost, press **Deploy now**.

**Which repository.** `sites.repository_id` is GitHub's number of the repository. It is saved at the first contact, and tokens are asked for that number. The first contact saves it only while there is none, so a late answer does not change it. A new name is saved only over the name that was read, so a late answer does not bring an older name back. A repository that its owner renamed keeps its number, so the site follows it and takes the new name. Another repository that later gets the old name has another number and is not asked. A site from before gets its number with the next search, at most ten minutes after the update.

When the GitHub App may not read that number any more, `sites.repository_lost_at` is set and the page of the site says so. The site keeps running, and a rollback works. New builds do not go live until the next search sees the repository again. The page says the same while the team has no installed GitHub App. What a person can do:

- The repository is still there: add it to the GitHub App again. The **GitHub** page leads to that setting. The notice goes away within ten minutes.
- It moved to another account: install the GitHub App there, or move the repository back.
- It was deleted and made again under the same name: that is another repository for GitHub. Restore the old one on GitHub, or add a new site for the new one. A site cannot change its repository yet.

## What a push did

GitHub sends one message for each push, and two sites can use one repository with different branches. `take_push` in `src/actions/server_builds/pushes.rs` reads the whole site only under lock and only when it may take the push. If a site cannot be read, the others go on.

Sokmo tries to start the builds first. Then `src/actions/push_history.rs` keeps the branch or tag, the commit, the time and the decision for each site in `site_pushes`. The same delivery keeps its time unless the decision changes. A decision to take the push and a decision only a newer panel knows both stand.

`push_history::recent` looks for a release of the commit since the push, built on the server or from a GitHub Actions artifact as the decision requires. How that went is in Deployments and is not repeated here. For a push still in `sites.next_push`, the same check as the worker's decides whether Sokmo can go on by itself.

## Deploy steps

**Waiting for a deploy.** An idle worker checks the queue every second. After a minute in the queue the deploy page
shows what Sokmo knows and one thing to do. For a build on the server, the minute starts when the build finishes.
The worker gives a sign of life every 20 seconds. It expires after two minutes. Without a recent sign, or when
Sokmo cannot read it, nobody knows whether the worker is running. With a recent sign, the page shows if another
deploy is recorded as running on the same server. Two deploys can run together, so that alone cannot tell us why one
waits. A deploy that this panel may not begin, because only a newer one knows its server or site, is unknown too.

**What a step runs.** In [the engine](../crates/sokmo-engine/src/deploy/steps.rs), each command belongs
to the step that reports it. The panel gets the steps in order with only the text safe to show.
The engine uses the same switch, restart and scheduler commands to work out how much time to reserve.
The health check asks the site for a response. The engine builds the rollback command once the
switch tells it which release was live.

**When a release went live.** Overview, the rollback window, the last hour of answer times, the site log and
the deploy page use `Deployment::live_at`. For PHP this is the end of the switch. For Rust and Go it is the end
of the restart. Older deploys without that step time use the end of the deploy. A deploy’s start time stays separate.

**Release downloads.** For builds made elsewhere, the server asks for the first 256 KiB so it can start
the rest before GitHub’s signed address expires. A 200 supplies the whole file. If a 206 lacks a total
or starts after byte zero, the server asks once for the whole file. Other HTTP statuses stop the deploy.

The server measures the first part from first byte to last. At 1 MiB/s or faster, curl makes one request
per 64 MiB left, and below that speed one per 256 KiB, rounding up. Every server allows up to 32 parallel
requests because GitHub delivered only about 130 KB/s per connection in Singapore. On one processor,
47 MB took 14–19 s with 32 requests, 22–28 s with 16 and 33–45 s with 8, without delaying visitors.

Sites have CPU priority while curl downloads the parts and `cat` joins them. The log counts the first
part and shows curl errors. The signed address stays out of the log and process list. Before unpacking,
the server checks the size and SHA-256 when available. A failed download leaves the live release in place.

These follow `docs/deployment.md` in laravel-rust 0.7.0 and go.laravel.com 0.4.0.

1. Download the artifact into `releases/<sha>/`, or take the release that the server built.
2. Link `shared/.env` and `shared/storage/` into it.
3. `./<bin> migrate --force`. Run it once, from one server. A migration can go on after its connection broke or its 15 minutes were over, so it keeps a lock on the folder `releases/` until it ends. Until then the next deploy of the site stops at this step and says that another command is still running.
4. Point `current` at the new release (an atomic `ln -sfn` plus a rename). Just before it, the release gets hard links to the files in `public/build/assets` of the other kept releases that were live, for pages that are still open. Only files with a hash in their name count. `.sokmo-older-files` lists them, and they are not handed on to the next release, so files of a release that is gone stay for a few deploys at most. When this fails, the deploy goes on. A release that never went live holds the file `.sokmo-not-live`, and only the newest of those stays. The five newest that did stay too: older ones go after the health check, so a release that is taken back pushes out no good one.
5. For Go, run `./<bin> queue:restart` once. Restart the web unit and all workers through the agent, or directly through systemctl on root servers.
6. `./<bin> schedule:interrupt`. This matters only when the app has sub-minute tasks, and is harmless otherwise.
7. Ask the app for `/up` on its own server, through the agent (0.15.0 or later), until it answers `200` three times in a row, for up to 30 seconds. Then `https://<domain>/up` has to answer `200` too. The log says when the domain leads to another server, which could answer for the app. With an older agent only the public address is asked and it must answer `200` three times in a row. No other `2xx` counts, even `204`.
   A failed public check alone blames neither the app nor the server. The finding gives the last HTTP status, if any.
8. On failure after the switch, check the units, memory, disk, PostgreSQL and recent web journal. Agent 0.6.0 runs `site diagnose` for registered sites. Root connections run the same probes. PostgreSQL counts only for a site that has its data in PostgreSQL on this server: the panel decides that itself, so it holds for older agents too. A line of the log counts only with a sign of PostgreSQL. Save only findings and suggested actions. A step that fails before the switch because it could not write for lack of space asks the same, for at most 15 seconds and never past the end of the job, and only about the disk. A full disk is then the reason. When the words can be those of a database that is not PostgreSQL on this server, the first reason stays.
9. If the server is the cause, leave `current` in place. The same when only the way of the visitors is broken and going back cannot repair it: a circle at Cloudflare, no certificate behind it (525, 526), or a record that leads to another server. `deploy/reach.rs` in sokmo-engine has this rule as one function with a table of tests. The app has to answer on its server, the diagnosis has to find nothing, and for a circle or another server, the server itself has to give the health page over HTTPS with a good certificate. The deploy is `failed` with the cause `domain`, and its release counts as one that worked. Otherwise restore the previous release, restart the units and check its health. Diagnose again if it also fails. An unavailable diagnosis still allows rollback.

**Laravel PHP** sites follow the same steps, always through the agent (0.13.0 or later). What differs:

- When Sokmo finds a Laravel version older than 11, it checks `/` instead of `/up` after each deploy unless you choose another page under **Advanced → Health path**.
- Step 2 also checks the PHP version and the extensions the release needs, refuses links that lead out of the site, opens `public/` to the web server, and makes the first `APP_KEY` without the app.
- Step 3 runs `migrate --force`, `optimize` and `storage:link`, for up to 15, 5 and 5 minutes. The agent runs each as the site's user, in the sandbox of its scheduler. `migrate` never reads a cached configuration: when the live release is deployed again, its cache still has the settings of before. `optimize` then replaces that cache in one move. Compiled views are in the release, not in the shared `storage`.
- Between step 3 and step 4 the new release has to answer beside the live one (`try_release`, agent 0.16.0 or later). The agent starts a second PHP-FPM on a socket of its own, as the site's user and with the same sandbox, and asks `/up` there until it answers `200` three times in a row. Bad answers may go on for 15 seconds; a good one may take 10 seconds each time. The workers and the scheduler do not run in a trial. A release that fails gets the mark `.sokmo-not-live`, nothing is switched, and there is no rollback. A lost connection or an unreadable answer also stops the deploy, but gives no mark, because a mark lets a later deploy delete the release. The trial does not count, with a line in the log, when the server has less than 90 MB of free memory, when the second PHP-FPM does not start, or when the kernel ends it for its memory. Steps 4 to 9 stay as they are, because only they prove the public address, the workers and the live PHP-FPM.
- If a trial is interrupted, the next command checks the service before stopping it. From 0.22.0 the service must be temporary and match both the site user and Sokmo’s trial description for that domain and PHP version. A pool file alone only tells Sokmo to remove that file.
- After a good trial, agent 0.19.0 or later asks the live PHP-FPM for `/up` of the new release three times, and lets it compile the files that visitors use now. So the release is ready before step 4. This happens only while half of the processes are free, for up to 5 seconds, and a failure there changes nothing.
- Step 5 restarts the workers. PHP-FPM reads the new release from the next request on. After step 7 it reloads to empty its cache of older ones. Agent 0.19.0 or later leaves that out when it is safe, and the log says which it was ([0026](decisions/0026-php-sites.md#nobody-waits-for-the-compiler)). If that reload fails, the deploy shows a warning. If PHP could not start again with the release, the deploy goes back.
- A rollback runs `optimize` again before it reloads. One that a person starts also repeats the check and tries the release first; when that fails, the live release stays. Saving the environment with a restart does the same: `optimize`, then a reload.

### Time to switch and go back

The deploy job has 150 minutes from the start of its attempt. The last five are for reading the server and
saving the result. A build on the server and time in the queue
do not count. Before changing which pages visitors can reach and again before switching releases, Sokmo
checks that the rest of the plan still fits. It does not wait out the time it sets aside.

If time is short, the switch step fails and the live release stays in place. The log names the two longest
completed steps, or just one if that is all there was. Migrations that ran stay in the database. A command
before going live can also have changed shared data. When deploying the live PHP release again, its cache
may already have changed. A rollback by hand runs no migrations and needs no time for a second rollback.
Sokmo checks the chosen release and keeps it even if the check fails.

The limits below are for the default settings. The job measures elapsed time during preparation, including
time spent waiting for the panel's database. Several operations have only the job limit for all their work
together.

| In order | Limit before connection waits |
| --- | --- |
| Claim the job, load the site and mark it as deploying | No separate limit for the group |
| Wait for a database switch and prepare the connection | 2 minutes for the switch. SSH connects for each command |
| Check the agent, update it if needed, check settings and commands | 30 seconds per version check, 5 minutes for the lock, 10 minutes to update, 2 minutes to configure. Reading the live release gets 8 seconds in all |
| Check DNS, load the release history and find a local build | 5 seconds for DNS |
| Stop a backup before migrations and make restore tests give way | 90 seconds per stop. A backup gets a second try after 3 seconds |
| Find the release, get a download address if needed and save the plan | 5 seconds for the local check, 30 seconds per GitHub request |
| Download or unpack, link shared files, run migrations | 15, 2 and 15 minutes. For PHP, 15, 7 and 27 minutes including checks, caches and storage links |
| Optional PHP command before going live, then trial | 11 minutes and 2 minutes 30 seconds. A failed trial can also diagnose and check the live folder for up to 15 seconds and 2 minutes |
| Rollback by hand instead of download through migration | A PHP trial gets 12 minutes 30 seconds including checks and caching. Without a trial these add 10 minutes to the switch |
| Let the coming release's pages through if needed | 1 minute for the lock, 3 minutes to change the rules |
| Switch, restart all services together, interrupt the scheduler | 2, 3 and 2 minutes. PHP gets 7 minutes for the scheduler |
| Check the site | 30 seconds on the server when supported, then 30 seconds in public. A failed public check after a good local one allows 15 seconds to look at the domain |
| Diagnose a failure, reload PHP if keeping the release | 15 seconds to diagnose with the agent or as root. PHP gets 3 minutes to reload and a failure here can still require going back |
| Keep the release | 2 minutes to remove old releases, then 11 minutes for an optional PHP command on a deploy |
| Or go back automatically | 3 minutes 50 seconds, or 13 minutes 50 seconds for PHP, including the restart. Each health check gets half its usual time. Domain checks and diagnosis keep their limits |
| Read units, kept releases and the app key | 30 seconds, 5 seconds and up to three reads of 30 seconds each |
| Save the result, tell the team and queue follow-up work | No separate limit for the group |

The two plans in [the engine](../crates/sokmo-engine/src/deploy/deadline.rs) use the longer of the
paths that can follow a switch. They include the [SSH waits](../crates/sokmo-engine/src/runner/ssh.rs).
A refused sign-in can take 10 seconds and be retried three times after 1, 2 and 4 seconds. Each of the
four processes can take 5 seconds per output pipe to finish. The last gets 30 seconds to stop the command.
The first command that names a site by number can also need a version check. Health requests already
share their polling deadline.

With the current agent, from the switch through the last check or cleanup, in minutes and seconds:

| Site | Deploy | Rollback by hand |
| --- | ---: | ---: |
| PHP | 43:49 | 22:08 after a trial, 34:25 without one |
| Rust | 26:19 | 19:25 |
| Go | 26:19 | 19:25 |

The same limits apply whether workers are running or stopped. A site has one to eight workers configured.
The restart is a single command even for Go, which signals the queue first. The job keeps the former
95 minutes available for preparation even if a PHP site needs the full protection change and way back.
Changing the health timeout changes the time the plan needs. The reserve covers the server work through
the check of the restored release. It cannot guarantee a database write or a running worker.

When a deploy is cut off, nobody knows which release is live. The job `deployments.check_live_release` then reads where `current` points and the working folder of the web process and the workers. A part that still runs another release restarts once. If that does not help, `sites.running_release` keeps the folder, the site page says it, and the job looks again every five minutes. On a PHP site only the workers count. This check does not roll back a release.

The web server stops gracefully on `SIGTERM`. `SERVER_SHUTDOWN_TIMEOUT` defaults to 20 seconds and must stay below systemd's `TimeoutStopSec`.

## Panel internals

- **Long operations** are queued jobs. Setting up a server and deploying a site are made of steps, and each step is an SSH command. When the panel stops in the middle, the run does not go on by itself. 155 minutes after its start a deploy is marked as failed. Sokmo then asks the server which release is live, and a person starts the deploy again. A server setup is marked as failed after about three hours, and then offers **Retry**.
- **Open deploy pages** check for changes every 15 seconds while idle. Deploys compares a single value for the selected sites. Each site contributes its live release, newest deploy and failed build. Overview, Deployments and Build check the latest deploy and failure for one site. Build also checks for a waiting push and the latest build. A change brings the list and steps. Overview and Deployments also load them once a minute together with the site, because its health, a setup or a removal changes without a deploy.
- **After a release goes live**, its deploy page checks every three seconds for the list of commits. Then it loads the comparison with the previous release once a minute, because each minute brings a new health check. Another deploy that goes live ends the checks, even when it puts the same release back. These pages pause their checks in a hidden tab.
- **Live output:** the job reads output as it arrives and saves it in the log of the step. The page asks for it every 2 seconds while the deploy runs.
- **Logs of sites and servers:** see [Live logs](#live-logs).
- **Secrets:** SSH keys and `.env` contents are encrypted with the panel's `APP_KEY`.
- **Reading and writing `shared/.env`:** The panel sends the read command as the site user. Exit 1 means Sokmo could not act as the site user. Upkeep continues with the next site. Tuning skips the site before a write and stops the run if it cannot put the previous address back. Password rollback keeps both passwords and retries later. Exit 2 gives no answer about the file. Exit 3 means the file is a link, which the Backups page asks you to replace with the app’s own file. Exit 4 means the read failed. A failed write can report a full disk, a read-only file system or another write in progress (exit 5). The panel uses fixed messages because the server’s output can contain secrets.
- **The `APP_KEY` of a site:** the first deploy makes it on the server, and it comes to the panel after that deploy, also when the deploy failed. Before each write of the whole `.env`, the job reads the server's key. The write then compares it once more under the lock of `shared/.env`, as a hash, and looks again when it is another one by now. A key that nobody chose to replace wins over the one in the panel, because the app may have encrypted something with it. The three loaders (PHP, Rust and Go) do not agree about every line, so one that is not certain, or two different keys, stops the write, and the text names the line. The rest is written, no job stops for it, and `sites.app_key_kept_at` makes the Environment page ask until somebody keeps or replaces it. No answer from the server means that this write does not happen. A key that the panel knows is replaced only with `replace_app_key`. That is the `sites.app_key_revision` which came with the question: a random id, another one with each change of the key, so an answer counts only for the key that the question was about. `sites.app_key_replaces` then keeps the hash of that key. A write takes it out of the row before it goes out, and puts it back only when the server says that `.env` is as it was. After an answer that got lost, or a rename that ended badly, the page asks again. The first `.env` of a setup leaves out a key that waits for its write, and after a restore of the panel no such permission is left. A read that began before the panel got something newer about the key changes nothing, and is done again. A change of the database password and the server settings read the key in the same way. When the server settings cannot tell the key before they write, that site stays as it was and the next one has its turn.

### Where a part belongs

A page grew too large when it decided things that have nothing to do with each other. So each part has its place:

| Part | Where | What it does |
|---|---|---|
| Page | `resources/js/pages/` | Chooses what stands on the page and gives each part its props |
| Tab, card or dialog | `resources/js/components/<subject>/` | One of them for each file, with the state that only it needs |
| Hook | `resources/js/hooks/`, or beside its component when nobody else uses it | One thing over time: a poll, a draft, a stream |
| Rule | `resources/js/lib/` | A plain function without React, with a table of cases as its test |
| Handler | `src/http/handlers/` | Asks who may do it, calls the action, answers |
| Loader | A function beside the handler of its page | Reads what one tab or one card shows, so that a page loads only what it needs |
| Resource | `src/http/resources/`, one module for each subject | Turns a model into what the page may see. When a list needs more than its models, a `list` or `load` beside the struct reads that for all rows in one question |
| Action | `src/actions/` | Changes something, with its locks and its transaction. A job and a handler call the same one |

The limits of `scripts/check-size.mjs` and `scripts/check-ways.mjs` are a warning, not a goal. Two parts that always change together are one part, and a
list of types or a table of rules may be long.

### New names in the database

The database keeps many short names: the status of a deploy, the kind of a backup, the reason of a failed build. An
update of the panel can fail. The version before then runs again, but the database is not put back. So the older panel
can meet a name that only the newer one knows. It cannot read that row, and a list that reads all its rows at once fails
because of one of them.

The rule: **an older panel leaves an unknown name as it is, and does nothing because of it.** It never starts, repeats,
deletes or ends something for a name that it does not know.

- **A name that is only shown** (a reason, a provider): the page opens and says that this version does not know it.
- **A status of work:** the work counts as busy, so nothing else starts beside it. A site move holds the site and both servers until it finishes or is called off, and waiting work then looks up the site’s server again.
- **A kind that chooses what to do:** that row is left out, and the other rows go on.
- **A role or a permission:** it allows nothing.

Before you add a name:

1. Look for every place that reads the column: pages, jobs, messages from GitHub, the checks of each minute and MCP. Queued jobs can hold the
   name too.
2. Look at what earlier releases do with a name that they do not know. A panel can update from any of them, and it goes
   back to the one that ran before. Make the column safe first and release that. Add the name when the releases that
   cannot read it are no longer in use, or save it only for something new that they do not have.
3. Ask "is it still open?" with "none of the names that mean it ended". A list of the open names takes an unknown one for
   finished. `finished_at IS NULL` works only where every end sets it: a step of a deploy that was skipped has none.
4. Do not save an unknown name back. Change only the columns that you mean.
5. Write a test that puts a name in the row with SQL that no version has. The page opens, and the job goes on with the
   other rows.

What an older panel should do with an unknown name. **Done** means that it does so today. The others still have to be
made safe, so a new name there needs step 2 first.

| Saved name | What an older panel does with it | Today |
|---|---|---|
| Reason of a failed build (`site_builds.problem`) | Shows the saved sentence and offers **Build again**. The next push is built | Done |
| Event of a message, and the events of a channel | Keeps it. The message is not held back | Done |
| Decision about a push (`site_pushes.decision`) | Says that a newer version saved what happened to the push. A second delivery leaves the decision alone | Done |
| Reason why a build never began (`failed_builds`) | Shows the build as failed | Done |
| Reason of a leftover database, state of a sent message | Shows **Unknown**. Leaves it for the newer panel | Done |
| Status of a deploy | Busy until `finished_at` is set. No other deploy starts beside it, and a person can stop its open build. A build that was sent ends when the server says so, and the deploy stays as it is | Done |
| Trigger of a deploy | Goes on, and names no trigger | Done |
| Status of a step of a deploy | Shows it as unknown. The step has not finished | Done |
| Where a site is built (`sites.builds_on`) | Shows **Unknown** and the waiting push. Choosing a place lets that push build now. New builds and deploys wait. Sent builds and queued deploys go on. A branch change cancels the waiting push. Other sites go on | Done |
| Status of a build (`site_builds.state`) | Busy until `finished_at` is set. Other builds on that server wait up to 2 hours after it was sent | Done |
| Kind or status of a backup | Shows **Unknown** in history. Leaves the row and file alone and never counts it as a good copy. Its site waits for `finished_at`. The server waits up to 7 hours for a sent job or 90 seconds after a claim | Done |
| Status of a copy of the panel | Shows **Unknown**. Busy until `finished_at` is set, or until 10 minutes without a sign of life, so the next nights still get a copy. Its file stays, and it never counts as a good copy | Done |
| Trigger of a backup | Goes on. It is a backup like any other, and its page names who made it | Done |
| Backup of a restore whose status, purpose or stop cause is unknown | Stays until `finished_at` is set | Done |
| Status, purpose or stop cause in the restore loop and weekly tests | Leaves the row alone. The site waits until `finished_at` is set. The server waits up to 13 hours for a sent job or 90 seconds after the last claim. Backups shows only the restores it can read | Done |
| State of a database program (`server_databases.state`) | Shows **Unknown**. Leaves the program alone and holds setup for sites that need it. Other programs go on | Done |
| Question for visitors (`visitor_answers.question`) | Shows the questions it knows. Keeps all answers on the server and in the panel. Sending any change needs an update because the server replaces all answers together | Done |
| Choice for visitors (`visitor_answers.answer`) | Shows **Unknown** for that answer and shows the other as usual. Keeps both answers and waits for an update before sending changes | Done |
| State of a database password change | Leaves it alone and keeps the next password change of that site waiting until `finished_at` is set | Done |
| Direction or state of a tuning, or the state of one of its sites | Leaves the whole run alone and keeps the next tuning of that server waiting until `finished_at` is set | Done |
| State, network or problem of a server pair | Shows **Unknown** and closes any unused firewall opening from the test, but does not test the pair or suggest it for a new site | Done |
| Step, kind or state of a Redis change | Shows **Unknown** and leaves the change alone until `finished_at` is set, while other sites wait at most 2 hours after the job was sent | Done |
| State of a PHP change or of the version it left behind | Keeps the version installed and the site busy until `finished_at` is set, while other sites wait at most 2 hours after a job was sent | Done |
| State or either role of a main domain change | Shows **Unknown** and pauses changes and health checks for that site until the change ends or 45 minutes pass since its last update | Done |
| Kind or status of a site's process | Shows **Unknown**. Leaves an unfamiliar kind alone. For a known kind, the next check or restart can replace an unfamiliar status | Done |
| Status of a site | Shows it as unknown. The health check does not change it and sends no message. A deploy goes on and leaves it too | Done |
| Setup status of a site | Busy. The site is not set up again. A deploy or a scheduled backup that waits stays queued. The weekly tests of other sites on its server wait no longer than a setup can take | Done |
| Language of a site | Says the language is unknown. Work on the site waits. SSH keys still sync so that a person who left the team loses access | Done |
| Status, web server or role of a server | Shows **Unknown**. The server is not ready. Nothing runs on it and the saved names stay as they are | Done |
| Step of the agent switch (`servers.agent_phase`) | Shows **Unknown**. Leaves the step and keys alone. An expired first setup fails and allows removal. Retry needs a newer panel. A standalone switch holds work, including database starts, maintenance and removals, for up to 185 minutes from its recorded start. Deploys use the saved login. Backups still need the agent. Site health checks and server metrics go on | Done |
| Provider of a server | Shows the saved name. Everything else works | Done |
| Kind of a channel | Shows **Unknown** and leaves it out. The other channels get the message. A person can delete it, not change or test it | Done |
| Status of a panel update | Busy until `finished_at` is set. The queues stay as they are, and no other update starts from the panel. An update over SSH still works | Done |
| Role in a team or an invitation, scope of an access token or a connected app | Shows it as unknown. Allows nothing. Nobody can give, change or remove such a role, and a person can still revoke the token or the app | Done |

### Command palette

`paletteCommands` prepares the pages, sites, servers and actions when the palette opens. As someone types,
`lib/paletteResults.ts` chooses which rows their permissions allow, ranks the matches and limits each group.
It also chooses when to ask for a site or server. `CommandPalette` shows the rows, handles the keys and runs
the chosen command.

### Live logs

The deploy, site and server logs share `LogViewer`. Beside it, `useLogFilter` picks the lines to show and
counts the ones waiting. `useLogSearch` steps through matches in those lines. `useLogTail` holds new lines
while someone reads further up, and `useLogScroll` keeps the same line in view. A link to a line opens the
rows it needs before the viewer scrolls to it.

Copy takes the selected text or, with no selection, the whole log. If the browser refuses, the viewer
asks the reader to select the text and copy it by hand.

`GET /sites/{site}/logs/stream` sends a site's log as server-sent events. It needs sokmo-agent 0.15.0; with an older agent the page reads `GET /sites/{site}/logs` every 3 seconds.

`GET /servers/{server}/logs/stream` sends a log of the server itself in the same way: `web-server`, `postgresql`, `system` or `agent`. These too need sokmo-agent 0.15.0. A request names a log, and the agent knows what to read for each name; nothing else reaches a command. What each log holds, and what is left out of it, is in the [agent’s README](../ops/README.md#logs-of-the-server).

- **One program for each log.** `services/live_logs.rs` starts `sokmo-agent journal … follow` for the first watcher and keeps the last 2,000 lines, or 2 MB, in memory. Everybody who watches the log reads from there. The program ends 10 seconds after the last watcher left.
- **Nothing stays behind on the server.** The panel keeps the program's input open and never writes to it. When the panel, its `ssh` or the connection ends, the input closes and the agent stops `journalctl`. When a machine vanishes without a word, the agent stops after 30 minutes. The panel starts it again from the last entry if somebody still watches.
- **The place in the log** is the journal's cursor, sent as the event ID. A page that comes back continues after it, from the buffer or with one short read of what it missed. A new page gets the newest 200 lines; when the buffer has fewer, one short read adds the older ones. When the entry is no longer in the journal, or more than 2,000 came after it, the page starts at the newest lines and says so.
- **Access** to a site's log is that of its page. The logs of a server are for owners and admins, who manage it. Access is checked when the stream opens and every 30 seconds after that: the session, the remembered device, the user, their team, and the site or the server. A stream lasts 30 minutes at most; then the page opens the next one.
- **Secrets** of the site are hidden in every line before it enters the buffer. In the log of a server, those of each site on it are hidden, and of each site that keeps its database there. A line that ends like the start of a secret waits up to 250 ms for the next line of the same process, so a secret in two pieces is hidden too. A value stays hidden after it was replaced or removed: the site keeps its last 400 old lines encrypted, only for this. `support/redact.rs` knows all forms of a value: with and without quotes, made of other keys, and as JSON or an address writes it.
- **A log that goes elsewhere.** The stream shows what the app writes to standard error. `actions/log_channels.rs` reads `LOG_CHANNEL`, `LOG_STACK` and `MAIL_MAILER` in the site's `.env`, with the defaults of Laravel for that language, and the Logs tab says when the log goes to a file or another service. About a channel that the app itself defines it says nothing. The size of `laravel.log` comes with `php usage`, for PHP sites only. Sokmo deletes nothing from it.
- **Limits:** 20 logs for each panel and 6 streams for each person. A slow browser costs no memory: it has only a place in the buffer. The lines it missed are counted and shown. One entry shows 2,000 lines at most.

### Sign-in and sessions

- **Sessions** end after two idle hours by default, or earlier when the password, the authenticator app or a passkey changes: that ends every other session of the account. Access tokens and connected apps are separate and keep working.
- **The names of the cookies** come from `services/cookies.rs`. Over HTTPS each begins with `__Host-`: browsers accept it only from this exact host, so no other name below the same domain can put a session of its own there. That is why `SESSION_COOKIE`, `SESSION_DOMAIN` and `SESSION_PATH` have no effect, and an `https` address always means `Secure`, also with `SESSION_SECURE_COOKIE=false`. Browsers refuse the prefix over plain HTTP, as at `http://10.0.0.5:8000`, so there the name has none. Cookies do not know ports, and two panels under one name would share them. So with plain HTTP, and with a port in the address, the name ends in a mark made of the panel's key and address.
- **Limits for sign-in** count before the password is checked: 5 a minute for an email address from one network, 20 an hour for the address from everywhere, and 60 a minute for a network. A network also has 30 failed tries a minute and 200 an hour, for all addresses together. An IPv6 network is a /64. A browser that signed in to the account before has an encrypted cookie for a year (`services/known_browsers.rs`) and counts for itself, 5 a minute and 20 an hour, so others cannot use up the tries of the owner. The cookie is no sign-in.
- **The second step** waits 10 minutes and belongs to the password and the sessions of that moment. A new password or "Sign out everywhere" ends it. A new authenticator app has 15 minutes for its first code, and its secret shows only in the browser that started the setup and confirmed a moment ago. When the confirmation is over before the setup is, the page offers to go on with the same secret after a new one.
- **Stay signed in for 30 days** is off by default. It gives this browser its own token, which starts a new session when the old one has ended. It is created only after the second factor is accepted, so a new device always goes through the full sign-in. The 30 days count from the sign-in and are never extended.
- **The token** is random and stored as a SHA-256 hash. Its cookie is encrypted, `Secure`, `HttpOnly`, `SameSite=Lax` and bound to the exact host (`__Host-`) on HTTPS. It is replaced each time it starts a session. For 60 seconds the previous one still works, for tabs that open together. An older one used after that signs the device out and adds a Diary entry.
- **Remembered devices** are listed on the Security page and can be signed out one by one, or all together. Signing out, or changing the password or a second factor, forgets them too. Someone who is in no team any more is not let back in by a device.
- **Sensitive actions** ask for the password, an authenticator code or a passkey again if the last confirmation is older than 15 minutes: showing or saving environment values, showing or changing the database password, keeping backups for a shorter time, deleting a backup, switching to a restored database or removing one, downloading a backup key, an app key or the recovery file, adding SSH keys, changing two-factor sign-in or passkeys, creating a token or connecting an app, saving or removing the DigitalOcean token, creating a droplet, inviting someone, changing a member's role or removing them, and deleting a site or server. The `require_confirmation` middleware in `src/routes/web.rs` answers `423` until then; the panel asks once and sends the same request again. A session started by a remembered device does not count as a confirmation.

- **A lost password or second factor** is repaired from the panel's server: `sokmo-rescue` runs `sokmo:rescue` as the panel's user and prints a link ([how to use it](lost-sign-in.md)). `account_rescues` holds one row for each account: a hash of the secret, 15 minutes, and the password and sessions it was made for, so any change of those ends it. Saving the password locks the person and then the row, so one link sets one password. The email goes out after that and never stops it.

### Teams and invitations

- **Roles** are read from the membership on every request, in the panel, over MCP and for connected apps. Owners manage everyone. Admins manage deployers and viewers. A team always has an owner: every change of members first locks the team, so two requests at the same time take turns.
- **An invitation** is for one email address and one role, works once and ends after 7 days. Only a hash of its token is stored. The token sits after the `#` in the link, which browsers do not send, and never goes to the logs or the Diary. The link shows once to the person who invites, and goes out by email when the panel has a mail server. When someone joins, Sokmo checks again that the inviter may still give that role.
- **A new account for an invitation** needs a six-digit code from an email to the invited address, when the panel has a mail server. The person who invites also has the link, so the link alone does not show who opens it. The code works for 10 minutes and five tries, and ten codes a day go to one address for one team. Until the code is right nothing is stored but an encrypted value in the session of that browser, and the page is the same whether the address has an account or not. An address with an account signs in instead. When nobody had proved the address of that account, the person may also start over: it gets the new name and password, stays in its teams, and loses its sessions, keys, tokens and second factor, in one transaction with joining. Without a mail server the account is made at once, and its address counts as not proved.
- **Leaving or being removed** ends the membership, access tokens, connected apps, SSH access to the team's sites and invitations sent, all in one transaction. A job then updates each server. The panel saves a confirmation or error only while the site is still on the server it asked. Until a server confirms, the Team page names its sites. SSH keys on the root account of a server stay; remove those on the server.
- **Deleting an SSH key**, or taking it off one site, works the same way: the grants, the new version of each site's list and the Diary are one transaction, and a job per site updates the servers. A site whose server missed it stays behind its version, and the upkeep of the server sends the list.
- **Someone in no team** can only create a team, open an invitation or sign out.
