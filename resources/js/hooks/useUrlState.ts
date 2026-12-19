import { useCallback, useState } from 'react';

import { useQueryParam } from './useQueryParam';

/**
 * A filter kept in the URL's query string (`?status=down`), so a filtered
 * list can be linked and survives a reload. It changes the address in place
 * (no visit, no history entry) and keeps Inertia's history state.
 */
export function useUrlState(name: string, fallback: string): [string, (next: string) => void] {
    const initial = useQueryParam(name) ?? fallback;
    const [value, setValue] = useState(initial);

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
