// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { renderToString } from 'react-dom/server';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { usePersistentChoice } from './usePersistentChoice';

const key = 'sokmo:test-choice';

function storageEvent(init: StorageEventInit) {
    act(() => {
        window.dispatchEvent(new StorageEvent('storage', init));
    });
}

function Choice() {
    const [value, set] = usePersistentChoice(key, ['7d', '14d'], '14d');
    return <button onClick={() => set(value === '7d' ? '14d' : '7d')}>{value}</button>;
}

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
});

afterEach(() => {
    vi.restoreAllMocks();
    storageEvent({ key: null });
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
    localStorage.clear();
});

it('renders the default on the server and ignores unknown stored choices on the client', () => {
    localStorage.setItem(key, '7d');
    expect(renderToString(<Choice />)).toContain('14d');
    localStorage.setItem(key, 'junk');
    act(() => root.render(<Choice />));
    expect(document.body.textContent).toBe('14d');
});

it('updates other mounted views and removes the key when returning to the default', () => {
    act(() =>
        root.render(
            <>
                <Choice />
                <Choice />
            </>,
        ),
    );
    const [first, second] = document.querySelectorAll('button');
    act(() => first.click());
    expect(second.textContent).toBe('7d');
    expect(localStorage.getItem(key)).toBe('7d');
    act(() => second.click());
    expect(first.textContent).toBe('14d');
    expect(localStorage.getItem(key)).toBeNull();
});

it('picks up another tab’s change and storage clear', () => {
    act(() => root.render(<Choice />));
    localStorage.setItem(key, '7d');
    storageEvent({ key, newValue: '7d' });
    expect(document.body.textContent).toBe('7d');
    localStorage.clear();
    storageEvent({ key: null });
    expect(document.body.textContent).toBe('14d');
});

it('keeps the choice in memory across remounts when storage is blocked', () => {
    vi.spyOn(window, 'localStorage', 'get').mockImplementation(() => {
        throw new DOMException('Blocked', 'SecurityError');
    });
    act(() => root.render(<Choice />));
    act(() => document.querySelector('button')!.click());
    act(() => root.render(<Choice key="remount" />));
    expect(document.body.textContent).toBe('7d');
});

it('uses the new choice even if writes fail and reads still work', () => {
    vi.stubGlobal('localStorage', {
        getItem: () => null,
        setItem: () => {
            throw new DOMException('Full', 'QuotaExceededError');
        },
    });
    act(() => root.render(<Choice />));
    act(() => document.querySelector('button')!.click());
    expect(document.body.textContent).toBe('7d');
});
