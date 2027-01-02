# 0027: Security updates for many servers, and new PHP versions

2026-12-22. Proposed, for [#222](https://github.com/sokmo-io/sokmo/issues/222) and [#223](https://github.com/sokmo-io/sokmo/issues/223).

**One exception since:** on Ubuntu 24.04 the agent raises the two packages of Valkey itself, see [0040](0040-redis-of-a-site.md).

**Decision.** Automatic updates stay on. Each server says what it has, what waits and which sites still run old files, and Sokmo never shows "up to date" without a fresh answer. "Update now" is a run over many servers: one first, then a quarter at a time. It does what the server would do by itself at night, checks every site, and halts at the first site that was up and is now down. The way back exists for PHP only.

How we know something is marked: **M** measured (today, or in [0026](0026-php-sites.md)), **D** documented or in the source code of others, **C** read in our code or calculated, **A** assumption, to be tested (section 11).

## 1. What happens today

| Step | When | |
|---|---|---|
| 1. PHP publishes a fix, and the PHP source builds it | 8.4.29 came out on 17 December. The source's index of 19 December has it | M |
| 2. The server reads the package lists | [Two timers a day](https://salsa.debian.org/apt-team/apt/-/blob/main/debian/apt-daily.timer), 6:00 and 18:00, each up to 12 hours late, but [only once per calendar day](https://salsa.debian.org/apt-team/apt/-/blob/main/debian/apt.systemd.daily) | D |
| 3. unattended-upgrades installs | [Once a day](https://salsa.debian.org/apt-team/apt/-/blob/main/debian/apt-daily-upgrade.timer), between 6:00 and 7:00 | D |
| 4. PHP sites reload, workers restart | An apt hook starts `php refresh`. It waits for dpkg, at most an hour. A worker first finishes its job | C |

**The delay on the server** (steps 2 and 3, C: 400,000 simulated fixes with these timers, which both Ubuntu versions ship; the server is on and apt works): half within 24 hours, 9 of 10 within 43, **at worst 55 hours**. The worst case is a fix that arrives just after midnight, right after the day's one look: day 2 looks only after its own install hour, and day 3 installs. The time the source needs comes on top.

Four things are wrong today:

1. **The count leaves out PHP and PostgreSQL. Confirmed.** `reboot-required.sh` takes `security_updates_pending` from Ubuntu's `apt-check`. Its `isSecurityUpgrade` accepts only fixed pairs of origin and archive, such as `Ubuntu` with `noble-security` (D: `apt_check.py` in update-notifier-common 3.192.68.2 and 3.207, for both Ubuntu versions). The other two sources call themselves `deb.sury.org` and `apt.postgresql.org` (M). Their fixes count as "other updates".
2. **An OpenSSL fix does not reach running PHP sites.** `Process::read` in the agent looks only for replaced files of PHP and `libpcre2`. PHP-FPM also loads Ubuntu's `libssl`, `libxml2` and `libcurl`, and our needrestart settings leave sites and PostgreSQL alone. A PHP site keeps the old library until its next deploy or restart (C).
3. **"Restart services" cannot help.** needrestart [lists every service](https://github.com/liske/needrestart/blob/master/README.batch.md), so we count sites and PostgreSQL. The command we offer, `needrestart -r a`, skips exactly those, because of our own settings (C, D).
4. **A broken source looks healthy.** With an expired key, apt [prints a warning and keeps the old lists](https://salsa.debian.org/apt-team/apt/-/blob/main/apt-pkg/acquire-item.cc). Its "success" script runs [as soon as one source worked](https://salsa.debian.org/apt-team/apt/-/blob/main/apt-pkg/update.cc) (D). No update waits, so all seems fine.

Also: at night all servers install in the same hour, with no first server and no check. That is a fair price for safety without a person, but "Update now" is the more careful way.

## 2. What proven tools do

| Tool | We take | We leave out |
|---|---|---|
| Kubernetes [rolling update](https://kubernetes.io/docs/concepts/workloads/controllers/deployment/) | At most 25% away at once; a bad rollout stops by itself; pause and resume; a deadline | Extra copies during the update: our sites have one server |
| Kubernetes [disruption budget](https://kubernetes.io/docs/tasks/run-application/configure-pdb/) | A rule on what may be away together (servers around one database) | Budgets a person has to write |
| [kured](https://kured.dev/docs/configuration/) | Restart one at a time, in a time window, only when Ubuntu's flag file asks; a blocker can hold it back | A lock in the cluster: our lock is a row in PostgreSQL |
| Ansible [`serial`](https://docs.ansible.com/ansible/latest/playbook_guide/playbooks_strategies.html) | Growing groups: 1, then a percentage | Free choice of group sizes |
| Ansible [`max_fail_percentage`](https://docs.ansible.com/ansible/latest/playbook_guide/playbooks_error_handling.html) | Abort between groups | A percentage: one broken site is enough |
| Ubuntu [phased updates](https://documentation.ubuntu.com/server/explanation/software/about-apt-upgrade-and-phased-updates/) | A small part first, the rest if nothing breaks | Days of waiting: Ubuntu does not phase security updates either |
| [unattended-upgrades](https://github.com/mvo5/unattended-upgrades) | The installer itself: its list of sources, small steps, a clean stop, repair of a cut-off dpkg | Its timing, for "Update now" |
| [needrestart](https://github.com/liske/needrestart) | Find processes that use replaced files | Letting it restart sites |
| Debian and Ubuntu trackers, [OSV](https://google.github.io/osv.dev/data/) | A check on our source of truth (section 3) | Using them live |

## 3. "Is this a security fix?"

Two questions, two sources. **What waits** comes from the server: its own signed package lists. **What it means** comes from php.net.

| Source | Result for PHP | Licence |
|---|---|---|
| **[php.net releases](https://www.php.net/releases/index.php?json&version=8.4&max=40)** (chosen) | A `security` tag for each release. All 9 releases of 8.4 that Debian links to a fixed weakness have it, and so does 8.4.29, which Debian did not list after 5 days (M) | [Free to view and download](https://www.php.net/copyright.php), rights reserved. We ship none of it; each panel keeps a version, a date and a yes or no (A: that this is fine) |
| [Debian tracker](https://security-tracker.debian.org/tracker/data/json) | Has 8.2, 8.4 and 8.6, but not 8.3 or 8.5. 103 MB (M) | None found |
| OSV | Depends on the list asked: for 8.4.28 the Bitnami list says **0 weaknesses**, the Debian list 16 (M). An empty answer looks like "safe" | Per source: Apache-2.0, CC-BY |
| [Ubuntu's data](https://documentation.ubuntu.com/security/security-updates/osv/) | Covers Ubuntu's own packages, not those of the PHP source | CC-BY-SA 4.0 |
| [PHP's advisories on GitHub](https://github.com/php/php-src/security/advisories) | Good, with severity, but the fixed versions are free text (M) | Not checked |
| A list in each Sokmo release | Late by one panel update | Ours |

**Rules**

- **Everything from these sources counts as waiting,** with or without a tag. The tag changes the words and the urgency, never whether we show it. So a wrong or missing tag cannot hide an update.
- **Every release in between counts.** A server on 8.4.24 misses the fixes of 8.4.26, also when the newest release has no tag.
- **php.net is ahead of the source:** "PHP 8.4.30 fixes a security problem. The package source does not have it yet." The server counts as behind.
- **php.net does not answer:** "An update waits. Sokmo could not check whether it fixes a security problem." The last known answer stays, with its date.
- **PostgreSQL:** every minor release counts as a security update. The project [advises](https://www.postgresql.org/support/versioning/) always running the newest.
- **Ubuntu:** the `-security` archive, as today.
- The panel asks every 6 hours, only for versions in use, and sends nothing about its servers. It can be turned off; the words above then say "not checked".

## 4. What a server reports

The agent gets one new command, `updates status`. It extends `InstalledPhp` with optional fields, which older panels ignore.

| Fact | How | Cost |
|---|---|---|
| Installed | `dpkg-query`, as today | small |
| Waiting, and from where | `apt-get -s upgrade` names the version and origin of each package. Runs after a look and after dpkg; the result is kept in a file | 1 to 2 s (A) |
| Looked at | For each source, the last time **that** source was read without any error (`APT::Update::Error-Mode=any`, as the PHP install does) | small |
| Still on old files | A main process that uses a deleted file under `/usr`. This replaces today's short list and covers OpenSSL | small |

- **A look every 3 hours,** at a fixed random minute, of all sources. The night's install then uses fresh lists: the worst case falls from 55 to 28 hours, half are done within 14 (C). Lost: Ubuntu's `"always"` setting, which still looks only twice a day at random times.
- **A site that was not reloaded** is named: "shop still runs the older PHP". We say "older" and give no number, because the kernel tells us only that the file was replaced. Lost: running the deleted program to ask its version, because root should not run a file that a site's process points to.
- **Rust and Go sites** that load a replaced library are named too, with "restart to use it". They restart without a gap only after [#173](https://github.com/sokmo-io/sokmo/issues/173).

**The state of a program on a server,** first match wins:

| State | When |
|---|---|
| Unknown | The server does not answer; or a source was not read for 48 hours; or the agent is too old to say |
| Behind | A newer version waits; or php.net names a newer security release; or a site uses old files; or a person keeps an old version |
| Up to date | None of these. Always shown with the time of the look |

## 5. The run

**What it installs.** The agent looks, then runs `unattended-upgrade`: the same sources and rules as at night, in a job ([#172](https://github.com/sokmo-io/sokmo/issues/172)) that outlives the panel. Lost: our own `apt-get install` with a list of packages, a second policy that would drift from the first; and "only PHP", one more choice while the night installs the rest anyway.

**Order**

| Rule | Reason | Lost |
|---|---|---|
| **The first server** is the one a person marked. Otherwise Sokmo suggests the server with the fewest sites that has a site that is up, runs the affected program, and hosts no shared database | A test needs a site that can fail, and few visitors who notice | Guessing from names such as "staging" |
| With both Ubuntu versions in the run, one first server of each, together | Their packages are built separately | One server for all |
| After the first: **watch for 10 minutes** | Finds crashes that come back, and full pools | Hours: the fix is urgent |
| Then groups of **25%**, rounded up, at most 10 | The default of Kubernetes. A mistake that shows late hits a quarter | Fixed groups of 3: 20 servers take over an hour |
| Up to 3 servers: one at a time, no groups shown | Nothing to choose | |
| **A database server never together with a server that uses it,** and after them | Its restart touches every site that uses it | "No two servers that share a database": 19 app servers with one database would go one by one, about 2 hours |
| Two servers of the same site never together, once [#10](https://github.com/sokmo-io/sokmo/issues/10) exists | One must stay up | |
| **The panel's own server** last and alone | Its PostgreSQL restarts too. The agent knows it by `sokmo-web.service` | Leaving it out: it needs the fix as well |

**Time for 20 servers:** 5 minutes each (A) and 2 minutes of checks per group: 1 + 5 + 5 + 5 + 4 servers are 15 + 4 × 7 = **43 minutes**. For 100 servers about 85.

**The check** that decides, for each site on the server and each site that uses its database:

1. *Before:* is it up? The rule of a deploy: 200 three times in a row within 30 seconds.
2. *After:* the same rule; no process on old files; the web unit and workers run.
3. The next two checks of the normal minute round pass too, before the next group starts.

A site that was already down is not judged. The page lists it as "was down before". A server where every site was down cannot be the first.

**The states.** One row per server, always in exactly one state.

```text
Run      running ⇄ paused        a person
         running → halted        a check or a rule; a person continues or ends it
         running, paused, halted → ended
         running → finished

Server   waiting → preparing → updating → checking → done
                 ↘ skipped      ↘ failed    ↘ broken
                 ↘ not reached
         done also means: nothing waited, so nothing changed
         not complete: something still waits, such as a package that asks about a changed file
         not touched: the run ended before its turn
```

- **Pause and stop** start no new server. A server that is updating always finishes, because a killed dpkg is worse than either version. The page says so: "2 servers finish first."
- **Safe to repeat.** A second run finds nothing waiting on finished servers and says "nothing to do" within seconds. The job ID is saved before it is sent, and an ID never runs twice (0025).
- **The panel restarts:** `updates.move-along` runs each minute, like backups. Each step is one `UPDATE … WHERE state = …`, so two workers cannot both take it. A panel update waits for the server at work, and no new one starts meanwhile.
- **Two people:** one run per team, enforced by a unique index. The second person sees the first run and who started it.
- **A deploy** on a server at work waits: "Waits for the updates of web-3." A running deploy goes first, and the server takes a later turn.
- **A backup or restore** is never cut off. The server takes a later turn. A person can skip it.
- **A server that does not answer** is tried again until the end of the run, then listed as "not reached". It never counts as done.
- **Rights:** owners and admins start, pause, continue and end. Everyone in the team can look. Over MCP: read only, with a link for the person.
- **The Diary:** start (who, which servers), each server's result with versions before and after, each pause, halt and way back.

**Tables**

| Table | Holds |
|---|---|
| `server_programs` | Per server and program (`php8.4`, `postgresql-18`, `openssl`, `kernel`, `other`): installed, waiting, origin, looked at, sites on old files, waiting since |
| `program_releases` | What php.net said: version, date, security, asked at |
| `update_runs` | Team, who, state, why halted, groups, times. Unique: one that is not over per team |
| `update_run_servers` | Run, server and its name, group, state, reason, job ID, versions before and after, each site before and after, last heard. Outlives the server |

`servers` gets one column: `updates_first`.

## 6. When something fails

| What | What happens | The run |
|---|---|---|
| A site was up and is down | "broken", with the site, the versions and a way back if it is PHP | Halts. The group at work finishes |
| Lost SSH in the middle of apt | The job goes on. The page says "Updating, last heard 14:03" | No new group. Halts after 40 minutes |
| Power cut in the middle of apt | The job is "interrupted". The panel sends one new job, which first repairs dpkg, as PHP jobs do now | Goes on if that works, else halts |
| Full disk | Checked first: 1 GB free on `/` (A). Nothing is changed | Server failed, the rest go on |
| Broken source, or its key expired | The look fails before anything is installed. "Unknown", with the reason | Halts if the first server or two in a group have it: it is not the server |
| Another program holds apt | Waits 10 minutes, then takes a later turn | Goes on |
| apt ends with an error | Repair, then "failed" | Halts |
| A package keeps waiting | "Not complete", with its name | Goes on |
| The app breaks only under real traffic | **Not found by `/up`.** The 10 minutes help a little. [#174](https://github.com/sokmo-io/sokmo/issues/174) will count errors of visitors, and this run will use it | Goes on |
| A site was red before | Not judged, and listed | Goes on |
| The panel itself is offline | It checks its own network first, as the site checks do | Waits, blames nobody |
| The server does not come back after a restart | "Not back after 10 minutes. Use the console of your provider." | Halts |

## 7. The way back

The PHP source deletes the old version at once: 8.4.28 answers 404 (M). So a copy must exist before the update.

- **After each look the agent keeps the packages of the installed PHP version,** downloaded and checked by apt while the source still has them. It keeps this version and the one before, about 7 MB each (M).
- **Go back** is offered when a site breaks. It is for one PHP version on one server, so **every site on that version goes back**. The dialog names them. The agent simulates first and refuses if apt would remove anything. Then it reloads and checks again.
- **It does not come again by itself:** an apt pin refuses only the broken version. The next release installs normally. Lost: `apt-mark hold`, which would also block the next fix.
- Until then the server is "behind": "Kept on PHP 8.4.28 by Alex. It has a known security problem."

| | Can we go back? |
|---|---|
| PHP and its extensions | Yes, from the first update after the agent has a copy |
| `libpcre2`, `php-common` | They stay new. PHP asks only for "this or newer" (M) |
| PostgreSQL | Not offered. [The project's archive](https://apt-archive.postgresql.org/) keeps every version, but we found no promise that an older minor release may open the same data. Repair forward |
| OpenSSL and other Ubuntu packages | Not offered. By hand, from [Ubuntu's snapshots](https://documentation.ubuntu.com/server/how-to/software/snapshot-service/) |
| Kernel | The previous one stays in the boot menu; it needs the provider's console |
| What an app did meanwhile: sent mail, changed data | **Never** |

## 8. Restarts

- **Which packages need one** is not our list. Ubuntu's own packages write `/run/reboot-required`. We found it in the kernel's hook, `libc6` and `dbus`; `libssl3t64` does not have it (M, 24.04). PHP, OpenSSL and PostgreSQL never need a server restart, only their own.
- **After the updates** the run says: "6 servers need a restart for the kernel." One suggestion: **tonight from 03:30, one at a time**. The other choice is now, one at a time. Database servers go last, alone.
- **Proof of a restart:** the boot ID changed, the kernel is the new one, and the check of section 5 passes. Then the next server starts.
- **How long:** the page shows how long the last restart of that server took. Before the first, "usually about a minute" (A). At 5 minutes per server, 20 servers end at about 05:10.
- **Today's automatic restart** happens at 03:30 on every server that has it on, also on a database and its app servers together. The agent will set a different minute for each server between 03:30 and 05:00. That needs no panel.

## 9. A new PHP or Laravel version

**What would have broken us**

| | Change | Effect on Sokmo |
|---|---|---|
| 8.4 → 8.5 | [OPcache is part of PHP](https://github.com/php/php-src/blob/PHP-8.5/UPGRADING); there is no `php8.5-opcache` (M) | The install would fail. `packages()` handles it |
| 8.4 → 8.5 | `disable_classes` is gone | None: we do not set it |
| 8.5 → 8.6 | [Safer session defaults](https://github.com/php/php-src/blob/PHP-8.6/UPGRADING): strict mode, HttpOnly, SameSite=Lax | None for us. An app with plain PHP sessions can notice. The version page says so |
| All | All four need a newer `libpcre2` than either Ubuntu version has (M) | The pin lets it in. A **new** library would stop the install; the weekly job finds that |

All 13 packages exist for 8.5 and 8.6 on both Ubuntu versions, `redis` included, and all 14 for 8.3 and 8.4 (M).

**The routine for PHP**

1. **Weekly, in CI:** on `ubuntu-24.04` and `ubuntu-26.04` runners, install the newest PHP the source has, also a test version. Run the sample app: install, deploy, rollback, workers, scheduler, change of version and back. Also compare the package list, the libraries against the pin, and warnings of PHP-FPM about our settings. A failure opens one issue, not one per week.
2. **Release day:** one small change with the version, its dates, its packages and the oldest agent that knows it. Then a new agent and a new panel.
3. **Within a day** servers install the agent. In the panel: "PHP 8.7 needs sokmo-agent 0.15.0. This server has 0.14.2. **Update the agent**."
4. **A guide** in `docs/`, written by doing it for 8.7.

**The routine for Laravel on PHP** ([#787](https://github.com/sokmo-io/sokmo/issues/787))

1. **Weekly**, check the [Laravel support policy](https://laravel.com/docs/13.x/releases#support-policy) for a new major version or a changed date. Check the release notes of the newest major too. Use the last day of **security** fixes. Leave the date unknown until Laravel publishes it.
2. **On release day**, add the major and its last day to `LARAVEL` in `crates/sokmo-engine/src/php.rs`, newest last. Update the policy link and the [table of supported versions](../supported-versions.md#laravel-on-php) in the same change. Keep older dates for sites still on those versions. A change of date follows the same steps. Only the panel needs a release.
3. **Before publishing**, test the day before, the last day and the day after. Check the suggested upgrade and move the unknown-version test to a later major. Deploy the sample app with the new version in `composer.lock`. Check that the site shows the new date and leaves **No more security fixes**. Without the lock file neither page should give a warning.

**Old and new together.** Servers update the agent by themselves; the panel waits for a person. So a new agent with an old panel is the normal case, and today it breaks: `PhpVersion` accepts only known versions, so a single "8.7" makes the whole answer of `php status` unreadable (C). An old panel must skip what it does not know and say "1 version this panel does not know". The same goes for new words in a job's status. This cannot be repaired later in panels that are already installed.

**States.** The dates are in the engine, from [php.net](https://www.php.net/releases/states.php). Only "suggested" is our judgement.

| State | Today | When |
|---|---|---|
| New | 8.6 | From its release |
| Suggested | 8.5 | One version. The newest that Laravel and all our extensions support, 3 months after its release (A) |
| Supported | 8.4 | Offered, no note |
| Security fixes only | 8.3 | "PHP 8.3 gets no security fixes after 31 December 2027." |
| Ended | none | Not for new sites. Existing ones run on, with a warning |

- **Notice** 6 months before the end, once per team, with the sites. For 8.3: from 30 June 2027.
- **Many sites at once** use the change of version from 0026 for each site, one at a time per server, trial first. A site that fails its trial stays where it is.
- **The pin** allows `php8.*`. The agent will build that line from the versions it knows, so `php9.*` appears only with an agent that was tested with PHP 9. Lost: `php*`, which would let in untested packages.

## 10. The screens

**One server.** No Updates page and no menu entry. The row on the server page, now correct:

```text
Updates    ● PHP 8.4.29 fixes a security problem           [Update now]
             Installs by itself by tomorrow, 07:00.
```

**Three servers.** "Updates" is in the menu. No groups, no order, no search.

```text
Updates                                                    [Update now]
● web-1   PHP 8.4.29 waits · fixes a security problem
● web-2   PHP 8.4.29 waits · fixes a security problem
○ db-1    Up to date · looked 40 minutes ago
```

**Twenty servers.** One line per program, the worst first.

```text
Updates                                        [Update 6 servers now…]
● PHP 8.4.29      Fixes a security problem     13 of 20 have it  ›
● PostgreSQL 18.7 Security update              2 of 3 have it    ›
◐ Kernel          Restart needed               4 servers         ›
? web-17          Not reached since Monday 09:12. State unknown.
  Everything else is up to date on 19 servers · looked within 3 hours

 └ PHP 8.4.29 ›   Behind: web-3, web-9, web-11, web-12, api-2
                  Unknown: web-17
                  Installed, but shop on web-5 still runs the older PHP
                                                     [Reload shop]
```

**The dialog** has one suggestion and one choice.

```text
Update 6 servers now?
First     web-3   [Change]   Only 2 sites, and it runs PHP 8.4 like the others.
Then      web-5, web-9, web-11, web-12, api-2, two at a time
Sokmo checks 41 sites and stops at the first one that goes down.
About 35 minutes. You can close this page.
                                        [Cancel]  [Update web-3 first]
```

**The run, halted**

```text
Halted: shop.example.com on web-9 went down after the update.
  Done         web-3, web-5
  Broken       web-9    PHP 8.4.28 → 8.4.29
  Not touched  web-11, web-12, api-2
[Put PHP 8.4.28 back on web-9…]   [Continue without web-9]   [End]
```

Messages: one when a security fix waits longer than 2 days, naming all servers; one when a run halts. The end of a run is in the Diary only.

## 11. Guarantees, and what is still unknown

| Guarantee | The test that proves it |
|---|---|
| A waiting PHP or PostgreSQL fix is counted | Real output of apt with all three origins, as a fixture; one real server with an older package |
| No answer is never "up to date" | For each source: block it, expire its key, empty its lists. Then stop the server, and use an old agent |
| A replaced library is found | Replace `libssl` under a running PHP-FPM; the site must be named, then reloaded without a lost request |
| No server is touched after a halt | 20 servers with a fake runner; break number 4 of 20. The commands sent to the rest must be zero |
| A database is never updated with its users | Random sets of servers and sites; no group may break the rule |
| Repeating changes nothing | Run twice; the second sends no install |
| The panel can die at any step | Stop the worker after each change of state; the run ends the same, each job ID sent to one job only |
| One run per team | Two starts at the same moment |
| dpkg is never cut off by us | Pause and end during an install on a real server; `dpkg --audit` stays empty |
| Back means back | Update, go back, check the site, wait for the night: the broken version must not return |
| An old panel reads a new agent | An answer with "8.7" and unknown words |

**Experiments** (test servers with an older PHP; none were run for this document):

| Unknown | Experiment |
|---|---|
| How `apt-get -s upgrade` names each origin | Run it with one PHP, one PGDG and one Ubuntu update waiting, on both Ubuntu versions |
| Time and memory of `unattended-upgrade` in a job | 1 GB server, PHP, PostgreSQL and a kernel at once, with the job's 1 GB limit. Read `memory.peak` |
| Whether visitors notice | 8 clients on 20 sites of one server during that update |
| How long PostgreSQL is away. Its package [stops it before and starts it after](https://salsa.debian.org/postgresql/postgresql-common/-/blob/master/debian/maintscripts-functions) (D) | One query each 100 ms during a minor update |
| Whether unattended-upgrades respects a pin on one version | Go back, pin, run it with `--debug` |
| Whether old PHP packages install over new ones | Update with a kept copy, go back, compare `php -m` |
| Power cut | Hard reset at 10 moments of an update, then one new job |
| Restart time, first boot to first 200 | 5 restarts on 3 sizes of server |
| When the PHP source has test versions of 8.7 | Watch its index weekly. It has none today (M) |

## 12. Slices

| | Slice | Why then |
|---|---|---|
| | **Before the first public release** | |
| 1 | The right count: PHP and PostgreSQL, replaced libraries, sites that must restart | The page says something false today, and an OpenSSL fix does not reach PHP sites |
| 2 | Unknown versions and words are skipped, not fatal | Installed panels cannot be repaired from outside |
| 3 | A look every 3 hours, a time per source, "unknown" | A dead source must not look healthy. Halves the worst case |
| 4 | The table of PHP states in the engine | The create page needs "suggested" anyway |
| | **v0.3** | |
| 5 | Keep the PHP packages; go back on one server | Early, because copies exist only from then on |
| 6 | Update now on one server, with check and Diary | The run repeats exactly this |
| 7 | The Updates page, words from php.net, MCP read | Useful without a run |
| 8 | The run: order, groups, halt, pause | Needs 5 to 7 |
| 9 | Restarts, and a different minute per server | Needs 8 |
| 10 | Messages, notice before the end of a version | |
| 11 | The weekly CI job and the guide | Needs the sample app of #4. Before the first test versions of 8.7 |
| 12 | Change the version of many sites | Needs the change of version from #4 |
| | **Later** | The marked first server updates some hours before the others at night, too. Errors of visitors from #174 |

**Done when:** 20 test servers with an older PHP are updated in one run under load, a site that breaks on purpose halts it, and no other server is touched after that.
