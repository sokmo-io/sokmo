# 0036: Builds on the site's own server

2026-12-25. For [#39](https://github.com/sokmo-io/sokmo/issues/39), the first step.

**Decision.** A Laravel PHP app can be built on the server where it runs, since 2026-12-28 also with a frontend that has to be built ([#1082](https://github.com/sokmo-io/sokmo/issues/1082)). The panel gives the agent a link to the code of one commit. The agent makes the same `release.tar.gz` as the workflow file does, and the deploy goes on from there as before. Rust and Go apps stay with GitHub Actions.

**Why.** The workflow file is the step where a new user needs the most help, and for such an app it does little: it installs PHP packages. The server has the right PHP version and the extensions already. This changes [0005](README.md) only for these apps. A compiler for Rust can need more memory than the server has. A frontend needs 1 GB, and a server that is too small says so before the build.

## The same release

The steps and their commands are those of [`deploy-php.yml`](../../ops/github-actions/deploy-php.yml), in the same order, and a test compares them. `check_release`, the migrations, the trial, the switch, the health check and the way back do not know who built.

1. **Code.** The panel asks GitHub for the archive of exactly this commit when the build begins. The link works for five minutes. It is not stored, and it reaches curl on standard input. No key or token of GitHub reaches the server. The agent unpacks the archive itself: at most 1 GB and 100,000 files, and no path and no link may lead out.
2. **Packages.** `composer install` with `--no-scripts --no-plugins`. Only this step has the sign-in for private packages, and no command that a person or a package wrote runs in it. It stays also when somebody changes the build command.
3. **Prepare.** `composer install` again, now with the scripts of the app, or the site's own command. It has no sign-in.
4. **Pack.** The checks of the workflow, and `tar`.

Each build has a number of its own, and its release is the folder `<commit>-<number>`, as with a run of GitHub Actions. The same commit can be built again with another command or another PHP, and must not find the files of the first time. Asking for the same build twice still means the same folder.

The archive of GitHub leaves out what `.gitattributes` marks with `export-ignore`, the code of submodules, and by default files in Git LFS. The build looks for the last two and says so before it starts. The first is what the app's authors asked for, but a checkout in the workflow has those files.

## Who the build is

Code of the app and of its packages runs in steps 3 and 4. It must not reach what the server keeps for others.

- **A user of its own**, `sokmo-build`. It is not the site's user, so a package cannot change the live site from here. The agent marks the one it made, with its number and an identity that also stands in its comment, and refuses one that somebody else made. The mark is not among those of the sites' users, because an older site can have this name. When a site has it, for its user or its database, the account is not made and nothing is built on that server, because the next change of that site would be refused. The agent refuses the name for a new site, also when an older panel asks.
- **Each step is a unit** that sees only a list of folders. `/home`, `/var`, `/run` and `/etc` are empty but for what is named. Sockets of the server are not there, and folders at the top that nobody expects are closed.
- **Network.** Composer needs GitHub and the package sources, whose addresses change, so the internet stays open. This server, private networks and the metadata address of clouds are closed, in the firewall and in the unit. The server's own resolver answers names on port 53 and nothing else there. A build cannot open a port, because it could take that of a site that restarts. A list of system calls does that: `SocketBindDeny=` needs a part of systemd that Ubuntu 24.04 leaves out.
- **Root reads nothing from a build but one file.** It takes `release.tar.gz` when no process of the build is left, never through a link. The file moves, because a copy could use up the room that stays free for sites.

- **Nothing of the site's environment.** The one exception are the keys that begin with `VITE_`, for the build script of a frontend alone, because everybody can read those in the browser anyway. One that is marked Secret stays out too, and the log names it. Every other key stays out of the build and its log ([#860](https://github.com/sokmo-io/sokmo/issues/860)). An app without a frontend gets none.

**What this does not stop.** A bad package can send the code of its own app to the internet, and it can change the release that then goes live. That is so in GitHub Actions too. One build runs at a time, so two builds never share the user at the same moment. The kernel is shared, as for all sites on a server.

## Visitors come first

- The build has a fifth of the weight that sites and databases have for processor and disk. Alone, it may use all of it.
- 600 MB is the limit for memory. What is not free in memory may go to swap, up to the same limit. When there is less than the last build of the site needed, it does not begin.
- When the kernel has to end something, it ends the build. A part of a build is no result, so all of it ends.
- A tenth of the disk stays free, at least 1 GB and at most 5 GB. The agent looks four times in a second and after each step, and no step begins without them. A disk that is fast enough can go below for that moment.
- The deploy copies the packed release before it unpacks it. So a build ends well only when there is room for that copy too, beside the code, which is still there then. This counts one disk. Where `/home` is a disk of its own, nobody counts that one.
- 15 minutes, and 256 processes.

## When something breaks

The build is a job of the agent with an ID, so the panel can ask again and never builds twice. It has its own place beside the other jobs: a backup does not wait for a build. However it ends, systemd calls the agent, which ends every process, removes the folder and only then writes the result. After a restart of the server, the next question does that.

A reason is named only when it is certain: a number of the kernel, an exit code of Composer, or words that Composer has for exactly this. Everything else says which step failed, and the log has the rest.

## What the panel does

- **A push makes one deploy.** The site keeps the newest commit that no deploy has taken. When nothing works on the site, that commit becomes a deploy and a build in one transaction. A build that still waits for a push takes a newer commit in place of its own. One that runs goes on, and so does one that a person asked for. The newest push comes after it, also when it puts the branch back to the live commit.
- **A push that waits belongs to the branch and the place of now.** The transaction that gives the site another branch also ends the push that waits, without an alert. A push that was sent already ends the same way when the server is busy and sends it back. When GitHub Actions builds the site from now on, a waiting push ends only if a newer one came already. Whether a push is known already is asked only of the newest release of the branch of now that the server built, or that GitHub Actions built and that went live. Builds that Sokmo stopped do not count. When GitHub says that the branch is gone, the push that waits ends the same way.
- **When only GitHub knows which commit is newer,** nothing is built from that push before it answers. A message of GitHub that was held up has an older time of push, and does not bring old code back. But that time has only seconds, so two pushes can have the same one. And **Deploy now** takes the commit from the branch itself, so a push from before it can still arrive. GitHub Actions can also have built the live release, before the server began. So the panel keeps when it last read the branch and when the server began to build the site, knows when a person chose the release that is or goes live, and allows five minutes after each of them for clocks that differ. Such a push waits outside the line, so it holds up no other site. After two hours without an answer its deploy fails and says so.
- **A push after a deploy by hand comes after it.** When the newest deploy puts an existing release live, by a person, and GitHub's time of the push is later than that deploy, the branch is compared only with the release that is or goes live. So a push back to an old commit is built. When the branch has the release that goes live at that moment, GitHub is asked again after the deploy, because that can fail. A message that comes late or twice has an older time, and code that the site had already never undoes the choice. New code from before the choice is built, because nobody left it: GitHub is asked for the newest commit first, so an older push that comes late is not built in its place. Of two pushes in one second, only the one that waits already counts as told twice. The two times come from two clocks, so a push in the seconds around the choice can be judged wrong.
- **One build on a server** is an index of the database, not only a question before. The others wait in the order of their pushes. They hold no worker meanwhile: the end of one build starts the next, and the minute's check does when that was lost. A change of Composer waits for a build, and a build for a change of Composer: both lock the row of the server before they begin.
- **The ID of the job is saved before it is sent.** When the server does not answer, the panel asks for that ID for two hours and never sends a second build. A server that does not know the ID after a lost answer can still be preparing, so it has three minutes. Only a clear no ends the build at once.
- **A build is a part of its deploy.** Its steps have the numbers up to 0, so the steps of today keep theirs, and the job that runs a deploy did not change for sites of GitHub Actions.
- **Somebody who stops a build** did it on purpose, so nobody gets an alert. The panel first saves who asked, because a worker can see the end before that request goes on, and then ends the job on the server. If the server does not answer, the build goes on and the page says so. The removal of a site does the same. When the release was packed a moment before, the server removes it. A build that had failed before the stop reached it stays failed, with its reason.
- **Commands can hold a password.** Only who may change them reads them, agents see only their names, and the Diary says only which one changed. More people read the log, so it says "Running your install command". The panel hides the lines of the commands in the log too, because a shell repeats a line that it cannot read. What a command prints itself stays. The database has the commands encrypted. A deploy keeps those it began with as long as it is there, because its log is read as long.
- **What a person confirmed is what happens.** The review of **Deploy now** says whether the server builds the commit or a build is there already. When that is different at the moment of the deploy, nothing begins and the person reviews it again.
- **What was live.** A release was live when its deploy succeeded, when it is the live one, when its deploy failed after the switch because of the server, or when a later deploy found it live. Each deploy saves the last one when it is queued, so it is known also when a worker died. A deploy that never began, that ended before its switch, or whose build somebody stopped, put nothing live. The steps say so: only a worker that came to the end of a step saves how long it took, so a deploy whose worker died still counts.
- **While nobody knows what is live,** the release of the last deploy that can have switched is perhaps live, and a build that may be older waits. That is asked at each try and never saved with the build, because the answer can be different later. A build that is unwanted for a reason that is already known does not wait: it is skipped at once. **Deploy now** offers no new build of GitHub Actions in that time, also none that is newer, and says that Sokmo is still asking the server. A site that its own server builds still gets a new build of the branch: that is the newest commit, and a person asks for it. A release that was deployed before stays on offer too. The checks end after 24 hours, and then opening **Deploy now** starts one again, at most one in five minutes. A saved build does not say when its run began, so it cannot be compared well enough. Who picks an earlier deploy under **Deployments** gets its release.
- **Old code is no suggestion.** A build of GitHub Actions that came after newer code was live or on its way is saved, but **Deploy now** does not offer it. That is decided in the transaction that saves the release, and looked at again under the lock when a person confirms. It was never deployed, so it is not under **Deployments**. Who wants it starts its run again on GitHub, and the reason in the Diary says so.
- **The end of a log** is read again two times when the server does not answer. After that the build ends without it, and says that it is missing.

### Who may take, replace or end a build

One table for all of it. The state, the ID of the job and who asked for the deploy decide, and nothing else.

| The build | A newer push | A worker may send it | Who may end it |
| --- | --- | --- | --- |
| Waits, from a push | takes its place | when it is the first in line, nothing else runs there, no push of the site waits | a person, the worker that could not send exactly this release, the change of the branch or the place itself, or the answer of GitHub that the branch is gone, as long as it has no job |
| Waits, asked for by a person | waits behind it | the same, and a push that waits does not hold it up | the same |
| Runs | waits behind it | nobody | only with the ID of its job |
| Has ended | begins a new one | nobody | nobody |

A worker that comes too late changes nothing: it finds a job where it expected none, or another release than the one it prepared.

## Commands of the site

`before_live` runs in the new release after its migrations, and `after_live` when it is live. Both run as the user of the site with the sandbox of its scheduler. When the first fails, the old release stays, and the text says that the migrations ran. When the second fails, the new release stays, because visitors already use it.

A deploy keeps the commands that the site had when it was queued, so a change never lands in the middle of one. Both commands come after the migrations, so with one of them the deploy does not begin on an agent that cannot run it.

## Composer

The agent has its own, from getcomposer.org, checked against the published SHA-256. It does not touch one that the owner installed. The version from before stays for the way back. The panel names the version it wants and never says "the one before", because after a cut nobody knows which one that is. The panel saves that number when the person confirms it, and sends it with every attempt. A build that ends meanwhile can change which one is "before". The same holds for the newest one: the server gets the version that the page showed, also when a newer one came out since, and the next look of a build finds that. It never replaces a higher version that a build brought meanwhile. When the panel does not know the newest one, the server asks getcomposer.org.

- **It stays up to date by itself** ([#788](https://github.com/sokmo-io/sokmo/issues/788)). A build that begins 24 hours or more after the last good look asks for the newest stable 2.x. The build does it and no timer, because only builds use Composer, and a server without builds then asks nobody. A version that is older than the one here is not taken, and neither is a new major version, which can need other commands.
- **A look may cost 30 seconds:** 5 for the list, 5 for the checksum and 20 for the program of 3 MB, without a second try. When nobody answers it is 5. The build goes on with the version that is there. The next look comes after an hour, so many pushes in a row lose that time once. The list and the checksum are read up to 1 MB, so a wrong answer cannot take the memory of the build. The look is written down as failed before it begins, so one that is cut off counts too. A look whose time is still to come was made before the clock was set back, and does not count.
- **A choice of a person stays.** Going back to a version also says that the server stays with it. Taking the newest one says that builds keep it up to date again. So there are two states and no third setting.
- **A power cut or damage leaves a Composer.** The program and its checksum are on the disk before the list names them, and each build compares them. A damaged one is fetched again. When that fails, the other version builds and the log says so, also when the damaged one was chosen: the choice stays, and the next look tries again. When no version of the list can build, a complete file that no list names does, because the power can go between the two. A repair never installs a version older than the recorded one: when that one cannot be had any more and nothing else is here, the build ends, and the next release of Composer helps. Without a readable list, the files with a right checksum make a new one. Only the choice is lost then, and the log says that builds keep Composer up to date.

## The frontend

For [#1082](https://github.com/sokmo-io/sokmo/issues/1082). The agent can build a frontend from version 0.19.0 on, when the request has a part for it. Without that part everything is as before.

- **Two more steps** after "Prepare" and before "Pack": the JavaScript packages, and the build script. They come this late because `npm run build` of a starter kit runs `php artisan`, so it needs PHP and `vendor`.
- **The panel reads each commit.** It asks GitHub for the names at the top, `package.json`, `.nvmrc` and `.node-version` in one request, at the commit that is built. What it found is saved with the build, because it belongs to that commit. The site has a copy when it is the newest commit of its own branch, only for its pages and for the steps that a deploy shows before it is sent. When GitHub does not say it, also not at a second try, nobody knows it: what another commit had is never sent in its place. The build then goes out without a frontend, and the agent looks at the code itself. It builds an app without one, and ends a build that needs one with words for that.
- **Nothing in the repository is trusted.** A version of Node.js becomes a major version, or an exact `24.11.1`. A version of a package manager is three numbers. Everything else counts as not said.
- **A range is read as npm reads it,** and is never answered with a version outside it. Nobody here has a list of all releases, so a major version is only sent when every later release of it fits: `>=22 <25` is 24. With `^24.11` the oldest one that will do goes along (`node_from`), and the agent uses no older one that it kept. A narrower range such as `~24.11` gives an exact release that is surely in it, here `24.11.0`. When no version is what the file asks for, the build takes the newest long-term one, and the page and the log say so.
- **The newer agent only for a frontend.** The commit decides it, not what the site had before. An app without one sends the same request as before and needs no newer agent. When the commit has one, the agent is updated first. Then only the link to the code is asked for again, because it lives five minutes.
- **The panel chooses.** A person can change what it found. It sends a major version of Node.js, or an exact one, and the package manager with the version from `packageManager`. The agent takes the newest version of a major one. The commands are filled in: the exact one when the lock file is there (`npm ci`), and `npm install` without it.
- **Node.js** comes from nodejs.org, checked against the published SHA-256, into a folder of the agent for each version. It is kept up to date with the rules of Composer below: one look a day for each major version, and a build goes on with what is here when nobody answers. A version counts only when a file beside its folder says so, and that file comes last. So a cut leaves nothing that is half. Each build compares the program and npm with it, and gets the version again when one is damaged. A newer version for which the disk has no room waits, and the build goes on with the one here. After 14 days without a build a version goes.
- **Its signature is not checked.** The people who release Node.js sign the list, each with a key of their own, and those keys change. The agent would have to bring and renew that list of keys. HTTPS and the SHA-256 are what Composer has too.
- **pnpm, Yarn and Bun** come from the registry of npm in exactly the version that the repository names, installed by the npm of Node.js into the folder of the build. Corepack is not in Node.js since version 25. Without a version it is the newest of a major one that we tried. None of it is in the release.
- **`node_modules` is not in the release**, also not one in a folder of the app, such as `frontend/node_modules`. In `vendor` and `public` it stays: a package of PHP can publish such a folder there, and the app serves it.
- **A build without a lock file** runs `npm install`, and can get other versions each time. The report says so (`lock_file`), because a person who begins does not know what is missing.
- **Scripts of packages run while they are installed.** Composer has a step without them, because that step may read a secret. Here no secret is there, and the build script runs the same code a moment later. When a sign-in for these packages comes, the step has to be split.
- **What was installed** is kept too, for npm and Composer, and the next build unpacks it: [0042](0042-installed-packages.md).
- **What is kept** of the downloads belongs to one site and one package manager, up to 1,000 MB. Only the step that installs can write there, not the build script. With the usual way of npm, scripts of packages run in that step. npm loses the oldest files over the limit. The others lose all of it, because they do not notice that a single file is missing. The folder gets another name before it goes, so a power cut leaves no half store that counts.
- **Values for the browser** go to the build script alone, on standard input. The agent refuses a name that does not begin with `VITE_`. They are not taken out of the log: every visitor can read them.
- **Memory.** With 600 MB the kit for React builds, and those for Vue and Svelte do not. All three do with 1 GB. On a server with 2 GB or less the build script begins with values that need less: [0042](0042-installed-packages.md#less-memory-on-a-small-server).

## Turned down

- **The site's user builds.** Shorter, but every package could then read `.env` and write into the live release.
- **Containers.** They need an image and a second PHP to keep up to date. The units already give the same walls with what every server has.
- **Only `IPAddressDeny=`.** It knows addresses and no ports. To let names through, it has to open the address of the resolver, and there every program answers that listens on all addresses.
- **Two builds at once.** On 1 GB both would fail.
