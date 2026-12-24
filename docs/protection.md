# Protection of a site

Every site on the internet gets visits from programs that look for weak spots and try passwords. Protection lets the web
server turn them away before they reach your app. You find it on the **Protection** tab of a site. It needs
sokmo-agent 0.16.0, which your server installs by itself.

| | What happens |
|---|---|
| **Off** | Nothing is checked. Every site starts here |
| **Watch** | It counts for 7 days what it would refuse, and refuses nobody. Start with this |
| **On** | It refuses |

The numbers come every 5 minutes and are for whole hours. So after Watch, the first hour of On can have requests that were
only counted, and the page says so. When very many requests come at once, with Nginx or Caddy, a number means "at least".

When the agent of your server is too old for the mode you chose, the tab says what is missing. You can still choose Off.

## What it refuses

- **Pages that only scanners ask for**: WordPress pages, secret files such as `/.env`, and database tools. When your app
  has such a page itself, Sokmo sees it in your routes and leaves it alone. If it does not see one, allow that kind of page
  by hand. Secret files can never be allowed.
- **Too many sign-ins** from one visitor. It starts with 5 a minute: 5 at once, then one every 12 seconds.
- **Too many requests** from one visitor to the whole site. It starts with 300 a minute. Pictures, scripts and styles do
  not count, so a page with many files loads as before.

A refused visitor sees a short page, or JSON when the app asked for that. After a limit it says when to try again.

**Limits need Nginx.** On a server with Caddy only the pages of scanners are checked.

**Limits need the visitor's own address.** When your site is behind Cloudflare or another proxy, first say so under
[How visitors arrive](domains.md#a-site-behind-cloudflare-or-another-proxy). Until then the limits stay off, because they
would refuse everybody at once.

## An office with one address

Many people in one office can share one address, and then they share one limit. During Watch, Sokmo notices one address that
signs in on several days and asks whether you know it. Press **Allow** if you do. The list says who allowed what, and when,
and you can take it back.

If you turn Protection on without an answer, the sign-in limit only counts, and the page keeps a button to start it.

## Allow an address or a page

Beside what was refused stands **Allow**. For a limit it offers the addresses that were refused. When over half of the
requests that the limit of the whole site refused asked for one page, and they came from many addresses, it offers that page
instead. This is so with a page that a payment service calls. An allowed page has no limit for anybody.

## When a limit refuses far more than usual

The limit stays on, and Sokmo tells your team once, on the channels that hear "Protection of a site". Look at the addresses
on the page: many tries from a few addresses are a program. If they are your visitors, raise the limit or allow them.

## What is kept

Your server keeps what it refused for 14 days, with the address and the page, but never what somebody typed. The panel
keeps only sums for each hour, for 90 days. Addresses are read from the server while you look, and are not saved in the
panel.
