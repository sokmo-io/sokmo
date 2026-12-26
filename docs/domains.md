# The domains of a site

A site has one main domain. Each other domain either shows the same site or redirects to the main one. You change this
in the site's **Settings**, under **Domains**. The change of the main domain itself is **Make main**.

## When `shop.com` and `www.shop.com` change places

Say that `www.shop.com` redirected to `shop.com`, now or some time ago, and you now make `www.shop.com` the main domain.
Sokmo suggests that `shop.com` **shows the site too**. Leave it like that, unless `www.shop.com` never redirected.

Browsers can remember a redirect for good. Some of your visitors have "`www.shop.com` leads to `shop.com`" in their
browser. If `shop.com` now sends them back to `www.shop.com`, they go round in circles, and the browser says "too many
redirects". You do not see this yourself, and neither do new visitors.

An app in Rust or Go answers only the domain in `APP_URL` and the ones below it. With `shop.com` in `APP_URL`, it
answers both names. With `www.shop.com` there, it refuses `shop.com`, so Sokmo suggests that you leave `APP_URL` as it
is. A Laravel PHP app answers every name.

## When the old domain can redirect again

- **At once**, when the redirect was made on a server with sokmo-agent 0.15.0 or newer. Since then, browsers ask again
  each time.
- **Later**, when it is older. Nobody can see which browsers still remember it. Wait a year after the change if you can.
  It costs nothing to wait: the site works at both names.

## A site behind Cloudflare or another proxy

Behind a proxy, every visitor comes from the proxy's address. An app that limits logins then locks everybody out at
once. Open the site's **Settings** and say how visitors arrive: **through Cloudflare**, or through **your own proxies**
with their addresses. Sokmo suggests the right one when it sees where your domains lead. From then on your app gets each
visitor's own address, and a header that somebody makes up and sends straight to your server changes nothing.

**Your app needs no change.** Laravel PHP reads the visitor from `$request->ip()` without any setting. When your app
already has `trustProxies` in `bootstrap/app.php`, it may stay, also with `at: '*'`: on a server with Sokmo the web server
writes these headers itself, so nobody else can. You do not need Cloudflare's networks there. An app in Rust or Go
trusts `127.0.0.1` as its proxy, as it does without Cloudflare.

Add only addresses that are yours. Whoever is in the list may say who a visitor is. With a private network, such as
`10.0.0.0/16`, that is every machine in it.

**At Cloudflare, set SSL/TLS to "Full (strict)".** You find it under **SSL/TLS** → **Overview** → **Configure**, as the
**Encryption mode**. Cloudflare then asks your server over HTTPS and checks its certificate. With **Flexible**, it asks
over HTTP. Your server sends everybody from HTTP to HTTPS, so visitors go in circles and see "too many redirects". Sokmo
says "Goes in circles" under **Domains** when the answers of Cloudflare and of your server show it.

**Before the server has a certificate for the domain**, "Full (strict)" gives error 525. Set the record at Cloudflare to
**DNS only** first. When Sokmo shows the domain as **Live**, turn the proxy on, with the mode "Full (strict)".

**Afterwards the certificate renews by itself**, also with **Always Use HTTPS** on. That switch sends the certificate
authority to HTTPS too, and Caddy and Nginx answer it there. With Nginx this needs sokmo-agent 0.17.0 or newer on the
server. Before that, the renewal fails while the switch is on.

**When the certificate has expired**, visitors get error 526. With **Always Use HTTPS** on, no new one can come, with Caddy
or with Nginx: Cloudflare sends the certificate authority to HTTPS and then refuses your server. Set the record to **DNS
only**, wait until Sokmo shows the domain as **Live**, and turn the proxy on again. Sokmo says so under **Domains** when
the server saw that Cloudflare stands in between.

**To make a domain behind Cloudflare the main one**, set its record at Cloudflare to **DNS only** first. Cloudflare hides
which server a domain leads to, and an old server can answer as well as the new one. When the record leads straight to your
server, **Make main** works. Turn the proxy on again when the change is done. The same goes for a domain that redirects:
Cloudflare can do that by itself. **Undo** needs the step too when the old main domain is behind Cloudflare.

## Visitors see "too many redirects"

**At a domain behind Cloudflare**, look under **Domains** in the site's **Settings**. When it says "Goes in circles", set
SSL/TLS at Cloudflare to "Full (strict)", as [above](#a-site-behind-cloudflare-or-another-proxy). When it is set already,
look at Cloudflare under **Rules** for a redirect that leads an address to itself: from outside, both look the same.
The switch **Always Use HTTPS** there is neither the cause nor the repair.

**After a change of the main domain**, open the site's **Settings**. Under **Domains**, open the menu of the old domain and
choose **Show the same site**. The circle ends for everybody, without a visit to their browser settings.

An app in Rust or Go also needs the address without `www` in `APP_URL`, or it refuses that name. You change it under
**Environment**.
