// @vitest-environment happy-dom
import { act, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { usePasskeySupport } from '@/lib/passkeys';
import { DatabasePanel } from '@/pages/Sites/Database';
import { QueuePanel } from '@/pages/Sites/Queue';
import { siteDetail } from '@/lib/siteTesting';
import { RepositoryPicker } from './SiteSource';

const { answers } = vi.hoisted(() => ({ answers: [] as Array<(value: unknown) => void> }));
vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    router: { reload: vi.fn(), on: () => () => {} },
    usePage: () => ({ props: {} }),
    usePoll: () => ({ start: vi.fn(), stop: vi.fn() }),
}));
vi.mock('@/lib/panelHttp', () => ({
    panelJson: () => new Promise((resolve) => answers.push(resolve)),
    responseStatus: () => undefined,
}));

let root: Root;
const show = (page: ReactNode) => act(() => root.render(page));
const text = () => document.body.textContent;
const bars = () => document.querySelectorAll('[data-skeleton]').length;

beforeEach(() => {
    vi.useFakeTimers();
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    answers.length = 0;
    vi.useRealTimers();
    vi.unstubAllGlobals();
});

it('keeps the repositories on screen while they are asked for again', async () => {
    const tick = () => act(() => vi.advanceTimersByTimeAsync(1));
    const repository = { full_name: 'acme/shop', private: false, pushed_at: null, default_branch: 'main' };
    show(<RepositoryPicker choose={vi.fn()} />);
    await tick();
    expect(bars()).toBeGreaterThan(0);
    answers[0]({ repositories: [repository], settings_url: 'https://example.com' });
    await tick();
    expect(bars()).toBe(0);

    document.querySelector('a')!.click();
    act(() => void window.dispatchEvent(new Event('focus')));
    await tick();
    expect(answers).toHaveLength(2);
    expect(text()).toContain('acme/shop');
    expect(document.querySelector('[aria-busy=true]')).not.toBeNull();
    expect(bars()).toBe(0);
    answers[1]({ repositories: [{ ...repository, full_name: 'acme/blog' }], settings_url: 'https://example.com' });
    await tick();
    expect(text()).toContain('acme/blog');
    expect(document.querySelector('[aria-busy=true]')).toBeNull();
});

it('has the labels of the database tab in place before the numbers', () => {
    const labels = () => [...document.querySelectorAll('dt')].map((label) => label.textContent);
    const site = siteDetail({ name: 'store' });
    show(<DatabasePanel site={site} />);
    const before = labels();
    expect(text()).toContain('Largest tables');
    expect(bars()).toBeGreaterThan(0);
    const facts = { version: 18, connections: 2, bytes: 4096, tables: 1, largest: [{ name: 'jobs', bytes: 1024 }] };
    show(<DatabasePanel site={site} database={{ name: 'shop', role: 'shop', facts }} />);
    expect(labels()).toEqual(before);
    expect(bars()).toBe(0);
});

it('has the way of a job in place before the numbers', () => {
    const site = siteDetail({ name: 'store', queues: ['high', 'default'] });
    const stops = () => [...document.querySelectorAll('[data-stop]')].map((stop) => stop.getAttribute('data-stop'));
    show(<QueuePanel site={site} canDeploy={false} />);
    const before = stops();
    expect(before).toEqual(['app', 'waiting', 'workers', 'failed']);
    expect(bars()).toBeGreaterThan(0);
    expect(text()).toContain('Reading queues');
    show(<QueuePanel site={site} canDeploy={false} status={null} states={null} />);
    expect(stops()).toEqual(before);
    expect(bars()).toBe(0);
    expect(text()).toContain('Queue status is unavailable');
});

it('knows in the first render whether the browser has passkeys', () => {
    const seen: boolean[] = [];
    function Page() {
        seen.push(usePasskeySupport());
        return null;
    }
    vi.stubGlobal('PublicKeyCredential', class {});
    vi.stubGlobal('navigator', { credentials: { create: vi.fn(), get: vi.fn() } });
    show(<Page />);
    expect(new Set(seen)).toEqual(new Set([true]));
    renderToStaticMarkup(<Page />);
    expect(seen.at(-1)).toBe(false);
});
