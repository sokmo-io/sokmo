import { router } from '@inertiajs/react';
import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from 'react';

import { hotkeysOnSnapshot, hotkeysSnapshot, registerHotkey, subscribeHotkeys, type HotkeyGroup } from '@/lib/hotkeys';

interface Options {
    description: string;
    group: HotkeyGroup;
    /** Leave it registered only while true (e.g. only when the user may deploy). */
    enabled?: boolean;
    hidden?: boolean;
}

/** Registers a key or sequence ("d", "g s") while the component is shown. */
export function useHotkey(keys: string, run: (event: KeyboardEvent) => void, options: Options): void {
    const runRef = useRef(run);
    runRef.current = run;
    const { description, group, enabled = true, hidden } = options;

    useEffect(() => {
        if (!enabled) {
            return;
        }
        return registerHotkey({ keys, description, group, hidden, run: (event) => runRef.current(event) });
    }, [keys, description, group, enabled, hidden]);
}

/** Every registered key, for the shortcut sheet. */
export function useRegisteredHotkeys() {
    return useSyncExternalStore(subscribeHotkeys, hotkeysSnapshot, hotkeysSnapshot);
}

/** False once this person turned the single-key shortcuts off. */
export function useHotkeysOn(): boolean {
    return useSyncExternalStore(subscribeHotkeys, hotkeysOnSnapshot, () => true);
}

interface ListNav {
    /** The row the keyboard is on, or -1. */
    active: number;
    setActive: (index: number) => void;
    /** Spread on each row: marks the active one and scrolls it into view. */
    rowProps: (index: number) => { 'data-kbd-active'?: true; ref?: (node: HTMLElement | null) => void };
}

/**
 * J and K move a visible focus row through a list, Enter opens it. The row
 * gets `data-kbd-active`, which the `kbd-row` utility draws as an inset ring.
 * `hrefs[i]` is where Enter goes; `onOpen` overrides it.
 */
export function useListNav(hrefs: Array<string | null | undefined>, onOpen?: (index: number) => void): ListNav {
    const [active, setActive] = useState(-1);
    const count = hrefs.length;
    const current = active >= count ? count - 1 : active;
    const nodeRef = useRef<HTMLElement | null>(null);

    useEffect(() => {
        if (current >= 0) {
            nodeRef.current?.scrollIntoView({ block: 'nearest' });
        }
    }, [current]);

    useHotkey('j', () => setActive((index) => Math.min(index + 1, count - 1)), {
        description: 'Next row',
        group: 'Lists',
        enabled: count > 0,
    });
    useHotkey('k', () => setActive((index) => Math.max(index - 1, 0)), {
        description: 'Previous row',
        group: 'Lists',
        enabled: count > 0,
    });
    useHotkey(
        'enter',
        () => {
            if (onOpen) {
                onOpen(current);
                return;
            }
            const href = hrefs[current];
            if (href) {
                router.visit(href);
            }
        },
        { description: 'Open the row', group: 'Lists', enabled: current >= 0 },
    );
    useHotkey('escape', () => setActive(-1), {
        description: 'Leave the list',
        group: 'Lists',
        enabled: current >= 0,
        hidden: true,
    });

    const rowProps = useCallback(
        (index: number) =>
            index === current
                ? {
                      'data-kbd-active': true as const,
                      ref: (node: HTMLElement | null) => {
                          nodeRef.current = node;
                      },
                  }
                : {},
        [current],
    );

    return { active: current, setActive, rowProps };
}
