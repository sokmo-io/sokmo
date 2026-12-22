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
waits for Geist and the images, then writes `docs/images/banner-light.png` and
`docs/images/banner-dark.png` at 1×. Both are ready to use at 900px wide in a GitHub profile.

## Inputs

| Files | Contents |
| --- | --- |
| `shots/desktop-light.png`, `shots/desktop-dark.png` | Site list at 1200 × 820, captured at 2× (2400 × 1640). |
| `shots/phone-light.png`, `shots/phone-dark.png` | Site page with the health history and uptime at 390 × 838, captured at 3× (1170 × 2514). |
| `../logo/sokmo-logo.svg`, `../logo/sokmo-logo-white.svg` | [Approved logo lockups](../logo/README.md) for light and dark backgrounds. |
| `@fontsource-variable/geist` | The panel's Geist Variable font, loaded from the local npm installation. |
| [`resources/css/app.css`](../../resources/css/app.css) | Source for the canvas, text, border and shadow colors copied into the inline CSS. |

To refresh the panel, replace the four screenshots at their original dimensions and rerun the script. The page draws both frames and scales the screenshots down without changing their aspect ratios.

Use demo data only: example domains, documentation IP addresses and invented names. Then compress the result:

```sh
pngquant --force --quality 90-100 --speed 1 --ext .png docs/images/banner-*.png
```

The other images in `docs/images/` are screenshots of the same demo data in the dark theme, captured at 2× (3× for the phones).
