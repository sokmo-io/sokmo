# 0029: Nginx as a second web server

2026-12-23. For [#52](https://github.com/sokmo-io/sokmo/issues/52), on the interface of [decision 0028](0028-web-servers.md).

**Decision.** A server can run Nginx (stable, from nginx.org) in place of Caddy.

- **Certificates** come from Let's Encrypt through certbot, the package of Ubuntu, with one certificate per name. Nginx's own ACME module is turned down for now.
- **Visitors are held** by systemd, in a socket beside the app that Nginx uses only while the app's port is closed. Apps change nothing.
- **People choose it** in **Add a server**, through MCP, and for the panel itself with `--web-server nginx`. Caddy is picked already.
- **Settings** stay only when a measurement on a test server showed that they help.

## Certificates

| | Nginx's ACME module 0.4.2 | certbot (chosen) |
|---|---|---|
| Issue and renew | By itself | `sokmo-certificates` starts it for a new name, `certbot.timer` renews |
| A name that fails first and is repaired | **No certificate after 6 minutes in our test**; its next try can be a day away, and a reload helps | About a minute after its DNS leads here |
| An error of the authority at a renewal | Can take a certificate that is still valid out of use until a reload ([#244](https://github.com/nginx/nginx-acme/issues/244), open) | The old one stays, and the timer tries again twice a day |
| Many names | One that hits a limit ends the round for the others (read in its source, not tested) | Each name is on its own |
| Memory | Inside Nginx | None at rest |
| Maintained by | The Nginx project, 0.x releases | EFF, releases every month; Ubuntu packages 2.9 (24.04) and 4.0 (26.04) |
| Size | 1 package | About 500 kB; Python is on every Ubuntu server |

The module is the better design: nothing to run beside Nginx, and it knows when an authority wants an early renewal. It is worth another look when #244 is fixed and a failed name is tried again within minutes.

**Also turned down:**

- **dehydrated**: one maintainer, last release in May 2025, and an open problem with the coreutils of Ubuntu 26.04.
- **uacme**: small and good, but one maintainer.
- **lego**: a 24 MB program, and Ubuntu's package is a major version behind.
- **Our own ACME code in the agent**: the agent runs as root and must stay small.

### How it works

1. `/usr/local/sbin/sokmo-certificates` reads the `server_name` lines in `/etc/nginx/sites`. It starts when that folder changes, and every minute. The agent has no code for certificates and no new right.
2. For a name without a certificate it first visits `http://<name>/.well-known/acme-challenge/<random>`. If that does not lead here, it only asks again a minute later. An answer of Cloudflare with an error in place of the server's is noted as that. This costs nothing at Let's Encrypt, which allows 5 failed tries per name in an hour.
3. Then certbot orders. After a failure it waits 15 minutes, then 30, up to 6 hours. A name that never leads here by our own check is still tried every 6 hours, for servers that cannot reach themselves by name. What fails in that time is not counted: once the name leads here, the order goes out at the next look. Failures from before that time count as one, so a name that comes and goes is ordered at most 4 times in an hour.
4. The certificate and its key go into one file, `/etc/nginx/certificates/<name>.pem`, in one step. Only root and Nginx can read it.
5. Nginx picks the file by the name in the handshake. **A missing or broken file affects that name alone**: Nginx still starts and reloads. A new certificate is served within a minute, without a reload.
6. A name that no site has any more loses its certificate after an hour. Not at once, because a change of a site that fails takes its names away for a moment.

Port 80 answers the challenge and sends everything else to HTTPS, also while the first certificate is on its way. Port 443 answers it too, before the app and before every rule of the site, because a proxy in front can send the authority to HTTPS (Cloudflare's "Always Use HTTPS"). That works while the old certificate is valid. An expired one counts as missing: the file stays, and `sokmo-certificates` orders a new one within a minute after the name leads here again. Nginx keeps the old one in memory for up to another minute.

## Holding visitors

Nginx answers 502 at once when nothing listens on the app's port, and it has no setting to wait. Rust and Go apps open the port themselves, so systemd cannot hold it without a change in people's apps.

```
visitor ─▶ Nginx ─▶ 127.0.0.1:<port>                            the app is there
                 └▶ <site>-hold.socket ─▶ waits for the port ─▶  only when connecting failed
```

- The site's `upstream` has the port, and `<site>-hold.socket` as `backup`. Nginx goes there only when the connection is refused, so nothing was sent yet and **a form is never sent twice**.
- systemd keeps the connection. `<site>-hold.service` waits until the port is open, for up to 10 seconds, passes the waiting visitors on with `systemd-socket-proxyd`, and stops a second after the last one.
- In normal traffic there is no extra step and no extra process.

**Turned down:** a loop with `error_page` or JavaScript inside Nginx (at most 10 rounds, and no way to test a port without sending a request); delays made for other purposes, such as `auth_delay`; a process for each waiting visitor; a proxy of our own.

## An agent that is too old

A server with Nginx needs sokmo-agent 0.15.0. A set-up that finds an older one at step 8 would leave a half-made server behind. So the server asks apt.sokmo.io which version it would get, before anything changes:

- **The install command** does it with its other checks, before it adds Sokmo's key. The server page shows the check, and what to do: pick Caddy under **Server options**, or run the command again later. The same command works again.
- **Step 1**, which changes nothing, does it again. A droplet, or a server added by its address, has no install command, so this is where it ends.

It reads the package list itself and does not use apt, because apt knows this source only from step 8. Servers with Caddy do not ask.

**Turned down:** a check in the panel. The panel may reach what the server cannot, and it is the server that installs.

## The panel behind Nginx

`install.sh --web-server nginx` puts the panel itself behind Nginx, with the same main configuration as other servers. The choice is made at the first install, stands in `/var/lib/sokmo-installer/web-server`, and every update keeps it. An installation from before has no such file and is Caddy.

**Own domains of status pages** come and go without a change of any file. Caddy asks the panel at the first visit. Nginx cannot ask, so `sokmo-certificates` does: every minute it reads `http://127.0.0.1:8000/internal/certificates?all=1`, the names of published pages whose DNS record is right, and orders those too. One server block without a fixed name passes them to the panel. A name without a certificate is refused at the handshake, as every unknown name is.

- A new domain has HTTPS within about a minute. While the panel does not answer, the last list counts.
- **Turned down:** a file that the panel writes. The panel would need a folder that root reads, and somebody would have to remove old names.

## What is different from Caddy

- **The `Server` header says `-`.** Nginx cannot leave it out: an empty value brings its name back. Its JavaScript module changes the value, for about 5% more work on a small answer. The short body of a redirect still has the word `nginx`.
- **Its own error pages are empty**, because they would show its name.
- **A path that leaves the site's folder**, such as `/../.env`, gets a 400. Caddy answers 404.
- **A PHP site that is stopped** answers 502 at once. Caddy tries for 10 seconds.
- **No HTTP/3.**
- **A reload** can close an HTTP/2 connection that is a moment old, with the message that nothing was handled. Browsers send the request again. An old client may not: curl 8.5 gave up on 27 of 2,232 requests during 40 reloads in a row, curl 8.18 on none of 1,958. Caddy says nothing: in the same test it refused 2 of 1,506 new connections, and 36 of 754 requests over HTTP/1.1 got an empty answer ([#387](https://github.com/sokmo-io/sokmo/issues/387)).
- **Links.** In a PHP site, Nginx follows a link only when its target has the same owner. That is a second lock behind the rule that PHP cannot make links.
- **The user** is `nginx`, from the packages of nginx.org.

## Packages and updates

- The source has one key, with the fingerprint in the script. nginx.org publishes three in one file; only the one that signs both Ubuntu versions is kept.
- apt may take only `nginx` and `nginx-module-njs` from there.
- unattended-upgrades installs new versions. The package hands the open ports to the new process: 14,464 requests during a reinstall, none lost.
- `systemctl reload nginx` ends when the new processes run and fails when they do not, so the agent notices.

## Settings, each measured

Ubuntu 26.04, 2 shared cores, 4 GB. Nginx and the app on one core, the load on the other. Two rounds, each the median of 3 runs. "Work" is the processor time of Nginx for one request.

| Setting | With | Without | |
|---|---|---|---|
| Connections to the app stay open (`keepalive 64`) | 105–132 µs, 4,900–5,400 req/s | 141–148 µs, 4,500–4,800 req/s | kept |
| Proxy buffers of 32 kB, answers of 100 kB | 400–428 µs | 645–713 µs | kept |
| Certificates in memory for a minute | 1.9 ms for a new visitor | 2.7–3.3 ms | kept |
| Shared TLS sessions | 1.2 ms for a visitor who comes back | 1.4–1.9 ms | kept |
| `worker_connections 4096`, 1,500 visitors | all 15,000 requests answered | 9,404–9,686 failed | kept |
| `worker_rlimit_nofile`, 1,500 visitors | all answered | 391–427 got a 502 | kept |
| Files compressed at build time (`gzip_static`) | 239 µs | 1,746 µs | kept |
| A year for files with a hash in their name | the browser does not ask again | asks each time | kept, not timed |
| `sendfile`, `tcp_nopush` | 431–454 µs | 406–427 µs | dropped: no use under TLS |
| gzip level 4 in place of 1 | 20.0 kB, 2.4 ms | 22.4 kB, 1.5 ms | dropped |
| Proxy buffering, answers of 100 kB | 358–372 µs | 400–428 µs | dropped: answers that stream must arrive as they come |

There is no request limit per visitor.

## Beside Caddy

The same server and method, both with Sokmo's own configuration. Each was measured twice, in turns, and both results are here. Requests per second, with the web server's processor time for one request:

| | Nginx | Caddy |
|---|---|---|
| App, 1 kB, HTTP/2 | 4,873 · 4,890 (118 · 113 µs) | 1,672 · 1,766 (491 · 462 µs) |
| App, 1 kB, HTTP/1.1 | 8,027 · 7,919 (99 · 101 µs) | 3,094 · 3,292 (282 · 271 µs) |
| App, 100 kB, HTTP/2 | 1,745 · 2,226 (489 · 382 µs) | 1,128 · 987 (809 · 903 µs) |
| App, 100 kB, HTTP/1.1 | 1,707 · 1,802 (495 · 450 µs) | 1,755 · 1,703 (498 · 515 µs) |
| App, 100 kB compressed, HTTP/2 | 457 · 431, sends 22.4 kB | 363 · 384, sends 18.7 kB |
| PHP, 1 kB, HTTP/2 | 1,833 · 1,759 (296 · 302 µs) | 818 · 1,010 (954 · 747 µs) |
| PHP site, a file of 100 kB, HTTP/2 | 2,251 · 1,940 (443 · 515 µs) | 1,010 · 835 (990 · 1,199 µs) |
| Memory at rest, 2 sites | 9.4 · 9.5 MiB | 48.8 · 48.8 MiB |
| Memory at rest, 402 sites | 39.8 · 39.7 MiB | 91.6 · 75.9 MiB |
| Reload with 402 sites | 0.3 · 0.5 s | 2.4 · 1.0 s |

- The app and PHP share the core with the web server, so these are not the limits of either one. The difference in real life is smaller, because most apps need far more time than ours, which only sends text.
- Nginx compresses with less work and sends about 20% more bytes for it.
- Memory is the share of each process (PSS), before visitors come. Certbot and its timer use none at rest.

## Tested on

- **Ubuntu 26.04**, a real server: everything in `scripts/test-web-server.sh nginx all` and `scripts/test-agent-php-sites.sh nginx all`. In the last PHP run one of 658 requests got a 500, from the app and not from Nginx: the release that was live was deployed again, and `artisan optimize` replaced its route cache while a visitor read it. That is [#323](https://github.com/sokmo-io/sokmo/issues/323) and is fixed; it had nothing to do with the web server.
- **Ubuntu 24.04**, a real server, with Nginx 1.30.9: a clean install, and both scripts with nothing failed. The PHP script lost no request in its deploys, rollbacks and refused releases.
- **The panel's own file**, on a Mac with Nginx 1.30.9 and a small app behind it: HTTP/2, headers, an upload of 80 MB, events, WebSockets, the own domain of a status page and names without a certificate. A whole install of the panel with Nginx still has to run on a real server.
- Certificates came from Pebble, the test authority of Let's Encrypt. No order went to a public one.

## Not solved

- **A name in upper case in the handshake** finds no certificate. Browsers and curl send lower case.
- **A crash of the app** can lose the requests it had begun, as with Caddy.
- **A site that takes longer than 10 seconds to start** shows a 502. An app that is stopped shows it after 10 seconds. Caddy waits for 30 seconds in both cases, because it cannot tell an old process that still works from an app that is away.
- **A server with IPv6 switched off in the kernel** cannot start Nginx, because it listens on both.
- **Every process of Nginx can read every certificate's key**, as every process of Caddy can.
- **A server whose `sokmo-certificates` is older than sokmo-agent 0.17.0** does not tell the panel why a name has no certificate. The reason is in `journalctl -u sokmo-certificates`. The agent does not replace this program, so such a server also does not tell Cloudflare from another server, and an expired certificate waits for `certbot.timer`. Its sites still get the place on port 443 with the agent.
