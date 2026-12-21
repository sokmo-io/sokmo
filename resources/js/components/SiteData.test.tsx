// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';
import Show from '@/pages/Sites/Show';
import Deployment from '@/pages/Deployments/Show';
import { QueuePanel } from '@/pages/Sites/Queue';
import type { QueueStatus, SiteShowPageProps } from '@/types/pages';

const mock = vi.hoisted(() => ({ reload: vi.fn(), post: vi.fn(), start: vi.fn(), stop: vi.fn() }));
vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    router: mock,
    usePage: () => ({ url: '/sites/shop?tab=database', props: {} }),
    usePoll: () => mock,
    useForm: (data: object) => ({ data, errors: {} }),
}));

const site = {
    id: 'shop',
    name: 'store',
    slug: 'shop',
    base_dir: '/home/app/shop',
    domain: 'shop.test',
    binary_name: 'store',
    runtime: 'go',
    status: 'up',
    workers: 2,
    queues: ['high', 'default'],
} as const;
const props: SiteShowPageProps = {
    site: { ...site, queues: [...site.queues] },
    deployments: [],
    releases_kept: 0,
    rollback_target: null,
    pulse: [],
    latest_steps: [],
    uptime_days: [],
    can_manage: false,
    can_deploy: false,
    daemons: [{ kind: 'worker', unit_name: 'shop-worker@.service', status: 'failed' }],
    worker_states: ['active', 'failed'],
    database: {
        name: 'shop_2',
        role: 'shop_2',
        facts: { version: 18, connections: 2, bytes: 4096, tables: 1, largest: [{ name: 'public.jobs', bytes: 1024 }] },
    },
    queue_status: { state: 'missing', queues: [], failed: [] },
};
const status: QueueStatus = {
    state: 'ready',
    queues: [{ queue: 'high', pending: 2, oldest_seconds: 45, reserved: 1, failed: 1 }],
    failed: [
        {
            job_id: '83',
            name: '<b>Mail</b>',
            queue: 'high',
            failed_at: '2026-12-20T00:00:00Z',
            error: 'First line\n<script>bad()</script>',
        },
    ],
};
let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.clearAllMocks();
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});
function click(label: string, selector = 'button') {
    const button = Array.from(document.querySelectorAll<HTMLButtonElement>(selector)).find(
        (el) => el.querySelector('span:not(.grid)')?.textContent?.trim() === label || el.textContent?.trim() === label,
    );
    act(() => button!.click());
}

it('opens Database, gates the tunnel by personal access and refreshes statistics', () => {
    act(() => root.render(<Show {...props} />));
    expect(document.querySelector('nav[aria-label="Site sections"]')?.textContent).toBe(
        'OverviewDeploymentsLogsEnvironmentDatabaseQueueSettings',
    );
    expect(document.body.textContent).toContain('PostgreSQL 18');
    expect(document.body.textContent).toContain('public.jobs');
    expect(document.body.textContent).toContain('SSH access in Settings');
    expect(document.body.textContent).not.toContain('postgres://');
    click('Refresh');
    expect(mock.reload).toHaveBeenCalledWith(expect.objectContaining({ headers: { 'X-Sokmo-Refresh': 'database' } }));
    act(() =>
        root.render(
            <Show
                {...props}
                ssh_access={{
                    user: 'shop',
                    host: '192.0.2.1',
                    port: 22,
                    keys: [],
                    shared_sites: [],
                    available: [],
                    agent: true,
                    can_connect: true,
                    database_tunnel: 'ssh -N -L 5433:127.0.0.1:5432 shop@192.0.2.1',
                }}
            />,
        ),
    );
    expect(document.body.textContent).toContain('ssh -N -L 5433:127.0.0.1:5432 shop@192.0.2.1');
    expect(document.body.textContent).toContain('postgres://shop_2@127.0.0.1:5433/shop_2');
});

it('polls only on Queue and handles both empty states and per-instance unit states', () => {
    act(() => root.render(<Show {...props} />));
    click('Queue');
    expect(location.search).toBe('?tab=queue');
    expect(mock.start).toHaveBeenCalled();
    expect(document.body.textContent).toContain('This app has no queue tables. Run its migrations.');
    expect(document.body.textContent).toContain('./store migrate --force');
    expect(document.body.textContent).toContain('shop-worker@1.serviceRunning');
    expect(document.body.textContent).toContain('shop-worker@2.serviceFailed');
    act(() => root.render(<Show {...props} queue_status={{ state: 'unsupported', queues: [], failed: [] }} />));
    expect(document.body.textContent).toContain('database queue driver');
    mock.stop.mockClear();
    click('Database');
    expect(location.search).toBe('?tab=database');
    expect(mock.stop).toHaveBeenCalled();
});

it('escapes job text and asks before retrying all jobs', () => {
    act(() => root.render(<QueuePanel site={props.site} status={status} canDeploy={false} />));
    expect(document.body.textContent).not.toContain('Retry');
    expect(document.body.textContent).toContain('<b>Mail</b>');
    expect(document.querySelector('script')).toBeNull();
    expect(document.querySelector('summary')?.textContent).toBe('First line');
    expect(document.querySelector('pre')?.textContent).toContain('<script>bad()</script>');
    act(() => root.render(<QueuePanel site={props.site} status={status} canDeploy />));
    click('Retry all');
    expect(mock.post).not.toHaveBeenCalled();
    expect(document.querySelector('dialog[open]')?.textContent).toContain('Retry all failed jobs?');
    click('Retry all', 'dialog[open] button');
    expect(mock.post).toHaveBeenCalledWith('/sites/shop/queue', { action: 'retry_all' }, expect.anything());
});

function journal(messages: string[], cursor: string | null, missing = false) {
    return {
        ok: true,
        json: async () => ({
            lines: messages.map((msg) => ({ t: '2026-12-21T00:00:00Z', msg })),
            cursor,
            missing,
        }),
    };
}

it('reads the selected journal and filters framework levels, panics and stack frames', async () => {
    const fetch = vi
        .fn()
        .mockResolvedValueOnce(journal(['web ready'], 's=1'))
        .mockResolvedValueOnce(
            journal(
                [
                    '@1 2026-12-21T00:00:00.000000Z  WARN app: slow',
                    '@2 time=2026-12-21T00:00:00Z level=ERROR msg="failed"',
                    '@2 time=2026-12-21T00:00:00Z level=WARN msg="error recovered"',
                    '@2 panic: broken',
                    '@2 stack backtrace:',
                    '@2     0: app::run',
                    '@1 {"level":"warning","message":"retry"}',
                ],
                's=2',
            ),
        )
        .mockResolvedValueOnce(journal([], null, true));
    vi.stubGlobal('fetch', fetch);
    act(() => root.render(<Show {...props} />));
    await act(async () => click('Logs'));
    expect(location.search).toBe('?tab=logs');
    expect(fetch.mock.calls[0][0]).toBe('/sites/shop/logs?source=web&lines=200');
    expect(document.body.textContent).toContain('web ready');
    await act(async () => click('Worker'));
    expect(fetch.mock.calls[1][0]).toContain('source=worker');
    expect(document.body.textContent).not.toContain('web ready');
    expect(document.querySelector('[aria-label^="Download store-worker-"]')).toBeTruthy();
    const filters = document.querySelectorAll<HTMLButtonElement>('[aria-label="Show lines"] button');
    act(() => filters[1].click());
    const log = document.querySelector('[role="log"]')!;
    expect(log.textContent).toContain('slow');
    expect(log.textContent).toContain('retry');
    expect(log.textContent).toContain('error recovered');
    expect(log.textContent).not.toContain('failed');
    act(() => filters[2].click());
    expect(log.textContent).toContain('failed');
    expect(log.textContent).toContain('panic');
    expect(log.textContent).toContain('app::run');
    expect(log.textContent).not.toContain('slow');
    await act(async () => click('Scheduler'));
    expect(document.body.textContent).toContain('No scheduler unit');
});

it('polls only a visible live tab and keeps the cursor across idle polls', async () => {
    vi.useFakeTimers();
    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(false);
    try {
        const fetch = vi
            .fn()
            .mockResolvedValueOnce(journal(['first'], 's=a;i=1'))
            .mockResolvedValueOnce(journal([], null))
            .mockResolvedValueOnce(journal(['second'], 's=a;i=2'))
            .mockResolvedValueOnce(journal([], null));
        vi.stubGlobal('fetch', fetch);
        act(() => root.render(<Show {...props} />));
        await act(async () => click('Logs'));
        const tick = () =>
            act(async () => {
                await vi.advanceTimersByTimeAsync(3000);
            });
        await tick();
        expect(fetch).toHaveBeenCalledTimes(1);
        click('Live');
        hidden.mockReturnValue(true);
        await tick();
        expect(fetch).toHaveBeenCalledTimes(1);
        hidden.mockReturnValue(false);
        await tick();
        await tick();
        expect(fetch.mock.calls[1][0]).toContain('since=s%3Da%3Bi%3D1');
        expect(fetch.mock.calls[2][0]).toBe(fetch.mock.calls[1][0]);
        expect(document.querySelector('[role="log"]')?.textContent).toMatch(/first.*second/);
        click('Live');
        await tick();
        expect(fetch).toHaveBeenCalledTimes(3);
        click('Live');
        await act(async () => click('Worker'));
        expect(fetch.mock.calls[3][0]).toBe('/sites/shop/logs?source=worker&lines=200');
        expect(document.body.textContent).toContain('No log lines yet');
        click('Database');
        await tick();
        expect(fetch).toHaveBeenCalledTimes(4);
    } finally {
        hidden.mockRestore();
        vi.useRealTimers();
    }
});

it('loads a larger tail without duplicating lines or folding different workers together', async () => {
    const messages = Array.from({ length: 200 }, (_, i) => `@${1 + (i % 2)} job ${i}`);
    const fetch = vi
        .fn()
        .mockResolvedValueOnce(journal([], null))
        .mockResolvedValueOnce(journal(messages, 's=c'))
        .mockResolvedValueOnce(journal(['@1 older', ...messages], 's=c'));
    vi.stubGlobal('fetch', fetch);
    act(() => root.render(<Show {...props} />));
    await act(async () => click('Logs'));
    await act(async () => click('Worker'));
    expect(document.querySelectorAll('[data-line]')).toHaveLength(200);
    await act(async () => click('Load more'));
    expect(fetch.mock.calls[2][0]).toBe('/sites/shop/logs?source=worker&lines=400');
    expect(document.querySelectorAll('[data-line]')).toHaveLength(201);
    expect(document.querySelector('[data-line="1"]')?.textContent).toContain('@1 older');
    expect(document.body.textContent).not.toContain('Load more');
});

it.each([390, 1440])(
    'opens a successful deployment log on demand on phones and by default on desktop at %i px',
    (width) => {
        const previous = window.innerWidth;
        window.innerWidth = width;
        const t = '2026-12-20T00:00:00Z';
        try {
            act(() =>
                root.render(
                    <Deployment
                        site={props.site}
                        can_deploy={false}
                        deployment={{
                            id: 'deploy',
                            sha: 'abcdef0',
                            full_sha: 'abcdef0'.padEnd(40, '1'),
                            actor: 'Ada',
                            trigger: 'manual',
                            message: 'Ship it',
                            status: 'succeeded',
                            created_at: t,
                            started_at: t,
                            finished_at: t,
                            cause: null,
                            findings: null,
                            restored_healthy: null,
                        }}
                        steps={[{ position: 1, key: 'build', label: 'Build', status: 'ok', duration_ms: 12 }]}
                        log={[{ n: 1, t, step_key: 'build', msg: 'Compiled store', kind: 'info' }]}
                    />,
                ),
            );
            const log = document.querySelector<HTMLElement>('#deploy-log')!;
            expect(log.hidden).toBe(width < 1024);
            if (log.hidden) click('Show log');
            expect(log.textContent).toContain('Compiled store');
            click('Hide log');
            expect(log.hidden).toBe(true);
        } finally {
            window.innerWidth = previous;
        }
    },
);
