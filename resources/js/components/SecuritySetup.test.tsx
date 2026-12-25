// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import SettingsSecurity from '@/pages/Settings/Security';

const mock = vi.hoisted(() => ({ post: vi.fn() }));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<object>()),
    Link: ({ children }: { children?: React.ReactNode }) => <a>{children}</a>,
    router: { post: mock.post, on: () => () => {} },
    usePage: () => ({ props: {}, url: '/settings/security', component: 'Settings/Security' }),
}));
vi.mock('@/layouts/SettingsLayout', () => ({
    SettingsLayout: ({ children }: { children?: React.ReactNode }) => <main>{children}</main>,
}));

const start = new Date('2026-12-25T10:00:00Z');
let root: Root;
const text = () => document.body.textContent ?? '';
const pending = (secret: string) => ({
    enabled: false,
    pending: true,
    setup_seconds_left: 15 * 60,
    secret,
    otpauth_url: 'otpauth://totp/Sokmo',
    qr_svg: '<svg></svg>',
    recovery_codes_left: 0,
});
const show = (secret: string) =>
    act(() => root.render(<SettingsSecurity two_factor={pending(secret)} passkeys={[]} devices={[]} />));

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.useFakeTimers({ now: start });
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    // The shared clock of the pages stops a moment later.
    vi.runOnlyPendingTimers();
    document.body.replaceChildren();
    vi.useRealTimers();
});

it('takes the QR code and the key away when the setup ends, and starts a new one', () => {
    show('NOTAREALSECRET');
    act(() => {
        vi.advanceTimersByTime(14 * 60_000);
    });
    expect(document.querySelector('img')).not.toBeNull();
    expect(text()).toContain('NOTA REAL SECR ET');

    act(() => {
        vi.advanceTimersByTime(70_000);
    });
    expect(document.querySelector('img')).toBeNull();
    expect(document.querySelector('a[href^="otpauth"]')).toBeNull();
    expect(text()).not.toContain('NOTA');
    expect(text()).toContain('The setup ended');
    act(() =>
        [...document.querySelectorAll('button')].find((item) => item.textContent?.includes('Start again'))!.click(),
    );
    expect(mock.post.mock.lastCall![0]).toBe('/settings/two-factor');

    // Back in the browser: the page of before says 15 minutes again.
    show('NOTAREALSECRET');
    expect(document.querySelector('img')).toBeNull();
    show('ANOTHERSECRET');
    expect(document.querySelector('img')).not.toBeNull();
});

it('knows the end of every setup that the browser goes back to', () => {
    show('FIRSTSECRET');
    act(() => {
        vi.advanceTimersByTime(16 * 60_000);
    });
    show('SECONDSECRET');
    expect(document.querySelector('img')).not.toBeNull();
    show('FIRSTSECRET');
    expect(document.querySelector('img')).toBeNull();
    show('SECONDSECRET');
    expect(document.querySelector('img')).not.toBeNull();
});

it('goes on with a setup that waits for a confirmation', () => {
    const paused = { enabled: false, pending: false, paused: true, recovery_codes_left: 0 };
    act(() => root.render(<SettingsSecurity two_factor={paused} passkeys={[]} devices={[]} />));
    expect(text()).toContain('Your setup still waits');
    act(() =>
        [...document.querySelectorAll('button')].find((item) => item.textContent?.includes('Continue setup'))!.click(),
    );
    expect(mock.post.mock.lastCall![0]).toBe('/settings/two-factor/continue');
});
