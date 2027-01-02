// @vitest-environment happy-dom
import { http, router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import Login from '@/pages/Auth/Login';
import TwoFactorChallenge from '@/pages/Auth/TwoFactorChallenge';
import { Passkeys } from './Passkeys';

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    usePage: () => ({ props: {} }),
}));

function spyOnSubmit() {
    return vi.spyOn(router, 'post').mockImplementation(() => {});
}

let post: ReturnType<typeof spyOnSubmit>;
let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.stubGlobal('PublicKeyCredential', undefined);
    post = spyOnSubmit();
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
});

function showChallenge(totp = true) {
    act(() => root.render(<TwoFactorChallenge has_totp={totp} has_passkey has_recovery />));
    return Array.from(document.querySelectorAll('input'));
}

function button(text: string) {
    return Array.from(document.querySelectorAll('button')).find((item) => item.textContent?.includes(text));
}

function type(input: HTMLInputElement, value: string) {
    act(() => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, value);
        input.dispatchEvent(new Event('input', { bubbles: true }));
    });
}

function press(key: string) {
    act(() => {
        document.activeElement!.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }));
    });
}

function paste(input: HTMLInputElement, text: string) {
    act(() => {
        const event = new Event('paste', { bubbles: true, cancelable: true });
        Object.defineProperty(event, 'clipboardData', { value: { getData: () => text } });
        input.dispatchEvent(event);
    });
}

it('labels all six digits, advances, navigates and erases the previous digit', () => {
    const fields = showChallenge();
    expect(fields).toHaveLength(6);
    expect(fields[0].autocomplete).toBe('one-time-code');
    fields.forEach((input, index) => expect(input.getAttribute('aria-label')).toBe(`Digit ${index + 1} of 6`));
    type(fields[0], '0');
    expect(document.activeElement).toBe(fields[1]);
    type(fields[1], 'x');
    expect(fields[1].value).toBe('');
    type(fields[1], '2');
    press('ArrowLeft');
    expect(document.activeElement).toBe(fields[1]);
    press('ArrowRight');
    press('Backspace');
    expect(document.activeElement).toBe(fields[1]);
    expect(fields[1].value).toBe('');
    expect(fields[0].value).toBe('0');
    expect(post).not.toHaveBeenCalled();
});

it('submits one pasted code with its leading zero, then clears and refocuses on error', () => {
    const fields = showChallenge();
    paste(fields[2], '012 345');
    expect(fields.map((field) => field.value).join('')).toBe('012345');
    expect(post).toHaveBeenCalledExactlyOnceWith('/two-factor-challenge', { code: '012345' }, expect.anything());
    const options = post.mock.calls[0][2]!;
    act(() => {
        options.onError?.({ code: 'Try again.' });
    });
    expect(fields.every((field) => field.value === '')).toBe(true);
    expect(document.activeElement).toBe(fields[0]);
    expect(document.querySelector('[role=alert]')?.textContent).toBe('Try again.');
    type(fields[0], '1');
    expect(document.querySelector('form [role=alert]')).toBeNull();
});

it('switches to a recovery code and back without a passkey button on unsupported browsers', () => {
    showChallenge();
    expect(button('Use a passkey')).toBeUndefined();
    act(() => button('Use another method')!.click());
    expect(button('Use a passkey')).toBeUndefined();
    act(() => button('Use a recovery code')!.click());
    expect(document.querySelectorAll('input')).toHaveLength(1);
    expect(document.querySelector('input')?.name).toBe('recovery_code');
    act(() => button('Back')!.click());
    act(() => button('Back')!.click());
    expect(document.querySelectorAll('input')).toHaveLength(6);
    act(() => root.render(<Login />));
    expect(button('Sign in with a passkey')).toBeUndefined();
    expect(document.querySelector('[name=email]')?.getAttribute('autocomplete')).toBe('username webauthn');
});

function supportPasskeys() {
    vi.stubGlobal(
        'PublicKeyCredential',
        class {
            static isConditionalMediationAvailable = async () => true;
        },
    );
    const get = vi.fn(async () => null);
    vi.stubGlobal('navigator', { credentials: { get, create: vi.fn() } });
    vi.spyOn(http.getClient(), 'request').mockResolvedValue({
        status: 200,
        headers: {},
        data: JSON.stringify({ publicKey: { challenge: '-_8', allowCredentials: [] } }),
    });
    return get;
}

it('puts the passkey first when there is no authenticator app', () => {
    supportPasskeys();
    expect(showChallenge(false)).toHaveLength(0);
    expect(document.querySelector('button')?.textContent).toBe('Use a passkey');
    act(() => button('Use another method')!.click());
    expect(button('Use a passkey')).toBeDefined();
    expect(button('Use a recovery code')).toBeDefined();
});

it('starts conditional autofill, decodes base64url and replaces autofill with the explicit request', async () => {
    const get = supportPasskeys();
    await act(async () => root.render(<Login />));
    expect(get).toHaveBeenCalledWith(
        expect.objectContaining({
            mediation: 'conditional',
            publicKey: expect.objectContaining({ challenge: Uint8Array.of(251, 255) }),
        }),
    );
    await act(async () => button('Sign in with a passkey')!.click());
    expect(get).toHaveBeenLastCalledWith(expect.objectContaining({ mediation: 'optional' }));
});

it('asks for no passkey while the link for the first account opens', async () => {
    const get = supportPasskeys();
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    history.replaceState(null, '', '/login#setup=first');
    await act(async () => root.render(<Login />));
    expect(post).toHaveBeenCalledExactlyOnceWith('/setup/link', { token: 'first' }, expect.anything());
    expect(location.hash).toBe('');
    expect(get).not.toHaveBeenCalled();

    // The panel could not be reached: the page is for signing in again.
    await act(async () => post.mock.lastCall![2]!.onFinish!({ interrupted: false } as never));
    expect(get).toHaveBeenCalledOnce();
});

it('opens a link for the first account in a tab that shows the sign-in page already', async () => {
    const get = supportPasskeys();
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    history.replaceState(null, '', '/login');
    await act(async () => root.render(<Login />));
    expect(post).not.toHaveBeenCalled();
    const asked = get.mock.calls as unknown as [{ signal: AbortSignal }][];
    expect(asked[0][0].signal.aborted).toBe(false);

    const open = (token: string) =>
        act(async () => {
            history.replaceState(null, '', `/login#setup=${token}`);
            window.dispatchEvent(new Event('hashchange'));
        });
    await open('first');
    expect(post).toHaveBeenLastCalledWith('/setup/link', { token: 'first' }, expect.anything());
    expect(location.hash).toBe('');
    expect(asked[0][0].signal.aborted).toBe(true);

    // A second link takes the place of the first, and still no passkey is asked for.
    const first = post.mock.lastCall![2]!;
    await open('second');
    await act(async () => first.onFinish!({ interrupted: true } as never));
    expect(post).toHaveBeenLastCalledWith('/setup/link', { token: 'second' }, expect.anything());
    expect(get).toHaveBeenCalledOnce();
});

it('sends a link without its token too, so the page can say that it does not work', async () => {
    const get = supportPasskeys();
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    history.replaceState(null, '', '/login#setup=');
    await act(async () => root.render(<Login />));
    expect(post).toHaveBeenCalledExactlyOnceWith('/setup/link', { token: '' }, expect.anything());
    expect(get).not.toHaveBeenCalled();
});

it('shows passkey details and protects the required last factor', () => {
    supportPasskeys();
    act(() =>
        root.render(
            <Passkeys
                keepLast
                keys={[{ id: 1, name: 'Touch ID', created_at: '2026-12-20T12:00:00Z', last_used_at: null }]}
            />,
        ),
    );
    expect(document.body.textContent).toContain('Never used');
    expect(button('Remove')?.disabled).toBe(true);
    expect(button('Rename')?.disabled).toBe(false);
    expect(button('Add a passkey')).toBeDefined();
    expect(document.body.textContent).not.toContain('One of them is enough.');
    const two = [1, 2].map((id) => ({ id, name: `Key ${id}`, created_at: '2026-12-20T12:00:00Z', last_used_at: null }));
    act(() => root.render(<Passkeys keepLast keys={two} />));
    expect(document.body.textContent).toContain('One of them is enough.');
    expect(button('Remove')?.disabled).toBe(false);
});

it('uses native creation options and submits the named credential from the browser', async () => {
    const parse = vi.fn((input: object) => ({ ...input, challenge: Uint8Array.of(7) }));
    class BrowserPasskey {
        static parseCreationOptionsFromJSON = parse;
        toJSON() {
            return { id: 'device', rawId: 'device', type: 'public-key' };
        }
    }
    const create = vi.fn(async () => new BrowserPasskey());
    vi.stubGlobal('PublicKeyCredential', BrowserPasskey);
    vi.stubGlobal('navigator', { credentials: { get: vi.fn(), create } });
    const request = vi.spyOn(http.getClient(), 'request').mockResolvedValue({
        status: 200,
        headers: {},
        data: JSON.stringify({ publicKey: { challenge: 'Bw' } }),
    });
    act(() => root.render(<Passkeys keepLast={false} keys={[]} />));
    act(() => button('Add a passkey')!.click());
    type(document.querySelector('dialog input')!, 'Laptop');
    await act(async () => document.querySelector<HTMLButtonElement>('dialog button[type=submit]')!.click());
    expect(request).toHaveBeenCalledWith(
        expect.objectContaining({
            method: 'post',
            url: '/settings/security/passkeys/options',
            data: { second_factor: false },
        }),
    );
    expect(parse).toHaveBeenCalledWith({ challenge: 'Bw' });
    expect(create).toHaveBeenCalledWith(expect.objectContaining({ publicKey: { challenge: Uint8Array.of(7) } }));
    expect(post).toHaveBeenCalledWith(
        '/settings/security/passkeys',
        {
            name: 'Laptop',
            credential: JSON.stringify(new BrowserPasskey().toJSON()),
        },
        expect.anything(),
    );
});
