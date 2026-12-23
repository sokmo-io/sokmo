import { memo, useLayoutEffect, useRef, useState, type ReactNode } from 'react';

import { useNow } from '@/hooks/useNow';
import { useReducedMotion } from '@/hooks/useReducedMotion';
import { cn } from '@/lib/cn';
import { formatDuration, plural, pluralWord } from '@/lib/format';
import { stepStatusLabel } from '@/lib/status';
import type { StepStatus } from '@/types/models';

import { Elapsed } from './deploy/Elapsed';
import { OutputText } from './deploy/OutputText';
import { NewPill } from './NewPill';
import { ReleaseMark } from './Release';

export type StepState = StepStatus | 'rolled-back';

/*
 * A step's state as a small shape, in the same grammar as StatusMark:
 *   done      a green check
 *   running   a ring with its top half filled in blue, pulsing
 *   failed    a red diamond
 *   skipped   a short dash
 *   waiting   an empty ring
 *   rolled back the logo's two half-discs (the release put back below)
 */
export function StepIcon({ state, size = 14, className }: { state: StepState; size?: number; className?: string }) {
    if (state === 'rolled-back') {
        return <ReleaseMark state="rolled-back" size={size} className={className} />;
    }
    return (
        <svg
            viewBox="0 0 12 12"
            width={size}
            height={size}
            aria-hidden="true"
            focusable="false"
            className={cn(
                'shrink-0',
                state === 'ok' && 'text-success-fg',
                state === 'running' && 'text-info-fg step-running',
                state === 'failed' && 'text-danger-fg',
                (state === 'skipped' || state === 'pending') && 'text-fg-muted',
                className,
            )}
        >
            {state === 'ok' && (
                <path
                    d="M2.25 6.4 4.9 9 9.75 3.25"
                    fill="none"
                    stroke="currentColor"
                    strokeWidth="1.6"
                    strokeLinecap="round"
                    strokeLinejoin="round"
                />
            )}
            {state === 'running' && (
                <>
                    <circle cx="6" cy="6" r="4.25" fill="none" stroke="currentColor" strokeWidth="1.5" />
                    <path d="M1.75 6A4.25 4.25 0 0 1 10.25 6Z" fill="currentColor" />
                </>
            )}
            {state === 'failed' && <path d="M6 1 11 6 6 11 1 6Z" fill="currentColor" />}
            {state === 'skipped' && <path d="M3 6H9" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />}
            {state === 'pending' && (
                <circle cx="6" cy="6" r="3.75" fill="none" stroke="currentColor" strokeWidth="1.3" />
            )}
        </svg>
    );
}

interface StepBarProps {
    total: number;
    /** Steps finished so far. */
    done: number;
    /** The step after the finished ones failed instead of running. */
    failed?: boolean;
    className?: string;
}

/** A segmented progress bar: one segment per step, green when done, blue stripes running, red failed. */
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
                        'h-[3px] flex-1 rounded-[2px]',
                        index < done
                            ? 'bg-cell-ok'
                            : index === done
                              ? failed
                                  ? 'bg-cell-bad'
                                  : 'ui-stripes'
                              : 'bg-line-strong/50',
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
    check?: boolean;
    state: StepState;
    /** When the running step began. */
    started_at?: string;
    duration_ms?: number | null;
    /** The step's full output; shown in a disclosure under the row. */
    output?: string | null;
}

/** Fewer checks than this take no more room than the line that would replace them. */
const FOLD_FROM = 4;

const textTone: Partial<Record<StepState, string>> = {
    failed: 'text-danger-fg',
    running: 'text-info-fg',
    pending: 'text-fg-muted',
    skipped: 'text-fg-muted',
};

const barTone: Record<StepState, string> = {
    ok: 'bg-cell-ok',
    'rolled-back': 'bg-cell-warn',
    running: 'bg-info-fg',
    failed: 'bg-cell-bad',
    skipped: 'bg-transparent',
    pending: 'bg-transparent',
};

/**
 * A step list. With `waterfall`, every step also gets a bar on one common
 * clock: where it started (the sum of the steps before it) and how long it
 * took, so the slow step is plain to see. Steps that never ran get no bar.
 * Checks that all passed fold into one line once the work after them has begun.
 */
export function StepChecklist({
    items,
    className,
    waterfall = false,
    reveal = 0,
}: {
    items: ChecklistItem[];
    className?: string;
    waterfall?: boolean;
    reveal?: number;
}) {
    const reduced = useReducedMotion();
    const [unfolded, setUnfolded] = useState(false);
    const now = useNow(1000, waterfall && items.some((item) => item.state === 'running' && item.started_at));
    const durations = items.map((item) => {
        if (item.state === 'skipped' || item.state === 'pending') return 0;
        const running = item.state === 'running' && item.started_at ? now - Date.parse(item.started_at) : 0;
        return Math.max(0, item.duration_ms ?? running);
    });
    const checks = items.filter((item) => item.check);
    const foldable =
        checks.length >= FOLD_FROM &&
        checks.every((item) => item.state === 'ok') &&
        items.some((item) => !item.check && item.state !== 'pending');
    const total = durations.reduce((sum, value) => sum + value, 0);
    let elapsed = 0;

    return (
        <ol className={cn('flex flex-col', className)}>
            {foldable && (
                <li className="row-rule flex [--rule-inset:16px] px-4 py-1">
                    <button
                        type="button"
                        aria-expanded={unfolded}
                        onClick={() => setUnfolded(!unfolded)}
                        className="grid min-h-8 w-full grid-cols-[14px_minmax(0,1fr)_auto] items-center gap-x-3 rounded-md text-left text-[12.5px] font-medium text-fg"
                    >
                        <StepIcon state="ok" />
                        <span>{checks.length} checks passed before the setup</span>
                        <Chevron className={cn('text-fg-muted', unfolded && 'rotate-90')} />
                    </button>
                </li>
            )}
            {items.map((item, index) => {
                const start = elapsed;
                elapsed += durations[index];
                const hasTime = item.state !== 'skipped' && item.duration_ms !== null && item.duration_ms !== undefined;
                // A bar is at least 2px wide so a 20 ms step still shows where it sat.
                const left = total > 0 ? (start / total) * 100 : 0;
                const width = total > 0 ? (durations[index] / total) * 100 : 0;
                const ran = item.state !== 'skipped' && item.state !== 'pending';
                if (foldable && item.check && !unfolded) return null;
                return (
                    <li
                        key={item.key}
                        style={
                            !reduced && index < reveal
                                ? { animationDelay: `${Math.round((index * 450) / Math.max(1, reveal - 1))}ms` }
                                : undefined
                        }
                        className={cn(
                            'row-rule flex [--rule-inset:16px] flex-col rounded-md px-4',
                            !reduced && index < reveal && 'motion-safe:animate-fade-in',
                            waterfall && !item.check ? 'py-2.5' : 'py-0.5',
                            item.state === 'failed' && 'bg-danger-muted',
                            item.state === 'running' && 'bg-info-muted',
                        )}
                    >
                        <div
                            className={cn(
                                'grid min-h-7 items-center gap-x-3',
                                waterfall
                                    ? 'grid-cols-[14px_minmax(0,1fr)_auto] md:grid-cols-[14px_minmax(0,17rem)_minmax(0,1fr)_4.5rem]'
                                    : 'grid-cols-[14px_minmax(0,1fr)_auto]',
                            )}
                        >
                            <StepIcon state={item.state} />
                            <span className="flex min-w-0 flex-col">
                                <span className={cn('text-[12.5px] font-medium text-fg', textTone[item.state])}>
                                    {item.label}
                                    <span className="sr-only">
                                        {' '}
                                        ({item.state === 'rolled-back' ? 'rolled back' : stepStatusLabel[item.state]})
                                    </span>
                                </span>
                                {item.detail && (
                                    <span
                                        className={cn(
                                            'font-mono text-[10.5px] text-fg-subtle',
                                            item.state !== 'skipped' && 'truncate',
                                        )}
                                    >
                                        {item.detail}
                                    </span>
                                )}
                            </span>
                            {waterfall && !item.check && (
                                <span aria-hidden="true" className="relative h-2 max-md:hidden">
                                    <span className="absolute inset-x-0 top-1/2 h-px -translate-y-1/2 bg-line-muted" />
                                    {ran && total > 0 && (
                                        <span
                                            className={cn(
                                                'absolute top-0 h-2 min-w-[2px] rounded-[2px]',
                                                barTone[item.state],
                                            )}
                                            style={{ left: `min(${left}%, calc(100% - 2px))`, width: `${width}%` }}
                                        />
                                    )}
                                </span>
                            )}
                            {waterfall && item.check && <span className="max-md:hidden" />}
                            {item.state === 'skipped' ? (
                                <span aria-hidden="true" className="text-right text-xs text-fg-subtle">
                                    {!item.detail && 'skipped'}
                                </span>
                            ) : hasTime ? (
                                <span
                                    className={cn(
                                        'nums text-right font-mono text-xs',
                                        textTone[item.state] ?? 'text-fg-muted',
                                    )}
                                >
                                    {formatDuration(item.duration_ms)}
                                </span>
                            ) : item.state === 'running' && item.started_at ? (
                                <Running since={item.started_at} />
                            ) : (
                                <span aria-hidden="true" className="text-right text-xs text-fg-subtle">
                                    {item.state === 'running' || item.state === 'failed' ? item.state : ''}
                                </span>
                            )}
                        </div>
                        {item.output && item.state !== 'skipped' && (
                            <StepOutput output={item.output} state={item.state} />
                        )}
                    </li>
                );
            })}
            {waterfall && total > 0 && (
                <li
                    aria-hidden="true"
                    className="grid grid-cols-[14px_minmax(0,17rem)_minmax(0,1fr)_4.5rem] gap-x-3 px-4 pt-1.5 text-meta text-fg-subtle max-md:hidden"
                >
                    <span />
                    <span>One clock, from the first step</span>
                    <span className="num flex justify-between border-t border-line pt-1 font-mono">
                        <span>{formatDuration(0)}</span>
                        <span>{formatDuration(total / 2)}</span>
                        <span>{formatDuration(total)}</span>
                    </span>
                    <span />
                </li>
            )}
        </ol>
    );
}

function Chevron({ className }: { className?: string }) {
    return (
        <svg
            width="12"
            height="12"
            viewBox="0 0 12 12"
            aria-hidden="true"
            focusable="false"
            className={cn('ui-chevron shrink-0', className)}
        >
            <path d="m4 2 4 4-4 4" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
        </svg>
    );
}

/** Within this many px of the end counts as being at the end. */
const NEAR_END = 24;

/**
 * A step's output. It is open while the step runs, at its newest line, and folds away when the step
 * is done, unless someone scrolled up to read. A failed step stays open.
 */
const StepOutput = memo(function StepOutput({ output, state }: { output: string; state: StepState }) {
    const text = output.replace(/\s+$/, '');
    const lines = text.split('\n').length;
    const live = state === 'running';
    const box = useRef<HTMLPreElement>(null);
    /** How many lines there were when the reader left the end. */
    const [held, setHeld] = useState<number | null>(null);
    const [open, setOpen] = useState(live || state === 'failed');
    const [before, setBefore] = useState(state);
    if (state !== before) {
        setBefore(state);
        setOpen(live || state === 'failed' || (open && held !== null));
    }

    useLayoutEffect(() => {
        if (live && open && held === null && box.current) box.current.scrollTop = box.current.scrollHeight;
    }, [text, live, open, held]);

    return (
        <details
            open={open}
            onToggle={(event) => setOpen(event.currentTarget.open)}
            aria-live="off"
            className="group mt-1 md:ml-[26px]"
        >
            <summary className="inline-flex min-h-7 cursor-pointer list-none items-center gap-1.5 rounded-md px-1.5 text-xs font-medium text-fg-muted hover:bg-hover hover:text-fg [&::-webkit-details-marker]:hidden">
                <Chevron className="group-open:rotate-90" />
                <span className="group-open:hidden">Show output</span>
                <span className="hidden group-open:inline">Hide output</span>
                <span className="nums font-normal text-fg-subtle">({plural(lines, 'line')})</span>
            </summary>
            <div className="relative">
                <pre
                    ref={box}
                    tabIndex={0}
                    onScroll={(event) => {
                        const { scrollHeight, scrollTop, clientHeight } = event.currentTarget;
                        const atEnd = scrollHeight - scrollTop - clientHeight <= NEAR_END;
                        setHeld((from) => (atEnd ? null : (from ?? lines)));
                    }}
                    className="mt-1.5 max-h-72 overflow-auto overscroll-contain rounded-md bg-code px-3 py-2.5 font-mono text-xs leading-relaxed whitespace-pre-wrap text-code-fg [overflow-wrap:anywhere]"
                >
                    {open ? <OutputText text={text} /> : text}
                </pre>
                {live && held !== null && lines > held && (
                    <div className="pointer-events-none absolute inset-x-0 bottom-3 flex justify-center">
                        <NewPill
                            count={lines - held}
                            noun={pluralWord(lines - held, 'line')}
                            to="bottom"
                            onClick={() => setHeld(null)}
                            className="pointer-events-auto"
                        />
                    </div>
                )}
            </div>
        </details>
    );
});

/** How long the running step has worked, so a quiet minute still shows that something happens. */
function Running({ since }: { since: string }) {
    const now = useNow(1000);
    return (
        <span aria-live="off" className="text-right text-xs text-info-fg">
            <Elapsed since={Date.parse(since)} now={now} />
        </span>
    );
}
