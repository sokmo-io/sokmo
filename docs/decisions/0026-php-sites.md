# 0026: Laravel PHP sites

2026-12-22. Proposed, for [#4](https://github.com/sokmo-io/sokmo/issues/4). Numbers were measured on two test servers (Ubuntu 24.04 and 26.04, 2 CPU, 4 GB) with a bare Laravel 13 app.

**Decision.** A PHP site runs its own PHP-FPM, as its own systemd unit and Linux user, behind Caddy over a Unix socket that systemd holds open. Each site chooses its PHP version and can change it while live. GitHub Actions builds the release with `vendor` and the assets inside. Deploy, health check, rollback, workers, scheduler, environment and logs keep the names and steps they have today. Octane comes later.

## 1. How PHP runs

| | PHP-FPM (first) | Octane with FrankenPHP (later) |
|---|---|---|
| Which apps work | Every Laravel app | Apps with `laravel/octane` that keep no state between requests |
| One request runs out of memory | One process ends | Can stop the whole server ([known issue](https://github.com/php/frankenphp/blob/main/docs/known-issues.md)) |
| Fit with Sokmo | Needs a socket and a file server | Fits today's port and proxy |

- **One FPM per site,** `<site>-web.service`, in the same sandbox as Rust and Go sites. Status, restart, logs, memory limits and diagnosis then work the same.
- **The socket has its own unit,** `<site>-web.socket`, open to Caddy only. FastCGI has no login, so a port would let any process run code. FPM takes the open socket over (`FPM_SOCKETS`), so visitors wait during a restart instead of getting an error. Stopping a site must stop both units, or the next visitor starts it again.
- **Static files.** Caddy serves them, so it must pass through the site's folders. File modes alone are not enough: a file with mode 644 would be open to it. So `releases` and `shared` carry a default ACL that denies Caddy, every new file inherits it, and only `public/` and `storage/app/public` allow reading. Over 15,515 paths Caddy could read only those two, also after the app made its files world-readable. It adds about 0.1 s to a deploy.
- **Links.** Caddy follows a link in `public/` to any file it may read itself, and that includes the private keys of every site's certificate. ACLs do not cover those files. So PHP cannot make links: the units refuse `symlink`, also through `ln` and io_uring. Laravel makes its one link, `public/storage`, during a deploy, outside the units. **What stays open:** a command that runs as the site's user outside the units, such as an SSH login, can still make such a link. A deploy and a rollback refuse a release with a link out of the site, in any folder, because PHP can move a link into `public/`. They look again after `storage:link`, right before the switch.

## 2. PHP versions

| PHP | Security fixes until | Ubuntu 24.04 | Ubuntu 26.04 | packages.sury.org, both |
|---|---|---|---|---|
| 8.3 | 31 Dec 2027 | yes | no | 8.3.38 |
| 8.4 | 31 Dec 2028 | no | no | 8.4.29 |
| 8.5 (default) | 31 Dec 2029 | no | yes | 8.5.14 |
| 8.6 | 31 Dec 2030 | no | no | 8.6.1 |

Dates are from [php.net](https://www.php.net/supported-versions.php), packages from the apt indexes on 22 December. Laravel 13 needs 8.3 or newer.

- **One source: [packages.sury.org](https://deb.sury.org/),** by the maintainer of Debian's PHP packages. Ubuntu alone would give one version per server. The older Launchpad PPA is frozen.
- **Trust.** The agent carries the public key; it expires in February 2028. An apt pin lets in only `php8.*`, `php-common` and `libpcre2-*`, which PHP needs newer than Ubuntu's.
- **Only when needed.** The agent installs a version when the first site asks for it, as a job ([#172](https://github.com/sokmo-io/sokmo/issues/172)). It takes 30 to 40 seconds and 30 to 40 MB. The package's own FPM service is masked.
- **MySQL too.** The `mysql` extension is installed with the others, although Sokmo sets up only PostgreSQL. An app may use its own MySQL server elsewhere, and without the extension it could not connect.
- **ACLs** need `setfacl`, which neither Ubuntu version has by default. The install brings Ubuntu's `acl` package.
- **Updates** come through unattended-upgrades. Running sites keep the old PHP until the agent reloads them and restarts their workers. It finds them by the deleted files they still use.
- **Removal.** The server page offers it when no site's units and no running process use the version. The agent checks again and refuses otherwise. It and `site apply` share a lock, so a new site cannot slip in between the check and the removal. Never by itself, so going back stays quick. The settings of a site offer it too, after a change that failed, for a version that came with that try and that nothing uses.

## 3. Build

The workflow runs on GitHub (0005): `composer install --no-dev --prefer-dist --optimize-autoloader`, `npm run build`, one `release.tar.gz`. Private packages use a `COMPOSER_AUTH` secret in GitHub; Sokmo never sees it.

`PHP_VERSION` in the workflow names the version, as `BINARY_NAME` does for Rust and Go. The same lock file gave an identical `vendor` with 8.4 and 8.5, so another version there is a warning, not a stop: "This site runs PHP 8.5, but `.github/workflows/sokmo.yml` builds with 8.4. Change `PHP_VERSION` to 8.5." What does stop a deploy or a rollback, before it migrates, is a release that needs a newer PHP or an extension the server lacks.

## 4. Deploy, and back

1. Download; link `.env` and `storage`; check PHP and its extensions.
2. `artisan migrate --force`, then `artisan optimize` and `storage:link` in the new release. A failure stops here, and the old release still serves.
3. Try the release beside the live one (agent 0.16.0). If it does not answer, stop here.
4. Switch `current`. Caddy resolves the link for each request, so no answer mixed two releases.
5. Restart the workers, `schedule:interrupt`, health check.
6. Reload FPM when it has to, to empty OPcache of old releases. An agent before 0.19.0 does it at each deploy.

- **The reload** lost no request, also ten times in 20 seconds; the longest wait was about 1 second. Running requests get 10 seconds. A longer one is cut off with a 502, and others wait up to those 10 seconds.
- **Why reload at all.** Each release adds about 13 MB to OPcache. When it is full, new code runs uncached: pages took 150 ms instead of 9.
- **Why not at each deploy** ([#1108](https://github.com/sokmo-io/sokmo/issues/1108)). PHP then compiles the release twice while visitors wait: after the switch and again after the reload. See "Nobody waits for the compiler" below.
- **Environment.** Laravel does not read `.env` once its configuration is cached. Saving the environment, and a rollback, run `optimize` again in the release that will serve, then reload.
- **Compiled views** go in the release, not in shared `storage`: `view:cache` first deletes every compiled view.
- **What `optimize` misses.** It stops on a bad config file or a double route name. A view with broken PHP, or a package's own step that fails, still ends as "DONE". The trial finds those that the health page meets, before visitors do.
- **A failed step after a migration** does not undo the migration, as for Rust and Go. A failed trial says this when migrations ran.

**The trial** is the second PHP-FPM of section 5, with one process and a socket of its own.

- **What two releases share** is what they share in every deploy between the migration and the switch: the database, Redis, sessions and `storage`. The trial only asks for the health page. Compiled views, cached configuration and routes are inside each release. Workers and the scheduler stay on the live release.
- **It warms nothing in the live PHP-FPM.** Two FPM masters do not share OPcache. That is a step of its own, below.
- **What it costs,** measured with a small Laravel app under load in two runs on 25 December 2026. No visitor lost a request.

  | | Ubuntu 24.04, Caddy | Ubuntu 26.04, Nginx |
  |---|---|---|
  | A good trial | 2.2 to 3.1 s | 2.6 to 3.6 s |
  | A failing one | 18 to 26 s | 18 to 26 s |
  | Memory (PSS) at most | 35 to 38 MB | 36 MB |

- **Memory.** A trial needs 90 MB free, twice what Sokmo plans for a process of a large app. With less, the deploy goes on without it and says so. When memory runs out all the same, the kernel ends the trial first. That says nothing about the release, so the agent looks for such a kill before it ends the service, and the deploy goes on too.
- **Failed or not known.** Bad answers for 15 seconds fail the deploy. Good ones that are slow do not: each may take 10 seconds. A second FPM that does not start says nothing about the release, so the deploy goes on, and the check after the switch decides as before. When the connection breaks, the deploy stops, but the release gets no mark: a mark lets a later deploy delete it.
- **Why it failed** comes from the journal of the trial. The pool sends the errors of PHP to standard error, so nothing of them comes back over FastCGI.
- **Going back.** A person's rollback tries the kept release too. The rollback after a failed health check does not: the live release is already broken, and every second counts.
- **What it does not see:** other pages than the health page, the web server, the public address and the workers. The health check after the switch stays for those.
- **Deploying the live release again** runs `optimize` in the folder that serves, before the trial. A trial that fails then cannot bring the old cache back, and the deploy says so.
- **Known:** when the agent was killed during a trial, the next command of the site ends that trial while it holds the lock of the server. Commands of other sites can wait up to 15 seconds then. A change of PHP has the same.

### Nobody waits for the compiler

From agent 0.19.0 on, `site try` ends in the PHP-FPM that visitors use, before `current` moves. It asks three times for the health page of the new release, by the release's own path. Then PHP compiles the files of the new release that it has from the live one: those are what visitors use, and the health page needs only a part of them. So the code is ready when the first visitor comes. At the end of the deploy, `unit <id> refresh web` lets PHP go on, or reloads it and says why.

- **Only after a good trial.** Without one (too little memory, a second FPM that did not start) nobody knows what the release does, and in the PHP of the visitors it could take processes or memory from them. Such a deploy is as before: no question, and a reload.
- **Not beside APCu or preloaded files.** The trial has its own of both. In the PHP of the visitors the new release would write into the APCu of the live one, and would get the classes that the old release loaded at the start. So with APCu switched on, also when it is empty, or with `opcache.preload`, such a deploy is as before too.
- **Compiling runs nothing.** `/usr/lib/sokmo-php-cache/compile.php` uses `opcache_compile_file`. A file that cannot be compiled beside the others is left for the visitor who needs it, and the app's log says nothing about it. Compiled views are not in it, because their names differ in each release.
- **Visitors come first.** One question at a time, each only while half of the processes are free, and compiling gives the process back after a quarter of a second. When PHP is busy the agent asks again after a tenth of a second. All of it has 5 seconds. Also the questions how busy PHP is and what it holds count for that. What goes wrong here fails no deploy: visitors then wait as before, and the log says so. When the time ends in the middle of the files, the log says that PHP has a part of the release.
- **PHP says itself what it holds.** `look.php` beside it runs in the site's PHP-FPM and only the agent asks for it. The site could change the answer and would harm only itself. An answer that cannot be read means a reload.
- **PHP reloads when**

  | Reason | Why |
  |---|---|
  | It did not get the live release before its visitors, or started again since | Nobody knows what it holds |
  | Settings, the pool or the unit are newer than its start, or an update replaced its files | Only a start reads them |
  | OPcache is full, or has no room for twice the largest release | The next release must fit beside this one |
  | Older releases take more than a tenth of the server's memory, shared by all PHP sites | 1 GB with one site: 95 MB, about 6 releases of a small app. 4 GB with 40 sites: 10 MB, so nearly each deploy reloads |
  | A file outside of the releases changed, such as PHP code in `storage` | PHP does not look for changed files |
  | The app loads code through `current` | PHP keeps where that led |
  | Preload, JIT or APCu | They keep something of the old release |
  | Anything cannot be read, or PHP stays busy | Not sure |

- **A folder that comes back** (the same release again, one that was deleted, a kept one) is one that PHP can know with its old files. Then it reloads before the switch, so nobody gets them. A reload is only a signal, so the agent waits up to 2 seconds until PHP says a new start, and then goes on. When the reload fails, the release does not go live: it is the only thing here that ends a deploy. The agent keeps a list of the releases that PHP can know (`/var/lib/sokmo/sites/<id>.given`) until a reload that worked, for a PHP that is too busy to say it. Without such a list, as at the first deploy with this agent, a busy PHP reloads before the switch too. The live release again, a rollback and a saved environment always end with a reload.
- **The limits** come from a small Laravel app with PHP 8.5: 13.2 MB and 887 names for each release, 18 releases in 256 MB. From the 19th on, pages took 95 to 212 ms instead of 8 to 10.
- **Measured** with the login page of the React starter kit, 12 requests a second and ten deploys in a row, on servers with 4 GB. The longest wait from the switch on went from 1.3–2.6 s to 0.1–0.3 s with two processors, and from 2.9–6.1 s to 0.1–1.1 s with one. The step before the switch takes 0.6 s longer, or 1 s with one processor. One release took 16 MB, so PHP went on 12 times and reloaded at the 13th deploy. At a reload visitors wait once, as before. The first or second deploy after an update of the two scripts has one too, because to PHP they are changed files.
- **Known:** code that itself asks where `current` leads can get the old release for up to 2 minutes, because PHP keeps the answer that long. Before, the reload ended that. The highest number of busy processes on the page of a site counts since the last reload, which can now be longer ago.

## 5. Changing the version of a live site

1. Install the version. Ask the live site for its health page: a site that is already broken is refused, or the new version would get the blame. Check the running release: Composer's own `platform_check.php`, then each `ext-*` its packages need.
2. **Trial:** start a second FPM with the new version on its own socket and ask it for the health page. The live site is not touched.
3. Write the units with the new version, restart the web unit, check health three times, restart the workers.
4. If that fails, write the old units back and restart. The version is saved only at the end.
5. Count what still runs on the old version: web, workers, scheduler, and commands in a login session.

| Under load, 8 clients | Failed requests | Longest wait |
|---|---|---|
| Socket in its own unit, 8 changes (chosen) | 0 of 7,321 | 1.6 s |
| FPM makes its own socket, 8 changes | 24 of 7,460, all POST | 1.2 s |
| A bad version found by the trial | 0 | 0.1 s |
| The same found after the change | 86 and 117 | 1.4 s |

A change takes 1 to 2 seconds, after a trial of about 2. OPcache starts empty. The cached configuration stays: 8.4 and 8.5 wrote the same file. A worker finishes its job on the old version and takes the next on the new one. The scheduler follows at its next run. The other site on the server, on another version, was not affected.

- **Health** is asked on PHP-FPM's own socket, with the values Caddy would send. This needs no DNS and no certificate, and the trial has no other door. Only the answer 200 counts, as in a deploy.
- **The trial** runs as the site's user, in the sandbox of its web unit, with one process. It is bound to the job's unit, so it ends with the job, also when the job is killed.
- **Cut off in the middle.** Before the first unit file changes, a marker beside the site's record names the new version. Whoever comes next puts the old units back: systemd's call at the end of the job, the next command for the site, a new agent, or `sokmo-php-repair.service` at the next start of the server. If only the end was cut off, after the record was saved, the site stays on the new version.
- **Nothing overlaps.** A change holds a lock of its own for the site. Deploy, rollback, restart, settings and removal refuse meanwhile and say why; other sites do not wait. The other way round, a change refuses while a deploy or rollback of the site runs. Those are many commands, so each one leaves a time until which the next may come: 2 minutes, and 40 seconds after the last one.
- **A rollback after a change** stays on the new version. The kept release is checked and cached again with it before the switch. If it cannot run there, the rollback stops and says what is missing, and the live release keeps serving. To go back to such a release, change the version back first.
- **A site without a live release** cannot change its version, because there is nothing to try. Only its extensions can change (section 13).

### In the terminal

`php` typed in a site's folder is the site's version, elsewhere the one chosen for the server. A short shell program finds it. It adds about 3 ms in a site's folder and 2 ms elsewhere; PHP itself needs about 65 ms to start.

| Way | Why not, or why |
|---|---|
| Debian's `update-alternatives` alone | One version for the whole server, and by itself always the newest |
| A `PATH` or a link per Linux user | Two sites of one user can differ; cron, `sudo` and scripts have their own `PATH` |
| A list of folders and versions for the program | A second copy of the version, which a change and its undo would have to keep right |
| **A program behind `update-alternatives` that reads the site's unit file** (chosen) | One name for every way in, nothing to keep right, and a `php` put there by hand still comes first |

- **Shell, not Rust.** The agent's own binary cannot do it: its login may run it as root, so `php` inside it would be root for everyone with that login. A second binary would need its own place in the package, to save about 2 ms. The shell passes on arguments, input, signals and exit code, as it becomes PHP. It drops environment variables with names a shell cannot have, such as `A.B`.
- **By folder only.** `php /home/shop/shop/current/artisan` typed elsewhere runs on the server's version. A cron line needs `cd` first or the full name.

## 6. Workers and scheduler

- **Workers:** the same units, with `php8.5 artisan queue:work --max-time=3600`. A restart waited for the job in hand. systemd starts a worker again after a second, and waits longer after each crash, up to a minute. A worker that ended on purpose is not a crash ([#448](https://github.com/sokmo-io/sokmo/issues/448)): `sokmo-agent worker ended` sets the wait back when it ran for a minute or ended for its memory (exit code 12). Laravel also ends without an error when the database is away, so a quick end does not count. **Horizon** can run in their place: [0041](0041-horizon.md).
- **Scheduler:** the same timer, with `KillMode=process`. Without it systemd ended every `runInBackground()` task; with it they finished, also when the next run started meanwhile. Removing a site must end them with `systemctl kill --kill-whom=all`.

## 7. Caddy

In this order, inside one `route`: a path with a dotfile (except `/.well-known` itself) or any PHP file by name, also `/index.php`, gets 404; an existing file is served; everything else goes to `public/index.php`. So an uploaded PHP file never runs and is never shown. Uploads are limited to 64 MB unless the site has another value (section 11); a larger one gets 413. The app sees the visitor's address and HTTPS without a trusted-proxy setting.

## 8. Small servers

- **Pool:** `pm = static`: 4 processes on 1 GB, 8 on 2 GB, 16 from 4 GB. With `ondemand` or `dynamic`, 15 slow requests at once left `/up` waiting 5 to 11 seconds with room to spare; with `static` it took 0.03. The role's 31 database connections cover 16, 8 workers and the scheduler.
- **Many sites** ([#324](https://github.com/sokmo-io/sokmo/issues/324)): processes that always run are for as many sites as fit in half of the sites' memory: 2 on 1 GB, 6 on 2 GB, 8 on 4 GB, 17 on 8 GB. From one more on, all sites use `ondemand` with the same limit. On 4 GB, 40 quiet sites with 16 fixed processes each took 2.4 GB and 1.1 GB of swap, and one busy site answered 0.5 requests a second. With `ondemand` they took 1.2 GB, and it answered 62. The agent changes the pools when a PHP site comes or goes, with a reload: 1,655 requests during 12 changes, none lost.
- **Full:** the panel warns before a site more than three quarters of that memory can hold: 6 sites on 1 GB, 19 on 2 GB, 41 on 4 GB, 84 on 8 GB. It does not refuse, because small apps need less.
- **On the panel’s server** ([#493](https://github.com/sokmo-io/sokmo/issues/493)), the sites leave another 256 MiB for the panel. The database caches stay the same. On a 2 GB server reporting 1,963 MiB with PostgreSQL, that leaves 1,067 MiB for sites. Five PHP sites can keep their processes ready and the warning comes after 16. The check for another database program also keeps those 256 MiB free. **Tuning** shows this allowance separately. **Databases** shows what the panel uses now as part of the memory already kept.
- **OPcache:** 256 MB and 20,000 files, given to PHP-FPM on its command line, because a pool file cannot set them. A visit does not look for changed files: a release never changes, and after a deploy PHP reloads when it has to (section 4).
- **Memory:** 8 used processes took about 50 MB together, plus what each request holds. Real apps need more; PHP's own limit is 128 MB per request.
- **When all are busy,** requests wait, and so does `/up`. A second status socket still answers. Its queue length is always 0 on a Unix socket, so the agent reads that from `ss`. The diagnosis can then say "Every PHP process is busy".

## 9. What a person sees

Sokmo finds `composer.json` with `laravel/framework` and fills in **PHP version**: the newest, up to 8.5, that the app allows. There is no binary name and no port. The site's settings show the version, with **Change**. The baseline adds `DB_CONNECTION=pgsql` and `DB_URL`. If `.env.example` names MySQL, the page says: "Sokmo sets up PostgreSQL. To keep MySQL, choose no database and enter your own server." MySQL itself is [#50](https://github.com/sokmo-io/sokmo/issues/50).

The create page already recognises such an app (`src/services/recognise`). The version also has to fit every package in `composer.lock`, and the page names the package that holds it back, and extensions that section 2 does not install. A version in `config.platform.php` is the suggestion when it fits. The setup installs the version as its first step after the connection (`src/actions/php_versions.rs`).

## 10. The slices

1. **PHP on a server:** source, pin, install and remove, updates with a reload.
2. **Site files,** with a version per site: web, socket, pool, Caddy, ACLs, workers, scheduler.
3. **Deploy, rollback and environment.**
4. **Change the version** as in section 5, in the agent.
5. **The panel:** detection, create page, the version setting, workflow, baseline, commands and MCP.
6. **A sample app and the guide,** run on both Ubuntu versions.
7. **Diagnosis:** every process busy, wrong PHP version, missing extension.
8. **Values per site** (section 11).
9. **What was really used** (section 12).
10. **Extensions per site** (section 13).
11. Later: **Octane.** Horizon is in [0041](0041-horizon.md).

The first release is slices 1 to 7. Slices 1 to 5 are done, and the create page offers PHP. [Pitu](https://github.com/sokmo-io/pitu/issues/39) can serve Octane sites first, over HTTP. For FPM it needs a FastCGI client and the rules of section 7.

## 11. Values per site

Six values can differ for each site ([#316](https://github.com/sokmo-io/sokmo/issues/316)): `memory_limit`, `pm.max_children`, `pm`, `upload_max_filesize` with `post_max_size`, `max_execution_time` and `max_input_vars`. They are the ones an app runs into, and each works from the pool file.

- **Only a choice is stored,** in `sites.php_settings` and in the agent's record of the site. Everything else follows Sokmo's defaults, also when a later release changes them. Choosing the default again removes the choice.
- **Tried like a version** (section 5): the health page has to answer in a second PHP-FPM with the new values, then in the site itself. Otherwise the old values stay or come back. PHP-FPM restarts behind its socket, so visitors wait a moment and lose nothing. The workers have none of these values and go on. A change of only the limit for background work is not tried: it restarts the workers and nothing else.
- **The web server lets the same upload through,** so its file changes in the same step and goes back with it.
- **Too much memory is said, not refused.** The page counts processes × memory against the room that sites have on the server (section 8). Few apps use all of it at once. The defaults alone never warn.
- **For web pages only.** Workers, the scheduler and the terminal have none of these limits.
- **Background work has one of its own,** for the memory of one job or one scheduled command: 128 MB to 4 GB, and none by default. `php -d memory_limit=…` in the unit is not enough, because the scheduler starts each command as a new PHP without it. So the units of the workers and the scheduler name one more folder in `PHP_INI_SCAN_DIR`, after the one of the extensions, and give the number in `SOKMO_JOB_MEMORY`. The one file in that folder, `/usr/lib/sokmo-php-jobs/memory.ini`, is the same for every site and reads the number from there (tried with 8.3 to 8.6). So there is no file for each site that a change, an undo or a removal has to keep right. `php` started by a job keeps the limit; a terminal and web pages never have it.
- **A job above that limit** ends its worker at once, and the next job starts 2 seconds later (Ubuntu 26.04). Laravel tries the job again, or counts it as failed, after `retry_after`, 90 seconds by default. An app can still raise its own limit with `ini_set`. Without a limit, Laravel ends a worker after a job that left it above 128 MB, and it starts again within about a second (section 6).
- **System commands from web pages** can be blocked, with `disable_functions`: `exec`, `shell_exec`, `system`, `passthru`, `popen`, `proc_open` and `pcntl_exec`. It is off by default, because Laravel's `Process` and mail through sendmail need them. It makes an attack harder and is no wall: PHP's manual says that it can be circumvented. The wall is the site's own Linux user.
- **The most memory a request may ask for** is `max_memory_limit`, from PHP 8.5. An app that asks for more, or for no limit at all (`-1`), keeps its normal limit, although `ini_get` then reports the most (tried with 8.5.14 and 8.6.1, [#446](https://github.com/sokmo-io/sokmo/issues/446)). For a number PHP also gives a warning, which Laravel turns into an error; `-1` gets none. So a suggested limit always raises `memory_limit` with it. PHP-FPM sets the last line of the pool file first, and setting this value also moves `memory_limit`. So `memory_limit` always stands above it (tried with 8.5.14 and 8.6.1). On an older version the choice waits and nothing is written.
- **More PHP settings** is one list in the engine (`php/more.rs`), with ranges and defaults. The panel shows it, and the agent takes nothing else. A value is on it when it works from the pool file in 8.3 to 8.6 and an app can need it.
- **Not on that list:** `max_input_time`, because it does not count waiting for an upload on Linux. `realpath_cache_size`, because Laravel uses 0.2 of its 4 MB. The session values, because Laravel has its own sessions; they belong to plain PHP apps later. Where errors go, because Sokmo reads them there.
- **Not offered:** the time zone, because Laravel sets its own from `config/app.php`. OPcache and JIT, because a pool file cannot change them. `open_basedir`, because it costs 18 to 30% of the speed and each site has its own Linux user already.

## 12. What was really used

A limit is only a good one beside the number that the app needs. So the page shows the most of the last 7 days inside the line of each limit ([#316](https://github.com/sokmo-io/sokmo/issues/316)).

| Way | Why not, or why |
|---|---|
| Code in the app or an extension that measures | Changes how the app runs, and has to follow every PHP version |
| PHP-FPM's status page alone | Knows how many processes are busy, but the memory of a request only from PHP 8.4, and only of the last one of each process |
| The log of the web server | Knows sizes and times, not memory or PHP's own work, and has addresses of visitors |
| **PHP-FPM's own access log, in memory, counted and emptied every 5 minutes** (chosen) | Has time, processor, memory and size of every request on every version, and needs nothing in the app |

- **One line for each request has four numbers,** and never an address, a name or a visitor. It stands in `/run`, which is memory, for at most 5 minutes. What stays is a few numbers for each day, for 7 days, in `/var/lib/sokmo/php-usage.json`.
- **It costs little:** about 0.01 ms of processor time and 21 bytes for each request (PHP 8.5, 40,000 requests with and without it, in turns). A site with 1,000 requests a second holds about 6 MB until the next count.
- **The time limit counts PHP's own work,** not waiting for a database. So the page shows both: the work beside the limit, and how long the slowest request took.
- **Busy processes** come from the status page, which keeps the highest number since PHP-FPM started. It can be older than 7 days, and the page shows its date.
- **Limits that stopped a request** come from PHP's own messages in the journal: memory, time and form fields. That all processes were busy stands there too when they start on demand. When they always run, PHP-FPM never writes it, so the agent compares the highest number with the number of processes. An app that writes the same error to the same log does not count twice.
- **Only what happened since the values changed counts** for the warning. The agent keeps the values it counted with, and starts the failures again when they differ. It says since when it counts: values that changed and changed back between two counts stay unseen, so the panel then gives no number. The suggestion takes the next sensible value. When more memory does not fit the server, it also takes fewer processes, but never fewer than were busy at once.
- **The panel keeps one row for each site,** the newest answer. It does not grow. It asks with the check that runs every 5 minutes.
- **The folder belongs to the site,** so the agent follows no link there and reads only a file of the site's user. A site can falsify its own numbers, and nobody else's.
- **Not counted:** uploads that the web server refuses, and up to 5 minutes when the server restarts.

## 13. Extensions per site

Every site has the extensions of section 2. More can be added for one site ([#361](https://github.com/sokmo-io/sokmo/issues/361)). A package of Debian turns its extension on for every site of that PHP version, and that is what has to change.

| Way | Why not, or why |
|---|---|
| Turn it on for the whole version | Every site pays the memory, and a broken one stops all of them |
| `php_admin_value[extension]` in the pool file | Loads too late for many, and not in workers or the terminal |
| An own `php.ini` for each site | A copy that has to follow every update |
| **A folder for each site, added with `PHP_INI_SCAN_DIR=:<folder>`** (chosen) | PHP reads the usual files first and then this folder. The same line works in every unit and in a terminal |

- **One list in the engine** (`php/extensions.rs`) has the package, the name, the group and what each is for. The panel sends names from it, and nothing else reaches apt or a file. Whether a version has a package is asked from apt on the server.
- **A choice has its own folder:** `/etc/sokmo-php.d/<site>/<version>-<sum of the names>`, with links to Debian's own ini files. The units name the folder. So the trial reads the new one while the site reads the old one, and going back is only the old units again.
- **After an install the package is turned off for every site** with `phpdismod`, which Debian remembers through updates. Between the two, for a second or two, a PHP that starts just then has it too.
- **Tried like a version** (section 5), with one more question: PHP starts without an extension that does not load, and the health page can still answer. So PHP-FPM and the PHP of the workers say in the site's sandbox what they loaded (`php -m`), and all of the choice must be there. Workers restart too, because they have the extensions as well.
- **Before the first deploy** a site can have extensions, because its first migration may need one. PHP still has to load them.
- **Another version brings them along.** When the server cannot install one of them for it, the job is refused at its start, with the names.
- **The live release is asked before an extension goes** ([#595](https://github.com/sokmo-io/sokmo/issues/595)). The panel knows what the newest release asks for, and after a failed deploy that is not the live one. So the agent runs Composer's check of the live release with the extensions as they will be. Only one that goes away can stop the change, not one that the site lacked before. A check that gives no reason, such as one that was killed, stops it too.
- **Packages go when no site uses them,** within a minute or two, and only those that Sokmo installed. The list is in `/var/lib/sokmo/php-extensions.json`. What a person installed or turned on for the whole server stays as it is.
- **Xdebug and PCOV end by themselves,** after 5 minutes to 24 hours. The time is in the agent's record, and a timer on the server looks every minute, also after a restart and without the panel. There is no trial at the end: the site ran without them before, and a broken page must not keep them on. While a deploy runs, the end waits. More time only changes the record, so nothing restarts. The panel writes the end into the Diary when it next hears from the server, some minutes later.
- **Removing** one that another choice needs is refused, such as `msgpack` for `memcached`. When a package of the app needs it, the panel refuses: the agent would do it when asked. One that PHP does not load can always go, because the app runs without it already.
- **One that PHP does not load is tried again** with one press ([#405](https://github.com/sokmo-io/sokmo/issues/405)). Its package can be damaged, or fit another build of PHP. The agent first takes it out of the folder that the site reads, so that new files reach nobody before a trial. Then it installs the newest package over the old one and tries it like a new one, in a folder of its own (`<site>/trial`). When that fails, the site goes on without it until the next press.
- **A retry also starts when the health page does not answer,** because a missing extension can be the reason. The agent compares: the site has to answer 200, or exactly as badly as before. Otherwise the old state comes back. When it still answers badly, the page says that there is another cause.
- **Not offered:** Swoole, because it belongs to Octane. SQL Server's extension, because it needs a driver of Microsoft with a licence to accept.
- **The panel keeps only what somebody chose,** with the time when Xdebug or PCOV end. The agent's record of the site has them too, so a setup, a deploy or another version keeps them. When the two differ, the server's hourly answer counts. The panel sends names to add or to remove, never the whole list, so two people do not undo each other.
- **The list of sites is filtered by the server,** with `/sites?extension=imagick&php=changed`. It counts what somebody added, not what every site has, and leaves Xdebug and PCOV out once their time is over.
- **What the app needs** comes from the reading of its last deploy: `ext-*` in `composer.json` and in the packages of `composer.lock`, without the ones that a polyfill stands in for. Before the first reading the page says that it does not know.
- **What a server has** is asked once an hour and before each change. When a site has extensions of its own, it is asked about every 10 minutes, because an update can break one. One question takes about 0.9 s of processor time. The dialog for another version names what is missing there.
