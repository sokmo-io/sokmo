// @vitest-environment happy-dom
import { act, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { chooseOwn, chooseTheme, onThemePressed, removeTheme, renameTheme } from '@/hooks/useTheme';
import { families } from '@/lib/surprise';
import { readyTheme, type OwnTheme, type ThemeChange } from '@/lib/theme';
import { MOST_THEMES } from '@/lib/themeFile';
import Appearance from '@/pages/Settings/Appearance';

vi.mock('@/layouts/SettingsLayout', () => ({ SettingsLayout: ({ children }: { children: ReactNode }) => children }));

let root: Root;
let sent: (ThemeChange[] | undefined)[] = [];
const store = () => localStorage.getItem('sokmo:look');
const page = () => document.documentElement.style.getPropertyValue('--s-canvas');
const form = () => document.querySelector<HTMLFormElement>('form[aria-label="Keep this theme"]');
const name = () => form()!.querySelector('input')!;
const inside = (label: string) => [...form()!.querySelectorAll('button')].find((one) => one.textContent === label)!;
const surprise = () => act(() => document.getElementById('surprise')!.click());
const show = (themes: OwnTheme[]) => act(() => root.render(<Appearance themes={themes} />));

/** The same themes in every run. */
let luck = 943;
beforeEach(() => {
    luck = 943;
    vi.spyOn(Math, 'random').mockImplementation(() => (luck = (luck * 48271) % 2147483647) / 2147483647);
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
    act(() => chooseTheme('harbour'));
    sent = [];
    onThemePressed(
        (_, list) => {
            sent.push(list);
            return true;
        },
        () => true,
    );
    show([]);
});
afterEach(() => {
    act(() => chooseTheme('raised'));
    act(() => root.unmount());
    onThemePressed(
        () => false,
        () => true,
    );
    document.body.replaceChildren();
    localStorage.clear();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
});

it('only shows a surprise, and goes back to the theme from before after many presses', () => {
    const [before, colour] = [store(), page()];
    const seen = new Set<string>();
    for (let press = 0; press < 6; press++) {
        surprise();
        seen.add(page());
    }
    expect(seen.size).toBe(6);
    expect(seen).not.toContain(colour);
    // Neither the browser nor the account knows of it, so it is gone when the page loads again.
    expect([store(), sent]).toEqual([before, []]);
    expect(document.querySelector('[role="status"].sr-only')?.textContent).toMatch(/theme\. It is not kept yet\.$/);
    act(() => inside('Undo').click());
    expect([page(), store(), form(), sent]).toEqual([colour, before, null, []]);
    expect(document.activeElement?.id).toBe('surprise');
});

it('keeps it as an own theme with the name that was written', () => {
    surprise();
    const colour = page();
    const input = name();
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, 'My find');
    act(() => void input.dispatchEvent(new Event('input', { bubbles: true })));
    act(() => inside('Keep').click());
    expect(form()).toBeNull();
    expect(page()).toBe(colour);
    expect(sent).toHaveLength(1);
    expect(sent[0]).toEqual([
        { key: expect.any(String), add: true, theme: expect.objectContaining({ name: 'My find' }) },
    ]);
    expect(sent[0]![0].key).not.toBe('trial');
    expect(store()).toContain('My find');
    expect(document.activeElement?.textContent).toContain('My find');
});

it('changes a surprise without keeping it, and ends it when another theme is chosen', () => {
    const before = store();
    surprise();
    const corners = [...document.querySelectorAll<HTMLButtonElement>('[aria-labelledby="corners"] button')];
    const other = corners.find((one) => one.getAttribute('aria-pressed') === 'false')!;
    act(() => other.click());
    expect(other.getAttribute('aria-pressed')).toBe('true');
    expect([store(), sent, form() !== null]).toEqual([before, [], true]);
    act(() => chooseTheme('light'));
    expect(form()).toBeNull();
    expect(document.documentElement.dataset.theme).toBe('light');
});

it('says what to do when there is no room for another theme', () => {
    const { id: _, ...ready } = readyTheme('paper');
    show(Array.from({ length: MOST_THEMES }, (_, at) => ({ ...ready, key: `k${at}`, name: `Theme ${at}` })));
    surprise();
    expect(form()!.textContent).toContain(`You have ${MOST_THEMES} themes. Remove one to keep this one.`);
    expect(inside('Keep').disabled).toBe(true);
    act(() => form()!.requestSubmit());
    expect([form() !== null, sent]).toEqual([true, []]);
});

it('has a name that none of the own themes has, and never the same one twice', () => {
    const { id: _, ...ready } = readyTheme('paper');
    surprise();
    const first = name().value;
    act(() => inside('Undo').click());
    // The same luck again gives the same family, and nearly all of its names are taken.
    const { names } = families.find((family) => family.names.includes(first))!;
    const taken = names.filter((one) => one !== first).slice(1);
    show(taken.map((one, at) => ({ ...ready, key: `k${at}`, name: one })));
    const seen = [first];
    for (let press = 0; press < 5; press++) {
        luck = 943;
        surprise();
        seen.push(name().value);
    }
    expect(new Set(seen).size).toBe(6);
    for (const one of seen) expect(taken).not.toContain(one);
});

it('comes into view after each press, gently, and at once with reduced motion', () => {
    const calls: unknown[] = [];
    vi.spyOn(HTMLElement.prototype, 'scrollIntoView').mockImplementation(function (this: HTMLElement, how) {
        if (this.getAttribute('aria-label') === 'Keep this theme') calls.push(how);
    });
    let calm = false;
    vi.stubGlobal('matchMedia', () => ({ matches: calm, addEventListener() {}, removeEventListener() {} }));
    delete document.documentElement.dataset.input;
    surprise();
    calm = true;
    surprise();
    expect(calls).toEqual([
        { block: 'nearest', behavior: 'smooth' },
        { block: 'nearest', behavior: 'auto' },
    ]);
    // Writing a name moves nothing.
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(name(), 'My find');
    act(() => void name().dispatchEvent(new Event('input', { bubbles: true })));
    expect(calls).toHaveLength(2);
});

/** A device that says what it wants: dark or light, and motion or none. Returns what tells that it changed. */
function device(says: { calm: boolean; light?: boolean }) {
    const hears = new Set<() => void>();
    vi.stubGlobal('matchMedia', (query: string) => ({
        matches: query.includes('reduced-motion') ? says.calm : !says.light,
        addEventListener: (_: string, listener: () => void) => hears.add(listener),
        removeEventListener: (_: string, listener: () => void) => hears.delete(listener),
    }));
    // The page listens to this one now.
    act(() => root.render(null));
    show([]);
    return () => act(() => hears.forEach((listener) => listener()));
}
const follow = () =>
    [...document.querySelectorAll<HTMLElement>('label, [role="switch"]')].find((one) =>
        `${one.textContent} ${one.ariaLabel}`.includes('Follow this device'),
    )!;

it('is for this half of the day when the theme follows the device', () => {
    device({ calm: true });
    act(() => follow().click());
    expect(JSON.parse(store()!).mode).toBe('system');
    for (let press = 0; press < 12; press++) {
        surprise();
        expect(document.documentElement.dataset.theme).toBe('dark');
    }
});

it('fades from one to the next, with the new one drawn at once, and not at all with reduced motion', async () => {
    const says = { calm: false };
    device(says);
    const drawn: (string | undefined)[] = [];
    const roll = vi.fn();
    document.querySelector<SVGSVGElement>('#surprise svg')!.animate = roll;
    delete document.documentElement.dataset.input;
    let ready = () => {};
    const fade = vi.fn((show: () => void) => {
        show();
        drawn.push(form()?.querySelector('input')?.value);
        return { ready: new Promise<void>((done) => (ready = done)), finished: Promise.resolve() };
    });
    vi.stubGlobal('document', Object.assign(document, { startViewTransition: fade }));
    surprise();
    expect(drawn).toEqual([name().value]);
    // The die waits until there is something to see.
    expect(roll).not.toHaveBeenCalled();
    await act(async () => ready());
    expect(roll).toHaveBeenCalledTimes(1);
    says.calm = true;
    surprise();
    expect(fade).toHaveBeenCalledTimes(1);
    Reflect.deleteProperty(document, 'startViewTransition');
});

const write = (value: string) => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(name(), value);
    act(() => void name().dispatchEvent(new Event('input', { bubbles: true })));
};

it('has the Undo of the page too, also for somebody who never changed a theme', () => {
    const undo = () =>
        [...document.querySelectorAll('button')].find((one) => one.textContent === 'Undo' && !form()?.contains(one));
    const idle = () => undo()!.getAttribute('aria-disabled') === 'true';
    for (let step = 0; step < 60 && !idle(); step++) act(() => undo()!.click());
    expect(idle()).toBe(true);
    const colour = page();
    surprise();
    expect(idle()).toBe(false);
    act(() => undo()!.click());
    expect([form(), page()]).toEqual([null, colour]);
});

it('rolls the die and marks its button for as long as the theme shows', () => {
    device({ calm: false });
    delete document.documentElement.dataset.input;
    const button = document.getElementById('surprise')!;
    const roll = vi.fn();
    button.querySelector('svg')!.animate = roll;
    surprise();
    expect(roll).toHaveBeenCalledTimes(1);
    expect(button.className).toContain('bg-accent-muted');
    act(() => inside('Undo').click());
    expect(button.className).not.toContain('bg-accent-muted');
});

it('is no theme of the list yet, and has one name to write', () => {
    const { id: _, ...ready } = readyTheme('paper');
    show([{ ...ready, key: 'k', name: 'Evening' }]);
    surprise();
    const list = document.querySelector('[aria-labelledby="mine"]')!;
    expect(list.textContent).toContain('Evening');
    expect(list.textContent).not.toContain(name().value);
    const labels = [...document.querySelectorAll('label')].filter((one) => one.textContent === 'Name');
    expect(labels).toHaveLength(1);
});

it('keeps the name that was written when a colour changes, and refuses one that is taken', () => {
    const { id: _, ...ready } = readyTheme('paper');
    show([{ ...ready, key: 'k', name: 'Evening' }]);
    surprise();
    write('My find');
    act(() => document.querySelector<HTMLElement>('[aria-labelledby="corners"] [aria-pressed="false"]')!.click());
    expect(name().value).toBe('My find');
    write('evening');
    expect(form()!.textContent).toContain('You have another theme with this name.');
    expect(inside('Keep').disabled).toBe(true);
    act(() => form()!.requestSubmit());
    expect([form() !== null, sent]).toEqual([true, []]);
});

const own = (key: string, name: string, id: 'paper' | 'harbour' = 'harbour'): OwnTheme => {
    const { id: _, ...ready } = readyTheme(id);
    return { ...ready, key, name };
};

it('brings a removed theme back and stays, when that is undone while a surprise shows', () => {
    surprise();
    const colour = page();
    let back = () => {};
    act(() => void (back = removeTheme(own('k', 'Kopi'))));
    act(() => back());
    expect(sent.at(-1)).toEqual([{ key: 'k', theme: expect.objectContaining({ name: 'Kopi' }) }]);
    expect([page(), form() !== null]).toEqual([colour, true]);
});

it('stays what shows, with its form, when the device goes from dark to light', () => {
    const says = { calm: true, light: false };
    const changed = device(says);
    act(() => follow().click());
    surprise();
    const colour = page();
    says.light = true;
    changed();
    expect([page(), document.documentElement.dataset.theme, form() !== null]).toEqual([colour, 'dark', true]);
    act(() => document.querySelector<HTMLElement>('[aria-labelledby="corners"] [aria-pressed="false"]')!.click());
    expect(page()).toBe(colour);
    act(() => inside('Undo').click());
    expect(document.documentElement.dataset.theme).toBe('light');
    // The next one is for the light.
    surprise();
    expect([document.documentElement.dataset.theme, JSON.parse(store()!).mode]).toEqual(['light', 'system']);
});

it('has the other half of the day as it is now, also after a rename and a removal', () => {
    device({ calm: true });
    act(() => follow().click());
    const sand = own('s', 'Sand', 'paper');
    act(() => chooseOwn(sand));
    surprise();
    const says = () => document.body.textContent;
    expect(says()).toContain('Sand by day');
    act(() => renameTheme(sand, 'Dune'));
    expect(says()).toContain('Dune by day');
    act(() => void removeTheme({ ...sand, name: 'Dune' }));
    expect(says()).not.toContain('Dune by day');
    expect(form()).not.toBeNull();
});

it('still has the name that was written when somebody comes back from another page', () => {
    surprise();
    write('Evening');
    act(() => root.render(null));
    show([]);
    expect(name().value).toBe('Evening');
    surprise();
    expect(name().value).not.toBe('Evening');
});

it('says how many have to go when the list is longer than the account takes', () => {
    show(Array.from({ length: MOST_THEMES + 1 }, (_, at) => own(`k${at}`, `Theme ${at}`)));
    surprise();
    expect(form()!.textContent).toContain(`You have ${MOST_THEMES + 1} themes. Remove 2 to keep this one.`);
});

it('goes on at the kept theme, also when one for the other half of the day is chosen too', () => {
    device({ calm: true });
    act(() => follow().click());
    show([own('s', 'Sand', 'paper')]);
    act(() => chooseOwn(own('s', 'Sand', 'paper')));
    surprise();
    write('Evening');
    act(() => inside('Keep').click());
    expect(document.activeElement?.textContent).toContain('Evening');
});

it('is what Make your own starts from while it shows', () => {
    surprise();
    const colour = page();
    const make = [...document.querySelectorAll('button')].find((one) => one.textContent === 'Make your own')!;
    act(() => make.click());
    expect([page(), form()]).toEqual([colour, null]);
});
