# Sokmo README banner

Run these commands from the repository root with the project's npm dependencies installed.
The renderer uses `agent-browser` and its local Chromium browser. Run `agent-browser install`
once if the browser is missing. No app server or asset build is needed.

```sh
design/banner/render.sh light
design/banner/render.sh dark
```

Run `design/banner/render.sh` without arguments to render both. It opens
[`banner.html`](banner.html) with `?theme=light` or `?theme=dark` at 2400 × 1200 CSS pixels,
waits for Geist and the logo, then writes `docs/images/banner-light.png` and
`docs/images/banner-dark.png` at 1×. Both are ready to use at 900px wide in a GitHub profile.

## Inputs

| Files | Contents |
| --- | --- |
| `banner.html` | The whole drawing: two servers, what runs on them and the panel above both. The marks of PHP, Rust, Go, PostgreSQL and MySQL come from [Simple Icons](https://simpleicons.org). |
| `../logo/sokmo-logo.svg`, `../logo/sokmo-logo-white.svg` | [Approved logo lockups](../logo/README.md) for light and dark backgrounds. |
| `@fontsource-variable/geist` | The panel's Geist Variable font, loaded from the local npm installation. |

The banner has no screenshot, so it stays true when a page of the panel changes. It shows only what Sokmo can do today.
Redis is not on the database server, because each site has its own on the web server.

Compress the result:

```sh
pngquant --force --quality 90-100 --speed 1 --ext .png docs/images/banner-*.png
```
