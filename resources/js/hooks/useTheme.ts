import { useCallback, useSyncExternalStore } from 'react';

import {
    asTheme,
    baseOf,
    BRAND,
    cardStyles,
    defaults,
    isHex,
    oldTones,
    paintOf,
    readyTheme,
    readyThemes,
    type Base,
    type CardStyle,
    type Paint,
    type ReadyId,
    type Theme,
} from '@/lib/theme';
import { notify } from '@/lib/toasts';

/*
 * Which theme shows. The choice is one record in this browser, `sokmo:look`: light, dark or system, one theme
 * for the dark and one for the light, the theme somebody made, the accent, and `paint`, the colours worked
 * out from them by lib/theme.ts. It is saved in one go, so it is the old choice or the new one, never half of
 * each. Whoever never chose has no record and gets Raised.
 *
 * The script in resources/views/app.html sets `paint` before the first paint, so it needs no maths and
 * nothing flashes. This hook keeps <html> in step after that, also when the device goes dark or another
 * tab picks a theme. hooks/useAccountTheme.ts keeps the record in step with the account.
 */

export type ThemeChoice = 'system' | 'light' | 'dark';

interface ReadyPick {
    id: ReadyId;
    /** Another card style than the theme's own. */
    cards: CardStyle | null;
}
/** `instead` is what was picked before the own theme took its place. It comes back when that one leaves. */
type Pick = ReadyPick | { id: 'own'; cards: null; instead: ReadyPick };

export interface Picks {
    dark: Pick;
    light: Pick;
    own: Theme | null;
    /** Another accent than Sokmo's, for the ready themes. */
    accent: string | null;
}

export interface State extends Picks {
    mode: ThemeChoice;
}

const LOOK = 'sokmo:look';
/** From before there were themes: light or system, and dimmed or black. */
const [OLD_MODE, OLD_TONE] = ['sokmo:theme', 'sokmo:tone'];
const DARK = '(prefers-color-scheme: dark)';
const STEPS = 50;
/** Dragging in a colour field is one change, not a hundred. */
const TOGETHER_MS = 900;
const NOT_SAVED =
    'This browser did not save your theme, so it goes when you load the page. Allow site data for this page, then choose it again.';

const listeners = new Set<() => void>();
/** The record that could not be saved: it counts until the page loads again. */
let unsaved: string | null = null;
/** Whether somebody was told that this browser does not save. Said once, until it saves again. */
let told = false;

function stored(key: string): string | null {
    if (typeof window === 'undefined') return null;
    if (key === LOOK && unsaved !== null) return unsaved;
    try {
        return window.localStorage.getItem(key);
    } catch {
        return null;
    }
}

/** Whether the browser really keeps it: a full store refuses. What was there before goes only after that. */
function store(record: string): boolean {
    try {
        window.localStorage.setItem(LOOK, record);
    } catch {
        unsaved = record;
        return false;
    }
    unsaved = null;
    told = false;
    for (const key of [OLD_MODE, OLD_TONE]) window.localStorage.removeItem(key);
    return true;
}

const asMode = (value: unknown): ThemeChoice => (value === 'light' || value === 'system' ? value : 'dark');
const fields = (value: unknown) =>
    (typeof value === 'object' && value !== null ? value : {}) as Record<string, unknown>;

function asReady(value: unknown, base: Base): ReadyPick {
    const { id, cards } = fields(value);
    const ready = readyThemes.find((theme) => theme.id === id && theme.base === base);
    if (!ready) return { id: defaults[base], cards: null };
    return { id: ready.id, cards: cardStyles.find((style) => style === cards && style !== ready.cards) ?? null };
}

function asPick(value: unknown, base: Base, own: Theme | null): Pick {
    const { id, instead } = fields(value);
    if (id === 'own' && own?.base === base) return { id, cards: null, instead: asReady(instead, base) };
    return asReady(value, base);
}

function asState(record: string | null): State {
    let kept: Record<string, unknown> = {};
    try {
        kept = fields(JSON.parse(record ?? '{}'));
    } catch {
        // Not ours, or cut off: the default theme.
    }
    const own = asTheme(kept.own);
    return {
        mode: asMode(kept.mode),
        dark: asPick(kept.dark, 'dark', own),
        light: asPick(kept.light, 'light', own),
        own,
        accent: isHex(kept.accent) && kept.accent !== BRAND ? kept.accent : null,
    };
}

/**
 * What somebody chose before there were themes, or null. A tone becomes their own theme, and with "light" or
 * "system" the dark stays Dark. (An old press on Dark left nothing in the browser.)
 */
function fromBefore(): State | null {
    const [mode, tone] = [stored(OLD_MODE), stored(OLD_TONE)];
    const own = oldTones.find((one) => one.name.toLowerCase() === tone) ?? null;
    if (mode === null && !own) return null;
    return asState(JSON.stringify({ mode, own, dark: { id: own ? 'own' : 'dark' } }));
}

const FIRST: State = asState(null);
let last: { from: string; state: State } | null = null;

function read(): State {
    const record = stored(LOOK);
    const from = record ?? `before ${stored(OLD_MODE)} ${stored(OLD_TONE)}`;
    if (last?.from !== from) last = { from, state: record === null ? (fromBefore() ?? FIRST) : asState(record) };
    return last.state;
}
const readMode = () => read().mode;

/** Which base shows for this mode, on this device, now. */
function baseNow(mode: ThemeChoice): Base {
    if (mode !== 'system') return mode;
    return typeof window === 'undefined' || window.matchMedia(DARK).matches ? 'dark' : 'light';
}

const isOwn = (picks: Picks, base: Base) => picks[base].id === 'own';

/** The whole theme that somebody picked for the dark or the light, with their accent and card style. */
export function pickedTheme(picks: Picks, base: Base): Theme {
    const { id, cards } = picks[base];
    if (id === 'own' && picks.own) return picks.own;
    const { id: _, ...ready } = readyTheme(id === 'own' ? defaults[base] : id);
    return { ...ready, accent: picks.accent ?? ready.accent, cards: cards ?? ready.cards };
}

function apply(): void {
    const { mode, ...picks } = read();
    const base = baseNow(mode);
    const theme = pickedTheme(picks, base);
    const root = document.documentElement;
    root.setAttribute('data-theme', base);
    root.setAttribute('data-cards', theme.cards);
    const { set = {}, tone = null } = paintOf(theme, isOwn(picks, base)) ?? {};
    if (tone) root.setAttribute('data-tone', tone);
    else root.removeAttribute('data-tone');
    for (const name of Array.from(root.style))
        if (name.startsWith('--s-') && !(name in set)) root.style.removeProperty(name);
    for (const [name, value] of Object.entries(set)) root.style.setProperty(name, value);
    // The phone's status bar has the colour of the page.
    const page = getComputedStyle(root).getPropertyValue('--s-canvas').trim();
    if (page) document.querySelector('meta[name="theme-color"]')?.setAttribute('content', page);
}

function tell(): void {
    apply();
    listeners.forEach((listener) => listener());
}

function recordOf(state: State): string {
    const paint: Record<Base, Paint | null> = {
        dark: paintOf(pickedTheme(state, 'dark'), isOwn(state, 'dark')),
        light: paintOf(pickedTheme(state, 'light'), isOwn(state, 'light')),
    };
    return JSON.stringify({ ...state, paint });
}

/** For what a person does. The start of a page saves without a word. */
function write(state: State, what?: string): void {
    const kept = store(recordOf(state));
    left = stored(LOOK);
    tell();
    // With the account it comes back when the page loads again.
    if (!pressed(what) && !kept) sayNotSaved();
}

/** Once, until this browser saves again. */
export function sayNotSaved(): void {
    if (unsaved === null || told) return;
    told = true;
    notify('error', NOT_SAVED);
}

let pressed: (what?: string) => boolean = () => false;
let may: () => boolean = () => true;
/**
 * Hears of everything that somebody chooses here, also of Undo. `what` as in `change`. Says whether it goes to the
 * account; when that fails, the listener calls `sayNotSaved`. `allowed` is asked first, before anything changes.
 */
export function onThemePressed(listener: (what?: string) => boolean, allowed: () => boolean): void {
    pressed = listener;
    may = allowed;
}

const asText = (look: unknown) => (typeof look === 'string' ? look : JSON.stringify(look));
/** Whether the record that shows is really in the store: a full one refuses. */
export const lookIsStored = () => unsaved === null;
/** The record of this browser, or null for whoever never chose. */
export const browserLook = () => stored(LOOK);
/** The same, but always one. */
export const currentLook = () => stored(LOOK) ?? recordOf(read());
/** Whether two records are the same choice. The colours worked out from it may be from two versions of Sokmo. */
export const sameLook = (a: unknown, b: unknown) => same(asState(asText(a)), asState(asText(b)));

/** Puts another record here that nobody pressed for just now. Null is the default. */
export function showLook(look: unknown): void {
    if (look !== null) store(recordOf(asState(asText(look))));
    else {
        unsaved = null;
        try {
            for (const key of [LOOK, OLD_MODE, OLD_TONE]) window.localStorage.removeItem(key);
        } catch {
            // Nothing was kept there either.
        }
    }
    past = [];
    latest = null;
    left = stored(LOOK);
    tell();
}

/** The same as a press, so Undo goes back from it. */
export const chooseLook = (look: unknown) => change(asState(asText(look)));

/**
 * Once for each load of the page. A record that is there is only read. It is written when it comes from before
 * there were themes, or when this version of Sokmo works the colours out in another way, and then only if no
 * other tab saved one in the meantime.
 */
export function startTheme(): void {
    const was = stored(LOOK);
    if (was === null && !fromBefore()) return;
    const record = recordOf(read());
    if (record !== was && stored(LOOK) === was) store(record);
    left = stored(LOOK);
    apply();
}

function subscribe(listener: () => void): () => void {
    listeners.add(listener);
    const media = window.matchMedia(DARK);
    const onMedia = () => {
        apply();
        listener();
    };
    const onStorage = (event: StorageEvent) => {
        // Without a key, the other tab emptied the whole store.
        if (event.key === null || event.key === LOOK) {
            unsaved = null;
            told = false;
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

/** A record as the page of themes shows it. */
export const lookState = (look: unknown): State => asState(asText(look));
export const lookTheme = (state: State): Theme => pickedTheme(state, baseNow(state.mode));

/** The saved choice and a setter. The server renders as "dark". */
export function useTheme(): [ThemeChoice, (next: ThemeChoice) => void] {
    const mode = useSyncExternalStore(subscribe, readMode, () => 'dark' as ThemeChoice);
    const set = useCallback((next: ThemeChoice) => change({ mode: next }), []);
    return [mode, set];
}

// ------------------------------------------------------------ the page of themes

let past: State[] = [];
let latest: { what: string; at: number } | null = null;
/** What this tab saved last. */
let left: string | null = null;

/** The steps that can be undone. None of them is left once another tab saved something: it would be lost. */
function steps(): State[] {
    if (past.length > 0 && stored(LOOK) !== left) {
        past = [];
        latest = null;
    }
    return past;
}

const same = (a: State | undefined, b: State) => JSON.stringify(a) === JSON.stringify(b);

/** The state before the field that is still dragged or typed in, or null when this is a new step. */
function dragged(what?: string): State | null {
    const goesOn = what && latest?.what === what && Date.now() - latest.at <= TOGETHER_MS;
    return (goesOn && steps().at(-1)) || null;
}

/** `what` names a field that is dragged or typed in: its steps count as one. */
function change(next: Partial<State>, what?: string): void {
    if (!may()) return;
    const before = read();
    const after = asState(JSON.stringify({ ...before, ...next }));
    if (!dragged(what)) past = [...steps(), before].slice(-STEPS);
    latest = what ? { what, at: Date.now() } : null;
    // The same choice again, or dragged away and back: there is nothing to undo.
    if (same(past.at(-1), after)) {
        past = past.slice(0, -1);
        latest = null;
    }
    write(after, what);
}

export function undoTheme(): void {
    const before = steps().at(-1);
    if (!before || !may()) return;
    past = past.slice(0, -1);
    latest = null;
    write(before);
}

/** The ready theme of this half of the day, also while the own theme is in its place. */
function readyPick(base: Base): ReadyPick {
    const pick = read()[base];
    return pick.id === 'own' ? pick.instead : pick;
}

/** The mode that shows this base now: following the device stays as it is. */
const showing = (base: Base): ThemeChoice => (read().mode === 'system' ? 'system' : base);

export function chooseTheme(id: ReadyId | 'own'): void {
    const { own } = read();
    if (id === 'own' && !own) return;
    const base = id === 'own' ? own!.base : readyTheme(id).base;
    const pick: Pick = id === 'own' ? { id, cards: null, instead: readyPick(base) } : { id, cards: null };
    change({ mode: showing(base), [base]: pick });
}

/** A theme that somebody made or pasted. There is one, and it takes the place of the one before. */
export function takeTheme(theme: Theme, what?: string, mode = showing(theme.base)): void {
    const other = theme.base === 'dark' ? 'light' : 'dark';
    change(
        {
            own: theme,
            mode,
            [theme.base]: { id: 'own', cards: null, instead: readyPick(theme.base) },
            // Perhaps it was the light one and is dark now.
            [other]: readyPick(other),
        },
        what,
    );
}

/** Starts a theme of one's own from the one that shows. */
export function ownTheme(): void {
    const { mode, ...picks } = read();
    takeTheme({ ...pickedTheme(picks, baseNow(mode)), name: 'My theme' });
}

export function editTheme(next: Partial<Omit<Theme, 'base'>>, what?: string): void {
    const { mode, ...picks } = read();
    const base = baseNow(mode);
    const { page, card, name, accent, cards } = next;
    const own = picks[base].id === 'own' ? picks.own : null;
    if (own || page || card || name) {
        const to = page ? baseOf(page) : base;
        // Follows the device, and is for the other half of the day now: whoever edits it has to see it. A page
        // colour that is dragged there and back follows it again.
        const start = dragged(what)?.mode ?? mode;
        const shown = to === baseNow(start) ? start : to;
        takeTheme({ ...(own ?? { ...pickedTheme(picks, base), name: 'My theme' }), ...next, base: to }, what, shown);
    } else {
        change(
            {
                ...(accent && { accent: accent === BRAND ? null : accent }),
                ...(cards && {
                    [base]: {
                        ...picks[base],
                        cards: cards === readyTheme(picks[base].id as ReadyId).cards ? null : cards,
                    },
                }),
            },
            what,
        );
    }
}

/** What the page of themes shows. */
export function useLook(): { state: State; base: Base; theme: Theme; canUndo: boolean } {
    const state = useSyncExternalStore(subscribe, read, () => FIRST);
    const base = useSyncExternalStore(
        subscribe,
        () => baseNow(state.mode),
        () => 'dark' as Base,
    );
    const canUndo = useSyncExternalStore(
        subscribe,
        () => steps().length > 0,
        () => false,
    );
    return { state, base, theme: pickedTheme(state, base), canUndo };
}
