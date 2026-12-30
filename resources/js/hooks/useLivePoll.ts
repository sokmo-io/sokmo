import { router, usePoll } from '@inertiajs/react';
import { useEffect } from 'react';

import { markPoll } from '@/lib/shownTeam';

interface Watch<T> {
    prop: string;
    changed: (value: T) => boolean;
    reload: string[];
}

/**
 * Reloads the given props every `interval` ms while `active` is true, and
 * stops once it turns false (a deploy finished, a server is ready). In a hidden
 * tab it slows down to every tenth time, or stops with `background: 'pause'`.
 */
export function useLivePoll<T>(
    active: boolean,
    interval: number,
    only: string[] | Watch<T>,
    background: 'throttle' | 'pause' = 'throttle',
    /** Props that the server merges into what is there, to be sent as they are. */
    reset: string[] = [],
    headers?: Record<string, string>,
): void {
    // A poll must not take away the errors of a form that someone is filling in.
    const { start, stop } = usePoll(
        interval,
        () => {
            const options = { reset, headers, preserveErrors: true, onBefore: markPoll };
            if (Array.isArray(only)) return { ...options, only };
            const address = window.location.href;
            return {
                ...options,
                only: [only.prop],
                // With preserved form errors Inertia applies the props but skips onSuccess.
                onBeforeUpdate: ({ props }) => {
                    if (document.hidden || window.location.href !== address) return;
                    if (only.prop in props && only.changed(props[only.prop] as T)) {
                        router.reload({ only: only.reload, preserveErrors: true, onBefore: markPoll });
                    }
                },
            };
        },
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
