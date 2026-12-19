import { usePoll } from '@inertiajs/react';
import { useEffect } from 'react';

/**
 * Reloads the given props every `interval` ms while `active` is true, and
 * stops once it turns false (a deploy finished, a server is ready).
 */
export function useLivePoll(active: boolean, interval: number, only: string[]): void {
    const { start, stop } = usePoll(interval, { only }, { autoStart: false });

    useEffect(() => {
        if (active) {
            start();
        } else {
            stop();
        }
        return stop;
    }, [active, start, stop]);
}
