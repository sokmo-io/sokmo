# 0038: Themes

Accepted, 2026-12-26 ([#228](https://github.com/sokmo-io/sokmo/issues/228)), the first part. The maths is in `resources/js/lib/theme.ts`.

## The choice

**A theme is three colours and a style for its cards.** Page, card and accent, and flat, outlined or raised. The panel works out every other colour from these: fields, table heads, lines, text and buttons. So a person makes a theme in a minute, and nobody has to choose forty colours that fit each other.

**What must be read can be read.** Text keeps 4.5:1 on every surface it can stand on. Marks, the focus ring and the edges of fields keep 3:1. A test holds this for hundreds of themes from the worst colours: black, white, grey, and the loudest red, green, blue and yellow.

**A colour that cannot do it moves, and the page says so.** It goes to the nearest lightness that works and keeps its hue: "Made darker, so that all words can be read: #190c2e". Nothing is refused, and nothing changes in silence. The colour that was chosen stays in the theme, so another card can bring it back. Every difference is named, however small: a colour only moves when it could not be read or seen, so none comes from rounding.

**The colours of a state are never part of a theme.** Green is up, amber is slow, red is down and blue is deploying, in every theme. They set the limits for page and card, because they must be read there too. That is why a dark page stays quite dark. An accent that looks like one of them is allowed, and the page names it.

**Corners are sharp, normal or rounder**, and no number of one's own. Buttons, fields, cards and dialogs each have a step, and the steps go together, so a button still fits its card. Every box takes a step (`rounded-md`, `rounded-lg` and so on) and none has a fixed number; a test holds this. Marks of 3px and less, and what is round (switches, dots, badges), stay as they are. A checkbox and the squares of the uptime grid become sharper, but not rounder: round ones would look like another control or a dot. Like the accent, corners go along when somebody changes between the ready themes, and an own theme has its own.

**The side menu is quiet, a deep shade of the accent, or a colour of one's own.** Quiet is close to the page, as it always was. With a colour, the menu is worked out as a small theme of its own: its words, lines, chosen row and badges come from that colour with the same maths and the same limits. So a dark menu can stand beside a light page, and the other way round. A colour moves only when words could not be read on it or when it is too strong, and the page says so. A menu has no cards, so nothing has to stand out from it.

- *The colour is also on the bar at the bottom of a phone*, because that is the menu there. The second menu, of a site or a server, belongs to the page and keeps its colours.
- *What opens over the page has the colours of the page*: the account menu, the dialogs for teams and the tips. The list of teams that opens inside the menu has those of the menu.
- *Like corners, the menu goes along* between the ready themes, and an own theme has its own.
- *Only the choice is saved*, a word or one colour. The browser works out the rest when it draws the menu, so nothing more has to be painted before the panel runs.

**The card is always lighter than its page**, in the dark and by day. When both cannot be as chosen, the page gives way.

**On a coloured area quiet text becomes stronger.** A chosen card or row, a row under the pointer, and the red, amber, green and blue areas take away contrast. Quiet text there gets the colour of muted text, which is worked out to hold on all of them. The tests look at the colours that arrive on the page: the stylesheet with the painted ones over it.

**Five themes at the start**: Raised, Dark, Harbour, Light and Paper. Each has a reason of its own.

**Raised is the default**, because a card in Dark hardly differs from its page (1.05:1). Whoever chose something before keeps it: "Light" and "Follow this device" stay, with Dark for the dark, and the old tones "Dimmed" and "Black" become the own theme of whoever had them. A press on Dark left nothing in the browser, because Dark was the default. So these people get Raised, and find Dark under Appearance.

**The main button is neutral in the ready themes** and has the accent in an own theme, also when that accent is Sokmo's. A ready theme with another accent has it on the button too: whoever changes the accent wants to see it. "Dimmed" and "Black" stay as they were until somebody changes a colour.

**The browser paints from its own copy**, one theme for the day and one for the dark. It is one record, saved in one go, so a full store leaves the old choice whole. A page that opens only reads it, so it cannot take away what another tab just saved. A small script sets it before the first paint, so that nothing flashes. The colours are worked out when somebody chooses, not when a page opens.

**The choice belongs to the account.** The table `user_looks` has one row for each person who chose something. It holds the same record as the browser, with the worked-out colours, because the first page on a new device paints with them before any script of the panel runs. A page brings the row only when the browser does not have it: the browser says "user.at" with each request.

- *The last press wins*, on whatever device. The database gives each save a number that always goes up, so every browser agrees on which one is newer.
- *What was not just pressed never writes over something newer.* That is a theme from before the account had one, and a save that failed and is tried again. The browser names the moment that it knows, and the server refuses when the account has moved on.
- *Two themes from before are a question, not a guess.* The browser keeps its own, the account keeps its own, and Appearance shows both. A browser without any choice counts as a new device and takes the theme of the account. That is also so for somebody who never chose there.
- *"Follow this device" is saved for the account*, with both themes. Each device then goes by its own day and dark. Whoever wants another theme on one device turns "Same on all your devices" off there.
- *While the panel follows the device, one theme is chosen: the one that shows.* The two that take turns have a mark, "Day" and "Night". With two chosen cards it looked as if Sokmo had picked one by itself ([#985](https://github.com/sokmo-io/sokmo/issues/985)).
- *Reset is a choice like the others.* It brings back Raised with Sokmo's accent, corners and menu, for the account too, and no longer follows the device. Own themes stay in the list, and Undo takes it back.
- *Signing out gives the browser the default look.* What only this browser has, turned off or not saved yet, is put away for that person until they sign in there again. A session that ran out keeps the theme on the screen.
- *A save names the person it is for*, and the server refuses it for anybody else. A tab that is older than the session cannot change the theme of whoever signed in after it.
- *An account that starts over with another owner keeps its row*, with a new number and no theme. A browser that still has the old theme sees the higher number and lets go of it, also of a save that waited. A deleted row would look like an account that never had a theme.
- *Turning "Same on all your devices" on asks the server first*, and shows both themes when they differ. Turning it off stops a save that waits.
- *The browser writes down the number of a theme only when it could keep the theme itself.* A full store would otherwise call the old one the newest.
- *The server checks every name and colour again*, as strictly as a pasted theme and with the same rule for names, and nothing else can be in the record. A row that this version cannot read is left alone, and the browser keeps what it has.

**Own themes are a list, and the list belongs to the account.** The table `user_themes` has one row for each, at most 20 for a person. Only Appearance gets the list. The choice carries the own theme that shows as a whole, so no other page needs the list, and the dark and the light can each have an own one.

- *A browser sends what was done, not its list*: this theme is new, changed or gone. Two devices or tabs that add one at the same moment both keep theirs. The account is locked meanwhile, so the limit holds. Removals go first, because they make the room.
- *The list and the choice are saved in one step*, so the theme that shows and the same one in the list never differ.
- *When a choice that waited is refused, a new theme still goes in*, because it writes over nothing. A change or a removal of a theme that is there waits with the choice for the answer on Appearance. "This browser" saves it. "Your account" and "Keep both" let go of it, and Undo after "Your account" brings it back.
- *A press on the list does not take along a choice that waits.* That one goes after it, and only when nobody chose something else since.
- *What the server has not heard yet waits in the browser* and shows there already. A theme that found no room stays in the browser that made it, and Sokmo tries it again when something changes in the list. A choice that shows it stays there too: the account keeps the one before, and the page says so. A new theme that is removed before it was sent is not mentioned at all, and a long list goes in parts.
- *The browser makes the key of a new theme*, so a change that is sent twice is still one.
- *With "Same on all your devices" off, only the choice stays in the browser.* The list is still the account's.
- *A theme that another device removed goes on where it shows*, in a browser with that switch off. An edit there brings it back into the list.
- *The own theme from before the list* gets a key from its colours. Every browser that has it finds the same key, so it is in the list once. It leaves its old place only when the browser or the account has it in the list.
- *A name is only for people.* Sokmo gives a new theme a free one, such as "Harbour 2". Two devices that add "Harbour" at the same moment can still have two with this name, and none is lost.
- *Remove has no question but an Undo*, because nothing else depends on a theme.

**"Surprise me" picks from what goes together**, not any three numbers. A page comes from one of twelve families of tones, each with the accents that suit it. The menu, the cards and the corners are picked with it. A result is thrown away when a colour of it would have to move to be read, or when its accent looks like a state. Three in a row are of three families, and no name comes twice.

- *It is only shown, in the memory of one tab.* The browser and the account keep the theme from before, so a reload brings that one back. Keep makes it an own theme like the others, with a name that is free. Undo is one step, also after many presses.
- *Whoever chooses another theme is done with it.* A change of a colour, the cards, the corners or the menu stays with it. Other pages show it too, so that it can be tried out.
- *Whoever follows the device* gets one for this half of the day. It stays when the device changes meanwhile, so that Keep always takes the theme that shows.
- *With 20 own themes* it can be tried out, and the page says that one has to go before it can be kept.
- *The colours fade for a moment, and nobody waits for it.* A second press ends the first fade. With reduced motion nothing moves.
- *The die on the button has three colours of its own*, each 3:1 on the cards where it stands. They do not follow the new theme: its page and its card are close to each other by design, so a face in the colour of the page could not be seen.

**A theme is shared as a small file**, `harbour.toml`, or as its text. The first line says what it is and the version of the format. That number goes up only when an older Sokmo could read a file wrongly; a new name alone does not need it. The size is checked before anything is read, then that it is text without control signs. The ending does not count, because file pickers on phones do not know `.toml`. The same dialog shows the theme, and nothing changes before "Add theme".

**A theme from somebody else is only data.** The text can hold known names and colours like `#1a2b3c`. It can never hold CSS or an address. A name that Sokmo does not know is named and left out, so that a file from a later version still opens. A wrong colour is named with its line, and nothing is used.

## Turned down

- **Free CSS.** One line could hide a warning or load something from another server.
- **A colour for every part.** It is much work for the person, and the first page with a new part would not fit.
- **Refusing a colour.** A person then has to try until one works. The nearest one that works is a better answer.
- **Colours of a state to choose.** Two people of a team must see the same red.

## Not yet

A theme that belongs to a team, a theme file on the server for everybody, and colours for text and lines in the text of a theme.
