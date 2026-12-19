import { useCallback, useSyncExternalStore } from 'react';

/*
 * Dark (the default), light or the system setting. The choice is kept in
 * localStorage (`sokmo:theme`); the script in resources/views/app.html
 * applies it before first paint, and this hook keeps `data-theme` on <html> in step after that,
 * including when the system setting changes or another tab picks a theme.
 */

export type ThemeChoice = 'system' | 'light' | 'dark';

const KEY = 'sokmo:theme';
const DARK = '(prefers-color-scheme: dark)';
const listeners = new Set<() => void>();
let fallback: ThemeChoice = 'dark';

function read(): ThemeChoice {
    try {
        const saved = window.localStorage.getItem(KEY);
        return saved === 'light' || saved === 'system' ? saved : 'dark';
    } catch {
        return fallback;
    }
}

function resolved(choice: ThemeChoice): 'light' | 'dark' {
    if (choice === 'system') {
        return window.matchMedia(DARK).matches ? 'dark' : 'light';
    }
    return choice;
}

function apply(): void {
    document.documentElement.setAttribute('data-theme', resolved(read()));
}

function subscribe(listener: () => void): () => void {
    listeners.add(listener);
    const media = window.matchMedia(DARK);
    const onMedia = () => {
        apply();
        listener();
    };
    const onStorage = (event: StorageEvent) => {
        if (event.key === KEY) {
            apply();
            listener();
        }
    };
    media.addEventListener('change', onMedia);
    window.addEventListener('storage', onStorage);
    return () => {
        listeners.delete(listener);
        media.removeEventListener('change', onMedia);
        window.removeEventListener('storage', onStorage);
    };
}

function write(choice: ThemeChoice): void {
    fallback = choice;
    try {
        if (choice === 'dark') {
            window.localStorage.removeItem(KEY);
        } else {
            window.localStorage.setItem(KEY, choice);
        }
    } catch {
        // Storage blocked: `fallback` carries the choice until reload.
    }
    apply();
    listeners.forEach((listener) => listener());
}

/** The saved choice and a setter. The server renders as "dark". */
export function useTheme(): [ThemeChoice, (next: ThemeChoice) => void] {
    const choice = useSyncExternalStore(subscribe, read, () => 'dark' as ThemeChoice);
    const set = useCallback((next: ThemeChoice) => write(next), []);
    return [choice, set];
}
