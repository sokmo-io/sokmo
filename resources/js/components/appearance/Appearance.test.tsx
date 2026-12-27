// @vitest-environment happy-dom
import { http, router } from '@inertiajs/react';
import { act, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { followAccount, leaveAccount, meetAccount, watchAccountTheme } from '@/hooks/useAccountTheme';
import { chooseOwn, lookState, onThemePressed } from '@/hooks/useTheme';
import { readyTheme, readyThemes, type OwnTheme } from '@/lib/theme';
import { themeText } from '@/lib/themeFile';
import Appearance from '@/pages/Settings/Appearance';

vi.mock('@/layouts/SettingsLayout', () => ({ SettingsLayout: ({ children }: { children: ReactNode }) => children }));

let root: Root;
const text = () => document.body.textContent;
const button = (name: string) =>
    [...document.querySelectorAll('button')].find(
        (one) => one.getAttribute('aria-label') === name || one.textContent.trim().startsWith(name),
    )!;
const press = (name: string) => act(() => button(name).click());
function type(label: string, value: string) {
    const id = [...document.querySelectorAll('label')].find((one) => one.textContent === label)!.htmlFor;
    const field = document.getElementById(id) as HTMLInputElement | HTMLTextAreaElement;
    const kind = field instanceof HTMLTextAreaElement ? HTMLTextAreaElement : HTMLInputElement;
    Object.getOwnPropertyDescriptor(kind.prototype, 'value')!.set!.call(field, value);
    act(() => void field.dispatchEvent(new Event('input', { bubbles: true })));
    return field;
}
const pressed = () =>
    [...document.querySelectorAll(':is([aria-labelledby="themes"], [aria-labelledby="mine"]) [aria-pressed="true"]')]
        // The own themes are inside the card of all themes.
        .map((one) => one.textContent);

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.spyOn(http, 'getClient').mockReturnValue({ request: () => Promise.reject(new Error('offline')) });
    root = createRoot(document.body.appendChild(document.createElement('div')));
    act(() => root.render(<Appearance themes={[]} />));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    localStorage.clear();
    onThemePressed(
        () => false,
        () => true,
    );
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
});

it('chooses a theme, makes one from it, and goes back', () => {
    press('Raised');
    expect(pressed()).toEqual([expect.stringContaining('Raised')]);
    press('Make your own');
    expect(text()).toContain('Your own theme');
    expect(document.activeElement?.id).toBe('own');
    expect(pressed()).toEqual([expect.stringContaining('My theme')]);
    type('Name', 'Kopi');
    expect(pressed()).toEqual([expect.stringContaining('Kopi')]);
    press('Undo');
    press('Undo');
    expect(text()).toContain('Make your own');
    expect(pressed()).toEqual([expect.stringContaining('Raised')]);
});

it('keeps the focus on Undo when nothing is left to undo', () => {
    const undo = [...document.querySelectorAll('button')].find((one) => one.textContent === 'Undo')!;
    // The steps of the other tests are still there.
    while (undo.getAttribute('aria-disabled') === null) press('Undo');
    press('Harbour');
    expect(undo.getAttribute('aria-disabled')).toBeNull();
    undo.focus();
    press('Undo');
    expect(undo.getAttribute('aria-disabled')).toBe('true');
    expect(document.activeElement).toBe(undo);
});

it('has nothing to undo after a press on the theme that shows already', () => {
    expect(button('Undo').getAttribute('aria-disabled')).toBe('true');
    press('Raised');
    expect(button('Undo').getAttribute('aria-disabled')).toBe('true');
});

it('has one chosen theme while it follows the device, and says when the two show', () => {
    vi.spyOn(window, 'matchMedia').mockImplementation(
        () => ({ matches: true, addEventListener: vi.fn(), removeEventListener: vi.fn() }) as unknown as MediaQueryList,
    );
    const follow = () => act(() => document.querySelector<HTMLButtonElement>('[role="switch"]')!.click());
    expect(button('Raised').textContent).not.toContain('Night');
    follow();
    expect(pressed()).toEqual([expect.stringMatching(/Raised.*Night/)]);
    expect(button('Light').textContent).toContain('Day');
    expect(text()).toContain('Light by day, Raised at night.');
    // A surprise is only tried out, so it takes nobody's turn.
    press('Surprise me');
    expect(button('Raised').textContent).toContain('Night');
    expect(text()).toContain('Light by day, Raised at night.');
    press('Undo');
    press('Paper');
    expect(pressed()).toEqual([expect.stringMatching(/Raised.*Night/)]);
    expect(button('Paper').textContent).toContain('Day');
    expect(button('Light').textContent).not.toContain('Day');
    follow();
    expect(button('Paper').textContent).not.toContain('Day');
});

it('goes back to the default look in one press, keeps the own themes, and Undo takes it back', () => {
    const reset = () => button('Reset').getAttribute('aria-disabled');
    const follows = () => document.querySelector('[role="switch"]')!.getAttribute('aria-checked');
    expect(reset()).toBe('true');
    // Of the ready themes, all of it goes: the card style, the corners, the accent and the menu.
    const look = () => localStorage.getItem('sokmo:look');
    for (const name of ['Flat', 'Sharp', 'Violet']) press(name);
    act(() =>
        document.querySelector<HTMLButtonElement>('[aria-labelledby="menu-colour"] button:nth-child(2)')!.click(),
    );
    const mine = look();
    press('Reset');
    expect(lookState(look())).toEqual(lookState(null));
    press('Undo');
    expect(look()).toBe(mine);
    press('Reset');
    const { id: _, ...harbour } = readyTheme('harbour');
    const kopi: OwnTheme = { ...harbour, name: 'Kopi', corners: 'sharp', key: 'kopikopi' };
    act(() => root.render(<Appearance themes={[kopi]} />));
    act(() => chooseOwn(kopi));
    act(() => document.querySelector<HTMLButtonElement>('[role="switch"]')!.click());
    expect(reset()).toBeNull();
    button('Reset').focus();
    press('Reset');
    expect(pressed()).toEqual([expect.stringContaining('Raised')]);
    expect(document.documentElement.dataset.corners).toBeUndefined();
    expect(follows()).toBe('false');
    expect(text()).toContain('Kopi');
    expect(reset()).toBe('true');
    expect(document.activeElement).toBe(button('Reset'));
    press('Undo');
    expect(follows()).toBe('true');
    expect(reset()).toBeNull();
});

it('keeps the editor open when a theme that follows the device becomes light', () => {
    vi.spyOn(window, 'matchMedia').mockImplementation(
        () => ({ matches: true, addEventListener: vi.fn(), removeEventListener: vi.fn() }) as unknown as MediaQueryList,
    );
    const follow = () => document.querySelector('[role="switch"]')!;
    act(() => (follow() as HTMLButtonElement).click());
    expect(follow().getAttribute('aria-checked')).toBe('true');
    press('Make your own');
    type('Page', '#f6efe6');
    expect(text()).toContain('Your own theme');
    expect(follow().getAttribute('aria-checked')).toBe('false');
    expect(document.documentElement.dataset.theme).toBe('light');
});

it('keeps the main button neutral in a ready theme, and gives it the accent in one’s own', () => {
    const shown = () => document.documentElement.style.getPropertyValue('--s-accent');
    press('Harbour');
    expect(text()).toContain('The main button stays neutral.');
    expect(shown()).toBe('#e6e9ef');
    press('Make your own');
    expect(text()).not.toContain('The main button stays neutral.');
    expect(shown()).toBe('#2bccb4');
});

it('tells the colour that words really get, for a ready accent too', () => {
    press('Light');
    press('Graphite');
    const link = document.documentElement.style.getPropertyValue('--s-accent-fg');
    expect(link).not.toBe('#8b93a3');
    expect(text()).toContain(`Words use ${link}`);
    // One that also looks like a state says both.
    type('Accent colour', '#ff5b5b');
    const red = document.documentElement.style.getPropertyValue('--s-accent-fg');
    expect(text()).toContain(`Words use ${red}`);
    expect(text()).toContain('Looks like the colour for “down”.');
});

it('names a colour that hardly moved, and says nothing about one that did not', () => {
    press('Raised');
    type('Accent colour', '#a0a0a0');
    const link = document.documentElement.style.getPropertyValue('--s-accent-fg');
    expect(link).not.toBe('#a0a0a0');
    expect(text()).toContain(`Words use ${link}, so that all can be read.`);
    // Three colours, and the reason once.
    type('Accent colour', '#000000');
    for (const part of ['Words use #', 'Marks use #', 'The main button uses #']) expect(text()).toContain(part);
    expect(text().split('so that all can be read').length).toBe(2);
    type('Accent colour', '#e0e0e0');
    expect(document.documentElement.style.getPropertyValue('--s-accent-fg')).toBe('#e0e0e0');
    expect(text()).not.toContain('Words use');
});

it.each([
    ['refuses', { writeText: () => Promise.reject(new Error('no')) }],
    ['has no clipboard', undefined],
])('still shows the text of the theme when the browser %s', async (_, clipboard) => {
    vi.stubGlobal('navigator', Object.create(navigator, { clipboard: { value: clipboard } }));
    press('Raised');
    press('Export');
    await act(async () => button('Copy as text').click());
    // The text stands in the dialog, for whoever copies it by hand.
    const shown = document.querySelector('pre')!.textContent;
    for (const line of ['# Sokmo theme, format 1', 'name = "Raised"', 'style = "raised"'])
        expect(shown).toContain(line);
});

it('says where a colour went and which state it looks like', () => {
    press('Make your own');
    type('Card', '#3b3056');
    expect(text()).toMatch(/Made darker, so that all words can be read: #[0-9a-f]{6}/);
    type('Accent colour', '#ff5b5b');
    expect(text()).toContain('Looks like the colour for “down”.');
});

it('keeps the last good colour while another one is typed', () => {
    press('Make your own');
    const before = localStorage.getItem('sokmo:look');
    const field = type('Page', '#12');
    expect(field.getAttribute('aria-invalid')).toBe('true');
    expect(text()).toContain('Write it like #1a2b3c.');
    expect(localStorage.getItem('sokmo:look')).toBe(before);
});

const plum = (card = '#231a33') =>
    `name = "Plum"\nglow = "9px"\n[colors]\nbackground = "#15101f"\ncard = "${card}"\naccent = "#c58af9"`;
const tiles = () =>
    [...document.querySelectorAll('[aria-labelledby="mine"] [aria-pressed]')].map((one) => one.textContent);
const own = (names: string[]): OwnTheme[] =>
    names.map((name, index) => ({
        key: `t${index}`,
        name,
        base: 'dark',
        page: '#15101f',
        card: '#231a33',
        accent: '#c58af9',
        cards: 'raised',
    }));
const show = (names: string[]) => act(() => root.render(<Appearance themes={own(names)} />));
/** Opens the menu of an own theme and presses something in it. */
function more(name: string, item: string) {
    press(`More for ${name}`);
    act(() =>
        [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')]
            .find((one) => one.textContent.startsWith(item))!
            .click(),
    );
}
async function choose(content: string, name = 'plum.toml') {
    const input = document.querySelector<HTMLInputElement>('input[type="file"]')!;
    Object.defineProperty(input, 'files', { value: [new File([content], name)], configurable: true });
    await act(async () => {
        input.dispatchEvent(new Event('change', { bubbles: true }));
        await new Promise((done) => setTimeout(done, 20));
    });
}

it('names a wrong line of a pasted theme, shows a right one, and changes nothing before it is added', () => {
    press('Harbour');
    const before = localStorage.getItem('sokmo:look');
    press('Import');
    type('Or paste the text', plum('url(https://example.com/x)'));
    press('Show theme');
    expect(text()).toContain('This text is not a theme: one thing in it is wrong.');
    expect(text()).toContain('Line 5: “url(https://example.com/…” is not a colour.');
    // Whoever comes back to the field hears it too.
    const field = document.querySelector('textarea')!;
    expect(field.getAttribute('aria-invalid')).toBe('true');
    expect(document.getElementById(field.getAttribute('aria-describedby')!)?.textContent).toContain('is not a colour.');
    type('Or paste the text', plum());
    press('Show theme');
    expect(text()).toContain('Add this theme?');
    expect(text()).toContain('Line 2: Sokmo does not know “glow”.');
    press('Back');
    expect(document.querySelector('textarea')!.value).toBe(plum());
    press('Show theme');
    expect(localStorage.getItem('sokmo:look')).toBe(before);
    press('Add theme');
    expect(pressed()).toEqual([expect.stringContaining('Plum')]);
    expect(document.querySelectorAll('dialog[open]')).toHaveLength(0);
});

it('reads a file whatever its ending is, and says why another one is no theme', async () => {
    press('Import');
    await choose('x'.repeat(16 * 1024 + 1), 'film.mov');
    expect(text()).toContain('film.mov is not a theme: it is larger than 16 KB.');
    await choose(`${plum()}\u0007`, 'bell.toml');
    expect(text()).toContain('bell.toml is not a theme: it is not a text file.');
    await choose(plum(), 'plum.txt');
    expect(text()).toContain('Add this theme?');
    expect(text()).not.toContain('is not a theme');
});

it('never puts an imported theme in the place of one that is there', async () => {
    show(['Plum']);
    press('Import');
    await choose(plum());
    const name = () => [...document.querySelectorAll('input')].find((one) => one.maxLength === 40)!;
    expect(name().value).toBe('Plum 2');
    expect(text()).toContain('There is a “Plum” already.');
    type('Name', 'Plum');
    expect(text()).toContain('You have another theme with this name.');
    expect(button('Add theme').disabled).toBe(true);
    type('Name', 'Plum 2');
    press('Add theme');
    expect(tiles()).toEqual([expect.stringContaining('Plum'), expect.stringContaining('Plum 2')]);
    expect(pressed()).toEqual([expect.stringContaining('Plum 2')]);
});

it('says what it changes so that the theme can be read, without a value of a colour', async () => {
    press('Import');
    await choose(plum('#3b3056').replace('#c58af9', '#3a3040'));
    const said = [...document.querySelectorAll('dialog[open] p')].find(
        (one) => one.textContent === 'Changed by Sokmo',
    )!;
    const lines = [...said.parentElement!.children].slice(1).map((one) => one.textContent);
    expect(lines).toHaveLength(2);
    expect(lines[0]).toBe('Card made darker, so that all words can be read');
    expect(lines[1]).toMatch(/^Accent made lighter, so that .+ can be (read|seen)$/);
    press('Back');
    await choose(themeText({ ...readyTheme('harbour'), name: 'Menu', menu: '#1b2a4a' }));
    expect(text()).toContain('Changed by SokmoMenu made darker, so that all words can be read');
    press('Back');
    await choose(themeText({ ...readyTheme('harbour'), name: 'Calm', accent: '#e0e0e0', menu: '#14213a' }));
    expect(text()).not.toContain('Changed by Sokmo');
});

it('renames, copies and removes an own theme, and Undo brings it back', () => {
    watchAccountTheme();
    show(['Kopi', 'Teh']);
    act(() => meetAccount({ user: 1, at: 0, look: null }));
    more('Kopi', 'Rename');
    type('Name', 'Teh');
    expect(text()).toContain('You have another theme with this name.');
    type('Name', 'Milo');
    // The one of the dialog, not of the menu.
    act(() => document.querySelector<HTMLButtonElement>('dialog[open] [type="submit"]')!.click());
    expect(tiles()).toEqual([expect.stringContaining('Milo'), expect.stringContaining('Teh')]);
    more('Milo', 'Make a copy');
    expect(tiles()[2]).toContain('Milo 2');
    expect(pressed()).toEqual([expect.stringContaining('Milo 2')]);
    more('Milo 2', 'Remove');
    expect(tiles()).toHaveLength(2);
    expect(pressed()).not.toEqual([expect.stringContaining('Milo 2')]);
    press('Undo');
    expect(tiles()[2]).toContain('Milo 2');
    act(() => leaveAccount());
});

const waitsFor = (themes: object) =>
    localStorage.setItem('sokmo:account', JSON.stringify({ owner: 1, people: { 1: { at: 0, themes } } }));

it('says that a change of the list is not saved, and gives the page the new list when it is', async () => {
    const replaceProp = vi.spyOn(router, 'replaceProp').mockImplementation(() => {});
    watchAccountTheme();
    show(['Kopi']);
    act(() => meetAccount({ user: 1, at: 0, look: null }));
    more('Kopi', 'Rename');
    type('Name', 'Teh');
    await act(async () => document.querySelector<HTMLButtonElement>('dialog[open] [type="submit"]')!.click());
    expect(text()).toContain('Not saved in your account yet. Sokmo tries again with the next page.');
    expect(replaceProp).not.toHaveBeenCalled();
    const list = own(['Teh']);
    const request = () =>
        Promise.resolve({ status: 200, data: JSON.stringify({ saved: true, themes: list }), headers: {} });
    vi.spyOn(http, 'getClient').mockReturnValue({ request });
    await act(async () => meetAccount(null));
    expect(replaceProp).toHaveBeenCalledWith('themes', list);
    expect(text()).not.toContain('Not saved');
    act(() => leaveAccount());
});

it('says that a theme without a place in the account is only here', () => {
    act(() => meetAccount({ user: 1, at: 0, look: null }));
    show(Array.from({ length: 20 }, (_, index) => `Theme ${index + 1}`));
    const [late] = own(['Late']);
    act(() => chooseOwn(late));
    localStorage.setItem(
        'sokmo:account',
        JSON.stringify({
            owner: 1,
            people: { 1: { at: 0, pending: true, themes: { [late.key]: { theme: late, add: true, full: true } } } },
        }),
    );
    show(Array.from({ length: 20 }, (_, index) => `Theme ${index + 2}`));
    expect(text()).toContain('Only in this browser: your account has no room for this theme.');
    expect(text()).not.toContain('A new browser has your theme');
    act(() => leaveAccount());
});

it('shows the list as the account has it, with the changes of this browser over it', () => {
    act(() => meetAccount({ user: 1, at: 0, look: null }));
    const theme = { ...own(['Older'])[0], key: undefined };
    waitsFor({ t0: { theme, add: true }, t1: { theme: null }, t2: { theme: { ...theme, name: 'Edited' } } });
    show(['Kopi', 'Gone', 'Milo']);
    expect(tiles()).toEqual(['Kopi, dark', 'Edited, dark']);
    act(() => leaveAccount());
});

it('asks for the list again when another tab brought something of it to the account', () => {
    const reload = vi.spyOn(router, 'reload').mockImplementation(() => {});
    watchAccountTheme();
    act(() => meetAccount({ user: 1, at: 0, look: null }));
    const event = (oldValue: string | null) =>
        act(
            () =>
                void window.dispatchEvent(
                    new StorageEvent('storage', { key: 'sokmo:account', oldValue, newValue: '{}' }),
                ),
        );
    event('{}');
    expect(reload).not.toHaveBeenCalled();
    event('{"themes":{"a":{"theme":null}}}');
    expect(reload).toHaveBeenCalledWith({ only: ['themes'] });
    // Somebody else signed in there: their list is not for this tab.
    reload.mockClear();
    localStorage.setItem('sokmo:account', JSON.stringify({ owner: 2, people: { 2: { at: 60 } } }));
    event('{"themes":{"a":{"theme":null}}}');
    expect(reload).not.toHaveBeenCalled();
    act(() => leaveAccount());
});

it('has room for twenty', async () => {
    show(Array.from({ length: 20 }, (_, index) => `Theme ${index + 1}`));
    expect(text()).toContain('20 of 20');
    expect(button('Make your own').disabled).toBe(true);
    press('Import');
    await choose(plum());
    expect(text()).toContain('You have 20 themes. Remove one first.');
    expect(button('Add theme').disabled).toBe(true);
});

it('has three kinds of corners, and an own theme keeps its own in the text', () => {
    const kept = () => JSON.parse(localStorage.getItem('sokmo:look')!);
    const chosen = () => document.querySelector('[aria-labelledby="corners"] [aria-pressed="true"]')?.textContent;
    expect(chosen()).toBe('Normal');
    press('Rounder');
    expect([chosen(), kept().corners, document.documentElement.dataset.corners]).toEqual(['Rounder', 'round', 'round']);
    // A ready theme gets them too, so its picture has them.
    const pictures = document.querySelectorAll<HTMLElement>('[aria-labelledby="themes"] [data-corners]');
    expect(Array.from(pictures, (one) => one.dataset.corners)).toEqual(readyThemes.map(() => 'round'));
    press('Make your own');
    press('Sharp');
    expect(themeText(kept().dark.theme)).toContain('corners = "sharp"');
    press('Normal');
    expect(chosen()).toBe('Normal');
    expect(themeText(kept().dark.theme)).not.toContain('corners');
});

it('has a quiet menu, one in the accent, or one in a colour of your own', () => {
    const kept = () => JSON.parse(localStorage.getItem('sokmo:look')!);
    const group = '[role="group"][aria-labelledby="menu-colour"]';
    const chosen = () => document.querySelector(`${group} [aria-pressed="true"]`)?.textContent;
    const field = () => document.querySelector<HTMLInputElement>('input[aria-label="Menu colour"]');
    const write = (value: string) => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(field(), value);
        act(() => void field()!.dispatchEvent(new Event('input', { bubbles: true })));
    };
    const pick = (name: string) =>
        act(() =>
            [...document.querySelectorAll<HTMLButtonElement>(`${group} button`)]
                .find((one) => one.textContent === name)!
                .click(),
        );
    const note = () => document.getElementById(field()!.getAttribute('aria-describedby') ?? '')?.textContent;
    expect([chosen(), field()]).toEqual(['Quiet', null]);
    pick('Accent');
    expect([chosen(), kept().menu, field()]).toEqual(['Accent', 'accent', null]);
    // The pictures of the ready themes have it too: five of them, and nothing else in that card has a second theme.
    const inside = document.querySelectorAll('[aria-labelledby="themes"] [data-theme] [data-theme="dark"]');
    expect(inside).toHaveLength(readyThemes.length);

    // It starts with a colour that does not have to move.
    pick('Custom');
    expect([chosen(), kept().menu, field()!.value, note()]).toEqual(['Custom', '#14213a', '#14213a', undefined]);
    write('#1b2a4');
    expect([kept().menu, note(), field()!.getAttribute('aria-invalid')]).toEqual([
        '#14213a',
        'Write it like #1a2b3c.',
        'true',
    ]);
    // Another choice forgets what was typed wrongly, and Custom comes back with the last colour that was one.
    pick('Quiet');
    expect(kept()).not.toHaveProperty('menu');
    pick('Custom');
    expect([kept().menu, note()]).toEqual(['#14213a', undefined]);
    write('#1B2A4A');
    expect(kept().menu).toBe('#1b2a4a');
    expect(note()).toMatch(/^Made darker, so that all words can be read: #[0-9a-f]{6}$/);
    pick('Accent');
    pick('Custom');
    expect(kept().menu).toBe('#1b2a4a');
    press('Make your own');
    expect(themeText(kept().dark.theme)).toContain('menu = "#1b2a4a"');
});

it('takes the word about a wrong menu colour away when Undo brings another colour', () => {
    const custom = [...document.querySelectorAll<HTMLButtonElement>('[aria-labelledby="menu-colour"] button')].at(-1)!;
    act(() => custom.click());
    const field = () => document.querySelector<HTMLInputElement>('input[aria-label="Menu colour"]')!;
    const write = (value: string) => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(field(), value);
        act(() => void field().dispatchEvent(new Event('input', { bubbles: true })));
    };
    write('#0f1b34');
    write('#0f1b3');
    expect(document.getElementById('menu-note')?.textContent).toBe('Write it like #1a2b3c.');
    press('Undo');
    expect([field().value, field().getAttribute('aria-invalid')]).toEqual(['#14213a', null]);
    expect(document.getElementById('menu-note')).toBeNull();
});

it('says light or dark to whoever cannot see the picture', () => {
    show(['Kopi']);
    expect(tiles()).toEqual(['Kopi, dark']);
});

it('says how the theme stands in the account, and nothing to a guest', () => {
    expect(text()).not.toContain('Same on all your devices');
    act(() => meetAccount({ user: 1, at: 0, look: null }));
    const same = () => [...document.querySelectorAll<HTMLElement>('[role="switch"]')].at(-1)!;
    expect(text()).toContain('A new browser has your theme as soon as you sign in.');
    act(() => same().click());
    expect(text()).toContain('This browser keeps its own theme.');
    // Somebody else signed in, in another tab.
    localStorage.setItem('sokmo:account', JSON.stringify({ owner: 2, people: { 2: { at: 60 } } }));
    press('Paper');
    expect(text()).not.toContain('Same on all your devices');
    act(() => leaveAccount());
});

it('says when the account did not get the theme', async () => {
    const request = vi.fn().mockRejectedValue(new Error('offline'));
    vi.spyOn(http, 'getClient').mockReturnValue({ request });
    act(() => meetAccount({ user: 1, at: 0, look: null }));
    vi.spyOn(router, 'reload').mockImplementation((options) => {
        options!.onSuccess!({} as never);
        options!.onFinish!(options as never);
    });
    press('Paper');
    await act(async () => followAccount(false));
    await act(async () => followAccount(true));
    expect(request).toHaveBeenCalledTimes(1);
    expect(text()).toContain('Not saved in your account yet. Sokmo tries again with the next page.');
    act(() => leaveAccount());
});

it('is on again only after the server said what the account has now', () => {
    let end = () => {};
    vi.spyOn(router, 'reload').mockImplementation((options) => {
        end = () => options!.onFinish!(options as never);
    });
    act(() => meetAccount({ user: 1, at: 0, look: null }));
    const same = () => [...document.querySelectorAll<HTMLButtonElement>('[role="switch"]')].at(-1)!;
    act(() => same().click());
    act(() => same().click());
    // It moves at once, and cannot be pressed twice.
    expect([same().getAttribute('aria-checked'), same().disabled]).toEqual(['true', true]);
    act(() => leaveAccount());
    act(() => end());
    expect(text()).not.toContain('Same on all your devices');
});

it('asks which theme it is when this browser and the account had one, and Undo goes back', () => {
    press('Paper');
    act(() => meetAccount({ user: 1, at: 90, look: lookState({ mode: 'dark', dark: { id: 'harbour' } }) }));
    expect(text()).toContain('Which theme everywhere?');
    expect(text()).not.toContain('Same on all your devices');
    expect(pressed()).toEqual([expect.stringContaining('Paper')]);
    press('Use this: Harbour, your account');
    expect(text()).not.toContain('Which theme');
    expect(pressed()).toEqual([expect.stringContaining('Harbour')]);
    press('Undo');
    expect(pressed()).toEqual([expect.stringContaining('Paper')]);
    act(() => leaveAccount());
});

it('asks about the theme that is saved here, not about a surprise, and the answer ends the surprise', () => {
    const paper = lookState({ mode: 'light', light: { id: 'paper' } });
    for (const [side, name, theme] of [
        ['browser', 'Harbour', 'dark'],
        ['account', 'Paper', 'light'],
    ]) {
        press('Harbour');
        act(() => meetAccount({ user: 1, at: 90, look: paper }));
        press('Surprise me');
        const use = [...document.querySelectorAll<HTMLElement>('button[aria-label^="Use this"]')].find((one) =>
            one.getAttribute('aria-label')!.includes(side),
        )!;
        expect(use.getAttribute('aria-label')).toContain(name);
        act(() => use.click());
        expect(document.querySelector('form[aria-label="Keep this theme"]')).toBeNull();
        expect(document.documentElement.dataset.theme).toBe(theme);
        act(() => leaveAccount());
        localStorage.removeItem('sokmo:account');
    }
});
