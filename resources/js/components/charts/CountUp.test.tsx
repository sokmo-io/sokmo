// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vite-plus/test';

import { percentDigits } from '@/lib/format';
import { CountUp } from './CountUp';

it.each([
    [8, false, undefined],
    [88.9, true, undefined],
    [100, false, (value: number) => percentDigits(value, 1)],
])('counts up to %d, with decimals only when the value has them', (value, decimals, format) => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.stubGlobal('IntersectionObserver', undefined);
    let tick: FrameRequestCallback = () => {};
    vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => {
        tick = callback;
        return 1;
    });
    vi.stubGlobal('cancelAnimationFrame', () => {});
    vi.spyOn(performance, 'now').mockReturnValue(0);
    const box = document.body.appendChild(document.createElement('div'));
    box.setAttribute('data-intro', '');
    const root = createRoot(box);
    try {
        act(() => root.render(<CountUp value={value} format={format} />));
        const figure = box.querySelector('[aria-hidden]')!;
        const seen: string[] = [];
        for (const time of [-20, 20, 60, 100, 160]) {
            act(() => tick(time));
            seen.push(figure.textContent!);
        }
        // The same number of characters all the way, so the unit beside it stays where it is.
        expect(new Set(seen.map((text) => text.length))).toEqual(new Set([String(value).length]));
        expect(new Set(seen).size).toBeGreaterThan(1);
        expect(seen.some((text) => text.includes('.'))).toBe(decimals);
        act(() => tick(280));
        expect(figure.textContent).toBe(String(value));
    } finally {
        act(() => root.unmount());
        box.remove();
        vi.restoreAllMocks();
        vi.unstubAllGlobals();
    }
});
