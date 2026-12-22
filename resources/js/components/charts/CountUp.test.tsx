// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vite-plus/test';

import { CountUp } from './CountUp';

it.each([
    [8, false],
    [88.9, true],
])('counts up to %d, with decimals only when the value has them', (value, decimals) => {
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
        act(() => root.render(<CountUp value={value} />));
        const figure = box.querySelector('[aria-hidden]')!;
        const seen: string[] = [];
        for (const time of [20, 60, 100, 160]) {
            act(() => tick(time));
            seen.push(figure.textContent!);
        }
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
