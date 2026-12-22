// @vitest-environment happy-dom
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

const html = (headline: string, at: string) =>
    `<title>${headline}</title><main id="status" data-headline="${headline}"><h1>${headline}</h1>` +
    `<time data-updated datetime="${at}">${at}</time></main><p id="announce"></p>`;

beforeEach(() => {
    vi.useFakeTimers({ now: new Date('2026-12-22T10:00:00Z') });
    vi.resetModules();
    document.body.innerHTML = html('All systems operational', '2026-12-22T10:00:00Z');
});
afterEach(() => {
    vi.clearAllTimers();
    vi.useRealTimers();
    vi.unstubAllGlobals();
});

const time = () => document.querySelector('[data-updated]')!.textContent;

it('refreshes every minute and says a new headline', async () => {
    const fetched = vi.fn(async () => new Response(html('Shop is down', '2026-12-22T10:01:00Z')));
    vi.stubGlobal('fetch', fetched);
    await import('./status-page');
    expect(time()).toBe('just now');
    await vi.advanceTimersByTimeAsync(30_000);
    expect(time()).toBe('30 seconds ago');
    expect(fetched).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(31_000);
    expect(fetched).toHaveBeenCalledTimes(1);
    expect(document.querySelector('h1')!.textContent).toBe('Shop is down');
    expect(document.getElementById('announce')!.textContent).toBe('Shop is down');
    expect(time()).toBe('just now');
});

it('keeps the page and shows its age when the panel does not answer', async () => {
    vi.stubGlobal(
        'fetch',
        vi.fn(async () => Promise.reject(new TypeError('offline'))),
    );
    await import('./status-page');
    await vi.advanceTimersByTimeAsync(180_000);
    expect(document.querySelector('h1')!.textContent).toBe('All systems operational');
    expect(time()).toBe('3 minutes ago');
});
