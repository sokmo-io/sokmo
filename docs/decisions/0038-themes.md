# 0038: Themes

Accepted, 2026-12-26 ([#228](https://github.com/sokmo-io/sokmo/issues/228)), the first part. The maths is in `resources/js/lib/theme.ts`.

## The choice

**A theme is three colours and a style for its cards.** Page, card and accent, and flat, outlined or raised. The panel works out every other colour from these: fields, table heads, lines, text and buttons. So a person makes a theme in a minute, and nobody has to choose forty colours that fit each other.

**What must be read can be read.** Text keeps 4.5:1 on every surface it can stand on. Marks, the focus ring and the edges of fields keep 3:1. A test holds this for hundreds of themes from the worst colours: black, white, grey, and the loudest red, green, blue and yellow.

**A colour that cannot do it moves, and the page says so.** It goes to the nearest lightness that works and keeps its hue: "Made darker, so that all words can be read: #190c2e". Nothing is refused, and nothing changes in silence. The colour that was chosen stays in the theme, so another card can bring it back. Every difference is named, however small: a colour only moves when it could not be read or seen, so none comes from rounding.

**The colours of a state are never part of a theme.** Green is up, amber is slow, red is down and blue is deploying, in every theme. They set the limits for page and card, because they must be read there too. That is why a dark page stays quite dark. An accent that looks like one of them is allowed, and the page names it.

**The card is always lighter than its page**, in the dark and by day. When both cannot be as chosen, the page gives way.

**On a coloured area quiet text becomes stronger.** A chosen card or row, a row under the pointer, and the red, amber, green and blue areas take away contrast. Quiet text there gets the colour of muted text, which is worked out to hold on all of them. The tests look at the colours that arrive on the page: the stylesheet with the painted ones over it.

**Five themes at the start**: Raised, Dark, Harbour, Light and Paper. Each has a reason of its own.

**Raised is the default**, because a card in Dark hardly differs from its page (1.05:1). Whoever chose something before keeps it: "Light" and "Follow this device" stay, with Dark for the dark, and the old tones "Dimmed" and "Black" become the own theme of whoever had them. A press on Dark left nothing in the browser, because Dark was the default. So these people get Raised, and find Dark under Appearance.

**The main button is neutral in the ready themes** and has the accent in an own theme, also when that accent is Sokmo's. A ready theme with another accent has it on the button too: whoever changes the accent wants to see it. "Dimmed" and "Black" stay as they were until somebody changes a colour.

**The choice stays in the browser**, one theme for the day and one for the dark. It is one record, saved in one go, so a full store leaves the old choice whole. A page that opens only reads it, so it cannot take away what another tab just saved. A small script sets it before the first paint, so that nothing flashes. The colours are worked out when somebody chooses, not when a page opens.

**A theme from somebody else is only data.** The text can hold known names and colours like `#1a2b3c`. It can never hold CSS or an address. A name that Sokmo does not know is named and left out, so that a file from a later version still opens. A wrong colour is named with its line, and nothing is used.

## Turned down

- **Free CSS.** One line could hide a warning or load something from another server.
- **A colour for every part.** It is much work for the person, and the first page with a new part would not fit.
- **Refusing a colour.** A person then has to try until one works. The nearest one that works is a better answer.
- **Colours of a state to choose.** Two people of a team must see the same red.

## Not yet

A theme that belongs to the account or to a team, more than one theme of your own, a theme file on the server for everybody, and colours for text, lines and the side menu in the text of a theme.
