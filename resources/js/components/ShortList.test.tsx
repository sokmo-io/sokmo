// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { ShortList } from './ShortList';

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});

function show(count: number) {
    const rows = Array.from({ length: count }, (_, n) => `site-${n}`);
    act(() =>
        root.render(
            <ShortList
                rows={rows}
                noun="site"
                label="Sites"
                placeholder="Find a site"
                textOf={(row) => [row, `${row}.example.com`]}
            >
                {(row) => (
                    <li key={row}>
                        <a href={`/${row}`}>{row}</a>
                    </li>
                )}
            </ShortList>,
        ),
    );
}
const rows = () => [...document.querySelectorAll('li')].map((row) => row.textContent);
const input = () => document.querySelector<HTMLInputElement>('input[type=search]');
const button = () => document.querySelector('button');

it('is only the rows up to 10', () => {
    show(10);
    expect([rows().length, input(), button()]).toEqual([10, null, null]);
});

it('shows the rest at a press and moves the keyboard to it', () => {
    show(11);
    expect(rows()).toHaveLength(10);
    act(() => button()!.click());
    expect([rows().length, button()]).toEqual([11, null]);
    expect(document.activeElement?.textContent).toBe('site-10');
});

it('searches all rows, not only those in view', () => {
    show(30);
    act(() => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input(), 'site-29');
        input()!.dispatchEvent(new Event('input', { bubbles: true }));
    });
    expect(rows()).toEqual(['site-29']);
});
