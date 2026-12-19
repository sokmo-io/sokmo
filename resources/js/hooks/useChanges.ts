import { useEffect, useRef, useState } from 'react';

/**
 * The ids that arrived since the last render (a poll brought new rows). The
 * first render counts as nothing new, so a page doesn't animate on load.
 */
export function useNewIds(ids: Array<string | number>): Set<string | number> {
    const seen = useRef<Set<string | number> | null>(null);
    const [fresh, setFresh] = useState<Set<string | number>>(new Set());
    const key = ids.join('|');

    useEffect(() => {
        if (seen.current === null) {
            seen.current = new Set(ids);
            return;
        }
        const added = ids.filter((id) => !seen.current!.has(id));
        ids.forEach((id) => seen.current!.add(id));
        if (added.length > 0) {
            setFresh(new Set(added));
        }
        // `key` stands for `ids`.
    }, [key]);

    return fresh;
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
