// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import type { PhpExtension, PhpExtensions, SiteDetail } from '@/types/models';

import { Extensions } from './Extensions';

const put = vi.hoisted(() => vi.fn());
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    router: { put },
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

const site = { id: 'shop', name: 'shop', server_name: 'web-1', health_path: '/up', release_id: 7 } as SiteDetail;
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
const show = (more: Partial<PhpExtensions> = {}, locked = false) =>
    act(() =>
        root.render(
            <Extensions
                site={site}
                version="8.4"
                all={{ list, built_in: ['pcntl'], app, ...more }}
                neighbours={19}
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
