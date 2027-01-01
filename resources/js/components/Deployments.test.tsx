// @vitest-environment happy-dom
import { router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import DeploymentsIndex from '@/pages/Deployments/Index';
import type { ListedDeployment } from '@/types/models';
import type { DeploymentsIndexPageProps } from '@/types/pages';

const poll = vi.hoisted(() => vi.fn());
const page = vi.hoisted(() => ({
    url: '/deployments',
    flash: {},
    props: {
        auth: { user: { name: 'Ada' } },
        team: { id: 'acme' },
        teams: [{ id: 'acme', name: 'Acme', role: 'admin' }],
    },
}));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    usePage: () => page,
    usePoll: (interval: number, ask: () => object, options: object) => ({
        start: () => poll('start', interval, ask(), options),
        stop: () => poll('stop', interval),
    }),
}));

const shop = { id: 'site-shop', name: 'shop', domain: 'shop.example.com' };
const docs = { id: 'site-docs', name: 'docs', domain: 'docs.example.com' };
let root: Root;

beforeEach(() => {
    vi.clearAllMocks();
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    page.url = '/deployments';
    page.props.teams[0].role = 'admin';
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

function deploy(id: string, status: ListedDeployment['status'], extra: Partial<ListedDeployment> = {}) {
    return {
        id,
        site: { ...shop, branch: 'main', runtime: 'rust' },
        sha: '1a2b3c4',
        message: `Commit ${id}`,
        trigger: 'push',
        actor: 'GitHub',
        status,
        restored_healthy: null,
        serving: false,
        started_at: null,
        duration_ms: null,
        created_at: '2026-12-22T08:00:00Z',
        ...extra,
    } satisfies ListedDeployment;
}

function show(props: Partial<DeploymentsIndexPageProps> = {}) {
    act(() =>
        root.render(
            <DeploymentsIndex
                active={[]}
                deployments={[]}
                newer_page={null}
                older_page={null}
                filters={{ site: null, result: null }}
                sites={[shop, docs]}
                many_sites={false}
                site={null}
                {...props}
            />,
        ),
    );
}

function button(label: string) {
    return Array.from(document.querySelectorAll('button')).find((item) => item.textContent?.trim() === label);
}

it('puts the chosen filters in the address, each beside the other', () => {
    const get = vi.spyOn(router, 'get').mockImplementation(() => {});
    show({ deployments: [deploy('a', 'failed')], filters: { site: shop.id, result: null } });

    act(() => button('Failed')!.click());
    expect(get.mock.lastCall?.slice(0, 2)).toEqual(['/deployments', { site: shop.id, result: 'failed' }]);
    expect(get.mock.lastCall?.[2]?.replace).toBeUndefined();
    expect(button('Failed')!.getAttribute('aria-pressed')).toBe('true');

    act(() => button('All')!.click());
    expect(get.mock.lastCall?.[1]).toEqual({ site: shop.id });
});

it('marks the failed command on the deploy that went live and links to its step', () => {
    show({
        deployments: [
            deploy('live', 'succeeded', { serving: true, failed_after_live_step: 9 }),
            deploy('older', 'succeeded'),
        ],
    });

    const warning = document.querySelector<HTMLAnchorElement>('a[href="/deployments/live#step-9"]');
    expect(warning).not.toBeNull();
    warning!.focus();
    expect(document.activeElement).toBe(warning);
    expect(warning!.closest('.stretch-link')).toBeNull();
    expect(warning?.textContent).toContain('The command after going live failed');
    expect(warning?.closest('tr')?.textContent).toContain('Serving');
    expect(document.querySelectorAll('a[href*="#step-"]')).toHaveLength(1);
});

it('clears the filters when nothing matches', () => {
    const get = vi.spyOn(router, 'get').mockImplementation(() => {});
    show({ filters: { site: docs.id, result: 'rolled_back' } });

    expect(document.body.textContent).toContain('Nothing matches');
    act(() => button('Clear the filters')!.click());
    expect(get.mock.lastCall?.slice(0, 2)).toEqual(['/deployments', {}]);
});

it('keeps waiting and running deploys apart and asks less often when they finish', () => {
    const finished = deploy('done', 'succeeded', { serving: true, duration_ms: 31_000 });
    show({ active: [deploy('run', 'running'), deploy('wait', 'queued')], deployments: [finished] });

    const tables = Array.from(document.querySelectorAll('table'), (table) =>
        Array.from(table.querySelectorAll('a'), (link) => link.getAttribute('href')),
    );
    expect(tables).toEqual([['/deployments/run', '/deployments/wait'], ['/deployments/done']]);
    expect(document.querySelector('#active-title')?.textContent).toContain('In progress');
    expect(poll).toHaveBeenCalledWith(
        'start',
        3000,
        expect.anything(),
        expect.objectContaining({ background: 'pause' }),
    );

    poll.mockClear();
    show({ deployments: [deploy('run', 'succeeded', { duration_ms: 9_000 }), finished] });
    expect(document.querySelector('#active-title')).toBeNull();
    expect(poll).toHaveBeenCalledWith('stop', 3000);
    expect(poll).toHaveBeenCalledWith(
        'start',
        15000,
        expect.anything(),
        expect.objectContaining({ background: 'pause' }),
    );
});

it('finds a later push on an empty Running list without downloading the list again while quiet', () => {
    const reload = vi.spyOn(router, 'reload').mockImplementation(() => {});
    const filters = { site: null, result: 'running' as const };
    show({ filters, deploy_version: 'before' });
    const started = poll.mock.calls.find(([what]) => what === 'start');
    expect(started?.[1]).toBe(15000);
    const ask = started![2];
    expect(ask.only).toEqual(['deploy_news']);
    ask.onBeforeUpdate({ props: { deploy_news: 'before' } });
    expect(reload).not.toHaveBeenCalled();
    ask.onBeforeUpdate({ props: { deploy_news: 'after' } });
    expect(reload).toHaveBeenCalledExactlyOnceWith(
        expect.objectContaining({
            only: expect.arrayContaining(['active', 'deployments', 'failed_builds', 'deploy_version']),
            preserveErrors: true,
        }),
    );
    show({ filters, deploy_version: 'after', active: [deploy('push', 'running')] });
    expect(document.querySelector('a[href="/deployments/push"]')).not.toBeNull();
});

it('names the columns and offers no sorting, since the server sends one page at a time', () => {
    show({ deployments: [deploy('a', 'succeeded')] });
    const heads = Array.from(document.querySelectorAll('thead th'), (head) => head.textContent);
    expect(heads).toEqual(['Site', 'Commit', 'Status', 'Took', 'When']);
    expect(document.querySelectorAll('tbody tr:first-child > *')).toHaveLength(heads.length);
    expect(document.querySelector('thead button, thead [aria-sort]')).toBeNull();
});

it('links to the newer and the older page', () => {
    show({
        deployments: [deploy('a', 'succeeded')],
        newer_page: '/deployments?cursor=newer',
        older_page: '/deployments?cursor=older',
    });
    const links = Array.from(document.querySelectorAll('nav a'), (link) => link.getAttribute('href'));
    expect(links).toEqual(['/deployments?cursor=newer', '/deployments?cursor=older']);
});

it('offers a deploy only to people who may deploy', () => {
    show({ deployments: [deploy('a', 'succeeded')] });
    expect(button('Deploy a site')).toBeDefined();
    show({ deployments: [deploy('a', 'succeeded')], filters: { site: docs.id, result: null } });
    expect(button('Deploy docs')).toBeDefined();

    page.props.teams[0].role = 'viewer';
    show({ deployments: [deploy('a', 'succeeded')] });
    expect(button('Deploy a site')).toBeUndefined();
});

it('names the next step when there are no deploys', () => {
    show();
    expect(document.body.textContent).toContain('No deploys yet');
    expect(button('Deploy a site')).toBeDefined();
    expect(document.querySelector('[role="search"]')).toBeNull();

    show({ sites: [] });
    expect(document.querySelector('a[href="/sites/create"]')?.textContent).toContain('Create a site');

    page.props.teams[0].role = 'viewer';
    show({ sites: [] });
    expect(document.querySelector('a[href="/sites/create"]')).toBeNull();
});

it('shows the first line of a commit message and keeps the whole one as the tooltip', () => {
    const message = 'Merge the new checkout\n\n* Read the rate of the country';
    show({ active: [deploy('a', 'running', { message })], deployments: [deploy('b', 'succeeded', { message })] });
    const links = [...document.querySelectorAll('a[href^="/deployments/"]')].filter((link) =>
        link.textContent!.includes('Merge the new checkout'),
    );
    expect(links.length).toBeGreaterThan(1);
    for (const link of links) {
        expect(link.textContent).toBe('Merge the new checkout');
        expect(link.getAttribute('title')).toBe(message);
    }
});

it.each([390, 1440])('opens commits in the repository of each deployment at %i px', (width) => {
    vi.stubGlobal('innerWidth', width);
    const sha = 'a133255'.padEnd(40, 'f');
    const rows = [shop, docs].map((site) =>
        deploy(site.id, 'succeeded', {
            sha: 'a133255',
            full_sha: sha,
            site: { ...site, repository: `acme/${site.name}`, branch: 'main', runtime: 'rust' },
        }),
    );
    show({ deployments: rows });
    for (const { id, site } of rows) {
        const row = document.querySelector(`a[href="/deployments/${id}"]`)?.closest('[role="row"]');
        expect(row?.querySelector('a[target="_blank"]')?.getAttribute('href')).toBe(
            `https://github.com/acme/${site.name}/commit/${sha}`,
        );
    }
    expect(document.querySelector('a a, button a')).toBeNull();
});

it('leaves the row alone when the repository or hash is not a commit address', () => {
    for (const [repository, sha] of [
        ['', 'a133255'],
        ['acme/..', 'a133255'],
        ['acme/shop', 'a133255?view=1'],
    ]) {
        show({
            active: [deploy('run', 'running', { site: { ...shop, repository, branch: 'main', runtime: 'rust' }, sha })],
        });
        expect(document.querySelector('a[href="/deployments/run"]')).not.toBeNull();
        expect(document.querySelector('a[href*="/commit/"]')).toBeNull();
    }
});

it('does not offer a deploy when filtering by a newer site language', () => {
    show({
        sites: [shop, { ...docs, runtime: 'unknown' }],
        filters: { site: docs.id, result: null },
        deployments: [deploy('a', 'succeeded')],
    });
    expect(button('Deploy docs')).toBeUndefined();
});
