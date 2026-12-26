import type { HttpClient } from '@inertiajs/core';
import { http, router } from '@inertiajs/react';
import { useSyncExternalStore } from 'react';

import { notify } from '@/lib/toasts';

import {
    browserLook,
    chooseLook,
    currentLook,
    lookIsStored,
    onThemePressed,
    sameLook,
    sayNotSaved,
    showLook,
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
 * An account that starts over with another owner has no theme and a higher `at`. That ends all of these.
 *
 * What was pressed just now is saved in any case: the last press wins, on whatever device. What waited is only
 * saved when nobody saved something else since `at`.
 *
 * The script in app.html decides the same way before the first paint. useAccountTheme.test.tsx compares them.
 */

/** What the server sends (src/support/look.rs). `at` is 0 as long as nobody saved one. */
export interface Sent {
    user: number;
    at: number;
    look: unknown;
}
interface Person {
    at: number;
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

/** What the server said last, in this tab. Null for a guest. */
let account: Sent | null = null;
let failed = false;
/** The save that is on its way. */
let busy: AbortController | null = null;
/** Something was pressed here after that one was sent. */
let again = false;
/** Turned on, and the server is asked for its newest theme. */
let asking = false;
let timer: ReturnType<typeof setTimeout> | undefined;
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
    again = failed = false;
}

/** Leaves the look of this person where it is and writes down how it stands. */
function stand(person: Person): void {
    if (!account) return;
    const { people } = book();
    keep({ owner: account.user, people: { ...people, [account.user]: person } });
}

/** A page came, and with it perhaps the theme of the account. Before the page shows, so nothing flashes. */
export function meetAccount(sent: Sent | null | undefined): void {
    // An answer that was on its way while something newer was saved.
    if (!sent || (account?.user === sent.user && sent.at < account.at)) return;
    if (account && account.user !== sent.user) drop();
    account = sent;
    const { owner, people } = book();
    if (owner !== sent.user && (owner !== null || people[sent.user])) {
        // Another person was here. What only this browser has waits for them, the rest is in their account.
        const before = owner === null ? null : people[owner];
        if (before && (before.off || before.pending || before.ask)) before.look = browserLook();
        else if (owner !== null) delete people[owner];
        const { look = null, ...me } = people[sent.user] ?? {};
        if (people[sent.user]) people[sent.user] = me as Person;
        showLook(look);
        keep({ owner: sent.user, people });
    }
    const me = book().people[sent.user];
    // It started over, and all of this is from the owner before.
    if (me && sent.look === null && sent.at > me.at) return take(sent);
    if (me?.off) return tell();
    const here = browserLook();
    if (me?.pending) return void (timer === undefined && send(me.at));
    if (me && !me.ask) {
        if (sent.at > me.at) take(sent);
        return;
    }
    if (here === null) return take(sent);
    if (sent.look !== null && sameLook(here, sent.look)) return stand({ at: sent.at });
    if (sent.look !== null) return stand({ at: sent.at, ask: true });
    // Chosen before the account had a theme.
    stand({ at: sent.at, pending: true });
    void send(sent.at);
}

function take({ at, look }: Sent): void {
    if (look === null ? browserLook() !== null : true) showLook(look);
    stand({ at });
}

/** `over`: only when the account still has the theme of that moment. */
async function send(over?: number): Promise<void> {
    // Another tab may have turned it off, saved it, or signed out.
    if (!account || !mine()?.pending) return;
    if (busy) {
        again ||= over === undefined;
        return;
    }
    const stop = new AbortController();
    busy = stop;
    again = false;
    // What is sent now is compared with what shows when the answer is there.
    const [{ user }, look] = [account, currentLook()];
    const answer = await put({ user, look, over: over ?? null }, stop);
    // Signed out meanwhile.
    if (busy !== stop) return;
    busy = null;
    failed = answer === null;
    if (!answer) {
        // It stays pending. What was pressed after it is tried now, the rest with the next page.
        if (again) return void send();
        sayNotSaved();
        return tell();
    }
    const now = answer.saved ? JSON.parse(look) : (answer.look ?? null);
    if (answer.at >= account.at) account = { user, at: answer.at, look: now };
    // Another tab has its answer already, or turned it off.
    if (!mine()?.pending) return tell();
    if (currentLook() !== look) {
        // Pressed after this one was sent. Another tab sends its own.
        if (answer.saved) stand({ at: answer.at, pending: true });
        return again ? void send() : tell();
    }
    if (answer.saved || sameLook(look, now)) stand({ at: answer.at });
    else if (now === null) take(account);
    else stand({ at: answer.at, ask: true });
}

interface Answer {
    saved?: boolean;
    at: number;
    look?: unknown;
}

/** Null: no connection, no answer in time, or signed out. */
async function put(data: { user: number; look: string; over: number | null }, stop: AbortController) {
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
        return typeof answer.at === 'number' ? answer : null;
    } catch {
        return null;
    } finally {
        clearTimeout(late);
    }
}

/** Somebody chose something here. `what` names a field that is dragged or typed in. */
function pressed(what?: string): boolean {
    const me = mine();
    if (!account || me?.off || me?.ask) return false;
    stand({ at: me?.at ?? account.at, pending: true });
    clearTimeout(timer);
    timer = undefined;
    if (what)
        timer = setTimeout(() => {
            timer = undefined;
            void send();
        }, REST_MS);
    else void send();
    return true;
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
    if (me.off || me.pending || me.ask) people[user] = { ...me, look: browserLook() };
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
        }
    });
    meetAccount(window.sokmoLook);
    // A page can also ask for something in the background meanwhile.
    const changes = new Set<unknown>();
    router.on('start', ({ detail: { visit } }) => void (visit.method !== 'get' && changes.add(visit)));
    router.on('finish', ({ detail: { visit } }) => void changes.delete(visit));
    router.on('beforeUpdate', ({ detail: { page } }) => {
        const { auth, look } = page.props as { auth?: { user: unknown }; look?: Sent | null };
        // Something was sent and nobody is signed in after it. A session that just ran out keeps the theme.
        if (auth && !auth.user && changes.size > 0) leaveAccount();
        else meetAccount(look);
    });
}

// ------------------------------------------------------------ the page of themes

export type AccountState = 'guest' | 'saved' | 'saving' | 'failed' | 'ask' | 'off' | 'asking';

function state(): AccountState {
    if (!account || isOver()) return 'guest';
    const me = mine();
    if (me?.off) return asking ? 'asking' : 'off';
    if (me?.ask) return 'ask';
    if (me?.pending) return failed ? 'failed' : 'saving';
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

/** Which of the two themes it is, for all devices. Undo brings the other one back. */
export function pickForAll(which: 'browser' | 'account'): void {
    if (!account || !mayPress()) return;
    stand({ at: account.at });
    if (which === 'account') chooseLook(account.look);
    else pressed();
}

/** On: this browser has the theme of the account. Off: it keeps its own, and the account stays as it is. */
export async function followAccount(on: boolean): Promise<void> {
    if (!account || asking || !mayPress()) return;
    if (!on) {
        clearTimeout(timer);
        timer = undefined;
        return stand({ at: account.at, off: true });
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
    await send(account.at);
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
