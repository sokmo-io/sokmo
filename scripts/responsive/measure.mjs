/*
 * Runs inside the page (check.mjs sends it over as text), so it must not use anything from outside
 * the function. Returns the layout problems in what is on screen now.
 */
export function measure({ touch, width }) {
    const problems = [];
    const root = document.documentElement;
    const vh = window.innerHeight;
    const edge = root.clientWidth;
    const interactive =
        'a[href], button, input:not([type=hidden]), select, textarea, summary, [role=button], [role=tab], [role=option], [role=menuitem], [role=switch]';

    // Small on purpose: the line numbers of a log keep its line height, and six digits share a phone's width.
    const small = '[data-line] > a[href^="#L"], [aria-label="Authenticator code"] input';

    const layers = [...document.querySelectorAll('dialog[open], [role=menu], [role=listbox]')].filter(
        (el) => shown(el) && !el.parentElement.closest('dialog[open], [role=menu]'),
    );
    // A list with a search field: both are in the popover.
    const scope = layers.at(-1)?.closest('.ui-popover, dialog') ?? layers.at(-1) ?? document.body;
    const everything = [scope, ...scope.querySelectorAll('*')].filter(
        (el) => !el.closest('svg svg, script, style, template') && shown(el) && !forEarsOnly(el),
    );

    // 0. A sheet or dialog shows what it is, also when it opens at a row far down its list.
    const title = scope.matches('dialog') && scope.querySelector('h2');
    if (title && title.getBoundingClientRect().top < scope.getBoundingClientRect().top + 4)
        report('title-gone', scope, `“${title.textContent}” is above what shows`);

    function shown(el) {
        if (!el.checkVisibility({ visibilityProperty: true })) return false;
        const box = el.getBoundingClientRect();
        return box.width > 0 && box.height > 0;
    }
    function forEarsOnly(el) {
        for (let at = el; at && at !== root; at = at.parentElement) {
            const box = at.getBoundingClientRect();
            if (box.width <= 1.5 && box.height <= 1.5 && getComputedStyle(at).overflow !== 'visible') return true;
        }
        return false;
    }
    function name(el) {
        const words = (el.getAttribute('aria-label') || el.innerText || el.value || el.placeholder || '')
            .replace(/\s+/g, ' ')
            .trim()
            .slice(0, 48);
        const look = (typeof el.className === 'string' ? el.className : '').split(/\s+/).slice(0, 5).join('.');
        return `${el.tagName.toLowerCase()}${el.id && !/^[:_«]/.test(el.id) ? '#' + el.id : ''}${look && '.' + look}${words && ` "${words}"`}`;
    }
    /** How much of it shows, with the opacity of everything around it. */
    function seen(el) {
        let opacity = 1;
        for (let at = el; at; at = at.parentElement) opacity *= Number(getComputedStyle(at).opacity);
        return opacity;
    }
    function clear(color) {
        return /, 0\)$|\/ 0\)$|^transparent$/.test(color);
    }
    function report(kind, el, detail) {
        problems.push({ kind, el: typeof el === 'string' ? el : name(el), detail });
    }
    /** The nearest layer that stays put while the page scrolls under it. */
    function layer(el) {
        for (let at = el; at && at !== root; at = at.parentElement) {
            const { position } = getComputedStyle(at);
            if (position === 'fixed' || position === 'sticky') return at;
        }
        return null;
    }
    /** The part of a box that its scrolling or clipping ancestors leave visible. */
    function visiblePart(el, box, from = el.parentElement) {
        let { left, top, right, bottom } = box;
        for (let at = from; at && at !== root && at !== document.body; at = at.parentElement) {
            const style = getComputedStyle(at);
            if (style.overflowX === 'visible' && style.overflowY === 'visible') continue;
            const clip = at.getBoundingClientRect();
            left = Math.max(left, clip.left);
            right = Math.min(right, clip.right);
            top = Math.max(top, clip.top);
            bottom = Math.min(bottom, clip.bottom);
        }
        return { left, top, right, bottom };
    }

    // 1. The page itself scrolls sideways.
    if (root.scrollWidth > edge + 1 || edge > width + 1) {
        const right = (el) => el.getBoundingClientRect().right;
        const widest = [...document.body.querySelectorAll('*')].reduce((a, b) => (right(b) > right(a) ? b : a));
        report('sideways', 'document', `${root.scrollWidth} px wide in ${width}, by ${name(widest)}`);
    }

    // 2. Boxes past the edge, with no scroll container of their own.
    const past = new Set();
    for (const el of everything) {
        const box = el.getBoundingClientRect();
        if (box.right <= edge + 1 && box.left >= -1) continue;
        let held = false;
        for (let at = el.parentElement; at && at !== root; at = at.parentElement) {
            if (getComputedStyle(at).overflowX !== 'visible' && at !== document.body) {
                held = true;
                break;
            }
        }
        if (held) continue;
        past.add(el);
        if (!past.has(el.parentElement)) report('past-edge', el, `${Math.round(box.left)} to ${Math.round(box.right)}`);
    }

    // 3. Text cut off: without an ellipsis (clipped), or with one but no title to read the rest (short).
    const walker = document.createTreeWalker(scope, NodeFilter.SHOW_TEXT);
    const cut = new Set();
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
        const parent = node.parentElement;
        if (!node.data.trim() || parent.closest('svg, script, style') || !shown(parent) || forEarsOnly(parent))
            continue;
        // Rows of a long log are drawn, and get their real height, only when they are on the screen.
        if (!parent.checkVisibility({ contentVisibilityAuto: true })) continue;
        const range = document.createRange();
        range.selectNodeContents(node);
        const text = range.getBoundingClientRect();
        if (!text.width) continue;
        // A box that ends at the foot of the letters cuts the tails off g, j, p, q and y.
        const own = getComputedStyle(parent);
        const size = parseFloat(own.fontSize);
        const room =
            parseFloat(own.paddingBottom) +
            (/auto|alphabetic/.test(own.textBoxEdge ?? '') && /both|end/.test(own.textBoxTrim ?? 'none')
                ? 0
                : (parseFloat(own.lineHeight) || size * 1.2) / 2 - size * 0.36);
        if (own.overflowY !== 'visible' && own.display !== 'inline' && /[gjpqy]/.test(node.data) && room < size * 0.18)
            report('cut-tails', parent, `${room.toFixed(1)} px below the line for ${size} px text`);
        for (let at = parent; at && at !== root && at !== document.body; at = at.parentElement) {
            const style = getComputedStyle(at);
            if (/auto|scroll/.test(style.overflowX + style.overflowY)) break;
            if (style.overflowX === 'visible' && style.overflowY === 'visible') continue;
            const box = at.getBoundingClientRect();
            if (box.width < 2 || box.height < 2) break;
            const wide = text.right > box.right + 1 || text.left < box.left - 1;
            const tall = text.bottom > box.bottom + 3 || text.top < box.top - 3;
            if (!wide && !tall) continue;
            if (cut.has(at)) break;
            cut.add(at);
            const marked = style.textOverflow === 'ellipsis' || style.webkitLineClamp !== 'none';
            const more = at.closest('[title], [aria-label], [data-full]') || at.querySelector('[title]');
            if (!marked) report('clipped', at, wide ? 'cut at the side' : 'cut at the bottom');
            else if (!more) report('short', at, 'ellipsis without a title');
            break;
        }
    }

    // 4. Text and marks outside their card, on top of other text, or squeezed into two lines.
    const cards = new Map();
    /** The nearest framed box around it. None when something in between clips, scrolls or is placed by hand. */
    function card(el) {
        if (cards.has(el)) return cards.get(el);
        const style = getComputedStyle(el);
        const line = (side) => parseFloat(style[`border${side}Width`]) > 0 && !clear(style[`border${side}Color`]);
        const framed = (line('Left') && line('Right')) || !clear(style.backgroundColor);
        const box = el.getBoundingClientRect();
        let found = null;
        if (style.overflowX !== 'visible' || /absolute|fixed/.test(style.position)) found = null;
        else if (framed && box.width >= 120 && box.height >= 24) found = el;
        else if (el.parentElement && el !== document.body && el !== scope) found = card(el.parentElement);
        cards.set(el, found);
        return found;
    }
    const outside = new Set();
    function inCard(el, box) {
        const around = el.parentElement && card(el.parentElement);
        if (!around || outside.has(around) || /absolute|fixed/.test(getComputedStyle(el).position)) return;
        const edges = around.getBoundingClientRect();
        const wide = box.right > edges.right - 1 || box.left < edges.left + 1;
        if (!wide && box.bottom <= edges.bottom + 2 && box.top >= edges.top - 2) return;
        outside.add(around);
        report('outside', el, `${wide ? 'at the side of' : 'above or below'} ${name(around)}`);
    }
    const lines = [];
    const words = document.createTreeWalker(scope, NodeFilter.SHOW_TEXT);
    for (let node = words.nextNode(); node; node = words.nextNode()) {
        const el = node.parentElement;
        const text = node.data.trim();
        if (!text || el.closest('svg, script, style, pre, textarea') || !shown(el) || forEarsOnly(el)) continue;
        if (!el.checkVisibility({ contentVisibilityAuto: true }) || seen(el) < 0.05) continue;
        const range = document.createRange();
        range.selectNodeContents(node);
        const rects = [...range.getClientRects()].filter((box) => box.width > 1);
        if (!rects.length) continue;
        if (getComputedStyle(el).overflowX === 'visible') inCard(el, range.getBoundingClientRect());
        const rows = new Set(rects.map((box) => Math.round(box.top / 4)));
        // A few words in a box of their own, such as "3 down" at the end of a row. A long name may break at its dashes.
        const few = /\s/.test(text) && el.innerText.trim().length <= 14 && getComputedStyle(el).display !== 'inline';
        if (few && rows.size > 1) report('squeezed', el, `${rows.size} lines`);
        const at = layer(el);
        for (const box of rects) {
            const part = visiblePart(el, box, el);
            if (part.right - part.left > 2 && part.bottom - part.top > 2) lines.push({ el, node, at, ...part });
        }
    }
    for (const el of everything)
        if (!el.children.length && !el.innerText && getComputedStyle(el).overflowX === 'visible')
            if (!el.closest('svg')) inCard(el, el.getBoundingClientRect());
    lines.sort((a, b) => a.top - b.top);
    const collided = new Set();
    lines.forEach((a, i) => {
        for (let j = i + 1; j < lines.length && lines[j].top < a.bottom; j++) {
            const b = lines[j];
            if (a.node === b.node || a.at !== b.at || collided.has(a.el)) continue;
            const over = Math.min(a.bottom, b.bottom) - b.top;
            if (Math.min(a.right, b.right) - Math.max(a.left, b.left) <= 3) continue;
            if (over <= 0.35 * Math.min(a.bottom - a.top, b.bottom - b.top)) continue;
            collided.add(a.el);
            report('collide', a.el, `with ${name(b.el)}`);
        }
    });

    // Running text with more than about 90 characters on a line is hard to follow.
    for (const el of everything.filter(
        (el) => el.matches('p, dd, li, span') && !el.querySelector('p, div, a, button'),
    )) {
        const { display, fontFamily, textOverflow } = getComputedStyle(el);
        const text = el.innerText.trim().replace(/\s+/g, ' ');
        if (
            /flex|grid/.test(display) ||
            fontFamily.includes('Mono') ||
            textOverflow === 'ellipsis' ||
            text.length < 100
        )
            continue;
        const range = document.createRange();
        range.selectNodeContents(el);
        const perLine = new Map();
        for (const { top, width } of range.getClientRects())
            perLine.set(Math.round(top / 8), (perLine.get(Math.round(top / 8)) ?? 0) + width);
        const widths = [...perLine.values()];
        const longest = Math.round((text.length * Math.max(...widths)) / widths.reduce((a, b) => a + b, 0));
        if (longest > 92) report('long-line', el, `about ${longest} characters on a line`);
    }

    // 5. Controls on top of each other.
    const controls = everything.filter((el) => el.matches(interactive) && !el.matches(small) && seen(el) > 0.05);
    const placed = controls
        .map((el) => ({ el, layer: layer(el), boxes: [...el.getClientRects()].map((box) => visiblePart(el, box)) }))
        .filter(({ boxes }) => boxes.some((box) => box.right - box.left > 1 && box.bottom - box.top > 1));
    placed.forEach((a, i) => {
        for (const b of placed.slice(i + 1)) {
            if (a.layer !== b.layer || a.el.contains(b.el) || b.el.contains(a.el)) continue;
            const field = [a.el, b.el].some((el) => el.matches('input, textarea'));
            const label = a.el.closest('label') ?? b.el.closest('label');
            if (field && (label || [a.el, b.el].some((el) => getComputedStyle(el).position === 'absolute'))) continue;
            const over = a.boxes.some((p) =>
                b.boxes.some(
                    (q) =>
                        Math.min(p.right, q.right) - Math.max(p.left, q.left) > 3 &&
                        Math.min(p.bottom, q.bottom) - Math.max(p.top, q.top) > 3,
                ),
            );
            if (over) report('overlap', a.el, `with ${name(b.el)}`);
        }
    });

    // 6. Words and icons that do not sit in the middle of their button, and neighbours at different heights.
    const middle = (box) => box.top + box.height / 2;
    const buttons = controls.filter((el) => {
        const { borderTopWidth, borderTopColor, backgroundColor } = getComputedStyle(el);
        const framed = !clear(backgroundColor) || (parseFloat(borderTopWidth) > 0 && !clear(borderTopColor));
        return el.matches('a, button, [role=button]') && framed && el.getBoundingClientRect().height <= 60;
    });
    for (const el of buttons) {
        const box = el.getBoundingClientRect();
        const parts = [...el.querySelectorAll('svg')]
            .filter((icon) => shown(icon) && !forEarsOnly(icon))
            .map((icon) => icon.getBoundingClientRect());
        const inside = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
        for (let node = inside.nextNode(); node; node = inside.nextNode()) {
            if (!node.data.trim() || !shown(node.parentElement) || forEarsOnly(node.parentElement)) continue;
            const range = document.createRange();
            range.selectNodeContents(node);
            parts.push(...range.getClientRects());
        }
        // Two lines, such as a name over a domain, have no single middle.
        if (!parts.length || parts.some((one) => parts.some((other) => one.top - other.top > 10))) continue;
        const off = parts.map((part) => middle(part) - middle(box)).sort((a, b) => Math.abs(b) - Math.abs(a))[0];
        if (Math.abs(off) > 1.5) report('off-centre', el, `${off.toFixed(1)} px from the middle`);
    }
    // A row of joined buttons is one control. A button inside a field belongs to the field.
    const fields = 'select, input:not([type=checkbox], [type=radio], [type=range], [type=file], [type=color])';
    const framed = (el) => {
        const { borderTopWidth, borderTopColor, backgroundColor } = getComputedStyle(el);
        return !clear(backgroundColor) || (parseFloat(borderTopWidth) > 0 && !clear(borderTopColor));
    };
    const joined = (el) => {
        const row = el.closest('[role=toolbar], [role=group], [role=radiogroup], [role=tablist]');
        return row && framed(row) && row.getBoundingClientRect().height <= 60 ? row : el;
    };
    const units = [...new Set([...buttons, ...controls.filter((el) => el.matches(fields))].map(joined))]
        .map((el) => ({ el, box: el.getBoundingClientRect(), layer: layer(el) }))
        .filter(({ box }) => box.height > 0 && box.height <= 60);
    // One height for every field and button with a mouse. What is taller on purpose has `data-tall`.
    const mouse = !touch && width >= 1024;
    for (const { el, box, layer: own } of units) {
        const usual = el.matches(fields) && framed(el) ? [32] : el.matches('.ui-press') ? [26, 32] : [];
        if (
            mouse &&
            usual.length &&
            !el.closest('[data-tall]') &&
            !usual.some((height) => Math.abs(height - box.height) <= 1)
        )
            report('odd-height', el, `${Math.round(box.height)} px tall, not ${usual.join(' or ')}`);
        if (box.height < 22 && el.matches('button, a, input, select') && framed(el) && el.textContent.trim())
            report('squeezed', el, `only ${Math.round(box.height)} px tall`);
        const beside = units
            .filter(
                (other) =>
                    other.el !== el &&
                    other.layer === own &&
                    other.box.left >= box.right - 1 &&
                    other.box.left - box.right <= 24 &&
                    Math.min(box.bottom, other.box.bottom) - Math.max(box.top, other.box.top) >
                        Math.min(box.height, other.box.height) / 2,
            )
            .sort((a, b) => a.box.left - b.box.left)[0];
        if (!beside) continue;
        const taller = beside.box.height - box.height;
        const lower = middle(beside.box) - middle(box);
        if (Math.abs(taller) > 2)
            report(
                'uneven',
                el,
                `${Math.round(box.height)} px beside ${Math.round(beside.box.height)} px of ${name(beside.el)}`,
            );
        else if (Math.abs(lower) > 1) report('uneven', el, `${lower.toFixed(1)} px from ${name(beside.el)}`);
    }

    // Every surface has rounded corners: a card of its own, or the card that it fills.
    const main = document.querySelector('main');
    const corners = [
        ['Top', 'Left'],
        ['Top', 'Right'],
        ['Bottom', 'Left'],
        ['Bottom', 'Right'],
    ];
    const roundness = (style, [y, x]) => parseFloat(style[`border${y}${x}Radius`]);
    for (const el of everything) {
        if (!main?.contains(el) || el === main || el.closest('svg')) continue;
        const box = el.getBoundingClientRect();
        const style = getComputedStyle(el);
        if (box.width < 120 || box.height < 24 || clear(style.backgroundColor)) continue;
        const sharp = corners.filter((corner) => roundness(style, corner) < 2);
        if (!sharp.length || layer(el)) continue;
        let clipped = false;
        let card = el.parentElement;
        for (; card !== main && main.contains(card); card = card.parentElement) {
            const around = getComputedStyle(card);
            const rounded = corners.some((corner) => roundness(around, corner) >= 4);
            if (rounded && around.overflowX !== 'visible') clipped = true;
            if (rounded || !clear(around.backgroundColor)) break;
        }
        if (clipped) continue;
        if (card === main || !main.contains(card)) {
            // A band from edge to edge has no corners to see.
            const page = main.getBoundingClientRect();
            if (box.left > page.left + 1 || box.right < page.right - 1)
                report('square', el, 'square corners on the page');
            continue;
        }
        const around = card.getBoundingClientRect();
        const look = getComputedStyle(card);
        const out = sharp.find(
            ([y, x]) =>
                roundness(look, [y, x]) >= 6 &&
                Math.abs(box[y.toLowerCase()] - around[y.toLowerCase()]) < 2 &&
                Math.abs(box[x.toLowerCase()] - around[x.toLowerCase()]) < 2,
        );
        if (out) report('square', el, `its ${out.join(' ').toLowerCase()} corner sticks out of ${name(card)}`);
    }

    if (layers.length) {
        const box = scope.getBoundingClientRect();
        if (layer(scope) && (box.top < -1 || box.bottom > vh + 1))
            report('off-screen', scope, `${Math.round(box.top)} to ${Math.round(box.bottom)} of ${vh}`);
    }

    // 7. How much of a short screen the bars that stay put leave for the page.
    if (!layers.length && root.scrollHeight > vh + 200) {
        window.scrollTo({ top: (root.scrollHeight - vh) / 2, behavior: 'instant' });
        let covered = 0;
        for (let y = 2; y < vh; y += 4) {
            const hit = document.elementFromPoint(edge / 2, y);
            const bar = hit && layer(hit);
            if (bar && !hit.closest('[data-toast]') && bar.getBoundingClientRect().height < vh * 0.9) covered += 4;
        }
        if (covered > vh * 0.4) report('bars', 'bars', `cover ${Math.round((covered / vh) * 100)}% of ${vh} px`);
    }

    // 8. Fingers: 44 px targets counted by what a tap really hits, visible controls, 16 px fields.
    if (touch) {
        const done = new Set();
        for (const el of everything.filter((el) => el.matches(interactive))) {
            if (el.disabled || el.closest('[inert]')) continue;
            if (seen(el) < 0.05) {
                report('hover-only', el, 'invisible until hovered');
                continue;
            }
            if (
                el.matches('input:not([type=checkbox], [type=radio], [type=range], [type=file]), select, textarea') &&
                parseFloat(getComputedStyle(el).fontSize) < 16
            )
                report('small-text', el, getComputedStyle(el).fontSize);

            const target = el.matches('[type=checkbox], [type=radio]') ? (el.closest('label') ?? el) : el;
            if (done.has(target) || target.matches(small)) continue;
            done.add(target);
            const inSentence =
                target.matches('a, button') &&
                [...target.parentElement.childNodes].some((node) => node.nodeType === 3 && node.data.trim().length > 2);
            if (inSentence) continue;
            target.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
            const box = target.getClientRects()[0];
            if (!box || box.bottom < 0 || box.right < 0) continue;
            const x = box.left + box.width / 2;
            const y = box.top + box.height / 2;
            const hits = (px, py) => {
                const hit = document.elementFromPoint(px, py);
                if (!hit) return false;
                // Another link to the same page is as good, such as the card around a small link.
                const same = target.href && hit.closest('a')?.href === target.href;
                return Boolean(same || target.contains(hit) || hit.closest('label')?.control === el);
            };
            if (!hits(x, y)) {
                const over = document.elementFromPoint(x, y);
                if (over && !over.contains(target) && !over.closest('[data-toast]'))
                    report('covered', target, `by ${name(over)}`);
                continue;
            }
            const reach = (dx, dy) => {
                let far = 0;
                while (far < 44 && hits(x + dx * (far + 1), y + dy * (far + 1))) far += 1;
                return far;
            };
            const wide = box.width >= 44 ? 44 : reach(-1, 0) + reach(1, 0) + 1;
            const tall = reach(0, -1) + reach(0, 1) + 1;
            if (wide < 43 || tall < 43) report('target', target, `${Math.round(wide)}x${Math.round(tall)}`);
        }
    }
    window.scrollTo({ top: 0, behavior: 'instant' });
    return problems;
}
