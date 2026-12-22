import { usePoll } from '@inertiajs/react';
import { useEffect } from 'react';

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
    headers?: Record<string, string>,
): void {
    const { start, stop } = usePoll(interval, () => ({ only, headers }), { autoStart: false, background });

    useEffect(() => {
        if (active) {
            start();
        } else {
            stop();
        }
        return stop;
    }, [active, start, stop]);
}
