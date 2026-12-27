// @vitest-environment happy-dom
import { HttpCancelledError, HttpResponseError, type HttpRequestConfig, type HttpResponse } from '@inertiajs/core';
import { http } from '@inertiajs/react';
import { act, useState } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { confirmingClient } from '@/lib/confirmIdentity';
import * as passkeys from '@/lib/passkeys';
import { ConfirmIdentity } from './ConfirmIdentity';
import { ConfirmButton } from './Actions';
import { Dialog } from './Dialog';

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    usePage: () => ({
        props: { auth: { user: { email: 'owner@example.com' } }, passkeys: [{ name: 'Chrome on macOS' }] },
    }),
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

const others = () =>
    Array.from(dialog().querySelectorAll('[aria-label="Other ways to confirm"] li'), (way) => way.textContent);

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
    await start();
    expect(button('Continue with passkey')).toBeDefined();
    expect(others()).toEqual(['Use a 2FA code', 'Use your password']);
    act(() => button('Use your password')!.click());
    await answerWith('right');

    confirmed = false;
    await start();
    expect(others()).toEqual(['Use a passkey', 'Use a 2FA code']);
});

it('stops waiting for the device when another way is chosen', async () => {
    methods = 'password passkey';
    vi.spyOn(passkeys, 'usePasskeySupport').mockReturnValue(true);
    const get = vi.spyOn(passkeys, 'getPasskey').mockReturnValue(new Promise(() => {}));
    await start();
    await act(async () => button('Continue with passkey')!.click());
    act(() => button('Use your password')!.click());
    expect(get.mock.calls[0][0].aborted).toBe(true);
    expect(dialog().querySelector('input[type=password]')).not.toBeNull();
});

it('says what the question is for', async () => {
    await start({ method: 'post', url: '/sites/1/database/login', data: { purpose: 'show' } });
    expect(dialog().textContent).toContain('Show the database password');
});

it('shows one way, and offers to set up the ones this account does not have', async () => {
    vi.spyOn(passkeys, 'usePasskeySupport').mockReturnValue(true);
    const { sent } = await start();
    expect(dialog().querySelector('input[type=password]')).not.toBeNull();
    expect(others()).toEqual([
        'PasskeyNext time one touch, nothing to typeSet up, opens a new tab',
        '2FA codeA stolen password is not enough thenSet up, opens a new tab',
    ]);
    // What was filled in stays where it is.
    const link = dialog().querySelector<HTMLAnchorElement>('ul a')!;
    expect([link.getAttribute('href'), link.target]).toEqual(['/settings/security', '_blank']);
    await act(async () => dialog().querySelector<HTMLButtonElement>('[aria-label=Close]')!.click());
    await expect(sent).rejects.toBeInstanceOf(HttpCancelledError);
});

it('offers no passkey in a browser that cannot use one', async () => {
    vi.spyOn(passkeys, 'usePasskeySupport').mockReturnValue(false);
    await start();
    expect(others()).toEqual(['2FA codeA stolen password is not enough thenSet up, opens a new tab']);
    await act(async () => dialog().querySelector<HTMLButtonElement>('[aria-label=Close]')!.click());

    methods = 'password code passkey';
    await start();
    expect(others()).toEqual(['Use your password']);
});

it('says that a new passkey comes after one that the account has', async () => {
    methods = 'password passkey';
    vi.spyOn(passkeys, 'usePasskeySupport').mockReturnValue(true);
    vi.spyOn(passkeys, 'getPasskey').mockRejectedValue(new DOMException('', 'NotAllowedError'));
    await start({ method: 'post', url: '/settings/security/passkeys/options' });
    expect(dialog().textContent).toContain('You save the new one after this step.');
    expect(dialog().textContent).toContain('Use a passkey you already have: “Chrome on macOS”.');
    await act(async () => button('Continue with passkey')!.click());
    expect(dialog().textContent).toContain('Try one you already have, or choose another way.');
    await act(async () => button('Use your password')!.click());
    await answerWith('right');
    expect(confirmed).toBe(true);
});

it('asks for no passkey that an account with only a password does not have', async () => {
    vi.spyOn(passkeys, 'usePasskeySupport').mockReturnValue(true);
    await start({ method: 'post', url: '/settings/security/passkeys/options' });
    expect(dialog().textContent).toContain('You save the new one after this step.');
    expect(dialog().textContent).not.toContain('already have');
});

it('does not offer to set up a way while one is being set up', async () => {
    vi.spyOn(passkeys, 'usePasskeySupport').mockReturnValue(true);
    await start({ method: 'post', url: '/settings/security/passkeys/options' });
    expect(others()).toEqual([]);
});

it('is the next step of the dialog that asked, with a way back', async () => {
    const page = document.body.appendChild(document.createElement('div'));
    const other = createRoot(page);
    act(() =>
        other.render(
            <Dialog open onClose={() => {}} title="Give the app a new password?">
                <input name="note" defaultValue="typed" />
            </Dialog>,
        ),
    );
    const first = page.querySelector('dialog')!;
    expect(first.hasAttribute('data-behind')).toBe(false);

    const { sent } = await start();
    expect(first.hasAttribute('data-behind')).toBe(true);
    const step = document.querySelector('dialog[data-next-step]')!;
    expect(step.textContent).toContain('Confirm it’s you');
    expect(step.textContent).toContain('the last step');
    expect(step.querySelector('[aria-label=Close]')).toBeNull();

    await act(async () => step.querySelector<HTMLButtonElement>('[aria-label=Back]')!.click());
    await expect(sent).rejects.toBeInstanceOf(HttpCancelledError);
    expect(first.hasAttribute('data-behind')).toBe(false);
    expect(first.open).toBe(true);
    expect(page.querySelector('input')!.value).toBe('typed');
    act(() => other.unmount());
});

it('returns to the question of a button, and closes that one once the work is done', async () => {
    function Remove() {
        const [busy, setBusy] = useState(false);
        return (
            <ConfirmButton
                question="Remove Anna from the team?"
                confirmLabel="Remove Anna"
                busy={busy}
                onConfirm={() => {
                    setBusy(true);
                    http.getClient()
                        .request({ method: 'delete', url: '/settings/team/members/2' })
                        .catch(() => {})
                        .finally(() => setBusy(false));
                }}
            >
                Remove
            </ConfirmButton>
        );
    }
    const page = document.body.appendChild(document.createElement('div'));
    const other = createRoot(page);
    act(() => other.render(<Remove />));
    act(() => page.querySelector('button')!.click());
    const asked = page.querySelector('dialog')!;
    const remove = () => act(async () => button('Remove Anna')!.click());

    await remove();
    const step = document.querySelector('dialog[data-next-step]')!;
    await act(async () => step.querySelector<HTMLButtonElement>('[aria-label=Back]')!.click());
    expect(asked.open).toBe(true);

    await remove();
    await answerWith('right');
    expect(asked.open).toBe(false);
    act(() => other.unmount());
});

it('names everything that waits for the answer', async () => {
    await start();
    await start({ method: 'post', url: '/sites/1/database/password' });
    await start();
    expect(dialog().textContent).toContain('Show a hidden valueGive the app a new database password');
});
