import { useSyncExternalStore } from 'react';

/*
 * One timer for every label on screen that ages. It ticks as often as the most eager reader asks,
 * stops while the tab is hidden, and catches up the moment the tab is shown again.
 */

interface Clock {
    now: number;
    listeners: Set<() => void>;
    /** Stable, so React doesn't subscribe again on every render. */
    subscribe: (listener: () => void) => () => void;
    read: () => number;
}

const clocks = new Map<number, Clock>();
let timer: number | undefined;
let period = Infinity;

function clockFor(interval: number): Clock {
    let clock = clocks.get(interval);
    if (!clock) {
        const created: Clock = {
            now: Date.now(),
            listeners: new Set(),
            subscribe: (listener) => {
                created.listeners.add(listener);
                schedule();
                return () => {
                    created.listeners.delete(listener);
                    // A little later, so a re-render that subscribes again keeps the timer.
                    window.setTimeout(schedule, 0);
                };
            },
            read: () => {
                // Nobody reads it, so it stood still: the next reader starts from the real time.
                if (created.listeners.size === 0 && Math.abs(Date.now() - created.now) > 1000) {
                    created.now = Date.now();
                }
                return created.now;
            },
        };
        clock = created;
        clocks.set(interval, clock);
    }
    return clock;
}

function tick(clock: Clock): void {
    clock.now = Date.now();
    clock.listeners.forEach((listener) => listener());
}

/** Ticks the clocks whose interval has passed, give or take the timer's own drift. */
function tickDue(): void {
    clocks.forEach((clock, interval) => {
        if (clock.listeners.size > 0 && Math.abs(Date.now() - clock.now) >= interval - period / 2) {
            tick(clock);
        }
    });
}

function schedule(): void {
    const wanted = document.hidden
        ? Infinity
        : Math.min(...[...clocks].filter(([, clock]) => clock.listeners.size > 0).map(([interval]) => interval));
    if (wanted === period) {
        return;
    }
    window.clearInterval(timer);
    period = wanted;
    timer = Number.isFinite(period) ? window.setInterval(tickDue, period) : undefined;
}

if (typeof document !== 'undefined') {
    document.addEventListener('visibilitychange', () => {
        if (!document.hidden) {
            clocks.forEach((clock) => clock.listeners.size > 0 && tick(clock));
        }
        schedule();
    });
}

const idle = () => () => {};

/** The current time in ms, refreshed every `interval` ms while `active`. */
export function useNow(interval = 30000, active = true): number {
    const clock = clockFor(interval);
    return useSyncExternalStore(active ? clock.subscribe : idle, clock.read, clock.read);
}
