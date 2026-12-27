import { router } from '@inertiajs/react';
import type { KeyboardEvent } from 'react';

const focusable =
    'a[href], button:not(:disabled), input:not(:disabled):not([type="hidden"]), select:not(:disabled), textarea:not(:disabled), summary, [tabindex]:not([tabindex="-1"])';

/** The controls in `container` that can take focus now, in tab order. */
export function controlsIn(container: Element): HTMLElement[] {
    return [...container.querySelectorAll<HTMLElement>(focusable)].filter((element) =>
        element.checkVisibility({ visibilityProperty: true }),
    );
}

/**
 * Keeps Tab and Shift+Tab inside `container`: past the last control focus
 * wraps to the first, and back. A native modal <dialog> already makes the
 * page inert, but lets focus leave to the browser's own toolbar; this keeps
 * keyboard users in the dialog until they close it.
 */
export function trapTab(event: KeyboardEvent<HTMLElement>, container: HTMLElement | null): void {
    if (event.key !== 'Tab' || !container) {
        return;
    }
    const items = controlsIn(container);
    if (items.length === 0) {
        event.preventDefault();
        return;
    }
    const first = items[0];
    const last = items[items.length - 1];
    if (event.shiftKey && document.activeElement === first) {
        event.preventDefault();
        last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
        event.preventDefault();
        first.focus();
    }
}

/*
 * Focus never ends on <body>. The panel remembers the control used last. When
 * that control goes away (its row was deleted, its menu closed), focus moves to
 * the same control in the next row, else the previous row, else the first
 * control around it (an empty state's action), else the page's title.
 */

interface Gap {
    /** The rows after the removed one, then those before it, nearest first. */
    rows: Element[];
    /** What was around it, from the inside out. */
    around: Element[];
}

/** The control used last, wherever it is. */
let last: HTMLElement | null = null;
/** The control used last on the page itself: dialogs and messages give focus back to it. */
let origin: HTMLElement | null = null;
/** Where `origin` was, once it is gone. */
let gap: Gap | null = null;
let shownPath: string | null = null;
/** The page changed under an open dialog: its title gets focus when the dialog closes. */
let titleWaits = false;
let observer: MutationObserver | null = null;

function remember(element: HTMLElement | null): void {
    last = element;
    if (!element?.closest('dialog, .ui-toasts')) {
        origin = element;
        gap = null;
    }
}

function lost(): boolean {
    return !document.activeElement || document.activeElement === document.body;
}

function walk<T extends Element | Node>(from: T | null, next: (node: T) => T | null): T[] {
    const found: T[] = [];
    for (let at = from; at; at = next(at)) found.push(at);
    return found;
}

function findGap(element: HTMLElement, records: MutationRecord[]): Gap {
    const removalOf = (node: Node) => {
        const root = node.getRootNode();
        return { root, record: records.findLast(({ removedNodes }) => [...removedNodes].some((n) => n === root)) };
    };
    const { root, record } = removalOf(element);
    if (!record) return { rows: [], around: [] };

    const { target, nextSibling, previousSibling } = record;
    const inPlace = (node: Node | null) => (node?.parentNode === target ? node : null);
    const after = inPlace(nextSibling) ?? inPlace(previousSibling)?.nextSibling ?? null;
    const rows = [
        ...walk<Node>(after, (node) => node.nextSibling),
        ...walk<Node>(inPlace(previousSibling), (node) => node.previousSibling),
    ].filter((node): node is Element => node instanceof Element && node.nodeName === root.nodeName);

    const around: Element[] = [];
    for (let at: MutationRecord | undefined = record; at;) {
        around.push(...walk(at.target as Element, (box) => box.parentElement));
        at = at.target.isConnected ? undefined : removalOf(at.target).record;
    }
    return { rows, around };
}

/** The page's title, or the part of the page its address points at. */
function focusTitle(part = ''): void {
    const title =
        (part && document.getElementById(part)) ||
        document.querySelector<HTMLElement>('main h1, h1') ||
        document.getElementById('main');
    if (!title) return;
    if (!title.hasAttribute('tabindex')) title.tabIndex = -1;
    title.focus({ preventScroll: true });
}

function focusNear(gone: HTMLElement, { rows, around }: Gap): void {
    for (const row of rows) {
        const controls = row.isConnected ? controlsIn(row) : [];
        const same = controls.find(
            (control) => control.tagName === gone.tagName && control.textContent === gone.textContent,
        );
        if (controls.length > 0) {
            (same ?? controls[0]).focus();
            return;
        }
    }
    const main = document.getElementById('main');
    for (const box of around) {
        if (!box.isConnected) continue;
        if (box.contains(main)) break;
        const controls = controlsIn(box);
        // An empty page has its guide before its button. Nobody should leave the panel by pressing Enter again.
        const first = controls.find((control) => !control.matches('a[target="_blank"]')) ?? controls[0];
        if (first) {
            first.focus();
            return;
        }
    }
    focusTitle();
}

/**
 * Gives focus back after a dialog closes: to `opener`, or near where it was.
 * Safari does not focus a pressed button, so without an opener the control used last counts.
 */
export function returnFocus(opener: HTMLElement | null): void {
    trace(observer?.takeRecords() ?? []);
    if (titleWaits) {
        titleWaits = false;
        focusTitle();
        return;
    }
    const target = opener && opener !== document.body ? opener : origin;
    if (target?.isConnected && target.checkVisibility()) {
        target.focus({ preventScroll: true });
        // One that is disabled while it works takes focus when it is ready again (settle).
        if (target.matches(':disabled')) last = origin = target;
        return;
    }
    if (target && gap) focusNear(target, gap);
    else focusTitle();
}

function trace(records: MutationRecord[]): void {
    if (origin && !origin.isConnected) gap ??= findGap(origin, records);
}

/** Puts focus back if a change to the page took it away. */
function settle(): void {
    if (!last || !lost()) return;
    const dialog = [...document.querySelectorAll('dialog[open]')].at(-1);
    if (!dialog) {
        returnFocus(null);
    } else if (dialog.contains(last)) {
        last.focus({ preventScroll: true });
    } else {
        (dialog.querySelector<HTMLElement>('[data-autofocus]') ?? controlsIn(dialog)[0])?.focus();
    }
}

/** On another page, focus its title, unless the page put focus in a field. */
function onNavigate(): void {
    const path = window.location.pathname;
    const changed = shownPath !== null && shownPath !== path;
    shownPath = path;
    if (!changed) return;
    if (document.querySelector('dialog[open]')) titleWaits = true;
    else if (!document.activeElement?.matches('input, textarea')) focusTitle(window.location.hash.slice(1));
}

/** Starts it for the whole panel. Returns a function that stops it. */
export function watchFocus(): () => void {
    shownPath = window.location.pathname;
    const onFocus = (event: FocusEvent) => remember(event.target as HTMLElement);
    // A click on an empty spot leaves on purpose; a click on a button counts even where it takes no focus.
    const onClick = (event: MouseEvent) => remember((event.target as Element).closest<HTMLElement>(focusable));
    document.addEventListener('focusin', onFocus, true);
    document.addEventListener('click', onClick, true);
    observer = new MutationObserver((records) => {
        trace(records);
        // A page may move focus itself, so it goes first.
        if (last && lost()) window.requestAnimationFrame(settle);
    });
    observer.observe(document.body, { childList: true, subtree: true, attributeFilter: ['disabled'] });
    const stop = router.on('navigate', onNavigate);
    return () => {
        document.removeEventListener('focusin', onFocus, true);
        document.removeEventListener('click', onClick, true);
        observer?.disconnect();
        observer = last = origin = gap = shownPath = null;
        titleWaits = false;
        stop();
    };
}
