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
    function visiblePart(el, box) {
        let { left, top, right, bottom } = box;
        for (let at = el.parentElement; at && at !== root && at !== document.body; at = at.parentElement) {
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
        const lines = new Map();
        for (const { top, width } of range.getClientRects())
            lines.set(Math.round(top / 8), (lines.get(Math.round(top / 8)) ?? 0) + width);
        const widths = [...lines.values()];
        const longest = Math.round((text.length * Math.max(...widths)) / widths.reduce((a, b) => a + b, 0));
        if (longest > 92) report('long-line', el, `about ${longest} characters on a line`);
    }

    // 4. Controls on top of each other.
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

    // 5. Words and icons that do not sit in the middle of their button, and neighbours at different heights.
    const middle = (box) => box.top + box.height / 2;
    const buttons = controls.filter((el) => {
        const { borderTopWidth, borderTopColor, backgroundColor } = getComputedStyle(el);
        const clear = (color) => /, 0\)$|\/ 0\)$|^transparent$/.test(color);
        const framed = !clear(backgroundColor) || (parseFloat(borderTopWidth) > 0 && !clear(borderTopColor));
        return el.matches('a, button, [role=button]') && framed && el.getBoundingClientRect().height <= 60;
    });
    for (const el of buttons) {
        const box = el.getBoundingClientRect();
        const parts = [...el.querySelectorAll('svg')]
            .filter((icon) => shown(icon) && !forEarsOnly(icon))
            .map((icon) => icon.getBoundingClientRect());
        const words = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
        for (let node = words.nextNode(); node; node = words.nextNode()) {
            if (!node.data.trim() || !shown(node.parentElement) || forEarsOnly(node.parentElement)) continue;
            const range = document.createRange();
            range.selectNodeContents(node);
            parts.push(...range.getClientRects());
        }
        // Two lines, such as a name over a domain, have no single middle.
        if (!parts.length || parts.some((one) => parts.some((other) => one.top - other.top > 10))) continue;
        const off = parts.map((part) => middle(part) - middle(box)).sort((a, b) => Math.abs(b) - Math.abs(a))[0];
        if (Math.abs(off) > 1.5) report('off-centre', el, `${off.toFixed(1)} px from the middle`);
        const next = buttons.find(
            (other) => other.parentElement === el.parentElement && el.compareDocumentPosition(other) & 4,
        );
        const beside = next?.getBoundingClientRect();
        if (beside && beside.top < box.bottom && beside.bottom > box.top && Math.abs(middle(beside) - middle(box)) > 1)
            report('uneven', el, `${(middle(beside) - middle(box)).toFixed(1)} px from ${name(next)}`);
    }

    if (layers.length) {
        const box = scope.getBoundingClientRect();
        if (layer(scope) && (box.top < -1 || box.bottom > vh + 1))
            report('off-screen', scope, `${Math.round(box.top)} to ${Math.round(box.bottom)} of ${vh}`);
    }

    // 6. How much of a short screen the bars that stay put leave for the page.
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

    // 7. Fingers: 44 px targets counted by what a tap really hits, visible controls, 16 px fields.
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
