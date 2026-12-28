# 0041: Laravel Horizon in the place of the workers

Accepted, 2026-12-28 ([#49](https://github.com/sokmo-io/sokmo/issues/49)). For a site with a [Redis](0040-redis-of-a-site.md) whose app has `laravel/horizon`.

## The choice

**Horizon runs in the unit of the site's first worker**, `<site>-worker@1.service`. Only the command in it changes. The other workers of the site stop before the file of the unit changes, and stay off. So a site never has both, also when the agent is killed in the middle. If the change fails, they start again. Everything that knows the workers goes on as it is: a deploy, a new environment, an update of PHP or Redis, the log, the diagnosis, the removal, and the order in which a server stops.

**Only the first worker can start Horizon.** All workers of a site share one file. After a power cut between the new file and the end of the others, systemd would start each of them with it. So the file has a condition (`ExecCondition`) that passes only for number 1. systemd passes over the others, which is no failure, and the next try turns them off.

**The live release decides at each start.** The unit looks for `vendor/laravel/horizon` in the folder of the live release. With it, Horizon starts. Without it, one usual worker starts and looks at the queues of the site. So a roll back to a release from before Horizon needs nothing else, and its jobs do not wait. The next deploy with Horizon starts it again. systemd chooses the folder once, and the look and the start both use it (`./artisan`). So a roll back between the two cannot start Horizon in a release that has none.

**The panel says whether a site has Horizon** (`horizon` in what it sends with the site), for PHP only. Without that word the files of a site are the same as before, to the byte. The panel always sends the whole wish for a site, and its own column for Horizon comes before 0.19.0 goes out, so a request without the word means the usual workers.

**The word stands beside the record**, in `/var/lib/sokmo/sites/<id>.horizon`, as `<id>.arrival` and `<id>.redis` do. An older agent refuses a record with a word that it does not know, and with it every site of the server. After a step back to 0.18.0 the sites work, and from the next restart of its workers on, a site with Horizon has the usual ones until the newer agent is back. The file has the owner of the site in it, so another site that gets the same number later does not get Horizon.

## How Horizon ends

From the source of 5.52:

- `php artisan horizon` is a parent. It starts one supervisor for each part of `config/horizon.php`, and that one starts the processes that work. A signal `SIGTERM` to the parent goes on to all of them, and each process ends after the job that it has.
- `horizon:terminate` does nothing else: it looks for the parent in Redis and sends it `SIGTERM`. So the unit does not need it, and stopping works when Redis is away.
- With `fast_termination` the parent does not wait for the others. systemd must then not take the end of the parent for the end of all. With `KillMode=control-group`, which the unit has, it waits until the last process has ended. With `KillMode=mixed` 4 of 4 running jobs were cut off.
- When the parent is killed, its supervisors see it and end. systemd waits for their jobs and starts Horizon again.
- They have 150 seconds, like the usual workers. A job that takes longer is cut off, and Laravel gives it out again after `retry_after`.

**`nice` works.** Horizon can make its processes wait for others. The sandbox of a worker refuses that call, and Horizon would end with an error at every start. The unit of a site with Horizon allows this one call. It can only lower the priority.

## What it takes

Measured with PHP 8.5 and small jobs, without counting shared memory twice:

| | Ubuntu 24.04 | Ubuntu 26.04 |
|---|---|---|
| One usual worker | 46 MB | 43 MB |
| Three usual workers | 121 MB | 124 MB |
| Horizon with 3 processes | 193 MB | 197 MB |
| Horizon with 5 processes | 264 MB | 269 MB |
| Horizon with 7 processes | 335 MB | 341 MB |

So Horizon takes about 90 MB for itself and 36 MB for each process. The file that comes with it allows 10 processes in production, which is about 450 MB.

## What a status says

`redis status` names what runs: Horizon, the usual worker, or nothing. It looks at the processes in the unit, so it needs neither the app nor its Redis. **Horizon without a process** means that `config/horizon.php` has nothing for the `APP_ENV` of the site. Horizon then runs without a word, and every job waits.

It also counts the jobs of each queue, and the keys that are not of the cache, the queues or Horizon. The names of those keys stay on the server. The names of queues do not, but only names that a worker of Sokmo could look at. A count has an end in time. When the time is up, or after a million other keys in one database, the answer says "at least".

## In the panel

**Only an app that has it hears of it.** The code of the live release says so. The usual workers stay the default, because most apps need nothing else. Sokmo keeps that answer with the site (`protection_code`), because the reading beside it is of the last deploy, and that can have failed. A release that nobody has read is "not known", never "has none".

**Three things come first**, and the panel names the one that is missing: the agent, a Redis of the site, and the queue in it. The way back needs none of them.

**The queue and Redis stay while Horizon does the jobs.** Without its queue, Horizon would only fail and start again. So a person chooses the usual workers first, and the server has to have them before anything moves. `sites.horizon_there` says that Horizon can still run on the server: it is true from the choice on, until a setup worked without it. A panel that is an older copy of itself learns it from the server when it asks about the Redis, and then sends a setup. A save of the environment asks for it too, in its own transaction, whichever key leads the queue away.

**An agent before 0.19.0 never gets the word.** Horizon counts in the version that a setup and a server need. The usual workers need no newer agent than before.

**A minute without a process is a warning.** Horizon needs a few seconds after a deploy. The panel keeps the time of the first look that saw nothing, for two minutes. It says which `APP_ENV` has no part in `config/horizon.php`, because that is the usual reason. A new `APP_ENV` that waits for a restart is not named, because Horizon still has the old one.

**A Redis that does not answer is not called stopped.** The agent waits five seconds, and a busy Redis can take longer. `redis status` says `stopped` only when systemd says so.

## Turned down

- **A unit of its own.** Every place that knows the workers would have to know it too, and two units can run at the same time.
- **To choose the command in a deploy.** A roll back by hand, or a release that was cut off, would leave the wrong one. The start sees what is there.
- **`horizon:terminate` as the way to stop.** It needs Redis and a second PHP, for the same signal.

## Not yet

A Horizon that somebody paused looks like one that runs. A restart lets it go on.
