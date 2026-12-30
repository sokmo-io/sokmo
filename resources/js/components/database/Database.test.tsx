// @vitest-environment happy-dom
import { HttpResponseError } from '@inertiajs/core';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { DatabasePanel } from '@/pages/Sites/Database';
import { siteDetail } from '@/lib/siteTesting';
import type { SshAccess } from '@/types/pages';

import { IDLE_MS } from './AppLogin';

const mock = vi.hoisted(() => ({ request: vi.fn(), notify: vi.fn() }));
vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    router: { reload: vi.fn(), on: () => () => {} },
    usePage: () => ({ props: {} }),
    http: { getClient: () => ({ request: mock.request }) },
}));
vi.mock('@/components/Toast', () => ({ notify: mock.notify }));

const login = {
    host: '127.0.0.1',
    port: 5433,
    database: 'shop_2',
    user: 'shop_2',
    password: 'made-up-word',
    url: 'postgres://shop_2:made-up-word@127.0.0.1:5433/shop_2',
    tunnel: true,
};
const site = siteDetail({ runtime: 'php', server_name: 'app-1' });
const facts = {
    version: 18,
    connections: 2,
    bytes: 1000,
    tables: 7,
    largest: [
        { name: 'public.orders', bytes: 800 },
        { name: 'audit.events', bytes: 200 },
    ],
};
const access = { database_tunnel: 'ssh -N -L 5433:127.0.0.1:5432 shop@192.0.2.1' } as SshAccess;
const text = () => document.body.textContent ?? '';
const button = (label: string) =>
    [...document.querySelectorAll('button')].find((one) => one.textContent?.startsWith(label))!;
const press = (label: string) => act(async () => button(label).click());

let root: Root;
const show = (more: Partial<Parameters<typeof DatabasePanel>[0]> = {}) =>
    act(() =>
        root.render(
            <DatabasePanel
                site={site}
                database={{ name: 'shop_2', role: 'shop_2', facts }}
                disk={[40_000, 100_000]}
                access={access}
                canManage
                {...more}
            />,
        ),
    );

beforeEach(() => {
    vi.useFakeTimers();
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    mock.request.mockReset().mockResolvedValue({ data: JSON.stringify(login) });
    mock.notify.mockReset();
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.restoreAllMocks();
    vi.useRealTimers();
    vi.unstubAllGlobals();
});

it('names the app, its user and its database, and holds no password', () => {
    show();
    const names = [...document.querySelectorAll('dt')].map((name) => name.textContent);
    expect(names.slice(0, 4)).toEqual(['App', 'Database', 'User', 'Password']);
    expect(text()).toContain('There is nothing for you to copy');
    expect(text()).toContain('2 of 31');
    // The tables of the usual schema go without its name.
    expect(text()).toContain('orders');
    expect(text()).not.toContain('public.orders');
    expect(text()).toContain('audit.events');
    expect(text()).not.toContain(login.password);
    expect(mock.request).not.toHaveBeenCalled();
});

it('says when the database is not in UTF-8, and nothing when it is', () => {
    show();
    expect(text()).not.toContain('UTF-8');
    const database = { name: 'shop_2', role: 'shop_2' };
    show({ database: { ...database, new_in_utf8: true, facts: { ...facts, encoding: 'SQL_ASCII' } } });
    expect(text()).toContain('This database is not in UTF-8');
    expect(text()).toContain('does not check the text');
    expect(text()).toContain('A new database on this server is in UTF-8.');
    show({ database: { ...database, facts: { ...facts, encoding: 'LATIN1' } } });
    expect(text()).toContain('It is in LATIN1: a letter that this encoding does not have');
    expect(text()).not.toContain('A new database on this server is in UTF-8.');
    expect(text()).toContain('sokmo-agent 0.17.0');
});

it('shows the login until its reader is away for five minutes', async () => {
    show();
    await press('Show password');
    expect(mock.request.mock.calls[0][0]).toMatchObject({
        url: '/sites/shop/database/login',
        data: { purpose: 'show' },
    });
    expect(text()).toContain(login.password);
    // Somebody who moves the mouse is still there.
    await act(async () => vi.advanceTimersByTime(IDLE_MS - 10_000));
    act(() => void window.dispatchEvent(new Event('pointermove')));
    await act(async () => vi.advanceTimersByTime(IDLE_MS - 10_000));
    expect(text()).toContain(login.password);
    await act(async () => vi.advanceTimersByTime(20_000));
    expect(document.querySelector('dialog[open]')).toBeNull();
});

it('hides the login when the page is left', async () => {
    show();
    await press('Show password');
    act(() => void window.dispatchEvent(new Event('pagehide')));
    expect(document.querySelector('dialog[open]')).toBeNull();
});

it('copies the whole login without showing it', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal('ClipboardItem', undefined);
    vi.spyOn(navigator, 'clipboard', 'get').mockReturnValue({ writeText } as never);
    show();
    await press('Copy connection');
    expect(mock.request.mock.calls[0][0].data).toEqual({ purpose: 'copy' });
    expect(writeText).toHaveBeenCalledWith(login.url);
    expect(text()).toContain('Copied');
    expect(text()).not.toContain(login.password);
});

it('does not ask for the login when the browser has no clipboard', async () => {
    vi.spyOn(navigator, 'clipboard', 'get').mockReturnValue(undefined as never);
    show();
    await press('Copy connection');
    expect(mock.request).not.toHaveBeenCalled();
    expect(mock.notify).toHaveBeenCalledWith('error', expect.stringContaining('blocked the clipboard'));
});

it('says why there is no login to show', async () => {
    const answer = (status: number) =>
        new HttpResponseError('No', { status, data: '', headers: {} } as never, '/sites/shop/database/login');
    show();
    mock.request.mockRejectedValueOnce(answer(404));
    await press('Show password');
    expect(mock.notify).toHaveBeenLastCalledWith('error', 'Sokmo has no database login for this site yet.');
    mock.request.mockRejectedValueOnce(answer(429));
    await press('Show password');
    expect(mock.notify).toHaveBeenLastCalledWith('error', 'Too many tries. Wait a minute.');
});

it('has no buttons for people who may not see the password', () => {
    show({ canManage: false });
    expect(button('Show password')).toBeUndefined();
    expect(button('Copy connection')).toBeUndefined();
    expect(text()).toContain('Owners and admins can see it');
    // It can be in DATABASE_URL, DB_URL or DB_PASSWORD.
    expect(text()).toContain('The password is in the site’s environment.');
    expect(text()).not.toContain('DATABASE_URL');
});

it('says what is missing: a key, the numbers, the tables, the disk', () => {
    show({ access: undefined });
    expect(text()).toContain('SSH access in Settings');
    expect(button('Copy connection')).toBeUndefined();
    show({ database: null });
    expect(text()).toContain('Sokmo cannot read the database now');
    expect(text()).not.toContain('Largest tables');
    show({ database: 'locked' });
    expect(text()).toContain('A table is in use, for example by a migration. Try again in a minute.');
    expect(text()).not.toContain('Check site setup');
    show({ database: { name: 'shop_2', role: 'shop_2', facts: { ...facts, tables: 0, largest: [] } }, disk: null });
    expect(text()).toContain('No tables yet');
    expect(text()).not.toContain('Everything else');
});

it('a site with MySQL shows the whole version and can get a new password, but no logins for people', () => {
    show({
        site: { ...site, database_kind: 'mysql' },
        database: { name: 'shop_2', role: 'shop_2', facts: { ...facts, version: 9, release: '9.7' } },
    });
    expect(text()).toContain('MySQL 9.7 answers.');
    expect(button('New password')).toBeTruthy();
    expect(text()).toContain('Sokmo cannot make logins for people in MySQL yet.');
});

it('says why there is no tunnel when the app uses another address', () => {
    show({ access: { database_tunnel: null, database_elsewhere: true } as SshAccess });
    expect(text()).toContain('does not use the address of the database that Sokmo made, so there is no tunnel');
    expect(text()).not.toContain('you need a key');
    expect(document.querySelector('a[href="/sites/shop/environment"]')!.textContent).toBe(
        'Check the address in Environment',
    );

    show({ access: { database_tunnel: null, database_elsewhere: false } as SshAccess });
    expect(text()).toContain('you need a key on this site');
});

it('does not ask for a key while the server waits for the latest change', async () => {
    show({ access: { database_tunnel: null, database_elsewhere: false, database_waits: true } as SshAccess });
    expect(text()).toContain('The server does not have the latest change yet, so the tunnel is not ready.');
    expect(text()).toContain('Sokmo tries again within five minutes.');
    expect(text()).not.toContain('you need a key');
    await press('Show password');
    expect(text()).toContain('This works through an SSH tunnel. The server does not have the latest change yet');
    expect(text()).not.toContain('you have no site key');
});
