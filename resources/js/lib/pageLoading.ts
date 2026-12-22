import { router } from '@inertiajs/react';

import { SHOW_AFTER_MS, SHOWN_FOR_MS } from '@/hooks/useShownBusy';

/*
 * What the panel shows while a visit runs. The page stays as it is. When the answer takes longer than a moment, a
 * bar runs along the top, and a page that is about to be replaced dims. Polls and other background reloads show
 * nothing. Inertia's own bar goes back when a second click replaces the first, and stops when a poll answers.
 */

/** From here on the page says `aria-busy`. A faster answer is not worth announcing. */
const BUSY_AFTER_MS = 100;
/** Filling up, then fading out: `.ui-progress` in app.css. */
const LEAVE_MS = 400;

interface Visit {
    method: string;
    url: URL;
    only: string[];
    async: boolean;
    showProgress: boolean;
    interrupted: boolean;
}

function openBar(): HTMLElement {
    const bar = document.createElement('div');
    bar.id = 'page-progress';
    bar.className = 'ui-progress';
    bar.setAttribute('aria-hidden', 'true');
    bar.append(document.createElement('i'));
    document.body.append(bar);
    // In the top layer, so an open dialog does not hide it.
    if ('showPopover' in bar) {
        bar.popover = 'manual';
        bar.showPopover();
    }
    return bar;
}

/** Starts it for the whole panel. Returns a function that stops it. */
export function watchPageLoading(): () => void {
    const root = document.documentElement;
    let running: Visit | null = null;
    let waits: number[] = [];
    let shown = false;
    let bar: { element: HTMLElement; since: number; closing?: number } | null = null;

    const setBusy = (busy: boolean) => {
        const main = document.querySelector('main');
        if (busy) main?.setAttribute('aria-busy', 'true');
        else main?.removeAttribute('aria-busy');
    };

    /** Dims the page if this visit replaces it; a filter that only changes a list does not. */
    function dim(): void {
        const leaves =
            running?.method === 'get' && !running.only.length && running.url.pathname !== window.location.pathname;
        root.toggleAttribute('data-leaving', leaves);
    }

    function show(): void {
        shown = true;
        dim();
        if (bar) window.clearTimeout(bar.closing);
        else bar = { element: openBar(), since: Date.now() };
    }

    function closeBar(): void {
        if (!bar) return;
        const { element, since } = bar;
        const wait = Math.max(0, since + SHOWN_FOR_MS - LEAVE_MS - Date.now());
        window.clearTimeout(bar.closing);
        bar.closing = window.setTimeout(() => {
            bar = null;
            element.dataset.done = '';
            window.setTimeout(() => element.remove(), LEAVE_MS);
        }, wait);
    }

    function settle(): void {
        running = null;
        shown = false;
        waits.forEach((wait) => window.clearTimeout(wait));
        waits = [];
        root.removeAttribute('data-leaving');
        setBusy(false);
        closeBar();
    }

    const offStart = router.on('start', ({ detail }) => {
        const visit = detail.visit as Visit;
        if (visit.async || !visit.showProgress) return;
        // A click that replaces another one goes on with the wait, and the bar, of the first.
        const replaces = running !== null;
        running = visit;
        if (shown) dim();
        if (replaces) return;
        waits = [
            window.setTimeout(() => running?.method === 'get' && setBusy(true), BUSY_AFTER_MS),
            window.setTimeout(show, SHOW_AFTER_MS),
        ];
    });
    const offFinish = router.on('finish', ({ detail }) => {
        const visit = detail.visit as Visit;
        if (visit.async || !visit.showProgress) return;
        if (!visit.interrupted) return settle();
        // The visit that replaces this one starts right after it.
        const before = running;
        window.setTimeout(() => running === before && settle());
    });

    return () => {
        offStart();
        offFinish();
        settle();
        if (bar) window.clearTimeout(bar.closing);
        bar?.element.remove();
        bar = null;
    };
}
