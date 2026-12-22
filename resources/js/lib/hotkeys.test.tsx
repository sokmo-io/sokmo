// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { Keys } from '@/components/Kbd';

import { ariaKeys, dispatchHotkey, registerHotkey, setHotkeysOn, withShortcut } from './hotkeys';

const run = vi.fn();
let remove: () => void;
const press = (target: Element = document.body) => {
    const event = new KeyboardEvent('keydown', { key: 'n', bubbles: true, cancelable: true });
    Object.defineProperty(event, 'target', { value: target });
    dispatchHotkey(event);
};

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    run.mockClear();
    remove = registerHotkey({ keys: 'n', description: 'New site', group: 'General', run });
});

afterEach(() => {
    remove();
    setHotkeysOn(true);
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});

it('does not run while typing, or with a menu or dialog open', () => {
    const input = document.body.appendChild(document.createElement('input'));
    press(input);
    input.remove();
    document.body.innerHTML = '<div role="menu"></div>';
    press();
    document.body.innerHTML = '<dialog open></dialog>';
    press();
    expect(run).not.toHaveBeenCalled();
    document.body.replaceChildren();
    press();
    expect(run).toHaveBeenCalledOnce();
});

it('does nothing and offers nothing once turned off', () => {
    const root = createRoot(document.body.appendChild(document.createElement('div')));
    act(() => root.render(<Keys keys="n" />));
    expect(document.body.textContent).toBe('N');
    expect(ariaKeys('n')).toBe('N');

    act(() => setHotkeysOn(false));
    press();
    expect(run).not.toHaveBeenCalled();
    expect(document.body.textContent).toBe('');
    expect(ariaKeys('n')).toBeUndefined();
    expect(withShortcut('New site', 'n')).toBe('New site');
    act(() => root.unmount());
});
