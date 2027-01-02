# What your panel keeps

Everything is in the panel's own PostgreSQL. A panel with 20 servers and 400 sites must open its pages as fast after
years as on the first day, so every kind of data has a limit, or a reason not to have one. What leaves the panel is on
[What your panel sends out](connections.md).

| Data | Kept |
|---|---|
| Diary: who did what, and when | 1 year |
| Deploys, with the output of their steps | 1 year, and always the last 50 of each site and those of releases that are still on the server |
| Releases (which commit, when) | 1 year after their last deploy is gone. The live one and those on the server always stay |
| Builds on a server: memory, how they ended, who stopped one | As long as their deploy |
| Site moves, including the user, folder, database name, port, domains and PHP version of an installation left behind | Until the team is removed, even after the site is gone |
| Commands of a site and its sign-in for private packages, encrypted | Until somebody removes them. They go with the site |
| The commands that a deploy began with, encrypted | As long as the deploy, also after somebody removed them from the site: its log hides their lines |
| Backups | For the days you choose (7, 14, 30 or 90), and always the last 3 good ones. Copies you made yourself stay until you delete them |
| Failed and stopped backups | 1 year. They have no file |
| Copies of Sokmo itself, in your storage | 14 days, and always the last 3 good ones. A line of a failed one stays for 1 year, without a file |
| Restores, with their output | No limit. A person starts each one, so there are few |
| Weekly restore tests | 90 days, and always the last one of each site that passed, and the last one that did not restore until one passes. They have no output |
| Readings of a server: load, CPU, memory, disk | 7 days, one every 5 minutes |
| Installed updates and restarts of a server, with the sites that stopped | 1 year |
| Database programs of a server: version, memory, connections | The newest reading only, and the output of the last installation |
| Security of a server: ports, users, fingerprints and comments of keys | The newest look only, and since when each finding is there. Goes with the server |
| Risks that somebody accepted, with the reason and the name | No limit, also after their end. A person writes each one, so there are few. They go with the server |
| Changes on the page Tuning: which sites, how each one ended, who pressed. No addresses | No limit. A person starts each one, so there are few. They go with the server |
| Changes of the Redis of a site: who asked, how it ended, the names and new values of its lines. The lines that stood there before are encrypted, and gone when the change is over | No limit. A person starts each one, so there are few. They go with the site |
| Size of each PostgreSQL database | The newest reading only, one every hour |
| Checks of a site | The last 60, then one row for each hour for 30 days and one for each day for 90 days |
| What a protected site refused | Sums for each hour, for 90 days, without addresses. The server keeps the addresses for 14 days, at most 1,000 lines for a site. The log of the web server is emptied every 5 minutes |
| Addresses and pages that somebody allowed, with the name | Until somebody takes it back, at most 50 for a site. They go with the site |
| Outages | 30 days after they ended |
| Incidents on status pages | 90 days after they ended |
| Icons of sites | The newest one |
| Sent notifications | The last 100 of each channel, and those that wait for the end of quiet hours |
| Messages from GitHub | 30 days for the number and kind, to ignore repeats. A pending build and its message stay until Sokmo can queue it for all its sites |
| Pushes to the repository of a site: branch or tag, commit, time, and why one started nothing | 30 days, and at most the last 50 of each site. No commit message and no name or email address of a person. They go with the site |
| Background jobs that failed | 30 days |
| Sign-ins, with IP address and browser | 2 hours after the last use |
| Remembered browsers, with IP address | 30 days after the sign-in |
| Invitations, with the email address | The link works for 7 days. The invitation stays until it is accepted or taken back |
| Links that open an account again | They work for 15 minutes. Only a hash is stored, for a day at most |
| Access tokens | They work for as long as you chose. A token stays in the list until you remove it |
| Connected apps | Their keys until they expire. That an app was connected, and by whom, stays |
| Servers, sites, projects, people, keys | Until somebody removes them |

The clean-up runs once a day, in small steps, so it never blocks the panel for long. Backups are cleaned up every hour.
The files on your servers are not touched by it.

Sokmo does not back up databases in SQLite yet. Make your own copies of them.

Log lines of your apps are not in the panel. It reads them from the server when you look. A server keeps at most 500 MB
of them and deletes the oldest first.

## New sites on the server that runs Sokmo

Sokmo keeps one choice with this server. It accepts new sites by default. An owner or admin can turn **New sites**
off or back on in the server's settings. The Diary records who changed it and which way. Sites already there keep
running with the same settings, deploys and backups.

## How the Diary identifies a server

The Diary keeps the server's ID with its name. The link follows that ID even if the server is renamed. If the
server is removed, its entries stay in the Diary without a link. An older entry with only a name links to a
server only when exactly one server in the team has that name and it already existed when the entry was
written. A new server that takes the name of a removed one does not inherit its entries.

When a site goes down, **What changed before it** uses the same rule for the site's server and its database
server. It selects the last 100 relevant Diary entries and matches each request to the result on that server.
When setup starts automatically after a connection command, the Diary records who started it. If a server
confirms a database installation late, the result names the person who requested the job. A retry changes
that name only when Sokmo sends a new job. If the panel has no record of sending a job, the result says Sokmo.

## After a site is removed

Gone from the panel at once: the site, its settings and `.env`, its deploys, releases, checks, outages, incidents, icon,
and its place on status pages. Gone from the current server: its files, its workers, and its Linux user when no other site uses it.

What stays:

- **Installations left by a move.** The panel keeps the site identifiers, the names, the port and the domains in use, and the PHP version.
  The record contains no passwords or keys. Removing the site leaves these installations alone.
- **The database**, unless you choose to delete it too. It stays on its server with its login switched off. The logins that
  you made for people and tools are deleted in any case. The panel remembers its name, its domain and the day: the
  **Databases** page of the server lists it, and a new site gets another name, such as `shop_2`. A SQLite database is a file of the site, so it goes with the site.
- **Backups and restores.** Backups stay in your storage until you delete them under **Backups**.
- **The diary**, for a year: lines with the domain and who did it.
- **Alerts that were sent**, until newer ones push them out. Copies in Slack, email and other services are theirs.
- **Log lines on the server**, until newer ones push them out.

When its server does not answer, the panel only forgets the site, and its files stay. If the server answers again before
you confirm, nothing happens, and the dialog shows what would go now.

If deletion stops after another server has closed the database login, **Run setup** can bring the login back
as long as the site's own server has not begun removing the site. Once that server confirms it has begun,
choose **Retry deletion** to finish. If the server cannot say, both choices stay. If setup then finds that
removal has begun, the page tells you to finish deleting the site.

## When the database server’s answer is lost during removal

If the database server confirms that it closed the site’s login, Sokmo removes the logins for people and tools
from the panel too. This happens even if a later step of the removal fails.

If the answer is lost, the server may still have closed those logins. Run site setup again. When setup reopens
the site’s login, Sokmo asks the database server which personal logins can still sign in.

- **Gone** means the server confirmed that the login can no longer sign in. Sokmo writes a line in the Diary
  and keeps the name on the **Database** tab. An owner or admin can choose **Remove** and add the login again
  with the same name to get a new password. Sokmo never keeps the old one.
- **Not confirmed** means Sokmo could not check a login that was ready before. It may still work. An owner
  or admin can choose **Check again**. If the server has an older agent, update the agent on the server page
  first. Each successful site setup also checks these logins again.

An owner or admin can remove a login at any time, also before the site setup has run again.

## When you remove or add one database login

On the **Database** tab, choose **Remove** for the person or tool. If Sokmo cannot send the request, that
attempt changes nothing. If the server reports an error, the login may still work. If its answer is lost,
the login may still work, be closed or be gone. The Diary says what you asked for and that the server did
not confirm it. Choose **Remove** again. The name stays on the list until the server confirms removal.

If the server does not answer when you add a login, Sokmo tries to remove it. If the server confirms removal,
you can add it again. Otherwise the name stays under **Not finished**. Choose **Remove** before adding it again.

## After a server is removed

The panel forgets the server, its readings and its setup. Nothing on the server itself changes: it goes on running with
your sites, the agent and the panel's SSH key, until you delete it at its provider. Backups and diary lines stay as above.
The removal dialog lists the folders left by site moves. Removing the server leaves those folders on the machine
and clears the link to the server in the move history.

A server that no longer answers can be removed together with its sites. Then the panel forgets those too. If one of them
keeps its database on another server, Sokmo closes its login there. The data stays, but a site that still runs stops
working. The dialog names these sites first. While that server does not answer, Sokmo keeps the name of the login and the
domain and tries again. Both go when the login is closed, or with the server that has it.

## After a person leaves

Removing a person from a team, or leaving it, takes away their place in the team, their access tokens and connected apps
for it, the invitations they sent, and their SSH keys on its sites.

A database login that you made for them stays until you remove it on the page **Database** of the site. Without an SSH key
they cannot reach the database with it.

What stays:

- **The account**: name, email address, password (only as a hash), passkeys and SSH keys. Sokmo has no button yet to
  delete an account.
- **Their name** in the diary for a year, and beside the deploys, backups and restores they started for as long as those stay.

## How we keep it fast

- **A page reads what it shows.** `tests/history/large_history.rs` adds a year of history to the example team with 400 sites,
  opens every page eight times and counts the rows that PostgreSQL really read. A page that reads more than a few rows
  for each site fails the test, on every pull request. The count does not depend on how fast the machine is.
- **The same examples every time.** The fleet chooses sites, tokens and notification channels by their place
  in the example team. Earlier teams can use any number of IDs. The site in the history test has PHP extensions
  of its own so that the test includes the question about the server’s PHP packages.
- **Access is asked anew.** Each check of access reads the role of the person for itself; only the buttons of a page
  share one look. Leave that so: the question reads one row through an index, and a remembered role could outlive
  its change.
- **The newest row is found by time, through an index.** `ORDER BY id DESC LIMIT 1` looks harmless, but for a site
  without any rows PostgreSQL may walk back through the whole table. `latest_of_many` reads all rows of every parent.
  Use `src/models/newest.rs`, or `ORDER BY created_at DESC, id DESC` with an index that starts with the parent.
- **No partial index for a value that is sent as a parameter.** After five questions PostgreSQL may use one plan for all
  values, and that plan cannot use such an index.

To look at it yourself, in a local database of its own (about 2 GB, a million deploys):

```sh
cargo run -- db:seed old_fleet
```

The test lists each page with its question count, time and rows. It also prints the questions from the first
visit to a site’s Backups tab. The tab uses the site and storage names it already has. One question finds both
the smallest status page showing the site and the smallest published one for telling visitors.

```sh
cargo test --test history large_history -- --nocapture --test-threads 1
```
