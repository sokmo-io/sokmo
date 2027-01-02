# The commands of the agent

`sokmo-agent` runs as root on every server. This page lists each command it knows: who calls it, what it may change, what it checks on the server, and what happens when it is sent twice. [Architecture](architecture.md#server-access) explains the parts around it.

A test in `crates/sokmo-agent/src/command_table.rs` compares this page with the code. It fails when a command, an operation or a kind of job is missing here, and when one here is gone from the code.

## Who can reach it

- **The panel** signs in over SSH as `sokmo`, with a key of its own for each server. That user may run `/usr/sbin/sokmo-agent` as root through sudo, and nothing else as root. sudo passes on no environment.
- **The server itself** calls some commands: systemd units and timers, the hook of apt, the package after installation and before removal, and the setup script.
- **An administrator** with root can run all of them by hand.

The agent does not know which of these called. "Called by" says who does it in our code. It is not a check, except where "Checks first" says so.

## Before any command

- **Root.** The commands of the panel and of the units stop when they do not run as root. They drop every environment variable, set a fixed `PATH` and work from `/`. `build fetch` and `build unpack` are the other way round: they run inside a build, and refuse to run as root. So do `redis mend`, which runs before a Redis starts, and `job pack`, which runs in a job that sends a release.
- **Size.** It reads its input up to a limit and refuses more: 64 KiB, but 1 MiB for `job start`, `build start` and `visitors apply`, and 256 KiB for `site remove` and `db remote`. `journal … follow` and `log … follow` read no input: it stays open for as long as somebody watches.
- **Form.** Requests are JSON on standard input, except for four commands. `site pg-ca` and `site database-ca` read the certificate itself, `site command` reads the text of the command, and both forms of `build fetch` read one line with an address, at most 8 KiB. An unknown field is refused, and so is input for a command that takes none.
- **Owner.** `--owner <public ID>` can stand before `unit`, `site owner`, `site remove`, `site prepare`, `site sleep`, `site wake`, `site keys`, `site release`, `site try`, `site command`, `site pg-ca`, `site database-ca`, `db create`, `db login`, `db failures`, `protection apply` and `redis status`. When the number belongs to another site, the command changes nothing and says "The server has another site under this number". Before any other command it is refused. The panel sends it to every agent from 0.17.0 on.
- **Role.** On a database server, the commands for sites are refused. `db remote` works only there.

**Locks.** A command that changes sites or databases holds `/run/sokmo-agent.lock` and `/run/sokmo-configure.lock`, so two of them never run at once: the second waits. A command that changes the units of a site first takes `/run/sokmo-site-<id>.lock`. Jobs have locks of their own, so a deploy does not wait for them. The tables say where a command lets go of a lock early or has another one.

**A registered site.** Where the tables say this, the agent checks that the site is in its registry and is not being removed, that its account has the recorded UID, a home and groups as expected, and that its files are the ones Sokmo wrote.

**Send twice** means: the same command with the same input once more, after the first one ended.

## When a site record cannot be read

The agent keeps each site in `/var/lib/sokmo/sites/<id>.json`. How visitors arrive can be in
`<id>.arrival` and the owner for Horizon in `<id>.horizon`. When a file is damaged or the server
denies a read, the error names the site and the file to check, and whether its contents, its owner and
mode, or the read itself is the problem. The agent leaves the file in place.
A file that disappeared during a scan is absent. A missing arrival file normally means visitors
come straight to the server. A damaged one cannot tell us that.

A change to a site needs its own full record and settings. For work that checks other sites, a
**registration** below means the site specification, system user and numeric user ID in the main
file. The agent checks the number against the filename and the account against the specification.
It can read these even if the saved copies of installed files or the separate visitor setting are
damaged. It still refuses a specification it cannot validate.

For a build, `db create` or `db login`, the agent reads the whole record of the named site. From
the others it checks only the site number, owner, account and numeric user ID, database name, slug,
port and all hostnames, including redirects and the matching www name. A broken worker setting on
another site can wait, but a misspelt or unknown setting name cannot: it might be the database name. If a name or port might be taken, the command stops before making a change.

The answers to `php status` and `updates status` can include `record_errors`, a list of messages
naming the sites and files to check. The same field comes in a separate JSON line after the
`name|bytes` lines of `db sizes`, even when there are no sizes to give. Older panels ignore it.
The field is absent when every record was readable. A warning can still come with a result for
that site when its registration gives all the information the report needs.

| Work | What the agent needs from other sites and what happens when a file cannot be read |
|---|---|
| Services, journal, owner, removal status, diagnosis, health, deploy commands and database certificates | These use the site's existing account, files, ports and sockets. They can continue without another site's record. PHP also needs a memory budget, described below. |
| Setup and changes to one site's web server file, including how visitors arrive | Every registration must be readable. The agent checks owners, users, database and login names, ports, domains, aliases, redirects and the matching www name. The site slug also names its folder, services and sockets. Joining a shared account needs the original site's full record to check its files and preserve its keys. |
| Firewall and local database sign-in | Setup and removal rebuild the rules from all user IDs and ports, and the user, database and owner for each mapping. An unknown registration stops the change before either list is rewritten. |
| Keys and database tunnels | Every registration must identify the sites sharing the account. The agent combines their saved keys and allowed destinations. It refuses to replace the list if it cannot tell whose keys to keep. |
| Removal | The same checks protect shared accounts, folders, database logins, keys and rules. Before stopping services the agent checks any site that must still answer visitors without a site. If that record is damaged or that site is being removed, removal waits. |
| Visitors without a site | Only the sites chosen to answer need full records. If one cannot be read the shared page stays as it was. A change to an unrelated site needs neither page. |
| Protection | Changing the rules needs all registrations for the shared settings and keys. When a site's checks are uncertain, the shared rules keep all the limits it might need. Updating the server's Cloudflare list still needs every full record. |
| PHP settings, pools and deploys | A change or trial reads its own site. The memory budget leaves room for a pool when nobody can tell whether a site has PHP. Pool updates and repairs continue for readable sites, report the damaged ones and leave unfinished pool updates for the next count. A change that was cut off counts as put back unless a site with an unfinished change cannot be read or repaired. The two commands that let PHP start and finish reading uploads need only the main file and never save the record. |
| Redis | Status, changes and recovery use the site's own record and socket. Memory limits come from the separate `.redis` files. An unreadable limit still stops a calculation that needs the total. |
| Counts and reports | Usage and protection count the sites they can read. Usage keeps earlier numbers for unreadable entries. Asking for one site's refused requests requires its record. Security checks leave site files, keys and certificates unknown if the list fails and continue the independent checks. |
| Databases and backups | Status, queue and failures read the named site. Creating a database or changing a login checks the names above. A new login cannot take a reserved account or database name. The size list leaves out unknown databases. A missing size never means zero. Backups, restores and copies check ownership in the database itself and do not scan site records. |
| Builds and kept packages | The build checks the site and its PHP version, and checks the build account against every user and database. Cleanup cannot declare a site gone from an incomplete list. |
| PHP inventory and extensions | Status can use a registration without the saved files or visitor setting. It stops if a registration is missing from the count. Otherwise the panel could offer to remove a version in use or assume default settings and no extensions. The extension timer needs every full record. During removal the agent reports damaged records and continues with the other sites. |
| Updates | Status reports old files for known sites and services. If a registration is unreadable and a running site with old files cannot be identified, status stops. Leaving it out could make the server look up to date. A restart still needs every record for its final count and may already have run before its report fails. |
| Checks after updates and restarts | The agent checks the readable sites and counts the others as `unchecked`. It remembers which ones answered before. For up to an hour a later check can finish the comparison. A site with no earlier answer stays unknown for that change. A file whose name is not a site number belongs to no site and stops the check. |
| Configuration and tuning | After an update of the agent, the firewall and the database sign-in need every registration. Without one of them the setup of the server stays unfinished, and the panel waits with restarts, keys and removals there. Sharing memory with a new database program needs the same. The later steps for protection, keys, web server files and visitor pages need every full record. If one is damaged they are left out for all sites, and the report of the server names the file. |

## State of the server

| Command | Called by | Changes | Checks first | Send twice |
|---|---|---|---|---|
| `version` | Panel | Nothing, it reads | No input. No lock | Safe |
| `tuning status` | Panel | Nothing, it reads | No input. No lock | Safe |
| `retirement` | Panel, while it enrols a server | Nothing, it reads whether the old root key is gone | No input | Safe |
| `security look <since> [certificates]` | Panel | Nothing, it reads facts for the [security checks](security-checks.md) | A time. No lock | Safe |
| `certificates why` | Panel | Nothing, it reads why a domain has no certificate | At most 50 names, each a valid domain. No lock | Safe |
| `log <name> <lines> json` | Panel | Nothing, it reads the journal | One of six fixed names: `web-server`, `system`, `agent`, `postgresql`, `mysql`, `mariadb`. No lock | Safe |
| `log <name> <lines> follow [<cursor>]` | Panel | Nothing, it reads until the panel goes, at most 30 minutes | The same, and the form of the cursor. No lock | Safe, a second reader |
| `reboot-window on`, `reboot-window off` | Panel | The apt setting for restarts at night. Turning it off first cancels the reboot that updates planned for the next 03:30 server time | That nobody holds apt’s `daily_lock`, and the planned reboot is not one that a person typed. That no other apt rule wins, otherwise the old file comes back | Safe. When already off, leaves all plans alone |
| `configure` | The package after each installation, the setup script, panel | SSH policy, sudoers, apt source and pin, firewall guard, timers, tuning, and the files of every site | sudoers with `visudo`, SSH settings with `sshd`, and the files of each site. Holds only the configure lock | Safe. It writes what differs and finishes interrupted loads |
| `update` | Panel | Upgrades `sokmo-agent` from apt.sokmo.io. When that fails, it [repairs unfinished packages](architecture.md#jobs-on-a-server) and tries once more. The package runs `configure` | The repair refuses removals. The upgrade keeps apt's signature check. No lock of the agent | Safe. A finished repair leaves nothing to do when the agent is current |

Before changing the memory limit for all sites, the agent writes `/var/lib/sokmo/systemd-loading`.
It removes the mark once systemd has read the unit files. This does not restart any site. If the mark
cannot be removed, the agent logs the error and continues. The next run reloads the unit files again.
The agent restarts journald only when its settings change or `/var/lib/sokmo/journald-loading` is
still there. Each agent timer has a separate mark so it can pick up its own schedule after an interruption.

If a load fails or the agent stops, the next `configure` checks the files against its own settings and
retries the marked work even when the files match. The marks survive an agent update. Older agents can
finish a systemd reload they recognise and leave unfamiliar marks alone. If a journald or timer mark cannot
be removed, `tuning status` names it. Check permissions on `/var/lib/sokmo` before the next run or the
agent will repeat the work. If systemd refuses to enable the test port timer, its files stay in place
for the next attempt.

## Sites

The agent reads each site, unit or journal command once. Before taking locks it reads standard input,
even when the command expects it to be empty. Following a journal leaves the input open.
The [command tests](../crates/sokmo-agent/src/command_tests.rs) list the locks in order, the input
limit and when the agent checks the file PHP uses to screen uploads.

A release task or a custom command gives up all three locks before it runs. A trial and a change
to a unit keep the site's lock and let the other sites go ahead. `site apply` and `site remove` do so
while the workers stop, and a removal then takes the two main locks again. Checking whether a unit is active
takes only the two main locks and releases them before asking for its state.

| Command | Called by | Changes | Checks first | Send twice |
|---|---|---|---|---|
| `site apply` | Panel | Account, registry, units, PHP pool, web server file, role in PostgreSQL. Reloads the web server. On an awake site it restarts running units and starts the app when there is a release | The owner. Every setting. Slug, port, domains, user and database against the other sites. That the web server and the PHP version are the ones here. That files in the way are from Sokmo. The web server's own check. When the files or the web server fail, the old files come back. When only the restart of the app fails at the end, the new ones stay and the command fails | Same result, but units that run restart again |
| `site diagnose <id> [--since <time> [--trial]]` | Panel | Nothing, it reads | A registered site. `--trial` only after `--since`. No lock | Safe |
| `site look <id> <path> <since>` | Panel | Nothing. It asks the app for the page and tries its database login. A PHP site that sleeps stays asleep | The path, the site and its account, not its files. No lock | Safe |
| `site answer <id> <path>` | Panel, after a deploy or a change restarted the app | Nothing itself. The question can start idle PHP only while its socket listens | The same as `site look` | Safe |
| `site removal <id>` | Panel, after a failed deletion, from 0.21.0 | Nothing. Under the lock it reads the removal marker, and whether the site is still registered | `--owner` is required | Safe |
| `site owner <id>` | Panel, before a removal | Nothing, it only compares | `--owner` is required | Safe |
| `site keys <id>` | Panel | The root-owned key file of the account, its shell and its SSH rule. When a key or a right goes from the account, it ends its sessions and removes its crontab. A key that another site of the same account still has stays | A registered site. The version of the list, at most 50 keys and the form of each | Safe. A list older than the one here is left out without an error |
| `site pg-ca <id>`, `site database-ca <id>` | Panel | The certificate authority of the database in the site's `shared` folder, written as the site's user | A registered site. One certificate of at most 8 KiB that is an authority | Safe |
| `site release <id> <folder> <task>` | Panel, in a deploy | What the task does, as the site's user in its sandbox | A registered PHP site. A task from a fixed list. The name of the folder. That no other task of the site runs. The main locks go before it runs | Runs again. A migration that ran has nothing left to do |
| `site command <id> <folder>` | Panel, in a deploy | What the command does that somebody wrote for the site, as the site's user in its sandbox, for at most 10 minutes | The same, and the form of the text | **Not safe by itself.** It runs again, and only its author knows what that does |
| `site try <id> <folder> <path>` | Panel, in a deploy | Starts a second PHP beside the live one, asks it for a page and ends it. When that went well, asks the live PHP for the same page of this release and lets it compile the files that visitors use now, so that it is ready before the switch. Reloads the live PHP when it knew the folder from before, and fails when it cannot | A registered PHP site, the folder, the path and the free memory. Keeps the lock of the site | Safe, a new trial |
| `site prepare <id>` | Nobody yet, from 0.24.0 | Creates the site asleep, with the same request as `site apply`. Makes and reloads the same, but enables and starts nothing of the site | The same as `site apply`, and that the request is for this number and owner. Refuses a site that is awake, and one from before the agent, before it changes anything | Safe. Finishes a run that was cut off, and the site stays asleep |
| `site sleep <id>` | By hand, from 0.24.0 | Disables this site at boot, then stops it. Keeps its data and Redis | A registered site with a scheduler timer. No PHP change, release task or custom command in progress. The server has finished its switch to the agent. Empty input | Safe. Finishes an interrupted stop |
| `site wake <id>` | By hand, from 0.24.0 | Enables the units in the latest settings. Starts the timer and any hold socket, and starts the app and workers if a release is live | The same, and setup must be complete | Safe. Does nothing if already awake. After an interrupted wake or sleep it refuses until `site sleep` has finished |
| `site remove <id> [--drop-database]` | Panel | Units, web server file, keys, protection, Redis and folder of the site, and the account of its last site. Closes a database on this server. `--drop-database` deletes it with its copies. For a database on another server the panel sends `revoke` there | A registered site, but files may be missing. With the option, the list of copies that a person agreed to, before anything stops and again before the delete. Another copy ends it | Safe. It goes on where it was cut off. Without the site it changes nothing and ends well. Only when a removal was cut off after the record went, and its marker does not say that the database went too, `--drop-database` is refused |
| `site remove <id> --asleep [--drop-database]` | Nobody yet, from 0.24.0 | The same as `site remove`, only for a sleeping site | The same checks. Refuses an awake site before anything stops or changes, and one with a unit that still runs or is enabled | Safe. Repeat after a cut. A site already gone is a success, but not with `--drop-database` |

### Prepare a site on another server

`site prepare <id>` is for a move. It makes a second installation of a site that still runs on its old
server. The account, folders, units and web server file are the ones of `site apply`. It does not make the
role in PostgreSQL. It checks that the name is free, and `db create` makes the role and the database later.
The record says `"asleep": true` from its first save, before the first unit file is there. So nothing of
the site is enabled or started at any moment, and a reboot, an agent update or a later `site apply` keep
it asleep. `site wake` starts it. The command writes no `.env` and brings no release and no database.

There is one exception: the job `set_redis` does not ask whether the site sleeps. It enables and starts the
Redis of the site, and nothing else of it.

During a move the site has the same number and owner on both servers, so `--owner` cannot tell them
apart. On a server where the site is awake, the agent says "This site is already here and awake, so
nothing was changed." A setup that was cut off after it saved the record counts as awake too.

If it was cut off, send the same request again. The web server loads the site's file as in a setup. Caddy
then orders certificates at once, which fails while the names still lead to the old server. The other PHP
sites of the server share the memory anew, as they do for every new PHP site.

To take away the second installation, use `site remove <id> --asleep`. Add `--drop-database` and send
the agreed list of copies to delete the database too. An interrupted wake or sleep can leave units
running or enabled while the record says asleep. Before a removal has begun, the agent refuses then, and
`site sleep <id>` must finish first. A removal that has begun goes on.

Before the agent takes away the record, it writes `asleep:<owner>` in the removal marker, or
`asleep-dropped:<owner>` when the database went too. It keeps that until it has refreshed protection for
the other sites. If the record is gone, only that marker lets `--asleep` finish the work. A setup cut off
before its first record says nothing about sleep, so the agent refuses. It refuses a marker from an
ordinary removal too, and says to run `site remove <id>` again. It also refuses while `/var/lib/sokmo/imports` still has a line for the number, because the site
can then run here without a record. After a cut in `site prepare`, send the same request again and then
remove the site.

`--drop-database` can come later than the removal. While the record is there, the agent deletes the
database then, with the copies agreed to. Once the record is gone, nothing knows the name of the database.
Unless the marker says that it went too, the agent refuses and the database may still be there. Repeat
without `--drop-database` to finish, then check the databases. An ordinary `site remove` does the same
when its marker is still there, and writes `dropped:<owner>` after it deleted the database. Without a
marker and a record it ends well, as before, and says nothing about a database.

Otherwise success with `--drop-database` means that no database of this site is on this server. It says
nothing about a database on another server. The panel sends `revoke` there.

When a setup was cut off before its first record, an ordinary `site remove` writes its marker before it
makes that record. So no setup can take the half made site for an awake one.

### While a site is asleep

Both commands take the site's lock first and check `--owner` when given. Success has no output.
The panel does not send either command yet.

Sleep saves `"asleep": true` in the site's record, then disables all its installed boot units in one
`systemctl disable` call. Until that call finishes, a reboot can still start the site. After it finishes,
a reboot keeps the site asleep even if workers were still running when the server lost power.

The agent stops the timer, the scheduler and its background tasks, trials, the PHP or hold socket, the
web service and workers including Horizon. Other sites do not wait for this, unless the app can still
listen on a port that it has given up.
It keeps the files, environment, database, logins, certificates and backups. Redis keeps running.

If sleep was interrupted, run `site sleep <id>` again to finish stopping the site. Setup and agent
updates keep the units disabled at boot. Setup refuses until the site has stopped completely, because its
app would still listen on the old port, and so does wake. After that, setup can change settings and PHP
repair can put files back. Commands to start, restart, reload or refresh units, including the restart
after an environment change, refuse with "Wake this sleeping site first." So do release trials and
requests to change PHP. Status and stop still work.

From 0.24.0 a sleeping PHP site can run three release tasks, `check`, `optimize` and `link`. The database
comes from a backup, so the agent still refuses `migrate`. For that, `interrupt`, any unknown task and
every command that somebody wrote, it says "Wake this sleeping site first." It starts no unit of the site.
While the site sleeps, `optimize` and `link` fail when `current` has no release or when `shared/.env` is
missing. For an awake site, `current` without a release still ends well with a message.

Sleep refuses while a deploy of an awake PHP site or a custom command runs, and for up to two minutes
after it. For a site that already sleeps, it refuses only while one of its three release tasks runs, because
finishing the stop would end that task. `site remove <id> --asleep` ends a running task.
The migration of a site without PHP runs outside the agent. Sleep does not see or stop it, and a deploy
of a sleeping site without PHP still migrates before its restart is refused. Do not deploy such a site
around its sleep.

If setup was interrupted, set the site up again before waking it. Wake enables the units before it
clears the sleeping flag, so a reboot during wake can start the site. If wake was interrupted, run `site sleep <id>` and then
`site wake <id>` again.
If wake fails while the record still says asleep, the agent releases both shared locks before it tries
to stop the units again.

A record without the field is awake. Agent 0.23.0 refuses a record with the field, so it cannot wake
the site. On a downgrade this can also block work that reads all records. Use an agent that knows how
to wake the site.

Neither command changes the web server. Requests that need the app normally get 502. Caddy can retry
for 10 seconds for PHP and 30 seconds for an HTTP app. Nginx has no listening hold socket to wait on.
Redirects and static files served directly by the web server can still work. There is no maintenance
page yet. Pitu is not a web server choice in this version.

## Units and journals of a site

| Command | Called by | Changes | Checks first | Send twice |
|---|---|---|---|---|
| `unit <id> start <part>` | Panel, in a deploy | Starts units of the site. A part is `web`, `workers` or `all` | A registered site. Unit names come from the registry. The main locks go while systemd works | Safe, no change |
| `unit <id> stop <part>` | Our tests on a server. The panel does not send it | Stops them. With `web` or `all` also the socket of a PHP site | The same | Safe, no change |
| `unit <id> restart <part>` | Panel | Restarts them. `environment` is all that reads `.env`: PHP then only reloads its web part | The same | Restarts again. A worker first finishes its job |
| `unit <id> reload <part>` | Panel, in a deploy | Reloads PHP. The only part is `web`, of a PHP site | The same | Reloads again. Requests go on |
| `unit <id> refresh <part>` | Panel, at the end of a deploy | Reloads PHP when it has to, and says why. Otherwise PHP goes on, and it says that. The only part is `web`, of a PHP site | Whether PHP had the live release before its visitors, whether it started again since, its settings and files, and how full its OPcache is. In doubt it reloads | Safe. The second one can reload where the first did not |
| `unit <id> is-active <part>` | Panel | Nothing, it reads | A registered site | Safe |
| `journal <id> <kind> <lines> [json [<cursor>]]` | Panel | Nothing, it reads. A kind is `web`, `worker` or `scheduler` | A registered site. Only lines of its UID and units, and none from before the site when the agent knows when it began. At most 2000 lines. The form of the cursor | Safe |
| `journal <id> <kind> <lines> follow [<cursor>]` | Panel | Nothing, it reads until the panel goes, at most 30 minutes | The same. The locks go before it waits | Safe, a second reader |

## Web server and protection

| Command | Called by | Changes | Checks first | Send twice |
|---|---|---|---|---|
| `visitors apply` | Panel | What visitors without a site get, in the web server's file, the pages and `visitors.json` | Checks that a chosen site is here and stays. The web server checks its files, then the agent visits like a stranger and saves `visitors.json`. If a check or the save fails, the old files come back and the web server reloads them if it loaded the new ones | Safe. No reload when nothing differs, unless an earlier change was cut off |
| `cloudflare apply` | Panel | The list of Cloudflare's networks for the web server, and the limits that use it | That the new list fits the one that is here. The web server's own check | Safe. No reload when nothing differs |
| `protection apply <id>` | Panel | The [protection](protection.md) of one site: its settings, its files and the shared file | The settings, the site and its files. That the site is not being removed, and that no other command of it runs. The web server's own check. After a failure the old settings come back | Safe |
| `protection sums <since>` | Panel | Counts first: moves new lines of the log of refused requests into the rows of each site. Then it answers | A time. A lock of its own | Safe. A line counts once |
| `protection seen <id>` | Panel | The same count, then it answers for one site | A site in the registry. A lock of its own | Safe |

## Databases of sites

| Command | Called by | Changes | Checks first | Send twice |
|---|---|---|---|---|
| `db create <id>` | Panel | Makes the role and the database of the site, or sets another password | A registered site. The ownership mark of a role or database that exists. That the program is the one the site has | Safe with the same password. Another password takes the place of the old one |
| `db login <id> add` | Panel | A login for a person or a tool, in PostgreSQL only | A registered site and its mark. The name, the password, and how many logins the site has | **Refused.** The name exists already, and the login stays as it is |
| `db login <id> remove` | Panel | Takes the rights of that login from the site's database and its copies, then drops it | A registered site, and the mark on the login | Safe. Nothing is left to do |
| `db status <id>` | Panel | Nothing, it reads. MySQL and MariaDB only | A site in the registry, and its mark before and after. No lock | Safe |
| `db queue <id>` | Panel | Nothing, it reads. MySQL and MariaDB only | The same | Safe |
| `db failures <id>` | Panel | Nothing, it reads the failed jobs. MySQL and MariaDB only | The same, and `--owner` is required | Safe |
| `db copies` | Panel | Nothing, it lists the databases beside the one of a site and its enabled personal PostgreSQL logins | The owner in the mark of the database. No lock | Safe |
| `db sizes` | Panel | Nothing, it reads the sizes in MySQL and MariaDB | No input. Only names in the registry. No lock | Safe |
| `db remote` | Panel | See [Operations of `db remote`](#operations-of-db-remote) | That this is a database server | See there |
| `db expire` | `sokmo-openings.timer`, every minute | Closes test ports whose time is over. Stops its timer when none is left | That this is a database server. Keeps a rule that a site needs | Safe |

### Operations of `db remote`

The JSON on standard input names one operation. Those for a site compare its name, owner and program with the grant that the agent keeps.

When only closed grants of other sites reserve a name, the agent asks the database program whether the
database and its login are both gone. If the new site uses a different program, both must confirm the
name is free. A locked login still counts, on any host in MySQL and MariaDB. A removal that keeps the database
leaves one, so dropping only the database by hand does not free the name. PostgreSQL restore copies
and personal logins of the old site count too. If anything remains or the answer is unclear, the agent
refuses the name and leaves the list alone. Once all checks pass, it replaces the closed grants with
the new pending grant in one write under the same lock, before creating the database.

When `grant` fails, the panel keeps the name if the database is there or the server cannot tell whether it was
made. The agent uses the same words as in 0.15.0, “The database is there, but the server could not open it”.
If a statement fails, the agent checks whether the database exists. If the connection breaks or the time runs
out, creation can still be in progress. Two answers never carry those words: the name belongs to someone else, or
the database program is not running. In the second case the panel keeps the name when an earlier try can have made
the database. A failed grant never deletes the database.

| Operation | Called by | Changes | Checks first | Send twice |
|---|---|---|---|---|
| `sizes` | Panel | Nothing, it reads | Only databases with an active grant | Safe |
| `grant` | Panel | The grant list, role, database and password, the listener, and the firewall for one address of an app server | Both addresses. That ufw is on. That the name is free or has the mark of this site. A closed grant of another site needs the checks above. That no other way in is active for it | Safe with the same password. Another one takes its place. Another address is refused until `revoke` |
| `certificate` | Panel | Renews the certificate of the listener when needed, and prints the authority | An active grant over a public address | Safe |
| `revoke` | Panel | Closes the way in and the login. With `drop_database` it deletes the database and its copies | The mark. For a delete, the list of copies that a person agreed to, before anything closes | Safe. Without a grant it changes nothing and ends well |
| `open` | Panel | Opens the port of a database program for one address, for 10 minutes. The program may restart when nobody uses it | Both addresses, that this server has its own one, that ufw is on, and that the program is here | Safe. The 10 minutes begin again |
| `close` | Panel | Closes that port | Keeps the rule when a site comes the same way | Safe, no change |
| `prove` | Panel | Opens one port for one private address, hands over a word there, and closes it. Waits up to 20 seconds. When it is cut off, `db expire` closes the port after 10 minutes | Two private addresses, a port from a fixed range, a word of 32 letters and digits, and that ufw is on | It waits again, and fails when nobody fetches the word |
| `status` | Panel | Nothing that stays. PostgreSQL gets a login with the rights of the site for the time of the question, valid for one minute. MySQL and MariaDB are read as root, but for the tables of the app | An active grant, before and after. No lock | Safe |
| `failures` | Panel | The same, for the failed jobs | The same | Safe |
| `add_login` | Panel | A login for a person or a tool, in PostgreSQL only, and its line in `pg_hba.conf` | An active grant, and the same as `db login <id> add`. When the line fails, the login goes again | **Refused.** The name exists already, and the login stays as it is |
| `remove_login` | Panel | Removes that login and its line | A grant, and the mark on the login | Safe. When the first one was cut off, a line without a login can stay until the next change |

## Database programs

From agent 0.22.0, the PostgreSQL entry of `database status` can include `panel_memory_bytes`.
It adds the anonymous and shared memory of `sokmo-web`, `sokmo-worker`, `sokmo-maintenance` and
`sokmo-background`. The panel shows this part of the memory already kept for Ubuntu and sites
separately. Free memory stays the same. Without all four readings, or with an older agent,
the amount is unknown and the chart stays as it was.

| Command | Called by | Changes | Checks first | Send twice |
|---|---|---|---|---|
| `database status` | Panel | Nothing, it reads | No input. No lock | Safe |
| `database exists` | Panel, from 0.21.0 | Nothing. It asks whether one database name is in use, even after the site and its login are gone | The program and the name. No lock | Safe |
| `database answers` | Panel, every minute | Nothing. If a connection check fails, a failed or stopped systemd unit still counts as down. Otherwise the agent reports the failed check separately | No input. Never waits for a lock | Safe |
| `database start <program>` | Panel | Starts a stopped program. Restarts a running one that does not answer. Retries connection checks for up to 45 seconds | The program is installed. Holds the locks for sites | Nothing while it answers. **Refused** if it is running and the check itself fails |
| `database restart <program>` | Panel | Restarts it. That ends the connections of every app | That a restart is pending, that it runs replaced files, or that MySQL or MariaDB is down. Its settings, and for PostgreSQL its certificate. Holds the locks for sites | **Refused** once nothing is pending: "No … restart pending" |
| `postgres restart` | Panel | The same for PostgreSQL | The same | **Refused** once nothing is pending |
| `database listen` | The unit of MySQL or MariaDB, before each start | The file with the addresses where the program listens | Only addresses that the server has. No lock | Safe |

## Redis of a site

The jobs [`set_redis` and `remove_redis`](#kinds-of-jobs) change it. [Redis of a site](architecture.md#redis-of-a-site) explains it.

| Command | Called by | Changes | Checks first | Send twice |
|---|---|---|---|---|
| `redis status <id>` | Panel, for the page and before the queue moves | Nothing, it asks the Redis of the site what it holds, and counts the jobs of each queue for at most two seconds. After a removal that was cut off it says `removing`, with the limit that still counts. For a site with Horizon it says what runs. With a question on its input (`cache_database`, `horizon_prefix`) it also counts the other keys, for at most a second, and never names them | That the site is in the registry. That its user owns the socket. No lock | Safe |
| `redis mend` | `<site>-redis.service`, before each start, as the user of the site | Takes zeros off the end of the file that Redis adds to, the last one of its list. A lost power leaves them there, and Valkey does not start with them | That it does not run as root. Only the zeros at the end, which are never data. No lock | Safe. Nothing when there are none |
| `redis raise` | `sokmo-redis-refresh.service`, which `updates look` starts once a day on Ubuntu 24.04 | The packages `valkey-server` and `valkey-tools`, from Ubuntu only | That Sokmo installed them, and that apt would change nothing else | Safe. Nothing when they are the newest |

## Updates and PHP

| Command | Called by | Changes | Checks first | Send twice |
|---|---|---|---|---|
| `updates status` | Panel | Counts what waits again when packages changed, and saves the number. Reports the planned restart or that none is planned. Installs nothing | No input. Keeps the old number while a look is at work. Leaves out the restart plan if unreadable | Safe |
| `updates look` | `sokmo-updates.timer`, every 3 hours, and `configure` | Reads every package source, renews keys of sources that Sokmo set up, saves the result, and reloads PHP sites that an earlier refresh left. Once a day it starts `redis raise` where it is due. Removes packed releases that no deploy took for 24 hours | Waits for apt's daily work. A lock of its own | Safe |
| `updates refresh` | The hook of apt, after each run of dpkg | Reloads PHP sites, and restarts PHP workers and the Redis of sites, that use replaced files or started while packages were installed. Counts what waits | Waits until dpkg is done. A lock of its own | Safe. Only what can still use old files moves |
| `updates check` | `sokmo-changes.timer`, every 15 minutes | Saves what changed on the server since the last calm state | Waits until dpkg is done. A lock of its own | Safe |
| `updates restart` | Panel | Like `updates refresh`, and also restarts services with replaced files. Never a database program. From 0.22.0 a successful answer includes `php_sites_starting`, the number of PHP sites left for a later reload | Refused while dpkg works, or while a refresh holds the lock for more than 20 seconds | Safe. Only what can still use old files moves |
| `php status` | Panel | Nothing, it reads | No input. No lock | Safe |
| `php usage` | Panel | The same count as `php count`, then it answers | A lock of its own | Safe. A request counts once |
| `php count` | `sokmo-php-usage.timer`, every 5 minutes | Counts requests and refused requests, empties those logs, and gives PHP sites their share of the memory when one had to wait | Locks of its own. Leaves out a site that is busy | Safe |
| `php terminal <version>` | Panel | Which PHP the word `php` means outside the folders of sites | That the version is installed. Refused while a PHP version is removed | Safe |
| `php ready <id>` | The PHP unit of a site, before each start and reload | Puts back the file that checks uploads, or takes its name out of the pool | Compares the file with the record. No lock. Says with code 65 that PHP must not reload | Safe |
| `php keep <id>` | The PHP unit of a site, after it ended | Saves what the check of uploads found | A lock of its own, for which it waits a short time | Safe. A line counts once |
| `php repair` | `sokmo-php-repair.service`, at the start of the server | Puts back a site whose change of PHP was cut off | Only sites with a mark of a change or a trial. Takes the locks of each | Safe. Nothing without a mark |
| `php extensions` | `sokmo-php-extensions.timer`, every minute | Ends Xdebug and PCOV in time, and removes extension packages that the agent installed and no site uses | Skips a site that is busy, and ends when a job works with packages | Safe |
| `php extensions end` | The package before removal, including a purge | Ends Xdebug and PCOV early on each site. Keeps other extensions and all packages | A registered site. Names the sites that are busy. Waits for no lock and for no restart | Safe. Skips sites without temporary extensions |
| `php refresh` | The hook of apt from agents before 0.13.0 | The same as `updates refresh` | The same | Safe |
| `worker ended <unit> <code> <status>` | The worker unit of a site, after it ended | Lets systemd forget a failure when the worker ended on purpose | That the name is one of a queue worker. No lock | Safe |

## Jobs and builds

A job runs in a systemd unit of its own and goes on without the panel. [Jobs on a server](architecture.md#jobs-on-a-server) explains it. Builds have the same commands with a lock and a folder of their own, so a build and a job can run at the same time, but never two of one sort.

| Command | Called by | Changes | Checks first | Send twice |
|---|---|---|---|---|
| `job start` | Panel | Writes a status file and starts `sokmo-job-<id>.service`. See [Kinds of jobs](#kinds-of-jobs) | The request and its limits. That its ID is a version 7 UUID from the last 24 hours. What the kind needs | Safe with the same ID: it returns the status and starts nothing. A new ID is a new job, or the answer `busy` while one runs |
| `job status <id>` | Panel | Nothing, but when the unit of a job is gone without a result, it writes one and cleans up: stopped, interrupted, or succeeded when a switch of databases or of Composer had happened. While it cannot find out whether a switch happened, it fails and the job stays as it is | The form of the ID | Safe |
| `job stop <id>` | Panel | Ends the unit of a job that runs | The form of the ID | Safe. A job that is over keeps its result |
| `job clear` | Panel | Removes the temporary database and login that a restore left, in PostgreSQL only. Never a finished copy | The mark of the site's database. That the job is over | Safe. Then it answers that nothing is there |
| `job run <id>` | The unit of the job | Does the work | Runs only inside that unit, while the job has no result | Refused after the end |
| `job finish <id> <result>` | The unit of the job, after it ended | Writes the result when the job could not, and cleans up | Runs only inside that unit | Safe. Nothing when there is a result |
| `job pack <folder>` | The job `send_release`, as the user of the site | Nothing, it reads a release and prints it packed. See [A release for another server](#a-release-for-another-server) | That it does not run as root. That the folder has the mark of a whole release with its own name, before and after. At most 4 GiB and 500,000 files | Safe |
| `build start` | Panel | The same as `job start`, with `sokmo-build-<id>.service` | The same | The same as `job start` |
| `build status <id>` | Panel | The same as `job status` | The form of the ID | Safe |
| `build stop <id>` | Panel | The same as `job stop` | The form of the ID | Safe. A build that is over keeps its result |
| `build run <id>` | The unit of the build | Does the work | The same as `job run` | Refused after the end |
| `build finish <id> <result>` | The unit of the build, after it ended | The same as `job finish` | The same as `job finish` | Safe. Nothing when there is a result |
| `build log <id> <from>` | Panel | Nothing, it reads what the build printed | The form of the ID. No lock | Safe |
| `build take <id>` | Panel, in a deploy | Nothing, it prints the packed release | The form of the ID, and that it is a plain file. No lock | Safe until `build drop`, or until the release is more than 24 hours old: the next build or `updates look` removes it then. After that it fails, and the site has to be built or its release sent again |
| `build drop <id>` | Panel, in a deploy | Removes the packed release, built here or taken from another server | The form of the ID. No lock | Safe, no change |
| `build fetch` | A step of a build, as the user of builds | Unpacks the code of one commit into the folder of the build | That it does not run as root. That its input is one address of code and nothing else. Each path and link in the archive stays inside. At most 1 GiB and 100,000 files | **Not safe in a folder with other files.** A download that breaks off empties the folder before the next try. Each build has a new folder |
| `build fetch frontend` | The same, when a later step builds the frontend | The same, also for an app whose `package.json` has a build script | The same | The same |
| `build unpack` | A step of a build, as the user of builds | Unpacks kept packages from standard input into the folder it runs in | That it does not run as root. Each path and link in the archive stays inside. At most 4 GiB and 1,000,000 files | Fails in a folder that has the files already |

### Kinds of jobs

The kind is in the JSON of `job start` or `build start`. A kind of the other one is refused. The panel sends all of them but `send_release` and `take_release`, which it does not use yet. The last column is about a **new** ID, because the same ID never runs twice.

| Kind | Started with | Changes | Checks first | Again with a new ID |
|---|---|---|---|---|
| `measure_dump` | `job start` | It dumps the database and keeps no copy. MySQL and MariaDB get a login for the time of the dump, and what earlier jobs left there goes first | The mark of the site's database | Safe |
| `back_up` | `job start` | It sends an encrypted dump to the storage. On the server the same as `measure_dump`. A login that could not be removed at the end goes with the next job | The same mark, the public key, and the form of the address and its signatures | It dumps again and writes over the parts of the same upload |
| `restore_database` | `job start` | Makes a new database beside the site's own, which it only reads. Without `keep_as` it is a test, and goes at the end. With it, MySQL and MariaDB also get a locked login that owns the copy, and a row in the database `sokmo-copies` with the events that were on. All events of the copy are off | The same mark. In the job: the key, the version, the extensions and the free disk. In MySQL and MariaDB also that the site has no complete copy | A whole second restore. With the same `keep_as` it fails at the end and removes only what it made itself. MySQL and MariaDB refuse it before anything changes while a complete copy is there |
| `switch_database` | `job start` | Gives a copy the name of the site's database, and that one another name, both or neither. Closes the connections of the app | The same mark. PostgreSQL only. That the copy is one of this site | Fails with "copy missing" after a switch that worked, and changes nothing |
| `remove_copy` | `job start` | Deletes one copy of the site's database | The same mark. PostgreSQL only. The mark of the copy, and the job that made it when the request names one | Safe. Nothing when it is gone |
| `install_php` | `job start` | Installs the packages of a PHP version | That the server hosts sites and has a known version of Ubuntu | Safe. Nothing when it is complete |
| `remove_php` | `job start` | Removes the packages of a PHP version, and no others | The same. In the job: that no site or process uses it, that it is not the choice for the terminal while there are others, and what apt would remove | Safe. Nothing is left to remove |
| `change_php` | `job start` | PHP version, settings or extensions of one site, after a trial beside it. A change for workers alone has no trial. Installs what is missing. After a failure it puts the site back and looks at its health page again. When that fails too, the job says so (`php_not_restored`) and a person has to look | The site and its owner, that it is not busy, and that the packages exist. In the job: its health page and what the release needs | Refused when the site has all of it already. With `again` it tries the held back extensions once more |
| `install_database` | `job start` | Installs MySQL or MariaDB | The program and the version of Ubuntu. In the job: the processor, another program or version, data of somebody else, memory and disk. Holds the configure lock while writing and loading the systemd drop-in and releases it before apt runs | Safe. No installation when it is complete |
| `set_redis` | `job start` | Gives a site a Redis of its own, or another limit. Installs Valkey from Ubuntu when it is missing, with its own service masked before | The site and its owner. That no deploy runs. In the job: a Redis of somebody else, memory and disk, and that apt takes everything from Ubuntu. A smaller limit only when what must stay fits | Safe. Nothing with the same limit |
| `remove_redis` | `job start` | Stops the Redis of a site and deletes its data and its files. The packages stay | The same. In the job: that it holds no jobs, or it says how many (`redis_in_use`). Redis takes no write between that and the stop. With `only_begun`: that a removal was cut off there, and otherwise it does nothing | Safe. Nothing when it is gone |
| `send_release` | `job start` | Nothing of the site, it only reads. It sends the release that is live when the job begins, packed and sealed like a backup, to the storage. The answer names the folder, the SHA-256 and the sizes. From agent 0.24.0 on | The site and its owner, the public key, and the form of the address and its signatures. In the job: the links in the release, and that it does not change meanwhile. At most 1 GiB packed | It sends the release that is live then and writes over the parts of the same upload |
| `take_release` | `job start` | Keeps such a release in `/var/lib/sokmo/builds/ready/<id>` for `build take`. It unpacks, switches and starts nothing. From agent 0.24.0 on | The site and its owner, that the site is asleep, also at the end, and that no release waits under this ID. In the job: free disk and files, the seal, the length, the SHA-256, and each entry of the packed release | A second copy under the new ID |
| `build` | `build start` | Makes a release of a PHP site in `/var/lib/sokmo/builds` | The site and its owner, and that it is not being removed. In the job: disk, files and memory | It builds a second release. With `fresh` it uses nothing that an earlier build left |
| `set_composer` | `build start` | The Composer that builds use | The request. In the job: the checksum of the program | Safe with the same version |

### A release for another server

`send_release` packs the live release as the user of the site, and `take_release` on the other server checks all of it
before it gets the name of a release. Until then its folder is `<id>.part`, and `build take` does not find it.

**What is not sent:**

- `.env` and `storage`, `public/storage` when it is a link, and every link that leads into `shared`. The deploy makes them on the other server. A real folder `public/storage` belongs to the app and is sent.
- What `artisan optimize` writes into `bootstrap/cache`: settings, events, routes and views. The settings have secrets in them.
- The marks of the deploys (`.sokmo-…`), except `.sokmo-built-with`.
- Sockets, pipes and devices.

**What is sent, and how:**

- Links are never followed. One that stays inside the release is sent as a link. When it is written with the whole path, or through `current`, it is sent with the short path. Any other link ends the job, and `in_the_way` names it.
- Files belong to nobody in the packed release, and to the user of the site after unpacking. Group and others lose the right to write, the owner can always read, and setuid, setgid and sticky bits go.
- A file with several names (hard links) is sent once for each name. A sparse file is sent with its zeros, which pack to almost nothing.
- Names can have any bytes. They are never arguments of a program.
- The site can be awake. After packing, the job looks at every folder, file and link once more. When one was added, removed, replaced or written meanwhile, it ends with `release_changed`.

**What ends `take_release`:** a path that is absolute or has `..`, an entry below a link, the same name twice, a link that leads out, a hard link, a device, a setuid bit, a name from the first list, anything after the end, and any other way to write an entry than the one of `send_release`.

**Who cleans up.** When `take_release` fails, is stopped or reaches its time limit, its unit removes `<id>.part` before the job has a result, and never the release of a build. After a power cut the next `job status` or `job start` does it. When the cut comes between the last check and the result, the release is whole and stays, and the job counts as failed. A release that no deploy took goes after 24 hours, with the next build or the next `updates look`. `send_release` leaves nothing on the server. Parts that reached the storage belong to the panel, as with a backup.

Both are jobs: while one runs, other jobs of the server get `busy`. Neither holds a lock of a site, so deploys and builds go on. They end after an hour at most, and a request for more is refused.
