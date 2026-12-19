import { useSyncExternalStore } from 'react';

/*
 * One shared clock per interval: every <Time> on a page that asks for a 30 s
 * tick reads the same timer, so a list of 200 rows costs one interval, not
 * 200. The clock pauses while the tab is hidden and catches up on return.
 */

interface Clock {
    now: number;
    listeners: Set<() => void>;
    timer: number | null;
    /** Stable, so React doesn't resubscribe (and restart the clock) on every render. */
    subscribe: (listener: () => void) => () => void;
    read: () => number;
}

const clocks = new Map<number, Clock>();

function clockFor(interval: number): Clock {
    let clock = clocks.get(interval);
    if (!clock) {
        const created: Clock = {
            now: Date.now(),
            listeners: new Set(),
            timer: null,
            subscribe: (listener) => {
                created.listeners.add(listener);
                start(created, interval);
                return () => {
                    created.listeners.delete(listener);
                    // Stop a little later, so a re-render that unsubscribes and subscribes again keeps the clock.
                    window.setTimeout(() => created.listeners.size === 0 && stop(created), 0);
                };
            },
            read: () => created.now,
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

function start(clock: Clock, interval: number): void {
    if (clock.timer === null && typeof window !== 'undefined') {
        clock.timer = window.setInterval(() => {
            if (!document.hidden) {
                tick(clock);
            }
        }, interval);
        // The clock may have slept a long time: catch up once, after this render.
        if (Date.now() - clock.now > 1000) {
            window.setTimeout(() => tick(clock), 0);
        }
    }
}

function stop(clock: Clock): void {
    if (clock.timer !== null) {
        window.clearInterval(clock.timer);
        clock.timer = null;
    }
}

if (typeof document !== 'undefined') {
    document.addEventListener('visibilitychange', () => {
        if (!document.hidden) {
            clocks.forEach((clock) => clock.listeners.size > 0 && tick(clock));
        }
    });
}

/** The current time in ms, refreshed every `interval` ms while anything on screen reads it. */
export function useNow(interval = 30000): number {
    const clock = clockFor(interval);
    return useSyncExternalStore(clock.subscribe, clock.read, clock.read);
}
