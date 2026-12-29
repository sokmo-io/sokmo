# 0031: What visitors without a site get

2026-12-24. For [#459](https://github.com/sokmo-io/sokmo/issues/459), its first part.

**Decision.** Two questions have an answer of their own for each server: somebody opens its **IP address**, and a **domain points here** that no site has. The answer is a short page, one of the sites on the server, an address to send visitors to, or nothing. The agent writes it for Caddy and Nginx and tries it before it counts. A server that runs today keeps what it does until somebody chooses. A new server starts with the short page.

**Why.** Every name used to lead to `https://`. For a name that no site has there is no certificate, so the visitor got an error page of the browser, and the owner of a new domain could not tell a wrong DNS record from a missing site.

## The answers

| | What a visitor gets |
|---|---|
| Short page | Status 404 and a page without the name of Sokmo, of the web server, of a site or of the owner. Title, text and logo can be one's own |
| A site | The app, as if the visitor had asked for the site's own domain |
| Send on | A 302 to always the same address. The path stays behind |
| No answer | The connection closes |

- **404 and not 200:** a search engine does not keep the page, and a check from outside does not take it for a site.
- **A site gets its own domain as host,** because most frameworks refuse a name they do not know. A link in the app leads to the site's own address.
- **302 and not 301:** a browser remembers a 301 for good, and the answer may change tomorrow.

## In the web server

One file, `sites/_visitors.caddy` or `sites/_visitors.conf`, and the pages in `/var/lib/sokmo-visitors`. The agent keeps the request in `/var/lib/sokmo/visitors.json`.

1. It writes the files, and the web server checks the whole configuration.
2. After the reload it asks its own server twice as a stranger: once by an address, once by a name that nobody can have.
3. Only then does it save `visitors.json`. If a check or the save fails, the agent puts back the old files. If the web server already loaded the new ones, it loads the old ones again.

The names of the sites come first, in both web servers. So do the questions of certificate authorities, so a new site still gets its certificate. Nothing here leads to `https://`. On port 443 a name without a site gets no answer, as before.

When the site that answers changes, for example its main domain, the file follows. When it is removed, the panel asks first what comes in its place. If a removal ever comes without an answer, the standard page takes its place.

**On the server of the panel** the panel keeps its own address and the domains of status pages. With Caddy, its file asks the panel about a name first and then takes in `/etc/caddy/visitors/*.caddy`. With Nginx, the panel's domain has a block of its own on port 80. A panel that was installed before has files without this, so there the agent refuses with "Update Sokmo first".

## Safety

- **Title and text** are text everywhere: escaped in the page, and never part of a configuration file.
- **The page runs nothing.** Its policy allows one style, known by its hash, and pictures inside the page. It loads nothing from elsewhere.
- **A logo** is a PNG, JPEG or WebP by its content, not by its name. The panel draws it again as a small PNG, so nothing hidden in the file reaches a visitor. SVG is refused, because it can hold scripts.
- **An address to send to** is `http://` or `https://`, with a name and not an IP address, without a password in it. The visitor's path and query never become part of it, so nobody can use the server as a link to somewhere else.
- **No circle:** the panel refuses a name that leads to this server without a site on it. If DNS changes later, a visitor who asks for the very name that others are sent to gets a closed connection.

## What the panel keeps

`visitor_answers` has a row for each question of a server. No row is what the server does by itself. The panel saves a new answer without `applied_at`, sends it, and sets `applied_at` when the server has it. The upkeep sends what still waits, within minutes. So a lost reply, or a panel that stops in the middle, never leaves the two apart. An answer of a new server and one in the place of a site that is removed go the same way. The answer in the place of a site travels with the removal, and is saved only when the server has confirmed that the number is of this site. When it belongs to another one, the row goes and the server keeps what it shows.

When the server refuses a change, the answers of before are back in their rows, and are sent once more: an agent before 0.21.0 can refuse and still keep a part of the change. When the command never ran on the server, the rows are as they were. Everything that writes and sends answers of a server takes turns, with one lock.

It needs sokmo-agent 0.15.0. With an older one the card says so and offers nothing.

## Not in this part

- **The names that knock:** the agent would count the names in the web server's log, at most a few hundred for each day, and the panel would offer "Add it to a site". The name is whatever a stranger typed, so it needs the same care as a log line.
- **An answer over HTTPS** for unknown names and for the IP address. An unknown name would need a certificate on demand, with a strict limit, because anybody can point any number of names at a server.
- **A default for a team,** and one change for several servers.
