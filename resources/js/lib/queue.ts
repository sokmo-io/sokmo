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
