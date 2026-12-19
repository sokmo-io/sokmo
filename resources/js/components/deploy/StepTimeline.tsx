import { Check, Minus, Rollback, X } from '@/components/icons';
import { cn } from '@/lib/cn';
import { formatDuration } from '@/lib/format';
import { stepStatusLabel } from '@/lib/status';
import type { DeploymentStep } from '@/types/models';

import { Elapsed, useNow } from './Elapsed';

/*
 * A deploy's steps as E's timeline: a marker on a rail, the step and its
 * command, a bar on one common clock (where it started and how long it
 * took), and the time. The running step's bar is blue with moving stripes
 * and its row carries a slow sheen; its time ticks. The rollback step, if
 * one ran, is amber.
 */

type Kind = 'ok' | 'failed' | 'running' | 'pending' | 'skipped' | 'rollback';

function kindOf(step: DeploymentStep): Kind {
    if (step.key === 'rollback' && step.status === 'ok') return 'rollback';
    return step.status as Kind;
}

const marker: Record<Kind, string> = {
    ok: 'border-transparent bg-success-muted text-success-fg',
    failed: 'border-transparent bg-danger-muted text-danger-fg',
    running: 'border-info-line bg-info-muted text-info-fg',
    pending: 'border-line-strong bg-panel text-fg-subtle',
    skipped: 'border-line bg-panel text-fg-subtle',
    rollback: 'border-transparent bg-attention-muted text-attention-fg',
};

const bar: Record<Kind, string> = {
    ok: 'bg-cell-ok',
    failed: 'bg-cell-bad',
    running: 'ui-stripes',
    pending: '',
    skipped: '',
    rollback: 'bg-cell-warn',
};

export function StepTimeline({ steps, className }: { steps: DeploymentStep[]; className?: string }) {
    const now = useNow(
        1000,
        steps.some((s) => s.status === 'running'),
    );
    const starts: number[] = [];
    let clock = 0;
    for (const step of steps) {
        starts.push(clock);
        clock += step.duration_ms ?? (step.status === 'running' ? (step.typical_duration_ms ?? 0) : 0);
    }
    const total = Math.max(clock, 1);
    const ran = steps.reduce((sum, s) => sum + (s.duration_ms ?? 0), 0);

    return (
        <div className={className}>
            <ol className="px-4 pt-1.5 pb-3.5">
                {steps.map((step, i) => {
                    const kind = kindOf(step);
                    const width =
                        step.duration_ms ?? (kind === 'running' ? (step.typical_duration_ms ?? total * 0.1) : 0);
                    return (
                        <li
                            key={step.position}
                            className={cn(
                                'relative grid min-h-[38px] grid-cols-[22px_minmax(0,1fr)_58px] items-center gap-3 sm:grid-cols-[22px_170px_minmax(0,1fr)_64px]',
                                'before:absolute before:top-0 before:bottom-0 before:left-[10.5px] before:w-px before:bg-line-strong/60',
                                i === 0 && 'before:top-1/2',
                                i === steps.length - 1 && 'before:bottom-1/2',
                                kind === 'running' && 'ui-shimmer -mx-2 rounded-md px-2',
                            )}
                        >
                            <span
                                className={cn(
                                    'relative z-10 grid size-[22px] place-items-center rounded-full border',
                                    marker[kind],
                                )}
                            >
                                {kind === 'ok' && <Check size={12} aria-hidden="true" />}
                                {kind === 'failed' && <X size={12} aria-hidden="true" />}
                                {kind === 'rollback' && <Rollback size={12} aria-hidden="true" />}
                                {kind === 'skipped' && <Minus size={12} aria-hidden="true" />}
                                {kind === 'running' && (
                                    <i
                                        aria-hidden="true"
                                        className="size-1.5 rounded-full bg-info-fg motion-safe:animate-pulse-dot"
                                    />
                                )}
                                <span className="sr-only">
                                    {kind === 'rollback' ? 'rolled back' : stepStatusLabel[step.status]}
                                </span>
                            </span>
                            <span className="min-w-0 text-[12.5px] text-fg">
                                <span
                                    className={cn(
                                        kind === 'pending' || kind === 'skipped' ? 'text-fg-muted' : 'text-fg',
                                    )}
                                >
                                    {step.label}
                                </span>
                                {step.command && (
                                    <small
                                        className="mt-px block truncate font-mono text-[10.5px] text-fg-subtle"
                                        title={step.command}
                                    >
                                        {step.command}
                                    </small>
                                )}
                            </span>
                            <span
                                aria-hidden="true"
                                className="relative h-3.5 rounded-[3px] bg-[repeating-linear-gradient(90deg,var(--color-line)_0_1px,transparent_1px_10%)] max-sm:hidden"
                            >
                                {width > 0 && bar[kind] && (
                                    <i
                                        className={cn(
                                            'ui-grow-x absolute top-[3px] bottom-[3px] min-w-[3px] rounded-[2px]',
                                            bar[kind],
                                        )}
                                        style={{
                                            left: `${(starts[i] / total) * 100}%`,
                                            width: `${Math.max(0.6, (width / total) * 100)}%`,
                                        }}
                                    />
                                )}
                            </span>
                            <span
                                className={cn(
                                    'num text-right text-[11.5px]',
                                    kind === 'failed'
                                        ? 'text-danger-fg'
                                        : kind === 'running'
                                          ? 'text-info-fg'
                                          : 'text-fg-2',
                                )}
                            >
                                {kind === 'running' && step.started_at ? (
                                    <Elapsed since={new Date(step.started_at).getTime()} now={now} />
                                ) : step.duration_ms !== null && step.duration_ms !== undefined ? (
                                    formatDuration(step.duration_ms)
                                ) : (
                                    '—'
                                )}
                            </span>
                        </li>
                    );
                })}
            </ol>
            <p className="flex flex-wrap gap-4 border-t border-line px-4 pt-2.5 pb-3 font-mono text-[11px] text-fg-subtle">
                <span>
                    total <b className="font-medium text-fg-2">{formatDuration(ran)}</b>
                </span>
                <span>
                    {steps.filter((s) => s.status === 'ok').length} of {steps.length} steps done
                </span>
            </p>
        </div>
    );
}
