# Sokmo logo

<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="sokmo-logo-white.svg">
    <img src="sokmo-logo.svg" alt="Sokmo" width="211" height="48">
  </picture>
</p>

Two half-discs, one step apart: two servers, the new release beside the last good one, and an implied lowercase *s*. The wordmark is "sokmo" in Inter Bold at -0.03em tracking, outlined.

## Files

| File | Use |
|---|---|
| `sokmo-mark.svg` | The mark in deep green `#188F5B`. The default: it holds 3:1 on white and on dark backgrounds. |
| `sokmo-mark-on-dark.svg` | The mark in green `#2FBF7F`. For dark backgrounds only (the panel, the site in dark mode). |
| `sokmo-mark-black.svg` | One-colour mark in near-black, for print or single-colour use on light backgrounds. |
| `sokmo-mark-white.svg` | One-colour mark in white, for dark or green backgrounds. |
| `sokmo-logo.svg` | Horizontal lockup: deep green mark and near-black wordmark. For light backgrounds. |
| `sokmo-logo-white.svg` | Horizontal lockup: green mark and white wordmark. For dark backgrounds. |
| `favicon.svg` | Browser tab icon. Deep green `#188F5B` in light mode, green `#2FBF7F` in dark mode. |
| `favicon.ico` | 16, 32 and 48 px in deep green, for browsers and tools that ask for `/favicon.ico`. |
| `png/sokmo-mark-{16,32,180,192,512}.png` | The deep green mark on a transparent background. |
| `png/sokmo-icon-{180,192,512}.png` | The deep green mark on white with padding, for `apple-touch-icon` and web manifests (iOS and Android fill transparent pixels with black). Safe inside the maskable icon circle. |
| `sokmo-mark-source.svg` | The mark as first drawn, before the polish below (recoloured green). Keep for reference; do not use. |
| `build.py` | Writes every file above. |

The lockups' viewBox is tight to the artwork (mark from x 1, y 3), so they line up with text without extra space. The mark files keep the 48 × 48 box.

## Geometry

In a 48 × 48 box, two half-discs of radius 18:

- top: flat edge on y 21, centre x 29 (`M11 21A18 18 0 0 1 47 21Z`)
- bottom: flat edge on y 27, centre x 19 (`M1 27H37A18 18 0 0 1 1 27Z`)

The shape is point-symmetric about (24, 24), so it sits in the optical centre of the box with nothing to nudge. The one change from the source drawing: the gap between the halves grew from 5 to 6 units. At 5 the gap is 1.67 px at 16 px and blurs into a pale line; at 6 it is exactly 2 px, and the flat edges fall on whole pixels at 16 px (y 7 and 9) and 32 px (y 14 and 18), so the favicon gap is crisp.

In the lockup the wordmark is Inter Bold at a font size of 40 units against the 42-unit mark, its x-height centred on the mark, 12 units to the right of it.

## Colours

The brand colour is green (decision 0023).

| Name | Hex | Use |
|---|---|---|
| Green | `#2FBF7F` | The mark on dark backgrounds: the panel, the site in dark mode, the dark favicon. |
| Deep green | `#188F5B` | The mark on light backgrounds, and wherever the background is unknown: the PNGs, `favicon.ico`, the app icons, the light favicon. |
| Near-black | `#171819` | The wordmark and the one-colour mark on light backgrounds. |
| White | `#FFFFFF` | The wordmark and the one-colour mark on dark backgrounds. |

Contrast:

| | White | Light tab strip `#DEE1E6` | Dark tab strip `#202124` | `#0D1117` | Panel `#07080A` |
|---|---|---|---|---|---|
| Green `#2FBF7F` | 2.4:1 | 1.8:1 | 6.8:1 | 8.0:1 | 8.5:1 |
| Deep green `#188F5B` | 4.1:1 | 3.1:1 | 3.9:1 | 4.6:1 | 4.9:1 |

Green is too light for light backgrounds, so it is used only on dark ones. Deep green sits between green and the UI fill green `#0E7A4C`: dark enough for 3:1 on white and on light-grey tab strips, light enough to stay recognisably the same green and keep 3:1 on dark tab strips, so one file works on any background. The wordmark is 17.8:1 in both themes.

The UI's own greens are separate from the logo's: buttons use `#0E7A4C` (5.4:1 with white text), and links and accent text on dark use `#52D69C`. Brand green is only for the primary action, the active item, focus and the logo; status colours (ok, warning, critical, info) are their own palette.

## Clear space and size

- **Clear space:** keep empty space around the mark or the lockup at least half the mark's height on every side. For a lockup 32 px tall, that is 16 px.
- **Minimum size:** the mark at 16 px (the 48-unit box). The lockup at 16 px tall; below that, use the mark alone.

## Don'ts

- Don't change the gap, the offset or the radius, and don't round the corners.
- Don't recolour the mark outside the colours above, add gradients, outlines, shadows or effects.
- Don't put the green mark on green, or on a busy photo; use the white mark instead.
- Don't use the light green `#2FBF7F` on white or other light backgrounds; use deep green.
- Don't stretch, rotate, or mirror the mark (mirrored, it reads as a z).
- Don't set the wordmark in another font, retype it, or change its tracking. Use the outlined files.
- Don't put the mark inside a container shape, except on the app icons, which already have one.
- Don't put the near-black wordmark on dark backgrounds, or the white one on light backgrounds.

## Rebuild

```bash
brew install harfbuzz           # hb-view and hb-shape, to outline the wordmark
# Inter 4.1 from https://github.com/rsms/inter/releases, file extras/ttf/Inter-Bold.ttf
python3 design/logo/build.py /path/to/Inter-Bold.ttf
```

Then copy the outputs to where they are used:

| From `design/logo/` | To |
|---|---|
| `favicon.svg`, `favicon.ico` | `public/`, `site/` |
| `png/sokmo-icon-180.png` | `public/apple-touch-icon.png`, `site/apple-touch-icon.png` |
| `png/sokmo-mark-32.png` | `site/favicon-32.png` |
| `png/sokmo-icon-192.png`, `png/sokmo-icon-512.png` | `site/images/icon-192.png`, `site/images/icon-512.png` |
| the mark paths and the wordmark path from `sokmo-logo.svg` | `resources/js/components/Logo.tsx`, the `#logo-mark` and `#logo-word` symbols in `site/index.html` |
| the two greens | `Logo.tsx` (`fill-[#188F5B] dark:fill-[#2FBF7F]`), `--brand` in `site/css/style.css` |

`site/images/og.png` has the 44 px lockup (deep green mark) at x 72, y 94 and a 6 px `#0E7A4C` bar along the top; redraw them there if the lockup or the colours change.
