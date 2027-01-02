# Backups

A backup is a full copy of a site's database, in your own S3-compatible bucket. The server encrypts it before it leaves, and sends it straight to the bucket. It never passes through the panel and never touches the server's disk. Why it works this way is in [decision 0025](decisions/0025-backups.md).

Once a week Sokmo [restores the newest one as a test](#the-weekly-restore-test). Uploaded files are not in a backup, and neither is the [Redis of a site](redis.md#restarts-and-backups).

## Before the first one

1. **Connect a bucket** under **Storage**. Use a bucket for backups only, and a key that reaches only that bucket. Use one key for backups and another one for the files of your apps: Sokmo gives a site no storage that your backups need, also not the same bucket with another key.

   The address of the storage must be public and start with `https://`. DigitalOcean can give a droplet a private address for its Spaces, and Sokmo accepts that one too. For storage in your own network, set `SOKMO_STORAGE_ALLOW_PRIVATE_ENDPOINTS=true` in the panel's `.env`. Everyone who may connect a bucket can then point the panel at that network, also over `http://` without encryption.
2. **Save the backup key.** The owner of the team downloads it under **Backups**. Keep the file away from your servers, such as in a password manager. No backup starts before this.
3. **Use the Sokmo agent.** A server that Sokmo still reaches as root cannot make backups. The panel names it under **Backups**, with a button to switch. It needs sokmo-agent 0.12.0 or later, which servers install within a day. For a database in MySQL it needs 0.15.0, and for MariaDB 0.17.0.

For a Space of DigitalOcean, give the key **Read/Write/Delete** on the bucket. **Read** alone is not enough.

Where you write the policy of the key yourself, it needs these rights:

| Right (S3 name) | For |
|---|---|
| `PutObject` | Sending a backup |
| `GetObject` | Downloading it |
| `DeleteObject` | Deleting it |
| `ListMultipartUploadParts` | Checking that every part arrived |
| `AbortMultipartUpload`, `ListBucketMultipartUploads` | Removing what a failed backup left |

The test of a connection opens a small upload in parts and throws it away. When a right is missing, it says so and what to change.

Some storage allows only 1,000 parts in one upload, and the test cannot find that out. For databases up to about
31 GB, Sokmo plans at most 1,000 parts. For larger databases, choose storage that allows 10,000 parts.
On MariaDB, update sokmo-agent to 0.22.0 or later to use this plan. Earlier agents can need more than 1,000 parts
above about 8 GB.

If your service supports it, also add a rule to the bucket that removes unfinished uploads after a few days. Sokmo removes its own, but it cannot do that when the panel is gone.

## The files in your bucket

The backups of a site are in the folder `sokmo/backups/shop.example.com/` of your bucket, inside the folder of the connection if you gave it one. Each name starts with the time in UTC and ends with `.dump.age` or `.sql.gz.age`. The end, `.age`, means that the file is locked with [age](https://age-encryption.org), a free and open program for encryption. A backup has the data of your app in it, so Sokmo locks it before it leaves the server. Your storage provider, or anybody who gets the file, cannot read it.

It does not open with a double click. Only your key opens it:

| File | Where it is | What it is |
|---|---|---|
| `….dump.age`, `….sql.gz.age` | In the bucket | A locked backup |
| `sokmo-backup-key.txt` | With you | The key for the backups of the team |
| `sokmo-recovery-file-<panel>-<day>.txt` | With you | The key for the [copies of Sokmo itself](#sokmo-itself), and for the backups of the team |

Keep the two apart: a key in the bucket opens everything beside it. To restore in the panel you need neither file. For a restore without the panel, see [Restore by hand](#restore-by-hand).

## Turn on a schedule

Sites have no schedule until you turn it on.

- **One site:** open it, choose **Backups**, then **Turn on daily backups**. **Choose** lets you pick everything yourself.
- **Many sites:** open **Backups** in the menu. **Turn on for all** covers every site without a schedule. To pick some, use **Select**, then **Set schedule** (from 6 sites on). The project and server filters help: pick a project, select all, and it has one plan.
- **New sites:** leave **New sites too** ticked, and a site you add later gets the same schedule by itself. The line below the list shows it and changes it. A site whose schedule you turned off stays off.

| | Choices | Suggested |
|---|---|---|
| How often | Every day, every 6 hours | Every day |
| Keep each backup for | 7, 14, 30 or 90 days | 14 days: time to notice a mistake, at a small cost |
| Where | One of your storage connections | The one you use most |

- **The first copy starts at once.** As soon as it is in your bucket, Sokmo [restores it as a test](#the-weekly-restore-test). The page shows each step, and for many sites how far each server is. You can close it, Sokmo goes on. A good copy from the last hour in the same bucket counts as the first one. One that is just on its way to another bucket does not: the first copy follows it. When you send the schedule to another bucket later, the next copy is the first one there, and Sokmo tests it right away too.
- **One at a time.** Each server makes one copy or one test at a time, so with many sites the first day takes a while. A deploy goes first, as always.
- **The first copy failed?** The page says why and what to do. **Try again** starts at once, and Sokmo also tries once more by itself after 10 minutes. A copy that you start yourself stays until you delete it. If you send it to another bucket than the schedule, the first copy of the schedule follows.
- **A copy in another bucket stands for itself.** It takes the place of no run of the schedule, and it does not end a problem of the schedule: that ends with a good copy in the schedule's own bucket. If you make one while the second try of the schedule waits, that try follows 10 minutes after your copy.
- **When.** After that, each site gets its own fixed minute between 01:00 and 05:00, in the time zone of the person who turned it on. "Every 6 hours" goes on from there. Summer time is taken care of.
- **The panel was off?** A missed backup starts when the panel is back. Several missed ones become one.
- **It is late?** A backup is as old as its beginning. If it was on its way for long, such as while the bucket had trouble, the next one starts as soon as it is done. After a backup that kept the server at work until the next run, the server gets a rest until the run after that.
- **It failed?** Sokmo tries once more after 10 minutes. Then you get an alert, and the next one runs at its usual time.
- **Only one copy, no schedule?** Press **Back up now** on the site's **Backups** tab, such as before a big change.
- **Off** stops new backups and automatic deletion. The backups you have stay.

## Is everything safe?

**One site.** The first card of its **Backups** tab says it in one sentence, with a picture of the way from your server to your bucket. "Your database is backed up" stands there only when three things are true:

1. The newest copy is outside your server, in your bucket.
2. Sokmo restored a copy and counted its tables. The [restore test](#the-weekly-restore-test) in the same card says which copy that was: often not the newest one.
3. The owner downloaded the backup key. Sokmo cannot see whether you still have the file, so keep it in a safe place.

When one is missing, the card names it, such as "Copied, not opened yet" or "Almost safe: download your backup key". The picture shows the same place, and one button stands out: the one that helps. If last night has no copy, the card says whether that one failed or was missed, why, and what to do. If the bucket refused the copy, look at its connection in **Storage** first: another backup would be refused too. When the newest copy does not open either, the card says that first, because then perhaps no copy works. Nights before you turned backups on never count against a site.

From the third night on, the last 14 nights stand below it:

| Mark | Meaning |
|---|---|
| Tick | Saved |
| Shield with a tick | Saved, and a restore of it had every table |
| Cross | Failed |
| Dash | Missed: the schedule was on, but no copy was made |
| Backup sign | Running now |
| Clock | Still to come |
| Empty box | Not known: the schedule was off, or that copy is no longer kept |

Point at a night or go to it with the arrow keys to read it. A press opens its copy: the way it went, where it stopped if it failed, and what you can do with it. When its size is at least 20% other than that of the one before, it says so and shows the sizes before it. **Table** shows the same nights as text, with their sizes. Below the nights stand the next backup, how often it runs, how long copies are kept and **Change schedule**. The list of copies has the same marks.

**What is in each backup** stands below the copies: the database is, uploaded files and `.env` are not, and the code is on GitHub.

**Recovery keys** is the last row. It opens the backup key and the [app key](#the-app-key) of the site. If one of them needs somebody, the row says so while it is closed. Only the owner can download them.

**Another database.** Sokmo backs up only the database that it made for the site. If the site's **Environment** leads the app to another one, by address, port or name, the site is not green any more: "The app uses another database. Sokmo backs up `shop_12`, not that one." The schedule goes on. To have a backup of the data that the app uses, make your own copies of that database, or go back to the one from Sokmo. Sokmo reads `DATABASE_URL`, and for Laravel PHP also `DB_URL` and the other `DB_` keys. It does not see an address that is written in the app's code, and it says nothing when it cannot read one.

**All sites.** The **Backups** page says how many sites have a copy from last night: the newest night whose time has passed. Under it stands every cause with one action, such as "35 sites have no schedule" or "2 sites have a copy that does not restore". With two or more servers, a table shows each server by night. A mark is the worst of its sites, and opens the list of them. The number beside it counts the sites without a copy, failed and missed together. A project's page counts good backups from the last 24 hours.

**One server.** The **Backups** page of a server is the same list for its sites only, wherever their databases are. On a database server it lists the sites whose databases it keeps. **All** goes back to every server with the same search and filters. The schedule for new sites belongs to the team, so it is only on the page for all sites. A server without a site that has a database does not have this page.

Below that stands every site with a database, problems first. The filters count the same night in the same way, so their numbers are those of the top card:

| Filter | Meaning |
|---|---|
| Another database | The app uses a database that Sokmo does not back up |
| Failed | Last night's backup failed. The reason is below the name |
| Missed | The schedule was on last night, but no copy was made |
| Needs the agent | Its server must switch to the Sokmo agent first |
| No schedule | Nobody turned it on |
| Waiting | On, and its next copy is still to come |
| Saved | There is a copy from last night |

How much storage it needs: one backup times the days you keep, and four times that with "every 6 hours". The dialog works it out from the size of the last backups.

## The weekly restore test

A backup is only good if it can be restored. So once a week Sokmo takes the newest good backup of each site with a schedule, restores it into a temporary database on the site's database server, looks for every table, counts the rows and removes it again. The site and its database are not touched. There is nothing to turn on.

- **When.** The first copy is tested right after it was made, at any time of the day, and before the server makes the first copy of its next site. If an older copy of the site is being tested then, the first one follows. After that, each site has its own day and minute, between 01:00 and 05:00 in the time zone of its schedule, two hours away from its backup.
- **Everything else goes first.** A server runs one test at a time, and none during a backup, a restore, a deploy, the setup of a site or the installation of MySQL or MariaDB. A deploy, a restore or an installation that you start stops a running test, and the test runs again later. A backup waits for the test that runs. An installation also waits, up to 30 minutes, while the server installs a PHP version. During a backup, a restore of yours, the removal of a PHP version or a change of a site's PHP it does not begin, and Sokmo says so at once. A [build](builds.md) holds up only the tests of the server that builds.
- **Test now** on the site's **Backups** tab starts one at any time. **Stop** ends it.
- **Your own restore counts too.** If you restore the newest backup within 3 days before the test, that is the test of this week.
- **It reads the whole backup** from your bucket each time. Some storage services charge for that.

The tab says when a test last passed, what it found and how long it took. If one of the last 8 weeks went another way, it has a mark for each of them:

| The test | Meaning | What happens |
|---|---|---|
| Passed | Every table came back | The next one is in a week |
| Did not restore | The backup is bad: damaged, made with another key, gone from the bucket, or it needs a PostgreSQL extension or a version of the database program that the server does not have | You get an alert, and Sokmo tests again the next night, then every week |
| Skipped | The server has too little free disk for a second copy | The next one is in a week. No alert |
| Could not run | The server was away or busy, or something else stopped the work. This says nothing about the backup | Sokmo tries again the next night. No alert |

If the database program refuses a part of the backup, Sokmo tests it a second time before it says that the backup is bad, because a restart of the program looks the same. After 3 weeks without a test, the tab says so. For a site that never had one, they count from the day you turned the schedule on.

When a backup does not restore: read the reason, fix it, and press **Test now**. For a missing extension, install it on the server. For a damaged file, press **Back up now** first. Until a test passes, the tab says that the copy does not open, also when a later test could not run, and Sokmo keeps the last backup that passed. Restoring an older backup yourself does not change that: it says nothing about the newer one. A new copy that nobody tested yet is not called bad: the tab says which copy did not restore.

## What gets deleted

Every hour, Sokmo deletes scheduled backups that are older than you chose. It deletes only files it made itself, by their exact name, and never looks for others in the bucket. These always stay:

- the last 3 good backups of a site, and the last one that passed a restore test
- a backup that a restore is reading
- backups that a person started
- backups of a site that you removed, or whose schedule is off
- all backups of a site while its backups or its restore tests fail, or while the last good one in the bucket of its schedule is older than 2 days

If the bucket does not answer, the backup stays in the list and Sokmo tries again later. It looks at these rules again each time before it deletes a file. A backup that you delete yourself goes in any case.

## Alerts

Every notification channel that hears "Site down" also hears these three. You can change that per channel under [Notifications](notifications.md).

| Event | When |
|---|---|
| Backup failed | The second try failed too |
| No recent backup | A site with a schedule has had no good backup for 2 days |
| Restore test failed | The newest backup of a site with a schedule [does not restore](#the-weekly-restore-test) |

You get one message when it starts and one when it works again, not one per night. When several sites fail together, one message names them. A panel that is off cannot send alerts.

## Back up now

Open a site, choose **Backups** and then **Back up now**. The site stays online.

- **A deploy goes first.** It stops a running backup of the same site, and the backup runs again after it. Only when a site uses that storage too and your other backups go elsewhere, it does not, and says why. If Sokmo cannot stop it, for example because the database server does not answer, the deploy ends before its first step: its migrations would wait for the backup and hold up the site. A rollback goes on, because it runs no migrations. If deploys stop it twice, it waits until the site had no deploy for 30 minutes.
- **One at a time.** A server makes one backup at a time. The next one waits.
- **The panel may restart** while a backup runs. The server goes on, and the panel looks for the result when it is back. It must be back within 24 hours.
- **The bucket has trouble?** Once the server has sent every part, it is free for the next backup. Sokmo tries to finish this one for up to 24 hours, and **Stop** ends it. If the bucket refuses the key, it fails after about 5 minutes and names the missing right.
- **Only whole backups count.** The panel completes the upload after `pg_dump`, `mysqldump` or `mariadb-dump` ended well, every part arrived and the size is right. A failed or stopped backup leaves no file in the bucket.

## MySQL and MariaDB

A database in MySQL or MariaDB has the same backups, on the site's own server or on a database server. A few things are different:

- **From one moment, without locks.** The backup shows every table as it was when it began, and the app goes on. Both programs can do that only for tables in **InnoDB**, the usual kind. Tables of another kind are named in the details of the copy: what the app wrote during the backup may be there in part. `ALTER TABLE … ENGINE = InnoDB` solves it.
- **A migration in the middle** of a backup can end it with "A table was changed while the backup ran". The schedule tries again 10 minutes later. Deploys through Sokmo stop the backup first.
- **Routines, triggers, views and events** are in it, without the name of the login that made them, so it can be read on a server where that login does not exist.
- **Bringing it back** is by hand for now. Sokmo tests the copies, but it cannot put one in the place of the database yet. **Restore by hand** on the page shows the steps.
- **The test** reads it with a login that can only reach the temporary database, so nothing in a backup can change another one. Events are left out of a test, because the program would run them.
- **The version** stands on each copy, such as MySQL 9.7.4 or MariaDB 12.3.2. A backup of 9.7 cannot be tested on a server with 8.4, and one of 12.3 not on a server with 11.8. A backup of one program is never read by the other.
- **Slow uploads.** From sokmo-agent 0.22.0, before starting `mariadb-dump` the agent raises MariaDB's global
  `net_write_timeout` to 21,600 seconds (six hours) if it is lower. New connections inherit the setting.
  The agent leaves it raised so another dump starting at the same time gets the longer wait too.
  If it cannot read or change the setting, it starts the dump anyway. A slow upload can then interrupt it.
- **Old rows** of tables with system versioning are in a backup of MariaDB too.
- **Room for a test:** as much as the database has now, or 8 times the backup if that is more, and 0.5 GB.

Sokmo does not back up a database in SQLite yet.

## The backup key

One key opens every backup of the team.

- Servers only have the public half. It can encrypt, but not decrypt.
- The panel keeps the private half, encrypted, so the owner can download it again.
- Every file also has a key of its own, closed inside it. The panel remembers a mark of that key when the backup is complete. A file that somebody put in its place later is not restored, and a server cannot pass off the file of another backup as its own. A new backup that does not open with your key counts as failed. For old ones that do not open, the Diary has a line with their sites and dates.
- **If the panel is lost,** the file you saved opens every backup.
- **If the panel and your file are both lost, nobody can open the backups.**

Anyone with this file and a backup can read your data. Each download is in the Diary.

## The app key

An app encrypts some fields with a key of its own, the `APP_KEY` in `shared/.env`: two-factor secrets, and everything that the app marks as encrypted. A backup has these fields as they are, so a restored database needs the same key. The first deploy makes it on the server, and Sokmo keeps a copy, encrypted.

The owner of the team can save it as a file. Open the site, choose **Backups**, open **Recovery keys** and press **Download app key**. The file `shop.example.com-app-key.txt` has the line `APP_KEY`, `APP_PREVIOUS_KEYS` if the site has older keys there, and `APP_CIPHER` if its environment names one. Keep it with your backup key. Each download is in the Diary, without the key.

- **If you change the key,** keep the old file too. A backup from before the change needs the old key.
- **If the server may have other keys,** or the app did not restart since you saved a change of these lines, **Recovery keys** and the file say which ones you get.
- **If `APP_KEY` points to another value** in `.env`, or is there twice with different values or one of them empty, there is no file. Write the key that the app uses under **Environment** first.
- **A site with SQLite** has no such button yet. Copy the lines from `shared/.env` on the server.
- **If somebody changed the key on the server by hand,** or you brought back an older copy of Sokmo, Sokmo sees the key of the server only the next time it writes the environment. Until then, the file can have the key from before.
- **If you remove the site,** its key is gone from Sokmo too. Download it first if you keep the backups.

## Who can do what

| | Viewer | Deployer | Admin | Owner |
|---|---|---|---|---|
| See the list | Yes | Yes | Yes | Yes |
| Start and stop a backup | | Yes | Yes | Yes |
| Start and stop a restore test | | Yes | Yes | Yes |
| Turn a schedule on, change it or turn it off | | Yes | Yes | Yes |
| Keep backups for a shorter time | | | Yes | Yes |
| Download and delete a backup | | | Yes | Yes |
| Restore, switch, go back and remove a copy | | | Yes | Yes |
| Download the key | | | | Yes |
| Download the app key of a site | | | | Yes |
| Copy Sokmo itself, download the recovery file | | | | Yes, of the panel's first team |

A shorter time deletes older backups, so it needs the same role as deleting one. Deleting a backup, keeping backups for a shorter time, downloading the key, an app key or the recovery file, switching to a restored database and removing one ask you to confirm who you are.

## Restore a backup

Open the site and choose **Backups**. **Restore** at the top takes the newest copy, and says up to when it holds your data. Did you lose something before that? Then the newest copy has the loss in it too: press **Choose an older copy**, and open one from the list or from its night.

Restoring from the panel works for PostgreSQL. A backup of [MySQL or MariaDB](#mysql-and-mariadb) you restore [by hand](#restore-by-hand) for now.

1. **Restore.** First you see what happens, and how much room there is on the server's disk now. If the server does not answer, the page says so here, and offers **By hand** and **Create a new site**. The room it needs has a reserve in it. Then the server makes a new database beside the one the site uses, fills it and counts every row. The site works on as before. You see each step with the time it took, and may stop it.
2. **Look.** Both databases stand side by side, with their sizes. If the number of tables differs, find out why first. To look at the data, use `psql` on the server of the database, as in step 4 of [Restore by hand](#postgresql-on-a-sokmo-server), with the restored name. From sokmo-agent 0.24.0, which is not out yet, a personal login can read it too: take one from **Database** and change only the database name in your usual connection to the restored name, such as `shop_restored_20261223_040506`. You can read tables, views and sequence values, even with a login added later. You cannot change the data or advance sequences. Weekly tests, copies made by an older agent and copies made when the live database was missing stay closed to personal logins.

   **On a separate database server**, use the same tunnel through the app server. Reading a kept copy this way needs agent 0.24.0 too, and PostgreSQL 16 or later. On 15 the tunnel reaches only the live database. Once it is out, the update of the database server's agent to 0.24.0 also opens this way for the sites that were connected before. The app's own login still reaches only the live database.
3. **Switch.** A line of time shows how much data will be missing, with the deploys since the backup. It asks once. Sokmo closes open connections so the two databases can change names. The app needs no new setting and has no database for a few seconds. Once the names change, the switch leaves new connections alone.
4. **Look at the site.** If something is wrong, choose **Go back to the old data**. It shows what will be missing then, and asks once. If all is well, **Remove the old one** to get its disk space back. It says how much that is.

What a switch means:

- **Newer data is missing.** The site no longer sees what the app saved after the backup. It is still in the old database until you remove that one. When you go back, what the app saved since the switch stays in the restored one.
- **Migrations.** If a deploy ran migrations after the backup, deploy again before you remove the old database. Sokmo looks at the latest 64 deploys that may have run one, of any release. It uses the start of the step or, for older steps without a time, the start of the deploy. A migration can finish even if the deploy later fails or rolls back. When the log confirms a missed migration, **Backups** reminds you until a deploy that started after the switch succeeds with its migration step. Switching back and forth without that deploy keeps the reminder. If you go back, deploy again to run any migrations the old database missed.
- **Jobs and sign-ins** in the database are those of the backup. Jobs that waited in the database at backup time can run again.
- **Uploaded files** are not in a backup, so they stay as they are now.
- **Redis** stays unchanged. If your site has Redis, the switch dialog warns that its cache can hold old answers and its queue can hold jobs for data that is gone.

Good to know:

- The old database is called `shop_before_20261223_050607`, the restored one before the switch `shop_restored_20261223_040506`. The time in these names, and in the name of a backup file, is in UTC. Nobody deletes them but you. A new restore needs the last copy removed first.
- The server needs free disk for a second copy. While the data goes in, Sokmo checks the free space about every five seconds, also when the database is busy with one long step. If less than 512 MiB remains, it stops the restore, removes the unfinished copy and says that the disk is too full.
- The backup may come from the same or an older PostgreSQL, not from a newer one.
- PostgreSQL extensions must be on the server. The panel names a missing one. One that only a superuser may add must be in the site's database already.
- A personal login can write only if you gave it that right. From agent 0.24.0, which is not out yet, it can write only in the live database. After a switch or **Go back to the old data**, live rights are then ready as soon as the names change. Sokmo then tries to open the other database for reading. If a lock, a change of owner or an extra write right such as `TRUNCATE` prevents that, the copy stays closed and the switch still succeeds. Check PostgreSQL locks, owners and grants on the server. Extra rights are still there when you go back. Removing the copy removes its grants. The app keeps its own login and rights.
- Rights that you gave other PostgreSQL users by hand are not in the restored database. Add them again.
- A server runs one backup or restore at a time. A restore test makes way for yours. During a switch Sokmo starts no new deploy, and a switch cannot start during a deploy. A rollback runs no migrations, so it goes on. A push waits until the switch is done, for about 4 hours. After that Sokmo tells you that it was not deployed, and you deploy it with **Deploy now**. A switch that could not start within a few minutes is called off, and nothing is changed.
- If the first answer to a backup or restore gets lost, the server may still be checking the request. Sokmo gives it three minutes from the start to recognise the job. For a backup, the upload stays open and a deploy may ask you to try again in a few minutes. During a switch, Sokmo keeps both database names and waits to learn which one the site uses.
- If Sokmo cannot reach the server during a restore, the server goes on, and Sokmo asks until it answers.
- After an update rolls back, the older version of Sokmo may be unable to read an unfinished restore. You can still use **Back up now**. Update Sokmo before starting another restore, test or deploy for that site.
- If the server restarts during a restore or a test, Sokmo removes the unfinished copy before it reports the result. If the database program is down, the copy can still take up space. Check that the program named in the message is running. Sokmo keeps asking, even for a test that has waited more than a day. The agent retries clean-up even after seven days and remembers a request to stop.
- Once the old job has stopped, agent 0.22.0 can accept PHP jobs and work on other database programs. The panel still queues backups on that server behind a restore or test for up to 13 hours from the time it sent the job. During a restore you requested, it can also refuse PHP changes and database installations for that time, even for another program. The message “busy with a backup” also covers a restore you requested. A test makes way for those changes. If the agent still needs to clean up when a job reaches it, it refuses backups and restores on the affected program. Check that program and retry the refused job.
- During a switch, either both names change or neither does. If a switch is cut off, the agent refuses further PostgreSQL backups and restores until it can check the result. Even if the record is lost and the job has ended, Sokmo starts no new deploy for that site until it knows which database is live. A rollback still works. Check PostgreSQL and the server connection, then follow the switch on **Backups**. If the server has databases with both names, `shop_before_…` and `shop_restored_…`, Sokmo cannot tell. Look at the data in both, and rename the one that somebody made by hand.
- If the database server is permanently lost, secure the backup, recovery keys, environment and uploaded files first. Create a replacement site with a new database and restore the backup by hand. Verify the data and move traffic to it. To reuse the old domain, remove the old site from **Settings** once Sokmo marks the server unreachable. Keep the database when removing the site. Removing the site deletes its files on a reachable app server. Remove a separate database server from Sokmo only after removing all sites that use it.
- If you delete a site and its database, the copy goes too. The first step shows it with its name, date and size. While a restore still runs, stop it or wait for it first. If you keep the database, it stays on the server as well.

**When a restore stops,** the panel says why. If the database program cannot start, does not answer, cannot read the site's database or cannot prepare or check the temporary copy, the backup stays untested. The same applies if the site's database is missing. Sokmo tries the weekly test again the next night.

| What you read | What to do |
|---|---|
| The server does not answer | Wait until it is back. If it is lost, create a new site on another server and [restore by hand](#restore-by-hand) |
| PostgreSQL, MySQL or MariaDB did not answer | Check the server page, then try again |
| The program is not running | An owner or admin can start it on the server page |
| The program is running but is not accepting connections | Check its log on the server, then try again |
| The program could not prepare a temporary database | Check its log on the server, then try again |
| The database of this site is not on the server any more | A restore test, MySQL and MariaDB need the site's database. [Put the backup back by hand](#restore-by-hand) |
| The database is missing | For PostgreSQL with sokmo-agent 0.22.0 or later: choose **Restore into a new database**, then switch. There is no old database to go back to. If the page asks for a newer agent, update it first |
| The database owner or the mark on the login does not match this site | Check that the site's PostgreSQL login owns the database and still has the mark Sokmo gave it |
| PostgreSQL, MySQL or MariaDB could not read the database of this site | Check the log of the database program on the server, then try again |
| The file is damaged or cut off | Restore an older backup |
| Made with another key | The backup is from another panel or team. [Restore it by hand](#restore-by-hand) with that key |
| The backup is no longer in the bucket | Someone or a rule of the bucket deleted it. Restore another one |
| Not enough free disk space | Make room or resize the server, then try again |
| Extensions are missing | Install them on the server, then try again |

## Restore by hand

For a lost server, a removed site, another computer, or when the panel is gone. You need the backup, your backup key, the [app key](#the-app-key) of the site, [age](https://age-encryption.org), which opens the backup, and the same database program in the same major version as the backup, or newer. The panel shows these commands with the right names: open the backup and choose **By hand**. You do not need the panel for them: the file in the bucket is the same one.

### PostgreSQL on a Sokmo server

Was the site removed or the server lost? Create a new site first. [Give it the old app key](#give-the-app-its-key) before its first deploy.

Replace `shop` with the name on the site's **Database** tab, including in `shop.dump`. The app's login has the same name. Keep the filename you downloaded.

1. Put the backup and `sokmo-backup-key.txt` in the folder `/root` of the server with the database. Sign in there as `root`, and install `age`:

   ```sh
   apt install age
   ```

2. Open the backup with your key:

   ```sh
   age --decrypt -i sokmo-backup-key.txt \
       -o shop.dump shop.example.com-20261222-020000.dump.age
   ```

3. Make a new database beside the one of the site, and restore into it. With `-O` and `--role`, all of it belongs to the login of the app:

   ```sh
   sudo -u postgres createdb -T template0 -E UTF8 -O shop shop_restored &&
       sudo -u postgres pg_restore --role=shop --no-owner --no-privileges --exit-on-error \
       -d shop_restored < shop.dump && echo RESTORED
   ```

   Run it as one command. Go on only if you see **RESTORED** at the end. Otherwise, do not switch.

   If the database already exists, the command changes nothing. Do not delete it. If `pg_restore` failed, [delete the unfinished copy](#delete-the-unfinished-copy), fix the error and start step 3 again.

4. Look at what came back. You see your tables, and the owner of each is `shop`:

   ```sh
   sudo -u postgres psql -P pager=off -d shop_restored -c '\dt+'
   ```

5. Check on the **Database** tab that the app uses this database. Give the app the restored database:

   ```sh
   sudo -u postgres psql -X -c 'ALTER ROLE "shop" NOLOGIN' \
       -c "SELECT count(pg_terminate_backend(pid, 5000)) AS closed FROM pg_stat_activity WHERE datname IN ('shop', 'shop_restored')" \
       -c 'SET LOCAL lock_timeout = 10000; ALTER DATABASE "shop" RENAME TO "shop_before"; ALTER DATABASE "shop_restored" RENAME TO "shop"; REVOKE ALL ON DATABASE "shop" FROM PUBLIC' \
       -c 'ALTER ROLE "shop" LOGIN'
   ```

   It stops the access of the app and closes its connections. Then the database of the site becomes `shop_before`, and the restored one becomes `shop`. The last line lets the app in again. The app needs no new setting, and Sokmo makes the next backup of the restored data.

   If either rename fails, both names stay the same. If the switch says that `shop_before` already exists, stop. It may belong to another site. Run `sudo -u postgres psql -X -c '\l'` to see who owns each database. Only treat `shop_before` as your old database if its owner is `shop`, the login of this app.

   If the names could not change because other users were connected, try again. If the switch or the way back stops halfway, run this to let the app in again:

   ```sh
   sudo -u postgres psql -X -c 'ALTER ROLE "shop" LOGIN'
   ```

6. Deploy the site, so that newer migrations run. Then sign in and look at your newest records.

7. If all is well, delete `shop.dump` and the key file from the server. The dump is not encrypted.

   Delete the old database only if the switch ran without an `ERROR` and the owner of `shop_before` is `shop`. Replace `<name_before>` with your full old database name, including `_before`. This deletes it for good.

   ```sh
   sudo -u postgres dropdb <name_before>
   ```

   Do that before you remove the site: PostgreSQL does not remove the login of a site that still owns another database.

Good to know:

- **Visitors** may see an error during the switch. To show them a maintenance page, run `php artisan down` before step 5 and `php artisan up` before the deploy in step 6. Run both in the folder of the site as its Linux user.
- **Only a file of your own.** What stands in the backup runs with all rights of PostgreSQL. Take the file that Sokmo made, from your own bucket.
- **A database on its own server:** run these commands there. Only `artisan` runs on the server of the app.
- Settings made with `ALTER DATABASE`, such as the search path, are not in the backup. Set them again, along with any rights you gave other PostgreSQL users.

#### Go back to the old data

This gives the site the database from before step 5. The restored one is then `shop_restored` again, with what the app wrote since, and nothing is deleted:

```sh
sudo -u postgres psql -X -c 'ALTER ROLE "shop" NOLOGIN' \
    -c "SELECT count(pg_terminate_backend(pid, 5000)) AS closed FROM pg_stat_activity WHERE datname IN ('shop', 'shop_before')" \
    -c 'SET LOCAL lock_timeout = 10000; ALTER DATABASE "shop" RENAME TO "shop_restored"; ALTER DATABASE "shop_before" RENAME TO "shop"' \
    -c 'ALTER ROLE "shop" LOGIN'
```

If a deploy ran after the switch, deploy again because the old database is missing those migrations.

#### Another encoding

The new database is in UTF-8, as those of Sokmo are. If the site's page says that its database is in another encoding, such as `SQL_ASCII`, write `-E SQL_ASCII --locale=C` with that name instead of `-E UTF8`.

#### Delete the unfinished copy

Only do this if step 3 made the copy and the restore failed. Never do it after a switch or a [way back](#go-back-to-the-old-data). The copy may hold new data.

Run `sudo -u postgres psql -X -c '\l'` first. Check that the owner is your site's login. Replace `<name_restored>` with the full name of your unfinished copy, including `_restored`. This deletes it for good.

```sh
sudo -u postgres dropdb <name_restored>
```

#### An extension that only a superuser may add

If step 3 says `permission denied to create extension "pgstattuple"`, install its package on the server if it has one. [Delete the unfinished copy](#delete-the-unfinished-copy) if you haven't already.

Repeat step 3 with the extension added first. Replace `shop` with the name on your site's **Database** tab.

```sh
sudo -u postgres createdb -T template0 -E UTF8 -O shop shop_restored &&
    sudo -u postgres psql -d shop_restored -c 'CREATE EXTENSION "pgstattuple"' &&
    sudo -u postgres pg_restore --role=shop --no-comments --no-owner --no-privileges --exit-on-error \
    -d shop_restored < shop.dump && echo RESTORED
```

Go on to step 4 only if you see **RESTORED** at the end. If the restore failed, [delete the unfinished copy](#delete-the-unfinished-copy), fix the error and try again.

`--no-comments` skips the superuser's extension comment and your table and column comments. For several extensions, repeat the line with `CREATE EXTENSION`.

### PostgreSQL on another computer

To look at the data without a site. Install `age` with `brew install age` on a Mac or `apt install age` on Ubuntu. Your own user must be a superuser of the PostgreSQL there:

```sh
age --decrypt -i sokmo-backup-key.txt \
    -o shop.dump shop.example.com-20261222-020000.dump.age
createdb -T template0 -E UTF8 shop_restored &&
    pg_restore --no-owner --no-privileges --exit-on-error \
    -d shop_restored shop.dump && echo RESTORED
```

Use the copy only if you see **RESTORED** at the end. The tables belong to you there. A Sokmo app could not read them. Delete `shop.dump` when you no longer need it.

### MySQL and MariaDB by hand

A backup of MySQL ends with `.sql.gz.age`. It needs MySQL of the same version (9.7 or 8.4) or a newer one:

```sh
age --decrypt -i sokmo-backup-key.txt -o restore.sql.gz shop.example.com-20261222-020000.sql.gz.age
mysql -e 'CREATE DATABASE `shop_restored` CHARACTER SET utf8mb4' &&
  gunzip -c restore.sql.gz | mysql --binary-mode shop_restored
```

**Never read the file into a database that you use.** It drops each table before it makes it again, so what was in there is gone. The `&&` takes care of that: when the name is taken, nothing is read.

On a Sokmo server, run `mysql` as `root`. The views, triggers, routines and events then belong to `root`, so give the login of the app rights on the new database before it uses them. MySQL begins to run the events at once. Delete `restore.sql.gz` when you no longer need it: it is not encrypted.

A backup of MariaDB ends the same way, and needs MariaDB of the same version (12.3 or 11.8) or a newer one. Use `mariadb` in place of `mysql` in these commands.

### Put MySQL or MariaDB data back into the app

The steps above leave the restored data in a database of its own. Do not point the app at that one: Sokmo would go on with backups of the old database. Put the data back under the old name instead. Check `shop_restored` first, and keep `restore.sql.gz` until the end. Do this in a `root` shell on the server, with the file in `/root`. `shop` stands for three names, and they can differ: the Linux user of the site, the site itself (its folder is `/home/shop/shop`), and the database, which is the last part of `DATABASE_URL` in the site's `shared/.env`:

1. Stop the app and save what is there now. Go on only when the last line is `SAVED`.

   ```sh
   set -o pipefail
   cd /home/shop/shop/current && sudo -u shop php artisan down &&
       mysqldump --single-transaction --routines --triggers --events \
           --no-tablespaces --set-gtid-purged=OFF shop | gzip > /root/before.part &&
       mv /root/before.part /root/before-restore.sql.gz && echo SAVED
   ```

2. Replace the database, and start the app. This deletes what is there, and only after it has read both files once. If a step fails, the app stays off.

   ```sh
   set -o pipefail
   cd /home/shop/shop/current &&
       gzip -t /root/before-restore.sql.gz /root/restore.sql.gz &&
       mysql -e 'DROP DATABASE `shop`; CREATE DATABASE `shop` CHARACTER SET utf8mb4' &&
       gunzip -c /root/restore.sql.gz | mysql --binary-mode shop &&
       sudo -u shop php artisan up
   ```

The app keeps its login, its password and its rights, because they belong to the name of the database. What was written after the backup is only in `before-restore.sql.gz`. To go back, do step 2 with that file in place of `restore.sql.gz`. When all is well, delete both files and `shop_restored`.

For MariaDB, use `mariadb-dump` with `--dump-history` in place of `--set-gtid-purged=OFF`, and `mariadb` in place of `mysql`. Without `--dump-history`, tables that keep their earlier rows lose them. When the database is on another server than the app, run `artisan` on the server of the app. An app without Laravel has to be stopped in another way.

### Give the app its key

The new database has fields that only the app key of the site can read. So the key comes before the first start of the app:

1. Open the file `shop.example.com-app-key.txt`. If you do not have it, download it from the panel. That works as long as the site is in the panel, also when its server is lost.
2. **For a site in Sokmo,** open the site, choose **Environment** and save `APP_KEY` with the value from the file. Do the same with `APP_PREVIOUS_KEYS` and `APP_CIPHER` if the file has them. For a new site, do this before the first deploy. Do not write them only into `shared/.env` on the server: Sokmo writes that file from **Environment**, and the next change there would take the other two away again.
3. **For an app without Sokmo,** put the lines into its `.env`, in place of the ones there.
4. Start the app, or deploy it. If it ran already, restart it.

Without this key the app starts, and most of the data is there. But it cannot read the encrypted fields: pages that need them show an error, and nobody can sign in with two-factor. If `APP_KEY` is empty, the first deploy makes a new key, and that one cannot read them either. The fields are still in the database: put the right key into `APP_KEY` and the new one into `APP_PREVIOUS_KEYS`, in the same place as above, and restart the app. Laravel 11 and later then read what either key encrypted. If you have no copy of the right key anywhere, nobody can read these fields again.

`age` may warn that a future quantum computer could open the file. The file uses the classic age key, because the `age` in Ubuntu 24.04 does not know the newer kind.

## Sokmo itself

When the panel's server is lost, nobody can manage your sites from the panel. Sites on other servers go on. Sites on the same server stop with it, and their databases come back from their own backups. Two things bring Sokmo back on a new server: a copy of its database in your storage, and a **recovery file** that you keep. Neither works alone. Only the owner of the panel, who is the owner of its first team, sees this card on **Backups** and can use it.

1. Press **Copy Sokmo every night**. The first copy starts at once.
2. Press **Download the file** and confirm who you are. Until then the page says **Almost safe**.
3. Look that the file is there, and keep it away from the bucket, such as in a password manager. Sokmo knows that it was downloaded, and not whether you still have it. Whoever has both has every secret of every team.

**The copy** is the whole database of the panel, without waiting jobs, sessions and the cache. It is encrypted before it leaves the server, and nothing of it is written to the disk there. After the upload Sokmo reads the file back from storage and compares it. Only a file that is the same counts. The name has the time in UTC and the version, such as `sokmo/panel/sokmo-20260102T031000Z-v0.2.0.dump.1a2b3c4d.age`. The eight characters before `.age` are different for each copy.

**The recovery file** has the key of these copies, the app key of the panel with its earlier keys and its cipher, the backup key of the first team, the name of the storage and the bucket, and the steps on one page. It also names the settings that you added to `/home/sokmo-panel/panel/shared/.env` or changed there, such as those of a [mail server](mail.md). Their values are not in it: keep them in a password manager. It does not have the access key of the storage, so sign in at your storage service to get to the bucket. The key of a team does not open these copies.

- If Sokmo could not read its settings, the card warns you that the file may be incomplete. You can still download it. Check the panel’s `.env` and download the file again when Sokmo can read it.
- Leave out the old database settings listed apart in the file. The copy goes into the database of the new server. For `SOKMO_PANEL_IP`, use the new server’s address or leave it out.
- Copies stay for 14 days, and always the last 3 good ones. While they fail, or while the newest is older than 2 days, none is deleted.
- When a night fails, Sokmo tries once more after 10 minutes. After that you get the alerts **Backup failed** and **No recent backup**, like for a site. The card says why, and has **Copy now**.
- With more than one storage connection you choose one, and **Change storage** sends new copies to another. The first copy there starts at once. Copies in the old one stay until they are too old.
- When the keys of the panel, the place of the copies or the names of your own settings change, the card says **Your recovery file is too old** and why. Press **Download the new file**.
- While a storage connection holds copies of Sokmo, you cannot remove it or change its bucket. No site can use it for its files. After a copy that broke off, this is so until Sokmo removed its parts, for three days at most.
- Backups of sites that were made after the copy are not known to a panel that comes back from it. They stay in your bucket.

Coming back is by hand for now, with the steps in the file. You need a new server with the version of Sokmo that is in the name of the copy. Work that ran or waited when the copy was made does not go on: Sokmo marks it as ended without a known result, and you look at the server before you start it again. The protection of a site stays as its server has it, until you press **Send these settings** on its **Protection** tab or change something there.

Keep the new server's database connections. Leave settings for a queue, sessions or cache outside that database out at first. An old queue can hold jobs that would run again. Before the restore begins, Sokmo checks that the chosen version links directly to `shared/.env` and can start with those settings.

**If the panel has a new address, no old passkey works.** Sign in with your password. If you cannot get in without the passkey, run `sudo sokmo-rescue <email> --second-factor` on the new server. The link that it prints [opens your account again](lost-sign-in.md).

**Check where pushes go.** In each team that uses GitHub, open **Connections > GitHub**. If the panel has a new address, GitHub may still send pushes to the old one. The page then shows both addresses, and says nothing when they are the same. Only when the restored panel replaces the old one should an owner or admin press **Send pushes here** and confirm. This stops pushes to the old address for every repository on that app. Leave the address alone when testing a backup.

## Removed sites and buckets

- Backups outlive their site. They stay under **Backups** until you delete them. The [app key](#the-app-key) does not: download it before you remove the site.
- While a storage connection holds backups or a schedule uses it, you cannot remove it. While it holds backups, you cannot change its endpoint or bucket either, only its keys.
- Until storage says that a file is gone, the backup stays on **Deleting**. Sokmo asks again within the hour, and then every 6 hours.
- If a bucket is gone for good, delete its backups with **Only remove it from this list**.
