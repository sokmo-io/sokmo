# Checking the layout

The panel has to work from a 320 px phone to a wide desktop, with a finger and with a mouse, and when a page is zoomed
to 400%. `scripts/responsive/check.mjs` opens every page at 13 sizes and lists what is wrong. Run it after a change to a
shared component, a table or the app shell.

## Run it

You need [agent-browser](https://github.com/vercel-labs/agent-browser) on your PATH and a panel with its own throwaway
database. Never point it at a panel you use: it signs in, and opens every menu and dialog. It never confirms one.

```bash
createdb sokmo_layout
export DATABASE_URL=postgres://127.0.0.1/sokmo_layout APP_URL=http://localhost:8020 SOKMO_REQUIRE_TWO_FACTOR=false
npx vp build
cargo run -- migrate --seed
psql sokmo_layout -f scripts/responsive/long-values.sql   # long names, IPv6, 40 sites, a failed server; run it once
cargo run -- serve --port 8020
node scripts/responsive/check.mjs http://localhost:8020   # in a second terminal
dropdb sokmo_layout                                       # when you are done
```

It opens two browsers. With `--browsers 4` it takes about five minutes. For one page or size: `--page sites --view 320,1440`. `--shots folder`
saves a picture of each state and `--json file` the full list. A new page of the panel needs a line in
`scripts/responsive/pages.mjs`, also in `fleetPages` when it grows with the number of sites or servers. When a page needs GitHub first, give it `answers`, what the panel would return for an address, and `press`, the buttons, closed parts and choices of a dialog to press before it is measured. `seen` names the labels that a person must see without scrolling on a screen of 800 pixels or taller; one that is lower counts as `below-fold`.

## Do all pages look the same?

`--look` reads every card, title, icon, tile, mark and button at 1440 and 390 px, and **fails** when one leaves the
rule. It says where, what stands there and what belongs there.

```bash
npx vp build --minify false   # keeps the names of the components, so the list can say where to look
node scripts/responsive/check.mjs http://localhost:8020 --look --browsers 3
```

A page that uses the shared components passes by itself:

| For | Use |
|---|---|
| A card, its name with an icon, and what stands under it | `Card`, `CardHeader`, `CardBody` |
| An answer in a sentence at the top of a card | `AnswerHead`, or the class `text-answer` |
| The square around an icon: 44, 36 or 28 px | `IconTile` or `tile` of `components/Tile` |
| Done, failed, waiting, running, missed, up | `StepIcon`, `StatusMark` |
| A state in a small label | `StatusPill` |
| An icon | `Icon`, or a glyph of `components/icons`. Do not draw one in the page |
| A window | `Dialog` with `size`: `md` 440, `lg` 560, `xl` 840 px |

Failed is a cross, done a check, waiting a ring, missed a dash, up a dot. Below 12 px a cross cannot be read, so failed is
a diamond there. What is only not included gets a grey dash.

The rule and the few exceptions, each with its reason, are in `scripts/responsive/rule.mjs`. Add one only when the shared
component cannot do it.

It takes three states of each kind of page, about a minute. `--all` takes every state in about three minutes, and
`--dialogs` also opens each menu and dialog at both widths, best together with `--page`. To run parts side by side, give
each its own `AGENT_BROWSER_SESSION`. `--usual` lists every value with the pages that
have it, also what has no rule, such as the room under the head of a card. Numbers do not find everything, so also put a
new page beside its neighbours.

## Look at it with 1, 10 and 400 sites

The check finds boxes that break. It does not tell you that a page is empty with one site or endless with 400, so open
every new screen with 1, 10 and 400 sites, on a phone and on a desktop. One command adds a large team to a local
database: 20 servers and 400 sites in five projects, with deploys, problems, a diary and status pages.

```bash
cargo run -- db:seed fleet   # signs in as the demo user; the demo team is still there, one switch of team away
```

It only runs with `APP_ENV=local`, and changes no other team. The addresses are examples and nothing answers there, so
start only `cargo run -- serve`: a queue worker would try to reach them. Remove the data with the database.

Then let the check open the pages that grow with an account, with the large team:

```bash
node scripts/responsive/check.mjs http://localhost:8020 --fleet
```

Use a second database for it: the check without `--fleet` counts on the small team alone.

## What it reports

| Kind | Meaning |
|---|---|
| `sideways` | The page scrolls sideways. **Fails the run.** |
| `past-edge` | A box runs past the edge of the screen. **Fails the run.** |
| `outside` | Text or a mark ends outside the card it belongs to. **Fails the run.** |
| `collide` | Two pieces of text lie on each other. **Fails the run.** |
| `squeezed` | A few words, such as "3 down", have no room and break into two lines, or a button is under 22 px tall. **Fails the run.** |
| `broken` | The page did not open, or an error took it away. **Fails the run.** |
| `cut-tails` | A box cuts the lower part off letters such as g, j and p. **Fails the run.** |
| `clipped`, `short` | Text is cut off, or ends in an ellipsis with no title to read the rest |
| `long-line` | Running text has more than about 90 characters on a line |
| `overlap`, `covered` | Two controls lie on each other, or something covers a control |
| `uneven` | Two controls side by side (buttons, fields, pickers, joined rows) differ in height, or do not share one middle. **Fails the run.** |
| `odd-height` | With a mouse, a field with a frame is not 32 px tall, or a button is not 32 px or the small 26 px. What is taller on purpose has `data-tall`. **Fails the run.** |
| `square` | A table, bar or box has square corners straight on the page, or its corner sticks out of a rounded card. **Fails the run.** |
| `off-centre` | The words or icon of a button do not sit in its middle |
| `title-gone` | A sheet or dialog is open with its title scrolled away. **Fails the run.** |
| `off-screen`, `bars` | A menu or dialog leaves the screen, or fixed bars take over 40% of its height |
| `target` | A finger has less than 44 px to hit, counted by where a tap really lands |
| `small-text` | A field has text under 16 px, so Safari zooms in |
| `hover-only` | A control shows only when a mouse is over it |

Two controls are small on purpose and are skipped: the line numbers of a log, which keep the height of a line, and the
six digits of a sign-in code, which share the width of a phone.

## The rules behind it

- Below 1024 px, and on any screen that can be touched, controls are 44 px. A small control keeps its look and gets an
  invisible box around it: add `tap-compact`. The rules are at the end of `resources/css/app.css`.
- Controls side by side have one height: 32 px, and 36 px on a touch screen. A search in such a row sits in a
  `bar-field`. A field in a form is 44 px on a touch screen, and so is the button that belongs to it (`beside-field`).
- A choice from a list is a `Picker`, never a `<select>`: a sheet with a search on a phone, a menu on a wider screen.
- `pointer-coarse:` in this project means *any* pointer is a finger, so it also covers a laptop with a touch screen.
- In a row, the name may shrink and end in an ellipsis, with a title. The state and the numbers never shrink or wrap:
  `shrink-0 whitespace-nowrap`. When both do not fit beside a chart or marks, put those on their own line.
- What shows on hover must also be there without a mouse: visible, or in a menu.
- A card that sits in columns of different widths asks for its own width (`@container`), not the window's.
- Running text gets `prose-width`, about 75 characters on a line.
- Rows with the same few values are a `DataTable`. Its column list sets the widths, so long content never moves a
  column. In a narrow card the cells stack under the name and the column names become a line of sort buttons. The
  column names stay in place while the page scrolls, except on a phone. A list the server sends in pages does not sort.
- On a low screen, such as a phone on its side, only the tabs stay in place.

It runs in Chrome with an emulated finger. It does not replace a look at a real phone or at Safari.
