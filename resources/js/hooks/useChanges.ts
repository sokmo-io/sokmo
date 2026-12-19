import { useEffect, useRef, useState } from 'react';

/**
 * The ids that arrived since the last render (a poll brought new rows). The
 * first render counts as nothing new, so a page doesn't animate on load.
 */
export function useNewIds(ids: Array<string | number>): Set<string | number> {
    const seen = useRef<Set<string | number> | null>(null);
    const fresh = useRef<Set<string | number>>(new Set());
    const lastKey = useRef<string | null>(null);
    const key = ids.join('|');

    // Worked out during render, not in an effect, so a new row is marked in
    // its very first render: its enter transition (@starting-style) only
    // runs when the element is created with the class already on it.
    if (lastKey.current !== key) {
        lastKey.current = key;
        if (seen.current === null) {
            seen.current = new Set(ids);
        } else {
            const added = ids.filter((id) => !seen.current!.has(id));
            ids.forEach((id) => seen.current!.add(id));
            if (added.length > 0) {
                fresh.current = new Set(added);
            }
        }
    }

    return fresh.current;
}

/**
 * Which keys changed their value since the last render, e.g. a site that went
 * from up to down between two polls. Each stays marked for 1.2 s, long enough
 * for the row flash; `onChange` hears about it (for a spoken announcement).
 */
export function useChangedKeys(
    values: Record<string, string | undefined>,
    onChange?: (key: string, from: string | undefined, to: string | undefined) => void,
): Set<string> {
    const before = useRef<Record<string, string | undefined> | null>(null);
    const [changed, setChanged] = useState<Set<string>>(new Set());
    const signature = JSON.stringify(values);

    useEffect(() => {
        const previous = before.current;
        before.current = values;
        if (!previous) {
            return;
        }
        const keys = Object.keys(values).filter((key) => key in previous && previous[key] !== values[key]);
        if (keys.length === 0) {
            return;
        }
        keys.forEach((key) => onChange?.(key, previous[key], values[key]));
        setChanged(new Set(keys));
        const timer = window.setTimeout(() => setChanged(new Set()), 1200);
        return () => window.clearTimeout(timer);
        // `signature` stands for `values`.
    }, [signature]);

    return changed;
}
