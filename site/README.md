# sokmo.io

The one-page marketing site for Sokmo. Plain HTML, CSS and JavaScript: no build step, no framework, no third-party requests (the fonts are self-hosted).

```
site/
├── index.html        the page
├── css/style.css     all styles
├── js/main.js        Oyen's eyes, scroll reveal, the deploy simulator
├── fonts/            Bricolage Grotesque, Instrument Sans, JetBrains Mono (latin subsets, SIL OFL 1.1)
├── images/           Oyen scenes and icons (WebP, with PNG fallbacks for the scenes), og.png
├── _headers          security and cache headers for Cloudflare Pages / Netlify
├── robots.txt, sitemap.xml, site.webmanifest, favicons
```

## Preview

Serve the folder with any static server and open the page. From the repository root:

```bash
python3 -m http.server 4173 --directory site
# or
npx http-server site -p 4173
```

Then open <http://localhost:4173/>. Use a server rather than opening `index.html` from disk: browsers can refuse fonts and the manifest over `file://`.

## Check it before you publish

```bash
# Lighthouse (performance, accessibility, best practices, SEO), mobile and desktop
npx lighthouse http://localhost:4173/ --view
npx lighthouse http://localhost:4173/ --preset=desktop --view
```

Also check by hand:

- **Keyboard:** Tab through the page. "Ship a good release" and "Ship a broken release" run the simulator with Enter or Space; the result is announced in a polite live region.
- **Reduced motion:** turn on "Reduce motion" in the OS (or DevTools → Rendering → `prefers-reduced-motion: reduce`). The simulator jumps straight to its final state, Oyen's eyes stop following the cursor, and the LEDs, Zs and scroll reveals are off.
- **Phone width:** 390 px wide, no sideways scrolling.

## Deploy

Upload the contents of `site/` to any static host, with `index.html` at the root of `https://sokmo.io/`. Nothing needs building.

- **Cloudflare Pages or Netlify:** build command empty, output directory `site`. Both read `_headers`.
- **GitHub Pages, S3 + CloudFront, Caddy, nginx, anything else:** copy the files, then set the headers from `_headers` in that host's config (a Content-Security-Policy, `nosniff`, and long cache lifetimes for `fonts/` and `images/`). Enable gzip or Brotli for HTML, CSS and JS.

`README.md`, `_headers` and `.gitignore` are harmless if they end up published.

After a deploy:

- Bump `<lastmod>` in `sitemap.xml` when the content changes.
- The file names are not hashed. If you change `css/style.css` or `js/main.js`, the one-hour cache in `_headers` means visitors get it within the hour. If you replace an image or font, give it a new file name.
- Check the share card with a social preview tool: `images/og.png` is 1200 × 630.

## When things change

The page states facts about the product. Keep them in step with the docs, which are the source of truth:

| On the page | Source |
| --- | --- |
| Deploy steps, rollback rules, 30-second `/up` check, last 5 releases | `docs/prd/sokmo-v0.1.md` (US-3, US-4) |
| What each version ships | `docs/roadmap.md` |
| MCP tools, token scopes | `docs/mcp.md` |
| License (MIT, no CLA), the name, Oyen, English first with Malay as flavour | `docs/decisions/README.md` (0007, 0013, 0017–0019) |
| Example releases `b7e21d0` (good) and `e19c3f4` (rolled back) on `shop.example.com` | `database/seeders/demo.rs` |

Two things to switch when v0.2 ships:

1. **The installer.** The install box says "Coming in v0.2" and links to the repository instead of offering a copy button. When `https://sokmo.io/install.sh` is live, change the pill and the note, and add a copy button back if you want one.
2. **The GitHub repository.** It is private until v0.2, so every link to `github.com/AsyrafHussin/sokmo` says "(opening soon)". When it is public, remove the `.soon` labels (and the `.gh-soon::after` tag in `css/style.css`), and add `"codeRepository": "https://github.com/AsyrafHussin/sokmo"` back to the JSON-LD in `index.html`.
