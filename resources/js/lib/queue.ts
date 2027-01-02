import { usualWorkers } from '@/lib/horizon';
import type { HorizonNow } from '@/types/horizon';
import type { SiteDetail } from '@/types/models';
import type { QueueDriver, SiteQueue } from '@/types/pages';

/** What a new app has. */
export const USUAL_QUEUE: SiteQueue = { connection: 'database', driver: 'database', waits_for_restart: false };

/** The drivers that keep their jobs somewhere, for a worker to take. */
const places = {
    database: 'the database',
    sqs: 'Amazon SQS',
    redis: 'Redis',
    beanstalkd: 'Beanstalkd',
} as const;

/** The drivers without a worker: what happens to a job, as a title and after "its jobs". */
const without = {
    sync: ['Jobs run inside the web request', 'run inside the web request'],
    deferred: ['Jobs run right after the web request', 'run right after the web request, without a worker'],
    background: [
        'Jobs run after the web request',
        'run after the web request in a process of their own, without a worker',
    ],
    discard: ['Jobs are thrown away', 'are thrown away'],
} as const;

/** Where the jobs of a driver wait: "Amazon SQS". Null when only the app knows it, or when they wait nowhere. */
export const placeOf = (driver: QueueDriver): string | null =>
    driver in places ? places[driver as keyof typeof places] : null;

const isWithout = (driver: QueueDriver): driver is keyof typeof without => driver in without;

/** What happens to the jobs when no worker gets them: "run inside the web request". Null when workers do. */
export function withoutWorkers(driver: QueueDriver): string | null {
    return isWithout(driver) ? without[driver][1] : null;
}

/** Where the jobs go, and the one thing to know about it. */
export function queueWords(queue: SiteQueue): { title: string; note?: string } {
    if (queue.waits_for_restart) {
        return {
            title: 'The queue connection has changed',
            note: 'The app uses the new one after a restart or a deploy.',
        };
    }
    const { connection, driver } = queue;
    if (isWithout(driver)) {
        const note = driver === 'discard' ? 'None of them runs.' : 'Failed jobs are not listed here. Look in the logs.';
        return { title: without[driver][0], note };
    }
    if (driver === 'failover') {
        return {
            title: 'Jobs go to the first connection that takes them',
            note: 'The workers look only at the first one in config/queue.php.',
        };
    }
    if (driver === 'other') {
        return connection
            ? {
                  title: `Jobs go to ${connection}`,
                  note: 'A connection of the app. Sokmo does not count its waiting jobs.',
              }
            : { title: 'Where the jobs go is not known', note: 'Only the app can read QUEUE_CONNECTION.' };
    }
    if (queue.in_site_redis) {
        return { title: `Jobs go to ${places.redis}`, note: 'The Redis page shows how many are not done yet.' };
    }
    return {
        title: `Jobs go to ${places[driver]}`,
        note: driver === 'database' ? undefined : 'Sokmo does not count the jobs that wait there.',
    };
}

/** The same release check as Site::may_be_running. */
export const mayBeRunning = (site: SiteDetail) =>
    site.release_id !== null || site.running_sha != null || site.release_unknown;

/** The settings are saved before the server gets them, so what they say about the workers can be wrong until then. */
export const isSetUp = (site: SiteDetail) => (site.setup_status ?? 'ok') === 'ok' && !site.setup_waiting;

/** What the environment says is what runs, and the jobs wait in the site's database. */
export const waitsInDatabase = (queue: SiteQueue) => !queue.waits_for_restart && queue.driver === 'database';

/** What the workers take. */
export interface Taken {
    /** The connection that they read. Null for the app's own ones, for a failover and before a restart. */
    from: string | null;
    /** Null when nobody can say it, such as before a restart. */
    queues: string[] | null;
}

export const workerQueues = (site: SiteDetail, queue: SiteQueue) =>
    site.queues?.length ? site.queues : queue.default_queue ? [queue.default_queue] : null;

export function takenByWorkers({
    site,
    queue,
    horizonNow,
}: {
    site: SiteDetail;
    queue: SiteQueue;
    horizonNow?: HorizonNow | null;
}): Taken {
    const unsure = queue.waits_for_restart || queue.driver === 'failover' || queue.driver === 'other';
    const from = unsure ? null : queue.connection;
    if (!from || !usualWorkers(site, horizonNow) || !isSetUp(site)) return { from, queues: null };
    return { from, queues: workerQueues(site, queue) };
}

/** What no worker reads any more: the connection of a failed job, or its queue. */
export function strayFrom(taken: Taken, job: { connection?: string | null; queue: string }): string | undefined {
    if (taken.from && job.connection && job.connection !== taken.from) return job.connection;
    // PHP records the whole address of a queue in Amazon SQS, and an app can add to the name.
    return taken.queues && !job.queue.includes('/') && !taken.queues.includes(job.queue)
        ? `queue ${job.queue}`
        : undefined;
}
