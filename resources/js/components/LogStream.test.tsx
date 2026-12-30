// @vitest-environment happy-dom
import { HttpResponseError } from '@inertiajs/core';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { LogsPanel } from '@/pages/Sites/Logs';

const mock = vi.hoisted(() => ({ request: vi.fn() }));
vi.mock('@inertiajs/react', () => ({ Link: 'a', http: { getClient: () => mock } }));

class FakeSource extends EventTarget {
    static opened: FakeSource[] = [];
    onerror: (() => void) | null = null;
    closed = false;
    constructor(readonly url: string) {
        super();
        FakeSource.opened.push(this);
    }
    close() {
        this.closed = true;
    }
    send(name: string, data: object, lastEventId = '') {
        this.dispatchEvent(new MessageEvent(name, { data: JSON.stringify(data), lastEventId }));
    }
    lines(from: number, to: number, extra: object = {}) {
        const lines = Array.from({ length: to - from + 1 }, (_, i) => line(from + i));
        this.send('lines', { lines, skipped: 0, start: null, ...extra }, `s=a;i=${to}`);
    }
    live(waiting = 0, partial = false) {
        this.send('state', { state: 'live', waiting, partial });
    }
}

/** Without digits, because the viewer folds lines that differ only in numbers. */
const said = (n: number) => `line ${String(n).replace(/\d/g, (digit) => 'ghijklmnop'[Number(digit)])}`;
const line = (n: number) => ({ t: '2026-12-23T10:00:00Z', msg: said(n) });
const latest = () => FakeSource.opened.at(-1)!;
const pass = (ms: number) =>
    act(async () => {
        await vi.advanceTimersByTimeAsync(ms);
    });
const text = () => document.body.textContent ?? '';
const log = () => Array.from(document.querySelectorAll('[data-line]'), (row) => row.textContent);
const numbers = () => Array.from(document.querySelectorAll('[data-line]'), (row) => row.getAttribute('data-line'));
const press = (name: RegExp) =>
    act(async () => {
        const buttons = Array.from(document.querySelectorAll('button'));
        const button = buttons.find((one) => name.test(one.getAttribute('aria-label') ?? one.textContent ?? ''));
        expect(button, String(name)).toBeTruthy();
        button!.click();
    });

let root: Root;
let hidden: ReturnType<typeof vi.spyOn>;

beforeEach(async () => {
    vi.useFakeTimers();
    vi.stubGlobal('EventSource', FakeSource);
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(false);
    FakeSource.opened = [];
    mock.request.mockReset().mockResolvedValue({ status: 204, data: '', headers: {} });
    document.body.innerHTML = '<div id="app"></div>';
    root = createRoot(document.getElementById('app')!);
    await act(async () =>
        root.render(<LogsPanel siteId="shop" name="store" source="web" streams onSourceChange={() => {}} />),
    );
});

afterEach(async () => {
    await act(async () => root.unmount());
    vi.useRealTimers();
    vi.unstubAllGlobals();
    hidden.mockRestore();
});

async function start(to = 3) {
    latest().live(to);
    latest().lines(1, to);
    await pass(300);
}

it('shows one stream as it comes and asks for nothing else', async () => {
    expect(latest().url).toBe('/sites/shop/logs/stream?source=web');
    expect(text()).toContain('Reading logs…');
    await start();
    expect(log()).toHaveLength(3);
    expect(numbers()).toEqual(['1', '2', '3']);
    latest().lines(4, 4);
    await pass(300);
    expect(log().at(-1)).toContain(said(4));
    expect(text()).toContain('Live');
    await pass(60_000);
    expect(FakeSource.opened).toHaveLength(1);
    expect(mock.request).not.toHaveBeenCalled();
    await act(async () => root.unmount());
    expect(latest().closed).toBe(true);
    root = createRoot(document.getElementById('app')!);
});

it('keeps what comes while it is paused', async () => {
    await start();
    await press(/^Live\. Pause/);
    latest().lines(4, 5);
    await pass(300);
    expect(log()).toHaveLength(3);
    expect(text()).toContain('Paused. 2 new lines wait.');
    expect(latest().closed).toBe(false);
    await press(/^Paused\. Show/);
    expect(log().at(-1)).toContain(said(5));
    expect(numbers()).toEqual(['1', '2', '3', '4', '5']);
});

it('says how many lines did not fit while it was paused', async () => {
    await start();
    await press(/^Live\. Pause/);
    for (let from = 4; from < 2504; from += 500) latest().lines(from, from + 499);
    await pass(300);
    expect(text()).toContain('2,500 new lines wait');
    await press(/^Paused\. Show/);
    expect(text()).toContain('2,000 lines');
    expect(text()).toContain(said(2503));
});

it('connects again after the last entry and says so meanwhile', async () => {
    await start();
    act(() => latest().onerror!());
    expect(latest().closed).toBe(true);
    expect(text()).toContain('Offline');
    expect(text()).toContain('Reconnecting…');
    expect(log()).toHaveLength(3);
    await pass(1000);
    expect(FakeSource.opened).toHaveLength(2);
    expect(latest().url).toBe('/sites/shop/logs/stream?source=web&after=s%3Da%3Bi%3D3');
    latest().live();
    latest().lines(4, 4);
    await pass(300);
    expect(numbers()).toEqual(['1', '2', '3', '4']);
    expect(text()).not.toContain('Reconnecting');
});

it('stops when the panel says that this person may not read it any more', async () => {
    await start();
    mock.request.mockRejectedValue(new HttpResponseError('Forbidden', { status: 403, data: '', headers: {} }, ''));
    latest().send('end', { reason: 'access' });
    await pass(60_000);
    expect(mock.request.mock.calls[0][0].url).toBe('/sites/shop/logs/stream?source=web&after=s%3Da%3Bi%3D3&probe=1');
    expect(text()).toContain('You can no longer read this log.');
    expect(FakeSource.opened).toHaveLength(1);
});

it('opens the next stream when one has lasted long enough', async () => {
    await start();
    latest().send('end', { reason: 'renew' });
    await pass(200);
    expect(FakeSource.opened).toHaveLength(2);
    expect(latest().url).toContain('after=');
    expect(text()).not.toContain('Offline');
});

it('rests in a hidden tab and goes on when it is shown', async () => {
    await start();
    const turn = (next: boolean) => {
        hidden.mockReturnValue(next);
        act(() => void document.dispatchEvent(new Event('visibilitychange')));
    };
    turn(true);
    await pass(20_000);
    turn(false);
    await pass(20_000);
    expect(latest().closed).toBe(false);
    turn(true);
    await pass(30_000);
    expect(latest().closed).toBe(true);
    turn(false);
    expect(FakeSource.opened).toHaveLength(2);
    expect(latest().url).toContain('after=');
});

it('stops after half an hour without a touch and continues on request', async () => {
    await start();
    await pass(20 * 60_000);
    window.dispatchEvent(new Event('keydown'));
    await pass(20 * 60_000);
    expect(latest().closed).toBe(false);
    await pass(11 * 60_000);
    expect(latest().closed).toBe(true);
    expect(text()).toContain('Stopped after 30 minutes without use.');
    await press(/^Continue$/);
    expect(FakeSource.opened).toHaveLength(2);
    latest().live();
    await pass(300);
    expect(text()).toContain('Live');
    expect(log()).toHaveLength(3);
});

it('says when lines are missing', async () => {
    await start();
    latest().lines(10, 11, { skipped: 1234 });
    await pass(300);
    expect(log()[3]).toContain('1,234 lines skipped here');
    expect(text()).toMatch(/lines ?1,234 lines skipped/);
    latest().lines(50, 51, { start: 'gone' });
    await pass(300);
    expect(log()).toHaveLength(2);
    expect(text()).toContain('Older lines are gone from the server.');
});

it('tells a silent server from a lost panel and a full panel', async () => {
    await start();
    act(() => latest().send('state', { state: 'silent', waiting: 0, partial: false }));
    expect(text()).toContain('No answer');
    expect(text()).toContain('The server does not answer. Trying again…');
    act(() => latest().send('end', { reason: 'limit-person' }));
    expect(text()).toContain('You have too many logs open.');
    await press(/^Try again$/);
    expect(FakeSource.opened).toHaveLength(2);
});

it('says why there is no log, with one step', async () => {
    const draw = (streams: boolean) =>
        act(async () =>
            root.render(
                <LogsPanel
                    siteId="shop"
                    name="store"
                    source="web"
                    streams={streams}
                    server="/servers/one"
                    onSourceChange={() => {}}
                />,
            ),
        );
    await draw(true);
    act(() => latest().send('state', { state: 'silent', waiting: 0, partial: false }));
    expect(text()).toContain('Nothing is lost: the log stays on the server.');
    expect(document.querySelector('a')?.getAttribute('href')).toBe('/servers/one');
    act(() => latest().send('end', { reason: 'removed' }));
    expect(text()).toContain('This site was removed');
    expect(document.querySelector('a')?.getAttribute('href')).toBe('/sites');

    // An older agent: one read that fails, and the next one that does not.
    mock.request.mockRejectedValueOnce(new Error('502'));
    await draw(false);
    await pass(10);
    expect(text()).toContain('The server gave no log');
    mock.request.mockResolvedValue({
        status: 200,
        data: JSON.stringify({ lines: [line(1)], cursor: 's=1', missing: false }),
        headers: {},
    });
    await press(/^Try again$/);
    await pass(10);
    expect(log()).toHaveLength(1);
    expect(text()).not.toContain('The server gave no log');
});

it('puts older lines in front without changing the numbers', async () => {
    latest().live(200);
    latest().lines(301, 500);
    await pass(300);
    const first = numbers()[0];
    const tail = Array.from({ length: 450 }, (_, i) => line(i + 52));
    mock.request.mockResolvedValue({ status: 200, data: JSON.stringify({ lines: tail }), headers: {} });
    await press(/^Load more$/);
    await pass(10);
    expect(mock.request.mock.calls[0][0].url).toBe('/sites/shop/logs/lines?source=web&lines=450');
    expect(text()).toContain('449 lines');
    expect(document.querySelector(`[data-line="${first}"]`)?.textContent).toContain(said(301));
    expect(document.querySelector(`[data-line="${Number(first) - 1}"]`)?.textContent).toContain(said(300));
});
