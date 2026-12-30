// @vitest-environment happy-dom
import { HttpCancelledError, HttpResponseError } from '@inertiajs/core';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { siteDetail } from '@/lib/siteTesting';
import type { DatabaseLogin } from '@/types/pages';

import { IDLE_MS } from './AppLogin';
import { Logins } from './Logins';

const mock = vi.hoisted(() => ({
    request: vi.fn(),
    reload: vi.fn(),
    remove: vi.fn(),
    check: vi.fn(),
    page: { props: {} as Record<string, unknown> },
    roomy: true,
}));
vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    router: { post: mock.check, reload: mock.reload, delete: mock.remove, on: () => () => {} },
    usePage: () => mock.page,
    http: { getClient: () => ({ request: mock.request }) },
}));
vi.mock('@/hooks/useWide', () => ({ useRoomy: () => mock.roomy, useWide: () => mock.roomy }));

const answer = {
    host: '127.0.0.1',
    port: 5433,
    database: 'shop',
    user: 'shop_monthly_report',
    password: 'made-up-word',
    url: 'postgres://shop_monthly_report:made-up-word@127.0.0.1:5433/shop',
    tunnel: true,
};
const report: DatabaseLogin = {
    id: 'a',
    label: 'Monthly report',
    username: 'shop_monthly_report',
    access: 'read',
    ready: true,
};
const alex: DatabaseLogin = { id: 'b', label: 'Alex', username: 'shop_alex', access: 'write', ready: true };
const tunnel = 'ssh -N -L 5433:127.0.0.1:5432 shop@192.0.2.1';

const text = () => document.body.textContent ?? '';
const open = () => document.querySelector('dialog[open]');
const buttons = (label: string, where: ParentNode = document) =>
    [...where.querySelectorAll('button')].filter((one) => one.textContent?.startsWith(label));
const press = (label: string, where?: ParentNode) => act(async () => buttons(label, where)[0].click());
const type = (value: string) =>
    act(() => {
        const field = open()!.querySelector<HTMLInputElement>('input:not([type=radio])')!;
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(field, value);
        field.dispatchEvent(new Event('input', { bubbles: true }));
    });
const send = () => act(async () => open()!.querySelector('form')!.requestSubmit());
const refuse = (status: number, errors = {}) =>
    mock.request.mockRejectedValueOnce(
        new HttpResponseError('No', { status, data: JSON.stringify({ errors }), headers: {} } as never, '/'),
    );

let root: Root;
const show = (logins: DatabaseLogin[], more: Partial<Parameters<typeof Logins>[0]> = {}) => {
    mock.page.props = { database_logins: { most: 5, logins } };
    act(() => root.render(<Logins siteId="shop" tunnel={tunnel} canManage {...more} />));
};

beforeEach(() => {
    vi.useFakeTimers();
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    mock.request.mockReset().mockResolvedValue({ data: JSON.stringify(answer) });
    mock.reload.mockReset();
    mock.remove.mockReset();
    mock.check.mockReset();
    mock.roomy = true;
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.useRealTimers();
    vi.unstubAllGlobals();
});

it('adds a login that can only read, and shows its password until it is saved', async () => {
    show([]);
    expect(text()).toContain('Only your app has a login');
    await press('Add login');
    expect(open()!.querySelector<HTMLInputElement>('input[value=read]')!.checked).toBe(true);
    expect(open()!.textContent).toContain('Suggested');
    await send();
    expect(text()).toContain('Enter a name.');
    expect(mock.request).not.toHaveBeenCalled();
    type(' Monthly report ');
    await send();
    expect(mock.request.mock.calls[0][0]).toMatchObject({
        method: 'post',
        url: '/sites/shop/database/logins',
        data: { label: 'Monthly report', access: 'read' },
    });
    expect(mock.reload).toHaveBeenCalledWith({ only: ['database_logins'] });
    expect(text()).toContain('Monthly report can read the database');
    expect(text()).toContain(answer.password);
    expect(text()).toContain(tunnel);
    expect(document.activeElement?.textContent).toContain('Copy the password now');

    // Escape and a click beside the window would lose the password.
    act(() => void open()!.dispatchEvent(new Event('cancel', { cancelable: true })));
    act(() => (open() as HTMLElement).click());
    expect(open()).not.toBeNull();
    await press('I saved it');
    expect(open()).toBeNull();
    await press('Add login');
    expect(open()!.textContent).not.toContain(answer.password);
    expect(open()!.querySelector<HTMLInputElement>('input:not([type=radio])')!.value).toBe('');
});

it('copies everything in one go', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    const clipboard = vi.spyOn(navigator, 'clipboard', 'get').mockReturnValue({ writeText } as never);
    show([]);
    await press('Add login');
    type('Monthly report');
    await send();
    await press('Copy all');
    const copied = writeText.mock.calls[0][0] as string;
    for (const part of ['Host: 127.0.0.1', 'Port: 5433', 'Password: made-up-word', `Tunnel: ${tunnel}`])
        expect(copied).toContain(part);
    clipboard.mockRestore();
});

it('closes the password when nobody is there, and when the page is left', async () => {
    show([report]);
    for (const leave of [
        () => vi.advanceTimersByTime(IDLE_MS + 5000),
        () => void window.dispatchEvent(new Event('pagehide')),
    ]) {
        await press('Add login');
        type('Jo');
        await send();
        expect(open()).not.toBeNull();
        await act(async () => leave());
        expect(open()).toBeNull();
    }
});

it('says what went wrong and keeps the form', async () => {
    show([report]);
    await press('Add login');
    type('Jo');
    for (const [status, errors, words] of [
        [422, { label: ['There is a login with this name already.'] }, 'with this name already'],
        [422, { login: ['web-1 needs sokmo-agent 0.15.0 or later for this.'] }, 'needs sokmo-agent 0.15.0'],
        [429, {}, 'Wait a minute'],
        [500, {}, 'Look at the list before you try again'],
    ] as const) {
        refuse(status, errors);
        await send();
        expect(open()!.textContent).toContain(words);
    }
    // Somebody who did not say who they are did nothing wrong.
    mock.request.mockRejectedValueOnce(new HttpCancelledError('/'));
    await send();
    expect(open()!.textContent).not.toContain('Look at the list');
    expect(open()!.querySelector<HTMLInputElement>('input:not([type=radio])')!.value).toBe('Jo');
});

it('removes a login after a question that shows what stays', async () => {
    show([report, alex]);
    expect(text()).toContain('Read only');
    expect(text()).toContain('Read and write');
    await press('Remove the login of Monthly report');
    expect(open()!.textContent).toContain('Remove the login of Monthly report?');
    expect(open()!.textContent).toContain('Your app and its own login');
    await press('Remove login', open()!);
    const [url, options] = mock.remove.mock.calls[0];
    expect(url).toBe('/sites/shop/database/logins/a');
    const message = 'The server did not say whether it removed the login. Try again.';
    act(() => void options.onError({ login: message }));
    expect(open()!.textContent).toContain(message);
    await press('Remove login', open()!);
    const [retry, again] = mock.remove.mock.calls[1];
    expect(retry).toBe(url);
    act(() => void again.onSuccess());
    expect(open()).toBeNull();
});

it.each([true, false])('does not assume an unconfirmed add failed (roomy %s)', async (roomy) => {
    mock.roomy = roomy;
    show([{ ...report, ready: false }], { canManage: false });
    if (!roomy) await press(report.label);
    expect(text()).toContain('The server did not confirm this login.');
    expect(text()).toContain('Ask an owner or admin to remove it and add it again.');
});

it('opens a sheet from a row on a phone', async () => {
    mock.roomy = false;
    show([report, { ...alex, ready: false }]);
    expect(text()).toContain('Read only · shop_monthly_report');
    expect(text()).toContain('Not finished');
    await press('Monthly report');
    await press('Remove login', open()!);
    expect(open()!.textContent).toContain('Remove the login of Monthly report?');
});

it('stops at the most a site can have', () => {
    show(['a', 'b', 'c', 'd', 'e'].map((id) => ({ ...report, id, label: id })));
    expect(buttons('Add login')).toHaveLength(0);
    expect(text()).toContain('A site can have 5 logins');
});

it('has nothing to press for people who may not change it, and is not there without a database', () => {
    show([report], { canManage: false });
    expect(text()).toContain('Monthly report');
    expect(buttons('')).toHaveLength(0);
    expect(text()).toContain('Owners and admins add and remove them.');
    show([], { canManage: false });
    expect(text()).toBe('');
    mock.page.props = { database_logins: null };
    act(() => root.render(<Logins siteId="shop" canManage />));
    expect(text()).toBe('');
});

it('holds its place while the rows are on their way', () => {
    mock.page.props = { database_logins: { most: 5, logins: null } };
    act(() => root.render(<Logins siteId="shop" canManage />));
    expect(text()).toBe('Logins for people and tools');
    expect(document.querySelectorAll('[data-skeleton]')).toHaveLength(1);
});

it('leads to Settings without a key for the tunnel', async () => {
    show([], { tunnel: null });
    await press('Add login');
    type('Jo');
    await send();
    expect(open()!.querySelector('a')!.getAttribute('href')).toBe('/sites/shop/settings');
});

it.each([
    ['gone', 'Gone', 'Remove it and add it again.'],
    ['unconfirmed', 'Not confirmed', 'did not confirm that this login still works.'],
] as const)('explains a %s login on desktop and phone without offering to copy it', async (problem, state, next) => {
    const login = { ...report, ready: false, problem };
    show([login]);
    expect(text()).toContain(state);
    expect(text()).toContain(next);
    expect(text()).not.toContain('Read only');
    expect(buttons('Remove the login')).toHaveLength(1);

    mock.roomy = false;
    show([login]);
    expect(text()).toContain(state);
    await press('Monthly report');
    expect(open()!.textContent).toContain(next);
    expect(open()!.querySelector('[aria-label="Copy user"]')).toBeNull();
    await press('Remove login', open()!);
    expect(open()!.textContent).toContain('Remove the login of Monthly report?');
    expect(mock.remove).not.toHaveBeenCalled();
});

it('stops offering a new login if a later setup reports it gone', async () => {
    show([]);
    await press('Add login');
    type(report.label);
    await send();
    expect(buttons('Copy all')).toHaveLength(1);
    show([{ ...report, ready: false, problem: 'gone' }]);
    expect(buttons('Copy all')).toHaveLength(0);
    expect(open()!.textContent).toContain('Remove it and add it again.');
    expect(open()!.textContent).not.toContain('can read the database');
});

const waiting = { ...report, ready: false, problem: 'unconfirmed' } as const;

it.each([true, false])('checks only the unconfirmed login (roomy %s)', async (roomy) => {
    mock.roomy = roomy;
    show([waiting, alex, { ...alex, id: 'c', ready: false, problem: 'gone' }]);
    if (!roomy) await press(report.label);
    expect(buttons('Check again')).toHaveLength(1);
    await press('Check again');
    expect(mock.check).toHaveBeenCalledWith(
        '/sites/shop/database/logins/a/check',
        {},
        expect.objectContaining({
            preserveScroll: true,
            onError: expect.any(Function),
        }),
    );
    expect(mock.remove).not.toHaveBeenCalled();
});

it.each([true, false])('waits for site setup, and can still take an access away (roomy %s)', async (roomy) => {
    mock.roomy = roomy;
    mock.page.props = { database_logins: { most: 5, needs_setup: true, logins: [waiting, { ...alex, ready: false }] } };
    act(() => root.render(<Logins siteId="shop" canManage />));
    expect(text()).toContain('Not finished');
    if (!roomy) await press(report.label);
    expect(text()).toContain('Run site setup again');
    expect(text()).toContain('Sokmo does not know yet whether it still works.');
    for (const name of ['Add login', 'Check again']) expect(buttons(name)).toHaveLength(0);
    await press(roomy ? 'Remove the login of Monthly report' : 'Remove login');
    expect(open()!.textContent).toContain('Remove the login of Monthly report?');
});

it.each([
    ['failed', true, 'Run site setup again.'],
    ['failed', false, 'Ask an owner or admin to run site setup again.'],
    ['running', true, 'Sokmo checks these logins at the end of the site setup.'],
] as const)('says who acts while setup is %s (may change it: %s)', (setup_status, canManage, words) => {
    mock.page.props = {
        site: siteDetail({ setup_status }),
        database_logins: { most: 5, needs_setup: true, logins: [waiting] },
    };
    act(() => root.render(<Logins siteId="shop" canManage={canManage} />));
    expect(text()).toContain(words);
    if (setup_status === 'running') expect(text()).not.toContain('Run site setup');
});

it.each([true, false])('directs readers to an owner or admin (roomy %s)', async (roomy) => {
    mock.roomy = roomy;
    show([waiting, { ...alex, ready: false, problem: 'gone' }, { ...report, id: 'c', ready: false }], {
        canManage: false,
    });
    if (!roomy) await press('Alex');
    expect(text()).not.toContain('Remove it and add it again');
    expect(text()).toContain('Ask an owner or admin');
    if (roomy) expect(text()).toContain('Ask an owner or admin to check it.');
    expect(buttons('Check again')).toHaveLength(0);
});

it('still offers removal after an unrelated setup failure, but cannot add a login', () => {
    mock.page.props = { site: siteDetail({ setup_status: 'failed' }), database_logins: { most: 5, logins: [alex] } };
    act(() => root.render(<Logins siteId="shop" canManage />));
    expect(buttons('Add login')).toHaveLength(0);
    expect(buttons('Remove the login')).toHaveLength(1);
});

it('offers only the removal of a login when the app uses another address', async () => {
    show([report], { tunnel: null, elsewhere: true });
    expect(text()).toContain('so there is no tunnel for these logins');
    expect(buttons('Add login')).toHaveLength(0);
    await press('Remove');
    expect(open()).not.toBeNull();

    show([], { tunnel: null, elsewhere: true });
    expect(text()).not.toContain('Only your app has a login');
});
