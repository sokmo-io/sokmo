# 0040: A Redis for each site that wants one

Accepted, 2026-12-28 ([#49](https://github.com/sokmo-io/sokmo/issues/49)). How it works on the server: [architecture](../architecture.md#redis-of-a-site).

## The choice

**One Redis for each site, never one for all.** It runs as the user of the site, in a unit of its own, and opens only a socket in a folder that nobody else can enter. So it needs no password, no port and no rule of the firewall, and an app that breaks or fills its Redis cannot touch another one. A second Redis takes 3 MB at rest.

**The program is Valkey, from Ubuntu's own packages**: 7.2 on 24.04 and 9.0 on 26.04. It speaks the language of Redis, and apps and their drivers call it Redis. So do we, in every sentence a person reads. No new source and no new key come to the server. When another source on the server has a newer Valkey, or a newer part of it, the agent refuses and says that the source is the reason.

**A server where nobody asked has nothing of it.** The package comes with the first site that wants a Redis. The files of other sites stay the same.

**Choosing it needs nothing else.** One job installs, writes the settings, starts and asks. The same job again changes nothing, and after a cut it goes on.

## Memory

A person chooses one number, the limit. The rest follows from it:

| | For a limit of 64 MB |
|---|---|
| The kernel ends it at twice the limit and 32 MB, because it can hold its data twice while it writes its file anew | 160 MB |
| The PHP sites of the server leave twice the limit and 6 MB free | 134 MB |
| The disk needs three times the limit when it is set | 192 MB |

All limits of a server together are at most an eighth of its memory, and 64 MB on a server with 1 GB.

**When it is full, only keys with an end go** (`volatile-lru`): the cache, sessions and locks. A job has no end, so it is never thrown away. When jobs alone fill it, Redis refuses new ones, and the app sees an error. A larger limit counts at once, without a restart.

**A smaller limit than what must stay is refused**, and the old one stays. Otherwise the app could write nothing any more.

## Removal

**A Redis with jobs stays.** The app can dispatch a job at any moment, so a count alone is not enough. Redis takes no write while the agent counts and stops it. An app that got an answer for its job finds the job there, or the removal is refused. The cost: a request that dispatches a job at that moment waits for a fraction of a second and then gets an error, because its Redis is gone. When the agent is killed in between, its cleanup lets the writes go on. The pause ends after a minute in any case.

## What is on the disk

Each write is in its file after at most a second, so a crash loses at most that second. When the server loses its power, the file can end in zeros. Valkey would not start with them, so they go before each start. **Redis is not in the backups of Sokmo.** What an app cannot lose belongs in its database.

## Updates on Ubuntu 24.04

Repairs of Valkey come to `noble-updates` there and not always to `noble-security`. Automatic updates take only the second. So the agent raises `valkey-server` and `valkey-tools` from there once a day. This is the one place where the agent installs an update without a person, and [0027](0027-server-updates.md) says that it does not. It is narrow: only these two packages, only from Ubuntu, only where Sokmo installed them, and only when apt would change nothing else, not even finish a package that somebody left half installed. On 26.04 the package is in `main`, and automatic updates bring the repairs.

After an update the workers of the site end first, then Redis starts again, and then the workers. The app is without its Redis for about a second.

## Turned down

- **One Redis for all sites**, with a number or a prefix for each. Any app could read and empty the others, and one full cache would stop every queue.
- **Redis from its maker.** Another source and another key, for the same commands.
- **A Redis that somebody else installed.** Sokmo changes nothing there and says so. It does not know who uses it.

## In the panel

**It is for anything.** The app can use it for data of its own, so a site that keeps neither its cache nor its queue there is a normal one. Sokmo never calls it unused.

**Sign-ins stay in the database.** They have an end time, so a full Redis would throw them away and sign people out.

**The queue moves only when it is empty.** A job in the old place would wait there for ever.

**The example values of Laravel are nobody's choice.** `REDIS_HOST=127.0.0.1` and its login are replaced, and left out of a `.env` that somebody pastes. Any other value stays until a person agrees.

**A removal says what goes.** The server refuses it while there are jobs, but it cannot tell the app's own data from the rest. So the person has to agree to losing it.

## Not yet

Moving a queue that still has jobs, an alert before it is full, and a Redis on another server. Horizon can be the worker of such a site ([0041](0041-horizon.md)).
