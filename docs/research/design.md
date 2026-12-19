# Design research

> 2026-12-19. Collected for the panel's art direction. The mockups are in the "Sokmo panel UI" canvas on claude.ai.

## What the best dashboards do (Linear, Vercel, Stripe, 2026)

- **Quiet chrome.** Linear's 2024 redesign and March 2026 refresh dimmed the navigation so the content stands out, used 1px borders instead of shadows, and limited brand colour in the interface.
- **Colour means status.** One accent colour. Red, amber and green are used only for status, never for decoration.
- **Tabular figures** for every number.
- **Cmd+K** to move around.
- **Answer first.** The first screen says what changed and whether everything is up, before any totals.
- **Themes from a few tokens.** Linear generates its themes from base, accent and contrast in LCH; `oklch()` is the CSS equivalent.

Sources: linear.app/now/how-we-redesigned-the-linear-ui; thekitbase.app/blog/saas-dashboard-design-trends-2026.

## Motion rules

- Interactions take 100–300 ms, transitions 200–400 ms. Nothing the user triggers runs longer than 500 ms.
- Ease-out for things that enter, ease-in for things that leave.
- Use an entrance animation on one or two elements per page at most, and stagger list items by 40–60 ms.
- Always honour `prefers-reduced-motion`.
- Motion should show state, not decorate.

Source: dennypratama.com/blog/motion-micro-interaction-patterns-production-ui-ux.

## Directions explored

| | Idea | Status |
|---|---|---|
| A · Console | Dark control room: square corners, segmented meters, mono uppercase labels | kept for comparison |
| B · Drafting table | Light Swiss editorial: an 88px title and a one-sentence status | kept for comparison |
| C · Continuous Thread | Songket weaving. Health checks are threads, deploys are gold diamonds, and a rollback is a thread returning to its old path | Codex's pick; built as Overview and Deployment |

Codex's full proposal, with its motion tokens, asset list and references, is in `art-direction-codex.md`.

## Earlier direction: Oyen (2026-12-19, retired)

> Retired. Decision 0020 replaced the sticker look with a calm GitHub/Linear UI, and decision 0021 removed the mascot entirely. This section is kept as history; the art stays in `design/oyen/` but nothing in the panel uses it.

The owner rejected all three abstract directions and asked for illustrated assets, a mascot that is a living creature with expressive eyes, and interesting icons, so the panel feels alive instead of like a standard web dashboard.

- Codex generated seven animal candidates: kucing, tenggiling, merbuk, kancil, tenuk, cicak and kelip-kelip. The owner chose the cat, **Oyen**.
- **Assets.** Everything is in `design/oyen/`, all generated from one reference sheet so the character stays consistent:
  - `source/`: the original sheets: turnaround, eight expressions, three logo options, status badges, nine screen scenes, a 16-icon sheet and toast spots.
  - `icons/` and `scenes/`: trimmed, transparent PNGs ready for the UI.
  - `candidates/`: the mascot candidates that were not chosen.
- **UI system.**
  - Colours: cream `#FBF5EA` with a dotted texture, ink `#2A1E1A`, Oyen orange `#F28A2E`, bandana navy `#2E2B6E` and moon yellow `#F6C744`. Status colours are green, yellow and red.
  - Type: Bricolage Grotesque for display, Instrument Sans for the interface and JetBrains Mono for code.
  - Cards and buttons look like stickers.
  - Living details:
    - Oyen's eyes follow the cursor, and he falls asleep after 7 s of inactivity.
    - His tail sways.
    - Server LEDs blink while a deploy runs and blink faster when it fails.
    - Deploy steps are shown as paw prints.
    - A failed deploy is told as a four-panel comic.
  - All motion stops under `prefers-reduced-motion`.

## Current direction: calm, no mascot (decisions 0020 and 0021)

- **Look.** GitHub Primer and Linear: neutral surfaces, 1px borders, 6px corners, little shadow, light and dark themes. Colour carries meaning only: one orange accent for the primary action, focus and selection; green, amber, red and purple for status.
- **No mascot (0021).** No character art, faces or scenes anywhere in the panel. Status is shown with state labels, coloured dots and lucide line icons.
- **Logo.** The final logo (below): the orange two-half-disc mark and the outlined "sokmo" wordmark, in `resources/js/components/Logo.tsx`, with `public/favicon.svg` as the favicon.
- **Empty states.** Primer's Blankslate: a line icon, a title, one line of context and one action.
- **Errors.** Primer-style: the status code, a short title, one sentence and a link back to the overview.
- **Copy.** Plain, concise English. Sokmo is the subject when the system acts ("Sokmo downloads it…"); headlines describe the state ("All systems operational", "3 of 3 sites up").

## Final logo (2026-12-19)

<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="../../design/logo/sokmo-logo-white.svg">
    <img src="../../design/logo/sokmo-logo.svg" alt="Sokmo" width="211" height="48">
  </picture>
</p>

- **The mark.** Two half-discs offset sideways, one step apart: two servers, the new release beside the last good one, and an implied lowercase *s*. The owner picked it from the logo explorations.
- **Polish.** Kept the idea as drawn; the only change is the gap between the halves, from 5 to 6 units in the 48 box, so it renders as a clean 2 px line at 16 px instead of a blurred pale one. The shape is point-symmetric, so it was already optically centred.
- **Wordmark.** "sokmo" in Inter Bold at -0.03em, converted to outlines with HarfBuzz, so it looks the same without Inter installed.
- **Colours.** Orange `#F26412` for the mark in both themes; the wordmark is near-black `#171819` in light and white in dark. The favicon deepens to `#D9540A` in light mode so it stays visible on light-grey tab strips.
- **Where it lives.** Source files, usage rules (clear space half the mark's height, 16 px minimum, don'ts) and `build.py` in [`design/logo/`](../../design/logo/README.md). The panel uses it in the sidebar, the phone header, login, two-factor and error pages; the site in the header, footer, panel picture, favicons and `images/og.png`.
- **Accent stays separate.** The UI accent for buttons, focus and selection is still the darker `#bc520c`, which passes text contrast on white; the brand orange is for the logo only.
