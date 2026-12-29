import { usePoll } from '@inertiajs/react';
import { useEffect } from 'react';

import { markPoll } from '@/lib/shownTeam';

/**
 * Reloads the given props every `interval` ms while `active` is true, and
 * stops once it turns false (a deploy finished, a server is ready). In a hidden
 * tab it slows down to every tenth time, or stops with `background: 'pause'`.
 */
export function useLivePoll(
    active: boolean,
    interval: number,
    only: string[],
    background: 'throttle' | 'pause' = 'throttle',
    /** Props that the server merges into what is there, to be sent as they are. */
    reset: string[] = [],
    headers?: Record<string, string>,
): void {
    // A poll must not take away the errors of a form that someone is filling in.
    const { start, stop } = usePoll(
        interval,
        () => ({ only, reset, headers, preserveErrors: true, onBefore: markPoll }),
        {
            autoStart: false,
            background,
        },
    );

    useEffect(() => {
        if (active) {
            start();
        } else {
            stop();
        }
        return stop;
    }, [active, start, stop]);
}
