import { useCallback, useSyncExternalStore } from 'react';

/*
 * Dark (the default), light or the system setting. The choice is kept in
 * localStorage (`sokmo:theme`); the script in resources/views/app.html
 * applies it before first paint, and this hook keeps `data-theme` on <html> in step after that,
 * including when the system setting changes or another tab picks a theme.
 *
 * Dark comes in three tones (`sokmo:tone`, `data-tone` on <html>): dimmed, dark
 * (the default) and black. The phone's status bar follows the canvas colour.
 */

export type ThemeChoice = 'system' | 'light' | 'dark';
export type DarkTone = 'dimmed' | 'dark' | 'black';
export const darkTones: DarkTone[] = ['dimmed', 'dark', 'black'];

const KEY = 'sokmo:theme';
const TONE_KEY = 'sokmo:tone';
const DARK = '(prefers-color-scheme: dark)';
const listeners = new Set<() => void>();
let fallback: ThemeChoice = 'dark';
let toneFallback: DarkTone = 'dark';

function read(): ThemeChoice {
    try {
        const saved = window.localStorage.getItem(KEY);
        return saved === 'light' || saved === 'system' ? saved : 'dark';
    } catch {
        return fallback;
    }
}

function readTone(): DarkTone {
    try {
        const saved = window.localStorage.getItem(TONE_KEY);
        return saved === 'dimmed' || saved === 'black' ? saved : 'dark';
    } catch {
        return toneFallback;
    }
}

function resolved(choice: ThemeChoice): 'light' | 'dark' {
    if (choice === 'system') {
        return window.matchMedia(DARK).matches ? 'dark' : 'light';
    }
    return choice;
}

function apply(): void {
    const root = document.documentElement;
    root.setAttribute('data-theme', resolved(read()));
    root.setAttribute('data-tone', readTone());
    const canvas = getComputedStyle(root).getPropertyValue('--s-canvas').trim();
    if (canvas) {
        document.querySelector('meta[name="theme-color"]')?.setAttribute('content', canvas);
    }
}

function subscribe(listener: () => void): () => void {
    listeners.add(listener);
    const media = window.matchMedia(DARK);
    const onMedia = () => {
        apply();
        listener();
    };
    const onStorage = (event: StorageEvent) => {
        if (event.key === KEY || event.key === TONE_KEY) {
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

function writeTone(tone: DarkTone): void {
    toneFallback = tone;
    try {
        if (tone === 'dark') {
            window.localStorage.removeItem(TONE_KEY);
        } else {
            window.localStorage.setItem(TONE_KEY, tone);
        }
    } catch {
        // Storage blocked: `toneFallback` carries the choice until reload.
    }
    apply();
    listeners.forEach((listener) => listener());
}

/** Whether dark is showing now (a dark choice, or system on a dark device). */
export function useIsDark(): boolean {
    const [choice] = useTheme();
    return choice === 'dark' || (choice === 'system' && typeof window !== 'undefined' && resolved(choice) === 'dark');
}

/** The saved dark tone and a setter. The server renders as "dark". */
export function useDarkTone(): [DarkTone, (next: DarkTone) => void] {
    const tone = useSyncExternalStore(subscribe, readTone, () => 'dark' as DarkTone);
    const set = useCallback((next: DarkTone) => writeTone(next), []);
    return [tone, set];
}
