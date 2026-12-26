// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import SettingsSecurity from '@/pages/Settings/Security';

const mock = vi.hoisted(() => ({ post: vi.fn(), page: { props: {} as object, flash: {} as object } }));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<object>()),
    Link: ({ children }: { children?: React.ReactNode }) => <a>{children}</a>,
    router: { post: mock.post, on: () => () => {} },
    usePage: () => ({ ...mock.page, url: '/settings/security', component: 'Settings/Security' }),
}));
vi.mock('@/layouts/SettingsLayout', () => ({
    SettingsLayout: ({ children }: { children?: React.ReactNode }) => (
        <main id="main" tabIndex={-1}>
            {children}
        </main>
    ),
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
    mock.page = { props: {}, flash: {} };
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

const press = (label: string) =>
    act(() => [...document.querySelectorAll('button')].find((item) => item.textContent?.includes(label))!.click());
const withCodes = (recovery_codes: string[], first_run: object | null) => {
    mock.page = { props: { first_run }, flash: { recovery_codes } };
    const on = { enabled: true, totp: true, pending: false, recovery_codes_left: 8 };
    act(() => root.render(<SettingsSecurity two_factor={on} passkeys={[]} devices={[]} />));
};

it('shows the next step where the recovery codes were, and reading goes on there', () => {
    const step = { optional: false, allowed: true, started: false };
    withCodes(['NOTA-CODE'], {
        hidden: false,
        next: 'server',
        steps: [
            { ...step, key: 'security', state: 'done', href: '/settings/security' },
            { ...step, key: 'server', state: 'todo', href: '/servers/create' },
        ],
    });
    expect(text()).toContain('NOTA-CODE');
    expect(text()).not.toContain('Next:');
    press('I saved them');
    expect(text()).not.toContain('NOTA-CODE');
    expect(text()).toContain('Next: ');
    const card = document.activeElement!;
    expect(card.querySelector('a, button')).not.toBeNull();
    const name = card.getAttribute('aria-labelledby')!.split(' ');
    expect(name.map((id) => document.getElementById(id)?.textContent).join(' ')).toMatch(
        /^Your sign-in has a second factor\. Next: /,
    );
});

it('ends with the page when there is no next step, and shows codes that come later', () => {
    withCodes(['OLDER-CODE'], null);
    press('I saved them');
    expect(text()).not.toContain('OLDER-CODE');
    expect(text()).not.toContain('Next:');
    expect(document.activeElement?.id).toBe('main');
    withCodes(['NEWER-CODE'], null);
    expect(text()).toContain('NEWER-CODE');
});

it('says once why the page opened after a new password from the server', () => {
    const line = 'Your passkeys and authenticator app were removed. Set up one of them again.';
    const off = { enabled: false, pending: false, recovery_codes_left: 0 };
    const count = () => text().split(line).length - 1;
    for (const required of [false, true]) {
        act(() =>
            root.render(
                <SettingsSecurity two_factor={{ ...off, removed: true, required }} passkeys={[]} devices={[]} />,
            ),
        );
        expect(count()).toBe(1);
    }
    act(() => root.render(<SettingsSecurity two_factor={off} passkeys={[]} devices={[]} />));
    expect(count()).toBe(0);
});
