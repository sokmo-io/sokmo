# Versions that get fixes

| | Gets fixes | Until |
|---|---|---|
| Panel, before version 1 | The newest release | The next release |
| Agent (`sokmo-agent`), before version 1 | The newest version on apt.sokmo.io | The next version |

A fix is never brought back to an older version, so update to get it. **Settings → About** shows the version that runs
and says when a newer one is out. The agent's version is on the page of each server. The [changelog](../CHANGELOG.md)
says what changed.

When a new version closes a security problem that your panel has, the panel says so in red, with what could happen, and
tells the owners. It looks every three hours and believes only what the release's signature covers. A panel that never had
the problem shows a normal new version.

From version 1 on, this page will name an end date for each version.

### Which panel works with which agent

| Agent on the server | What the panel does |
|---|---|
| Older than 0.7.1 | It updates the agent before it works with it |
| From 0.7.1 on, and not newer than the panel | It works. What needs a newer agent says which version |
| Newer than the panel | It works. What the panel does not know, it leaves out or names as unknown, and it asks you to update Sokmo. Nothing that runs on the server ends because of it. One exception so far: a panel from before agent 0.17.0 cannot delete a site together with its database on a server with that agent or a newer one. Nothing is deleted then. Update Sokmo and press **Retry deletion** |
| With a higher protocol number than the panel's, which is 1 | It asks the agent only for its version until you update Sokmo, and every action on the server says so. The sites go on. No agent has a higher one yet |

The answers of the agents from 0.16.0 to 0.23.0 are kept, and today's panel is tested with them. For older agents there
is no such test. Before a new agent is published, the last released panel reads its answers too, from the first panel release on.

Found a weakness? Report it in private: the [security policy](../SECURITY.md#reporting-a-vulnerability) says how, and what
to send.

## Laravel on PHP

| Laravel | Last day with security fixes |
|---|---|
| 13 | 17 March 2028 |
| 12 | 24 February 2027 |
| 11 | 12 March 2026 |
| 10 | 4 February 2025 |

At the first deploy of a release Sokmo reads the Laravel version from `composer.lock` at the root of the repository. If your own
workflow packs an app from a folder, the version at the root can be another one.

The site overview shows the last day of security fixes beside the version of the live app. That day still counts.
In the last two months, and after that day, the line is a warning that asks you to update the app. In **Sites**, choose
**No more security fixes** in the status filters to see which sites need that update. The warning and the site’s place in that list go away
when a release with a supported version goes live. Nothing is changed or blocked.

Without a locked version or a known date, Sokmo shows no line and leaves the site out of that filter.

The dates come from the [Laravel support policy](https://laravel.com/docs/13.x/releases#support-policy).

## PostgreSQL on your servers

| PostgreSQL | Fixes until | In Sokmo |
|---|---|---|
| 19 | November 2031 | Offered |
| 18 | November 2030 | Suggested, and the default |
| 17 | November 2029 | Offered |
| 16 | November 2028 | Offered, needs sokmo-agent 0.15.0 |
| 15 | November 2027 | Offered, needs sokmo-agent 0.15.0 |

14 had its last release in November 2026 and is not offered. Sokmo stops offering each version by itself on the day after
its last fixes, also on a panel that nobody updated. A server keeps the major version it was added with.

**How each version is tested.** CI runs the panel's questions and the restores with all five, on every change. Before a
release, [`scripts/test-postgresql-on-server.sh`](../scripts/test-postgresql-on-server.sh) goes through the whole way on a
real server: Sokmo's setup, its tuning, a site with its database and a login for a person, the numbers in the panel,
**Restart PostgreSQL**, a backup, its restore into a copy, the switch and the way back, and the weekly restore test. On
26 December 2026 every check passed with 15, 16, 17, 18 and 19, on Ubuntu 24.04 and on 26.04.

## MySQL on your servers

| MySQL | Fixes until | In Sokmo |
|---|---|---|
| 9.7 | April 2034 | From sokmo-agent 0.15.0 |
| 8.4 | April 2032 | From sokmo-agent 0.15.0 |

Both are the versions that MySQL supports for a long time. There are packages for x86 only, so not for ARM servers. Small
updates install by themselves, and the main version stays.

## MariaDB on your servers

| MariaDB | Fixes until | In Sokmo |
|---|---|---|
| 12.3 | June 2029 | Suggested, from sokmo-agent 0.17.0 |
| 11.8 | June 2028 | From sokmo-agent 0.17.0 |

Both are the versions that MariaDB supports for a long time. They come from MariaDB's own packages. A server has MySQL or
MariaDB, not both. Laravel on PHP has a driver for MariaDB from version 11.

## What is inside a release

Each release has a list of its parts: every library in it, with version and licence. With it you, or a scanner, can see
whether a weakness in a library touches your version.

| Release | List |
|---|---|
| Panel, `v*` | `sokmo-linux-x86_64.cdx.json` |
| Agent, `agent-v*` | `sokmo-agent.cdx.json` |

The panel itself brings `public/licences.txt`: the licence text of every part, and who made it. **Settings → About** links
to it. For the agent it is `sokmo-agent-licences.txt` in the release.
A release is not made when a part has no text, or a licence that is not on our [list](../about.toml).

Every pull request, and the code every day, is compared with the public lists of known weaknesses in Rust crates and npm
packages. A version that its author withdrew, or a crate from an unknown source, is refused too ([rules](../deny.toml)).

The checksum of the list is in the release's signed `SHA256SUMS`.
[How to check a download](../SECURITY.md#panel-release-signatures).

To read it as a table:

```sh
jq -r '.components[] | [.name, .version, (.licenses[0] | .expression // .license.id)] | @tsv' sokmo-linux-x86_64.cdx.json
```

- The list has the Rust crates that Cargo builds into the program or uses to build it, and for the panel also the npm
  packages of its pages, with the fonts, icons and flags. Tools that only check or bundle the pages are not in it.
- It does not have the Rust standard library, nor what a server installs beside Sokmo, such as PostgreSQL, MySQL, MariaDB, Caddy or PHP.
  Those come from their own package servers, with the updates of the system.
- The licences are those that each package names itself.

The format is CycloneDX 1.5. The other common format is SPDX. Both are open standards and hold names, versions and
licences. SPDX comes from the world of licences and can describe single files. CycloneDX comes from OWASP, was made to look for
weaknesses in parts, and is the smaller of the two. We chose CycloneDX because the maintained tool for Cargo writes it and npm
writes it too, so both halves of the panel fit in one file without a conversion. To make a list yourself, run
[`scripts/parts-list.sh`](../scripts/parts-list.sh).
