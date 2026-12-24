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

## Visitors see "too many redirects"

Open the site's **Settings**. Under **Domains**, open the menu of the old domain and choose **Show the same site**. The
circle ends for everybody, without a visit to their browser settings.

An app in Rust or Go also needs the address without `www` in `APP_URL`, or it refuses that name. You change it under
**Environment**.
