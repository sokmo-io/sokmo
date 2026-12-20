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
| `sokmo-mark.svg` | The mark in deep teal `#028779`. The default: it holds 3:1 on white and on dark backgrounds. |
| `sokmo-mark-on-dark.svg` | The mark in teal `#2BCCB4`. For dark backgrounds only (the panel, the site in dark mode). |
| `sokmo-mark-black.svg` | One-colour mark in near-black, for print or single-colour use on light backgrounds. |
| `sokmo-mark-white.svg` | One-colour mark in white, for dark or teal backgrounds. |
| `sokmo-logo.svg` | Horizontal lockup: deep teal mark and near-black wordmark. For light backgrounds. |
| `sokmo-logo-white.svg` | Horizontal lockup: teal mark and white wordmark. For dark backgrounds. |
| `favicon.svg` | Browser tab icon. Deep teal `#028779` in light mode, teal `#2BCCB4` in dark mode. |
| `favicon.ico` | 16, 32 and 48 px in deep teal, for browsers and tools that ask for `/favicon.ico`. |
| `png/sokmo-mark-{16,32,180,192,512}.png` | The deep teal mark on a transparent background. |
| `png/sokmo-icon-{180,192,512}.png` | The deep teal mark on white with padding, for `apple-touch-icon` and web manifests (iOS and Android fill transparent pixels with black). Safe inside the maskable icon circle. |
| `png/sokmo-avatar-dark-1024.png` | The teal mark on near-black `#0B0D10`, 1024 px square, at 58% of the width. The avatar of the `sokmo-io` GitHub organization and other social profiles. |
| `sokmo-mark-source.svg` | The mark as first drawn, before the polish below (recoloured teal). Keep for reference; do not use. |
| `build.py` | Writes every file above. |

The lockups' viewBox is tight to the artwork (mark from x 1, y 3), so they line up with text without extra space. The mark files keep the 48 × 48 box.

## Geometry

In a 48 × 48 box, two half-discs of radius 18:

- top: flat edge on y 21, centre x 29 (`M11 21A18 18 0 0 1 47 21Z`)
- bottom: flat edge on y 27, centre x 19 (`M1 27H37A18 18 0 0 1 1 27Z`)

The shape is point-symmetric about (24, 24), so it sits in the optical centre of the box with nothing to nudge. The one change from the source drawing: the gap between the halves grew from 5 to 6 units. At 5 the gap is 1.67 px at 16 px and blurs into a pale line; at 6 it is exactly 2 px, and the flat edges fall on whole pixels at 16 px (y 7 and 9) and 32 px (y 14 and 18), so the favicon gap is crisp.

In the lockup the wordmark is Inter Bold at a font size of 40 units against the 42-unit mark, its x-height centred on the mark, 12 units to the right of it.

## Colours

The brand colour is teal (decision 0024). It replaced green, which sat at almost the same hue as Supabase's.

| Name | Hex | Use |
|---|---|---|
| Teal | `#2BCCB4` | The mark on dark backgrounds: the panel, the site in dark mode, the dark favicon. |
| Deep teal | `#028779` | The mark on light backgrounds, and wherever the background is unknown: the PNGs, `favicon.ico`, the app icons, the light favicon. |
| Near-black | `#171819` | The wordmark and the one-colour mark on light backgrounds. |
| White | `#FFFFFF` | The wordmark and the one-colour mark on dark backgrounds. |

Contrast:

| | White | Light tab strip `#DEE1E6` | Dark tab strip `#202124` | `#0D1117` | Panel `#07080A` |
|---|---|---|---|---|---|
| Teal `#2BCCB4` | 2.0:1 | 1.5:1 | 8.0:1 | 9.4:1 | 9.9:1 |
| Deep teal `#028779` | 4.4:1 | 3.4:1 | 3.6:1 | 4.3:1 | 4.5:1 |

Teal is too light for light backgrounds, so it is used only on dark ones. Deep teal is dark enough for 3:1 on white and on light-grey tab strips, and light enough to keep 3:1 on dark tab strips, so one file works on any background. The wordmark is 17.8:1 in both themes.

The UI does not fill buttons with the brand colour. Primary buttons are neutral: near-white `#E6E9EF` with near-black text on dark, near-black with white text on light. Teal is for the logo, links and accent text (`#5ADDC7` on dark, `#006E61` on light), the current item and focus. Status colours (ok, warning, critical, info) are their own palette, and "ok" stays green.

## Clear space and size

- **Clear space:** keep empty space around the mark or the lockup at least half the mark's height on every side. For a lockup 32 px tall, that is 16 px.
- **Minimum size:** the mark at 16 px (the 48-unit box). The lockup at 16 px tall; below that, use the mark alone.

## Don'ts

- Don't change the gap, the offset or the radius, and don't round the corners.
- Don't recolour the mark outside the colours above, add gradients, outlines, shadows or effects.
- Don't put the teal mark on teal, or on a busy photo; use the white mark instead.
- Don't use the light teal `#2BCCB4` on white or other light backgrounds; use deep teal.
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
| the two teals | `Logo.tsx` (`fill-[#028779] dark:fill-[#2BCCB4]`), `--brand` in `site/css/style.css` |

`site/images/og.png` has the 44 px lockup (deep teal mark) at x 72, y 94 and a 6 px `#028779` bar along the top; redraw them there if the lockup or the colours change.
