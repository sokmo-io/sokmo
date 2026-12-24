import type { ReactNode } from 'react';

import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { Icon, type IconSource } from '@/components/Icon';
import { Cloud } from '@/components/icons';
import { PartMark } from '@/components/icons/Chips';
import { Time } from '@/components/Time';
import { madeBy } from '@/lib/backups';
import { cn } from '@/lib/cn';
import { formatBytes } from '@/lib/format';
import type { FirstRun } from '@/lib/safety';
import type { Backup, BackupPlan, RestoreTests } from '@/types/models';

import { Tile, type TileState } from './Tile';
import { BackupWay } from './Way';

interface Step {
    key: string;
    picture: ReactNode;
    title: string;
    state: Extract<TileState, 'ok' | 'running' | 'todo'>;
    note: string;
    /** How much of it is done, from 0 to 1, when the server says so. */
    done?: number | null;
}

/** What the four steps are doing, from the row of the copy and that of its test. */
function firstSteps(copy: Backup, running: RestoreTests['running'], opens: boolean): Step[] {
    const started = copy.status !== 'queued';
    const saved = copy.status === 'succeeded';
    const read = saved || copy.sent;
    const size = copy.bytes === null ? null : formatBytes(copy.bytes);
    const place = copy.storage ?? 'your bucket';
    const sent: Step = {
        key: 'send',
        picture: <Icon name={Cloud} size={22} />,
        title: saved ? 'Packed, locked and sent' : 'Pack, lock and send',
        state: saved ? 'ok' : started ? 'running' : 'todo',
        note: saved
            ? `${size ?? 'Everything'} to ${place}`
            : started && size
              ? `${size} so far, to ${place}`
              : `To ${place}`,
    };
    const steps: Step[] = [
        {
            key: 'read',
            picture: <PartMark part={copy.program} size={26} />,
            title: read ? 'Read the database' : started ? 'Reading the database' : 'Read the database',
            state: read ? 'ok' : started ? 'running' : 'todo',
            note: madeBy(copy),
        },
        sent,
    ];
    if (!opens) return steps;
    const opening = saved && running !== null && !running.waiting;
    const counting = opening && (running.step === 'count' || running.step === 'remove');
    return [
        ...steps,
        {
            key: 'open',
            picture: <Icon name="database" size={22} />,
            title: counting ? 'Opened the copy' : opening ? 'Opening the copy' : 'Open the copy',
            state: counting ? 'ok' : opening ? 'running' : 'todo',
            note: opening && running.step === 'index' ? 'Building its indexes' : 'In a database of its own',
            done:
                opening && !counting && running.step !== 'index' && running.bytes !== null && running.backup_bytes > 0
                    ? Math.min(1, running.bytes / running.backup_bytes)
                    : null,
        },
        {
            key: 'count',
            picture: <Icon name="audit" size={22} />,
            title: counting ? 'Counting every table' : 'Count every table',
            state: counting ? 'running' : 'todo',
            note: 'To see that all is there',
        },
    ];
}

function Steps({ steps }: { steps: Step[] }) {
    return (
        <ol aria-label="The steps of the first copy" className="flex px-5 py-6 max-sm:flex-col sm:px-6 sm:py-7">
            {steps.map(({ key, picture, title, state, note, done }, index) => (
                <li
                    key={key}
                    aria-current={state === 'running' ? 'step' : undefined}
                    className="relative flex min-w-0 flex-1 gap-4 pb-6 last:pb-0 sm:flex-col sm:gap-3.5 sm:pr-3 sm:pb-0 sm:last:pr-0"
                >
                    {index < steps.length - 1 && (
                        // It ends at the next picture, so that the line leads to it.
                        <i
                            aria-hidden="true"
                            className={cn(
                                'absolute rounded-full transition-colors duration-200 max-sm:top-[58px] max-sm:bottom-1.5 max-sm:left-[25px] max-sm:w-0.5 sm:top-[25px] sm:right-2.5 sm:left-[66px] sm:h-0.5',
                                state === 'ok' ? 'bg-cell-ok' : 'bg-line-strong',
                            )}
                        />
                    )}
                    <Tile state={state} large>
                        {picture}
                    </Tile>
                    <div className="flex min-w-0 flex-1 flex-col gap-0.5 max-sm:self-center">
                        <span
                            className={cn(
                                'text-[13px] leading-5 font-medium',
                                state === 'todo' ? 'text-fg-muted' : 'text-fg',
                            )}
                        >
                            {title}
                            <span className="sr-only">
                                {state === 'ok' ? ', done' : state === 'running' ? ', working on it' : ', to come'}
                            </span>
                        </span>
                        <span className="nums line-clamp-2 text-[12px] leading-4 [overflow-wrap:anywhere] text-fg-muted">
                            {note}
                        </span>
                        {done !== null && done !== undefined && (
                            <span
                                role="progressbar"
                                aria-label="How much of the copy is read"
                                aria-valuenow={Math.round(done * 100)}
                                aria-valuemin={0}
                                aria-valuemax={100}
                                className="mt-2 block h-1 max-w-44 overflow-hidden rounded-full bg-line"
                            >
                                <i
                                    className="block h-full origin-left rounded-full bg-info-fg transition-transform duration-300 ease-out motion-reduce:transition-none"
                                    style={{ transform: `scaleX(${done})` }}
                                />
                            </span>
                        )}
                    </div>
                </li>
            ))}
        </ol>
    );
}

/** The first copy while it is made and opened. */
export function FirstCopyCard({
    run,
    domain,
    running,
    elsewhere,
    waits,
    action,
}: {
    run: FirstRun;
    domain: string;
    running: RestoreTests['running'];
    /** The server of the database, when the site is on another one. */
    elsewhere: string | null;
    /** Why nothing happens yet. */
    waits: ReactNode;
    action: ReactNode;
}) {
    return (
        <Card as="section" aria-labelledby="first-copy-title">
            <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-3 border-b border-line px-4 py-3.5 sm:px-5">
                <div className="flex min-w-0 flex-[1_1_16rem] flex-col gap-0.5">
                    <h2 id="first-copy-title" className="text-[14px] leading-5 font-medium text-fg">
                        Making the first copy
                    </h2>
                    <p className="text-[12.5px] leading-relaxed text-pretty [overflow-wrap:anywhere] text-fg-muted">
                        {domain} keeps running. You can close this page, Sokmo goes on.
                        {elsewhere && ` The database is on ${elsewhere}: the copy is made there.`}
                    </p>
                </div>
                {action}
            </div>
            <Steps steps={firstSteps(run.copy, running, run.opens)} />
            {waits && (
                <p
                    role="status"
                    className="border-t border-line px-4 py-3 text-[12.5px] leading-relaxed text-fg-2 sm:px-5"
                >
                    {waits}
                </p>
            )}
        </Card>
    );
}

const advice: Record<NonNullable<Backup['stopped_at']>, string> = {
    bucket: 'Test the connection in Storage, then try again.',
    database: 'Look at the reason above, then try again.',
    server: 'See that the server is up, then try again.',
};

/** The first copy did not work: what happened, what is still there, and what to do. */
export function FirstCopyFailed({
    run,
    plan,
    actions,
    canManage,
}: {
    run: FirstRun;
    plan: BackupPlan | null;
    /** Try again, for somebody who may. */
    actions: ReactNode;
    canManage: boolean;
}) {
    const { copy, retry } = run;
    const again: { at: string | null; icon: IconSource } | null = retry
        ? { at: retry.start_after, icon: 'refresh' }
        : plan && plan.every !== 'off'
          ? { at: plan.next_run_at, icon: 'clock' }
          : null;
    return (
        <Card as="section" aria-labelledby="first-failed-title" className="border-danger-line">
            <div className="flex gap-4 px-4 pt-4 sm:px-5">
                <Tile state="failed">
                    <Icon name={Cloud} size={20} />
                </Tile>
                <div className="flex min-w-0 flex-1 flex-col gap-1">
                    <h2 id="first-failed-title" className="text-[14px] leading-5 font-medium text-fg">
                        The first copy failed
                    </h2>
                    <p
                        role="status"
                        className="text-[13px] leading-relaxed text-pretty [overflow-wrap:anywhere] text-danger-fg"
                    >
                        {copy.error ?? 'The server did not say why.'}
                    </p>
                    <p className="text-[12.5px] leading-relaxed text-pretty text-fg-2">
                        Your site and its database are untouched, but there is no copy yet.{' '}
                        {actions && copy.stopped_at && advice[copy.stopped_at]}
                    </p>
                </div>
            </div>
            <div className="mx-4 my-4 rounded-md border border-line bg-subtle px-3 py-4 sm:mx-5">
                <BackupWay backup={copy} />
            </div>
            {(again || actions) && (
                <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-3 border-t border-line px-4 py-3 sm:px-5">
                    {again ? (
                        <p className="flex min-w-0 items-center gap-2 text-[12.5px] leading-5 text-fg-muted">
                            <Icon name={again.icon} size={14} />
                            <span>
                                Sokmo tries again by itself{' '}
                                {again.at ? <Time at={again.at} mode="near" fallback="soon" /> : 'soon'}.
                            </span>
                        </p>
                    ) : (
                        <span />
                    )}
                    <div className="ml-auto flex flex-wrap justify-end gap-2">
                        {canManage && copy.stopped_at === 'bucket' && (
                            <Button size="sm" variant="default" href="/storage">
                                Open Storage
                            </Button>
                        )}
                        {actions}
                    </div>
                </div>
            )}
        </Card>
    );
}
