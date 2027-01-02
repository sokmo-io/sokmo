// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { siteDetail } from '@/lib/siteTesting';
import type { PhpExtension, PhpExtensions } from '@/types/models';

import { Extensions } from './Extensions';

const put = vi.hoisted(() => vi.fn());
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    router: { put },
    Link: 'a',
    usePage: () => ({ url: window.location.pathname + window.location.search, props: {} }),
}));

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    put.mockReset();
    window.history.replaceState(null, '', '/sites/shop/php');
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});

const site = siteDetail({ release_id: 7, runtime: 'php' });
const one = (id: string, more: Partial<PhpExtension> = {}): PhpExtension => ({
    id,
    called: id,
    modules: [id],
    name: id.toUpperCase(),
    about: `What ${id} is for.`,
    note: '',
    group: 'data',
    kind: 'optional',
    needs: [],
    on: false,
    everywhere: false,
    available: true,
    failing: false,
    needed_by: [],
    needed_more: 0,
    others: 0,
    ...more,
});
const app = { sha: 'a1b2c3d', live: true, packages: true, missing: [] };
const list = [
    one('xml', { kind: 'needed', on: true }),
    one('imagick'),
    one('gmp', { on: true, needed_by: ['web-token/jwt-library'] }),
    one('soap', { on: true }),
    one('snmp', { available: false }),
    one('xdebug', { kind: 'temporary', note: 'Pages take longer.' }),
];
const show = (
    more: Partial<PhpExtensions> = {},
    locked = false,
    changing?: Parameters<typeof Extensions>[0]['changing'],
) =>
    act(() =>
        root.render(
            <Extensions
                site={site}
                version="8.4"
                all={{ list, built_in: ['pcntl'], app, ...more }}
                neighbours={19}
                changing={changing}
                locked={locked}
            />,
        ),
    );
const text = () => (document.body.textContent ?? '').replaceAll('\u00A0', ' ');
const button = (name: string) =>
    [...document.querySelectorAll('button')].find((each) =>
        (each.getAttribute('aria-label') ?? each.textContent ?? '').startsWith(name),
    );
const press = (name: string) => act(() => button(name)!.click());
const primary = () => document.querySelector<HTMLButtonElement>('.action-bar button:last-child')!;
const needs = { ...app, missing: [{ id: 'imagick', name: 'imagick', by: 'acme/images' }] };

it('says in one sentence how the site stands, and never more than it knows', () => {
    show();
    expect(text()).toContain('ExtensionsThis app has everything it needs');
    expect(text()).toContain('On · for web-token/jwt-library');
    show({ app: null });
    expect(text()).toContain('Sokmo knows what this app needs after its next deploy');
    show({ app: { ...app, packages: false } });
    expect(text()).toContain('This app has everything composer.json asks for');
    show({ app: { ...app, missing: [{ id: null, name: 'acme', by: null }] } });
    expect(text()).toContain('This app needs acme, which Sokmo does not offer');
    show({ app: { ...needs, live: false } });
    expect(text()).toContain('Release a1b2c3d needs imagick');
    expect(document.querySelector('a[href="https://github.com/acme/shop/commit/a1b2c3d"]')).not.toBeNull();
    show({ list: list.map((row) => (row.id === 'soap' ? { ...row, failing: true } : row)) });
    expect(text()).toContain('PHP does not load soap');
});

it('adds what the app needs with one button', () => {
    show({ app: needs });
    expect(text()).toContain('acme/images needs it.');
    press('Add imagick');
    expect(text()).toContain('Add imagick to shop?');
    expect(text()).toContain('A copy, until /up answers');
    expect(text()).toContain('The 19 other sites on this server are not touched.');
    act(() => primary().click());
    expect(put.mock.calls[0]!.slice(0, 2)).toEqual(['/sites/shop/php-extensions', { add: ['imagick'] }]);
    act(() => void put.mock.calls[0]![2].onError({ extensions: 'web-1 is busy with a backup.' }));
    expect(text()).toContain('web-1 is busy with a backup.');
});

it('opens the question when the page of the site links to it', () => {
    window.history.replaceState(null, '', '/sites/shop/php?add=imagick');
    show({ app: needs });
    expect(text()).toContain('Add imagick to shop?');
    press('Cancel');
    expect(window.location.search).toBe('');
});

it('keeps the refusal when the page locks before the linked Add request returns its error', () => {
    window.history.replaceState(null, '', '/sites/shop/php?add=imagick');
    show({ app: needs });
    act(() => primary().click());
    const visit = put.mock.calls[0]![2];
    const refusal = 'Another change is running. Try again when it finishes.';
    act(() => void visit.onStart());
    show({ app: needs }, true);
    expect(document.querySelector('dialog[open]')).not.toBeNull();
    act(() => void visit.onError({ extensions: refusal }));
    act(() => void visit.onFinish());
    expect(document.querySelector('dialog[open] [role=alert]')?.textContent).toBe(refusal);
    expect(primary().disabled).toBe(true);
    press('Cancel');
    expect(document.querySelector('dialog[open]')).toBeNull();
    expect(window.location.search).toBe('');
});

it('drops a linked request when the extension is already on by the next refresh', () => {
    window.history.replaceState(null, '', '/sites/shop/php?add=imagick');
    show({ app: needs });
    expect(text()).toContain('Add imagick to shop?');
    show({ list: list.map((one) => (one.id === 'imagick' ? { ...one, on: true } : one)) });
    expect(document.querySelector('dialog[open]')).toBeNull();
    expect(window.location.search).toBe('');
    expect(put).not.toHaveBeenCalled();
});

it('keeps an extension that a package needs', () => {
    show();
    press('Remove gmp');
    expect(text()).toContain('web-token/jwt-library needs it.');
    expect(primary().disabled).toBe(true);
    press('Cancel');
    press('Remove soap');
    expect(text()).toContain('A copy without it, until /up answers');
    act(() => primary().click());
    expect(put.mock.calls[0]![1]).toEqual({ remove: ['soap'] });
});

it('asks for how long Xdebug stays on', () => {
    show();
    press('Find an extension');
    press('Add xdebug');
    expect(text()).toContain('Turns off by itself');
    press('5 min');
    act(() => primary().click());
    expect(put.mock.calls[0]![1]).toEqual({ add: ['xdebug'], minutes: 5 });
});

it('offers nothing that cannot happen', () => {
    show();
    press('Find an extension');
    expect(text()).toContain('Not there for PHP 8.4');
    expect(button('Add snmp')).toBeUndefined();
    expect(button('Remove xml')).toBeUndefined();
    act(() => root.unmount());
    root = createRoot(document.body.appendChild(document.createElement('div')));
    show({ app: needs }, true);
    press('Find an extension');
    expect(button('Add')).toBeUndefined();
    expect(button('Remove')).toBeUndefined();
});

it('goes back to the list when nobody adds anything', () => {
    show();
    press('Find an extension');
    const type = (value: string) =>
        act(() => {
            const field = document.querySelector<HTMLInputElement>('input[type=search]')!;
            Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(field, value);
            field.dispatchEvent(new Event('input', { bubbles: true }));
        });
    type('imagick');
    expect(button('Add xdebug')).toBeUndefined();
    press('Add imagick');
    press('Cancel');
    expect(document.querySelector<HTMLInputElement>('input[type=search]')!.value).toBe('imagick');
    type('sqlsrv');
    expect(text()).toContain('a licence of its own');
    type('xml');
    expect(text()).toContain('Laravel or Sokmo needs them');
    expect(button('Remove xml')).toBeUndefined();
});

const broken = (id: string) => list.map((row) => (row.id === id ? { ...row, failing: true } : row));

it('tries one that PHP does not load again with one press', () => {
    show({ list: broken('gmp') });
    expect(text()).toContain('PHP does not load gmp');
    expect(text()).toContain('install its newest package and test it beside the running site');
    expect(button('Remove gmp')).toBeDefined();
    press('Try gmp again');
    expect(put.mock.calls[0]!.slice(0, 2)).toEqual(['/sites/shop/php-extensions', { again: ['gmp'] }]);
    act(() => void put.mock.calls[0]![2].onStart());
    expect(button('Remove gmp')!.disabled).toBe(true);
    act(() => {
        put.mock.calls[0]![2].onError({ extensions: 'web-1 is busy with a backup.' });
        put.mock.calls[0]![2].onFinish();
    });
    expect(document.querySelector('[role=alert]')!.textContent).toBe('web-1 is busy with a backup.');
    press('Find an extension');
    expect(text()).toContain('Press to try again.');
    act(() => document.querySelector<HTMLButtonElement>('dialog [aria-label="Try gmp again"]')!.click());
    expect(put.mock.calls[1]![1]).toEqual({ again: ['gmp'] });
    show({ list: broken('gmp') }, true);
    expect(button('Try gmp again')).toBeUndefined();
    expect(text()).not.toContain('Trying again…');
    show({ list: broken('gmp') }, true, { again: ['gmp'], added: [], removed: [] });
    expect(text()).toContain('Sokmo installs its newest package now');
    expect(text()).toContain('Trying again…');
    show({ app: needs }, true, { added: ['imagick'], removed: [] });
    expect(text()).toContain('Adding…');
});

it('gives Xdebug more time, but never less', () => {
    const on = list.map((row) => (row.id === 'xdebug' ? { ...row, on: true } : row));
    const until = (minutes: number) => new Date(Date.now() + minutes * 60_000).toISOString();
    show({ list: on, until: until(45) });
    press('Keep xdebug on for longer');
    expect(text()).toContain('Keep XDEBUG on for longer?');
    expect(button('30 min')).toBeUndefined();
    press('4 hours');
    act(() => primary().click());
    expect(put.mock.calls[0]!.slice(0, 2)).toEqual(['/sites/shop/php-extensions', { minutes: 240 }]);
    act(() => void put.mock.calls[0]![2].onSuccess());
    expect(text()).not.toContain('Keep XDEBUG on for longer?');
    show({ list: on, until: until(1440) });
    expect(button('Keep xdebug on for longer')).toBeUndefined();
});

it('links to the other sites of the server that have it, only when there are some', () => {
    show({
        list: [
            one('imagick', { on: true, others: 4 }),
            one('gmp', { on: true, others: 1 }),
            one('soap', { on: true, others: 0 }),
        ],
    });
    const links = [...document.querySelectorAll('a')].filter((link) => link.textContent!.startsWith('Used by'));
    expect(links.map((link) => link.textContent!.replaceAll('\u00A0', ' '))).toEqual([
        'Used by 4 other sites on this server',
        'Used by 1 other site on this server',
    ]);
    expect(links[0]!.getAttribute('href')).toBe('/sites?extension=imagick&server=web-1');
});

/** Exits that go on until the test is over. */
function slowExits() {
    HTMLElement.prototype.getAnimations = () => [{ finished: new Promise<void>(() => {}) } as unknown as Animation];
    return () => Reflect.deleteProperty(HTMLElement.prototype, 'getAnimations');
}
const leaving = () => document.querySelector('dialog[data-closing]');
const question = () => document.querySelector('dialog[open] h2')?.textContent;

it('keeps the question while it leaves, and starts without the old error for the next one', () => {
    const stop = slowExits();
    show({ app: needs });
    press('Add imagick');
    act(() => primary().click());
    const first = put.mock.calls[0]![2];
    act(() => void first.onError({ extensions: 'web-1 is busy with a backup.' }));
    press('Cancel');
    expect(leaving()?.querySelector('h2')?.textContent).toBe('Add imagick to shop?');
    expect(leaving()?.textContent).toContain('web-1 is busy with a backup.');

    press('Remove soap');
    expect(question()).toBe('Remove soap from shop?');
    expect(text()).not.toContain('web-1 is busy with a backup.');
    // The first request answers late.
    act(() => void first.onSuccess());
    expect(question()).toBe('Remove soap from shop?');
    stop();
});

it('does not turn its words into those of the new page before it closes', () => {
    const stop = slowExits();
    show({ app: needs });
    press('Add imagick');
    act(() => primary().click());
    const visit = put.mock.calls[0]![2];
    act(() => void visit.onStart());
    const words = document.querySelector('dialog[open]')!.textContent;
    show({ list: list.map((row) => (row.id === 'imagick' ? { ...row, on: true } : row)) });
    act(() => {
        visit.onSuccess();
        visit.onFinish();
    });
    expect(document.querySelector('dialog[open]')).toBeNull();
    expect(leaving()?.textContent).toBe(words);
    stop();
});

it('gives focus back to the button of the list after a question from it', () => {
    show();
    const find = button('Find an extension')!;
    act(() => {
        find.focus();
        find.click();
    });
    press('Add imagick');
    press('Cancel');
    act(() => document.querySelector<HTMLInputElement>('input[type=search]')!.focus());
    press('Close');
    expect(document.querySelector('dialog[open]')).toBeNull();
    expect(document.activeElement).toBe(find);
});
