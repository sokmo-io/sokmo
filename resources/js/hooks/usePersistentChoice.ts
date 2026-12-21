import { useCallback, useSyncExternalStore } from 'react';

// A failed write must win even when storage still allows reads (e.g. a full quota).
const unsaved = new Map<string, string>();

/** A non-sensitive view preference shared by mounted components and other tabs. */
export function usePersistentChoice<const T extends string>(
    key: string,
    allowed: readonly T[],
    fallback: NoInfer<T>,
): [T, (next: T) => void] {
    const change = `${key}:change`;
    const subscribe = useCallback(
        (listener: () => void) => {
            const onStorage = (event: StorageEvent) => {
                if (event.key === key || event.key === null) {
                    unsaved.delete(key);
                    listener();
                }
            };
            window.addEventListener('storage', onStorage);
            window.addEventListener(change, listener);
            return () => {
                window.removeEventListener('storage', onStorage);
                window.removeEventListener(change, listener);
            };
        },
        [key, change],
    );

    function read(): T {
        if (typeof window === 'undefined') return fallback;
        try {
            const saved = unsaved.get(key) ?? window.localStorage.getItem(key);
            return allowed.find((value) => value === saved) ?? fallback;
        } catch {
            return fallback;
        }
    }

    const set = useCallback(
        (next: T) => {
            if (typeof window === 'undefined' || !allowed.includes(next)) return;
            try {
                if (next === fallback) window.localStorage.removeItem(key);
                else window.localStorage.setItem(key, next);
                unsaved.delete(key);
            } catch {
                unsaved.set(key, next);
            }
            // The browser only sends storage events to other documents.
            window.dispatchEvent(new Event(change));
        },
        [key, allowed, fallback, change],
    );

    return [useSyncExternalStore(subscribe, read, () => fallback), set];
}
