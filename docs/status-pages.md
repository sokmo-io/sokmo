# Status pages

A status page tells your visitors whether your sites work. It is public, needs no sign-in, and uses the checks Sokmo already makes: every site is asked for its health path once a minute.

A team can have any number of pages. Each page has a name, an address, a list of sites in your order, and its own public name for each site. You find them in the menu under **Status pages**.

## One page for a product, or one for each site

A page is a list of sites that you choose, so both work, and a site can be on several pages:

| You want | Start from | What is ticked already |
|---|---|---|
| One page for a product with several sites, such as a website, an API and a console | **Create a status page** on the project | All sites of the project, or none when it has more than 50 |
| A page for the sites of one server, such as one server for each customer | **Create a status page** on the server | All sites of the server, or none when it has more than 50 |
| A page for one site | **Create a status page** on the site | That site |
| Something else, such as sites of two projects | **Status pages** in the menu | Nothing |

With many sites, the list shows your projects first, or your servers when everything is in one project. Tick one to choose all of its sites, open it to choose some, or search for a site, domain, project or server. A page can show 50 sites. Names of projects and servers are only for you: visitors see the public names and groups you give.

**A new site never shows on a page by itself**, because its name or domain may not be public yet. When a page shows most sites of a project or a server and another site comes, the panel tells you on that page and offers to add it. Save the page with or without the site, and the panel does not ask about it again. A page with one site, or a few of many, is left alone.

## Addresses

| Address | What it gives |
|---|---|
| `/status/{address}` | The page. It works without JavaScript; with it, the page updates itself every minute |
| `/status/{address}/history` | The incidents of the last 90 days, by month |
| `/status/{address}.json` | The same data as JSON |
| `/status/{address}/badge.svg` | A small badge with the current state |

A new page is a draft. Drafts and addresses that do not exist give the same "not found" answer, so visitors cannot find out which drafts exist. An address belongs to one page of the panel: somebody who is signed in and types one that is taken is told so, also when it is a draft of another team. The address is random and hard to guess until you change it. Search engines are asked to leave a page out unless you allow them on that page.

## Your own domain

A page can have a domain of yours, such as `status.example.com`. Visitors then see your domain, with HTTPS, and never the address of the panel. A domain belongs to one page.

1. Open the page, choose **Edit**, then **Details**, and type the domain under **Own domain**. Save.
2. The page in the panel now shows one DNS record. Open the DNS settings of your domain, usually at the company where you bought it, and add that record. Type, name and value are ready to copy.
3. Wait. The panel looks for the record by itself: every minute in the first two days, then every hour. **Check now** looks at once. When you have changed something after the first few minutes, such as a firewall, press it. It usually works after a few minutes. After a change of an old record it can take a day, because other DNS servers remember the old one.

Publish the page if it is still a draft. Then the panel sets up HTTPS, which usually takes a minute, and the old address sends visitors to the new one.

### Which record

| Your domain | Type | Name | Value |
|---|---|---|---|
| `status.example.com` | `CNAME` | `status` | The panel's domain, such as `panel.example.com` |
| `example.com`, without a subdomain | `A`, and `AAAA` if the panel has IPv6 | `@` | The panel's IP address, such as `203.0.113.7` |

A DNS record is a line in the public address book of the internet. This one says "`status.example.com` is where `panel.example.com` is". Records for other names, such as your website and your email, stay as they are. Some companies want the whole name `status.example.com` in the name field, and some want it empty instead of `@`.

A subdomain is the better choice: its record names the panel, so it stays right when the panel gets another IP address.

### What the panel tells you

| | What it means | What to do |
|---|---|---|
| Not found yet | There is no record for the domain | Add it, or wait a few minutes when you just did |
| Points somewhere else | There is a record, but it leads to the address you see there | Change or remove that record. When only one of several is wrong, the panel names that one. An old `AAAA` record beside a right `A` record counts too |
| Behind a proxy | The record leads to a proxy or CDN that passes visitors on to the panel | Turn the proxy off for this record, often called "DNS only". Behind a proxy the panel cannot get a certificate |
| The record is right | The panel sets up HTTPS, or waits until you publish the page | Nothing, or publish |
| No certificate yet, or Certificate expired | Let's Encrypt gave no certificate. The panel shows the reason and when it asks again. Only when the panel's server uses Nginx | Do what the reason says |
| HTTPS does not work yet | The record is right for more than 10 minutes, but the page does not open | See below |
| No answer from the DNS | The DNS servers of your domain give the panel no answer | Nothing when it is short. Otherwise look at the company where your domain has its DNS |

When the DNS gives no answer for three hours, the panel no longer sends visitors to your domain: they see the page at the panel's address. The domain keeps its certificate. The panel looks every 15 minutes, and sends visitors to your domain again as soon as it works.

### When HTTPS does not come

1. **Open ports 80 and 443** in the firewall of the panel's server and of its provider. The certificate authority visits the domain there.
2. **Look at the last update of the panel** in Settings, About. The update sets up the web server for this in its last steps. If it stopped before the end, [update over SSH](../ops/README.md#update-over-ssh) once.
3. **Look for a `CAA` record** on your domain. It lists who may give out certificates. Let's Encrypt has to be in it (`letsencrypt.org`), or there must be none.
4. **Read the web server's log** on the panel's server: `sudo journalctl -u caddy --since "15 minutes ago" | grep status.example.com`, or with Nginx `sudo journalctl -u sokmo-certificates --since "15 minutes ago"`. Let's Encrypt gives a limited number of certificates for a domain each week, and the log says so when that is the reason.
5. **Ask again at once** after you repaired something, when the panel's server uses Nginx: `sudo rm /var/lib/sokmo-certificates/tried/status.example.com`. It asks within a minute. Otherwise it waits until the time that the panel shows. This helps only when the server reaches itself under the name. When the panel says that it does not, leave the file there: without it the server waits another six hours.

The panel visits `https://` and your domain itself before it sends visitors there. If its server cannot open its own public address, which some home and office networks do not allow, it stays at "HTTPS does not work yet" and the old address keeps working.

### What answers on the domain

| Address | What it gives |
|---|---|
| `/` | The page |
| `/history` | The incidents |
| `/status.json` | The data as JSON |
| `/badge.svg` | The badge |
| `/images/…` | The page's own pictures |

Everything else is "not found". There is no sign-in, no API and no other status page on this domain, and it never sets a cookie. The badge, JSON and pictures at the panel's address keep working, so links to them do not break.

An unpublished or deleted page stops answering on its domain at once. Empty the field to remove the domain: the page is back at the panel's address. Remove the DNS record too, so the name does not lead to the panel for nothing.

The panel's own domain, an IP address and the domain of a site cannot be used. When a domain is used by somebody else on this panel, the panel only says that it cannot be used.

### With your own web server in front of the panel

The installer sets up Caddy or Nginx for all of this. If a web server of your own receives the visitors, the panel cannot make certificates for it. Do this there, once for each domain:

- Add the domain and its certificate.
- Pass requests to `127.0.0.1:8000` with the `Host` header as it came, and with `X-Forwarded-For` and `X-Forwarded-Proto`.

A web server on the same machine that can ask before it gets a certificate may ask the panel: `http://127.0.0.1:8000/internal/certificates?domain=status.example.com` answers `200` for the domain of a published page whose record is right, and `404` for every other name. With `?all=1` in place of a domain it lists all those names, one on each line. It answers only programs on that machine.

## Look

A new page is ready without any choice. The editor has the page beside it and three parts: **Sites** (names, order and groups), **Look** and **Details** (name, short text, address and links). You can change:

| | |
|---|---|
| Layout | **Classic**: a list with a bar for each day. **Compact**: one line for each site. **Cards**: a card for each site |
| Light or dark | As on the visitor's device, or one of them for everybody |
| Show | Uptime bars, uptime numbers and past incidents, each on or off. For a short page with only the state, turn off the bars and the numbers. Open incidents always show |
| Logo and tab icon | PNG, JPEG or WebP, at most 1 MB, 4,096 pixels wide or high and 8 million pixels in all. You can add another logo for dark mode. A logo that would be hard to see gets a plain plate behind it |
| Main colour | For links, the button and a light tint of the page. The colours of the states never change. When your colour is hard to read as a link, Sokmo uses a lighter or darker one there and tells you which |
| Short text | Up to 200 characters under the title |
| Links | Up to 5, to `https://` or `http://` addresses. The first one is a button |

The preview follows every change before you save, at the width of a desktop or a phone. **Back to the default look** takes the layout, colours, pictures, text and links away and keeps the sites, their groups and the address. Visitors see it when you save.

Give sites the same **group** and they stand together under its name. On a page with more than 8 sites, a group starts closed unless one of its sites has a problem.

There is no field for your own HTML, CSS or JavaScript. A page loads nothing from other addresses.

Sokmo does not keep the picture you upload. It reads the pixels, makes a smaller PNG from them and keeps only that, without the place, the camera or anything else that was in the file. SVG is refused, because it can hold scripts. The pictures are in the panel's database, so a backup of the database has them too. A page that is not published does not give out its pictures.

## States

| State | When |
|---|---|
| Operational | The checks pass and answer in time |
| Degraded | The newest check failed, or at least 2 of the last 10 checks failed, or the middle answer time of the last 10 checks is over 2 seconds, or a member opened an incident that is not resolved |
| Down | Several checks in a row failed, as many as the "site is down" alert needs (3, or `SOKMO_DOWN_AFTER_CHECKS`) |
| No data | There was no check in the last 5 minutes |

Checks that failed during an outage no longer count once the site is back, so a site does not stay degraded because of the outage that just ended.

**No data is never up or down.** When the panel itself was off or had no internet connection, Sokmo does not know how a site was. It says so, and that time does not change the percentage.

## Days and uptime

Each bar is one day **in UTC**. A page shows 30 days, and the arrows go back to the 60 days before. Point at a day, or tap it, to read what happened. With the keyboard, go to the bar with Tab and from day to day with the arrow keys.

| Bar | Checks that passed that day |
|---|---|
| Operational | 99.9% or more |
| Degraded | 99% or more |
| Down | Less than 99% |
| No data | There were no checks |

The height of a bar shows its state too, not only the colour. The percentage on the page is the share of checks that passed in the days it shows. In the panel and in the JSON it is the share of 90 days. It is rounded down, so a page never shows 100% after a failed check.

Sokmo does not check a site while a deploy runs. A deploy that failed and rolled back without downtime is not an incident.

## Incidents

Sokmo opens an incident when a site is down, and closes it when the site answers again. If the checks stop during an incident, it ends at the last failed check, because nobody knows what came after.

The times of an incident are those when Sokmo asked the site, not when the answer came. An answer can come late, after that of a newer check. It still counts for the uptime, but it changes neither the state of the site nor an incident.

On a site that is down and on a published page, **Tell visitors** in its **Uptime** card brings you to the incident, ready for a note. You need the right to deploy.

For trouble the checks do not see, such as late emails, open an incident by hand. It belongs to one site, and every page with that site shows it. The site is degraded until you resolve the incident.

A note has a state (Investigating, Identified, Monitoring or Resolved) and plain text. A Resolved note closes an incident you opened. An incident from the checks closes by itself. The page shows the open incidents and those that ended in the last 7 days, at most 30. **View history** opens the incidents of the last 90 days by month, at most 100. Older ones are deleted.

## Who can do what

| | Owner, admin | Deployer | Viewer |
|---|---|---|---|
| See the pages in the panel | Yes | Yes | Yes |
| Open incidents, write and edit notes | Yes | Yes | No |
| Create, change, publish and delete pages | Yes | No | No |

Every change is in the Diary.

## What is never public

Server names, IP addresses, the provider, commits, error messages, logs, the name of your team and who wrote a note. A domain is public only when you turn it on for that site. A test compares every field of the public answer with a fixed list, so a new field cannot slip in.

## JSON

```json
{
  "name": "Acme",
  "state": "degraded",
  "headline": "Problems with Shop",
  "updated_at": "2026-12-22T07:34:44Z",
  "sites": [
    {
      "name": "Shop",
      "domain": "shop.example.com",
      "state": "degraded",
      "uptime_percent": 99.96,
      "days": [{ "date": "2026-12-22", "state": "operational", "percent": 100.0 }]
    }
  ],
  "incidents": [
    {
      "site": "Shop",
      "title": "Payments are slow",
      "state": "investigating",
      "started_at": "2026-12-22T07:10:00Z",
      "ended_at": null,
      "duration_seconds": 1484,
      "notes": [{ "state": "investigating", "text": "We are looking into it.", "at": "2026-12-22T07:12:00Z" }]
    }
  ]
}
```

A state is `operational`, `degraded`, `down` or `no_data`. The state of an incident is `ongoing` until its first note. `uptime_percent` and `percent` are `null` without data. `domain` is only there for sites that show it. The look and the groups are not in the JSON. Use `state` in a script, not `headline`, because its words can change.

## Badge

```markdown
[![Status](https://panel.example.com/status/acme/badge.svg)](https://panel.example.com/status/acme)
```

## Limits

- Sokmo builds a page once and gives the same copy to everyone for 20 seconds. More visitors do not mean more database queries. Your own changes show at once.
- One visitor can send 60 requests a minute.
- The page sets no cookies.
- The own domain of a page does not work behind a proxy or CDN.
- The page is served by the panel. While the panel is off, its status pages are off too.
