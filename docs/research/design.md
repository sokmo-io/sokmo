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

## Final direction: Oyen (2026-12-19)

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
