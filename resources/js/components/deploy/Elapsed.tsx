import { useEffect, useState } from 'react';

import { cn } from '@/lib/cn';

/**
 * The current time, refreshed every `interval` ms while `active`. It skips
 * ticks while the tab is hidden and catches up the moment it is shown again.
 */
export function useNow(interval = 1000, active = true): number {
    const [now, setNow] = useState(() => Date.now());

    useEffect(() => {
        if (!active) {
            return;
        }
        const tick = () => {
            if (!document.hidden) {
                setNow(Date.now());
            }
        };
        tick();
        const timer = window.setInterval(tick, interval);
        document.addEventListener('visibilitychange', tick);
        return () => {
            window.clearInterval(timer);
            document.removeEventListener('visibilitychange', tick);
        };
    }, [interval, active]);

    return now;
}

/** "0:07", "2:41", "1:02:03": a stopwatch, never negative. */
export function formatElapsed(ms: number): string {
    const total = Math.max(0, Math.floor(ms / 1000));
    const hours = Math.floor(total / 3600);
    const minutes = Math.floor((total % 3600) / 60);
    const seconds = String(total % 60).padStart(2, '0');
    return hours > 0 ? `${hours}:${String(minutes).padStart(2, '0')}:${seconds}` : `${minutes}:${seconds}`;
}

/** Spoken form of a stopwatch value: "12 seconds", "2 minutes 41 seconds". */
export function spokenElapsed(ms: number): string {
    const total = Math.max(0, Math.floor(ms / 1000));
    const minutes = Math.floor(total / 60);
    const seconds = total % 60;
    const parts = [
        minutes > 0 && `${minutes} ${minutes === 1 ? 'minute' : 'minutes'}`,
        `${seconds} ${seconds === 1 ? 'second' : 'seconds'}`,
    ].filter(Boolean);
    return parts.join(' ');
}

/**
 * A ticking stopwatch from `since` to now, in tabular mono so the digits
 * never shift. Screen readers get no per-second updates: it is not live.
 */
export function Elapsed({ since, now, className }: { since: number; now: number; className?: string }) {
    const ms = now - since;
    return (
        <time
            dateTime={`PT${Math.max(0, Math.floor(ms / 1000))}S`}
            title={spokenElapsed(ms)}
            className={cn('nums font-mono', className)}
        >
            {formatElapsed(ms)}
        </time>
    );
}
