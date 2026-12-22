// @vitest-environment happy-dom
import { router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import Login from '@/pages/Auth/Login';
import { RememberedDevices } from './RememberedDevices';

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    usePage: () => ({ props: {} }),
}));

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.stubGlobal('PublicKeyCredential', undefined);
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
});

function buttons(text: string) {
    return Array.from(document.querySelectorAll('button')).filter((item) => item.textContent?.includes(text));
}

function fill(name: string, value: string) {
    const input = document.querySelector<HTMLInputElement>(`[name=${name}]`)!;
    act(() => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, value);
        input.dispatchEvent(new Event('input', { bubbles: true }));
    });
}

it('signs out one device, or all of them after a question', () => {
    const remove = vi.spyOn(router, 'delete').mockImplementation(() => {});
    const device = {
        ip_address: '203.0.113.4',
        last_used_at: '2026-12-20T10:00:00Z',
        expires_at: '2027-01-10T10:00:00Z',
    };
    act(() =>
        root.render(
            <RememberedDevices
                devices={[
                    { ...device, id: 'a', name: 'Chrome on macOS', is_current: true },
                    { ...device, id: 'b', name: 'Safari on iPhone', is_current: false },
                ]}
            />,
        ),
    );
    const rows = document.querySelectorAll('li');
    expect(rows[0].textContent).toContain('this device');
    expect(rows[1].textContent).not.toContain('this device');

    act(() => rows[1].querySelector('button')!.click());
    expect(remove).toHaveBeenCalledExactlyOnceWith('/settings/security/devices/b', expect.anything());

    act(() => buttons('Sign out everywhere')[0].click());
    expect(remove).toHaveBeenCalledTimes(1);
    act(() => buttons('Sign out everywhere')[1].click());
    expect(remove).toHaveBeenLastCalledWith('/settings/security/sessions', expect.anything());
});

it('keeps you signed in only when you ask for it', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    act(() => root.render(<Login />));
    fill('email', 'owner@example.com');
    fill('password', 'a password');
    const checkbox = document.querySelector<HTMLInputElement>('[name=remember]')!;
    const submit = () => act(() => buttons('Sign in')[0].click());
    expect(checkbox.checked).toBe(false);
    submit();
    expect(post.mock.lastCall?.[1]).toMatchObject({ remember: false });
    act(() => checkbox.click());
    submit();
    expect(post.mock.lastCall?.[1]).toMatchObject({ remember: true });
});
