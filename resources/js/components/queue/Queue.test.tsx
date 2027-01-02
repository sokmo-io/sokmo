// @vitest-environment happy-dom
import { act, type ComponentProps } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { siteDetail } from '@/lib/siteTesting';
import { QueuePanel } from '@/pages/Sites/Queue';
import type { Daemon } from '@/types/models';
import type { QueueStatus } from '@/types/pages';

const mock = vi.hoisted(() => ({ reload: vi.fn(), post: vi.fn(), start: vi.fn(), stop: vi.fn() }));
vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    router: mock,
    usePage: () => ({ url: '/sites/shop/queue', props: {} }),
    usePoll: () => mock,
}));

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

const site = siteDetail({ release_id: 7, workers: 2, queues: ['high', 'default'] });
const worker = { kind: 'worker', unit_name: 'shop-worker@.service', status: 'active' } as Daemon;
const row = (queue: string, pending: number, oldest_seconds: number | null, failed = 0) => ({
    queue,
    pending,
    reserved: 0,
    failed,
    oldest_seconds,
});
const status = (...queues: QueueStatus['queues']): QueueStatus => ({
    state: 'ready',
    counts_jobs: true,
    failed_store: 'here',
    queues,
    failed: queues
        .filter((one) => one.failed > 0)
        .map((one) => ({
            job_id: '83',
            name: 'SendReceipt',
            queue: one.queue,
            failed_at: '2026-12-20T00:00:00Z',
            error: 'No route',
        })),
});
function show(more: Partial<ComponentProps<typeof QueuePanel>> = {}) {
    act(() =>
        root.render(
            <QueuePanel
                site={site}
                worker={worker}
                states={['active', 'active']}
                status={status()}
                canDeploy
                canManage
                {...more}
            />,
        ),
    );
}
const text = (element: Element | null = document.body) => (element?.textContent ?? '').replaceAll('\u00A0', ' ');
const stop = (name: string) => text(document.querySelector(`[data-stop="${name}"]`));
/** The line from one stop to the next. */
const line = (from: string) => document.querySelector(`[data-stop="${from}"] [data-line]`)?.getAttribute('data-line');
const button = (words: string) =>
    [...document.querySelectorAll<HTMLElement>('button, a')].find((one) => one.textContent?.trim() === words);

it('is short for a quiet site', () => {
    show();
    expect(text(document.getElementById('queue-answer'))).toBe('No job waits.');
    expect(stop('waiting')).toContain('No job waits');
    expect(stop('workers')).toContain('2 workers run');
    expect(stop('failed')).toContain('No failed jobs');
    expect(line('waiting')).toBe('ok');
    expect(document.getElementById('queues-title')).toBeNull();
    expect(document.getElementById('failed-title')).toBeNull();
    // One queue with a few jobs stands in the picture already.
    show({ status: status(row('high', 3, 4)) });
    expect(stop('waiting')).toContain('3 jobs wait');
    expect(document.getElementById('queues-title')).toBeNull();
});

it('cuts the line where no worker takes the jobs, and leads to the queues', () => {
    show({ status: status(row('high', 1, 2), row('reports', 12, 7200)) });
    expect(line('waiting')).toBe('cut');
    expect(line('app')).toBe('plain');
    expect(stop('workers')).toContain('None takes reports');
    expect(text(document.querySelector('[aria-labelledby="queues-title"]'))).toContain('reportsNo worker takes it');
    expect(button('Change the queues')?.getAttribute('href')).toBe('/sites/shop/settings');
    // Who cannot change it gets no button, and the sentence still.
    show({ status: status(row('reports', 12, 7200)), canManage: false });
    expect(button('Change the queues')).toBeUndefined();
    expect(text()).toContain('No worker takes jobs from the queue “reports”.');
});

it('cuts the line when no worker runs, and restarts them', () => {
    const onRestart = vi.fn();
    show({ states: ['failed', 'failed'], onRestart });
    expect(line('waiting')).toBe('cut');
    expect(stop('workers')).toContain('No worker runs');
    expect(stop('workers')).toContain('Jobs wait until one runs again');
    act(() => button('Restart the workers')!.click());
    expect(onRestart).toHaveBeenCalledOnce();
    show({ states: ['failed', 'failed'] });
    expect(button('Restart the workers')).toBeUndefined();
    expect(button('Restart')).toBeUndefined();
    show({ restartError: 'Another restart runs.' });
    expect(text(document.querySelector('[role="alert"]'))).toContain('Another restart runs.');
});

it('draws no whole line to what it does not know', () => {
    for (const more of [
        { states: null },
        { states: ['active', 'unknown'] },
        // They can be late, or for a later time.
        { status: status(row('high', 12, 7200)) },
        { status: null },
        { status: 'locked' as const },
        { queue: { connection: 'sqs', driver: 'sqs' as const, waits_for_restart: false } },
        { queue: { connection: 'sqs', driver: 'sqs' as const, waits_for_restart: true } },
    ]) {
        show(more);
        expect(line('waiting')).toBe('unknown');
    }
    expect(stop('waiting')).toContain('Not counted');
});

it('does not judge the queues in the database when the workers look elsewhere', () => {
    for (const waits_for_restart of [true, false]) {
        show({
            queue: { connection: 'sqs', driver: 'sqs', waits_for_restart },
            status: status(row('reports', 2, 7200)),
        });
        expect(line('waiting')).toBe('unknown');
        expect(stop('workers')).not.toContain('reports');
        // The way to the environment stands beside the sentence, and not a second time.
        expect(button('Open Environment')).toBeDefined();
        expect(button('Environment')).toBeUndefined();
    }
    show();
    expect(button('Environment')).toBeDefined();
});

it('has no way to draw when no worker gets the jobs', () => {
    show({ queue: { connection: 'sync', driver: 'sync', waits_for_restart: false } });
    expect(document.querySelector('[data-stop]')).toBeNull();
    expect(text(document.getElementById('queue-answer'))).toBe('Jobs run inside the web request.');
});

it('leads from the sentence to the failed jobs', () => {
    show({ status: status(row('high', 0, null, 38)) });
    expect(stop('failed')).toContain('38 jobs failed');
    const title = document.getElementById('failed-title')!;
    const scroll = vi.fn();
    title.scrollIntoView = scroll;
    act(() => button('See the failed jobs')!.click());
    expect(scroll).toHaveBeenCalledOnce();
});

it('asks the server again when another answer came without the queue', () => {
    show({ status: undefined, states: undefined });
    expect(mock.reload).toHaveBeenCalledTimes(1);
    show();
    expect(mock.reload).toHaveBeenCalledTimes(1);
    // A restart leads back to the page, and its answer does not have them.
    show({ status: undefined, states: undefined });
    expect(mock.reload).toHaveBeenCalledTimes(2);
});

it('does not judge another jobs table or tell the owner to create it', () => {
    for (const reading of [
        status(),
        status(row('high', 3, 2), row('mail', 2, 1)),
        { ...status(), state: 'missing' as const, missing_tables: ['jobs', 'failed_jobs'] },
        { ...status(), missing_tables: ['jobs'] },
    ]) {
        show({ status: { ...reading, counts_jobs: false } });
        expect(text()).toContain('Sokmo cannot see the jobs');
        expect(text()).not.toMatch(/No job waits|keeps up|migrations|No table|Jobs by queue/);
        expect(line('waiting')).toBe('unknown');
    }
});

it('shows the configured default and follows only that queue', () => {
    const queue = {
        connection: 'database',
        driver: 'database' as const,
        waits_for_restart: false,
        default_queue: 'emails',
    };
    const unnamed = { ...site, queues: [] };
    show({ site: unnamed, queue, status: status(row('emails', 1, 2)) });
    expect(text()).toContain('Takes jobs from emails');
    expect(line('waiting')).toBe('ok');
    expect(button('Change the queues')).toBeUndefined();
    show({ site: unnamed, queue, status: status(row('default', 1, 2)) });
    expect(line('waiting')).toBe('cut');
    expect(button('Change the queues')).toBeDefined();
});

it('does not guess which queue the workers take', () => {
    const queue = {
        connection: 'database',
        driver: 'database' as const,
        waits_for_restart: false,
        default_queue: null,
    };
    for (const name of ['default', 'emails']) {
        show({ site: { ...site, queues: [] }, queue, status: status(row(name, 1, 2)) });
        expect(text()).not.toMatch(/keeps up|takes jobs from|Takes jobs from|Change the queues/);
        expect(line('waiting')).toBe('unknown');
        expect(stop('waiting')).toContain('1 job waits');
    }
});

it('shows a reservation even when no worker runs', () => {
    show({ states: ['failed'], status: status({ ...row('high', 0, null), reserved: 1 }, row('mail', 0, null)) });
    expect(stop('workers')).toContain('No worker runs');
    expect(stop('workers')).toContain('1 job is reserved');
    expect(text()).not.toMatch(/runs now|Running/);
    expect(text()).toContain('Reserved');
    show({ status: status({ ...row('high', 0, null), reserved: 1 }) });
    expect(line('waiting')).toBe('unknown');
});

it.each([status(), null])('refreshes a retained reading once on entry', (reading) => {
    show({ status: reading });
    expect(mock.reload).toHaveBeenCalledExactlyOnceWith(
        expect.objectContaining({ only: expect.arrayContaining(['queue_status', 'worker_states']) }),
    );
    expect(text()).toContain(reading ? 'No job waits' : 'Sokmo cannot see the jobs');
    expect(text()).not.toContain('Reading queues');
    show();
    expect(mock.reload).toHaveBeenCalledOnce();
});
