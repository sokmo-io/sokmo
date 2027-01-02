import { router } from '@inertiajs/react';

/*
 * A link with `prefetch` fetches its page when the pointer rests on it, so the click only has to show it.
 */

/** Kept for a moment only: the states of servers and sites on it must still be true when the click comes. */
export const PREFETCH = { cacheFor: '5s' };

const pages = import.meta.glob(['../pages/**/*.tsx', '!**/*.test.tsx']);

/** Inertia fetches the data of the page only; its code would be loaded after the click. */
function loadCode(data: unknown): void {
    const { component } = (typeof data === 'string' ? JSON.parse(data) : data) as { component: string };
    // A file that does not arrive now is asked for again by the click, which also says what went wrong.
    pages[`../pages/${component}.tsx`]?.().catch(() => undefined);
}

/** Starts it for the whole panel. Returns a function that stops it. */
export function watchPagesAhead(): () => void {
    const offPrefetched = router.on('prefetched', ({ detail }) => loadCode(detail.response.data));
    const offFinish = router.on('finish', ({ detail }) => {
        // Something was changed, so a page that was fetched before it may be wrong now.
        if (detail.visit.method !== 'get') router.flushAll();
    });
    return () => {
        offPrefetched();
        offFinish();
    };
}
