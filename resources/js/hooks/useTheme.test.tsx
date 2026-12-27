// @vitest-environment happy-dom
import { readFileSync } from 'node:fs';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { readyTheme, type OwnTheme, type Theme } from '@/lib/theme';

const css = readFileSync('resources/css/app.css', 'utf8');

const html = readFileSync('resources/views/app.html', 'utf8');
const scripts = [...html.matchAll(/<script[^>]*>([\s\S]*?)<\/script>/g)].map((found) => found[1]);
/** The script that runs before the first paint, as the server sends it. */
const first = scripts.find((code) => code.includes('sokmo:look'))!;
// oxlint-disable-next-line typescript/no-implied-eval -- our own file, run as the browser runs it
const beforePaint = () => new Function(first.replace(/\{\{.*\}\}/, 'null'))();

const root = document.documentElement;
const look = () => ({
    theme: root.dataset.theme,
    cards: root.dataset.cards,
    page: root.style.getPropertyValue('--s-canvas'),
    accent: root.style.getPropertyValue('--s-accent-fg'),
});
const kept = () => JSON.parse(localStorage.getItem('sokmo:look') ?? 'null');
/** Another tab lets the theme follow the device. */
const followDevice = () => localStorage.setItem('sokmo:look', JSON.stringify({ ...kept(), mode: 'system' }));

/** A tab that was just opened: nothing is left of the page before. */
function freshPage() {
    for (const { name } of Array.from(root.attributes)) root.removeAttribute(name);
}
async function load() {
    vi.resetModules();
    return import('./useTheme');
}
const kopi: Theme = { ...readyTheme('raised'), name: 'Kopi', page: '#0a0d14', card: '#1a2130' };
/** What the browser tells every other tab. */
const fromAnotherTab = (key: string | null) => window.dispatchEvent(new StorageEvent('storage', { key }));

let night = true;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    night = true;
    vi.spyOn(window, 'matchMedia').mockImplementation(
        () =>
            ({ matches: night, addEventListener: vi.fn(), removeEventListener: vi.fn() }) as unknown as MediaQueryList,
    );
    localStorage.clear();
    freshPage();
    document.head.innerHTML = '<meta name="theme-color" content="">';
});
afterEach(() => vi.restoreAllMocks());

it('paints a chosen theme before the first paint, and the hook changes nothing after it', async () => {
    const theme = await load();
    theme.chooseTheme('harbour');
    theme.editTheme({ accent: '#ab76f0' });
    const after = root.getAttribute('style');
    expect(look()).toMatchObject({ theme: 'dark', cards: 'outlined', page: '#0a1424' });

    freshPage();
    beforePaint();
    expect(root.getAttribute('style')).toBe(after);
    expect(document.querySelector('meta')!.content).toBe('#0a1424');
    (await load()).startTheme();
    expect(root.getAttribute('style')).toBe(after);
});

it('gives Raised, as the stylesheet has it, to whoever never chose', async () => {
    night = false;
    beforePaint();
    expect(look()).toEqual({ theme: 'dark', cards: 'raised', page: '', accent: '' });
    expect(root.dataset.tone).toBeUndefined();
    (await load()).startTheme();
    expect(root.getAttribute('style')).toBeNull();
    expect(localStorage).toHaveLength(0);
});

it.each([
    ['CSS as a colour', { cards: 'raised', set: { '--s-canvas': 'url(https://example.com)' } }],
    ['more than a colour', { set: { '--s-canvas': '#111111; background: red' } }],
    ['another property', { set: { background: '#111111', '--color-panel': '#111111' } }],
    ['a card style with markup', { cards: 'x"><script>', set: {} }],
    ['another tone', { tone: 'x" onload="x', set: {} }],
    ['corners with markup', { corners: 'x"><script>', set: {} }],
    ['no object', 'x'],
])('does not paint %s from the store', (_, paint) => {
    localStorage.setItem('sokmo:look', JSON.stringify({ paint: { dark: paint } }));
    beforePaint();
    expect(root.getAttribute('style')).toBeNull();
    expect(root.dataset.tone).toBeUndefined();
    expect(root.dataset.corners).toBeUndefined();
    expect(root.dataset.cards).toBe('raised');
});

it('has the corners before the first paint, for a ready theme and for an own one', async () => {
    const theme = await load();
    theme.startTheme();
    theme.editTheme({ corners: 'round' });
    expect(root.dataset.corners).toBe('round');
    freshPage();
    beforePaint();
    expect(look()).toMatchObject({ cards: 'raised', page: '' });
    expect(root.dataset.corners).toBe('round');
    // An accent of one's own goes along to another ready theme, and so do the corners.
    theme.chooseTheme('harbour');
    expect([kept().corners, root.dataset.corners]).toEqual(['round', 'round']);
    theme.addTheme(kopi);
    expect(root.dataset.corners).toBeUndefined();
    theme.editTheme({ corners: 'sharp' });
    expect(kept()).toMatchObject({ corners: 'round', dark: { theme: { corners: 'sharp' } } });
    freshPage();
    beforePaint();
    expect(root.dataset.corners).toBe('sharp');
    theme.undoTheme();
    expect(root.dataset.corners).toBeUndefined();
    theme.chooseTheme('raised');
    theme.editTheme({ corners: undefined });
    expect(root.dataset.corners).toBeUndefined();
    expect(kept()).not.toHaveProperty('corners');
});

it('keeps the menu for the ready themes together, and for each own theme alone', async () => {
    const theme = await load();
    theme.startTheme();
    theme.editTheme({ menu: 'accent' });
    theme.chooseTheme('harbour');
    expect(kept().menu).toBe('accent');
    theme.addTheme(kopi);
    expect(kept().dark.theme).not.toHaveProperty('menu');
    theme.editTheme({ menu: '#14213a' });
    expect(kept()).toMatchObject({ menu: 'accent', dark: { theme: { menu: '#14213a' } } });
    theme.undoTheme();
    expect(kept().dark.theme).not.toHaveProperty('menu');
    theme.chooseTheme('raised');
    theme.editTheme({ menu: undefined });
    expect(kept()).not.toHaveProperty('menu');
    // Nothing of it is in the colours that are painted before the panel runs: the menu is not there yet.
    theme.editTheme({ menu: '#14213a' });
    expect(kept().paint).toEqual({ dark: null, light: null });
    expect(theme.lookState(kept()).menu).toBe('#14213a');
    for (const menu of ['url(x)', 'quiet', 5]) expect(theme.lookState({ ...kept(), menu })).not.toHaveProperty('menu');
});

it('starts with the default when the store is broken or shut', async () => {
    localStorage.setItem('sokmo:look', '{"dark":');
    beforePaint();
    expect(look()).toMatchObject({ theme: 'dark', cards: 'raised' });
    (await load()).startTheme();
    expect(look()).toMatchObject({ theme: 'dark', cards: 'raised', page: '' });
});

it.each([
    ['system', true],
    ['system', false],
    ['light', false],
])('keeps Dark for the dark of whoever chose “%s” before there were themes (dark device: %s)', async (mode, dark) => {
    night = dark;
    localStorage.setItem('sokmo:theme', mode);
    const now = () => [root.dataset.theme, root.dataset.tone, root.dataset.cards, root.getAttribute('style')];
    beforePaint();
    const before = now();
    expect(before).toEqual(dark ? ['dark', 'dark', 'outlined', null] : ['light', undefined, 'raised', null]);
    (await load()).startTheme();
    expect(now()).toEqual(before);
    expect(kept().dark.id).toBe('dark');
    // And from now on: the next page does not change either.
    freshPage();
    beforePaint();
    expect(now()).toEqual(before);
});

it('paints Dark with its own colours from the stylesheet, also with another accent', async () => {
    const theme = await load();
    theme.chooseTheme('dark');
    expect([root.dataset.tone, look().page, look().accent]).toEqual(['dark', '', '']);
    theme.editTheme({ accent: '#ab76f0' });
    expect([root.dataset.tone, look().page]).toEqual(['dark', '']);
    expect(look().accent).toMatch(/^#/);
    freshPage();
    beforePaint();
    expect([root.dataset.tone, root.dataset.cards]).toEqual(['dark', 'outlined']);
    theme.chooseTheme('harbour');
    expect(root.dataset.tone).toBeUndefined();
});

it.each([
    ['dimmed', '#12171f'],
    ['black', '#000000'],
])('turns the tone “%s” from before into a theme of one’s own, once', async (tone, page) => {
    localStorage.setItem('sokmo:tone', tone);
    beforePaint();
    expect(root.dataset.tone).toBe(tone);
    expect(document.querySelector('meta')!.content).toBe(page);
    (await load()).startTheme();
    expect(look()).toMatchObject({ theme: 'dark', cards: 'outlined', page });
    expect(root.dataset.tone).toBeUndefined();
    expect(localStorage.getItem('sokmo:tone')).toBeNull();
    expect(kept().own.page).toBe(page);
});

it('follows the device with the theme that was picked for each', async () => {
    const theme = await load();
    theme.chooseTheme('paper');
    theme.chooseTheme('harbour');
    followDevice();
    beforePaint();
    expect(look()).toMatchObject({ theme: 'dark', page: '#0a1424' });
    freshPage();
    night = false;
    beforePaint();
    expect(look()).toMatchObject({ theme: 'light', page: '#efe8d9' });
});

it('goes back one step at a time, and a colour that is dragged is one step', async () => {
    const theme = await load();
    theme.chooseTheme('harbour');
    for (const accent of ['#7c7ff0', '#7c7ff1', '#7c7ff2']) theme.editTheme({ accent }, 'accent');
    theme.editTheme({ cards: 'flat' });
    theme.undoTheme();
    expect(kept()).toMatchObject({ accent: '#7c7ff2', dark: { id: 'harbour', cards: null } });
    theme.undoTheme();
    expect(kept()).toMatchObject({ accent: null, dark: { id: 'harbour' } });
    theme.undoTheme();
    expect(look()).toMatchObject({ theme: 'dark', cards: 'raised', page: '' });
    theme.undoTheme();
    expect(look().page).toBe('');
});

it('moves a theme of one’s own to the light when its page becomes light', async () => {
    const theme = await load();
    theme.ownTheme('My theme');
    expect(kept()).toMatchObject({ dark: { id: 'own', theme: { name: 'My theme', base: 'dark' } } });
    const { key } = kept().dark.theme;
    theme.editTheme({ page: '#f6efe6' });
    expect(kept()).toMatchObject({ dark: { id: 'raised' }, light: { id: 'own', theme: { key, base: 'light' } } });
    expect(look()).toMatchObject({ theme: 'light', page: '#f6efe6' });
});

it.each([
    ['at once', true],
    ['while the page of themes is closed', false],
])('forgets its steps when another tab makes a theme %s', async (_, told) => {
    const [here, there] = [await load(), await load()];
    let canUndo = false;
    const Probe = () => {
        canUndo = here.useLook().canUndo;
        return null;
    };
    const at: Root = createRoot(document.createElement('div'));
    if (told) act(() => at.render(<Probe />));
    act(() => here.chooseTheme('paper'));
    there.addTheme(kopi);
    if (told) act(() => void fromAnotherTab('sokmo:look'));
    else act(() => at.render(<Probe />));
    expect(canUndo).toBe(false);
    here.undoTheme();
    expect(kept().dark.theme.name).toBe('Kopi');

    // Its next step goes back to what the other tab left, not past it.
    act(() => here.chooseTheme('harbour'));
    expect(canUndo).toBe(true);
    here.undoTheme();
    here.undoTheme();
    expect(kept()).toMatchObject({ dark: { id: 'own', theme: { name: 'Kopi' } } });
    act(() => at.unmount());
});

it('keeps the tone from before until the new choice is really saved', async () => {
    localStorage.setItem('sokmo:tone', 'black');
    const store = window.localStorage;
    const setItem = vi.fn(() => {
        throw new DOMException('full', 'QuotaExceededError');
    });
    vi.stubGlobal('localStorage', {
        getItem: (key: string) => store.getItem(key),
        removeItem: (key: string) => store.removeItem(key),
        setItem,
    });
    (await load()).startTheme();
    expect(setItem).toHaveBeenCalled();
    expect(look().page).toBe('#000000');
    expect(store.getItem('sokmo:tone')).toBe('black');
    vi.stubGlobal('localStorage', store);
    freshPage();
    (await load()).startTheme();
    expect(look().page).toBe('#000000');
    expect(kept().own.name).toBe('Black');
    expect(localStorage.getItem('sokmo:tone')).toBeNull();
});

/** The browser's store, with something of its own for reading or writing. */
function withStore(own: Partial<Pick<Storage, 'getItem' | 'setItem'>>): Storage {
    const store = window.localStorage;
    vi.stubGlobal('localStorage', {
        getItem: (key: string) => store.getItem(key),
        setItem: (key: string, value: string) => store.setItem(key, value),
        removeItem: (key: string) => store.removeItem(key),
        ...own,
    });
    return store;
}
const full = () => {
    throw new DOMException('full', 'QuotaExceededError');
};

it('goes back to the whole theme from before when the browser could not save a new one, and says so once', async () => {
    const theme = await load();
    const { getToasts } = await import('@/lib/toasts');
    theme.chooseTheme('paper');
    const before = kept();
    const store = withStore({ setItem: full });
    theme.chooseTheme('harbour');
    theme.editTheme({ accent: '#ab76f0' });
    expect(look()).toMatchObject({ theme: 'dark', page: '#0a1424' });
    const said = getToasts().filter(({ message }) => message.includes('did not save your theme'));
    expect(said).toHaveLength(1);
    expect(said[0].count).toBe(1);

    vi.stubGlobal('localStorage', store);
    expect(kept()).toEqual(before);
    freshPage();
    beforePaint();
    (await load()).startTheme();
    expect(look()).toMatchObject({ theme: 'light', page: '#efe8d9' });
});

it.each([
    ['the start of the page could not save either', true],
    ['the first thing that fails is Undo', false],
])('says that a theme is not saved, also when %s', async (_, early) => {
    localStorage.setItem('sokmo:tone', 'black');
    const store = window.localStorage;
    if (early) withStore({ setItem: full });
    const theme = await load();
    const { getToasts } = await import('@/lib/toasts');
    const said = () => getToasts().filter(({ message }) => message.includes('did not save your theme')).length;
    theme.startTheme();
    expect(said()).toBe(0);
    if (early) theme.chooseTheme('harbour');
    else {
        theme.chooseTheme('harbour');
        withStore({ setItem: full });
        theme.undoTheme();
    }
    expect(said()).toBe(1);
    vi.stubGlobal('localStorage', store);
});

it('keeps everything in one record, and nothing from before beside it', async () => {
    localStorage.setItem('sokmo:theme', 'light');
    localStorage.setItem('sokmo:tone', 'black');
    (await load()).startTheme();
    expect(Object.keys(localStorage)).toEqual(['sokmo:look']);
    expect(kept()).toMatchObject({ mode: 'light', own: { name: 'Black' } });
});

it('only reads a record that is there', async () => {
    (await load()).chooseTheme('harbour');
    const setItem = vi.fn();
    const store = withStore({ setItem });
    freshPage();
    (await load()).startTheme();
    expect(look()).toMatchObject({ theme: 'dark', page: '#0a1424' });
    expect(setItem).not.toHaveBeenCalled();
    vi.stubGlobal('localStorage', store);
});

it.each([1, 2])('does not take away what another tab saves while the page starts (after read %i)', async (after) => {
    const theme = await load();
    theme.chooseTheme('harbour');
    // Worked out by another version of Sokmo, so that this one works it out again.
    const old = JSON.stringify({ ...kept(), paint: null });
    theme.editTheme({ accent: '#ab76f0' });
    const newer = localStorage.getItem('sokmo:look')!;
    localStorage.setItem('sokmo:look', old);
    let reads = 0;
    const store = window.localStorage;
    withStore({
        getItem: (key) => {
            const value = store.getItem(key);
            if (key === 'sokmo:look' && ++reads === after) store.setItem(key, newer);
            return value;
        },
    });
    (await load()).startTheme();
    vi.stubGlobal('localStorage', store);
    expect(localStorage.getItem('sokmo:look')).toBe(newer);
    expect(look().accent).toBe(JSON.parse(newer).paint.dark.set['--s-accent-fg']);
});

it('works the colours out again when another version of Sokmo did it in another way', async () => {
    (await load()).chooseTheme('harbour');
    const now = localStorage.getItem('sokmo:look');
    localStorage.setItem('sokmo:look', JSON.stringify({ ...kept(), paint: null }));
    (await load()).startTheme();
    expect(localStorage.getItem('sokmo:look')).toBe(now);
});

it.each([
    ['in one go', 0],
    ['with a rest in between', 5000],
])('leaves the theme of the day alone when a page colour goes to the light and back %s', async (_, rest) => {
    const theme = await load();
    theme.chooseTheme('paper');
    theme.editTheme({ cards: 'flat' });
    theme.chooseTheme('harbour');
    theme.ownTheme('My theme');
    const { dark, light } = kept();
    const start = Date.now();
    const clock = vi.spyOn(Date, 'now').mockReturnValue(start);
    theme.editTheme({ page: '#ffffff' }, 'page');
    // Away from the dark, Harbour is there again.
    expect(kept()).toMatchObject({ mode: 'light', light: { id: 'own' }, dark: { id: 'harbour' } });
    clock.mockReturnValue(start + rest);
    theme.editTheme({ page: '#0a1424' }, 'page');
    expect(kept()).toMatchObject({ mode: 'dark', dark, light });
    expect(light).toEqual({ id: 'paper', cards: 'flat' });
});

it.each([0, 5000])(
    'gives both halves their own theme back after a page colour went to the light (rest: %s ms)',
    async (rest) => {
        const theme = await load();
        theme.addTheme({ ...readyTheme('paper'), name: 'Sand' });
        theme.addTheme(kopi);
        const { dark, light } = kept();
        expect([dark.theme.name, light.theme.name]).toEqual(['Kopi', 'Sand']);
        const clock = vi.spyOn(Date, 'now').mockReturnValue(1e12);
        for (const [step, page] of ['#ffffff', '#fffffe', kopi.page].entries()) {
            clock.mockReturnValue(1e12 + step * rest);
            theme.editTheme({ page }, 'page');
            if (page !== kopi.page)
                expect(kept()).toMatchObject({ light: { theme: { name: 'Kopi' } }, dark: { id: 'raised' } });
        }
        expect(kept()).toMatchObject({ mode: 'dark', dark, light });
    },
);

it('ends the drag of a page colour with any other choice', async () => {
    const theme = await load();
    theme.addTheme({ ...readyTheme('paper'), name: 'Sand' });
    theme.addTheme(kopi);
    theme.editTheme({ page: '#ffffff' }, 'page');
    theme.chooseTheme('harbour');
    theme.chooseOwn(kept().light.theme);
    theme.editTheme({ page: kopi.page }, 'page');
    // Harbour was chosen for the dark after the drag began, and Sand is not waiting any more.
    expect(kept()).toMatchObject({
        dark: { theme: { name: 'Kopi' }, instead: { id: 'harbour' } },
        light: { id: 'light' },
    });
});

it('follows the device again when a page colour is dragged to the light and back', async () => {
    const theme = await load();
    theme.addTheme(kopi);
    followDevice();
    theme.editTheme({ page: '#ffffff' }, 'page');
    expect(kept().mode).toBe('light');
    theme.editTheme({ page: kopi.page }, 'page');
    expect(kept().mode).toBe('system');
});

it('shows a theme that is edited from dark to light, also while it follows the device', async () => {
    const theme = await load();
    const { result, stop } = watch(() => theme.useLook());
    act(() => theme.addTheme(kopi));
    act(followDevice);
    act(() => void fromAnotherTab('sokmo:look'));
    act(() => theme.editTheme({ card: '#1b2231' }));
    expect(result()).toMatchObject({ base: 'dark', state: { mode: 'system' } });
    act(() => theme.editTheme({ page: '#f6efe6' }));
    expect(result()).toMatchObject({ base: 'light', state: { mode: 'light' }, theme: { name: 'Kopi' } });
    act(() => theme.undoTheme());
    expect(result()).toMatchObject({ base: 'dark', state: { mode: 'system' }, theme: { name: 'Kopi' } });
    stop();
});

it('makes no step of a choice that changes nothing', async () => {
    const theme = await load();
    const { result, stop } = watch(() => theme.useLook().canUndo);
    act(() => theme.chooseTheme('raised'));
    expect(result()).toBe(false);
    act(() => theme.editTheme({ cards: 'raised' }));
    expect(result()).toBe(false);
    // Dragged away and back again.
    for (const accent of ['#7c7ff0', '#2bccb4']) act(() => theme.editTheme({ accent }, 'accent'));
    expect(result()).toBe(false);
    act(() => theme.chooseTheme('dark'));
    expect(result()).toBe(true);
    act(() => theme.undoTheme());
    expect(result()).toBe(false);
    stop();
});

it.each(['dark', 'light'] as const)(
    'gives the status bar the colour of the page before the first paint (%s)',
    (base) => {
        if (base === 'light') localStorage.setItem('sokmo:theme', 'light');
        beforePaint();
        const page = new RegExp(`\\[data-theme='${base}'\\] \\{[^}]*?--s-canvas: (#[0-9a-f]{6});`).exec(css)![1];
        expect(document.querySelector('meta')!.content).toBe(page);
        expect(page).toBe(readyTheme(base === 'dark' ? 'raised' : 'light').page);
    },
);

/** Renders a hook and gives what it said last. */
function watch<T>(hook: () => T): { result: () => T; stop: () => void } {
    let said!: T;
    const Probe = () => {
        said = hook();
        return null;
    };
    const at = createRoot(document.createElement('div'));
    act(() => at.render(<Probe />));
    return { result: () => said, stop: () => act(() => at.unmount()) };
}

it('shows the page of themes in step with every change', async () => {
    const theme = await load();
    let shown = '';
    function Probe() {
        const { theme: now, base, canUndo } = theme.useLook();
        shown = `${now.name} ${base} ${now.cards} ${canUndo}`;
        return null;
    }
    const at: Root = createRoot(document.createElement('div'));
    act(() => at.render(<Probe />));
    expect(shown).toBe('Raised dark raised false');
    act(() => theme.chooseTheme('light'));
    expect(shown).toBe('Light light raised true');
    act(() => theme.addTheme({ ...readyTheme('paper'), name: 'Sand' }));
    expect(shown).toBe('Sand light outlined true');
    act(() => {
        theme.undoTheme();
        theme.undoTheme();
    });
    expect(shown).toBe('Raised dark raised false');
    act(() => at.unmount());
});

/** Hears what every step does to the list, as the account does. */
async function withList() {
    const theme = await load();
    const list = new Map<string, Theme>();
    theme.onThemePressed(
        (_, changes) => {
            for (const { key, theme: now } of changes ?? [])
                if (now) list.set(key, now);
                else list.delete(key);
            return true;
        },
        () => true,
    );
    const names = () => [...list.values()].map((one) => one.name);
    const own = (name: string): OwnTheme => {
        const [key, found] = [...list].find(([, one]) => one.name === name)!;
        return { key, ...found };
    };
    return { ...theme, names, own };
}
const sand: Theme = { ...readyTheme('paper'), name: 'Sand' };
const plum: Theme = { ...kopi, name: 'Plum', page: '#15101f' };

it('adds a theme beside the ones that are there, and never over one', async () => {
    const theme = await withList();
    theme.addTheme(kopi);
    theme.addTheme(plum);
    theme.addTheme(plum);
    expect(theme.names()).toEqual(['Kopi', 'Plum', 'Plum']);
    expect(kept().dark.theme.name).toBe('Plum');
    // Undo takes away only the last one.
    theme.undoTheme();
    expect(theme.names()).toEqual(['Kopi', 'Plum']);
    theme.chooseOwn(theme.own('Kopi'));
    expect(look().page).toBe('#0a0d14');
    expect(theme.names()).toEqual(['Kopi', 'Plum']);
});

it('has an own theme for the dark and another one for the light', async () => {
    const theme = await withList();
    theme.addTheme(sand);
    theme.addTheme(kopi);
    followDevice();
    beforePaint();
    expect(look().page).toBe('#0a0d14');
    freshPage();
    night = false;
    beforePaint();
    expect(look().page).toBe(sand.page);
});

it('takes a theme that is removed off the screen, and Undo brings back both', async () => {
    const theme = await withList();
    theme.chooseTheme('harbour');
    theme.addTheme(kopi);
    const { key } = theme.own('Kopi');
    const back = theme.removeTheme(theme.own('Kopi'));
    expect(theme.names()).toEqual([]);
    expect(kept().dark).toEqual({ id: 'harbour', cards: null });
    back();
    expect(theme.own('Kopi').key).toBe(key);
    expect(kept().dark).toMatchObject({ id: 'own', theme: { key } });
    // The step is used up, so Undo of the page goes on before it.
    theme.undoTheme();
    expect(kept().dark.id).toBe('harbour');
    expect(theme.names()).toEqual([]);
});

it('brings a removed theme back into the list when something else was chosen meanwhile', async () => {
    const theme = await withList();
    theme.addTheme(kopi);
    const back = theme.removeTheme(theme.own('Kopi'));
    theme.chooseTheme('paper');
    back();
    expect(theme.names()).toEqual(['Kopi']);
    expect(kept().light.id).toBe('paper');
});

it('removes and renames a theme that does not show without a change on the screen', async () => {
    const theme = await withList();
    theme.addTheme(kopi);
    theme.addTheme(sand);
    const before = kept();
    theme.chooseTheme('harbour');
    const shown = kept();
    theme.renameTheme(theme.own('Sand'), 'Dune');
    expect(theme.names()).toEqual(['Kopi', 'Dune']);
    expect(kept()).toMatchObject({ dark: { id: 'harbour' }, light: { theme: { name: 'Dune' } } });
    theme.undoTheme();
    expect(theme.names()).toEqual(['Kopi', 'Sand']);
    expect(kept()).toEqual(shown);
    theme.renameTheme(theme.own('Kopi'), 'Teh');
    expect(kept()).toEqual(shown);
    theme.undoTheme();
    expect(theme.names()).toEqual(['Kopi', 'Sand']);
    theme.undoTheme();
    expect(kept()).toEqual(before);
});

it('saves an own theme with every edit, and one Undo takes back a colour that was dragged', async () => {
    const theme = await withList();
    theme.addTheme(kopi);
    for (const card of ['#1a2131', '#1a2132', '#1a2133']) theme.editTheme({ card }, 'card');
    expect(theme.own('Kopi').card).toBe('#1a2133');
    theme.undoTheme();
    expect(theme.own('Kopi').card).toBe('#1a2130');
    expect(kept().dark.theme.card).toBe('#1a2130');
});

it('takes the own theme from before out of the record once, and it still shows', async () => {
    localStorage.setItem('sokmo:tone', 'black');
    const theme = await load();
    theme.startTheme();
    const old = theme.oldOwnTheme()!;
    // Looking at it takes nothing away.
    expect(kept()).toHaveProperty('own');
    theme.leaveOldOwn();
    expect(old).toMatchObject({ name: 'Black', page: '#000000' });
    expect(old.key).toMatch(/^old-[0-9a-f]{18}[a-z]$/);
    expect(kept()).not.toHaveProperty('own');
    expect(kept().dark.theme).toEqual(old);
    expect(look().page).toBe('#000000');
    expect(theme.oldOwnTheme()).toBeNull();
});
