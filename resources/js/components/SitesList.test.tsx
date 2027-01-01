// @vitest-environment happy-dom
import { act, useMemo } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import type { SiteRow } from '@/types/models';

import { SitesList } from './SitesList';

const reload = vi.hoisted(() => vi.fn());
const page = vi.hoisted(() => ({ url: '/sites', component: 'Sites/Index', props: {} as Record<string, unknown> }));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    usePage: () => page,
    usePoll: (interval: number, ask: () => object) =>
        useMemo(() => {
            let timer: ReturnType<typeof setInterval>;
            return {
                start: () => (timer = setInterval(() => reload(ask()), interval)),
                stop: () => clearInterval(timer),
            };
            // eslint-disable-next-line react-hooks/exhaustive-deps
        }, []),
}));

const site = (id: string, status: SiteRow['status']): SiteRow => ({
    id,
    name: id,
    domain: `${id}.example.com`,
    runtime: 'rust',
    project_id: 'main',
    server_name: 'web-1',
    server_id: 'web-1',
    status,
    repository: `acme/${id}`,
});

let root: Root;
beforeEach(() => {
    vi.useFakeTimers();
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener() {}, removeEventListener() {} }));
    reload.mockReset();
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.useRealTimers();
    vi.unstubAllGlobals();
});

function show(sites: SiteRow[]) {
    page.props = { sites, sites_total: sites.length, read_at: '2026-12-24T10:00:00Z' };
    act(() => root.render(<SitesList sites={sites} />));
}
const wait = (seconds: number) => act(() => void vi.advanceTimersByTime(seconds * 1000));

it('also asks while nothing happens, so it hears when the checks stop', () => {
    show([site('blog', 'up'), site('shop', 'up')]);
    wait(60);
    expect(reload).toHaveBeenCalledTimes(4);
    expect(reload.mock.lastCall![0]).toMatchObject({
        only: ['sites', 'sites_total', 'read_at', 'fleet', 'unreachable_servers'],
        headers: { 'X-Sokmo-Since': '2026-12-24T10:00:00Z' },
    });

    // One poll at a time, and a faster one during a deploy.
    show([site('blog', 'up'), site('shop', 'deploying')]);
    reload.mockClear();
    wait(60);
    expect(reload).toHaveBeenCalledTimes(15);
});

it.each([390, 1440].flatMap((width) => [1, 10, 400].map((count) => [width, count])))(
    'uses the serving site’s repository at %i px among %i sites',
    (width, count) => {
        vi.stubGlobal('matchMedia', (query: string) => ({
            matches: width >= Number(/min-width: (\d+)/.exec(query)?.[1]),
            addEventListener() {},
            removeEventListener() {},
        }));
        const release_sha = 'a133255'.padEnd(40, 'a');
        show(Array.from({ length: count }, (_, n) => ({ ...site(`shop${n}`, 'up'), release_sha })));
        const links = [...document.querySelectorAll('a[aria-label="Open a133255 on GitHub"]')];
        expect(links.length).toBeGreaterThan(0);
        for (const link of links) {
            const name = link.closest('.group\\/ident.kbd-row')?.querySelector('a[href^="/sites/"]')?.textContent;
            expect(link.getAttribute('href')).toBe(`https://github.com/acme/${name}/commit/${release_sha}`);
            expect(link.parentElement?.closest('a, button')).toBeNull();
        }
    },
);

it('names both sites but offers deployment only for the known language', () => {
    const sites = [site('shop', 'up'), { ...site('blog', 'up'), runtime: 'unknown' as const }];
    page.props = { team: { id: 'a' }, teams: [{ id: 'a', role: 'owner' }] };
    act(() => root.render(<SitesList sites={sites} />));
    expect(document.body.textContent).toContain('blog');
    expect(document.querySelector('[aria-label="Deploy shop"]')).not.toBeNull();
    expect(document.querySelector('[aria-label="Deploy blog"]')).toBeNull();
});
