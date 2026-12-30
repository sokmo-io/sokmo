import type { HttpClient } from '@inertiajs/core';
import { http, router } from '@inertiajs/react';
import { useEffect, useMemo, useSyncExternalStore } from 'react';

import { withOldKey, type OwnTheme, type ThemeChange } from '@/lib/theme';
import { MOST_THEMES } from '@/lib/themeFile';
import { notify } from '@/lib/toasts';

import {
    browserLook,
    chooseLook,
    endTrial,
    currentLook,
    leaveOldOwn,
    lookIsStored,
    lookState,
    oldOwnTheme,
    onThemePressed,
    sameLook,
    sayNotSaved,
    showLook,
    type Picks,
} from './useTheme';

/*
 * The theme follows the account. What shows is always the record in this browser (useTheme.ts), so the first
 * paint is as fast as without an account. `sokmo:account` says whose record that is and how it stands:
 *
 * - nothing more than `at`: as in the account at that moment. A newer one of the account takes its place.
 * - pending: chosen here and not saved yet. Nothing takes its place, and it is sent again.
 * - ask: this browser and the account had different themes from before. Nothing changes until the person says
 *   on Appearance which one it is.
 * - off: this browser keeps its own theme.
 *
 * The list of own themes is the account's, also while the theme of this browser is off. Only the page of themes has
 * it. What somebody does with it waits in `themes` until the server has it. It goes along with the choice, and the
 * server saves both or refuses both. Only new themes always go in.
 *
 * An account that starts over with another owner has no theme and a higher `at`. That ends all of these.
 *
 * What was pressed just now (`fresh`) is saved in any case: the last press wins, on whatever device. A choice that
 * waited is only saved when nobody saved something else since `at`, and a press on the list does not take it along.
 *
 * The script in app.html decides the same way before the first paint. useAccountTheme.test.tsx compares them.
 */

/** What the server sends (src/support/look.rs). `at` is 0 as long as nobody saved one. */
export interface Sent {
    user: number;
    at: number;
    look: unknown;
}
type Waiting = Omit<ThemeChange, 'key'> & {
    /** The list has no room for it. It stays here until something else changes in the list. */
    full?: true;
    /** The server refused it together with the choice. It waits for the answer to the question (`ask`). */
    held?: true;
    /** A new theme that the server surely does not have: it never left this browser, or found no room. */
    here?: true;
};
interface Person {
    at: number;
    themes?: Record<string, Waiting>;
    pending?: true;
    ask?: true;
    off?: true;
    /** The record of somebody who is not signed in now, when only this browser has it. Null is the default. */
    look?: string | null;
}
interface Book {
    /** Whose record `sokmo:look` is. */
    owner: number | null;
    people: Record<string, Person>;
}

const KEY = 'sokmo:account';
const URL = '/settings/appearance';
/** A colour that is dragged is saved once it rests. */
const REST_MS = 900;
/** A save without an answer has failed after this. */
const PATIENCE_MS = 15_000;
/** So many characters of the list go at once. The server takes 12,288. */
const MOST_AT_ONCE = 12_000;

/** What the server said last, in this tab. Null for a guest. */
let account: Sent | null = null;
let failed = false;
/** The save that is on its way. */
let busy: AbortController | null = null;
/** Pressed in this tab and not sent yet. */
const fresh = { look: false, keys: new Set<string>() };
/** Turned on, and the server is asked for its newest theme. */
let asking = false;
let timer: ReturnType<typeof setTimeout> | undefined;
/** The page of themes is open, the only one that has the list. */
let listed = false;
/** When the browser cannot keep the book, it counts until the page loads again. */
let unsaved: string | null = null;
const listeners = new Set<() => void>();
const tell = () => listeners.forEach((listener) => listener());

function written(): string | null {
    try {
        return unsaved ?? window.localStorage.getItem(KEY);
    } catch {
        return null;
    }
}

function book(): Book {
    try {
        const kept = JSON.parse(written() ?? '{}') as Partial<Book> | null;
        const people = kept?.people;
        return { owner: kept?.owner ?? null, people: typeof people === 'object' && people !== null ? people : {} };
    } catch {
        return { owner: null, people: {} };
    }
}

function keep(next: Book): void {
    unsaved = JSON.stringify(next);
    try {
        // Beside an older record it would call that one the newest.
        if (lookIsStored()) {
            window.localStorage.setItem(KEY, unsaved);
            unsaved = null;
        }
    } catch {
        // Full: it counts here.
    }
    tell();
}

function mine(): Person | null {
    const { owner, people } = book();
    return (account && owner === account.user && people[account.user]) || null;
}

/** In another tab this person signed out, or somebody else signed in: the record is not theirs any more. */
const isOver = () => account !== null && written() !== null && book().owner !== account.user;

function mayPress(): boolean {
    if (!isOver()) return true;
    notify('error', 'You are signed out here. Load this page again to change the theme.');
    return false;
}

/** What was on its way or waited for its moment is not sent any more. */
function drop(): void {
    clearTimeout(timer);
    timer = undefined;
    busy?.abort();
    busy = null;
    failed = fresh.look = false;
    fresh.keys.clear();
}

/** Leaves the look of this person where it is and writes down how it stands. The list goes on waiting. */
function stand(person: Person): void {
    if (!account) return;
    const { people } = book();
    const { themes = {}, ...rest } = {
        ...(people[account.user]?.themes && { themes: people[account.user].themes }),
        ...person,
    };
    // Without a question nothing waits for its answer.
    const waiting = Object.entries(themes).map(([key, { held, ...one }]) => [
        key,
        held && person.ask ? { ...one, held } : one,
    ]);
    keep({
        owner: account.user,
        people: {
            ...people,
            [account.user]: { ...rest, ...(waiting.length > 0 && { themes: Object.fromEntries(waiting) }) },
        },
    });
}

/** Whether the browser really wrote it down, and not only this tab. */
function isKept(key: string): boolean {
    try {
        const { people } = JSON.parse(window.localStorage.getItem(KEY) ?? '{}') as Partial<Book>;
        return people?.[account!.user]?.themes?.[key] !== undefined;
    } catch {
        return false;
    }
}

/** Only this browser has something of this person. */
const waits = (person: Person) => person.off || person.pending || person.ask || person.themes;

type Entry = [string, Waiting];
const waitingOf = (person: Person | null): Entry[] => Object.entries(person?.themes ?? {});
/** Without what only this browser has to know about it. */
const asChange = ([key, { theme, add }]: Entry): ThemeChange => ({ key, theme, ...(add && { add }) });

/** The own themes that show with a choice, by day and in the dark. */
function ownKeys(look: unknown): string[] {
    const { dark, light } = lookState(look);
    return [dark, light].flatMap((pick) => (pick.id === 'own' ? [pick.theme.key] : []));
}

/** The theme that shows found no room in the list, so the account cannot have the choice either. */
const isHomeless = (person: Person | null) =>
    waitingOf(person).some(([key, { full }]) => full && ownKeys(currentLook()).includes(key));

/** A page came, and with it perhaps the theme of the account. Before the page shows, so nothing flashes. */
export function meetAccount(sent: Sent | null | undefined): void {
    if (sent) compare(sent);
    const me = mine();
    if (!me) return;
    const stays = me.off || me.ask;
    const here = oldOwnTheme();
    if (adopt(here, stays ? null : oldOwn(account?.look))) {
        // It leaves its old place only when the browser has it in the new one. Until then every page does this again.
        if (here && isKept(here.key)) leaveOldOwn();
        // Saved again without it. Else a browser that comes later would bring back a theme that was removed meanwhile.
        if (!stays) stand({ ...mine()!, pending: true });
    }
    void send();
}

function oldOwn(look: unknown): OwnTheme | null {
    const { own } = lookState(look ?? null);
    return own ? withOldKey(own) : null;
}

/** Puts the own themes from before there was a list into it. Says whether there was one. */
function adopt(...old: (OwnTheme | null)[]): boolean {
    const found = old.filter((one) => one !== null);
    const me = mine();
    if (!me || found.length === 0) return false;
    const themes = Object.fromEntries(found.map(({ key, ...theme }): [string, Waiting] => [key, { theme, add: true }]));
    stand({ ...me, themes: { ...themes, ...me.themes } });
    return true;
}

function compare(sent: Sent): void {
    // An answer that was on its way while something newer was saved.
    if (account?.user === sent.user && sent.at < account.at) return;
    if (account && account.user !== sent.user) drop();
    account = sent;
    const { owner, people } = book();
    if (owner !== sent.user && (owner !== null || people[sent.user])) {
        // Another person was here. What only this browser has waits for them, the rest is in their account.
        const before = owner === null ? null : people[owner];
        if (before && waits(before)) before.look = browserLook();
        else if (owner !== null) delete people[owner];
        const { look = null, ...me } = people[sent.user] ?? {};
        if (people[sent.user]) people[sent.user] = me as Person;
        showLook(look);
        keep({ owner: sent.user, people });
    }
    const me = book().people[sent.user];
    // It started over, and all of this is from the owner before.
    if (me && sent.look === null && sent.at > me.at) return startOver(sent);
    if (me?.off) return tell();
    const here = browserLook();
    if (me?.pending) return;
    if (me && !me.ask) {
        if (sent.at > me.at) take(sent);
        return;
    }
    if (here === null) return take(sent);
    if (sent.look !== null && sameLook(here, sent.look)) return stand({ at: sent.at });
    if (sent.look !== null) return stand({ at: sent.at, ask: true });
    // Chosen before the account had a theme.
    stand({ at: sent.at, pending: true });
}

function startOver(sent: Sent): void {
    take(sent);
    stand({ at: sent.at, themes: undefined });
}

function take({ at, look }: Sent): void {
    if (look === null ? browserLook() !== null : true) showLook(look);
    stand({ at });
}

interface Part {
    look: string | null;
    /** Only when the account still has the choice of that moment. Null: it was just pressed. */
    over: number | null;
    changes: ThemeChange[];
}

/** What goes to the server now: first what was just pressed, then what waited. Null when there is nothing. */
function nextPart(): Part | null {
    const me = mine();
    // A colour that is still dragged comes later.
    if (!account || !me || timer !== undefined) return null;
    const waiting = waitingOf(me);
    // Another tab may have saved it, or turned it off.
    if (!me.pending) fresh.look = false;
    for (const key of fresh.keys) if (!me.themes?.[key]) fresh.keys.delete(key);
    const all = Boolean(me.pending && fresh.look);
    const some = !all && waiting.some(([key]) => fresh.keys.has(key));
    const list = waiting.filter(
        ([key, { full, held }]) => all || (some ? fresh.keys.has(key) || full : !full && !held),
    );
    const look = all || (!some && Boolean(me.pending) && !isHomeless(me)) ? currentLook() : null;
    if (look === null && list.length === 0) return null;
    // The themes of the choice go with it, then what makes room. What does not fit goes next.
    const chosen = look === null ? [] : ownKeys(look);
    const order = ([key, { theme }]: Entry) => (chosen.includes(key) ? 0 : theme ? 2 : 1);
    const changes: ThemeChange[] = [];
    let size = 2;
    for (const change of list.sort((a, b) => order(a) - order(b)).map(asChange)) {
        size += JSON.stringify(change).length + 1;
        if (changes.length > 0 && size > MOST_AT_ONCE) break;
        changes.push(change);
    }
    return { look, over: all || look === null ? null : me.at, changes };
}

/** From now on the server may have it, also when no answer comes. */
function leaves({ look, changes }: Part): void {
    if (look !== null) fresh.look = false;
    const me = mine()!;
    const themes = { ...me.themes };
    for (const { key } of changes) {
        fresh.keys.delete(key);
        const { here, ...rest } = themes[key];
        if (here) themes[key] = rest;
    }
    if (changes.some(({ key }) => me.themes![key].here)) stand({ ...me, themes });
}

async function send(): Promise<void> {
    // What was pressed meanwhile goes after the one that is on its way.
    if (busy) return;
    let before = '';
    for (let part = nextPart(); part; part = nextPart()) {
        // An answer that settled nothing: once is enough.
        if (JSON.stringify(part) === before) break;
        before = JSON.stringify(part);
        const stop = new AbortController();
        busy = stop;
        leaves(part);
        const { look, over, changes } = part;
        const answer = await put(
            {
                user: account!.user,
                over,
                ...(look !== null && { look }),
                ...(changes.length > 0 && { themes: JSON.stringify(changes) }),
            },
            stop,
        );
        // Signed out meanwhile.
        if (busy !== stop) return;
        busy = null;
        failed = answer === null;
        if (answer) {
            if (answer.themes) heardList(changes, answer.themes, answer.full ?? [], answer.held ?? []);
            if (look !== null && answer.at !== undefined)
                if (!heardLook(look, answer.saved, answer.at, answer.look ?? null)) break;
        } else if (!fresh.look && fresh.keys.size === 0) {
            // It stays, and is tried again with the next page.
            sayNotSaved();
            break;
        }
    }
    tell();
}

/** Says whether to go on: what was chosen in another tab is sent by that one. */
function heardLook(look: string, saved: boolean, at: number, other: unknown): boolean {
    const now = saved ? JSON.parse(look) : other;
    if (at >= account!.at) account = { ...account!, at, look: now };
    // Another tab has its answer already, or turned it off.
    if (!mine()?.pending) return true;
    if (currentLook() !== look) {
        // Pressed after this one was sent.
        if (saved) stand({ at, pending: true });
        return fresh.look;
    }
    if (saved || sameLook(look, now)) stand({ at });
    else if (now === null) startOver(account!);
    else {
        // A change of a theme that is there waits for the answer too. A new theme writes over nothing.
        const themes = waitingOf(mine()).map(([key, one]): Entry => [
            key,
            one.add || fresh.keys.has(key) ? one : { ...one, held: true },
        ]);
        stand({ at, ask: true, themes: Object.fromEntries(themes) });
    }
    return true;
}

/** What was sent waits no more, unless the same theme changed again meanwhile. */
function heardList(changes: ThemeChange[], list: OwnTheme[], full: string[], held: string[]): void {
    const me = mine();
    if (!me) return;
    const themes = { ...me.themes };
    for (const change of changes) {
        const { key } = change;
        if (!themes[key] || JSON.stringify(asChange([key, themes[key]])) !== JSON.stringify(change)) continue;
        if (full.includes(key)) themes[key] = { ...themes[key], full: true, here: true };
        else if (!held.includes(key)) delete themes[key];
    }
    // There is room again, for whatever waited for it.
    if (list.length < MOST_THEMES) for (const [key, { full: _, ...one }] of Object.entries(themes)) themes[key] = one;
    stand({ ...me, themes });
    // The account has the own theme from before, so this is the time when it leaves at the latest.
    const old = oldOwnTheme()?.key;
    if (old && list.some(({ key }) => key === old)) leaveOldOwn();
    // Also in the history of the browser, for whoever comes back to the page.
    if (listed) router.replaceProp('themes', list);
}

interface Answer {
    saved: boolean;
    at?: number;
    look?: unknown;
    themes?: OwnTheme[];
    full?: string[];
    held?: string[];
}

/** Null: no connection, no answer in time, or signed out. */
async function put(data: { user: number; over: number | null; look?: string; themes?: string }, stop: AbortController) {
    const late = setTimeout(() => stop.abort(), PATIENCE_MS);
    try {
        const response = await http.getClient().request({
            method: 'put',
            url: URL,
            data,
            headers: { Accept: 'application/json', 'Content-Type': 'application/json' },
            signal: stop.signal,
        });
        const answer = JSON.parse(response.data) as Answer;
        return typeof answer.saved === 'boolean' ? answer : null;
    } catch {
        return null;
    } finally {
        clearTimeout(late);
    }
}

/** Somebody chose something here. `what` names a field that is dragged or typed in. */
function pressed(what?: string, list: ThemeChange[] = [], only = false): boolean {
    if (!account) return false;
    const me = mine() ?? { at: account.at };
    const stays = Boolean(me.off || me.ask || only);
    if (stays && list.length === 0) return false;
    const themes = { ...me.themes };
    for (const { key, ...change } of list) {
        const { here } = themes[key] ?? {};
        // The server never heard of it: it stays a new one, and when it goes there is nothing to say.
        if (here && !change.theme) delete themes[key];
        else if (here) themes[key] = { theme: change.theme, add: true, here };
        else themes[key] = { ...change, ...(change.add && !themes[key] ? { here: true } : {}) };
        fresh.keys.add(key);
    }
    if (!stays) fresh.look = true;
    stand({ ...(stays ? me : { at: me.at, pending: true }), themes });
    clearTimeout(timer);
    timer = undefined;
    if (what)
        timer = setTimeout(() => {
            timer = undefined;
            void send();
        }, REST_MS);
    else void send();
    return !stays;
}

/** Signed out here: on a shared computer the next person does not find the theme of this one. */
export function leaveAccount(): void {
    if (!account) return;
    const [{ user }, { people }, me] = [account, book(), mine()];
    drop();
    account = null;
    // Another tab did it already.
    if (!me) return tell();
    // What only this browser has waits for this person, and does not show.
    if (waits(me)) people[user] = { ...me, look: browserLook() };
    else delete people[user];
    showLook(null);
    keep({ owner: null, people });
}

/** "user.at" of what this browser has, so that a page does not bring it again. */
function known(): string | null {
    const me = mine();
    return me && !me.off && !me.pending && !me.ask ? `${account!.user}.${me.at}` : null;
}

export function accountClient(client: HttpClient): HttpClient {
    return {
        request(config) {
            const has = known();
            return client.request(has ? { ...config, headers: { ...config.headers, 'X-Sokmo-Look': has } } : config);
        },
    };
}

declare global {
    interface Window {
        sokmoLook?: Sent | null;
    }
}

/** After startTheme, once for each load of the page. */
export function watchAccountTheme(): void {
    onThemePressed(pressed, mayPress);
    window.addEventListener('storage', (event) => {
        if (event.key === null || event.key === KEY) {
            unsaved = null;
            tell();
            // Another tab brought something of the list to the server.
            const count = (text: string | null) => (text?.match(/"theme":/g) ?? []).length;
            if (listed && !isOver() && count(event.newValue) < count(event.oldValue))
                router.reload({ only: ['themes'] });
        }
    });
    meetAccount(window.sokmoLook);
    // A page can also ask for something in the background meanwhile.
    const changes = new Set<unknown>();
    router.on('start', ({ detail: { visit } }) => {
        if (visit.method !== 'get') changes.add(visit);
    });
    router.on('finish', ({ detail: { visit } }) => void changes.delete(visit));
    router.on('beforeUpdate', ({ detail: { page } }) => {
        const { auth, look } = page.props as { auth?: { user: unknown }; look?: Sent | null };
        // Something was sent and nobody is signed in after it. A session that just ran out keeps the theme.
        if (auth && !auth.user && changes.size > 0) leaveAccount();
        else if (auth?.user) meetAccount(look);
    });
}

// ------------------------------------------------------------ the page of themes

export type AccountState = 'guest' | 'saved' | 'saving' | 'failed' | 'full' | 'ask' | 'off' | 'asking';

function state(): AccountState {
    if (!account || isOver()) return 'guest';
    const me = mine();
    if (me?.off) return asking ? 'asking' : 'off';
    if (me?.ask) return 'ask';
    if (me?.pending && isHomeless(me)) return 'full';
    if (me?.pending || waitingOf(me).some(([, { full }]) => !full)) return failed ? 'failed' : 'saving';
    return 'saved';
}

function subscribe(listener: () => void): () => void {
    listeners.add(listener);
    return () => void listeners.delete(listener);
}

/** How the theme of this browser stands, and the one of the account when they differ. */
export function useAccountTheme(): { state: AccountState; look: unknown } {
    const now = useSyncExternalStore(subscribe, state, () => 'guest' as AccountState);
    const look = useSyncExternalStore(
        subscribe,
        () => account?.look ?? null,
        () => null,
    );
    return { state: now, look };
}

/**
 * The own themes, with what the server has not heard yet. One that shows here is there as it shows, also when
 * another device changed or removed it.
 */
export function useOwnThemes(sent: OwnTheme[], picks: Picks): OwnTheme[] {
    useEffect(() => {
        listed = true;
        return () => void (listed = false);
    }, []);
    const waiting = useSyncExternalStore(
        subscribe,
        () => JSON.stringify(mine()?.themes ?? {}),
        () => '{}',
    );
    return useMemo(() => {
        const list = new Map(sent.map((theme) => [theme.key, theme]));
        for (const [key, { theme, add }] of Object.entries(JSON.parse(waiting) as Record<string, Waiting>))
            if (!theme) list.delete(key);
            else if (!add || !list.has(key)) list.set(key, { key, ...theme });
        for (const pick of [picks.dark, picks.light]) if (pick.id === 'own') list.set(pick.theme.key, pick.theme);
        return [...list.values()];
    }, [sent, waiting, picks.dark, picks.light]);
}

/** Which of the two themes it is, for all devices. Undo brings the other one back. */
export function pickForAll(which: 'browser' | 'account'): void {
    if (!account || !mayPress()) return;
    const held = which === 'account' ? letGo() : [];
    stand({ at: account.at });
    // The one that is not chosen can have an own theme too.
    adopt(oldOwn(account.look));
    if (which === 'account') chooseLook(account.look, held);
    else {
        endTrial();
        pressed();
    }
}

/** The account stays as it is, so what was refused with the choice does not go there. Returns it, for Undo. */
function letGo(): ThemeChange[] {
    const me = mine();
    if (!me) return [];
    const [held, rest] = [true, false].map((one) => waitingOf(me).filter(([, { held }]) => Boolean(held) === one));
    if (held.length > 0) stand({ ...me, themes: Object.fromEntries(rest) });
    return held.map(asChange);
}

/** On: this browser has the theme of the account. Off: it keeps its own, and the account stays as it is. */
export async function followAccount(on: boolean): Promise<void> {
    if (!account || asking || !mayPress()) return;
    if (!on) {
        clearTimeout(timer);
        timer = undefined;
        fresh.look = false;
        letGo();
        stand({ at: account.at, off: true });
        // The list does not stop.
        return send();
    }
    // Another device may have saved one since this page came.
    asking = true;
    tell();
    const heard = await askServer();
    asking = false;
    if (!heard) notify('error', 'Couldn’t reach your account, so this browser still keeps its own theme. Try again.');
    if (!heard || !mine()?.off) return tell();
    const here = browserLook();
    if (here === null) return take(account);
    if (account.look !== null) return stand({ at: account.at, ...(!sameLook(here, account.look) && { ask: true }) });
    stand({ at: account.at, pending: true });
    await send();
}

/** Its answer comes as every page does, through meetAccount. */
function askServer(): Promise<boolean> {
    return new Promise((done) => {
        let [heard, cancel] = [false, () => {}];
        const late = setTimeout(() => cancel(), PATIENCE_MS);
        router.reload({
            only: ['look'],
            onCancelToken: (token) => (cancel = token.cancel),
            onSuccess: () => (heard = true),
            onFinish: () => {
                clearTimeout(late);
                done(heard);
            },
        });
    });
}
