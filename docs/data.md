# What Sokmo keeps, and for how long

Everything is in the panel's own PostgreSQL. A panel with 20 servers and 400 sites must open its pages as fast after
years as on the first day, so every kind of data has a limit, or a reason not to have one.

| Data | Kept |
|---|---|
| Diary | 1 year |
| Deploys, with the output of their steps | 1 year, and always the last 50 of each site and those of releases that are still on the server |
| Releases (which commit, when) | 1 year after their last deploy is gone. The live one and those on the server always stay |
| Backups | For the days you choose (7, 14, 30 or 90), and always the last 3 good ones. Copies you made yourself stay until you delete them |
| Failed and stopped backups | 1 year. They have no file |
| Restores, with their output | No limit. A person starts each one, so there are few |
| Weekly restore tests | 90 days, and always the last one of each site that passed. They have no output |
| Readings of a server: load, CPU, memory, disk | 7 days, one every 5 minutes |
| Checks of a site | The last 60, then one row for each hour for 30 days and one for each day for 90 days |
| Outages | 30 days after they ended |
| Incidents on status pages | 90 days after they ended |
| Sent notifications | The last 100 of each channel, and those that wait for the end of quiet hours |
| Messages from GitHub | 30 days. They are kept to ignore the same message twice |
| Background jobs that failed | 30 days |
| Sign-ins and remembered browsers | Until they expire |
| Servers, sites, projects, people, keys | Until somebody removes them |

The clean-up runs once a day, in small steps, so it never blocks the panel for long. Backups are cleaned up every hour.
The files on your servers are not touched by it.

## How we keep it fast

- **A page reads what it shows.** `tests/large_history.rs` adds a year of history to the example team with 400 sites,
  opens every page eight times and counts the rows that PostgreSQL really read. A page that reads more than a few rows
  for each site fails the test, on every pull request. The count does not depend on how fast the machine is.
- **The newest row is found by time, through an index.** `ORDER BY id DESC LIMIT 1` looks harmless, but for a site
  without any rows PostgreSQL may walk back through the whole table. `latest_of_many` reads all rows of every parent.
  Use `src/models/newest.rs`, or `ORDER BY created_at DESC, id DESC` with an index that starts with the parent.
- **No partial index for a value that is sent as a parameter.** After five questions PostgreSQL may use one plan for all
  values, and that plan cannot use such an index.

To look at it yourself, in a local database of its own (about 2 GB, a million deploys):

```sh
cargo run -- db:seed old_fleet
```

The list of pages, with their questions, time and rows:

```sh
cargo test --test large_history -- --nocapture --test-threads 1
```
