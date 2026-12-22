// @vitest-environment happy-dom
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { watchPageLoading } from './pageLoading';

type Listener = (event: { detail: { visit: object } }) => void;
const listeners = new Map<string, Listener>();
vi.mock('@inertiajs/react', () => ({
    router: {
        on: (name: string, listener: Listener) => {
            listeners.set(name, listener);
            return () => listeners.delete(name);
        },
    },
}));

const send = (name: 'start' | 'finish', visit: object) => listeners.get(name)!({ detail: { visit } });
const visit = (path: string, more: object = {}) => ({
    method: 'get',
    url: new URL(path, location.href),
    only: [],
    async: false,
    showProgress: true,
    interrupted: false,
    ...more,
});
const wait = (ms: number) => vi.advanceTimersByTime(ms);
const bar = () => document.querySelector<HTMLElement>('#page-progress');
const dimmed = () => document.documentElement.hasAttribute('data-leaving');
const busy = () => document.querySelector('main')!.getAttribute('aria-busy') === 'true';

let stop: () => void;
beforeEach(() => {
    vi.useFakeTimers();
    document.body.innerHTML = '<main></main>';
    stop = watchPageLoading();
});
afterEach(() => {
    stop();
    vi.useRealTimers();
});

it('shows nothing for a quick page', () => {
    const sites = visit('/sites');
    send('start', sites);
    wait(90);
    expect(busy()).toBe(false);
    wait(200);
    expect(busy()).toBe(true);
    send('finish', sites);
    expect(busy()).toBe(false);
    wait(2000);
    expect(bar()).toBeNull();
    expect(dimmed()).toBe(false);
});

it('dims a slow page, and finishes the bar in full view', () => {
    const sites = visit('/sites');
    send('start', sites);
    wait(310);
    expect(dimmed()).toBe(true);
    const shown = bar()!;
    send('finish', sites);
    // The next page is never dim; only the bar stays for its half second.
    expect(dimmed()).toBe(false);
    expect('done' in shown.dataset).toBe(false);
    wait(110);
    expect('done' in shown.dataset).toBe(true);
    wait(370);
    expect(bar()).toBe(shown);
    wait(30);
    expect(bar()).toBeNull();
});

it('keeps the same bar when a second click replaces the first', () => {
    const first = visit('/sites');
    send('start', first);
    wait(200);
    send('finish', { ...first, interrupted: true });
    const second = visit('/servers');
    send('start', second);
    // 300 ms from the first click, not from the second.
    wait(110);
    const shown = bar();
    expect(shown).not.toBeNull();
    send('finish', { ...second, interrupted: true });
    send('start', visit('/audit'));
    wait(1000);
    expect(bar()).toBe(shown);
    expect('done' in shown!.dataset).toBe(false);
    expect(dimmed()).toBe(true);
});

it('puts the page back when a visit stops without a successor', () => {
    const sites = visit('/sites');
    send('start', sites);
    wait(400);
    send('finish', { ...sites, interrupted: true });
    wait(1);
    expect(dimmed()).toBe(false);
    expect(busy()).toBe(false);
});

it('does not dim for a form, a filter or the same page, nor show background work', () => {
    for (const stays of [
        visit('/sites', { method: 'post' }),
        visit('/audit', { only: ['entries'] }),
        visit(location.pathname + '?tab=logs'),
    ]) {
        send('start', stays);
        wait(400);
        expect(bar()).not.toBeNull();
        expect(dimmed()).toBe(false);
        send('finish', stays);
        wait(1000);
    }
    const poll = visit('/sites', { async: true, showProgress: false });
    send('start', poll);
    wait(1000);
    expect(bar()).toBeNull();
    expect(busy()).toBe(false);
});
