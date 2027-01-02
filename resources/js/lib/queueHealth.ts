import { TABLE_LOCKED } from '@/lib/databaseChoice';
import { formatDuration, formatNumber, plural } from '@/lib/format';
import {
    isSetUp,
    mayBeRunning,
    placeOf,
    queueWords,
    takenByWorkers,
    waitsInDatabase,
    withoutWorkers,
} from '@/lib/queue';
import type { Answer } from '@/lib/redis';
import type { HorizonNow } from '@/types/horizon';
import type { SiteDetail } from '@/types/models';
import type { Locked, QueueStatus, SiteQueue } from '@/types/pages';

/** What the page knows about a queue. Undefined: the server is asked. Null: it did not say it. */
export interface QueueSeen {
    site: SiteDetail;
    queue: SiteQueue;
    status: QueueStatus | Locked | null | undefined;
    /** The state of each worker. */
    states: string[] | null | undefined;
    horizonNow?: HorizonNow | null;
}

/** The one thing that helps. */
export type QueueLead = 'restart' | 'queues' | 'environment' | 'failed' | 'log';

/** How the queue is, in one sentence. */
export interface QueueNews extends Answer {
    lead?: QueueLead;
    /** A command that helps, which the text ends with. */
    command?: string;
}

/** A job that came at most so long ago does not wait too long, whatever it waits for. */
const SOON = 60;

/** How many workers run. Undefined while the server is asked, null when it does not say a word about them. */
export interface WorkersNow {
    all: number;
    running: number;
    /** They ended. Every other state, such as one that starts again and again, is not known. */
    stopped: number;
}

export function workersNow(states: string[] | null | undefined): WorkersNow | null | undefined {
    if (!states) return states;
    const count = (...of: string[]) => states.filter((state) => of.includes(state)).length;
    return states.length
        ? { all: states.length, running: count('active'), stopped: count('failed', 'inactive') }
        : null;
}

const allRun = (workers: WorkersNow | null | undefined) => Boolean(workers && workers.running === workers.all);
const noneRuns = (workers: WorkersNow | null | undefined) => Boolean(workers && workers.stopped === workers.all);

type QueueRow = QueueStatus['queues'][number];

/** The jobs in the site's database. Null when the database does not have them, or did not say it. */
export interface JobsNow {
    /** Not taken yet. Some can be for a later time. */
    pending: number;
    reserved: number;
    /** In seconds: how long ago the oldest of those came that nobody took. */
    oldest: number | null;
    /** Queues with jobs that no worker takes. */
    untaken: QueueRow[];
    coverageKnown: boolean;
}

const sum = (rows: QueueRow[], key: 'pending' | 'reserved' | 'failed') => rows.reduce((all, row) => all + row[key], 0);

function oldestOf(rows: QueueRow[]): number | null {
    const ages = rows.flatMap((row) => row.oldest_seconds ?? []);
    return ages.length ? Math.max(...ages) : null;
}

export const lacks = (status: QueueStatus, table: 'jobs' | 'failed_jobs') =>
    Boolean(status.missing_tables?.includes(table));

const answered = (status: QueueSeen['status']): QueueStatus | null =>
    status && status !== 'locked' && status.state === 'ready' ? status : null;

export const unseenJobs = ({ queue, status }: QueueSeen) =>
    waitsInDatabase(queue) && status && status !== 'locked' && status.state !== 'unsupported' && !status.counts_jobs;

export function jobsNow(seen: QueueSeen): JobsNow | null {
    const status = answered(seen.status);
    if (!status || unseenJobs(seen) || lacks(status, 'jobs')) return null;
    const waiting = status.queues.filter((row) => row.pending > 0);
    // After a change of the connection, the workers look elsewhere, whatever their queues are called.
    const here = waitsInDatabase(seen.queue) ? waiting : [];
    const taken = takenByWorkers(seen);
    return {
        pending: sum(waiting, 'pending'),
        reserved: sum(status.queues, 'reserved'),
        oldest: oldestOf(waiting),
        untaken: here.filter((row) => taken.queues && !taken.queues.includes(row.queue)),
        coverageKnown: taken.queues !== null,
    };
}

/** All failed jobs in the table that Sokmo reads, not only the latest 50. Null when there is no such table. */
export function failedNow({ status: read }: Pick<QueueSeen, 'status'>): number | null {
    const status = answered(read);
    return status && !lacks(status, 'failed_jobs')
        ? Math.max(sum(status.queues, 'failed'), status.failed.length)
        : null;
}

/** No job waits for long. An older one can be late or for a later time, which the server does not say. */
export const movesOn = ({ pending, reserved, oldest, coverageKnown }: JobsNow) =>
    pending ? coverageKnown && oldest !== null && oldest <= SOON : !reserved;

/** How long ago a job came. The server counts whole seconds. */
export const jobAge = (seconds: number) => (seconds < 10 ? `${seconds}\u00A0s` : formatDuration(seconds * 1000));
const came = (seconds: number | null) => (seconds === null ? '' : ` The oldest came ${jobAge(seconds)} ago.`);
const waitWords = (count: number) => `${plural(count, 'job')} ${count === 1 ? 'waits' : 'wait'}`;
export const failedWords = (count: number) => `${plural(count, 'job')} failed`;
/** the queue “mail”, or the queue “mail” and 2 more. */
const queueNames = (rows: QueueRow[]) =>
    `the queue “${rows[0].queue}”${rows.length > 1 ? ` and ${formatNumber(rows.length - 1)} more` : ''}`;

/** The way of a job leads past the workers, or the server does not have the settings yet. */
function beforeWorkers({ site, queue }: QueueSeen): QueueNews | null {
    const { title, note = '' } = queueWords(queue);
    if (queue.waits_for_restart) return { tone: 'warn', title: `${title}.`, text: note, lead: 'environment' };
    if (withoutWorkers(queue.driver)) {
        const thrown = queue.driver === 'discard';
        return {
            tone: thrown ? 'warn' : 'neutral',
            title: `${title}.`,
            text: note,
            lead: thrown ? 'environment' : undefined,
        };
    }
    if (isSetUp(site)) return null;
    const failed = site.setup_status === 'failed' && !site.setup_waiting;
    return {
        tone: failed ? 'warn' : site.setup_status === 'unknown' ? 'neutral' : 'busy',
        title: 'Sokmo cannot say yet whether the jobs are done.',
        text: failed ? 'The last setup failed. Retry it first.' : 'The setup of the site has to end first.',
    };
}

function nobodyWorks({ site }: QueueSeen, workers: WorkersNow | null, jobs: JobsNow | null): QueueNews | null {
    if (!noneRuns(workers)) return null;
    if (!mayBeRunning(site))
        return {
            tone: 'neutral',
            title: 'The workers start with the first deploy.',
            text: 'Until then, no job is done.',
        };
    return {
        tone: 'bad',
        title: 'No worker runs, so no job is done.',
        text: jobs?.pending ? `${waitWords(jobs.pending)}.${came(jobs.oldest)}` : 'New jobs wait until one runs again.',
        lead: 'restart',
    };
}

/** The database does not say how the jobs are. */
function notRead(seen: QueueSeen): QueueNews | null {
    const { site, queue, status } = seen;
    if (unseenJobs(seen))
        return {
            tone: 'neutral',
            title: 'Sokmo cannot see the jobs of this site.',
            text: 'The app may use another table or database. Check its queue settings.',
        };
    if (status === null || status === 'locked')
        return {
            tone: status ? 'neutral' : 'warn',
            title: 'Sokmo cannot see the jobs now.',
            text: status ? TABLE_LOCKED : 'Queue status is unavailable. Check site setup and the server connection.',
        };
    if (!status || !waitsInDatabase(queue)) return null;
    if (status.state === 'unsupported')
        return {
            tone: 'neutral',
            title: 'Sokmo cannot see the jobs of this site.',
            text: 'This site has no database that Sokmo can look into, so its jobs are not listed here.',
        };
    if (status.state === 'missing' && !status.missing_tables?.length)
        return {
            tone: 'neutral',
            title: 'Sokmo cannot tell which queue tables are there.',
            text: 'To look, the server of the database needs sokmo-agent 0.17.0.',
        };
    if (!lacks(status, 'jobs')) return null;
    return {
        tone: 'warn',
        title:
            status.state === 'missing'
                ? 'This app has no queue tables. Run its migrations.'
                : 'This app has no table for its jobs. Run its migrations.',
        text: 'Include the queue tables in your migrations and deploy, or run this in the current release:',
        command: `${site.runtime === 'php' ? 'php artisan' : `./${site.binary_name}`} migrate --force`,
    };
}

/** Jobs are where no worker looks. */
function leftAlone({ queue }: QueueSeen, jobs: JobsNow | null): QueueNews | null {
    if (!jobs) return null;
    if (queue.driver !== 'database') {
        const left = jobs.pending + jobs.reserved;
        // The app's own connection and a failover can lead to the database too.
        if (!left || !placeOf(queue.driver)) return null;
        return {
            tone: 'warn',
            title: `${plural(left, 'job')} ${left === 1 ? 'is' : 'are'} left in the database, and no worker takes ${left === 1 ? 'it' : 'them'}.`,
            text: `The workers look only in ${placeOf(queue.driver)}. Set QUEUE_CONNECTION to database until the old jobs are done.`,
            lead: 'environment',
        };
    }
    const rows = jobs.untaken;
    if (!rows.length) return null;
    const there = `${waitWords(sum(rows, 'pending'))} there.${came(oldestOf(rows))}`;
    return {
        tone: 'bad',
        title: `No worker takes jobs from ${queueNames(rows)}.`,
        text: `${there} Add ${rows.length > 1 ? 'them' : 'it'} to the queues of the workers.`,
        lead: 'queues',
    };
}

/** Nothing stands still for certain, and Sokmo does not know that all is well. */
function unsure({ queue }: QueueSeen, workers: WorkersNow | null, jobs: JobsNow | null): QueueNews | null {
    const waiting = jobs?.pending ? `${waitWords(jobs.pending)}.${came(jobs.oldest)}` : '';
    if (workers?.stopped)
        return {
            tone: 'warn',
            title: `${formatNumber(workers.stopped)} of ${plural(workers.all, 'worker')} ${workers.stopped === 1 ? 'does' : 'do'} not run.`,
            text: waiting || 'Jobs can wait longer until all of them run again.',
            lead: 'restart',
        };
    if (!allRun(workers))
        return {
            tone: 'neutral',
            title: 'Sokmo cannot see whether the workers run.',
            text: waiting || 'It asks the server again by itself.',
        };
    if (queue.driver !== 'database') return null;
    if (!jobs?.pending || movesOn(jobs)) return null;
    return {
        tone: 'neutral',
        title: `${plural(jobs.pending, 'job')} ${jobs.pending === 1 ? 'has' : 'have'} not started yet.`,
        text: `${came(jobs.oldest)} Sokmo cannot tell whether ${jobs.pending === 1 ? 'it waits' : 'they wait'} for a worker or for a later time that your app chose.`.trim(),
        lead: 'log',
    };
}

/** Why an empty list of failures proves nothing. */
function failuresUnseen(status: QueueStatus): string {
    if (status.failed_store === 'elsewhere') return ' The app keeps its failed jobs elsewhere.';
    return status.failed_store === 'unknown' ? ' Sokmo cannot tell whether any failed.' : '';
}

export const reservedWords = (count: number) => `${plural(count, 'job')} ${count === 1 ? 'is' : 'are'} reserved`;

function jobWords({ pending, reserved, oldest }: JobsNow, workers: number): string {
    const held = reserved ? `${reservedWords(reserved)}.` : '';
    if (pending) return `${waitWords(pending)}, the oldest for ${jobAge(oldest ?? 0)}. ${held}`.trim();
    if (held) return held;
    return workers === 1 ? 'The worker is ready for the next one.' : `${plural(workers, 'worker')} are ready.`;
}

/** The workers run and take what there is. */
function works(seen: QueueSeen, status: QueueStatus, workers: WorkersNow, jobs: JobsNow | null): QueueNews {
    const failed = status.failed_store === 'here' ? failedNow(seen) : 0;
    if (!waitsInDatabase(seen.queue) || !jobs) {
        const where = placeOf(seen.queue.driver);
        const unseen = `Sokmo does not see how many jobs wait${where ? ` in ${where}` : ''}.`;
        if (failed) return { tone: 'warn', title: `${failedWords(failed)}.`, text: unseen, lead: 'failed' };
        const title = workers.all === 1 ? 'The worker runs.' : `${plural(workers.all, 'worker')} run.`;
        return { tone: 'neutral', title, text: `${unseen}${failuresUnseen(status)}` };
    }
    const held = !jobs.pending && jobs.reserved > 0;
    const good = jobs.pending ? 'The queue keeps up' : held ? 'No other job waits' : 'No job waits';
    const text = jobWords(jobs, workers.all);
    if (failed === null) return { tone: 'warn', title: `${good}, but failed jobs are not kept.`, text };
    if (failed) return { tone: 'warn', title: `${good}, but ${failedWords(failed)}.`, text, lead: 'failed' };
    return { tone: held ? 'neutral' : 'ok', title: `${good}.`, text: `${text}${failuresUnseen(status)}` };
}

/** How the queue of a site is, for its usual workers. Null while the server is asked. */
export function queueNews(seen: QueueSeen): QueueNews | null {
    const before = beforeWorkers(seen);
    if (before) return before;
    const workers = workersNow(seen.states);
    if (workers === undefined || seen.status === undefined) return null;
    const jobs = jobsNow(seen);
    const trouble =
        nobodyWorks(seen, workers, jobs) ?? notRead(seen) ?? leftAlone(seen, jobs) ?? unsure(seen, workers, jobs);
    if (trouble) return trouble;
    // Both are there: everything else has its own sentence above.
    return works(seen, seen.status as QueueStatus, workers as WorkersNow, jobs);
}
