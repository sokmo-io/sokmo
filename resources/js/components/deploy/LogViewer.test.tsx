// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import type { LogLine } from '@/types/models';

import { LogViewer, type LogPick } from './LogViewer';

const lines: LogLine[] = ['one', 'two', 'three', 'four', 'five'].map((word, index) => ({
    n: index + 1,
    t: '2026-12-21T10:00:00Z',
    msg: `request ${word}`,
    kind: 'info',
}));
const part: LogPick = {
    id: 'morning',
    only: new Set([1, 2, 3]),
    label: '10:00 to 11:00',
    same: false,
    clear: () => {},
};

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

function show(pick?: LogPick) {
    act(() => root.render(<LogViewer lines={lines} pick={pick} fileName="shop.log" />));
}

const count = () => document.querySelector('#log-search-count')?.textContent;
const step = (direction: string) =>
    act(() => document.querySelector<HTMLButtonElement>(`[aria-label="${direction} match"]`)!.click());

function findFifth() {
    const input = document.querySelector('input[type=search]')!;
    act(() => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, 'request');
        input.dispatchEvent(new Event('input', { bubbles: true }));
    });
    step('Previous');
    expect(count()).toBe('5 of 5');
}

it('starts at the first match in a newly chosen part and goes on from there', () => {
    show();
    findFifth();
    show(part);
    expect(count()).toBe('1 of 3');
    step('Next');
    expect(count()).toBe('2 of 3');
});

it('steps from the match shown when the same part has fewer lines', () => {
    show({ ...part, only: new Set([1, 2, 3, 4, 5]) });
    findFifth();
    show(part);
    expect(count()).toBe('3 of 3');
    step('Next');
    expect(count()).toBe('1 of 3');
    step('Previous');
    expect(count()).toBe('3 of 3');
});

it('keeps the match when the part is given back, so the reader stays at the live end', () => {
    show(part);
    const input = document.querySelector('input[type=search]')!;
    act(() => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, 'request');
        input.dispatchEvent(new Event('input', { bubbles: true }));
    });
    step('Next');
    expect(count()).toBe('2 of 3');
    show();
    expect(count()).toBe('2 of 5');
});
