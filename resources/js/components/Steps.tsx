import type { ReactNode } from 'react';

import { Circle, CircleCheck, CircleMinus, CircleX, Undo2 } from 'lucide-react';

import { cn } from '@/lib/cn';
import { formatDuration } from '@/lib/format';
import { stepStatusLabel } from '@/lib/status';
import type { StepStatus } from '@/types/models';

import { Spinner } from './Spinner';

export type StepState = StepStatus | 'rolled-back';

/** One step's state as a 16px line icon: done, running, failed, skipped, waiting. */
export function StepIcon({ state, size = 16, className }: { state: StepState; size?: number; className?: string }) {
    const common = { size, strokeWidth: 2, 'aria-hidden': true as const };
    switch (state) {
        case 'ok':
            return <CircleCheck {...common} className={cn('shrink-0 text-success-fg', className)} />;
        case 'rolled-back':
            return <Undo2 {...common} className={cn('shrink-0 text-done-fg', className)} />;
        case 'running':
            return <Spinner size={size} className={cn('text-attention-fg', className)} />;
        case 'failed':
            return <CircleX {...common} className={cn('shrink-0 text-danger-fg', className)} />;
        case 'skipped':
            return <CircleMinus {...common} className={cn('shrink-0 text-fg-subtle', className)} />;
        default:
            return <Circle {...common} className={cn('shrink-0 text-fg-subtle', className)} />;
    }
}

interface StepBarProps {
    total: number;
    /** Steps finished so far. */
    done: number;
    /** The step after the finished ones failed instead of running. */
    failed?: boolean;
    className?: string;
}

/** A segmented progress bar: one segment per step, green when done, amber running, red failed. */
export function StepBar({ total, done, failed = false, className }: StepBarProps) {
    const current = Math.min(done + 1, total);
    const label =
        done >= total ? `All ${total} steps done` : `Step ${current} of ${total}${failed ? ' failed' : ', running'}`;

    return (
        <div role="img" aria-label={label} className={cn('flex items-center gap-1', className)}>
            {Array.from({ length: total }, (_, index) => (
                <span
                    key={index}
                    className={cn(
                        'h-1.5 flex-1 rounded-full',
                        index < done
                            ? 'bg-success-emphasis'
                            : index === done
                              ? failed
                                  ? 'bg-danger-emphasis'
                                  : 'bg-attention-emphasis motion-safe:animate-pulse-dot'
                              : 'bg-line-muted',
                    )}
                />
            ))}
        </div>
    );
}

export interface ChecklistItem {
    key: string | number;
    label: string;
    detail?: ReactNode;
    state: StepState;
    duration_ms?: number | null;
    /** The step's full output; shown in a disclosure under the row. */
    output?: string | null;
}

const rowTone: Partial<Record<StepState, string>> = {
    running: 'bg-attention-muted',
    failed: 'bg-danger-muted',
};

const textTone: Partial<Record<StepState, string>> = {
    failed: 'text-danger-fg',
    'rolled-back': 'text-done-fg',
    pending: 'text-fg-muted',
    skipped: 'text-fg-muted',
};

/** A step list, as GitHub Actions: one status icon per step, with its command, time and output. */
export function StepChecklist({ items, className }: { items: ChecklistItem[]; className?: string }) {
    return (
        <ol className={cn('flex flex-col divide-y divide-line-muted', className)}>
            {items.map((item) => (
                <li key={item.key} className={cn('flex flex-col px-3 py-2', rowTone[item.state])}>
                    <div className="flex min-h-7 items-center gap-2.5">
                        <StepIcon state={item.state} />
                        <span className="flex min-w-0 flex-auto flex-col">
                            <span className={cn('text-sm font-medium', textTone[item.state])}>
                                {item.label}
                                <span className="sr-only">
                                    {' '}
                                    ({item.state === 'rolled-back' ? 'rolled back' : stepStatusLabel[item.state]})
                                </span>
                            </span>
                            {item.detail && (
                                <span className="truncate font-mono text-xs text-fg-muted">{item.detail}</span>
                            )}
                        </span>
                        {item.state === 'skipped' ? (
                            <span aria-hidden="true" className="font-mono text-xs text-fg-muted">
                                skipped
                            </span>
                        ) : (
                            item.duration_ms !== null &&
                            item.duration_ms !== undefined && (
                                <span className={cn('nums font-mono text-xs', textTone[item.state] ?? 'text-fg-muted')}>
                                    {formatDuration(item.duration_ms)}
                                </span>
                            )
                        )}
                    </div>
                    {item.output && item.state !== 'skipped' && (
                        <StepOutput output={item.output} open={item.state === 'failed'} />
                    )}
                </li>
            ))}
        </ol>
    );
}

/** A step's output, folded away unless the step failed. */
function StepOutput({ output, open }: { output: string; open: boolean }) {
    const lines = output.replace(/\s+$/, '').split('\n').length;
    return (
        <details open={open} className="group mt-1 ml-[26px]">
            <summary className="inline-flex min-h-7 cursor-pointer list-none items-center gap-1.5 rounded-md px-1.5 text-xs font-medium text-fg-muted hover:bg-hover hover:text-fg [&::-webkit-details-marker]:hidden">
                <svg
                    width="12"
                    height="12"
                    viewBox="0 0 12 12"
                    aria-hidden="true"
                    focusable="false"
                    className="shrink-0 transition-transform duration-150 ease-[var(--ease-snap)] group-open:rotate-90"
                >
                    <path d="m4 2 4 4-4 4" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" />
                </svg>
                <span className="group-open:hidden">Show output</span>
                <span className="hidden group-open:inline">Hide output</span>
                <span className="font-normal text-fg-subtle">({lines === 1 ? '1 line' : `${lines} lines`})</span>
            </summary>
            <pre
                tabIndex={0}
                className="mt-1.5 max-h-72 overflow-auto rounded-md border border-code-line bg-code px-3 py-2.5 font-mono text-xs leading-relaxed whitespace-pre-wrap text-code-fg [overflow-wrap:anywhere]"
            >
                {output}
            </pre>
        </details>
    );
}
