// @vitest-environment happy-dom
import { HttpCancelledError, HttpResponseError, type HttpRequestConfig, type HttpResponse } from '@inertiajs/core';
import { http } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { confirmingClient } from '@/lib/confirmIdentity';
import * as passkeys from '@/lib/passkeys';
import { ConfirmIdentity } from './ConfirmIdentity';

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    usePage: () => ({ props: { auth: { user: { email: 'owner@example.com' } } } }),
}));

vi.mock('@/lib/passkeys', async (original) => ({ ...(await original<typeof passkeys>()) }));

const REVEAL: HttpRequestConfig = { method: 'post', url: '/sites/1/environment/reveal', data: { key: 'APP_ENV' } };
let root: Root;
let confirmed: boolean;
let methods: string;
let send: ReturnType<typeof vi.fn<(config: HttpRequestConfig) => Promise<HttpResponse>>>;

function refuse(status: number, headers: Record<string, string>, data = ''): never {
    throw new HttpResponseError('refused', { status, headers, data });
}

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.stubGlobal('PublicKeyCredential', undefined);
    confirmed = false;
    methods = 'password';
    send = vi.fn(async (config: HttpRequestConfig) => {
        if (config.url === '/confirm') {
            const { password, code } = config.data as { password?: string; code?: string };
            if (password !== 'right' && code !== '123456')
                refuse(422, {}, JSON.stringify({ errors: { password: ['That password is not right.'] } }));
            confirmed = true;
            return { status: 204, headers: {}, data: '' };
        }
        if (config.url === '/confirm/passkey') {
            confirmed = true;
            return { status: 204, headers: {}, data: '' };
        }
        if (!confirmed) refuse(423, { 'x-sokmo-confirm': methods });
        return { status: 200, headers: {}, data: 'done' };
    });
    vi.spyOn(http, 'getClient').mockReturnValue(confirmingClient({ request: send }));
    root = createRoot(document.body.appendChild(document.createElement('div')));
    act(() => root.render(<ConfirmIdentity />));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    localStorage.clear();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
});

const dialog = () => document.querySelector('dialog')!;
const button = (text: string) =>
    Array.from(document.querySelectorAll('button')).find((item) => item.textContent?.includes(text));

/** Wrapped, so awaiting this does not wait for the request itself. */
async function start(config = REVEAL) {
    let sent!: Promise<HttpResponse>;
    await act(async () => {
        sent = http.getClient().request(config);
        sent.catch(() => {});
        await Promise.resolve();
    });
    return { sent };
}

async function answerWith(value: string) {
    const input = dialog().querySelector<HTMLInputElement>('input:not([hidden])')!;
    act(() => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, value);
        input.dispatchEvent(new Event('input', { bubbles: true }));
    });
    await act(async () => {
        dialog()
            .querySelector('form')!
            .dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }));
        await new Promise((done) => setTimeout(done));
    });
}

it('asks once, then sends the held-back requests again unchanged', async () => {
    const first = await start();
    const second = await start({ method: 'delete', url: '/sites/1' });
    expect(dialog().open).toBe(true);
    expect(document.querySelectorAll('dialog')).toHaveLength(1);

    await answerWith('wrong');
    expect(dialog().textContent).toContain('That password is not right.');
    expect(dialog().open).toBe(true);

    await answerWith('right');
    expect(dialog().open).toBe(false);
    await expect(first.sent).resolves.toMatchObject({ data: 'done' });
    await expect(second.sent).resolves.toMatchObject({ data: 'done' });
    expect(send.mock.calls.filter(([config]) => config === REVEAL)).toHaveLength(2);
});

it('calls the action off on cancel, and asks again the next time', async () => {
    const { sent } = await start();
    await act(async () => dialog().querySelector<HTMLButtonElement>('[aria-label=Close]')!.click());
    await expect(sent).rejects.toBeInstanceOf(HttpCancelledError);
    expect(dialog().open).toBe(false);
    expect(confirmed).toBe(false);

    await start();
    expect(dialog().open).toBe(true);
});

it('takes a code when the account has an authenticator app', async () => {
    methods = 'password code passkey';
    const { sent } = await start();
    expect(button('Passkey')).toBeUndefined();
    act(() => button('2FA code')!.click());
    await answerWith('12');
    expect(dialog().textContent).toContain('Enter the six-digit code');
    await answerWith('123 456');
    await expect(sent).resolves.toMatchObject({ status: 200 });
    const checks = send.mock.calls.filter(([config]) => config.url === '/confirm');
    expect(checks.map(([config]) => config.data)).toEqual([{ code: '123456' }]);
});

it('takes a passkey, and stays open when the browser prompt is dismissed', async () => {
    methods = 'password passkey';
    vi.spyOn(passkeys, 'usePasskeySupport').mockReturnValue(true);
    const get = vi
        .spyOn(passkeys, 'getPasskey')
        .mockRejectedValueOnce(new DOMException('', 'NotAllowedError'))
        .mockResolvedValueOnce('signed');
    const { sent } = await start();
    await act(async () => button('Continue with passkey')!.click());
    expect(dialog().open).toBe(true);
    expect(dialog().querySelector('[role=alert]')).not.toBeNull();
    expect(dialog().querySelector('[aria-invalid=true]')).toBeNull();

    await act(async () => {
        button('Continue with passkey')!.click();
        await new Promise((done) => setTimeout(done));
    });
    expect(get).toHaveBeenLastCalledWith(expect.any(AbortSignal), 'confirm');
    await expect(sent).resolves.toMatchObject({ data: 'done' });
    expect(dialog().open).toBe(false);
});

it('closes when the page drops the request', async () => {
    const controller = new AbortController();
    const { sent } = await start({ ...REVEAL, signal: controller.signal });
    await act(async () => controller.abort());
    expect(dialog().open).toBe(false);
    await expect(sent).rejects.toBeInstanceOf(HttpCancelledError);
});

it('leaves every other refusal alone', async () => {
    send.mockImplementation(async () => refuse(423, {}));
    const { sent } = await start();
    expect(dialog().open).toBe(false);
    await expect(sent).rejects.toBeInstanceOf(HttpResponseError);
});

it('begins with the passkey, and next time with the way that worked', async () => {
    methods = 'password code passkey';
    vi.spyOn(passkeys, 'usePasskeySupport').mockReturnValue(true);
    const pressed = () => dialog().querySelector('[aria-pressed=true]')?.textContent;
    await start();
    expect(Array.from(dialog().querySelectorAll('[aria-pressed]'), (way) => way.textContent)).toEqual([
        'Passkey',
        '2FA code',
        'Password',
    ]);
    expect(pressed()).toBe('Passkey');
    act(() => button('Password')!.click());
    await answerWith('right');

    confirmed = false;
    await start();
    expect(pressed()).toBe('Password');
});

it('stops waiting for the device when another way is chosen', async () => {
    methods = 'password passkey';
    vi.spyOn(passkeys, 'usePasskeySupport').mockReturnValue(true);
    const get = vi.spyOn(passkeys, 'getPasskey').mockReturnValue(new Promise(() => {}));
    await start();
    await act(async () => button('Continue with passkey')!.click());
    act(() => button('Password')!.click());
    expect(get.mock.calls[0][0].aborted).toBe(true);
    expect(dialog().querySelector('input[type=password]')).not.toBeNull();
});

it('says what the question is for, and offers no choice with one way', async () => {
    await start({ method: 'post', url: '/sites/1/database/login', data: { purpose: 'show' } });
    expect(dialog().textContent).toContain('Show the database password');
    expect(dialog().querySelector('[aria-pressed]')).toBeNull();
});
