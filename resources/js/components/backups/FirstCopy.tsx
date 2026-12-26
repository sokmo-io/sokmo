import type { ReactNode } from 'react';

import { Button } from '@/components/Button';
import { Icon } from '@/components/Icon';
import { PartMark } from '@/components/icons/Chips';
import { Time } from '@/components/Time';
import { madeBy } from '@/lib/backups';
import { cn } from '@/lib/cn';
import { formatBytes } from '@/lib/format';
import { refusedAdvice, refusedCopy, stoppedAt } from '@/lib/refusedCopy';
import type { FirstRun } from '@/lib/safety';
import type { Backup, BackupPlan, RestoreTests } from '@/types/models';

import { AnswerCard } from './AnswerCard';
import { StateTile, type TileState } from '@/components/Tile';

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
        picture: <Icon name="backup" size={20} />,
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
            picture: <PartMark part={copy.program} size={24} />,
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
            picture: <Icon name="database" size={20} />,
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
            picture: <Icon name="audit" size={20} />,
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
                    <StateTile state={state} large>
                        {picture}
                    </StateTile>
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
        <AnswerCard
            id="first-copy-title"
            tone="busy"
            way={run.copy.status === 'succeeded' ? 'opening' : 'making'}
            title="Making the first copy"
            actions={action}
            below={
                <div className="border-t border-line">
                    <Steps steps={firstSteps(run.copy, running, run.opens)} />
                </div>
            }
        >
            <p>
                {domain} keeps running. You can close this page, Sokmo goes on.
                {elsewhere && ` The database is on ${elsewhere}: the copy is made there.`}
            </p>
            {waits && <p>{waits}</p>}
        </AnswerCard>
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
    actions: (variant: 'primary' | 'default') => ReactNode;
    canManage: boolean;
}) {
    const { copy, retry } = run;
    const refused = refusedCopy(copy.error);
    const part = stoppedAt(copy);
    // Without a repaired connection, another try is refused too.
    const tryAgain = actions(refused ? 'default' : 'primary');
    const again = retry ? { at: retry.start_after } : plan && plan.every !== 'off' ? { at: plan.next_run_at } : null;
    return (
        <AnswerCard
            id="first-failed-title"
            tone="bad"
            way={part === 'bucket' ? 'unsent' : part === null ? 'lost' : 'unread'}
            title="The first copy failed"
            actions={
                <>
                    {canManage && part === 'bucket' && (
                        <Button size="sm" variant={refused ? 'primary' : 'default'} href="/storage">
                            Open Storage
                        </Button>
                    )}
                    {tryAgain}
                </>
            }
        >
            <p className="text-danger-fg">
                {refused ? 'The bucket refused the copy.' : (copy.error ?? 'The server did not say why.')}
            </p>
            {refused?.detail && <p className="text-[12px] text-fg-muted">{refused.detail}</p>}
            <p>
                Your site and its database are untouched, but there is no copy yet.{' '}
                {refused ? refusedAdvice(canManage) : tryAgain && part && advice[part]}
            </p>
            {again && (
                <p className="text-fg-muted">
                    Sokmo tries again by itself {again.at ? <Time at={again.at} mode="near" fallback="soon" /> : 'soon'}
                    .
                </p>
            )}
        </AnswerCard>
    );
}
