// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import type { PasswordChange } from '@/types/pages';

import { NewPassword, passwordMoves } from './NewPassword';

const mock = vi.hoisted(() => ({ post: vi.fn(), notify: vi.fn() }));
vi.mock('@inertiajs/react', () => ({ Link: 'a', router: { post: mock.post } }));
vi.mock('@/components/Toast', () => ({ notify: mock.notify }));

const site = { id: 'shop', name: 'shop', runtime: 'php' as const };
const change = (state: PasswordChange['state'], more: Partial<PasswordChange> = {}): PasswordChange => ({
    id: 1,
    state,
    error: null,
    waiting: false,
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
        'The new one goes to the app',
        'The app restarts',
        'They need the new one',
        'the old one comes back by itself',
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
    expect(text()).toContain('The app kept its old password');
    expect(button('Try again')).toBeDefined();
    expect(mock.notify).not.toHaveBeenCalled();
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
