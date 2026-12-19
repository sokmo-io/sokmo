import { useCallback, useSyncExternalStore } from 'react';

/*
 * Whether the desktop sidebar is folded down to its icon rail. Kept in
 * localStorage so it survives reloads, and shared between tabs through the
 * storage event. The server always renders the full sidebar.
 */

const KEY = 'sokmo:sidebar';
const listeners = new Set<() => void>();

/** Used when localStorage is blocked (some private modes): lasts until reload. */
let fallback = false;

function snapshot(): boolean {
    try {
        return window.localStorage.getItem(KEY) === 'collapsed';
    } catch {
        return fallback;
    }
}

function subscribe(listener: () => void): () => void {
    listeners.add(listener);
    const onStorage = (event: StorageEvent) => {
        if (event.key === KEY) {
            listener();
        }
    };
    window.addEventListener('storage', onStorage);
    return () => {
        listeners.delete(listener);
        window.removeEventListener('storage', onStorage);
    };
}

function write(collapsed: boolean): void {
    fallback = collapsed;
    try {
        window.localStorage.setItem(KEY, collapsed ? 'collapsed' : 'expanded');
    } catch {
        // Storage blocked: `fallback` carries the choice.
    }
    listeners.forEach((listener) => listener());
}

export function useSidebarCollapsed(): [boolean, (next: boolean) => void] {
    const collapsed = useSyncExternalStore(subscribe, snapshot, () => false);
    const set = useCallback((next: boolean) => write(next), []);
    return [collapsed, set];
}
