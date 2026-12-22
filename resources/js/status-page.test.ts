// @vitest-environment happy-dom
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

const day = (label: string) => `<span class="day" data-day="${label}"></span>`;
const group = (name: string, open: boolean) =>
    `<details data-keep="${name}"${open ? ' open' : ''}><summary>${name}</summary></details>`;
const html = (headline: string, extra = '') =>
    `<title>${headline}</title><main id="status" data-headline="${headline}"><h2>${headline}</h2>` +
    `<a href="/status/acme.json">Data</a>` +
    `<div class="bar" role="img" aria-label="No trouble on any day." data-site="Shop">` +
    `${day('20 Dec 2026: Operational, 100%')}${day('21 Dec 2026: Down, 98%\nShop was down, 23 minutes')}` +
    `${day('22 Dec 2026: Operational, 100%')}</div>${extra}</main><p id="announce"></p>`;

const reload = vi.fn();
let added: Parameters<typeof document.addEventListener>[] = [];

beforeEach(() => {
    vi.useFakeTimers({ now: new Date('2026-12-22T10:00:00Z') });
    vi.resetModules();
    reload.mockReset();
    vi.spyOn(window.location, 'reload').mockImplementation(reload);
    delete document.documentElement.dataset.look;
    // Every test loads the script again, and the document stays.
    const add = document.addEventListener.bind(document);
    vi.spyOn(document, 'addEventListener').mockImplementation((...listener: (typeof added)[number]) => {
        added.push(listener);
        add(...listener);
    });
    document.body.innerHTML = html('All systems operational', group('Website', true) + group('API', false));
});
afterEach(() => {
    for (const [type, listener] of added) document.removeEventListener(type, listener);
    added = [];
    vi.clearAllTimers();
    vi.useRealTimers();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
});

const bar = () => document.querySelector<HTMLElement>('.bar')!;
const shown = () => document.querySelector<HTMLElement>('.day.shown')?.dataset.day?.slice(0, 11);
const open = () => Array.from(document.querySelectorAll('details'), (part) => part.open);
const press = (key: string) => bar().dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true }));

function answer(page: string, status = 200) {
    const fetched = vi.fn(async () => new Response(page, { status }));
    vi.stubGlobal('fetch', fetched);
    return fetched;
}

it('refreshes every minute and says a new headline', async () => {
    const fetched = answer(html('Down now: Shop'));
    await import('./status-page');
    await vi.advanceTimersByTimeAsync(30_000);
    expect(fetched).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(31_000);
    expect(fetched).toHaveBeenCalledTimes(1);
    expect(document.querySelector('h2')!.textContent).toBe('Down now: Shop');
    expect(document.getElementById('announce')!.textContent).toBe('Down now: Shop');
});

it('keeps the page when the panel does not answer', async () => {
    vi.stubGlobal(
        'fetch',
        vi.fn(async () => Promise.reject(new TypeError('offline'))),
    );
    await import('./status-page');
    await vi.advanceTimersByTimeAsync(180_000);
    expect(document.querySelector('h2')!.textContent).toBe('All systems operational');
});

it('goes from day to day with the keyboard, in one tab stop', async () => {
    await import('./status-page');
    expect(bar().tabIndex).toBe(0);
    expect(bar().getAttribute('role')).toBe('slider');
    expect(bar().getAttribute('aria-valuetext')).toBe('22 Dec 2026: Operational, 100%');
    press('ArrowLeft');
    expect(shown()).toBe('21 Dec 2026');
    expect(bar().getAttribute('aria-valuetext')).toBe('21 Dec 2026: Down, 98%. Shop was down, 23 minutes');
    press('PageDown');
    expect(shown()).toBe('20 Dec 2026');
    press('End');
    expect(shown()).toBe('22 Dec 2026');
    press('Escape');
    expect(shown()).toBeUndefined();
});

it('keeps the folded groups, the chosen day and the focus when it refreshes', async () => {
    await import('./status-page');
    const [website] = document.querySelectorAll('details');
    website.open = false;
    bar().focus();
    press('ArrowLeft');
    // The server opens a group that has a problem now, and nobody closed that one.
    answer(html('Problems with API', group('Website', true) + group('API', true)));
    const old = bar();
    await vi.advanceTimersByTimeAsync(61_000);
    expect(bar()).not.toBe(old);
    expect(open()).toEqual([false, true]);
    expect(shown()).toBe('21 Dec 2026');
    expect(document.activeElement).toBe(bar());
    answer(html('All systems operational', group('Website', true) + group('API', false)));
    await vi.advanceTimersByTimeAsync(61_000);
    expect(open()).toEqual([false, true]);
});

it('loads again when the look changed or the page is gone', async () => {
    answer(`<html data-look="new">${html('All systems operational')}</html>`);
    await import('./status-page');
    await vi.advanceTimersByTimeAsync(61_000);
    expect(reload).toHaveBeenCalledTimes(1);
    answer('', 404);
    await vi.advanceTimersByTimeAsync(61_000);
    expect(reload).toHaveBeenCalledTimes(2);
});

it('does not refresh the history page', async () => {
    document.body.innerHTML = '<main class="history"></main>';
    const fetched = answer('');
    await import('./status-page');
    await vi.advanceTimersByTimeAsync(180_000);
    expect(fetched).not.toHaveBeenCalled();
});
