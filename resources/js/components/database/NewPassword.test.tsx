// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { siteDetail } from '@/lib/siteTesting';
import type { PasswordChange } from '@/types/pages';

import { NewPassword, passwordMoves } from './NewPassword';

const mock = vi.hoisted(() => ({ post: vi.fn(), notify: vi.fn() }));
vi.mock('@inertiajs/react', () => ({ Link: 'a', router: { post: mock.post } }));
vi.mock('@/components/Toast', () => ({ notify: mock.notify, visitToast: () => ({}) }));

const site = siteDetail({ runtime: 'php' });
const change = (state: PasswordChange['state'], more: Partial<PasswordChange> = {}): PasswordChange => ({
    id: 1,
    state,
    unfinished: state !== 'done' && state !== 'kept',
    error: null,
    waiting: false,
    retry_queued: false,
    repair: false,
    at: '2026-12-24T01:00:00Z',
    ...more,
});
const text = () => document.body.textContent ?? '';
const button = (label: string, within: ParentNode = document) =>
    [...within.querySelectorAll('button')].find((one) => one.textContent?.startsWith(label));
const dialog = () => document.querySelector('dialog[open]');

let root: Root;
const show = (last?: PasswordChange | null, canManage = true) =>
    act(() => root.render(<NewPassword site={site} change={last} canManage={canManage} />));

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    mock.post.mockReset();
    mock.notify.mockReset();
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});

it('says what happens before anything starts, and who needs the new password', () => {
    show();
    act(() => button('New password')!.click());
    for (const part of [
        'The old password stops',
        'The app restarts with the new one',
        'Whoever copied it needs the new one',
        'the old one comes back',
    ])
        expect(dialog()?.textContent).toContain(part);
    expect(mock.post).not.toHaveBeenCalled();
    act(() => button('New password', dialog()!)!.click());
    expect(mock.post.mock.calls[0].slice(0, 2)).toEqual(['/sites/shop/database/password', {}]);
    act(() => void mock.post.mock.calls[0][2].onError({ password: 'A deploy is running.' }));
    expect(dialog()?.textContent).toContain('A deploy is running.');
    act(() => void mock.post.mock.calls[0][2].onSuccess());
    expect(dialog()).toBeNull();
});

it('follows a change to its end, without a second button meanwhile', () => {
    show(change('running'));
    expect(text()).toContain('The app is getting a new password');
    expect(button('New password')).toBeUndefined();
    show(change('done'));
    expect(mock.notify).toHaveBeenCalledExactlyOnceWith('success', 'The database of shop has a new password.');
    expect(text()).toContain('Copies of the old one no longer work');
    expect(button('New password')).toBeDefined();
});

it('says why the old password stays, and does not cheer', () => {
    show(change('undoing', { error: 'The app did not restart.' }));
    expect(text()).toContain('The old password goes back…The app did not restart.');
    show(change('undoing', { error: 'The app did not restart.', waiting: true }));
    expect(text()).toContain('Sokmo tries again by itself');
    show(change('kept', { error: 'The old password is back.' }));
    expect(text()).toContain('The password change did not finish');
    expect(button('Try again')).toBeDefined();
    expect(mock.notify).not.toHaveBeenCalled();
});

it('retries the same change in one press after the key line is repaired', () => {
    const error = 'Write APP_KEY line 4 of shared/.env as APP_KEY=value, then try again.';
    const last = change('undoing', { waiting: true, repair: true, error });
    show(last);
    expect(text()).toContain(error);
    expect(text()).toContain('The old password is not back yet');
    expect(text()).not.toContain('The app may be without its database.');
    expect(text()).toContain('Sokmo also tries again by itself every 30 minutes.');
    expect(button('New password')).toBeUndefined();
    expect(button('Try again')?.textContent).toBe('Try again');
    act(() => button('Try again')!.click());
    expect(dialog()).toBeNull();
    expect(mock.post.mock.calls[0].slice(0, 2)).toEqual(['/sites/shop/database/password/1/retry', {}]);

    show({ ...last, waiting: false });
    expect(button('Try again')).toBeUndefined();
    show(last, false);
    expect(text()).toContain(error);
    expect(document.querySelector('button')).toBeNull();
    show(change('undoing', { waiting: true }));
    expect(button('Try again')).toBeUndefined();
});

it('waits for the site before saying that the password goes back', () => {
    show(change('undoing', { repair: true, retry_queued: true }));
    expect(text()).not.toContain('The old password goes back');
    expect(text()).toContain('Waiting for the site');
    expect(button('Try again')).toBeUndefined();
});

it('shows people who may not change it only how a change went', () => {
    show(null, false);
    expect(text()).toBe('');
    show(change('done'), false);
    expect(text()).toContain('The password is new since');
    expect(document.querySelector('button')).toBeNull();
    // An old success is no news.
    expect(mock.notify).not.toHaveBeenCalled();
});

it('knows when the page has to ask again', () => {
    expect((['queued', 'running', 'undoing'] as const).every((state) => passwordMoves(change(state)))).toBe(true);
    expect((['done', 'kept'] as const).some((state) => passwordMoves(change(state)))).toBe(false);
    expect(passwordMoves(null)).toBe(false);
});

it('shows an unknown change and waits only while it is unfinished', () => {
    show(change('unknown', { unfinished: true }));
    expect(text()).toContain('Unknown');
    expect(button('New password')).toBeUndefined();
    expect(button('Try again')).toBeUndefined();
    show(change('unknown', { unfinished: false }));
    expect(text()).toContain('Unknown');
    expect(button('New password')).toBeDefined();
});
