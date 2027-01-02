# 0025: Database backups and restore

2026-12-22. Accepted. Backups are [#5](https://github.com/sokmo-io/sokmo/issues/5), the jobs under them are [#172](https://github.com/sokmo-io/sokmo/issues/172).

**Decision.** The database's own server runs `pg_dump`, encrypts the stream and sends it straight to the team's bucket in parts. The panel keeps the storage keys and signs one URL per part. A restore goes into a new database, which is checked and then takes the old one's name. The old one stays until a person removes it.

## 1. The path of a dump

| | Signed part URLs (chosen) | Storage keys for one run |
|---|---|---|
| What a broken-into server can do | Write parts of its own unfinished upload | Read, change or delete everything the key reaches |
| Who finishes the upload | The panel, after `pg_dump` ended well | The server |
| The cost | The panel must be up at the start and the end | The server works alone |

- **The run.** The panel opens a multipart upload and sends a job with the signatures over SSH, on standard input. Data never passes through the panel or touches the server's disk.
- **Secrets.** Storage keys never reach a server. The agent hands the job to its unit through a named pipe in `/run`, and URLs to `curl` through another pipe, so neither is in a file, an argument, a unit or a log. URLs end after 24 hours.
- **Parts** are equal except for the last one. For databases up to about 31 GB, the panel fits twice the
  measured size into 1,000 parts by choosing the smallest of 16, 32 and 64 MiB that works. The agent holds one
  part in memory, so the panel keeps 64 MiB for larger backups until 10,000 parts are too few, then uses 128 MiB.
  For MariaDB on agents before 0.22.0, the panel increases the part size only when 10,000 parts would be too few.
  Each new upload gets a fresh plan. The panel saves the part size to check the upload before completing it.
- **A job outlives its connection.** The agent runs it as a temporary systemd unit and writes its state to `/var/lib/sokmo/jobs/<id>.json`. The panel reads that each minute. An ID runs once: a known ID only gets its status back, and one older than a day is refused.
- **What a job may say.** The state file and the agent's answers hold only the job's ID, times, sizes and words from a fixed list. No URL, key, part of the dump or error text of another program fits in them, and a test checks it. The cost: the panel shows our own reason, not PostgreSQL's words. A job for PHP packages also passes on known lines of apt and dpkg ([architecture](../architecture.md#jobs-on-a-server)); it handles no data of a site.

## 2. The programs

- **Dump:** `pg_dump -Fc` from `/usr/lib/postgresql/<major>/bin`, the server's own major version, with zstd. It runs as `postgres`, so nothing is left out, and waits at most 60 seconds for a lock.
- **S3:** the panel signs with `aws-sigv4` (Apache-2.0, already used). The agent only needs HTTPS, from the `curl` that Ubuntu keeps patched.
- **Encryption:** the `age` crate (MIT or Apache-2.0), an open format with its own command-line tool. Servers get the public key. The panel keeps the team's private key, encrypted. The owner must download a copy before the first backup.
- **A lost key:** if the owner loses the copy, the panel gives it again. If the panel is lost, the copy opens every backup. If both are lost, nobody can open them. The page says so.

## 3. Is it good?

1. **Stored:** `pg_dump` ended well, storage accepted each part's MD5, and the object has the expected size. Only then does the panel complete the upload, so half a dump never becomes a backup.
2. **Restored:** once a week the agent downloads the newest backup, restores it into a scratch database, counts tables and rows, and drops it. Without room for a copy, the test is skipped and the page says why. The guide says that each test downloads the whole backup, which some storage providers charge for.

`pg_restore --list` is not a check: it accepted a file cut in half. The site shows **Last good backup** and **Last tested restore**, with date, size and duration.

**Settled while building slice 5:**

- There is no switch for the test alone. It runs while the schedule of the site is on, and a site without a schedule can use **Test now**. A second switch would mostly be used to hide a problem. The guide says that each test reads the whole backup.
- It is the same agent job as a restore, without a name to keep, so the agent did not change. The agent removes the temporary database at the end, after a stop, and after a lost process or a reboot when it looks at its jobs again.
- **Only an answer about the backup is a failure:** a damaged file, another key, a file that is gone, a missing extension, a newer PostgreSQL or tables that did not come back. Too little disk is "skipped". All else, such as a server that is away, a limit of time or a job that was cut off, is "could not run". These two never alert.
- "PostgreSQL refused a part" is also what the agent says when PostgreSQL restarts in the middle. So such a test runs a second time before it counts, and it does not count at all while nothing of the backup was given to PostgreSQL yet.
- A test makes way: a deploy, a rollback, the setup of a site, a person's restore and the installation of a database program stop it, and it goes back in line. A build is no deploy yet, so it holds up only the tests of the server that builds. A backup waits for it instead, because a test ends soon and a backup would start at zero again.
- A test starts within 4 hours of its time or not at all, so none runs in the day after a night when the panel was off. Sokmo looks at the time and the schedule again right before it sends the job. It works for at most 3 hours.
- After a failure or a test that could not run, the next one is a night later. Two failures in a row go on weekly.
- A person's restore of the newest backup, up to 3 days before the test, is the test of that week.
- Tests are rows of `backup_restores` with a `purpose`. They go after 90 days, except the last one of a site that passed.
- A failed **Test now** alerts as well while the schedule is on: the backup is as bad as it would be at night.

## 4. Schedule and retention

- **Choices:** daily (default) or every 6 hours; keep 7, 14 (default), 30 or 90 days. Times spread over 01:00 to 05:00 in the time zone of the person who turned it on, by a fixed offset per site. One job at a time per server, at low CPU and disk priority.
- **Missed or cut off:** a missed run starts when the panel is back. A run that ended without a result is marked as interrupted and tried once more.
- **Deploys win.** `pg_dump` locks its tables against schema changes, and a waiting migration blocks every later query. A deploy stops the backup, which runs again afterwards. After a second stop it waits until the site had no deploy for 30 minutes, and the page says so. A site that is never quiet gets no backup that day, and "No good backup" still alerts.
- **Clean-up:** the panel aborts each unfinished upload it opened.
- **Retention** deletes only objects in its own table, by exact name, never by listing the bucket. It always keeps the last 3 good backups and the last one that passed a restore test. Backups of a deleted site stay until someone deletes them. A storage connection that holds backups cannot be removed; the page says how many it holds.

**Settled while building slice 3:**

- Retention deletes only what the schedule made. A backup that a person started stays until a person deletes it.
- It deletes nothing for a site while its backups fail, while its restore tests fail, while the last good one in the place of its schedule is older than 2 days, or while its schedule is off.
- **Marked is not deleted.** Days can pass between the two, when storage does not answer. So the worker asks the same rules again before it deletes a file that Sokmo marked. One that has to stay is a good backup again, unless storage was asked to delete it before: then its file may be gone, so it waits and nobody can restore it. `deletion_sent_at` says that storage was asked and did not clearly refuse. What a person deletes has `deletion_asked_at` and always goes on. When storage refuses that, the mark is what it was before.
- **Only the schedule's own place says that the schedule works.** A person can send a copy to another bucket while the one of the schedule refuses everything. Such a copy settles no run, does not end a failure and sends no "works again". It is a good copy all the same, so "No good backup" counts it.
- The second try follows every failure of a scheduled backup, not only a run without a result, 10 minutes later. When the panel queues the next try, it uses the server that holds the site's database then. A backup that a person started is not tried again: they see the reason.
- **The intention is saved before the action.** A restore test says who stops it (`stopping`) before the server is asked, as a backup does. Whoever hears first that it stopped puts it back in line when it made way, and a person's stop is final: no automatic try takes it back. A test that made way has four hours again to start (`made_way_at`), until a day after it was put in line. A second try keeps where the first one went and why it failed (`first_try`), also when a person takes it over. So two failures count only in the same place, and a row that is removed from the list changes nothing.
- Deployers may change a schedule, but only admins and the owner may shorten how long backups stay, because that deletes some.
- Each site has its own row, because its minute, its last choice and its state are its own. `backup_defaults` holds the plan that a team's new sites get.
- A site on a server without the Sokmo agent gets no plan. The panel says so before, instead of failing at night.
- "Works again" is not an event of its own. It goes to the channels that hear the problem.

**Settled later:**

- **A backup is as old as its beginning** ([#529](https://github.com/sokmo-io/sokmo/issues/529)). Its end can be a day later when storage has trouble. The page, the alert, retention and the schedule all use `started_at` of the last good one.
- **A run waits for a backup that is on its way.** A good one that began at most an hour before the run counts for it. If not, one new backup starts, unless the server itself was at work for as long as the time between two runs. Both tries count with the time they really took (`worked_before`). When several runs waited, the last one is the one that counts.
- **A worker that is gone is noticed soon** ([#1074](https://github.com/sokmo-io/sokmo/issues/1074)). A worker takes a backup or a restore with a claim, and says every 20 seconds that it is still there. After 90 seconds without a sign the next one takes over. So the claim does not have to be as long as the longest start, which can update the agent first and take half an hour. A worker that was held up asks whether it may go on before it does. The code is in `src/actions/claims.rs`; anything new that a worker holds for minutes uses it too.
- **A lost message holds its place for two minutes** ([#1077](https://github.com/sokmo-io/sokmo/issues/1077)). If the panel stops between taking the lock and sending the message, the next check after those two minutes can queue the same backup start, backup check or restore step again. A message that waited longer than that for a worker can meet a second one, so each check of a backup and each step of a restore also holds a short lock of its own. The claim keeps two workers from starting the same work. The minute's checks of backups and restores each renew their own lock every 20 seconds. A worker finishing or cleaning up a backup renews both its team's place at storage and its place among all teams. These locks expire after 90 seconds without renewal.
- **The same two minutes apply to four more messages** ([#1167](https://github.com/sokmo-io/sokmo/issues/1167)). Removing old backups and checking their keys each have their own lock per storage connection. Cleaning up after restores has one per server, and copying the panel has one per copy. A worker renews its lock every 20 seconds. A lost message can be sent again after two minutes, whenever the next check runs. The checks for old backups and missing keys still run hourly. Once a worker takes a file to delete it, that file keeps its own 15-minute claim. A panel copy that already started still has ten minutes to report back.
- **Two locks stay at 15 minutes on purpose**: the one of an agent update and the one of a site's database logins. The panel sends their commands over SSH, and a command goes on when the panel is gone or cannot renew its lock. With a short lock a second worker could install the agent at the same time, or switch the site to a restored database while a login still gets its rights. A wait after a crash is the smaller harm.
- **The first copy is made at once** ([#675](https://github.com/sokmo-io/sokmo/issues/675)). A person who turns backups on should not have to wait a night to know that they work. The copy is marked as `first`, also its second try, and its restore test is made in the same transaction that calls it good. Such a test does not wait for the first copies of other sites, so each site is done as early as it can be. What a server does next is started when a job ends, not with the next minute. The order holds where a backup is claimed, under the lock of its server: while a test that a first copy needs waits there, no other first copy starts. That is its own test, or the one of an older copy of the same site that is in front of it. Any other backup goes before that test, so it does not wait for it.
- **What counts as the first copy** goes to the chosen bucket and holds the site's database of today. A site has one backup and one test at a time, so when another one is on its way, the first copy or its test is put in line in the transaction that ends that one. A first copy somewhere else does not count: after the schedule went to another bucket, the next copy is the first one again. A copy that was on its way when the schedule was turned off and on belongs to the new one, so it has its second try.
- **Servers, sites, and then what belongs to a site.** A new row for a backup or a restore holds its server until the transaction ends. So whoever makes one locks the server before the site, as a deploy does. In the other order the two waited for each other, and PostgreSQL ended one of them.
- **A person who does not wait for the second try takes it over.** From then on it is their backup, and retention leaves it alone. In another place than that of the schedule it is no second try: the schedule gets its own after it, also for its first copy, and a failure over there is not its second one. Neither is a failure of a schedule that was turned off since then.
- **"Safe" needs three facts:** the copy is outside the server, a copy was restored and counted, and the owner downloaded the key. The panel cannot know that the file was kept, so the page says "downloaded", never "saved". The page never says safe with one missing, and names that one. A copy that did not restore counts until the copies open again: a test passes, or a person restores the newest copy. A test that could not run says nothing, and neither does an older copy that a person restores. The plan and the page go by one rule (`opens` in `restore_tests.rs`). A site in MySQL can be safe too: its copies are tested, only bringing one back is by hand.
- **The server is free when its job has ended well** ([#525](https://github.com/sokmo-io/sokmo/issues/525)). What is left is between the panel and storage: tried for 24 hours, but only for 5 minutes when storage refuses the key. Storage that answers slowly is asked less and less often, at least once an hour, and two backups of a team, or four of all teams, wait for such an answer at the same time, to be finished or cleaned up.

## 5. Restore

- **Beside, then switch (first).** The person sees the restored database's tables and row counts, types the site's name and confirms who they are. Sokmo closes the app's connections and renames both databases in one transaction. The app sees errors for a moment and reconnects with the same `DATABASE_URL`. Data written after the backup stays in the old database.
- **Over the current one (later),** for a server without room for two copies: stop the site, take and check a safety backup, restore, start.
- **Rights.** The agent restores through a temporary login that belongs only to the site's role. With a superuser login, SQL inside a dump became superuser even with `--role`.
- **Versions.** Into the same or a newer major version. Sokmo compares them, because PostgreSQL does not promise the other way.
- **By hand,** without Sokmo. This only opens the data; [the steps until the app uses it](../backups.md#restore-by-hand) are in the guide:

```sh
age --decrypt -i sokmo-backup-key.txt -o restore.dump shop.dump.age
createdb -T template0 -E UTF8 shop_restored &&
  pg_restore --no-owner --no-privileges --exit-on-error -d shop_restored restore.dump
```

Making the database and reading into it is one command. A dump of MySQL or MariaDB drops the tables that it brings, so it may never reach a database that was there before.

**Settled while building slice 4:**

- **The old database stays until a person removes it,** not for 7 days. Only a person can say that nothing in it is missed, and the page shows it with its size. The site can have one copy at a time, so copies do not pile up.
- **Only the key of one file reaches the server.** An age file has its own key in its header, wrapped for the team's key. The panel unwraps it and sends that. A server that is broken into can read the backup of its own site, and no other. So that this holds also when a server or somebody with the bucket copies the header of another file, `backup_seals` has a hash of the key of every file, from the moment that the backup is complete. A key belongs to one backup, also after that backup is deleted. The first owner keeps it, and a second backup with the same key is not restored. Backups from before get theirs from an hourly job, the oldest first. A restore of one that has none yet first looks at the older ones in the same storage, for up to five minutes, so the order of the restores decides nothing. When storage does not answer about one of them, the restore says which one and can be started again; an older one that is gone, or that storage keeps closed, holds up nobody. It is asked for again after a day, so many of them do not use up the time of each check. If one never answers, delete that backup in Sokmo. The order counts within one storage connection, not between two. A new backup whose file does not open with the key of the team counts as failed. An old one stays as it is without a hash, and the Diary has one line with the site of up to ten of them and the time that the list of backups shows.
- **What says that a file is whole** is its end: age signs every 64 KiB and marks the last. `pg_restore` can end well before it, so the agent reads on to the end before it counts.
- **Checks before the switch:** the file is whole, `pg_restore` ended without an error, every table of the dump is there, and every row was counted. The numbers of the live database are for comparison only: they may differ for good reasons.
- **Marks.** A copy carries the comment `sokmo:<site>:<job>`. The agent renames and removes only databases with the mark of the same site, so a database that somebody named alike is safe.
- **Extensions.** The site's role adds the trusted ones. Others are added by `postgres` first, and only when the site's own database has them: a dump is no reason to give a site more.
- **Disk.** Free space must cover the larger of the live database and four times the backup, what the write-ahead log may still grow, and 512 MiB. The agent looks again every 5 seconds and gives up before the site runs out.
- **A switch does not wait in line.** A person confirmed it for now. If a deploy or a backup is in the way, it is refused, not done later. If no server got it within 5 minutes, because the queue stood still, it is called off.
- **A removal names its database.** A switch makes the other database the copy, so a request to remove one, or to delete the site with its database, carries the name that the person saw. Another name is refused.
- **The server's word counts.** Once the server took a job, trouble in the panel does not end the restore. The minute's check asks for the job by its ID.
- **Without the server's word, the names count.** A server keeps the record of a job for 7 days, and a record can be damaged. Then the panel asks PostgreSQL which of the site's databases there are, with the login of the site: each step changes the names last and in one transaction. "Nothing was changed" is said only when the names show it, and for a damaged record only an hour after the job was sent, because PostgreSQL can still be busy with it. When the names do not tell it, whatever the age of the job, nothing is closed and no name is forgotten: `unsure_since` holds since when nobody knows, the check goes on asking, and backups can go on. Deploys with migrations still wait for an answer. Deleting the site with its database then names both databases that can be left. Stopping such a restore removes the database that it may have made, and a copy that nobody knows to be whole cannot be switched to. Deleting the site and keeping its databases removes nothing: what the restore may have made stays, and no new site gets its name. The login of a person can be taken away while a switch is not explained, because losing access must not wait for that. A database on another server cannot be asked this way: that needs a command of the agent.
- **The job for slice 5** is the same one without a name to keep: it restores, checks, counts and removes.

## 5b. MySQL

Settled 2026-12-24, with sokmo-agent 0.15.0 ([#50](https://github.com/sokmo-io/sokmo/issues/50)). The way of the file, the schedule, retention and the tests are those of PostgreSQL. Only the program is another one.

- **`mysqldump`, not a copy of the files:** it reads into a newer MySQL and needs no room on the disk. One snapshot for all InnoDB tables, no locks, one row at a time in memory. Tables of another kind are named in the result.
- **Its last line decides.** `mysqldump` can end with 0 after a cut-off pipe, so a dump without `-- Dump completed` is a failed backup.
- **Not root of MySQL.** A site can put a view in the place of a table while a dump runs, and a function behind it would do what the reader may do. So each job makes an account that can only read this database and run its functions, or only change the copy. It has no password: MySQL lets it in when the Unix user on the socket is root.
- **`DEFINER` is taken out at the dump.** Another server may lack the account or MariaDB role. The agent looks only where a view, trigger, routine or event names its owner. There, both backquotes and double quotes enclose a name, and a role has no host. In a `DELIMITER` block it looks only at the first `CREATE` of a routine or trigger and at the `CREATE` of each event, so a line of a body that only looks like one stays as it is. Whoever reads the dump becomes the owner, so a restore must read it with the rights of the site.
- **gzip,** because every system can open it and the agent needs no new C library for it. zstd would be smaller.
- **No `--hex-blob`.** It doubles binary data, and one row could then be too large to read back.
- **Events are left out of a test.** MySQL would begin to run them, and one can send or delete something. So a test does not prove them.
- **A dump of a newer main version is refused.** MySQL does not promise that it reads.
- **No limit for a lock.** `mysqldump` waits behind a long `ALTER TABLE` as long as the job may run. Deploys stop the backup first, so this is only about changes by hand.

### What a restore beside the live database can rely on

The panel cannot restore MySQL or MariaDB yet ([#1004](https://github.com/sokmo-io/sokmo/issues/1004)). These answers came first. The tests in `crates/sokmo-agent/src/jobs/mysql/real/beside/` ask for them on MySQL 8.4 and 9.7 and MariaDB 11.8 and 12.3, and `scripts/test-mysql-versions.sh` runs them.

- **The account that loaded the copy stays, locked.** It owns every view, trigger, routine and event in the copy, and they work without anybody coming in as it, also after a restart. It needs the rights that they use, so it keeps its rights on the copy, and it has none anywhere else. If it is dropped, everything with `SQL SECURITY DEFINER` stops. The next job removes a copy whose account still has the mark of a job.
- **Nothing of a copy is called as root.** A routine with `SQL SECURITY INVOKER` has the rights of its caller.
- **A lock ends no session, and neither does `REVOKE`** for one that has the database open. Only closing it does.
- **Events can come in switched off,** when each `ENABLE` in the dump becomes `DISABLE`. The list of those that were on has to be kept outside the database. `ALTER EVENT` must name the `DEFINER`, or the event belongs to root from then on. When all statements are done again after a cut, the end is right, and no event is on in both databases if the old ones go off first. An event for one moment is different: loaded after its moment it is gone, and switched on after its moment it runs at once.
- **The old name can stay in the copy.** The body of a routine, trigger or event can hold it, and a search finds it there when a dot follows. Nobody finds a name that a routine puts together itself. It fails with the rights of the locked account, and with those of the app once the app has lost the old database.
- **What a dump cannot bring back** is lost in the backup itself: all but six digits of a `FLOAT`, and the plain backslash in a column with the character set `sjis`. Only a sum of the bytes on the server shows it, because a second dump of the copy is the same text.
- **What does not load with the client and the limits of today:** a row that is larger as text than `max_allowed_packet`, a view or a foreign key into another database, and in MariaDB a column that takes its default from a sequence. MariaDB's client also takes comments out of routines, unless it is started with `--comments`, as the agent does from 0.24.0.

From 0.24.0, which is not published, the agent can load such a copy and keep it. Nothing can switch to it, list it or remove it yet, and the panel does not ask for one.

- **The copy has its name from the start,** such as `shop_restored_20270103_040506`, because neither program can rename a database.
- **It has the character set and the collation of the live database,** read when the restore begins. A backup does not say them, and the parameters of a routine and the columns of a new table take them. With the default of the server, a routine can fail in the copy with an illegal mix of collations. A weekly test keeps the default: it loads and counts, and calls nothing.
- **The mark is on the account that loads it,** which has the ID of the job as its name. First it is `sokmo-plan:<owner>:<copy>`. Once the empty database is there it is `sokmo-restore:<owner>:<copy>`, and the next clean-up removes both. At the very end it is `sokmo:<owner>:<copy>`. Then only a failure of this same job still removes the copy. After a cut between making the database and marking it, nothing proves whose it is, so only a person can delete it. Its account stays, locked, and `job clear` says `unproven`. Once the database is gone, the next clean-up removes the account.
- **Any of the three marks keeps the name of the site taken** on a database server of its own, as a copy in PostgreSQL does.
- **Before the last mark** the account is locked, its sessions are closed, and the server must say that no event of the copy is on. The names of those that were on in the backup go into the table `events_on` of the database `sokmo-copies`, as a list in JSON. No site can have a database with that name. An event that the copy does not have stands apart in the column `missing`: one for a moment that passed, or one whose name was made over a connection with another character set and came back with other letters. A copy without such events has empty lists, so a missing row means that nobody knows. A cut in between leaves a row that no account belongs to, and nothing reads it.
- **Refused before anything is made:** a backup of a newer main version, too little free disk, a name that is taken, and a second complete copy of the same site.
- **Only a restore that stays says which of these did not load.** A weekly test still says `restore_failed`, because the panel takes a reason that it does not know for one that says nothing about the backup.

## 6. Alerts

Three events on the existing channels: **Backup failed** (after the second try), **No good backup** for 2 days, and **Restore test failed**. One message follows when a copy in the place of the schedule works again. "No good backup" looks only at the date of the last good one, so it also covers a stopped queue or an unreachable server. Backups never pause after failures; this replaces the pause in the December plan. A panel that is down cannot send alerts.

## 7. Later

- **One site back to a chosen minute.** Not our own engine: pgBackRest, from the PostgreSQL apt source we already use. It archives a whole cluster all the time, so it needs storage keys on the server. That gets its own decision in [#178](https://github.com/sokmo-io/sokmo/issues/178), with a key that reaches only that bucket. It would restore the cluster aside, dump one database, and use the same check and switch.
- **Files, and the panel's own backup (#35).**
- **Tables:** `backup_plans`, `backup_defaults`, `backups` and `backup_restores`. A backup has a `kind` (`database` now; `cluster`, `files` and `panel` later), a server, an optional site, and its exact place in the bucket. A restore has an optional `target_time`. Rows outlive their site.

## 8. The agent, and the slices

New commands: `job start`, `job status` and `job stop`, on app and database servers. Jobs have their own lock, so deploys go on, and a server runs one at a time. systemd stops a job at its limit of time or memory, and it can write only in the jobs folder. Finished jobs are kept for 7 days after the later of their ID and their result. needrestart leaves the unit alone. An older agent answers "Unknown operation" and changes nothing. The panel updates it when backups are turned on, and only then; if that fails, the page says which version is missing. Servers still on root must switch to the agent first.

**After an interruption ([#582](https://github.com/sokmo-io/sokmo/issues/582)).** From 0.22.0 the agent can start unrelated work once systemd confirms the old unit is inactive or failed. A failed check still stops the start. A failed restore clean-up or an unanswered switch keeps its job file and any stop request, however old. The next status, stop or start tries again. Only then can the result say that the job was interrupted, stopped or completed.

- MySQL and MariaDB lock and disconnect marked job accounts, and remove the copy `sokmo_restore_<id>` of each. A second job there could lose its own account or copy. The account comes first and goes last, so a database with such a name but without its account is not a copy of Sokmo and stays. An agent before 0.22.0 could leave an empty copy without its account, which a person can remove. PostgreSQL ends work by job ID and can drop the temporary database and role or a finished copy marked with that ID. The space these copies use stays in the disk checks.
- The agent refuses measurements, backups, restores including tests, switches in either direction and copy removals on the affected program. The job file has no site name. A PostgreSQL switch changes both names and the mark in one transaction. A commit can outlive its caller. The agent waits for that work to end and checks the mark. The panel also holds back deploys of that site before migrations, even after the first hour. A rollback runs no migrations. The same deploy rule applies after a lost record when the database names give no answer. For a permanently lost database server, `restores::before_removal` permits removal of the site while keeping the database. `remove_site::reach_database` skips that unreachable host. The switch belongs to the old site ID and `restores::move_one` closes the record when the site is gone.
- An installation can repair its own MySQL or MariaDB. A server that has admitted a site already has a fixed program and version. Only an unfinished first installation can empty the data folder. Repair leaves the job accounts, copies and marks alone. Where installation also retunes PostgreSQL, an outstanding PostgreSQL clean-up or switch blocks it. PostgreSQL itself comes with server setup.
- The agent scans the jobs folder once under the jobs lock. Each open job adds a unit check and, if the unit is gone, a fresh read and a clean-up attempt or switch check. Database clean-up and switch checks share one 15-second deadline per start, stop or status check, including the time for `timeout` to kill the client. A poll can hold the same lock just before a 60-second start request. The unit itself keeps 60 seconds per query. A timeout leaves the restore or switch open. Builds have their own lock, files and pipes.
- The panel still reserves the server for a recent claim or up to 13 hours after sending a restore or test, unless it learns the job has ended. `backups::claim` waits because `send_job` treats a busy reply as a failed start. For PHP changes and database installations, `busy_for_a_person` excludes tests, which make way. A busy reply fails a PHP change immediately. For an installation, `stand_in_line` retries for only 30 minutes, and the agent can also refuse to retune PostgreSQL. These checks apply across database programs.

From agent 0.17.0, `db copies` says which databases stand beside the one of a site and which job made each, and `job clear` removes what one job left that is over. Both go by the comment on a database and never by its name alone: `sokmo:<owner>:<job>` on a finished copy, and `sokmo-restore:<owner>:<job>` on the temporary database and login of a restore. A restore that is cut off between making its database and writing the comment leaves one that only a person can delete, and so does an agent before 0.17.0. MySQL and MariaDB have no comment on a database, and these commands do not read the mark on the account yet, so the answer there is that nobody knows ([#819](https://github.com/sokmo-io/sokmo/issues/819), [#831](https://github.com/sokmo-io/sokmo/issues/831)). The panel keeps the ID of a job without a known end in `restore_leftovers` until the server says that nothing is left, also after Stop. `job clear` ends no work of PostgreSQL: while something is at it, the answer is `working` and the panel asks again. A cleanup of a copy whose restore nobody heard the end of names its job, so it waits for agent 0.17.0, and until the server says that the restore is over, because the copy comes last. When Sokmo does not know the job either, the database stays.

1. **Jobs that survive (#172):** the three commands, with one kind that dumps to nowhere and reports time and size.
2. **Back up now:** keys, encryption, upload, clean-up and the list of backups, with the steps to restore by hand.
3. **Schedule, retention and alerts.**
4. **Restore beside and switch.**
5. **Weekly restore test.**
6. **Restore over the current one,** and a backup before a site is deleted.

The first release is slices 1 to 5.
