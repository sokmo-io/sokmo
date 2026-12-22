/*
 * An open status page asks for itself again every minute and swaps the content. It also tells what
 * happened on a day, by mouse, finger and keyboard: a bar is one tab stop, and the arrow keys go
 * from day to day. Without JavaScript the page reloads itself, and the mouse still shows the days.
 */

const EVERY = 60_000;
const DAYS = '.bar[data-site]';
const FOCUSABLE = `a[href], summary, ${DAYS}`;

let last = Date.now();

const valueOf = (bar: HTMLElement) => Number(bar.getAttribute('aria-valuenow'));
const spoken = (day: HTMLElement) => (day.dataset.day ?? '').replaceAll('\n', '. ');

/** The script runs, so a bar can be used with the keyboard now. */
function prepare(root: ParentNode): void {
    for (const bar of root.querySelectorAll<HTMLElement>(DAYS)) {
        const days = bar.children;
        bar.setAttribute('role', 'slider');
        bar.tabIndex = 0;
        bar.setAttribute('aria-description', bar.getAttribute('aria-label') ?? '');
        bar.setAttribute('aria-label', `${bar.dataset.site}, day by day`);
        bar.setAttribute('aria-valuemin', '1');
        bar.setAttribute('aria-valuemax', String(days.length));
        choose(bar, days.length);
    }
    for (const part of root.querySelectorAll<HTMLDetailsElement>('details[data-keep]')) {
        part.dataset.sent = String(part.open);
    }
}

function choose(bar: HTMLElement, value: number): HTMLElement | null {
    const place = Math.min(bar.children.length, Math.max(1, value));
    const day = bar.children[place - 1];
    if (!(day instanceof HTMLElement)) return null;
    bar.setAttribute('aria-valuenow', String(place));
    bar.setAttribute('aria-valuetext', spoken(day));
    return day;
}

function show(day: HTMLElement | null): void {
    for (const old of document.querySelectorAll('.day.shown')) if (old !== day) old.classList.remove('shown');
    if (!day) return;
    day.classList.add('shown');
    const bar = day.parentElement;
    if (bar) choose(bar, [...bar.children].indexOf(day) + 1);
}

/** The day at the pointer. The whole bar counts, so nobody has to hit a narrow day. */
function under(event: PointerEvent): HTMLElement | null {
    const bar = event.target instanceof Element ? event.target.closest<HTMLElement>(DAYS) : null;
    if (!bar) return null;
    const box = bar.getBoundingClientRect();
    return choose(bar, Math.floor(((event.clientX - box.left) / box.width) * bar.children.length) + 1);
}

/** What stays the same about an element when the page is made again. */
function nameOf(element: HTMLElement): string {
    const name = element.dataset.site ?? element.getAttribute('href') ?? element.parentElement?.dataset.keep;
    return `${element.tagName} ${name}`;
}

/** Takes over what the visitor did: folded groups, the chosen day and the focus. */
function keep(shown: HTMLElement, fresh: HTMLElement): void {
    const parts = [...fresh.querySelectorAll<HTMLDetailsElement>('details[data-keep]')];
    for (const old of shown.querySelectorAll<HTMLDetailsElement>('details[data-keep]')) {
        const part = parts.find((one) => one.dataset.keep === old.dataset.keep);
        // The server opens a group with a problem. It never closes one that somebody may be reading.
        if (part && (old.open || old.dataset.sent === 'true')) part.open = old.open;
    }

    const day = shown.querySelector<HTMLElement>(`${DAYS} .day.shown`);
    const bar = day?.parentElement;
    if (bar) {
        const same = [...fresh.querySelectorAll<HTMLElement>(DAYS)].find((one) => nameOf(one) === nameOf(bar));
        if (same) choose(same, valueOf(bar))?.classList.add('shown');
    }
}

async function refresh(): Promise<void> {
    last = Date.now();
    const response = await fetch(location.pathname + location.search, {
        credentials: 'omit',
        redirect: 'manual',
    }).catch(() => null);
    if (response?.status === 404 || response?.type === 'opaqueredirect') {
        // It was taken offline or moved to its own domain: show what a new visitor sees.
        location.reload();
        return;
    }
    if (!response?.ok) return;

    const next = new DOMParser().parseFromString(await response.text(), 'text/html');
    const fresh = next.getElementById('status');
    const shown = document.getElementById('status');
    if (!fresh || !shown) return;
    if (next.documentElement.dataset.look !== document.documentElement.dataset.look) {
        // The owner changed the colours or the layout, which are outside of what is swapped.
        location.reload();
        return;
    }

    const active = document.activeElement;
    const focused = active instanceof HTMLElement && shown.contains(active) ? nameOf(active) : null;
    const headline = fresh.dataset.headline ?? '';
    const changed = headline !== shown.dataset.headline;
    prepare(fresh);
    keep(shown, fresh);
    shown.replaceWith(fresh);
    document.title = next.title;
    if (focused) {
        const same = [...fresh.querySelectorAll<HTMLElement>(FOCUSABLE)].find((one) => nameOf(one) === focused);
        same?.focus({ preventScroll: true });
    }
    if (changed) {
        const announce = document.getElementById('announce');
        if (announce) announce.textContent = headline;
    }
}

document.documentElement.classList.add('js');
prepare(document);

document.addEventListener('pointerdown', (event) => show(under(event)));
document.addEventListener('pointermove', (event) => {
    const day = under(event);
    if (day || event.pointerType === 'mouse') show(day);
});
document.addEventListener('focusin', (event) => {
    const bar = event.target;
    if (bar instanceof HTMLElement && bar.matches(DAYS) && bar.matches(':focus-visible')) {
        show(choose(bar, valueOf(bar)));
    }
});
document.addEventListener('focusout', () => show(null));
document.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') {
        show(null);
        return;
    }
    const bar = event.target instanceof Element ? event.target.closest<HTMLElement>(DAYS) : null;
    if (!bar || event.altKey || event.ctrlKey || event.metaKey) return;
    const now = valueOf(bar);
    const to = {
        ArrowLeft: now - 1,
        ArrowDown: now - 1,
        ArrowRight: now + 1,
        ArrowUp: now + 1,
        PageDown: now - 7,
        PageUp: now + 7,
        Home: 1,
        End: bar.children.length,
    }[event.key];
    if (to === undefined) return;
    event.preventDefault();
    show(choose(bar, to));
});

if (document.getElementById('status')) {
    setInterval(() => {
        if (!document.hidden && Date.now() - last >= EVERY) void refresh();
    }, 5_000);
    document.addEventListener('visibilitychange', () => {
        if (!document.hidden && Date.now() - last >= EVERY) void refresh();
    });
}

export {};
