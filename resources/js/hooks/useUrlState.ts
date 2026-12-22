import { useCallback, useState } from 'react';

import { useQueryParam } from './useQueryParam';

/**
 * A filter kept in the URL's query string (`?status=down`), so a filtered
 * list can be linked and survives a reload. It changes the address in place
 * (no visit, no history entry) and keeps Inertia's history state.
 */
export function useUrlState(name: string, fallback: string): [string, (next: string) => void] {
    const visited = useQueryParam(name);
    // After going back, Inertia's own address is the one of the visit, without what was set here since.
    const [value, setValue] = useState(
        () =>
            (typeof window === 'undefined' ? visited : new URLSearchParams(window.location.search).get(name)) ??
            fallback,
    );

    const set = useCallback(
        (next: string) => {
            setValue(next);
            const url = new URL(window.location.href);
            if (next === fallback || next === '') {
                url.searchParams.delete(name);
            } else {
                url.searchParams.set(name, next);
            }
            window.history.replaceState(window.history.state, '', `${url.pathname}${url.search}${url.hash}`);
        },
        [name, fallback],
    );

    return [value, set];
}
