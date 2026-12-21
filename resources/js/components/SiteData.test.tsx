// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';
import Show from '@/pages/Sites/Show';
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
        'OverviewDeploymentsEnvironmentDatabaseQueueSettings',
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
