# 0036: Builds on the site's own server

2026-12-25. For [#39](https://github.com/sokmo-io/sokmo/issues/39), the first step.

**Decision.** A Laravel PHP app whose frontend needs no build can be built on the server where it runs. The panel gives the agent a link to the code of one commit. The agent makes the same `release.tar.gz` as the workflow file does, and the deploy goes on from there as before. Rust and Go apps, and apps with a build script in `package.json`, stay with GitHub Actions.

**Why.** The workflow file is the step where a new user needs the most help, and for such an app it does little: it installs PHP packages. The server has the right PHP version and the extensions already. This changes [0005](README.md) only for these apps. A compiler for Rust or a frontend build can need more memory than the server has.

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

## Commands of the site

`before_live` runs in the new release after its migrations, and `after_live` when it is live. Both run as the user of the site with the sandbox of its scheduler. When the first fails, the old release stays, and the text says that the migrations ran. When the second fails, the new release stays, because visitors already use it.

## Composer

The agent has its own, from getcomposer.org, checked against the published SHA-256. It does not touch one that the owner installed. The version from before stays for the way back. The panel names the version it wants and never says "the one before", because after a cut nobody knows which one that is.

## Turned down

- **The site's user builds.** Shorter, but every package could then read `.env` and write into the live release.
- **Containers.** They need an image and a second PHP to keep up to date. The units already give the same walls with what every server has.
- **Only `IPAddressDeny=`.** It knows addresses and no ports. To let names through, it has to open the address of the resolver, and there every program answers that listens on all addresses.
- **Two builds at once.** On 1 GB both would fail.
