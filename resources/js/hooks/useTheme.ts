import { useCallback, useSyncExternalStore } from 'react';
import { flushSync } from 'react-dom';

import {
    asCorners,
    asMenu,
    asOwnTheme,
    asTheme,
    baseOf,
    BRAND,
    cardStyles,
    defaults,
    isHex,
    newKey,
    oldTones,
    paintOf,
    readyTheme,
    readyThemes,
    withOldKey,
    withoutKey,
    type Base,
    type CardStyle,
    type Corners,
    type MenuColour,
    type OwnTheme,
    type Paint,
    type ReadyId,
    type Theme,
    type ThemeChange,
} from '@/lib/theme';
import { surprise } from '@/lib/surprise';
import { notify } from '@/lib/toasts';

/*
 * Which theme shows. The choice is one record in this browser, `sokmo:look`: light, dark or system, one theme
 * for the dark and one for the light, the accent, and `paint`, the colours worked out from them by lib/theme.ts.
 * An own theme is in it as a whole, because the list of them is only on the page of themes. It is saved in one go,
 * so it is the old choice or the new one, never half of each. Whoever never chose has no record and gets Raised.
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
type OwnPick = { id: 'own'; cards: null; instead: ReadyPick; theme: OwnTheme };
type Pick = ReadyPick | OwnPick;

export interface Picks {
    dark: Pick;
    light: Pick;
    /** From before there was a list. It is here until it is in the list (`leaveOldOwn`). */
    own?: Theme;
    /** Another accent than Sokmo's, for the ready themes. */
    accent: string | null;
    /** For the ready themes too. Not there: normal. */
    corners?: Corners;
    /** The same for the side menu. Not there: quiet. */
    menu?: MenuColour;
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
    const { id, instead, theme: kept } = fields(value);
    const theme = asOwnTheme(kept) ?? (own && withOldKey(own));
    if (id === 'own' && theme?.base === base) return { id, cards: null, instead: asReady(instead, base), theme };
    return asReady(value, base);
}

function asState(record: string | null): State {
    let kept: Record<string, unknown> = {};
    try {
        kept = fields(JSON.parse(record ?? '{}'));
    } catch {
        // Not ours, or cut off: the default theme.
    }
    const [own, corners, menu] = [asTheme(kept.own), asCorners(kept.corners), asMenu(kept.menu)];
    return {
        mode: asMode(kept.mode),
        dark: asPick(kept.dark, 'dark', own),
        light: asPick(kept.light, 'light', own),
        ...(own && { own }),
        accent: isHex(kept.accent) && kept.accent !== BRAND ? kept.accent : null,
        ...(corners && { corners }),
        ...(menu && { menu }),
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

/**
 * A theme from "Surprise me" that nobody kept yet. It is only here, in the memory of this tab: the browser and the
 * account still have the theme from before, so that one is back when the page loads again.
 */
let trial: Trial | null = null;
interface Trial {
    theme: Theme;
    /** What somebody wrote to keep it under. */
    name: string;
    /** What shows with it, and the choice that this was made from. */
    look: State;
    from: State;
}
/** All that this tab showed, so that the next one is another one, also after Undo. */
const tried: Theme[] = [];
/** The key of a theme that is in no list. */
const TRIAL = 'trial';
/** What shows: the theme that is tried out, or the one that was chosen. */
function shown(): State {
    // The other half of the day can have changed: renamed or removed here, or in another tab.
    if (trial && trial.from !== read()) tryOut(trial.theme, trial.name);
    return trial?.look ?? read();
}

/** Which base shows for this mode, on this device, now. */
function baseNow(mode: ThemeChoice): Base {
    if (mode !== 'system') return mode;
    return typeof window === 'undefined' || window.matchMedia(DARK).matches ? 'dark' : 'light';
}

const isOwn = (picks: Picks, base: Base) => picks[base].id === 'own';

/** The whole theme that somebody picked for the dark or the light, with their accent and card style. */
export function pickedTheme(picks: Picks, base: Base): Theme {
    const pick = picks[base];
    if (pick.id === 'own') return withoutKey(pick.theme);
    const { id: _, ...ready } = readyTheme(pick.id);
    const { corners, menu } = picks;
    return {
        ...ready,
        accent: picks.accent ?? ready.accent,
        cards: pick.cards ?? ready.cards,
        ...(corners && { corners }),
        ...(menu && { menu }),
    };
}

function apply(): void {
    const { mode, ...picks } = shown();
    const base = baseNow(mode);
    const theme = pickedTheme(picks, base);
    const root = document.documentElement;
    root.setAttribute('data-theme', base);
    root.setAttribute('data-cards', theme.cards);
    if (theme.corners) root.setAttribute('data-corners', theme.corners);
    else root.removeAttribute('data-corners');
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
function write(state: State, what?: string, list?: ThemeChange[]): void {
    const only = list !== undefined && same(state, read());
    const kept = store(recordOf(state));
    left = stored(LOOK);
    tell();
    // With the account it comes back when the page loads again.
    if (!pressed(what, list, only) && !kept) sayNotSaved();
}

/** Once, until this browser saves again. */
export function sayNotSaved(): void {
    if (unsaved === null || told) return;
    told = true;
    notify('error', NOT_SAVED);
}

/** `list` is what it did to the list of own themes, and `only` that nothing else changed. */
type Pressed = (what?: string, list?: ThemeChange[], only?: boolean) => boolean;
let pressed: Pressed = () => false;
let may: () => boolean = () => true;
/**
 * Hears of everything that somebody chooses here, also of Undo. `what` as in `change`. Says whether it goes to the
 * account; when that fails, the listener calls `sayNotSaved`. `allowed` is asked first, before anything changes.
 */
export function onThemePressed(listener: Pressed, allowed: () => boolean): void {
    pressed = listener;
    may = allowed;
}

const asText = (look: unknown) => (typeof look === 'string' ? look : JSON.stringify(look));
/** Whether the record that shows is really in the store: a full one refuses. */
export const lookIsStored = () => unsaved === null;
/** The record of this browser, or null for whoever never chose. */
export const browserLook = () => stored(LOOK);
/** The same, but always one, and without an own theme from before: that one is for the list. */
export function currentLook(): string {
    const [record, { own, ...state }] = [stored(LOOK), read()];
    return record === null || own ? recordOf(state) : record;
}
/** Whether two records are the same choice. The colours worked out from it may be from two versions of Sokmo. */
export function sameLook(a: unknown, b: unknown): boolean {
    const [one, two] = [a, b].map((look) => ({ ...asState(asText(look)), own: undefined }));
    return same(one, two);
}

/** The own theme from before there was a list, as it is in the list. */
export function oldOwnTheme(): OwnTheme | null {
    const { own } = read();
    return own ? withOldKey(own) : null;
}

/** Takes it out of the record. Only once it is somewhere else for sure. */
export function leaveOldOwn(): void {
    if (!read().own) return;
    store(currentLook());
    left = stored(LOOK);
    tell();
}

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
    latest = drag = trial = null;
    left = stored(LOOK);
    tell();
}

/** What a look may leave out. Another look that leaves it out does not keep what was here. */
type Optional = { [K in keyof State]-?: undefined extends State[K] ? K : never }[keyof State];
const LEFT_OUT: Record<Optional, undefined> = {
    own: undefined,
    corners: undefined,
    menu: undefined,
};

/** The same as a press, so Undo goes back from it, with `back` for the list. The own theme from before is the list's. */
export function chooseLook(look: unknown, back: ThemeChange[] = []): void {
    if (may()) trial = null;
    change(
        { ...LEFT_OUT, ...asState(asText(look)), own: undefined },
        undefined,
        back.length > 0 ? { now: [], back } : undefined,
    );
}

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

/** Where Undo goes back to, and what has to happen to the list for it. */
interface Step {
    state: State;
    list?: ThemeChange[];
}
let past: Step[] = [];
let latest: { what: string; at: number } | null = null;
/**
 * The page colour of an own theme can go from dark to light and back, and the theme then stands in the place of another
 * one meanwhile. `from` is how it was before, for as long as nothing else changes.
 */
let drag: { what: string; key: string; from: State } | null = null;
/** What this tab saved last. */
let left: string | null = null;

/** The steps that can be undone. None of them is left once another tab saved something: it would be lost. */
function steps(): Step[] {
    if (stored(LOOK) !== left) {
        past = [];
        latest = drag = null;
        left = stored(LOOK);
    }
    return past;
}

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

/** The state before the field that is still dragged or typed in, or null when this is a new step. */
function dragged(what?: string): State | null {
    const goesOn = what && latest?.what === what && Date.now() - latest.at <= TOGETHER_MS;
    return (goesOn && steps().at(-1)?.state) || null;
}

/** `what` names a field that is dragged or typed in: its steps count as one. */
function change(next: Partial<State>, what?: string, list?: { now: ThemeChange[]; back: ThemeChange[] }): void {
    if (!may()) return;
    // Whoever chooses something else is done with it. To remove or rename one of the list is no choice.
    if (!list || list.now.some((one) => one.add)) trial = null;
    const before = read();
    const after = asState(JSON.stringify({ ...before, ...next }));
    if (!dragged(what)) past = [...steps(), { state: before, ...(list && { list: list.back }) }].slice(-STEPS);
    latest = what ? { what, at: Date.now() } : null;
    if (drag?.what !== what) drag = null;
    // The same choice again, or dragged away and back: there is nothing to undo.
    const from = past.at(-1);
    if (same(from?.state, after) && same(from?.list, list?.now)) {
        past = past.slice(0, -1);
        latest = null;
    }
    write(after, what, list?.now);
}

/** The theme from before the surprise shows again. */
export function endTrial(): void {
    if (!trial) return;
    trial = null;
    fade(tell);
}

export const undoTheme = () => (trial ? endTrial() : stepBack());

function stepBack(): void {
    const before = steps().at(-1);
    if (!before || !may()) return;
    past = past.slice(0, -1);
    latest = drag = null;
    write(before.state, undefined, before.list);
}

/** Raised with Sokmo's accent, normal corners and a quiet menu, whatever the device does. The own themes stay. */
export const resetLook = () => fade(() => change({ ...LEFT_OUT, ...FIRST, own: read().own }));
const isFirst = () => trial === null && same({ ...read(), own: undefined }, FIRST);

/** The ready theme of this half of the day, also while the own theme is in its place. */
function readyPick(base: Base, state = read()): ReadyPick {
    const pick = state[base];
    return pick.id === 'own' ? pick.instead : pick;
}

/** The mode that shows this base now: following the device stays as it is. */
const showing = (base: Base): ThemeChoice => (read().mode === 'system' ? 'system' : base);

export function chooseTheme(id: ReadyId): void {
    const { base } = readyTheme(id);
    change({ mode: showing(base), [base]: { id, cards: null } });
}

const picksOf = (key: string, state = read()) => {
    return (['dark', 'light'] as const).filter((base) => {
        const pick = state[base];
        return pick.id === 'own' && pick.theme.key === key;
    });
};

/** What changes when this own theme shows. The other half of the day keeps its theme, unless it was this one. */
function place(theme: OwnTheme, mode = showing(theme.base), from = read()): Partial<State> {
    return {
        mode,
        dark: from.dark,
        light: from.light,
        ...Object.fromEntries(picksOf(theme.key, from).map((base) => [base, readyPick(base, from)])),
        [theme.base]: { id: 'own', cards: null, instead: readyPick(theme.base, from), theme },
    };
}

export const chooseOwn = (theme: OwnTheme) => change(place(theme));

/** Adds a theme to the list, and shows it. It never takes the place of another one. */
export function addTheme(theme: Theme, key = newKey()): void {
    change(place({ key, ...theme }), undefined, { now: [{ key, theme, add: true }], back: [{ key, theme: null }] });
}

/** Starts a theme of one's own from the one that shows. */
export function ownTheme(name: string): void {
    const { mode, ...picks } = shown();
    addTheme({ ...pickedTheme(picks, baseNow(mode)), name });
}

export function renameTheme(theme: OwnTheme, name: string): void {
    const state = read();
    const next = { ...theme, name };
    change(
        Object.fromEntries(picksOf(theme.key).map((base) => [base, { ...state[base], theme: next }])),
        undefined,
        listed(next, theme),
    );
}

/** Where it showed, the theme from before comes back. Returns what brings it back. */
export function removeTheme(theme: OwnTheme): () => void {
    const { key } = theme;
    const [now, back] = [[{ key, theme: null }], [{ key, theme: withoutKey(theme) }]];
    change(Object.fromEntries(picksOf(key).map((base) => [base, readyPick(base)])), undefined, { now, back });
    const step = past.at(-1);
    return () => (step && steps().at(-1) === step ? stepBack() : change({}, undefined, { now: back, back: now }));
}

const listed = (now: OwnTheme, back: OwnTheme) => ({
    now: [{ key: now.key, theme: withoutKey(now) }],
    back: [{ key: back.key, theme: withoutKey(back) }],
});

/**
 * The colours change softly. A second one never waits for the first, and nothing moves for whoever wants it calm.
 * `drawn` comes when the new ones are on the screen, and not at all when another press was quicker.
 */
function fade(show: () => void, drawn = () => {}): void {
    const calm = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    if (calm || !document.startViewTransition) {
        show();
        return drawn();
    }
    document.documentElement.dataset.fade = '';
    const run = document.startViewTransition(() => flushSync(show));
    // The next one ends this one early.
    run.ready.then(drawn, () => {});
    void run.finished.finally(() => {
        if (run === fading) delete document.documentElement.dataset.fade;
    });
    fading = run;
}
let fading: ViewTransition | null = null;

/** It shows until somebody is done with it, also when the device goes from dark to light meanwhile. */
function tryOut(theme: Theme, name = theme.name): void {
    const from = read();
    trial = { theme, name, from, look: { ...from, ...place({ key: TRIAL, ...theme }, theme.base, from) } };
}

/** The name to keep it under. It is here and not in the page, which is gone while somebody looks at another one. */
export const trialName = () => trial?.name ?? '';
export function nameTrial(name: string): void {
    if (trial) trial.name = name;
}

/** Shows a theme at random. Whoever follows the device gets one for this half of the day. `taken`: of the own themes. */
export function surpriseMe(taken: string[], drawn?: () => void): void {
    const { mode } = read();
    const theme = surprise({ before: tried, taken, only: mode === 'system' ? baseNow(mode) : undefined });
    tried.push(theme);
    tryOut(theme);
    fade(tell, drawn);
}

/** Now it is an own theme like the others, and goes where they go. Returns its key. */
export function keepTrial(name: string): string {
    const key = newKey();
    if (trial) addTheme({ ...trial.theme, name }, key);
    return key;
}

export function editTheme(next: Partial<Omit<Theme, 'base'>>, what?: string): void {
    if (trial) {
        const theme = { ...trial.theme, ...next };
        tryOut({ ...theme, base: baseOf(theme.page) }, trial.name);
        tell();
        return;
    }
    const { mode, ...picks } = read();
    const base = baseNow(mode);
    const pick = picks[base];
    const { page, accent, cards } = next;
    if (pick.id === 'own') {
        const to = page ? baseOf(page) : base;
        const { key } = pick.theme;
        steps();
        if (!what) drag = null;
        else if (drag?.what !== what || drag.key !== key) drag = { what, key, from: read() };
        const from = drag?.from ?? read();
        const theme = { ...pick.theme, ...next, base: to };
        // Follows the device, and is for the other half of the day now: whoever edits it has to see it. A page
        // colour that is dragged there and back follows it again.
        change(place(theme, to === baseNow(from.mode) ? from.mode : to, from), what, listed(theme, pick.theme));
        return;
    }
    change(
        {
            ...(accent && { accent: accent === BRAND ? null : accent }),
            ...('corners' in next && { corners: next.corners }),
            ...('menu' in next && { menu: next.menu }),
            ...(cards && { [base]: { ...pick, cards: cards === readyTheme(pick.id).cards ? null : cards } }),
        },
        what,
    );
}

/** What the page of themes shows. */
export function useLook(): {
    state: State;
    kept: State;
    base: Base;
    theme: Theme;
    trial: Theme | null;
    canUndo: boolean;
    canReset: boolean;
} {
    const state = useSyncExternalStore(subscribe, shown, () => FIRST);
    const kept = useSyncExternalStore(subscribe, read, () => FIRST);
    const shows = useSyncExternalStore(
        subscribe,
        () => trial?.theme ?? null,
        () => null,
    );
    const base = useSyncExternalStore(
        subscribe,
        () => baseNow(state.mode),
        () => 'dark' as Base,
    );
    const canUndo = useSyncExternalStore(
        subscribe,
        () => trial !== null || steps().length > 0,
        () => false,
    );
    const canReset = useSyncExternalStore(
        subscribe,
        () => !isFirst(),
        () => false,
    );
    return { state, kept, base, theme: pickedTheme(state, base), trial: shows, canUndo, canReset };
}
