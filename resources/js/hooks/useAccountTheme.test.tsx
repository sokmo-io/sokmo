// @vitest-environment happy-dom
import { readFileSync } from 'node:fs';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import type { Sent } from './useAccountTheme';

const { request, on, reload, replaceProp } = vi.hoisted(() => ({
    request: vi.fn(),
    on: vi.fn(),
    reload: vi.fn(),
    replaceProp: vi.fn(),
}));
vi.mock('@inertiajs/react', () => ({
    http: { getClient: () => ({ request }) },
    router: { on, reload, replaceProp },
}));

const html = readFileSync('resources/views/app.html', 'utf8');
const script = [...html.matchAll(/<script[^>]*>([\s\S]*?)<\/script>/g)]
    .map((found) => found[1])
    .find((code) => code.includes('sokmo:look'))!;
const given = /window\.sokmoLook = \{\{.*\}\};/;
/** The script before the first paint, with what the server writes into the page. */
function beforePaint(sent: Sent | null) {
    expect(script).toMatch(given);
    const code = script.replace(given, () => `window.sokmoLook = ${JSON.stringify(sent)};`);
    // oxlint-disable-next-line typescript/no-implied-eval -- our own file, run as the browser runs it
    new Function(code)();
}

const root = document.documentElement;
const shows = () => [root.dataset.theme, root.dataset.cards, root.dataset.tone, root.getAttribute('style') ?? ''];
/** The old tones have the same colours in the stylesheet as their themes have (useTheme.test.tsx). */
const colours = ([theme, cards, tone, style]: (string | undefined)[]) =>
    tone === 'black' || style?.includes('--s-canvas: #000000') ? [theme, cards, 'black'] : [theme, cards, tone, style];
const kept = () => JSON.parse(localStorage.getItem('sokmo:look') ?? 'null');
const people = () => JSON.parse(localStorage.getItem('sokmo:account') ?? 'null');

/** Opens the page as a browser does: the script, then the app. Says what was painted first. */
async function open(sent: Sent | null) {
    for (const { name } of Array.from(root.attributes)) root.removeAttribute(name);
    beforePaint(sent);
    const first = shows();
    vi.resetModules();
    on.mockClear();
    const theme = await import('./useTheme');
    const own = await import('./useAccountTheme');
    theme.startTheme();
    own.watchAccountTheme();
    return { first, ...theme, ...own };
}
/** Another page of the panel arrives without a load. `method` is what asked for it. */
function visit(props: object, method = 'get') {
    const heard = (name: string) => on.mock.calls.find(([event]) => event === name)![1] as (event: object) => void;
    const [asked, polled] = [{ method }, { method: 'get' }];
    heard('start')({ detail: { visit: asked } });
    heard('start')({ detail: { visit: polled } });
    heard('finish')({ detail: { visit: polled } });
    heard('beforeUpdate')({ detail: { page: { props } } });
    heard('finish')({ detail: { visit: asked } });
}
const user = { auth: { user: { id: 1 } } };
const guest = { auth: { user: null } };
/** The server answers the question for the newest theme, or null: nothing answers. */
function newest(look: Sent | null) {
    reload.mockImplementationOnce(({ only, onSuccess, onFinish }) => {
        expect(only).toEqual(['look']);
        if (look) {
            visit({ ...user, look });
            onSuccess();
        }
        onFinish();
    });
}
/** What the server really sends after the account started over: tests/accounts/team_invitations.rs has it too. */
const startedOver = JSON.parse(readFileSync('tests/fixtures/look-started-over.json', 'utf8')) as Sent;
/** A server that never answers. The browser can still give up. */
const silent = () =>
    request.mockImplementationOnce(
        ({ signal }) => new Promise((_, no) => signal?.addEventListener('abort', () => no(new Error('aborted')))),
    );
/** Another tab of this browser wrote both records. */
function otherTab(look: unknown, account: object) {
    for (const [key, value] of Object.entries({ 'sokmo:look': look, 'sokmo:account': account })) {
        if (value === null) localStorage.removeItem(key);
        else localStorage.setItem(key, JSON.stringify(value));
        window.dispatchEvent(new StorageEvent('storage', { key }));
    }
}

/** The records of some themes, as a browser writes them. */
const looks: Record<string, unknown> = {};
async function record(id: 'harbour' | 'paper' | 'light' | 'dark') {
    localStorage.clear();
    vi.resetModules();
    const theme = await import('./useTheme');
    theme.chooseTheme(id);
    looks[id] = kept();
    localStorage.clear();
}
const sends = () =>
    request.mock.calls.map(([config]) => config.data as { user: number; look: string; over: number | null });
const idOf = (look: unknown) => {
    const { mode, dark, light } = JSON.parse(typeof look === 'string' ? look : JSON.stringify(look));
    return mode === 'light' ? light.id : dark.id;
};
const answers = (...list: object[]) => {
    for (const data of list) request.mockResolvedValueOnce({ status: 200, data: JSON.stringify(data), headers: {} });
};
const settled = () => vi.waitFor(() => expect(people().people[1].pending).toBeUndefined());

beforeEach(async () => {
    vi.spyOn(window, 'matchMedia').mockImplementation(
        () => ({ matches: true, addEventListener: vi.fn(), removeEventListener: vi.fn() }) as unknown as MediaQueryList,
    );
    document.head.innerHTML = '<meta name="theme-color" content="">';
    request.mockReset();
    reload.mockReset();
    request.mockRejectedValue(new Error('offline'));
    for (const id of ['harbour', 'paper', 'light', 'dark'] as const) if (!looks[id]) await record(id);
    localStorage.clear();
});
afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
});

/** Everything a browser can have, against everything an account can have. */
const browsers: Record<string, () => object> = {
    'a new browser': () => ({}),
    'light from before there were themes': () => ({ 'sokmo:theme': 'light' }),
    'black from before there were themes': () => ({ 'sokmo:tone': 'black' }),
    'a theme from before the account had one': () => ({ 'sokmo:look': looks.dark }),
    ...Object.fromEntries(
        [1, 2].flatMap((owner) =>
            Object.entries({ saved: {}, pending: { pending: true }, asked: { ask: true }, off: { off: true } }).flatMap(
                ([name, how]) => [
                    [
                        `${name}, of person ${owner}`,
                        () => ({
                            'sokmo:look': looks.dark,
                            'sokmo:account': { owner, people: { [owner]: { at: 50, ...how } } },
                        }),
                    ],
                    [
                        `${name}, of person ${owner}, and person ${3 - owner} is off`,
                        () => ({
                            'sokmo:look': looks.dark,
                            'sokmo:account': {
                                owner,
                                people: {
                                    [owner]: { at: 50, ...how },
                                    [3 - owner]: { at: 40, off: true, look: JSON.stringify(looks.harbour) },
                                },
                            },
                        }),
                    ],
                ],
            ),
        ),
    ),
    'off, after another person signed out': () => ({
        'sokmo:account': { owner: null, people: { 1: { at: 50, off: true, look: JSON.stringify(looks.dark) } } },
    }),
    'the default, and off': () => ({ 'sokmo:account': { owner: 1, people: { 1: { at: 0, off: true } } } }),
    'a broken book': () => ({ 'sokmo:look': looks.dark, 'sokmo:account': 'x' }),
};
const accounts: Record<string, () => Sent | null> = {
    'a guest': () => null,
    'no theme': () => ({ user: 1, at: 0, look: null }),
    'the same moment': () => ({ user: 1, at: 50, look: looks.dark }),
    'a newer theme': () => ({ user: 1, at: 90, look: looks.paper }),
    'an older theme': () => ({ user: 1, at: 20, look: looks.paper }),
    'started over': () => startedOver,
};
it.each(Object.keys(browsers).flatMap((a) => Object.keys(accounts).map((b) => [a, b])))(
    'does not flash with %s and %s in the account, now and on the next load',
    async (browser, account) => {
        for (const [key, value] of Object.entries(browsers[browser]()))
            localStorage.setItem(key, typeof value === 'string' ? value : JSON.stringify(value));
        for (const load of [1, 2]) {
            const { first } = await open(accounts[account]());
            expect(colours(shows()), `load ${load}`).toEqual(colours(first));
        }
    },
);

it('gives a new device the theme of the account, and sends nothing', async () => {
    const { first } = await open({ user: 1, at: 90, look: looks.paper });
    expect(first[0]).toBe('light');
    expect(kept().light.id).toBe('paper');
    expect(people()).toEqual({ owner: 1, people: { 1: { at: 90 } } });
    expect(request).not.toHaveBeenCalled();
});

it('gives it on the first page after signing in, before that page shows', async () => {
    const theme = await open(null);
    visit({ ...user, look: { user: 1, at: 90, look: looks.paper } }, 'post');
    expect(theme.lookTheme(theme.lookState(theme.browserLook())).name).toBe('Paper');
    expect(root.dataset.theme).toBe('light');
});

it('keeps the default of whoever never chose, and saves nothing for them', async () => {
    await open({ user: 1, at: 0, look: null });
    visit(user);
    expect(kept()).toBeNull();
    expect(request).not.toHaveBeenCalled();
});

it('fills an account without a theme from what this browser had before, only when it is still empty', async () => {
    localStorage.setItem('sokmo:theme', 'light');
    answers({ saved: true, at: 70 });
    await open({ user: 1, at: 0, look: null });
    await settled();
    expect(sends()).toHaveLength(1);
    expect(sends()[0].over).toBe(0);
    expect(idOf(sends()[0].look)).toBe('light');
    expect(people().people[1]).toEqual({ at: 70 });
});

it('asks when another browser filled the account a moment earlier', async () => {
    localStorage.setItem('sokmo:theme', 'light');
    answers({ saved: false, at: 70, look: looks.harbour });
    await open({ user: 1, at: 0, look: null });
    await settled();
    expect(people().people[1]).toEqual({ at: 70, ask: true });
    expect(idOf(kept())).toBe('light');
});

it('changes nothing, here or in the account, when both had a theme from before', async () => {
    localStorage.setItem('sokmo:look', JSON.stringify(looks.dark));
    const theme = await open({ user: 1, at: 90, look: looks.paper });
    visit({ ...user, look: { user: 1, at: 95, look: looks.harbour } });
    theme.chooseTheme('light');
    expect(idOf(kept())).toBe('light');
    expect(people().people[1]).toEqual({ at: 95, ask: true });
    expect(request).not.toHaveBeenCalled();
});

it.each(['browser', 'account'] as const)('uses the one of the %s on all devices, and Undo goes back', async (which) => {
    localStorage.setItem('sokmo:look', JSON.stringify(looks.dark));
    const theme = await open({ user: 1, at: 90, look: looks.paper });
    answers({ saved: true, at: 100 }, { saved: true, at: 101 });
    theme.pickForAll(which);
    await settled();
    expect(idOf(kept())).toBe(which === 'browser' ? 'dark' : 'paper');
    expect(idOf(sends()[0].look)).toBe(idOf(kept()));
    expect(people().people[1]).toEqual({ at: 100 });
    if (which === 'browser') return;
    theme.undoTheme();
    await settled();
    expect(idOf(sends()[1].look)).toBe('dark');
});

it('saves a press at once, whatever another device did, and a drag once it rests', async () => {
    const theme = await open({ user: 1, at: 90, look: looks.paper });
    vi.useFakeTimers();
    answers({ saved: true, at: 100 }, { saved: true, at: 101 });
    theme.chooseTheme('harbour');
    expect(sends()).toEqual([{ user: 1, look: JSON.stringify(kept()), over: null }]);
    await vi.runAllTimersAsync();
    for (const accent of ['#ab76f0', '#ab76f1', '#ab76f2']) theme.editTheme({ accent }, 'accent');
    expect(request).toHaveBeenCalledTimes(1);
    // A page that comes in the middle changes nothing and sends nothing of a half step.
    visit({ ...user, look: { user: 1, at: 95, look: looks.light } });
    expect(kept().accent).toBe('#ab76f2');
    expect(request).toHaveBeenCalledTimes(1);
    await vi.runAllTimersAsync();
    expect(request).toHaveBeenCalledTimes(2);
    expect(JSON.parse(sends()[1].look).accent).toBe('#ab76f2');
    expect(people().people[1]).toEqual({ at: 101 });
});

it('sends what was pressed while a save was on its way', async () => {
    const theme = await open({ user: 1, at: 90, look: looks.paper });
    let answer: (data: object) => void = () => {};
    request.mockImplementationOnce(
        () => new Promise((done) => (answer = (data) => done({ data: JSON.stringify(data) }))),
    );
    answers({ saved: true, at: 101 });
    theme.chooseTheme('harbour');
    theme.chooseTheme('light');
    expect(request).toHaveBeenCalledTimes(1);
    answer({ saved: true, at: 100 });
    await settled();
    expect(sends().map(({ look }) => idOf(look))).toEqual(['harbour', 'light']);
    expect(people().people[1]).toEqual({ at: 101 });
});

it('does not send again what another tab saved, so a choice after that stays', async () => {
    const theme = await open({ user: 1, at: 90, look: looks.paper });
    let answer: (data: object) => void = () => {};
    request.mockImplementationOnce(
        () => new Promise((done) => (answer = (data) => done({ data: JSON.stringify(data) }))),
    );
    theme.chooseTheme('harbour');
    // Saved there with an answer. After that a phone saved another one, which this browser has not heard of.
    otherTab(looks.light, { owner: 1, people: { 1: { at: 101 } } });
    answer({ saved: true, at: 100 });
    await new Promise((done) => setTimeout(done));
    expect(request).toHaveBeenCalledTimes(1);
    expect(idOf(kept())).toBe('light');
    expect(people().people[1]).toEqual({ at: 101 });
    visit({ ...user, look: { user: 1, at: 102, look: looks.paper } });
    expect(idOf(kept())).toBe('paper');
});

it.each([
    ['somebody else signed in there', { owner: 2, people: { 2: { at: 60 } } }],
    ['this person signed out there', { owner: null, people: {} }],
])('changes and saves nothing in an old tab after %s', async (_, account) => {
    const theme = await open({ user: 1, at: 90, look: looks.paper });
    vi.useFakeTimers();
    theme.editTheme({ accent: '#ab76f0' }, 'accent');
    const look = account.owner ? looks.harbour : null;
    otherTab(look, account);
    await vi.runAllTimersAsync();
    theme.chooseTheme('light');
    theme.undoTheme();
    theme.pickForAll('browser');
    await theme.followAccount(false);
    const { getToasts } = await import('@/lib/toasts');
    expect(getToasts().map(({ message }) => message)).toEqual([expect.stringMatching(/Load this page again/)]);
    await vi.runAllTimersAsync();
    expect(kept()).toEqual(look);
    expect(people()).toEqual(account);
    expect(request).not.toHaveBeenCalled();
});

it('undoes nothing in an old tab, also when both people have the same theme', async () => {
    const theme = await open({ user: 1, at: 90, look: looks.paper });
    answers({ saved: true, at: 100 });
    theme.chooseTheme('harbour');
    await settled();
    otherTab(kept(), { owner: 2, people: { 2: { at: 60 } } });
    theme.undoTheme();
    expect(idOf(kept())).toBe('harbour');
    expect(request).toHaveBeenCalledTimes(1);
});

it('goes on when somebody emptied the store of this browser', async () => {
    const theme = await open({ user: 1, at: 90, look: looks.paper });
    otherTab(null, null as never);
    answers({ saved: true, at: 100 });
    theme.chooseTheme('harbour');
    await settled();
    expect(people()).toEqual({ owner: 1, people: { 1: { at: 100 } } });
});

it('leaves a press in another tab to that tab, and says what was saved before it', async () => {
    const theme = await open({ user: 1, at: 90, look: looks.paper });
    let answer: (data: object) => void = () => {};
    request.mockImplementationOnce(
        () => new Promise((done) => (answer = (data) => done({ data: JSON.stringify(data) }))),
    );
    theme.chooseTheme('harbour');
    otherTab(looks.light, { owner: 1, people: { 1: { at: 90, pending: true } } });
    answer({ saved: true, at: 100 });
    await vi.waitFor(() => expect(people().people[1]).toEqual({ at: 100, pending: true }));
    expect(request).toHaveBeenCalledTimes(1);
});

it.each([{}, { pending: true }, { ask: true }, { off: true }])(
    'lets go of everything from before when the account started over (%j)',
    async (how) => {
        localStorage.setItem('sokmo:look', JSON.stringify(looks.harbour));
        localStorage.setItem('sokmo:account', JSON.stringify({ owner: 1, people: { 1: { at: 90, ...how } } }));
        await open(startedOver);
        expect(kept()).toBeNull();
        expect(people()).toEqual({ owner: 1, people: { 1: { at: 120 } } });
        // The new owner chooses for themselves, also to turn it off, and keeps that.
        const theme = await open(startedOver);
        await theme.followAccount(false);
        theme.chooseTheme('light');
        await open(startedOver);
        expect(idOf(kept())).toBe('light');
        expect(request).not.toHaveBeenCalled();
    },
);

it('lets go of a save that waited when its answer says that the account started over', async () => {
    localStorage.setItem('sokmo:look', JSON.stringify(looks.harbour));
    localStorage.setItem('sokmo:account', JSON.stringify({ owner: 1, people: { 1: { at: 90, pending: true } } }));
    answers({ saved: false, at: startedOver.at, look: startedOver.look });
    await open({ user: 1, at: 90, look: looks.paper });
    await settled();
    expect(kept()).toBeNull();
    expect(people().people[1]).toEqual({ at: 120 });
});

it('gives up a save without an answer, and sends the newer choice', async () => {
    const theme = await open({ user: 1, at: 90, look: looks.paper });
    vi.useFakeTimers();
    silent();
    answers({ saved: true, at: 100 });
    theme.chooseTheme('harbour');
    theme.chooseTheme('light');
    await vi.advanceTimersByTimeAsync(10_000);
    expect(request).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(10_000);
    expect(sends().map(({ look }) => idOf(look))).toEqual(['harbour', 'light']);
    expect(people().people[1]).toEqual({ at: 100 });
    // And one that nothing came after waits for the next page.
    silent();
    theme.chooseTheme('paper');
    await vi.advanceTimersByTimeAsync(20_000);
    expect(request).toHaveBeenCalledTimes(3);
    expect(people().people[1]).toEqual({ at: 100, pending: true });
    answers({ saved: true, at: 110 });
    visit(user);
    visit({ ...user, look: { user: 1, at: 100, look: looks.light } });
    await vi.runAllTimersAsync();
    expect(people().people[1]).toEqual({ at: 110 });
});

it('takes a newer theme of the account, and never an answer from before', async () => {
    const theme = await open({ user: 1, at: 90, look: looks.paper });
    visit({ ...user, look: { user: 1, at: 95, look: looks.harbour } });
    expect(idOf(kept())).toBe('harbour');
    answers({ saved: true, at: 100 });
    theme.chooseTheme('light');
    await settled();
    visit({ ...user, look: { user: 1, at: 95, look: looks.harbour } });
    expect(idOf(kept())).toBe('light');
    // The account starts over: nothing is left of it.
    visit({ ...user, look: startedOver });
    expect(kept()).toBeNull();
});

it('keeps what could not be saved, says so, and tries again on the next page', async () => {
    const theme = await open({ user: 1, at: 90, look: looks.paper });
    theme.chooseTheme('harbour');
    await vi.waitFor(() => expect(request).toHaveBeenCalledTimes(1));
    await vi.waitFor(() => expect(people().people[1]).toEqual({ at: 90, pending: true }));
    await Promise.resolve();
    // Another load: still this one, and only when nobody saved another one since.
    answers({ saved: true, at: 100 });
    await open({ user: 1, at: 90, look: looks.paper });
    expect(idOf(kept())).toBe('harbour');
    await settled();
    expect(sends()[1].over).toBe(90);
    expect(people().people[1]).toEqual({ at: 100 });
});

it('asks when another device saved a theme while this one could not', async () => {
    (await open({ user: 1, at: 90, look: looks.paper })).chooseTheme('harbour');
    await vi.waitFor(() => expect(request).toHaveBeenCalledTimes(1));
    answers({ saved: false, at: 95, look: looks.light });
    await open({ user: 1, at: 95, look: looks.light });
    await settled();
    expect(sends()[1].over).toBe(90);
    expect(idOf(kept())).toBe('harbour');
    expect(people().people[1]).toEqual({ at: 95, ask: true });
});

it('leaves nothing for the next person after signing out, and keeps what only this browser has', async () => {
    let theme = await open({ user: 1, at: 90, look: looks.paper });
    visit(guest, 'post');
    expect(kept()).toBeNull();
    expect(root.dataset.theme).toBe('dark');
    expect(people()).toEqual({ owner: null, people: {} });

    theme = await open({ user: 1, at: 90, look: looks.paper });
    await theme.followAccount(false);
    theme.chooseTheme('harbour');
    visit(guest, 'post');
    // Not on the page to sign in either, now or when it loads again.
    expect(kept()).toBeNull();
    expect(root.dataset.theme).toBe('dark');
    expect((await open(null)).first).toEqual(['dark', 'raised', undefined, '']);
    // Another person has their own theme, or the default, and the first one finds theirs again.
    visit({ ...user, look: { user: 2, at: 0, look: null } }, 'post');
    expect(kept()).toBeNull();
    visit(guest, 'post');
    visit({ ...user, look: { user: 1, at: 95, look: looks.light } }, 'post');
    expect(idOf(kept())).toBe('harbour');
    expect(people().people).toEqual({ 1: { at: 90, off: true } });
    expect(request).not.toHaveBeenCalled();
});

it('keeps the theme on the page to sign in when the session ran out', async () => {
    await open({ user: 1, at: 90, look: looks.paper });
    visit(guest);
    expect(idOf(kept())).toBe('paper');
});

it('keeps its own theme while it is off, and asks when it is turned on again', async () => {
    const theme = await open({ user: 1, at: 90, look: looks.paper });
    await theme.followAccount(false);
    theme.chooseTheme('harbour');
    visit({ ...user, look: { user: 1, at: 95, look: looks.light } });
    expect(idOf(kept())).toBe('harbour');
    newest({ user: 1, at: 95, look: looks.light });
    await theme.followAccount(true);
    expect(people().people[1]).toEqual({ at: 95, ask: true });
    expect(idOf(kept())).toBe('harbour');
    expect(request).not.toHaveBeenCalled();
});

it.each([
    ['round', undefined],
    [undefined, 'round'],
    ['round', 'sharp'],
] as const)('has the corners of the theme that is chosen (here %s, in the account %s)', async (here, there) => {
    const look = { ...(looks.harbour as object), corners: there };
    for (const which of ['account', 'browser'] as const) {
        localStorage.clear();
        request.mockClear();
        const theme = await open({ user: 1, at: 90, look });
        await theme.followAccount(false);
        theme.editTheme({ corners: here });
        newest({ user: 1, at: 95, look });
        await theme.followAccount(true);
        expect(people().people[1]).toEqual({ at: 95, ask: true });

        theme.pickForAll(which);
        const chosen = which === 'account' ? there : here;
        expect([kept().corners, root.dataset.corners]).toEqual([chosen, chosen]);
        // What goes to the account says the same, for the other devices.
        for (const sent of sends()) expect(JSON.parse(sent.look).corners).toBe(chosen);
        if (which === 'browser') expect(sends()).toHaveLength(1);
        else {
            theme.undoTheme();
            expect(kept().corners).toBe(here);
        }
    }
});

it('has the quiet menu of the account, and does not send the one of this browser back', async () => {
    const theme = await open({ user: 1, at: 90, look: looks.harbour });
    await theme.followAccount(false);
    theme.editTheme({ menu: '#14213a' });
    newest({ user: 1, at: 95, look: looks.harbour });
    await theme.followAccount(true);
    expect(people().people[1]).toEqual({ at: 95, ask: true });
    theme.pickForAll('account');
    expect(kept()).not.toHaveProperty('menu');
    for (const sent of sends()) expect(JSON.parse(sent.look)).not.toHaveProperty('menu');
});

it('asks the server for the newest theme before it is on again', async () => {
    const theme = await open({ user: 1, at: 90, look: looks.paper });
    await theme.followAccount(false);
    // Without an answer it stays off.
    newest(null);
    await theme.followAccount(true);
    expect(people().people[1]).toEqual({ at: 90, off: true });
    // The same theme as before here, and a phone saved another one meanwhile.
    newest({ user: 1, at: 100, look: looks.harbour });
    await theme.followAccount(true);
    expect(people().people[1]).toEqual({ at: 100, ask: true });
    expect(idOf(kept())).toBe('paper');
    expect(request).not.toHaveBeenCalled();
    // Both the same: there is nothing to ask and nothing to save.
    await theme.followAccount(false);
    newest({ user: 1, at: 110, look: looks.paper });
    await theme.followAccount(true);
    expect(people().people[1]).toEqual({ at: 110 });
    expect(request).not.toHaveBeenCalled();
});

it('stays off when the server does not answer in time', async () => {
    const theme = await open({ user: 1, at: 90, look: looks.paper });
    await theme.followAccount(false);
    vi.useFakeTimers();
    reload.mockImplementationOnce(({ onCancelToken, onFinish }) => onCancelToken({ cancel: onFinish }));
    const on = theme.followAccount(true);
    await vi.advanceTimersByTimeAsync(20_000);
    await on;
    expect(people().people[1]).toEqual({ at: 90, off: true });
});

it('stops a save when the person signs out, so the next one does not wait for it', async () => {
    const theme = await open({ user: 1, at: 90, look: looks.paper });
    silent();
    theme.chooseTheme('harbour');
    visit(guest, 'post');
    expect(request.mock.calls[0][0].signal.aborted).toBe(true);
    visit({ ...user, look: { user: 2, at: 50, look: looks.dark } }, 'post');
    answers({ saved: true, at: 60 });
    theme.chooseTheme('light');
    await vi.waitFor(() => expect(people().people[2]).toEqual({ at: 60 }));
    expect(sends().map((one) => one.user)).toEqual([1, 2]);
    // The first one finds their choice again, and it still waits.
    expect(people().people[1]).toMatchObject({ at: 90, pending: true });
    expect(idOf(people().people[1].look)).toBe('harbour');
});

it('fills an account without a theme when it is turned on, only when it is still empty', async () => {
    const theme = await open({ user: 1, at: 0, look: null });
    await theme.followAccount(false);
    theme.chooseTheme('harbour');
    newest({ user: 1, at: 0, look: null });
    answers({ saved: false, at: 70, look: looks.light });
    await theme.followAccount(true);
    await settled();
    expect(sends()[0].over).toBe(0);
    expect(people().people[1]).toEqual({ at: 70, ask: true });
});

it('sends nothing after it is turned off, also not what waited', async () => {
    const theme = await open({ user: 1, at: 90, look: looks.paper });
    vi.useFakeTimers();
    theme.editTheme({ accent: '#ab76f0' }, 'accent');
    await theme.followAccount(false);
    expect(vi.getTimerCount()).toBe(0);
    theme.chooseTheme('harbour');
    await vi.runAllTimersAsync();
    expect(request).not.toHaveBeenCalled();
    // Turned off in another tab.
    newest({ user: 1, at: 90, look: looks.harbour });
    await theme.followAccount(true);
    theme.editTheme({ accent: '#ab76f1' }, 'accent');
    otherTab(kept(), { owner: 1, people: { 1: { at: 90, off: true } } });
    await vi.runAllTimersAsync();
    expect(request).not.toHaveBeenCalled();
});

it('says which theme it has, so that a page does not bring it again', async () => {
    const theme = await open(null);
    const client = theme.accountClient({ request });
    const header = async () => {
        request.mockClear().mockResolvedValueOnce({ data: '{}' });
        await client.request({ method: 'get', url: '/' });
        return request.mock.calls[0][0].headers?.['X-Sokmo-Look'];
    };
    expect(await header()).toBeUndefined();
    visit({ ...user, look: { user: 1, at: 90, look: looks.paper } });
    expect(await header()).toBe('1.90');
    await theme.followAccount(false);
    expect(await header()).toBeUndefined();
});

it('saves in the account also when the browser keeps nothing', async () => {
    const store = window.localStorage;
    vi.stubGlobal('localStorage', {
        getItem: (key: string) => store.getItem(key),
        removeItem: (key: string) => store.removeItem(key),
        setItem: () => {
            throw new DOMException('full', 'QuotaExceededError');
        },
    });
    const theme = await open({ user: 1, at: 90, look: looks.paper });
    expect(root.dataset.theme).toBe('light');
    answers({ saved: true, at: 100 });
    theme.chooseTheme('harbour');
    await vi.waitFor(() => expect(request).toHaveBeenCalledTimes(1));
    expect(idOf(sends()[0].look)).toBe('harbour');
});

it('calls no theme the newest one that the browser could not keep', async () => {
    const store = window.localStorage;
    await open({ user: 1, at: 90, look: looks.paper });
    // Full for a whole theme, and not for a few words.
    vi.stubGlobal('localStorage', {
        getItem: (key: string) => store.getItem(key),
        removeItem: (key: string) => store.removeItem(key),
        setItem: (key: string, value: string) => {
            if (key === 'sokmo:look') throw new DOMException('full', 'QuotaExceededError');
            store.setItem(key, value);
        },
    });
    const newer = { user: 1, at: 100, look: looks.harbour };
    visit({ ...user, look: newer });
    expect(root.dataset.theme).toBe('dark');
    // The next load has the old one, and the page brings the new one again.
    expect(JSON.parse(store.getItem('sokmo:account')!).people[1].at).toBe(90);
    const { first, ...theme } = await open(newer);
    expect(first[0]).toBe('dark');
    // Also for a choice that only the account could keep.
    answers({ saved: true, at: 110 });
    theme.chooseTheme('light');
    await vi.waitFor(() => expect(request).toHaveBeenCalledTimes(1));
    await new Promise((done) => setTimeout(done));
    expect(JSON.parse(store.getItem('sokmo:account')!).people[1]).toEqual({ at: 90 });
    expect(root.dataset.theme).toBe('light');
});

it('says that a theme is not saved only when neither the browser nor the account has it', async () => {
    const store = window.localStorage;
    const theme = await open({ user: 1, at: 90, look: looks.paper });
    const { getToasts } = await import('@/lib/toasts');
    const said = () => getToasts().filter(({ message }) => message.includes('did not save your theme')).length;
    vi.stubGlobal('localStorage', {
        getItem: (key: string) => store.getItem(key),
        removeItem: (key: string) => store.removeItem(key),
        setItem: () => {
            throw new DOMException('full', 'QuotaExceededError');
        },
    });
    answers({ saved: true, at: 100 });
    theme.chooseTheme('harbour');
    await vi.waitFor(() => expect(request).toHaveBeenCalledTimes(1));
    await new Promise((done) => setTimeout(done));
    expect(said()).toBe(0);
    theme.chooseTheme('light');
    await vi.waitFor(() => expect(said()).toBe(1));
});

it('gives a person their theme back when somebody else signed in after their session ran out', async () => {
    await open({ user: 1, at: 90, look: looks.paper });
    visit(guest);
    visit({ ...user, look: { user: 2, at: 50, look: looks.harbour } }, 'post');
    expect(idOf(kept())).toBe('harbour');
    visit(guest);
    visit({ ...user, look: { user: 1, at: 90, look: looks.paper } }, 'post');
    expect(idOf(kept())).toBe('paper');
});

it('has nothing to ask when this browser and the account have the same theme', async () => {
    localStorage.setItem('sokmo:look', JSON.stringify(looks.paper));
    await open({ user: 1, at: 90, look: looks.paper });
    expect(people().people[1]).toEqual({ at: 90 });
});

it('does not go back to an older theme of the account while it asks', async () => {
    localStorage.setItem('sokmo:look', JSON.stringify(looks.dark));
    await open({ user: 1, at: 90, look: looks.paper });
    visit({ ...user, look: { user: 1, at: 80, look: looks.harbour } });
    expect(people().people[1]).toEqual({ at: 90, ask: true });
});

it('sends what the server knows', async () => {
    const example = JSON.parse(readFileSync('tests/fixtures/look.json', 'utf8'));
    localStorage.setItem('sokmo:look', JSON.stringify({ ...example, paint: null }));
    await open(null);
    expect(kept()).toEqual(example);
    const { derive, readyThemes } = await import('@/lib/theme');
    const known = [
        .../const TOKENS[^=]*= \[([^\]]+)\]/
            .exec(readFileSync('src/support/look.rs', 'utf8'))![1]
            .matchAll(/"([^"]+)"/g),
    ].map((found) => `--s-${found[1]}`);
    for (const theme of readyThemes) expect(Object.keys(derive(theme).set).sort()).toEqual(known);
});

// ------------------------------------------------------------ the list of own themes

const kopi = {
    name: 'Kopi',
    base: 'dark',
    page: '#0a0d14',
    card: '#1a2130',
    accent: '#2bccb4',
    cards: 'raised',
} as const;
const plum = { ...kopi, name: 'Plum', page: '#15101f' } as const;
/** What a request says about the list. */
const listed = (call: number) => {
    const { themes } = request.mock.calls[call][0].data as { themes?: string };
    return themes === undefined ? null : (JSON.parse(themes) as { key: string; theme: unknown; add?: true }[]);
};
/** What waits for the server. */
const waiting = () => (people().people[1].themes ?? {}) as Record<string, object>;
const saved = { user: 1, at: 90, look: null };

it('sends a new theme with the choice, and keeps it until the server has it', async () => {
    const theme = await open({ ...saved, look: looks.harbour });
    // No connection.
    theme.addTheme(kopi);
    await vi.waitFor(() => expect(request).toHaveBeenCalledTimes(1));
    const [{ key }] = listed(0)!;
    expect(listed(0)).toEqual([{ key, theme: kopi, add: true }]);
    expect(waiting()).toEqual({ [key]: { theme: kopi, add: true } });
    // The next page of a new load sends the same.
    answers({ saved: true, at: 91, themes: [{ key, ...kopi }] });
    await open({ ...saved, look: looks.harbour });
    expect(listed(1)).toEqual(listed(0));
    await settled();
    expect(people().people[1]).toEqual({ at: 91 });
});

it('loses neither theme when two tabs add one at the same moment', async () => {
    const one = await open({ ...saved, look: looks.harbour });
    const two = await open({ ...saved, look: looks.harbour });
    const ends: ((themes: object[]) => void)[] = [];
    request.mockImplementation(
        () =>
            new Promise((done) =>
                ends.push((themes) =>
                    done({ status: 200, data: JSON.stringify({ saved: true, at: 90 + ends.length, themes }) }),
                ),
            ),
    );
    one.addTheme(kopi);
    two.addTheme(plum);
    const [first] = listed(0)!;
    const second = listed(1)!.find(({ key }) => key !== first.key)!;
    expect([first.theme, second.theme]).toEqual([kopi, plum]);
    // The answer to the first knows nothing of the second, which goes on waiting.
    ends[0]([{ key: first.key, ...kopi }]);
    await vi.waitFor(() => expect(Object.keys(waiting())).toEqual([second.key]));
    ends[1]([
        { key: first.key, ...kopi },
        { key: second.key, ...plum },
    ]);
    await vi.waitFor(() => expect(waiting()).toEqual({}));
});

it('goes on waiting with a theme that was edited after it was sent', async () => {
    const theme = await open({ ...saved, look: looks.harbour });
    let end!: (data: object) => void;
    request.mockImplementationOnce(
        () => new Promise((done) => (end = (data) => done({ status: 200, data: JSON.stringify(data) }))),
    );
    theme.addTheme(kopi);
    const [{ key }] = listed(0)!;
    theme.editTheme({ card: '#1a2131' });
    end({ saved: true, at: 91, themes: [{ key, ...kopi }] });
    await vi.waitFor(() => expect(request).toHaveBeenCalledTimes(2));
    expect(listed(1)).toEqual([{ key, theme: { ...kopi, card: '#1a2131' } }]);
    expect(Object.keys(waiting())).toEqual([key]);
});

/** So many themes of the account, with keys that no browser made here. */
const many = (count: number) => Array.from({ length: count }, (_, index) => ({ key: `t${index}`, ...plum }));
const parts = () => request.mock.calls.map((_, call) => listed(call) ?? []);
const idle = () => new Promise((done) => setTimeout(done));

it('keeps a theme that found no room, with the choice, until there is room for it', async () => {
    const theme = await open({ ...saved, look: looks.harbour });
    // As a_theme_without_a_place_in_the_list_is_no_choice_of_the_account in tests/accounts/look.rs has it.
    request.mockImplementationOnce(({ data }) => {
        const [{ key }] = JSON.parse(data.themes);
        const answer = { saved: false, themes: many(20), full: [key] };
        return Promise.resolve({ status: 200, data: JSON.stringify(answer) });
    });
    theme.addTheme(kopi);
    await vi.waitFor(() => expect(Object.values(waiting())[0]).toHaveProperty('full'));
    const [[key, kept]] = Object.entries(waiting());
    expect(kept).toEqual({ theme: kopi, add: true, full: true, here: true });
    expect(people().people[1]).toMatchObject({ at: 90, pending: true });
    visit({ ...user, look: { ...saved, look: looks.harbour } });
    await idle();
    expect(request).toHaveBeenCalledTimes(1);
    expect(root.style.getPropertyValue('--s-canvas')).toBe(kopi.page);
    // One is removed. The removal goes first, then the theme has its place, and then the choice is asked for.
    answers({ saved: true, themes: [...many(20).slice(1), { key, ...kopi }] }, { saved: true, at: 91 });
    theme.removeTheme({ key: 't0', ...plum });
    await settled();
    expect(listed(1)).toEqual([
        { key: 't0', theme: null },
        { key, theme: kopi, add: true },
    ]);
    expect(sends().map(({ look, over }) => [look !== undefined, over])).toEqual([
        [true, null],
        [false, null],
        [true, 90],
    ]);
    expect(people().people[1]).toEqual({ at: 91 });
});

it('holds back a change of a theme that is there when the choice was refused, until somebody answers', async () => {
    const mine = { key: 'a', ...kopi };
    const chosen = async () => {
        const theme = await import('./useTheme');
        theme.chooseOwn(mine);
        return kept();
    };
    localStorage.clear();
    vi.resetModules();
    const look = await chosen();
    localStorage.clear();
    const red = { ...look, dark: { ...look.dark, theme: { ...mine, accent: '#ab76f0' } } };
    const list = [
        { key: 'a', ...kopi, accent: '#ab76f0' },
        { key: 'b', ...plum },
    ];
    const refused = { saved: false, at: 91, look: red, themes: [...list, { key: 'x', ...plum }], held: ['b', 'a'] };

    for (const which of ['browser', 'account', 'off'] as const) {
        localStorage.clear();
        request.mockClear();
        // Offline: an edit of the theme that shows, a removal and a new one. Nothing arrives.
        const before = await open({ ...saved, look });
        before.editTheme({ accent: '#7c7ff2' });
        before.removeTheme({ key: 'b', ...plum });
        before.addTheme(plum);
        before.chooseOwn({ ...mine, accent: '#7c7ff2' });
        await vi.waitFor(() => expect(people().people[1].themes).toBeDefined());
        await idle();
        request.mockClear();
        answers(refused);
        const theme = await open({ ...saved, look });
        await vi.waitFor(() => expect(people().people[1].ask).toBe(true));
        expect(sends()[0].over).toBe(90);
        expect(waiting()).toEqual({
            a: { theme: { ...kopi, accent: '#7c7ff2' }, held: true },
            b: { theme: null, held: true },
        });
        // Not with the next page either, and not with another change of the list.
        visit(user);
        await idle();
        expect(request).toHaveBeenCalledTimes(1);
        answers({ saved: true, themes: list });
        theme.renameTheme({ key: 'c', ...plum }, 'Teh');
        await vi.waitFor(() => expect(Object.keys(waiting())).toEqual(['a', 'b']));
        expect(listed(1)!.map((one) => one.key)).toEqual(['c']);

        answers({ saved: true, at: 92, themes: list });
        if (which === 'browser') {
            theme.pickForAll('browser');
            await settled();
            expect(sends()[2].over).toBeNull();
            expect(listed(2)!.map((one) => one.key)).toEqual(['a', 'b']);
            await vi.waitFor(() => expect(people().people[1]).toEqual({ at: 92 }));
        } else if (which === 'account') {
            theme.surpriseMe([]);
            theme.pickForAll('account');
            // What was chosen shows, and no longer the theme that was only tried.
            expect(root.style.getPropertyValue('--s-canvas')).toBe(kopi.page);
            await settled();
            expect(listed(2)).toBeNull();
            expect(kept().dark.theme.accent).toBe('#ab76f0');
            // Undo says it again, with what belongs to it.
            answers({ saved: true, at: 93, themes: list });
            theme.undoTheme();
            await vi.waitFor(() => expect(request).toHaveBeenCalledTimes(4));
            expect(listed(3)!.map((one) => one.key)).toEqual(['a', 'b']);
            expect(kept().dark.theme.accent).toBe('#7c7ff2');
        } else {
            await theme.followAccount(false);
            await idle();
            expect(request).toHaveBeenCalledTimes(2);
            expect(people().people[1]).toEqual({ at: 91, off: true });
        }
    }
});

it('goes on with what was held back when both have the same theme after all', async () => {
    localStorage.setItem('sokmo:look', JSON.stringify(looks.paper));
    const themes = { b: { theme: null, held: true } };
    localStorage.setItem('sokmo:account', JSON.stringify({ owner: 1, people: { 1: { at: 90, ask: true, themes } } }));
    answers({ saved: true, themes: [] });
    await open({ user: 1, at: 95, look: looks.paper });
    await vi.waitFor(() => expect(people().people[1]).toEqual({ at: 95 }));
    expect(listed(0)).toEqual([{ key: 'b', theme: null }]);
});

it('tries a theme without a place again when an answer shows that there is room', async () => {
    vi.resetModules();
    const { chooseOwn } = await import('./useTheme');
    chooseOwn({ key: 'kopi', ...kopi });
    const themes = {
        kopi: { theme: kopi, add: true, full: true, here: true },
        t1: { theme: { ...plum, name: 'Teh' } },
    };
    localStorage.setItem(
        'sokmo:account',
        JSON.stringify({ owner: 1, people: { 1: { at: 90, pending: true, themes } } }),
    );
    const list = many(19);
    answers({ saved: true, themes: list }, { saved: true, at: 91, themes: [...list, { key: 'kopi', ...kopi }] });
    await open({ ...saved, look: looks.harbour });
    await vi.waitFor(() => expect(people().people[1]).toEqual({ at: 91 }));
    expect(parts().map((part) => part.map(({ key }) => key))).toEqual([['t1'], ['kopi']]);
    expect(sends().map(({ look }) => look !== undefined)).toEqual([false, true]);
});

it('does not take a choice that waits along with a change of the list', async () => {
    const theme = await open({ ...saved, look: looks.harbour });
    theme.chooseTheme('paper');
    await vi.waitFor(() => expect(request).toHaveBeenCalledTimes(1));
    await idle();
    // Meanwhile another device chose Dark. Back online, a theme that does not show gets a name.
    answers({ saved: true, themes: [] }, { saved: false, at: 95, look: looks.dark });
    theme.renameTheme({ key: 'a', ...plum }, 'Teh');
    await vi.waitFor(() => expect(people().people[1]).toEqual({ at: 95, ask: true }));
    expect(sends()[1]).toEqual({ user: 1, over: null, themes: expect.any(String) });
    expect(sends()[2]).toEqual({ user: 1, over: 90, look: expect.any(String) });
    expect(idOf(sends()[2].look)).toBe('paper');
});

it('keeps the own theme from before where it was until the browser has it in the list', async () => {
    const old = { ...(looks.harbour as object), own: kopi };
    const key = 'old-0a0d141a21302bccb4r';
    const store = window.localStorage;
    const start = () => {
        localStorage.setItem('sokmo:look', JSON.stringify(old));
        localStorage.setItem('sokmo:account', JSON.stringify({ owner: 1, people: { 1: { at: 90, off: true } } }));
    };
    start();
    // Full for the larger record of the account. The server does not answer either.
    vi.stubGlobal('localStorage', {
        getItem: (name: string) => store.getItem(name),
        removeItem: (name: string) => store.removeItem(name),
        setItem: (name: string, value: string) => {
            if (name === 'sokmo:account') throw new DOMException('full', 'QuotaExceededError');
            store.setItem(name, value);
        },
    });
    await open({ ...saved, look: looks.harbour });
    await idle();
    expect(listed(0)).toEqual([{ key, theme: kopi, add: true }]);
    expect(JSON.parse(store.getItem('sokmo:look')!).own).toEqual(kopi);
    // The server has it: that is as good as the browser.
    answers({ saved: true, themes: [{ key, ...kopi }] });
    await open({ ...saved, look: looks.harbour });
    await vi.waitFor(() => expect(JSON.parse(store.getItem('sokmo:look')!)).not.toHaveProperty('own'));
    vi.unstubAllGlobals();

    // With room it moves at once, and a second time adds nothing.
    start();
    request.mockClear();
    await open({ ...saved, look: looks.harbour });
    expect(kept()).not.toHaveProperty('own');
    expect(waiting()).toEqual({ [key]: { theme: kopi, add: true } });
    localStorage.setItem('sokmo:look', JSON.stringify(old));
    await open({ ...saved, look: looks.harbour });
    expect(Object.keys(waiting())).toEqual([key]);
});

it('says nothing about a theme that came and went before anything was sent', async () => {
    const theme = await open({ ...saved, look: looks.harbour });
    let end!: (data: object) => void;
    request.mockImplementationOnce(
        () => new Promise((done) => (end = (data) => done({ status: 200, data: JSON.stringify(data) }))),
    );
    theme.chooseTheme('dark');
    theme.addTheme(kopi);
    const [[key, one]] = Object.entries(waiting());
    expect(one).toEqual({ theme: kopi, add: true, here: true });
    // An edit leaves it a new one.
    theme.editTheme({ card: '#1a2131' });
    expect(waiting()[key]).toEqual({ theme: { ...kopi, card: '#1a2131' }, add: true, here: true });
    theme.removeTheme({ key, ...kopi, card: '#1a2131' });
    expect(waiting()).toEqual({});
    // Dark shows again, and that is what was sent.
    end({ saved: true, at: 91 });
    await vi.waitFor(() => expect(people().people[1]).toEqual({ at: 91 }));
    expect(parts()).toEqual([[]]);
});

it('sends a long list in parts that the server takes, the themes of the choice first', async () => {
    const themes: Record<string, object> = {};
    for (let index = 0; index < 400; index++) themes[`${index}`.padStart(32, 'a')] = { theme: null };
    themes.kopi = { theme: kopi, add: true };
    vi.resetModules();
    const { chooseOwn } = await import('./useTheme');
    chooseOwn({ key: 'kopi', ...kopi });
    localStorage.setItem(
        'sokmo:account',
        JSON.stringify({ owner: 1, people: { 1: { at: 90, pending: true, themes } } }),
    );
    request.mockImplementation(({ data }) =>
        Promise.resolve({
            status: 200,
            data: JSON.stringify({ saved: true, themes: [], ...(data.look && { at: 91 }) }),
        }),
    );
    await open({ ...saved, look: looks.harbour });
    await vi.waitFor(() => expect(people().people[1]).toEqual({ at: 91 }));
    expect(parts().length).toBeGreaterThan(1);
    expect(parts()[0][0].key).toBe('kopi');
    expect(parts().flat()).toHaveLength(401);
    for (const [{ data }] of request.mock.calls) expect(data.themes.length).toBeLessThanOrEqual(12_288);
    // The choice goes once.
    expect(sends().filter(({ look }) => look !== undefined)).toHaveLength(1);
});

it('asks once more and not for ever when an answer settles nothing', async () => {
    const theme = await open({ ...saved, look: looks.harbour });
    request.mockResolvedValue({ status: 200, data: JSON.stringify({ saved: false }) });
    theme.chooseTheme('paper');
    await idle();
    await idle();
    expect(request.mock.calls.length).toBeLessThanOrEqual(2);
    expect(people().people[1]).toEqual({ at: 90, pending: true });
});

it('sends only the list when the theme that shows did not change, or stays in this browser', async () => {
    const theme = await open({ ...saved, look: looks.harbour });
    answers({ saved: true, themes: [] });
    theme.renameTheme({ key: 'a', ...plum }, 'Teh');
    expect(request.mock.calls[0][0].data).toEqual({ user: 1, over: null, themes: expect.any(String) });
    expect(listed(0)).toEqual([{ key: 'a', theme: { ...plum, name: 'Teh' } }]);
    await vi.waitFor(() => expect(waiting()).toEqual({}));
    await theme.followAccount(false);
    answers({ saved: true, themes: [] });
    theme.addTheme(kopi);
    expect(sends()[1].look).toBeUndefined();
    expect(listed(1)).toHaveLength(1);
    await vi.waitFor(() => expect(people().people[1]).toEqual({ at: 90, off: true }));
    expect(kept().dark.theme.name).toBe('Kopi');
});

it('puts the own theme from before into the list, once, and saves the choice without it', async () => {
    // As the version before the list wrote it, in the browser and in the account.
    const old = { mode: 'dark', dark: { id: 'own', cards: null }, light: { id: 'paper', cards: null }, own: kopi };
    const key = 'old-0a0d141a21302bccb4r';
    answers({ saved: true, at: 91, themes: [{ key, ...kopi }] });
    const theme = await open({ ...saved, look: old });
    expect(root.style.getPropertyValue('--s-canvas')).toBe('#0a0d14');
    expect(listed(0)).toEqual([{ key, theme: kopi, add: true }]);
    expect(JSON.parse(sends()[0].look)).toMatchObject({ dark: { id: 'own', theme: { key, name: 'Kopi' } } });
    expect(JSON.parse(sends()[0].look)).not.toHaveProperty('own');
    expect(sends()[0].over).toBe(90);
    await settled();
    expect(people().people[1]).toEqual({ at: 91 });
    visit(user);
    expect(request).toHaveBeenCalledTimes(1);
    expect(theme.sameLook(old, kept())).toBe(true);
});

it('keeps the own theme of either side when the browser and the account have another one', async () => {
    const old = (own: object) => ({ mode: 'dark', dark: { id: 'own', cards: null }, own });
    localStorage.setItem('sokmo:look', JSON.stringify(old(kopi)));
    answers({ saved: true, themes: [] }, { saved: true, at: 91, themes: [] });
    const theme = await open({ ...saved, look: old(plum) });
    // It asks which one shows. The one of the browser is in the list already.
    expect(people().people[1]).toMatchObject({ at: 90, ask: true });
    expect(listed(0)!.map((one) => one.theme)).toEqual([kopi]);
    await vi.waitFor(() => expect(waiting()).toEqual({}));
    theme.pickForAll('browser');
    expect(listed(1)!.map((one) => one.theme)).toEqual([plum]);
    expect(kept().dark.theme.name).toBe('Kopi');
});

it('has nothing from before in the choice when the one of the account is taken', async () => {
    const old = { mode: 'dark', dark: { id: 'own', cards: null }, own: plum };
    localStorage.setItem('sokmo:look', JSON.stringify(looks.paper));
    const theme = await open({ ...saved, look: old });
    theme.pickForAll('account');
    expect(kept().dark.theme.name).toBe('Plum');
    expect(kept()).not.toHaveProperty('own');
    expect(listed(0)!.map((one) => one.theme)).toEqual([plum]);
});

it('finds an own theme from before that only the account has, also when it does not show', async () => {
    localStorage.setItem('sokmo:look', JSON.stringify(looks.harbour));
    await open({ ...saved, look: { ...(looks.harbour as object), own: plum } });
    expect(listed(0)!.map((one) => one.theme)).toEqual([plum]);
    expect(idOf(sends()[0].look)).toBe('harbour');
});

it('does not bring back a theme from before that was removed here', async () => {
    const key = 'old-0a0d141a21302bccb4r';
    localStorage.setItem('sokmo:look', JSON.stringify({ ...(looks.harbour as object), own: kopi }));
    localStorage.setItem(
        'sokmo:account',
        JSON.stringify({ owner: 1, people: { 1: { at: 90, themes: { [key]: { theme: null } } } } }),
    );
    await open({ ...saved, look: looks.harbour });
    expect(listed(0)).toEqual([{ key, theme: null }]);
});

it('leaves a list that waits to the person who made it', async () => {
    const theme = await open({ ...saved, look: looks.harbour });
    theme.addTheme(kopi);
    await vi.waitFor(() => expect(request).toHaveBeenCalledTimes(1));
    visit({ ...guest, look: null }, 'post');
    expect(root.style.getPropertyValue('--s-canvas')).toBe('');
    visit({ auth: { user: { id: 2 } }, look: { user: 2, at: 0, look: null } });
    expect(request).toHaveBeenCalledTimes(1);
    visit({ ...user, look: { ...saved, look: looks.harbour } });
    await vi.waitFor(() => expect(request).toHaveBeenCalledTimes(2));
    expect(sends()[1].user).toBe(1);
    expect(listed(1)!.map((one) => one.theme)).toEqual([kopi]);
});

it('leaves a list that waits also when the choice itself was saved', async () => {
    const theme = await open({ ...saved, look: looks.harbour });
    theme.removeTheme({ key: 'a', ...plum });
    await vi.waitFor(() => expect(request).toHaveBeenCalledTimes(1));
    visit({ ...guest, look: null }, 'post');
    expect(waiting()).toEqual({ a: { theme: null } });
});

it('ends a list that waits when the account starts over', async () => {
    const theme = await open({ user: 1, at: startedOver.at - 1, look: looks.harbour });
    theme.addTheme(kopi);
    await vi.waitFor(() => expect(request).toHaveBeenCalledTimes(1));
    await open({ ...startedOver, user: 1 });
    expect(people().people[1]).toEqual({ at: startedOver.at });
    expect(request).toHaveBeenCalledTimes(1);
});
