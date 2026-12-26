// @vitest-environment happy-dom
import { router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import Login from '@/pages/Auth/Login';
import Rescue from '@/pages/Auth/Rescue';
import TwoFactorChallenge from '@/pages/Auth/TwoFactorChallenge';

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
    history.replaceState(null, '', '/');
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
});

const press = (text: string) =>
    act(() => [...document.querySelectorAll('button')].find((button) => button.textContent === text)!.click());
const command = () => document.querySelector('code')!.textContent;

function type(email: string) {
    const input = document.querySelector<HTMLInputElement>('[name=email]')!;
    act(() => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, email);
        input.dispatchEvent(new Event('input', { bubbles: true }));
    });
}

it('shows the command for the email that was typed, and goes back to it', () => {
    act(() => root.render(<Login />));
    type('alex@example.com');
    press('Can’t sign in?');
    expect(document.activeElement?.textContent).toBe('Can’t sign in?');
    expect(command()).toBe('sudo sokmo-rescue alex@example.com');
    act(() => document.querySelector<HTMLElement>('[type=checkbox]')!.click());
    expect(command()).toBe('sudo sokmo-rescue alex@example.com --second-factor');
    press('Back to sign in');
    expect(document.querySelector<HTMLInputElement>('[name=email]')!.value).toBe('alex@example.com');
});

it('never puts anything into the command that a shell could run', () => {
    act(() => root.render(<Login />));
    for (const typed of [
        '',
        'alex',
        'alex @example.com',
        'alex@example.com --help',
        '$(id)@example.com',
        '-x@example.com',
        'alex@example.com;id',
        '`id`@example.com',
        "alex'@example.com",
        '"alex"@example.com',
        'al%ex@example.com',
    ]) {
        type(typed);
        press('Can’t sign in?');
        expect(command()).toBe('sudo sokmo-rescue you@example.com');
        press('Back to sign in');
    }
});

it('offers the same on the page for the second factor', () => {
    act(() => root.render(<TwoFactorChallenge has_totp has_passkey={false} has_recovery={false} />));
    press('Can’t sign in?');
    expect(command()).toBe('sudo sokmo-rescue you@example.com --second-factor');
});

it('takes the secret out of the address before it sends it', () => {
    history.replaceState(null, '', '/rescue#the-secret');
    const post = vi.spyOn(router, 'post').mockImplementation(() => expect(location.href).not.toContain('the-secret'));
    act(() => root.render(<Rescue rescue={null} />));
    expect(post).toHaveBeenCalledWith(
        '/rescue/link',
        { token: 'the-secret' },
        expect.objectContaining({ replace: true }),
    );
    // Not "no longer works" while nobody knows yet.
    expect(document.body.textContent).toContain('Opening your link…');
});

const alex = { id: 7, email: 'alex@example.com', second_factor: false, signs_out: null };

it('says what saving removes', () => {
    act(() => root.render(<Rescue rescue={alex} />));
    expect(document.body.textContent).not.toContain('authenticator app');
    act(() => root.render(<Rescue rescue={{ ...alex, second_factor: true }} />));
    expect(document.body.textContent).toContain('Saving also removes the passkeys and the authenticator app');
    act(() => root.render(<Rescue rescue={null} />));
    expect(document.body.textContent).toContain('This link no longer works');
});

it('says before the save who is signed out here', () => {
    act(() => root.render(<Rescue rescue={alex} />));
    expect(document.body.textContent).not.toContain('This browser is signed in');
    act(() => root.render(<Rescue rescue={{ ...alex, signs_out: 'sam@example.com' }} />));
    expect(document.body.textContent).toContain(
        'This browser is signed in as sam@example.com. Saving signs that account out here.',
    );
});

it('names the link that it shows, and says when nothing was saved', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    const save = () =>
        act(() => {
            document.querySelector('form')!.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }));
        });
    act(() => root.render(<Rescue rescue={alex} />));
    save();
    expect(post).toHaveBeenLastCalledWith('/rescue', expect.objectContaining({ rescue: 7 }), expect.anything());

    const errors = { rescue: 'Nothing was saved.' };
    act(() => root.render(<Rescue rescue={{ ...alex, id: 8, email: 'sam@example.com' }} errors={errors} />));
    expect(document.querySelector('[role=alert]')!.textContent).toBe('Nothing was saved.');
    save();
    expect(post).toHaveBeenLastCalledWith('/rescue', expect.objectContaining({ rescue: 8 }), expect.anything());
    act(() => root.render(<Rescue rescue={null} errors={errors} />));
    expect(document.querySelector('[role=alert]')!.textContent).toBe('Nothing was saved.');
});
