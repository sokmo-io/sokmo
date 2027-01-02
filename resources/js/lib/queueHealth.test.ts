import { describe, expect, it } from 'vite-plus/test';

import { queueNews, type QueueNews, type QueueSeen } from '@/lib/queueHealth';
import { siteDetail } from '@/lib/siteTesting';
import type { QueueDriver, QueueStatus, SiteQueue } from '@/types/pages';

const site = siteDetail({ release_id: 7, workers: 2, queues: ['high', 'default'] });
const on = (driver: QueueDriver, connection: string | null = driver): SiteQueue => ({
    connection,
    driver,
    waits_for_restart: false,
});
const row = (queue: string, pending: number, oldest: number | null = null, more = {}) => ({
    queue,
    pending,
    reserved: 0,
    failed: 0,
    oldest_seconds: oldest,
    ...more,
});
const ready = (...queues: QueueStatus['queues']): QueueStatus => ({
    state: 'ready',
    counts_jobs: true,
    failed_store: 'here',
    queues,
    failed: [],
});
const healthy: QueueSeen = { site, queue: on('database'), status: ready(), states: ['active', 'active'] };

/** The sentence, with plain spaces. */
function told(more: Partial<QueueSeen>): QueueNews {
    const news = queueNews({ ...healthy, ...more });
    if (!news) throw new Error('the page still asks');
    const plain = (text: string) => text.replaceAll('\u00A0', ' ');
    return { ...news, title: plain(news.title), text: plain(news.text) };
}
const old = ready(row('high', 12, 7200));

it('says nothing before both answers are there', () => {
    expect(queueNews({ ...healthy, status: undefined })).toBeNull();
    expect(queueNews({ ...healthy, states: undefined })).toBeNull();
});

it('says that the queue keeps up when no job waits for long', () => {
    expect(told({ status: ready(row('high', 2, 4), row('default', 1, 1, { reserved: 1 })) })).toEqual({
        tone: 'ok',
        title: 'The queue keeps up.',
        text: '3 jobs wait, the oldest for 4 s. 1 job is reserved.',
    });
    expect(told({ status: ready(row('high', 0, null, { reserved: 2 })) }).text).toBe('2 jobs are reserved.');
    expect(told({})).toEqual({ tone: 'ok', title: 'No job waits.', text: '2 workers are ready.' });
    expect(told({ states: ['active'] }).text).toBe('The worker is ready for the next one.');
});

it('names failed jobs of the whole table beside a queue that keeps up', () => {
    const failed = { failed: 38 };
    expect(told({ status: ready(row('high', 1, 4, failed)) })).toMatchObject({
        tone: 'warn',
        title: 'The queue keeps up, but 38 jobs failed.',
        lead: 'failed',
    });
    expect(told({ status: ready(row('high', 0, null, { failed: 1 })) }).title).toBe('No job waits, but 1 job failed.');
});

it('says that no worker runs, before everything else about the jobs', () => {
    expect(told({ states: ['failed', 'inactive'], status: old })).toEqual({
        tone: 'bad',
        title: 'No worker runs, so no job is done.',
        text: '12 jobs wait. The oldest came 2 h ago.',
        lead: 'restart',
    });
    for (const status of [null, 'locked', ready(row('reports', 3, 9))] as const)
        expect(told({ states: ['failed'], status }).title).toBe('No worker runs, so no job is done.');
    expect(told({ states: ['failed'], queue: on('sqs') }).tone).toBe('bad');
});

it('does not call workers broken that never had a release', () => {
    const fresh = { ...site, release_id: null };
    expect(told({ site: fresh, states: ['inactive', 'inactive'] })).toMatchObject({
        tone: 'neutral',
        title: 'The workers start with the first deploy.',
    });
    expect(told({ site: { ...fresh, release_unknown: true }, states: ['inactive'] }).tone).toBe('bad');
});

it('says how many of the workers do not run', () => {
    expect(told({ states: ['active', 'failed'], status: old })).toEqual({
        tone: 'warn',
        title: '1 of 2 workers does not run.',
        text: '12 jobs wait. The oldest came 2 h ago.',
        lead: 'restart',
    });
});

it('names a queue that no worker takes', () => {
    expect(told({ status: ready(row('high', 1, 2), row('reports', 12, 7200)) })).toEqual({
        tone: 'bad',
        title: 'No worker takes jobs from the queue “reports”.',
        text: '12 jobs wait there. The oldest came 2 h ago. Add it to the queues of the workers.',
        lead: 'queues',
    });
    expect(told({ status: ready(row('mail', 1, 2), row('reports', 1, 3)) }).title).toBe(
        'No worker takes jobs from the queue “mail” and 1 more.',
    );
});

it('does not take a reservation for progress', () => {
    for (const queue of ['reports', 'high']) {
        const news = told({ status: ready(row(queue, 0, null, { reserved: 1 })) });
        expect(news.tone).toBe('neutral');
        expect(news.title).not.toContain('keeps up');
        expect(news.text).toContain('1 job is reserved.');
    }
});

it('uses the app default only when the site names no queues', () => {
    const unnamed = { ...site, queues: [] };
    const queue = { ...on('database'), default_queue: 'emails' };
    const mail = ready(row('emails', 3, 2));
    expect(told({ site: unnamed, queue, status: mail }).title).toBe('The queue keeps up.');
    expect(told({ site: unnamed, queue, status: ready(row('default', 3, 2)) })).toMatchObject({
        tone: 'bad',
        title: 'No worker takes jobs from the queue “default”.',
        lead: 'queues',
    });
    expect(told({ queue, status: mail }).lead).toBe('queues');
});

it('says what is left in the database after a change of the connection', () => {
    const left = ready(row('high', 2, 90, { reserved: 1 }));
    expect(told({ queue: on('redis'), status: left })).toMatchObject({
        tone: 'warn',
        title: '3 jobs are left in the database, and no worker takes them.',
        lead: 'environment',
    });
    // The first connection of a failover can be the database, and an own one too.
    expect(told({ queue: on('failover'), status: left }).title).toBe('2 workers run.');
    expect(told({ queue: on('other', 'orders'), status: left }).title).toBe('2 workers run.');
});

describe('what is not known is never called good', () => {
    it('cannot tell old jobs from jobs for a later time', () => {
        const news = told({ status: old });
        expect(news).toMatchObject({ tone: 'neutral', title: '12 jobs have not started yet.', lead: 'log' });
        expect(news.text).toContain('The oldest came 2 h ago.');
        expect(news.text).toContain('for a worker or for a later time');
        expect(told({ status: ready(row('high', 1, 60)) }).tone).toBe('ok');
        expect(told({ status: ready(row('high', 1, 61)) }).tone).toBe('neutral');
        expect(told({ status: ready(row('high', 1, null)) }).tone).toBe('neutral');
    });

    it('does not take a silent server for workers that run', () => {
        for (const states of [
            null,
            [],
            ['unknown', 'unknown'],
            ['active', 'unknown'],
            ['failed', 'unknown', 'unknown'],
        ])
            for (const status of [ready(), ready(row('high', 1, 2))])
                expect(told({ states, status }).tone).not.toBe('ok');
        expect(told({ states: null }).title).toBe('Sokmo cannot see whether the workers run.');
        expect(told({ states: ['unknown', 'failed'] }).title).toBe('1 of 2 workers does not run.');
    });

    it('says when it cannot see the jobs', () => {
        expect(told({ status: null })).toMatchObject({ tone: 'warn', title: 'Sokmo cannot see the jobs now.' });
        expect(told({ status: 'locked' }).text).toContain('A table is in use');
        expect(told({ status: { ...ready(), state: 'unsupported' } }).title).toBe(
            'Sokmo cannot see the jobs of this site.',
        );
        expect(told({ status: { ...ready(), state: 'missing' } }).text).toContain('sokmo-agent 0.17.0');
    });

    it('says which table is missing', () => {
        const both = { ...ready(), state: 'missing' as const, missing_tables: ['jobs', 'failed_jobs'] };
        expect(told({ status: both })).toMatchObject({
            tone: 'warn',
            title: 'This app has no queue tables. Run its migrations.',
            command: './shop migrate --force',
        });
        expect(told({ status: { ...ready(), missing_tables: ['jobs'] } }).title).toBe(
            'This app has no table for its jobs. Run its migrations.',
        );
        expect(told({ status: { ...ready(), missing_tables: ['failed_jobs'] } })).toMatchObject({
            tone: 'warn',
            title: 'No job waits, but failed jobs are not kept.',
        });
    });

    it('does not promise that none failed when the app keeps them elsewhere', () => {
        expect(told({ status: { ...ready(), failed_store: 'elsewhere' } }).text).toContain('elsewhere');
        expect(told({ status: { ...ready(), failed_store: 'unknown' } }).text).toContain(
            'cannot tell whether any failed',
        );
    });

    it('does not judge a queue that it cannot count', () => {
        for (const driver of ['sqs', 'redis', 'beanstalkd', 'failover', 'other'] as const) {
            const news = told({ queue: on(driver) });
            expect(news).toMatchObject({ tone: 'neutral', title: '2 workers run.' });
            expect(news.text).toContain('Sokmo does not see how many jobs wait');
        }
        expect(told({ queue: on('sqs'), status: ready(row('high', 0, null, { failed: 3 })) })).toMatchObject({
            tone: 'warn',
            title: '3 jobs failed.',
            lead: 'failed',
        });
    });

    it('waits for a restart and for the setup', () => {
        const changed = { ...on('sqs'), waits_for_restart: true };
        expect(told({ queue: changed })).toMatchObject({
            tone: 'warn',
            title: 'The queue connection has changed.',
            lead: 'environment',
        });
        for (const more of [
            { setup_status: 'running' },
            { setup_status: 'pending' },
            { setup_status: 'failed' },
            { setup_status: 'unknown' },
            { setup_waiting: true },
        ] as const)
            expect(told({ site: { ...site, ...more } }).title).toBe('Sokmo cannot say yet whether the jobs are done.');
    });
});

it('says what happens to jobs that no worker gets', () => {
    expect(told({ queue: on('sync') })).toMatchObject({ tone: 'neutral', title: 'Jobs run inside the web request.' });
    expect(told({ queue: on('discard') })).toMatchObject({ tone: 'warn', title: 'Jobs are thrown away.' });
});
