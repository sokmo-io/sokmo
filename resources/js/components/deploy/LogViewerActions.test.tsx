// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { clearToasts, getToasts } from '@/lib/toasts';

import { LogViewer } from './LogViewer';

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
    act(() => root.render(<LogViewer lines={[{ t: '10:00', msg: 'ready', kind: 'ok' }]} fileName="shop.log" />));
});
afterEach(() => {
    act(() => root.unmount());
    clearToasts();
    document.body.replaceChildren();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    vi.useRealTimers();
});

const copy = () =>
    act(async () => document.querySelector<HTMLButtonElement>('[aria-label="Copy the whole log"]')!.click());

it('says how to copy the log by hand when the browser refuses the write', async () => {
    const write = vi.spyOn(navigator.clipboard, 'writeText').mockRejectedValue(new Error('blocked'));
    await copy();
    expect(write).toHaveBeenCalledExactlyOnceWith('10:00  ready\n');
    expect(getToasts()).toMatchObject([
        { kind: 'error', message: 'Couldn’t reach the clipboard. Select the text and copy it by hand.' },
    ]);
    expect(document.body.textContent).not.toContain('Copied the whole log');
});

it('says how to copy the log by hand when the clipboard is unavailable', async () => {
    vi.spyOn(navigator, 'clipboard', 'get').mockReturnValue(undefined as never);
    await copy();
    expect(getToasts()).toMatchObject([
        { kind: 'error', message: 'This browser blocked the clipboard. Select the text and copy it by hand.' },
    ]);
});

it('shows the whole-log confirmation for a second and a half', async () => {
    vi.useFakeTimers();
    vi.spyOn(navigator.clipboard, 'writeText').mockResolvedValue();
    await copy();
    act(() => {
        vi.advanceTimersByTime(1499);
    });
    expect(document.body.textContent).toContain('Copied the whole log');
    act(() => {
        vi.advanceTimersByTime(1);
    });
    expect(document.body.textContent).not.toContain('Copied the whole log');
});

it('copies only the text selected in the log and confirms the selection', async () => {
    const write = vi.spyOn(navigator.clipboard, 'writeText').mockResolvedValue();
    const row = document.querySelector('[data-line]')!;
    const range = document.createRange();
    range.selectNodeContents(row.lastElementChild!);
    act(() => {
        window.getSelection()!.addRange(range);
        document.dispatchEvent(new Event('selectionchange'));
    });
    await act(async () => document.querySelector<HTMLButtonElement>('[aria-label="Copy the selected text"]')!.click());
    expect(write).toHaveBeenCalledExactlyOnceWith('ready');
    expect(document.body.textContent).toContain('Copied the selection');
});

it.each([390, 1440])('keeps keyboard focus and centres matches in a long log at %i px', (width) => {
    const media = window.matchMedia.bind(window);
    vi.spyOn(window, 'matchMedia').mockImplementation((query) => {
        const result = media(query);
        if (query.includes('width < 1024px')) Object.defineProperty(result, 'matches', { value: width < 1024 });
        return result;
    });
    const lines = Array.from({ length: 2100 }, (_, i) => ({
        t: '10:00',
        msg: i === 100 || i === 2000 ? 'found' : i % 2 ? 'one' : 'two',
        kind: 'info' as const,
    }));
    act(() => root.render(<LogViewer lines={lines} fileName="shop.log" />));
    const box = document.querySelector<HTMLElement>('[role=region]')!;
    const input = document.querySelector<HTMLInputElement>('input[type=search]')!;
    const key = (key: string, shiftKey = false) =>
        act(() => {
            document.activeElement!.dispatchEvent(new KeyboardEvent('keydown', { key, shiftKey, bubbles: true }));
        });
    Object.defineProperty(box, 'clientHeight', { value: 400 });
    key('/');
    expect(document.activeElement).toBe(input);
    act(() => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, 'found');
        input.dispatchEvent(new Event('input', { bubbles: true }));
    });
    const rowHeight = width < 1024 ? 44 : 22;
    expect(box.scrollTop).toBe(100.5 * rowHeight + 8 - 200);
    key('Enter');
    expect(box.scrollTop).toBe(2000.5 * rowHeight + 8 - 200);
    key('Enter', true);
    expect(box.scrollTop).toBe(100.5 * rowHeight + 8 - 200);
    key('Escape');
    expect(input.value).toBe('');
    expect(document.activeElement).toBe(input);
    key('Escape');
    expect(document.activeElement).not.toBe(input);
});
