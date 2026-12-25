# 0033: Protection of a site

2026-12-25. For [#684](https://github.com/sokmo-io/sokmo/issues/684).

**Decision.** Each site has Protection: **Off** (the default, also for every site that exists), **Watch** (it counts for 7 days and refuses nobody) or **On**. The web server refuses two things: pages that only scanners ask for, and visitors who send too many requests. It uses only what Nginx and Caddy have built in.

**Why.** Every site on the internet is asked for `/wp-login.php` and `/.env` all day, and somebody tries passwords on every sign-in page. Each of these requests costs a PHP process. An app can limit its sign-in itself, but many do not. Watch comes first because nobody can know beforehand whether an office with one address signs in more often than a limit allows.

**When anything of this fails, requests pass.** A protection that takes a site down is worse than none.

## What it checks

**Pages of scanners**, in three kinds: WordPress pages, secret files (`.env`, `.git` and the like) and database tools. The answer is 404. An app that has such a page itself keeps it: Sokmo reads the routes and the `public` folder of the live release. Until it has read them, only secret files are refused. Secret files can never be allowed.

**Two limits for one visitor**: sign-ins (`POST` on one path, 5 a minute at first) and requests that reach the app (300 a minute at first). The answer is 429 with `Retry-After`.

- One visitor is an IPv4 address or an IPv6 /64, because everybody at home has a whole /64.
- **A limit of 5 means 5 at once, then one every 12 seconds.** That is how `limit_req` with `burst` and `nodelay` works. So up to about 10 pass in the first minute. The panel and the agents' tool say it in these words.
- Files do not count, because one page can load 60 of them at once. On a PHP site Nginx sends them itself. On a Rust or Go site the app sends them, so `/build`, `/storage` and the usual endings of pictures, fonts, scripts and styles are left out by name.
- The site's health path has a count of its own, so a busy visitor cannot use it up. Certificates renew over port 80, which this does not touch.
- An address, a page or a kind of page can be allowed, at most 50 for a site. What goes into the web server's file is a value that Sokmo parsed and wrote again, never the text of a request.

## In the web servers

| | Nginx | Caddy |
|---|---|---|
| Pages of scanners | `map` on the path, in the site's `server` block | `path_regexp` in the site's block |
| Limits | `limit_req`, and `limit_req_dry_run` for Watch | **None.** Caddy has none built in, and a plugin would need a build of our own |
| What was refused | a line for each, in memory | a line for each, in a file of at most 2 × 1 MB |

- **A site that is Off keeps its file, byte by byte.** Golden tests hold that.
- What the protected sites share is in `/etc/nginx/sites/-protection.conf`, and only while a site needs it. The name sorts before every site, because Nginx has to know a log format before a site uses it.
- **Limits have steps** (3, 5, 10, 15, 20, 30, 45, 60 sign-ins; 60 to 6,000 requests). Nginx needs shared memory for each number. With steps all sites of a server share less than 10 MB. Turned down: any number, with a script of our own that counts.
- **Limits need the visitor's own address** ([decision 0032](0032-visitors-behind-a-proxy.md)). Behind a proxy that the site does not name, one limit would refuse everybody, so the limits stay off and the page says why. Networks of Cloudflare never count in the shared file. So a site that moves behind Cloudflare locks nobody out before Sokmo knows.
- When how visitors arrive changes, fewer limits go to the server before the change, and more limits after it. The files end the same whichever of both changes comes first.
- When the agent lost its note of Cloudflare's networks, the list that is built into it stands in for the limits until the panel sends its own. An empty list would count Cloudflare as one visitor.
- **What Allow offers.** For the limit of the whole site it is one page when over half of the refused requests asked for it and no single address sent over half of those. Else it is the addresses. To allow one address opens less than to allow a page for everybody.

## The log cannot fill the disk

Whoever sends a million requests writes a million lines. Nginx therefore writes to a file system of 16 MB in memory, `var-lib-sokmo-refused.mount`. When it is full, lines are lost and requests go on.

- systemd mounts it **before** Nginx starts. Nginx wants it and does not require it: when the mount fails, the path is a link to `/dev/null`, and Nginx starts without the log.
- The unit goes away with the last site that needs it.
- A line has the time, the site, the check, the path without `?` and the address. No body, no header, no cookie.
- Every 5 minutes the agent turns the lines into rows and takes them out of the file. It keeps 14 days and at most 1,000 rows for a site. A path is text from a stranger: bad bytes and line breaks are taken out, and a long random part becomes `…`.
- **First the rows are saved, then the lines go.** When the agent stops between both, the next count adds a few lines twice. The other order would lose all of them. When the rows of one site cannot be saved, those of the others go back too, the newest first, so a full disk does not add the same lines every 5 minutes.
- **Caddy opens its log once and keeps it**, also through a reload, while no site needs it, and when a later configuration names the file again. So the agent never deletes that file: it writes zeros over the lines it has counted, and Caddy goes on behind them. Caddy starts a new file at 1 MB. The agent reads the rest of the full one and removes it.
- When somebody deletes the file, Caddy writes on to the one without a name. The agent finds it through the process of Caddy and counts it. A file with the name comes back when Caddy fills 1 MB or starts again.

## What the panel knows

- **Sums for each hour, without addresses**, for 90 days. The visit that each server gets every 5 minutes anyway brings them, with one question for all its sites.
- **Only the live release says which pages an app has itself.** The code of each deploy is read, also when the deploy fails, but that one says nothing about the site. After a rollback the live release is read. Until then only secret files are refused, and the page says that the code was not read yet.
- **A page is let through before its release goes live.** The rules on the server are those of the release before, so a deploy and a rollback first take out the kinds of pages that the coming release has, or all but secret files when nobody has read it. The next visit of the server brings back what the live release allows, also when the other one never went live. It changes no rules while a deploy works on the site. A site whose last setup failed gets nothing new from that visit, only the kinds of pages that were taken out for a release (`protection_freed`), as far as the live release does not have them. They are remembered until the server confirmed the complete rules. When nobody knows either what the server of such a site has, no rules are taken out. When the server does not take the change, the deploy goes on: the protection must not keep a site from its way out of an outage.
- **Addresses only while somebody looks.** The page asks the server then, and the panel saves none of them. Only people who may change the site see them. Agents never do.
- "Let through" is the number of requests that PHP answered, which Sokmo counts already. For Rust and Go nobody counts it, and the page says so instead of showing 0.

**Far more than usual** is at least 50 in an hour and 10 times the busiest hour of the 7 days before (100 without such days). The limit stays on, and the team hears it once. Only whole hours count in which the limit refused, so an alert can come up to an hour later after On. For each limit the panel keeps when the **server** took it, because a setup can come long after the choice. What Watch counted says only what is usual. The same time marks an hour that can have requests from before, and the page and `get_protection` say so. Until when the server only counted is kept too, because Off can come between Watch and On.

**One question before On.** When one address made more than half of the refused sign-ins, on 3 days or more, it may be an office. The sign-in limit then only counts until somebody answers, and everything else refuses. The days are those of UTC, so that everybody gets the same question. When the server has forgotten the address after 14 days, or does not answer, the page still has a button that starts the limit. A limit that is off, or cannot work here, has nothing to start: the button is not there, the panel refuses the answer, and allowing an address leaves the question open.

## The settings on the server

They stand in a file of their own beside the record of the site, `<id>.protection`. An older agent refuses a record with a field that it does not know, and then does nothing for any site of the server.

- A setup that says nothing about protection keeps what the server has. **Off is sent as a word**, and only to an agent that knows it.
- **A damaged or missing file is never taken as Off.** The web server's file stays as it is, the agent names the site, and the panel sends the settings again at one of its next visits, within about 10 minutes, or at once with the next setup of the site. The other sites go on.
- It needs sokmo-agent 0.16.0. While a site is protected, or while Off has not reached the server yet, its server is not given an older one.
- **Before something is sent, the panel notes that it does not know what the server has.** The answer clears the note. When the answer got lost, or the server lost its settings, the panel sends again what is wanted, also Off.
- **No limit goes there, refuses for the first time or gets stricter before how visitors arrive.** When a limit has to end, or the panel does not know what the server has, a setup first sends the settings with only those limits that the server already has, then the site, then all of them. From Watch to On that is none. If the site cannot be changed, no limit counts a proxy as one visitor.
- **One worker at a time.** A setup and the visit every 5 minutes can both send. A lock for each site is around looking, sending and noting the answer. The visit skips a site that is taken, and a setup waits up to 5 minutes. While a setup runs, nobody can change the protection or what it allows, also when the server seems to have the new choice already: that setup would still bring the old one.
- **A site never stays with a mode that its server cannot do.** With an older agent the tab stays as soon as a mode was chosen or something was sent. It says what is missing, and Off can be chosen. Until the server took Off, no page says that it is off: the list of all sites counts it apart as "Waits for its server", and `get_protection` has `off_waits`.
- A choice that did not reach the server can be sent again with the same value.
- When a site is removed, its settings and rows go before its record. A removal that was cut off therefore finds them again.

## Not in this part

- **Uploaded files** have [a decision of their own](0034-uploaded-files.md).
- **Turning it on for many sites**, server by server, with a stop when a site gets worse. The page of all sites only shows.
- **"Most visitors need".** Nobody can know it, so the page does not say it.
- Routes that a package or a module adds are not seen. Somebody then allows that kind of page by hand.

`scripts/test-agent-protection.sh <agent>` proves this on a real server, with a second run after a restart of the server for the log in memory.
