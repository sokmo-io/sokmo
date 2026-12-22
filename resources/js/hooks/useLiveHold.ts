import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';

import { nextHold, type Hold } from '@/lib/liveFeed';

/**
 * Follow or hold for a live feed (see lib/liveFeed.ts). Call `check` when the reader scrolls. `held` is the
 * newest item to show, or null for all of them; `release` shows everything that waits. Another `view` (a
 * filter) starts at the live end.
 */
export function useLiveHold<Id extends string | number>(
    newest: Id | undefined,
    live: boolean,
    atEnd: () => boolean,
    view = '',
) {
    const [state, setState] = useState<{ hold: Hold<Id>; view: string }>({ hold: null, view });
    const latest = useRef({ newest, live, atEnd, view });
    latest.current = { newest, live, atEnd, view };
    const hold = state.view === view ? state.hold : null;

    const set = useCallback(
        (next: (hold: Hold<Id>) => Hold<Id>) =>
            setState((state) => {
                const { view } = latest.current;
                const before = state.view === view ? state.hold : null;
                const hold = next(before);
                return hold === state.hold && view === state.view ? state : { hold, view };
            }),
        [],
    );
    const check = useCallback(() => {
        const { newest, live, atEnd } = latest.current;
        if (!live || newest === undefined) return set(() => null);
        const end = atEnd();
        set((hold) => nextHold(hold, end, newest));
    }, [set]);

    // Going live while reading further away holds at once.
    useEffect(check, [live, check]);
    // What was let in may have brought the reader to the live end without a scroll.
    useLayoutEffect(() => {
        if (hold !== null) check();
    }, [hold, check]);

    return { held: live ? hold : null, check, release: useCallback(() => set(() => null), [set]) };
}
