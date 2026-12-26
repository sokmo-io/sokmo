/*
 * Does every page look the same? `readLook` runs inside the page (check.mjs sends it over as text, so it uses
 * nothing from outside) and reads facts: where a card title stands, how large a tile is, how wide the line of
 * an icon. `compareLooks` finds the usual value of each fact and lists the components that have another one.
 */
export function readLook() {
    const facts = [];
    const main = document.querySelector('main');
    const dialog = [...document.querySelectorAll('dialog[open]')].at(-1);
    const scope = dialog ?? main;
    if (!scope) return facts;
    const round = (value) => Math.round(value * 2) / 2;
    const box = (el) => el.getBoundingClientRect();
    const style = (el) => getComputedStyle(el);
    const clear = (color) => /, 0\)$|\/ 0\)$|^transparent$/.test(color);
    const words = (el) => (el.innerText ?? '').replace(/\s+/g, ' ').trim();
    const shown = (el) => {
        if (!el.checkVisibility({ visibilityProperty: true, opacityProperty: true })) return false;
        const { width, height } = box(el);
        return width > 2 && height > 2;
    };
    const lined = (el) => {
        const look = style(el);
        return ['Top', 'Left', 'Bottom', 'Right'].every(
            (side) => parseFloat(look[`border${side}Width`]) > 0 && !clear(look[`border${side}Color`]),
        );
    };

    /** The components around an element, the nearest first. A build without --minify false has only a few names. */
    const fiberKey = Object.keys(scope).find((key) => key.startsWith('__reactFiber$'));
    const nameOf = (type) => {
        const kind = type?.type ?? type?.render ?? type;
        const name = type?.displayName ?? kind?.displayName ?? kind?.name;
        return typeof name === 'string' && name.length > 2 ? name.replace(/\$\d+$/, '') : null;
    };
    function owners(el) {
        const names = [];
        for (let at = el[fiberKey]; at && names.length < 14; at = at.return) {
            if (typeof at.type === 'string' || !at.type) continue;
            const name = nameOf(at.type);
            if (name && names.at(-1) !== name) names.push(name);
        }
        return names;
    }
    const add = (fact, el, value, more = {}) =>
        facts.push({ fact, value: String(value), owners: owners(el), example: words(el).slice(0, 40), ...more });

    // The line of text as it is drawn: a box can be taller than its letters.
    function line(el) {
        const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
        for (let node = walker.nextNode(); node; node = walker.nextNode()) {
            if (!node.data.trim() || !shown(node.parentElement)) continue;
            const range = document.createRange();
            range.selectNodeContents(node);
            return { rect: range.getClientRects()[0], el: node.parentElement };
        }
        return null;
    }
    /** Where the letters stand: the box of a text can be as wide as the card, with the margin inside it. */
    const drawnAt = (el) => {
        const around =
            el.matches('svg, input, img, textarea, select') || lined(el) || !clear(style(el).backgroundColor);
        return around ? box(el) : (line(el)?.rect ?? box(el));
    };
    const letters = (el) => {
        const look = style(el);
        return `${look.fontSize} / ${look.fontWeight}`;
    };

    // Cards: the framed boxes that stand straight on the page.
    const framed = (el) =>
        !el.matches('button, a, input, textarea, label, dialog, svg, svg *, [role=group], nav, nav *') &&
        // A menu lies over the page.
        !el.closest('[popover], [role=menu], [role=listbox]') &&
        parseFloat(style(el).borderTopLeftRadius) >= 6 &&
        lined(el) &&
        box(el).width >= 250 &&
        box(el).height >= 44 &&
        shown(el);
    const candidates = [...scope.querySelectorAll('*')].filter(framed);
    const cards = candidates.filter((el) => !candidates.some((other) => other !== el && other.contains(el)));
    const place = dialog ? 'dialog card' : 'card';
    /** The square around an icon, or the icon itself. */
    const tileOf = (el) => {
        const around = el.matches('svg') ? el.parentElement : null;
        if (!around) return el;
        const { width, height } = box(around);
        const square = Math.abs(width - height) < 1 && width <= 60 && width > box(el).width;
        return square && (lined(around) || !clear(style(around).backgroundColor)) ? around : el;
    };
    const standsOn = (card, el) => {
        for (let at = el.parentElement; at && at !== card; at = at.parentElement)
            if (lined(at) || !clear(style(at).backgroundColor)) return false;
        return true;
    };
    /** Where something starts: at the box that it stands in, or at its letters. A row as wide as the card is no box. */
    const edgeOf = (card, el) => {
        const drawn = (one) => lined(one) || !clear(style(one).backgroundColor) || style(one).boxShadow !== 'none';
        const wide = (one) => box(one).width > box(card).width * 0.9;
        let start = drawn(el) && wide(el) ? (line(el)?.rect ?? box(el)).left : drawnAt(el).left;
        for (let one = el.parentElement; one && one !== card; one = one.parentElement)
            if (drawn(one) && !wide(one)) start = Math.min(start, box(one).left);
        return start;
    };
    /** A bar that stays in sight lies over the cards, wherever they are. */
    const floats = (el) => {
        for (let at = el; at && at !== scope; at = at.parentElement)
            if (/sticky|fixed/.test(style(at).position)) return true;
        return false;
    };
    for (const card of cards) {
        const at = box(card);
        const inner = parseFloat(style(card).borderLeftWidth);
        add(`${place} corner`, card, style(card).borderTopLeftRadius);
        const below = (floats(card) ? [] : cards.filter((other) => !floats(other)))
            .filter((other) => box(other).top >= at.bottom - 1)
            .filter((other) => Math.min(box(other).right, at.right) - Math.max(box(other).left, at.left) > 40)
            .sort((a, b) => box(a).top - box(b).top)[0];
        // Something else in between, such as a heading, makes it no gap between cards.
        const between =
            below &&
            [...scope.querySelectorAll('h2, h3, p, button, a, input')].some(
                (el) =>
                    shown(el) &&
                    box(el).top >= at.bottom - 1 &&
                    box(el).bottom <= box(below).top + 1 &&
                    box(el).left < at.right &&
                    box(el).right > at.left,
            );
        if (below && !between) add(`gap between ${place}s`, card, round(box(below).top - at.bottom));

        const heading = [...card.querySelectorAll('h2, h3')].find((el) => shown(el) && box(el).top - at.top < 64);
        if (heading) {
            const first = line(heading);
            if (first) {
                // A tile or a picture before the title makes another kind of head.
                const before = [...card.querySelectorAll('span, div, svg, img')].find(
                    (el) =>
                        !heading.contains(el) &&
                        !el.contains(heading) &&
                        shown(el) &&
                        box(el).width >= 20 &&
                        box(el).width <= 64 &&
                        Math.abs(box(el).width - box(el).height) < 3 &&
                        box(el).right <= first.rect.left &&
                        box(el).bottom > first.rect.top &&
                        box(el).top < first.rect.bottom + 8,
                );
                const icon = heading.querySelector('svg');
                const start = box(before ?? icon ?? first.el).left;
                const kind = before ? 'head with a tile' : 'card head';
                const said = dialog ? `dialog ${kind}` : kind;
                add(`${said}: left of the title`, heading, round(Math.min(start, first.rect.left) - at.left - inner));
                add(`${said}: middle of the title`, heading, round((first.rect.top + first.rect.bottom) / 2 - at.top));
                add(`${said}: letters`, heading, letters(first.el));
                if (!before) {
                    add(`${said}: icon`, heading, icon ? `${round(box(icon).width)} px` : 'none');
                    const made =
                        heading.closest('.card-header') || owners(heading).includes('CardHeader')
                            ? 'CardHeader'
                            : 'its own';
                    add(`${said}: component`, heading, made);
                    // A name ("Backups") is a CardHeader. A sentence that answers something has 14 px.
                    if (parseFloat(style(first.el).fontSize) < 14) {
                        add(`${said.replace('head', 'name')}: component`, heading, made);
                        add(
                            `${said.replace('head', 'name')}: icon`,
                            heading,
                            icon ? `${round(box(icon).width)} px` : 'none',
                        );
                    }
                } else add(`${said}: tile`, heading, `${round(box(before).width)} px`);
            }
        }

        // The room between the line under a head and what follows it.
        const head = card.querySelector('.card-header');
        if (head && shown(head)) {
            const under = [...card.querySelectorAll('*')]
                .filter(
                    (el) =>
                        !head.contains(el) && !el.contains(head) && shown(el) && box(el).top >= box(head).bottom - 1,
                )
                .filter(
                    (el) =>
                        el.matches('svg, input, img') ||
                        lined(el) ||
                        (parseFloat(style(el).borderTopWidth) > 0 && !clear(style(el).borderTopColor)) ||
                        !clear(style(el).backgroundColor) ||
                        (words(el) && !el.children.length),
                )
                .map((el) => (parseFloat(style(el).borderTopWidth) > 0 ? box(el) : drawnAt(el)).top);
            if (under.length) add(`${place}: room under its head`, card, round(Math.min(...under) - box(head).bottom));
        }

        // The left and right margin of what is in the card: the outermost letters, icons and buttons of each part.
        const seen = new Set();
        const margins = [];
        const ink = [...card.querySelectorAll('p, span, h2, h3, h4, a, button, svg, dt, dd, td, th, li, input')].filter(
            (el) => shown(el) && (el.matches('svg, button, input') || (words(el) && !el.children.length)),
        );
        for (const el of ink) {
            const from = box(el);
            const key = Math.round(from.top / 8);
            if (seen.has(key)) continue;
            const row = ink.filter((other) => Math.abs(box(other).top - from.top) < 10);
            row.forEach((other) => seen.add(Math.round(box(other).top / 8)));
            const left = row.map(tileOf).reduce((a, b) => (drawnAt(b).left < drawnAt(a).left ? b : a));
            const margin = round(edgeOf(card, left) - at.left - inner);
            // Further in is the second column of a row, or a picture in the middle.
            if (margin >= 0 && margin <= 26) {
                add(`${place}: left margin`, left, margin);
                margins.push({ left, margin });
            }
            // A button in a box inside the card has the margin of that box.
            const ends = row.filter((other) => other.matches('button, a') && lined(other) && standsOn(card, other));
            if (ends.length) {
                const right = ends.reduce((a, b) => (box(b).right > box(a).right ? b : a));
                const rest = round(at.right - inner - box(right).right);
                if (rest >= 0 && rest <= 30) add(`${place}: right margin of buttons`, right, rest);
            }
        }
        // The part that stands furthest out has the margin of the card.
        const out = margins.toSorted((a, b) => a.margin - b.margin)[0];
        if (out) add(`${place}: margin`, out.left, out.margin);
    }

    // Icons, marks and tiles.
    const vectors = [...scope.querySelectorAll('svg')].filter((el) => shown(el) && !el.closest('svg svg'));
    for (const svg of vectors) {
        const { width, height } = box(svg);
        const chain = owners(svg);
        const view = svg.viewBox.baseVal;
        if (width > 30 || height > 30 || Math.abs(width - height) > 1) continue;
        // A glyph names itself, also in the build of a release.
        const own = ownType(svg)?.displayName;
        const glyph = view?.width === 16 && Boolean(own);
        // Of a brand, a language or a country, from components/icons. Any other drawing is one of the page.
        const logo = chain.slice(0, 3).some((name) => /^Si[A-Z]|Logo$/.test(name));
        if (glyph) {
            const filled = svg.getAttribute('stroke') === 'none';
            add('icon: size', svg, `${round(width)} px`, { glyph: own, example: own });
            if (!filled) {
                const thick = (parseFloat(style(svg).strokeWidth) * width) / view.width;
                add('icon: line', svg, `${svg.getAttribute('stroke-width')} at ${round(width)} px`, {
                    glyph: own,
                    drawn: Math.round(thick * 100) / 100,
                    example: own,
                });
            }
        } else if (!logo) {
            const known = chain.find((name) =>
                /^(StatusMark|StepIcon|StateShape|NightMark|ReleaseMark|Spinner|Checkbox)$/.test(name),
            );
            add(known ? 'mark: component' : 'icon: drawn in place', svg, known ?? 'its own drawing', {
                size: round(width),
                example: words(svg.closest('li, button, a, p, h1, h2, h3, div') ?? svg).slice(0, 40),
            });
        }
    }
    function ownType(el) {
        for (let at = el[fiberKey]?.return; at; at = at.return)
            if (at.type && typeof at.type !== 'string') return at.type;
        return null;
    }

    // What stands for a state: the first drawing before one of these words.
    const states = {
        good: /^(saved|passed|done|healthy|succeeded|live|up|ready|connected|on|running|active|installed|included)$/i,
        failed: /^(failed|did not restore|down|not running|stopped|error)$/i,
        busy: /^(deploying|building|running now|copying|installing|checking|in progress|working)\b/i,
        waiting: /^(waiting|queued|pending|not yet|to come)\b/i,
        skipped: /^(skipped|missed|not included)\b/i,
    };
    for (const el of scope.querySelectorAll('span, p, dd, td, li, strong')) {
        const said = words(el);
        // PENDING above a column says what the column is.
        if (!said || said.length > 24 || !shown(el) || style(el).textTransform === 'uppercase') continue;
        if ([...el.children].some((child) => words(child) === said)) continue;
        const state = Object.keys(states).find((key) => states[key].test(said));
        if (!state) continue;
        const here = box(el);
        const near = vectors
            .filter((svg) => {
                const at = box(svg);
                const beside = Math.abs((at.top + at.bottom) / 2 - (here.top + here.bottom) / 2) < 8;
                // The icon of a bar that floats over the word is no mark for it.
                if (svg.closest('button, a') !== el.closest('button, a')) return false;
                return beside && at.width <= 22 && at.left <= here.left + 22 && here.left - at.right < 14;
            })
            .sort((a, b) => box(b).right - box(a).right)[0];
        if (!near) continue;
        const mark = owners(near).find((name) => /Mark|Icon|Shape|Glyph/.test(name));
        const shape = ownType(near)?.displayName ?? nameOf(ownType(near)) ?? mark;
        // A drawing of components/marks says what it shows: a dot beside "Failed" is the wrong one.
        const shows = near.dataset.mark ? ` ${near.dataset.mark}` : '';
        add(`mark for ${state}`, near, `${shape ?? 'drawing'}${shows} ${round(box(near).width)} px`, { example: said });
    }

    // The small labels with a state in them: Failed, published, off.
    for (const el of scope.querySelectorAll('span')) {
        const { height } = box(el);
        const look = style(el);
        if (height < 14 || height > 26 || !shown(el) || clear(look.backgroundColor)) continue;
        if (parseFloat(look.borderTopLeftRadius) < height / 2 - 1 || !words(el) || el.closest('button, nav')) continue;
        const said = words(el).replace(/^[^\p{L}\d]+/u, '');
        if (!/^\p{L}/u.test(said) || /^v\d/.test(said) || said.length > 26) continue;
        add('label: first letter', el, /^\p{Lu}/u.test(said) ? 'large' : 'small', { example: said });
        add('label: letters', el, `${letters(line(el)?.el ?? el)} ${/mono/i.test(look.fontFamily) ? 'mono' : 'text'}`, {
            example: said,
        });
        add('label: height', el, round(height), { example: said });
    }

    // Tiles: a small square of its own with one picture in it and nothing to press.
    for (const el of scope.querySelectorAll('span, div, i')) {
        const { width, height } = box(el);
        if (width < 20 || width > 60 || Math.abs(width - height) > 1 || !shown(el)) continue;
        if (words(el) || el.querySelectorAll('svg, img').length < 1) continue;
        const look = style(el);
        if (!lined(el) && clear(look.backgroundColor)) continue;
        if (el.parentElement.closest('svg') || el.matches('button *') === null) continue;
        const corner = parseFloat(look.borderTopLeftRadius);
        const whole = corner >= width / 2 - 1;
        const mark = look.position === 'absolute';
        const kind = mark ? 'mark on a corner' : 'tile';
        const inside = box(el.querySelector('svg, img')).width;
        add(`${kind}: size and corner`, el, `${round(width)} px, ${whole ? 'round' : `${corner} px`}`, {
            example: el.querySelector('svg') ? (nameOf(ownType(el.querySelector('svg'))) ?? '') : 'picture',
        });
        if (!mark) add('tile: picture in it', el, `${round(inside)} in ${round(width)} px`);
    }

    // Buttons with a frame, or the ones that lead.
    const buttons = [...scope.querySelectorAll('button, a')].filter(
        (el) => shown(el) && el.classList.contains('ui-press') && box(el).height <= 48,
    );
    for (const el of buttons) {
        const card = cards.find((one) => one.contains(el));
        const head = el.closest('.card-header');
        // Without an ActionBar the foot is what stands at the bottom.
        const foot =
            dialog &&
            (dialog.querySelector('.action-bar')
                ? el.closest('.action-bar')
                : !el.closest('li, tr') && box(el).top > box(dialog).bottom - 80);
        const row = el.closest('li, tr');
        const where = head
            ? 'card head'
            : foot
              ? 'dialog foot'
              : row
                ? 'row'
                : card
                  ? 'card'
                  : dialog
                    ? 'dialog'
                    : 'page';
        const { width, height } = box(el);
        const said = words(el);
        if (!said) {
            add(`icon button in a ${where}`, el, `${round(width)} x ${round(height)}`, {
                example: el.getAttribute('aria-label') ?? '',
            });
            continue;
        }
        add(`button in a ${where}: height`, el, round(height));
        add(`button in a ${where}: letters`, el, letters(line(el)?.el ?? el));
        // A second label that nobody sees keeps the width when the first one changes.
        const drawn = [...el.querySelectorAll('*'), el].flatMap((part) =>
            [...part.childNodes]
                .filter((node) => node.nodeType === 3 && node.data.trim() && shown(part))
                .map((node) => {
                    const range = document.createRange();
                    range.selectNodeContents(node);
                    return range.getBoundingClientRect();
                }),
        );
        const icons = [...el.querySelectorAll('svg')].filter(shown).map(box);
        const parts = [...drawn, ...icons];
        if (parts.length && !el.closest('[role=tablist], [role=radiogroup], [role=toolbar]')) {
            const look = style(el);
            const free = Math.min(...parts.map((part) => part.left)) - box(el).left - parseFloat(look.paddingLeft);
            const wide = parseFloat(look.paddingLeft);
            // As wide as its column on purpose.
            if (width < 200)
                add('button: room beside its words', el, free > 3 ? 'wider than its words' : 'usual', {
                    extra: round(free * 2),
                });
            add('button: inner margin', el, `${round(wide)} px at ${round(height)} px`);
        }
    }

    // Choices in rows: the last one must not stand alone.
    for (const group of scope.querySelectorAll('[role=radiogroup], fieldset, [role=group]')) {
        const choices = [...group.querySelectorAll('label, [role=radio]')].filter(
            (el) => shown(el) && lined(el) && !el.parentElement.closest('label'),
        );
        if (choices.length < 3) continue;
        const rows = Object.values(Object.groupBy(choices, (el) => Math.round(box(el).top)));
        const lonely = rows.length > 1 && rows[0].length > 1 && rows.at(-1).length === 1;
        const fills = lonely && box(rows.at(-1)[0]).width > box(rows[0][0]).width * 1.5;
        add('choices: last row', group, lonely && !fills ? `1 of ${rows[0].length}` : 'full', {
            example: words(choices.at(-1)).slice(0, 40),
        });
    }

    if (dialog) {
        const title = dialog.querySelector('h2');
        const first = title && line(title);
        if (first) {
            const at = box(dialog);
            add('dialog title: left', title, round(first.rect.left - at.left));
            add('dialog title: middle', title, round((first.rect.top + first.rect.bottom) / 2 - at.top));
            add('dialog title: letters', title, letters(first.el));
        }
        add('dialog: width', dialog, round(box(dialog).width));
        add('dialog: corner', dialog, style(dialog).borderTopLeftRadius);
        return facts;
    }

    const title = main.querySelector('h1');
    if (title && shown(title) && line(title)) {
        const first = line(title);
        const at = box(main);
        add('page title: left', title, round(first.rect.left - at.left));
        add('page title: middle', title, round((first.rect.top + first.rect.bottom) / 2 + window.scrollY));
        add('page title: letters', title, letters(first.el));
        const actions = [...(title.closest('header')?.querySelectorAll('.ui-press') ?? [])].filter(shown);
        if (actions.length) {
            const last = actions.reduce((a, b) => (box(b).right > box(a).right ? b : a));
            const edge = cards.length ? Math.max(...cards.map((card) => box(card).right)) : at.right;
            add('page actions: right end to the cards', last, round(edge - box(last).right));
            add('page actions: height', last, round(box(last).height));
            add('page actions: middle', last, round((box(last).top + box(last).bottom) / 2 + window.scrollY));
        }
        const card = cards.toSorted((a, b) => box(a).top - box(b).top)[0];
        if (card) add('page: left of the cards', card, round(box(card).left - at.left));
    }
    return facts;
}

/** Parts that every page is made of: a difference belongs to the component that uses them. */
const shared =
    /^(Card|CardHeader|Icon|Glyph|Button|Link|Dialog|Time|Tip|Menu|Fragment|Spinner|ActionBar|FormLayout|Provider|Context|Memo|_c\d*|Tile|IconTile|StepIcon|StatusMark|StateMark|StateShape|NightMark|ReleaseMark|StatusLed|PageHeader|Children|Row|Rows|Anonymous|DialogBody|Transition|DropdownMenu|Broken|Picker|IconButton|NativeButton|InertiaLink|LinkButton|AnchorButton|Form|Expand|Pop|Portal|Presence)$|^Si[A-Z]|Logo$|Provider$|Context$/;
export const component = (owners, glyphs) => {
    const names = owners.filter((name) => !shared.test(name) && !glyphs.has(name));
    return names[0] ?? owners.at(-1) ?? 'page';
};

/** The usual value of each fact, by the number of pages that have it, and who has another one. */
export function compareLooks(all) {
    const list = [];
    const glyphs = new Set(all.flatMap(({ glyph }) => glyph ?? []));
    for (const [key, rows] of Map.groupBy(all, ({ fact, view }) => `${fact}|${view}`)) {
        const [fact, view] = key.split('|');
        const values = [...Map.groupBy(rows, ({ value }) => value)]
            .map(([value, same]) => ({ value, same, pages: new Set(same.map(({ page }) => page)).size }))
            .sort((a, b) => b.pages - a.pages || b.same.length - a.same.length);
        // Letters end between two pixels, which nobody sees.
        const near = ({ value }) =>
            fact !== 'icon: drawn in place' && Math.abs(Number(value) - Number(values[0].value)) <= 1;
        const others = values
            // An icon that a page draws itself is a difference, however many do it.
            .slice(fact === 'icon: drawn in place' ? 0 : 1)
            .filter((one) => !near(one))
            .flatMap(({ value, same }) =>
                [...Map.groupBy(same, (row) => component(row.owners, glyphs))].map(([name, places]) => ({
                    component: name,
                    value,
                    places: places.length,
                    pages: [...new Set(places.map(({ page, state }) => page + (state ? ` › ${state}` : '')))],
                    example: places[0].example,
                    owners: places[0].owners.slice(0, 6),
                })),
            );
        list.push({
            fact,
            view,
            usual: values[0].value,
            values: values.map(({ value, same, pages }) => ({ value, pages, places: same.length })),
            others: others.sort((a, b) => b.pages.length - a.pages.length),
        });
    }
    return list.sort((a, b) => a.fact.localeCompare(b.fact) || a.view.localeCompare(b.view));
}
