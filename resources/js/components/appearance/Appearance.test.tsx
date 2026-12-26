// @vitest-environment happy-dom
import { http, router } from '@inertiajs/react';
import { act, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { followAccount, leaveAccount, meetAccount } from '@/hooks/useAccountTheme';
import { lookState } from '@/hooks/useTheme';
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
    [...document.querySelectorAll('[aria-labelledby="themes"] [aria-pressed="true"]')].map((one) => one.textContent);

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
    act(() => root.render(<Appearance />));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    localStorage.clear();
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
])('shows the text of the theme, selected, when the browser %s', async (_, clipboard) => {
    vi.stubGlobal('navigator', Object.create(navigator, { clipboard: { value: clipboard } }));
    press('Raised');
    await act(async () => button('Copy this theme as text').click());
    const field = document.querySelector('textarea')!;
    expect(field.readOnly).toBe(true);
    expect(field.value).toContain('name = "Raised"');
    expect(field.value).toContain('style = "raised"');
    expect(field.value.slice(field.selectionStart, field.selectionEnd)).toBe(field.value);
    press('Close');
    expect(document.querySelector('textarea')).toBeNull();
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

it('names a wrong line of a pasted theme and takes it only when it is right', () => {
    press('Paste');
    const theme = (card: string) =>
        `name = "Plum"\nglow = "9px"\n[colors]\nbackground = "#15101f"\ncard = "${card}"\naccent = "#c58af9"`;
    type('Theme', theme('url(https://example.com/x)'));
    expect(text()).toContain('Line 5: “url(https://example.com/…” is not a colour.');
    expect(text()).toContain('Line 2: Sokmo does not know “glow”. It is left out.');
    expect(button('Use this theme').disabled).toBe(true);
    // Whoever comes back to the field hears it too.
    const field = document.querySelector('textarea')!;
    expect(field.getAttribute('aria-invalid')).toBe('true');
    expect(document.getElementById(field.getAttribute('aria-describedby')!)?.textContent).toContain('is not a colour.');
    type('Theme', theme('#231a33'));
    expect(field.getAttribute('aria-invalid')).toBeNull();
    expect(button('Use this theme').disabled).toBe(false);
    press('Use this theme');
    expect(pressed()).toEqual([expect.stringContaining('Plum')]);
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
