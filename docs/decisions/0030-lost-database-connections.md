# 0030: What a lost database connection may do

2026-12-23. For [#340](https://github.com/sokmo-io/sokmo/issues/340), with laravel-rust 0.5.

**Decision.** A write may be sent twice, so every write in the panel must be right when that happens. State and its message are saved in one transaction, work that a worker claims carries the ID of its claim, and no lock is without an end.

**Why.** Since 0.5 the framework reconnects and sends a query once more when the connection breaks. That heals a restart of PostgreSQL without an error on the page. But the connection can also break after PostgreSQL saved the write and before the answer arrived. Then the second try finds the work of the first: an insert makes a second row, and "take this deploy if it is still queued" finds it taken, by itself. There is no setting that turns this off.

## What the framework does

| | When the connection breaks |
|---|---|
| A query outside a transaction, of any kind | Sent once more, silently |
| `BEGIN` | Sent once more. Nothing was written yet |
| A query inside a transaction | An error, and nothing of the transaction is saved |
| `COMMIT` | An error, and nobody knows whether it was saved. What waits for the commit, such as a job to queue, does not happen |

## Our rules for new code

1. **State and its message in one transaction:** the site is down and the alert, the new channel and its line in the Diary. Use `notify(…).await?` in it, not `notify_quietly`, so a failure undoes both and the next check tries again.
2. **One row on its own:** `once(create!(…))` from `src/support/writes.rs`. It is a transaction of one query. `AuditLog::user`, `AuditLog::for_team` and `notifications::deliver` do this themselves. The same goes for a query that adds to a counter.
3. **A claim knows its own work.** The conditional update also writes an ID that only this worker knows, and `won(…)` looks for that ID when no row changed. Only the update writes it, so two workers never both win. Use the ID that is there, such as `job_id`. A transaction is not enough for a claim: after a lost `COMMIT` the work is taken and nobody does it.
4. **No lock without an end.** A job with `unique` has `unique_for`, longer than its timeout and a usual wait in its queue. When the queue can wait longer than that, something else must keep two from running at once. A migration removes the endless locks that an earlier version left behind.
5. **Nothing slow in a transaction:** no SSH, no HTTP, no job. Take rows in one order: servers, sites, then what belongs to a site, outages, messages.
6. **What a server already did is saved first, by itself.** The end of a deploy or a setup is an update of one row to fixed values, which may be sent twice. In one transaction with the Diary, a break would lose the result of work that is done, or do it again. What still has to be told is a mark in the same row, such as `told_at` or `to_tell`, and the check of each minute tells it. When a new try can change that row before the message is out, the message itself is saved with the end, in `owed_notices`. Work on a server that must follow is saved the same way: the login of a removed site stays in `open_database_logins` until its server says that it is closed.
7. **One by one in the checks of each minute.** A failure of one deploy, site or team is logged, and the next one still gets its turn.

`tests/panel/lost_answers.rs` ends the connection right after the commit, on a real PostgreSQL. A new kind of claim gets a test there.

## Messages

A message is saved with the state, and its job is queued after the commit. When the answer to the commit is lost, the message is there and its job is not. The recovery, which runs every minute, queues a message again that has waited 10 minutes for its first attempt, up to a day old. The job claims the message, so a message that is in the queue twice is sent once.

## What stays

The queue, the cache and the sessions are in the same database, and their queries belong to the framework. A transaction of ours cannot reach them.

| What is sent twice | What a person notices |
|---|---|
| Queuing a job | Nothing: the job is there twice, and the second finds the work taken |
| Taking a job from the queue | The job waits for a minute and then ends without running. A deploy stays "queued" until the recovery ends it after 100 minutes; a setup, a removal or a backup is ended by its own recovery and can be started again |
| Ending a job that failed | The job is missing in the list of failed jobs, and the recovery reports the work instead |
| Taking the lock of a job that must be there once | The job is not queued. "Retry setup" says that one is queued already, for up to 45 minutes. A check of a site or a server is left out for up to 5 minutes, and the upkeep of a server for up to 4 hours |
| Taking a lock for a deploy | "Another deploy is running", for up to 2 minutes |
| Using a code that works once (a passkey, the link back from GitHub) | "Try again" |
| Counting for a limit | One attempt counts as two |
| A scheduled task's lock | The task is left out until its lock ends: mostly 5 minutes, at most an hour |

After a lost `COMMIT` a page can show an error although the thing was saved. Loading the page again shows it. A deploy or another job that was saved this way has no job in the queue, so it stays "queued" until its recovery ends it. A snapshot of a server's load can be there twice, which the charts and alerts do not notice.

Not done:

- **Redis for the queue and the cache** would take these out of PostgreSQL. Its own behaviour after a lost connection was not studied.
- **A change in the framework:** a lock that knows its own owner, and queue writes in a transaction.
- **A unique key on `site_databases` (site, name).** Rows from before may be there twice, and the migration would stop on them. New rows are written once.
