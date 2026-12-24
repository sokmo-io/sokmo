import { Fragment, type ReactNode } from 'react';

import { Icon, type IconSource } from '@/components/Icon';
import { StepIcon, type StepState } from '@/components/Steps';
import { madeBy } from '@/lib/backups';
import { cn } from '@/lib/cn';
import { formatBytes, formatDuration } from '@/lib/format';
import type { Backup } from '@/types/models';

interface Stop {
    icon: IconSource;
    title: string;
    state: StepState;
    /** Short facts, one below the other. */
    facts: ReactNode[];
}

const ring: Partial<Record<StepState, string>> = {
    ok: 'border-success-line text-success-fg',
    running: 'border-info-line text-info-fg',
    failed: 'border-danger-line bg-danger-muted text-danger-fg',
};

/** The places a copy passes: database, encryption, bucket. Side by side, or one below the other on phones. */
function Stops({ stops }: { stops: Stop[] }) {
    return (
        <ol className="flex flex-col sm:flex-row" aria-label="The way of this copy">
            {stops.map((stop, index) => {
                const next = stops[index + 1];
                const passed = stop.state === 'ok' && next && next.state !== 'pending';
                return (
                    <li
                        key={stop.title}
                        className="relative flex min-w-0 flex-1 gap-3 pb-4 last:pb-0 sm:flex-col sm:items-center sm:gap-2 sm:px-1 sm:pb-0 sm:text-center"
                    >
                        {next && (
                            <i
                                aria-hidden="true"
                                className={cn(
                                    'absolute top-9 bottom-0 left-[17px] border-l-2 sm:top-[17px] sm:right-[calc(-50%+22px)] sm:bottom-auto sm:left-[calc(50%+22px)] sm:border-t-2 sm:border-l-0',
                                    passed ? 'border-cell-ok' : 'border-dashed border-line-strong',
                                )}
                            />
                        )}
                        <span
                            className={cn(
                                'relative grid size-9 shrink-0 place-items-center rounded-full border bg-panel',
                                ring[stop.state] ?? 'border-dashed border-line-strong text-fg-subtle',
                            )}
                        >
                            <Icon name={stop.icon} size={16} />
                            {stop.state !== 'pending' && (
                                <span className="absolute -right-1 -bottom-1 grid size-4 place-items-center rounded-full bg-overlay">
                                    <StepIcon state={stop.state} size={11} />
                                </span>
                            )}
                        </span>
                        <span className="flex min-w-0 flex-col gap-0.5 sm:w-full">
                            <span className="text-[12.5px] font-medium text-fg">
                                {stop.title}
                                {stop.state === 'failed' && <span className="text-danger-fg">: it stopped here</span>}
                            </span>
                            {stop.facts.filter(Boolean).map((fact, index) => (
                                <span
                                    key={index}
                                    className="nums text-[11.5px] leading-4 [overflow-wrap:anywhere] text-fg-muted"
                                >
                                    {fact}
                                </span>
                            ))}
                        </span>
                    </li>
                );
            })}
        </ol>
    );
}

/** A long name may break after an underscore, before it breaks inside a word. */
export function Broken({ name }: { name: string }) {
    return name.split('_').map((part, index, parts) => (
        <Fragment key={index}>
            {part}
            {index < parts.length - 1 && (
                <>
                    _<wbr />
                </>
            )}
        </Fragment>
    ));
}

const reached = { server: 0, database: 0, bucket: 2 } as const;

export function BackupWay({ backup }: { backup: Backup }) {
    const good = backup.status === 'succeeded' || backup.status === 'expired';
    const stop = backup.status === 'failed' && backup.stopped_at !== null ? reached[backup.stopped_at] : null;
    const state = (index: number): StepState => {
        if (good) return 'ok';
        // While it runs, all three work at once: the copy is encrypted and sent as it is read.
        if (backup.status === 'running') return 'running';
        if (stop === null) return 'pending';
        return index < stop ? 'ok' : index === stop ? 'failed' : 'pending';
    };
    const took =
        good && backup.started_at && backup.finished_at
            ? formatDuration(Date.parse(backup.finished_at) - Date.parse(backup.started_at))
            : null;
    return (
        <Stops
            stops={[
                {
                    icon: 'database',
                    title: 'Database',
                    state: state(0),
                    facts: [
                        <span className="font-mono text-[11px]">
                            <Broken name={backup.database} />
                        </span>,
                        backup.stopped_at === 'server' && backup.status === 'failed'
                            ? 'It was never read'
                            : (backup.postgres_version !== null || backup.release !== null) && madeBy(backup),
                    ],
                },
                {
                    icon: 'https',
                    title: good || backup.status === 'running' ? 'Encrypted' : 'Encryption',
                    state: state(1),
                    facts: ['Only your key opens it', took && `Read and sent in ${took}`],
                },
                {
                    icon: 'backup',
                    title: 'Bucket',
                    state: state(2),
                    facts: [
                        backup.storage === null ? 'The connection was removed' : `${backup.storage} (${backup.bucket})`,
                        backup.bytes !== null &&
                            (good || backup.status === 'running') &&
                            `${formatBytes(backup.bytes)}${good ? '' : ' so far'}`,
                    ],
                },
            ]}
        />
    );
}

/** What a first copy will do, before there is one. */
export function FirstWay({ bucket }: { bucket: string | null }) {
    return (
        <Stops
            stops={[
                { icon: 'database', title: 'Database', state: 'pending', facts: ['Read while the site stays online'] },
                { icon: 'https', title: 'Encrypted', state: 'pending', facts: ['On the server, with your key'] },
                { icon: 'backup', title: 'Bucket', state: 'pending', facts: [bucket ?? 'Your own storage'] },
            ]}
        />
    );
}
