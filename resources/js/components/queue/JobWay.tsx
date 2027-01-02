import type { ReactNode } from 'react';

import { Icon } from '@/components/Icon';
import { X } from '@/components/icons';
import { Skeleton } from '@/components/Skeleton';
import { SiteMark } from '@/components/SiteMark';
import { tile } from '@/components/Tile';
import { Time } from '@/components/Time';
import { cn } from '@/lib/cn';
import { formatNumber, plural } from '@/lib/format';
import { placeOf, waitsInDatabase } from '@/lib/queue';
import {
    failedNow,
    failedWords,
    jobAge,
    jobsNow,
    lacks,
    movesOn,
    reservedWords,
    unseenJobs,
    workersNow,
    type JobsNow,
    type QueueSeen,
} from '@/lib/queueHealth';

type Look = 'plain' | 'ok' | 'bad' | 'unknown';

interface Stop {
    key: 'app' | 'waiting' | 'workers' | 'failed';
    mark: ReactNode;
    /** What is there, in two or three words. Undefined while the server is asked. */
    title?: ReactNode;
    note: ReactNode;
    look: Look;
}

const NOT_KNOWN = 'Not known now';

const edges: Record<Look, string> = {
    plain: 'border-line-strong bg-subtle text-fg-2',
    ok: 'border-success-line bg-success-muted text-success-fg',
    bad: 'border-danger-line bg-danger-muted text-danger-fg',
    unknown: 'border-dashed border-line-strong text-fg-subtle',
};

const lines: Record<Look, string> = {
    plain: 'border-line-strong',
    ok: 'border-cell-ok',
    bad: 'border-danger-fg',
    unknown: 'border-dashed border-line-strong',
};

const nobodyTakes = (jobs: JobsNow | null) => Boolean(jobs?.untaken.length);

function waitingStop(seen: QueueSeen, jobs: JobsNow | null): Stop {
    const { queue, status } = seen;
    const stop = { key: 'waiting', mark: <Icon name="layers" size={20} /> } as const;
    const line = 'Jobs stand in line here until a worker is free';
    if (status === undefined) return { ...stop, note: line, look: 'plain' };
    if (unseenJobs(seen))
        return { ...stop, title: 'Not counted', note: 'Sokmo cannot see the jobs here.', look: 'unknown' };
    if (!waitsInDatabase(queue)) {
        const place = queue.waits_for_restart ? null : placeOf(queue.driver);
        return { ...stop, title: 'Not counted', note: place ? `They wait in ${place}` : line, look: 'unknown' };
    }
    if (status && status !== 'locked' && lacks(status, 'jobs'))
        return { ...stop, title: 'No table for jobs', note: 'The migrations of the app make it', look: 'bad' };
    if (!jobs) return { ...stop, title: NOT_KNOWN, note: line, look: 'unknown' };
    if (!jobs.pending) return { ...stop, title: 'No job waits', note: line, look: 'plain' };
    return {
        ...stop,
        title: `${plural(jobs.pending, 'job')} ${jobs.pending === 1 ? 'waits' : 'wait'}`,
        note: jobs.oldest === null ? line : `The oldest came ${jobAge(jobs.oldest)} ago`,
        look: nobodyTakes(jobs) ? 'bad' : 'plain',
    };
}

function workersNote(jobs: JobsNow | null, usual = 'Each does one job after another'): string {
    if (jobs?.untaken.length) {
        const rows = jobs.untaken;
        const more = rows.length > 1 ? ` and ${formatNumber(rows.length - 1)} more` : '';
        return `None takes ${rows[0].queue}${more}`;
    }
    return jobs?.reserved ? reservedWords(jobs.reserved) : usual;
}

function workersStop({ states }: QueueSeen, jobs: JobsNow | null): Stop {
    const workers = workersNow(states);
    const stop = { key: 'workers', mark: <Icon name="worker" size={20} />, note: workersNote(jobs) } as const;
    if (workers === undefined) return { ...stop, look: 'plain' };
    if (workers && workers.running === workers.all)
        return {
            ...stop,
            title: `${plural(workers.all, 'worker')} ${workers.all === 1 ? 'runs' : 'run'}`,
            look: 'ok',
        };
    if (!workers || !workers.stopped)
        return { ...stop, title: NOT_KNOWN, note: 'The server did not say whether the workers run', look: 'unknown' };
    return workers.running
        ? { ...stop, title: `${formatNumber(workers.running)} of ${plural(workers.all, 'worker')} run`, look: 'bad' }
        : { ...stop, title: 'No worker runs', note: workersNote(jobs, 'Jobs wait until one runs again'), look: 'bad' };
}

function failedStop(seen: QueueSeen): Stop {
    const { status } = seen;
    const stop = { key: 'failed', mark: <Icon name="badge-failed" size={20} /> } as const;
    const kept = 'A job that fails is kept here, to try again';
    if (status === undefined) return { ...stop, note: kept, look: 'plain' };
    const failed = failedNow(seen);
    if (failed) {
        const latest = (status as Exclude<typeof status, 'locked' | null>).failed[0]?.failed_at;
        return {
            ...stop,
            title: failedWords(failed),
            note: latest ? <Time at={latest} prefix="The latest " /> : kept,
            look: 'bad',
        };
    }
    if (!status || status === 'locked' || status.state === 'unsupported')
        return { ...stop, title: NOT_KNOWN, note: kept, look: 'unknown' };
    if (status.failed_store === 'elsewhere')
        return { ...stop, title: 'Not here', note: 'This app keeps its failed jobs elsewhere.', look: 'unknown' };
    if (status.failed_store === 'unknown')
        return {
            ...stop,
            title: 'Not known',
            note: 'None in this database. The app may keep its failed jobs elsewhere.',
            look: 'unknown',
        };
    if (failed === null)
        return status.missing_tables?.length && !unseenJobs(seen)
            ? {
                  ...stop,
                  title: 'Not kept',
                  note: 'This app has no table for its failed jobs. Run its migrations.',
                  look: 'bad',
              }
            : { ...stop, title: NOT_KNOWN, note: kept, look: 'unknown' };
    return { ...stop, title: 'No failed jobs', note: kept, look: 'plain' };
}

/** The line from one stop to the next. `cut`: no job gets through. */
function lineBetween(from: Stop, to: Stop, jobs: JobsNow | null): { look: Look; cut: boolean } {
    if (to.key !== 'workers') return { look: to.look === 'unknown' ? 'unknown' : 'plain', cut: false };
    const cut = to.title === 'No worker runs' || nobodyTakes(jobs);
    if (cut) return { look: 'bad', cut };
    if (!to.title) return { look: 'plain', cut };
    const flows = to.look === 'ok' && from.look === 'plain' && jobs !== null && movesOn(jobs);
    return { look: flows ? 'ok' : 'unknown', cut };
}

/** The way of a job: the app, what waits, the workers, what failed. In a row, or one below the other on a phone. */
export function JobWay({ seen }: { seen: QueueSeen }) {
    const { site } = seen;
    const jobs = jobsNow(seen);
    const stops: Stop[] = [
        {
            key: 'app',
            mark: <SiteMark site={site} size={20} />,
            title: <span title={site.name}>{site.name}</span>,
            note: 'Hands over work that takes time, such as an email',
            look: 'plain',
        },
        waitingStop(seen, jobs),
        workersStop(seen, jobs),
        failedStop(seen),
    ];
    return (
        <div className="@container px-4 pt-1 pb-4">
            <ol aria-label="The way of a job" className="flex flex-col @min-[620px]:flex-row">
                {stops.map((stop, index) => (
                    <li
                        key={stop.key}
                        data-stop={stop.key}
                        className="relative flex min-w-0 flex-1 gap-3 pb-8 last:pb-0 @min-[620px]:flex-col @min-[620px]:items-center @min-[620px]:gap-2.5 @min-[620px]:px-2 @min-[620px]:pb-0 @min-[620px]:text-center"
                    >
                        {stops[index + 1] && <Line {...lineBetween(stop, stops[index + 1], jobs)} />}
                        <span aria-hidden="true" className={cn(tile.lg, 'border', edges[stop.look])}>
                            {stop.mark}
                        </span>
                        <span className="flex min-w-0 flex-col gap-0.5 self-center @min-[620px]:w-full @min-[620px]:self-auto">
                            <span
                                className={cn(
                                    'nums text-[13px] leading-[18px] font-semibold',
                                    stop.key === 'app' ? 'truncate' : '[overflow-wrap:anywhere]',
                                    stop.look === 'bad' ? 'text-danger-fg' : 'text-fg',
                                )}
                            >
                                {stop.title ?? <Skeleton className="w-20" />}
                            </span>
                            <span className="nums text-[12px] leading-4 text-balance [overflow-wrap:anywhere] text-fg-muted">
                                {stop.note}
                            </span>
                        </span>
                    </li>
                ))}
            </ol>
        </div>
    );
}

/** From the middle of one mark to the next. Where no job gets through, it is cut. */
function Line({ look, cut }: { look: Look; cut: boolean }) {
    return (
        <span
            aria-hidden="true"
            data-line={cut ? 'cut' : look}
            className="absolute top-12 bottom-1 left-[22px] @min-[620px]:top-[22px] @min-[620px]:right-[calc(-50%+28px)] @min-[620px]:bottom-auto @min-[620px]:left-[calc(50%+28px)]"
        >
            <i
                className={cn(
                    'absolute inset-y-0 -left-px border-l-2 @min-[620px]:inset-x-0 @min-[620px]:-top-px @min-[620px]:bottom-auto @min-[620px]:border-t-2 @min-[620px]:border-l-0',
                    lines[look],
                    cut && 'border-dashed',
                )}
            />
            {cut && (
                <span className="absolute top-1/2 left-0 grid size-[18px] -translate-1/2 place-items-center rounded-knob bg-destructive text-white @min-[620px]:top-0 @min-[620px]:left-1/2">
                    <X size={12} />
                </span>
            )}
        </span>
    );
}
