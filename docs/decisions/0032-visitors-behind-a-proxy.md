# 0032: The visitor's own address behind a proxy

2026-12-25. For [#242](https://github.com/sokmo-io/sokmo/issues/242), without its optional parts.

**Decision.** Each site says how its visitors arrive: **straight** (the default), **through Cloudflare**, or **through own proxies**, a list of at most 50 addresses and networks. A header says who the visitor is only when the connection comes from there. From everybody else it is dropped. The web server decides this, for each site on its own, and the app gets the right address without a change.

**Why.** Behind a proxy every visitor has the proxy's address. Then an app that limits logins locks everybody out at once, and its log is of no use. Believing the header from everybody would be worse: anybody could write an address into it.

## In the web server

| | Nginx | Caddy |
|---|---|---|
| Where | `set_real_ip_from`, `real_ip_header` and `real_ip_recursive` in the site's `server` block | A matcher on the address of the connection in the site's own block, which sets Caddy's `client_ip` |
| Cloudflare | `CF-Connecting-IP` | the same |
| Own proxies | `X-Forwarded-For`, from the right, skipping only the listed networks | the same, for up to 8 own proxies in a row |
| The app gets | `X-Forwarded-For` and `REMOTE_ADDR` with the visitor alone | the same |

- **Nginx** has this in its realip module. The packages of nginx.org are built with it.
- **Caddy's own `trusted_proxies` is not used.** It is a global option for a whole listener, so two sites on one server could not differ.
- **A site that is straight keeps its file, byte by byte.** A golden test holds that.
- `X-Forwarded-Proto` and `X-Forwarded-Host` are still written by the web server and never taken from a visitor or a proxy.

With more than 8 own proxies in a row, Caddy names the eighth of them as the visitor. That is a proxy of one's own, and never something that a visitor made up.

## Cloudflare's networks

**One file for each server**, `/etc/nginx/cloudflare.conf` or `/etc/caddy/cloudflare.caddy`. Every site behind Cloudflare takes it in. A new list changes this file and needs one reload, also with 400 sites, and no site's file changes. Turned down: the list in each site's file, because one new network would then rewrite and test every site.

- A list comes with the panel and with the agent, so the setting works without a question to anybody.
- The panel asks `api.cloudflare.com` once a day, only while a site needs it. It sends a changed list to the servers that have such a site.
- **A bad list never takes the place of a good one.** Refused are: one that cannot be read, an empty one, one with less than half of the networks of before, a network wider than /8 (IPv4) or /19 (IPv6), one that is in the list twice, and a private, loopback or reserved one. The agent checks the same again, because whoever is in this list may say who a visitor is.
- The web server tests the new file before the reload, and the old one comes back when it refuses.
- When the server does not know any more which list it has, the file of the web server stays, the agent says so, and the panel sends the list once more within about an hour.

## Own proxies

- Nothing wider than /8 (IPv4) or /16 (IPv6), no loopback and no link-local address. A proxy on the server itself, such as a tunnel, is refused: every site on the server could then say who the visitor is.
- A private network is allowed, because proxies often stand in one. The panel says each time that everything in it may say who a visitor is.

## What Sokmo notices by itself

The check of a site's domains compares their addresses with Cloudflare's networks and keeps what it saw for each domain. The settings then suggest the right choice. The setting is one for the site: a visitor who comes straight keeps their address with every choice, so a site with some domains behind Cloudflare and some straight is right for both.

**A healthy answer through Cloudflare does not say which server gave it.** So such a domain is shown as live and does not become the main one: its record has to lead straight here for that moment. A redirect says no more, because Cloudflare can make it by itself. The job looks once more before it changes anything. A proof that only this server can give, a one-time answer that the web server gives under the public name, would take that step away. It needs its own place in every site's file.

It needs sokmo-agent 0.16.0. With an older one the panel offers nothing, and its sites are sent as before.

## A setting that an older agent or panel does not know

**The agent keeps it in a file beside the site's record** (`<id>.arrival`), never in the record: an older agent refuses a record with a field that it does not know, and would then work on no site of the server, while it leaves a file alone that it does not know. **A request that leaves the setting out keeps what the server has**, so the default is said in words (`"arrival":"direct"`), and only to an agent that knows them; while a site has another value, its server needs the newer agent, also to go back, and `sites.arrival_reset` remembers that until the server has taken it.

**After a power cut** between the two files, this setting can be one change newer than the rest of the record. Then the site has its domains of before with the new way of arriving, until the setup runs again; the panel shows that setup as failed. A header counts only from the chosen networks at every moment, so this is left as it is.

## Not in this part

- **Visitors only through the proxy.** Today who knows the server's address still gets in, with their own address. It needs a rule in the site's block for everybody else, an exception for the questions of certificate authorities, and a way back. A connection from Cloudflare's network does not prove that it went through one's own account there; a client certificate for each zone would.
- **The proxy beside the visitor in the log.** Nginx keeps it in `$realip_remote_addr` and Caddy in `{remote_host}`. Sites have no access log today.
- **Pitu** gets the same meaning in its own work.

`scripts/test-agent-cdn.sh <agent>` proves all this on a real server, without Cloudflare.
