# Redis for a site

Redis is a very fast memory beside your app. A database keeps things on the disk, and Redis keeps them in memory, so reading
them again takes almost no time. Your site works without it. Add it when your code uses it, or when pages have to work out the
same thing again and again.

You find it on the **Redis** tab of a site. It needs sokmo-agent 0.19.0, which your server installs by itself. Behind it runs
Valkey, a free program that speaks the same language. Your app sees no difference.

## What people use it for

An online shop is a good example. It can keep in Redis:

- **the list of best sellers**, so the shop works it out once and not for each visitor. This is a cache
- **the emails that still have to go out**, so the visitor does not wait for them. This is a queue
- **anything else the code wants**, such as who is online now, or how often a photo was seen

Sokmo sets where the cache, the queue and the sign-ins are. The rest is up to your code: it can use Redis at once, also when
none of the three is in it.

## With a new site

The form of a new site has a card **Redis**. Sokmo suggests **With Redis** when your code asks for it, such as
`laravel/horizon`, `predis/predis` or `ext-redis` in `composer.json`. Sokmo sets up the site first and adds Redis after
that. Cache and queue are both in Redis then. When it does not work, the site is there all the same, and its page **Redis**
says why.

You can paste your `.env` before that. What you set yourself stays, such as `QUEUE_CONNECTION=sync`. The queue also stays when
your database is somewhere else or already has jobs, because Sokmo leaves no job behind. The page **Redis** then says what
stayed and why.

With SQLite, the file of a new site is empty, so its queue begins in Redis. Sokmo cannot look into that file. If you copy your
own there before the first deploy, jobs that still wait in it stay in the file.

On a server with 1 GB, or one whose memory Sokmo has not read yet, Sokmo does not suggest Redis. You can choose it. Redis never
gets more memory than the form showed.

## Add it later

Press **Add Redis**. There is nothing to type. Sokmo installs it, writes the settings into the environment of the site, and
starts the app again. If the site does not answer afterwards, the old settings go back by themselves.

- **The cache** moves at once. It starts empty and fills by itself.
- **The queue** stays in the database at first. Move it when no job is waiting. Otherwise jobs would stay in the old place,
  where no worker looks for them. When Sokmo cannot tell for sure where your jobs are, the queue stays and the page says why.
  The name of your queue goes along, such as `emails`. If no worker looks at it, the page says so before the move. If your
  settings have a `REDIS_QUEUE_CONNECTION` with a name of your own, take that line out first: only your code knows where it leads.
  If a PHP queue gets its retry time from another setting, enter the seconds in `DB_QUEUE_RETRY_AFTER` before moving to Redis or
  `REDIS_QUEUE_RETRY_AFTER` before moving back. A value already set at the destination wins.
- **Sign-ins** stay in the database. In Redis they are faster, but when Redis is full it can sign people out.

Counters of the cache begin again at the moment it moves, such as how often somebody tried a password. A lock that a job holds
at that moment is not seen in the new place, so move the cache when little is going on. When the cache goes back to a place
where it was before, also because you remove Redis, older saved answers can come back until their time ends.
`php artisan cache:clear` after the move removes them.

### What Sokmo sets

The row **What Sokmo set** shows each line, before and after. A value that you chose is never replaced without asking you.
These are replaced because they are only Laravel's examples: `REDIS_HOST=127.0.0.1`, its port, and the login that belongs to it.
When you paste a `.env` later with the same examples, Sokmo leaves them out and says so. The value of a setting that you marked
as Secret is never shown there.

If your site has a Redis elsewhere, Sokmo leaves that one alone and adds none.

## How much memory it has

Redis has a limit, and you can change it at any time without a restart. All Redis on a server together may have an eighth of its
memory, so that the sites keep enough: 256 MB on a server with 2 GB. The PHP sites of the server get less memory when a site has
a Redis, and the PHP settings page counts it.

**When it is full**, Redis first drops what has an end time: saved answers, locks, and sign-ins if you keep them there. Jobs and
data without an end time stay. If nothing can go, Redis refuses new jobs and new data, and your app sees an error. The page turns
amber from 80%, and Sokmo sends one message: [Redis nearly full](notifications.md#when-redis-is-nearly-full).

## When the server does not answer

If the server is away for two hours during a change, Sokmo stops waiting. It does not guess how the change ended: it asks the
server every minute what is there. Until it knows, the page says so, the memory stays reserved, and nobody can change this Redis.

A server can also lose its power in the middle of the work. If Redis never ran, the page says that its setup is not finished: press
**Finish setup**, or remove it. If the server was deleting Redis, Sokmo finishes that by itself, and there is nothing to press.

## Who can open it

Only the site itself. It has no port, so nothing on the internet can reach it, and it needs no password. Sites that share a Linux
user can open each other's Redis, and the page names them.

To look inside, use the command under **Connect from my computer**. It works for people with an SSH key of the site. A program on
your computer cannot connect directly.

## Restarts and backups

Redis writes to the disk every second, so a restart of the server loses a second at most. **It is not in the backups of Sokmo.**
What you cannot lose belongs in the database.

## Take it away

**Remove Redis** asks once more, because everything in it is deleted, also what your code keeps there itself. It is refused while
jobs wait. If the site connects to this Redis and `QUEUE_CONNECTION`, `CACHE_STORE` or `SESSION_DRIVER` refers to another
key, enter the driver itself on **Environment** first. Sokmo writes the settings back before deleting Redis.

If you wrote its address into another setting of your own, such as `REPORTS_CACHE`, the page names that setting. Take it out first.

## Laravel Horizon

Horizon is a part of Laravel that runs the workers for you. It starts more when many jobs wait, and shows all of them on a page of
your app. You do not need it: every site has the usual workers, and they stay until you choose something else.

If the live release has `laravel/horizon` in its `composer.json`, **Settings** has the choice **Who does the jobs**, with **Usual
workers** and **Laravel Horizon**. Horizon needs three things first, and the page leads you to the one that is missing:

1. The server has sokmo-agent 0.19.0.
2. The site has Redis.
3. Its queue is in Redis.

**Name your environment in `config/horizon.php`.** Horizon takes the part under `environments` that has the name of your `APP_ENV`,
such as `production`. Without that part it runs and does nothing, so every job waits. The page **Queue** says so after a minute.

**It needs memory.** Horizon takes about 90 MB, and 40 MB more for each process. As it comes, it starts up to 10 processes: about
490 MB. On a small server, lower `maxProcesses`.

The number of processes and their queues stand in `config/horizon.php`, not in Sokmo. If you go back to a release without Horizon,
one usual worker does the jobs until a release has it again.

Before you move the queue out of Redis, or remove Redis, choose the usual workers in **Settings**. Until the server has them,
Sokmo also refuses a change on the page **Environment** that leads the queue elsewhere, such as another `QUEUE_CONNECTION` or
`REDIS_HOST`. Every other setting can change at any time.

## When a server cannot have one

- **Its agent is older than 0.19.0.** It gets the new one within a day, or at once with the command on the page.
- **It has too little memory left** beside the other Redis on it. The page says how much is free.
- **Your Laravel for Rust app is built without Redis.** Add the feature `redis` to `laravel-rust` in `Cargo.toml`, and deploy.
