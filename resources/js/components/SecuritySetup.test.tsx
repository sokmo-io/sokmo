// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import SecondFactor from '@/pages/Auth/SecondFactor';
import SettingsSecurity from '@/pages/Settings/Security';
import { clearToasts } from '@/lib/toasts';
import type { SavedPasskey } from '@/types/pages';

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
    clearToasts();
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

const key: SavedPasskey = { id: 1, name: 'Laptop', created_at: '2027-01-01T00:00:00Z', last_used_at: null };

function security(left: number, enabled = true, more: object = {}, keys: SavedPasskey[] = []) {
    const state = { enabled, totp: enabled, pending: false, recovery_codes_left: left, recovery_version: 'current' };
    act(() => root.render(<SettingsSecurity two_factor={{ ...state, ...more }} passkeys={keys} devices={[]} />));
}

it('offers new codes only with a second factor and warns once at two or fewer', () => {
    security(0, false);
    expect(text()).not.toContain('Get new codes');
    security(3);
    expect(text()).toContain('3 left');
    expect(text()).not.toContain('Only 3');
    expect(text()).toContain('Get new codes');
    for (const left of [2, 1]) {
        security(left);
        expect(text()).toContain(left === 2 ? 'Only 2 codes left' : 'Only 1 code left');
        expect(text()).not.toContain(`${left} left`);
    }
    security(0);
    expect(text()).not.toContain('Use a code after your password');
    expect(text()).toContain('No recovery codes left. Only your authenticator app can complete sign-in.');
    security(0, true, {}, [key]);
    expect(text()).toContain('Only your authenticator app or a passkey can complete sign-in.');
    security(0, true, { totp: false }, [key]);
    expect(text()).toContain('Only a passkey can complete sign-in.');
    expect(text()).toContain('Get new codes');
});

it('confirms replacement of the displayed set and shows the new codes once with copy and download', () => {
    mock.post.mockClear();
    mock.post.mockImplementationOnce((_url, _body, options) => options.onStart());
    security(8);
    expect(text()).toContain('Get new codes');
    const button = [...document.querySelectorAll('button')].find((item) => item.textContent === 'Get new codes')!;
    button.focus();
    press('Get new codes');
    expect(text()).toContain('Your old recovery codes will stop working immediately.');
    expect(mock.post).not.toHaveBeenCalled();
    press('Replace codes');
    expect(mock.post).toHaveBeenCalledExactlyOnceWith(
        '/settings/two-factor/recovery-codes',
        { recovery_version: 'current' },
        expect.anything(),
    );
    expect(button.getAttribute('aria-disabled')).toBe('true');
    mock.page.flash = { recovery_codes: ['NEWER-CODE'] };
    security(8);
    const visit = mock.post.mock.lastCall![2];
    act(() => {
        visit.onSuccess(mock.page);
        visit.onFinish();
    });
    act(() => {
        vi.advanceTimersToNextFrame();
    });
    expect(document.activeElement?.id).toBe('codes-title');
    expect(text()).toContain('NEWER-CODE');
    expect(text()).toContain('Copy all codes');
    expect(text()).toContain('Download .txt');
    press('I saved them');
    expect(text()).not.toContain('NEWER-CODE');
});

it('warns when the codes changed and the answer with the new ones got lost', () => {
    const lost = 'this page did not get the new ones';
    for (const changed of [true, false]) {
        act(() => root.render(null));
        security(8);
        press('Get new codes');
        press('Replace codes');
        const visit = mock.post.mock.lastCall![2];
        act(() => {
            visit.onStart();
        });
        // The connection broke, and the page was loaded again when the panel answered.
        act(() => {
            visit.onFinish();
        });
        expect(text()).not.toContain(lost);
        security(8, true, { recovery_version: changed ? 'next' : 'current' });
        expect(text().includes(lost)).toBe(changed);
    }
});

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
    for (const Page of [SettingsSecurity, SecondFactor]) {
        act(() => root.render(<Page two_factor={{ ...off, removed: true }} passkeys={[]} devices={[]} />));
        expect(count()).toBe(1);
    }
    act(() => root.render(<SettingsSecurity two_factor={off} passkeys={[]} devices={[]} />));
    expect(count()).toBe(0);
});

const step = (state: object, flash: object = {}) => {
    mock.page = { props: {}, flash };
    const off = { enabled: false, pending: false, recovery_codes_left: 0, required: true };
    act(() => root.render(<SecondFactor two_factor={{ ...off, ...state } as never} passkeys={[]} devices={[]} />));
};

it('is one step without the menu while a second factor is missing, and says where it leads', () => {
    step({ next: '/github?organization=acme' });
    expect(document.querySelector('h1')?.textContent).toBe('One more step');
    expect(text()).toContain('Then Sokmo opens GitHub.');
    // Neither the menu of the settings nor what else stands on the page.
    expect(document.getElementById('main')).toBeNull();
    expect(text()).not.toContain('Remembered');
    press('Use an app on your phone');
    expect(mock.post.mock.lastCall![0]).toBe('/settings/two-factor');
    press('Sign out');
    expect(mock.post.mock.lastCall![0]).toBe('/logout');

    act(() => root.render(null));
    step({ next: '/sites/0197/backups' });
    expect(text()).toContain('Then Sokmo opens the page you asked for.');

    act(() => root.render(null));
    step({ next: '/agents' });
    expect(text()).toContain('Then Sokmo opens AI clients.');
});

it('goes back from the QR code to the two ways, and to the same code again', () => {
    step({ ...pending('STEPSECRET'), required: true });
    expect(document.querySelector('img')).not.toBeNull();
    press('Back');
    expect(document.querySelector('img')).toBeNull();
    mock.post.mockClear();
    press('Go on with the app on your phone');
    expect(document.querySelector('img')).not.toBeNull();
    expect(mock.post).not.toHaveBeenCalled();

    // A setup that ended while the two ways were shown: the new QR code comes up.
    press('Back');
    act(() => {
        vi.advanceTimersByTime(16 * 60_000);
    });
    mock.post.mockImplementation((_path, _data, options) => options.onStart());
    press('Use an app on your phone');
    mock.post.mockReset();
    step({ ...pending('NEWERSECRET'), required: true });
    expect(document.querySelector('img')).not.toBeNull();
});

it('keeps the page that this tab named, and never leaves without a word on missing codes', () => {
    const assign = vi.spyOn(window.location, 'assign').mockImplementation(() => {});
    step({ next: '/github' });
    step({ enabled: true, required: false, next: '/backups' });
    expect(assign).not.toHaveBeenCalled();
    expect(text()).toContain('The recovery codes were shown once, and not on this page.');
    expect(text()).toContain('Get new codes');
    press('I have the codes, go on');
    expect(assign).toHaveBeenCalledWith('/github');
});

it('shows the recovery codes before the page they came for', () => {
    const assign = vi.spyOn(window.location, 'assign').mockImplementation(() => {});
    const on = { enabled: true, totp: true, required: false, next: '/github?organization=acme' };
    step(on, { recovery_codes: ['NOTA-CODE'] });
    expect(document.querySelector('h1')?.textContent).toBe('Save these codes');
    expect(text()).toContain('NOTA-CODE');
    expect(assign).not.toHaveBeenCalled();
    press('I saved them, go on');
    expect(assign).toHaveBeenCalledWith('/github?organization=acme');
});
