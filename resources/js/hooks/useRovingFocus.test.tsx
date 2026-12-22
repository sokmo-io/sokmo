// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { useRovingFocus } from './useRovingFocus';

let root: Root;
const items = () => [...document.querySelectorAll<HTMLButtonElement>('[data-roving]')];
const stops = () => items().flatMap((item) => (item.tabIndex === 0 ? [item.textContent] : []));
const key = (name: string, init: KeyboardEventInit = {}) =>
    act(() => {
        document.activeElement!.dispatchEvent(
            new KeyboardEvent('keydown', { key: name, bubbles: true, cancelable: true, ...init }),
        );
    });

function Row({ start }: { start: string }) {
    const { row, item } = useRovingFocus(start);
    return (
        <>
            <div {...row}>
                {['a', 'b', 'c', 'd'].map((name) => (
                    <button key={name} type="button" disabled={name === 'c'} {...item(name)}>
                        {name}
                    </button>
                ))}
            </div>
            <a href="/">after</a>
        </>
    );
}

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
    act(() => root.render(<Row start="b" />));
});

afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});

it('is one tab stop, on the chosen item, and arrows, Home and End move inside', () => {
    expect(stops()).toEqual(['b']);
    act(() => items()[1].focus());

    key('ArrowRight');
    expect(document.activeElement?.textContent).toBe('d');
    key('ArrowRight');
    expect(document.activeElement?.textContent).toBe('a');
    key('End');
    expect(document.activeElement?.textContent).toBe('d');
    key('Home');
    expect(document.activeElement?.textContent).toBe('a');
    key('ArrowLeft');
    expect(document.activeElement?.textContent).toBe('d');
    expect(stops()).toEqual(['d']);
});

it('starts at the chosen item again after focus left, and leaves browser keys alone', () => {
    act(() => items()[1].focus());
    key('ArrowRight', { altKey: true });
    expect(document.activeElement?.textContent).toBe('b');
    key('End');
    act(() => document.querySelector('a')!.focus());
    expect(stops()).toEqual(['b']);
});
