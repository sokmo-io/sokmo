import { ChevronRight } from '@/components/icons';
import { useEffect, useId, useRef, useState, type ReactNode } from 'react';

import { StepIcon, type StepState } from '@/components/Steps';
import { useReducedMotion } from '@/hooks/useReducedMotion';
import { cn } from '@/lib/cn';
import { formatDuration } from '@/lib/format';
import { stepStatusLabel } from '@/lib/status';

import { Elapsed } from './Elapsed';
import { goToLines, lineHash, lineNumber, LogSlice } from './LogViewer';
import type { DeployLogLine as LogLine, DeployStep } from './types';

export type TimedStep = DeployStep;

export interface SpineStep {
    step: TimedStep;
    state: StepState;
    /** The step's lines in the log, 0-based and inclusive; null when they can't be told apart. */
    slice: { from: number; to: number } | null;
}

// Rough typical durations by engine key, for a step with too few runs to have a median.
const TYPICAL_MS: Record<string, number> = {
    download: 3000,
    link: 200,
    migrate: 2000,
    switch: 100,
    restart: 1500,
    schedule: 400,
    health: 5000,
    rollback: 6000,
};
const FALLBACK_MS = 30_000;

export function typicalMs(step: TimedStep): number {
    return step.typical_duration_ms ?? (step.key ? TYPICAL_MS[step.key] : undefined) ?? FALLBACK_MS;
}

const ran = (state: StepState) => state === 'ok' || state === 'failed' || state === 'rolled-back';

const textTone: Partial<Record<StepState, string>> = {
    failed: 'text-danger-fg',
    running: 'text-info-fg',
    pending: 'text-fg-subtle',
    skipped: 'text-fg-subtle',
};

const barTone: Partial<Record<StepState, string>> = {
    ok: 'bg-cell-ok',
    'rolled-back': 'bg-cell-warn',
    failed: 'bg-cell-bad',
};

function spoken(state: StepState): string {
    return state === 'rolled-back' ? 'rolled back' : stepStatusLabel[state];
}

/** A light sweep across the running bar: transform only, never under reduced motion. */
function Shimmer() {
    const ref = useRef<HTMLSpanElement>(null);
    const reduceMotion = useReducedMotion();
    useEffect(() => {
        const element = ref.current;
        if (!element || reduceMotion || typeof element.animate !== 'function') {
            return;
        }
        const animation = element.animate([{ transform: 'translateX(-100%)' }, { transform: 'translateX(250%)' }], {
            duration: 1200,
            iterations: Infinity,
            easing: 'linear',
        });
        return () => animation.cancel();
    }, [reduceMotion]);
    if (reduceMotion) {
        return null;
    }
    return (
        <span aria-hidden="true" className="absolute inset-0 overflow-hidden rounded-[2px]">
            <span
                ref={ref}
                className="absolute inset-y-0 left-0 w-2/5 bg-[linear-gradient(90deg,transparent,rgb(255_255_255/0.5),transparent)]"
            />
        </span>
    );
}

/** The glyph cross-fades (160 ms, ease-out, through a 2px blur so the two icons don't read as a swap) when a step's state changes while you watch. */
function Glyph({ state, animate }: { state: StepState; animate: boolean }) {
    const ref = useRef<HTMLSpanElement>(null);
    // Only on mount: the parent keys this by state, so a change remounts it.
    useEffect(() => {
        if (animate && ref.current && typeof ref.current.animate === 'function') {
            ref.current.animate(
                [
                    { opacity: 0, filter: 'blur(2px)' },
                    { opacity: 1, filter: 'blur(0)' },
                ],
                { duration: 160, easing: 'cubic-bezier(0.23, 1, 0.32, 1)' },
            );
        }
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, []);
    return (
        <span ref={ref} className="flex size-3.5 items-center justify-center">
            <StepIcon state={state} />
        </span>
    );
}

interface StepSpineProps {
    steps: SpineStep[];
    log: LogLine[];
    live: boolean;
    now: number;
    /** When the running step began (ms since epoch), for its stopwatch and bar. */
    runningSince: number | null;
}

/**
 * The deploy's steps as the page's spine: one row each, a bar on one common
 * clock, and the failed step opened on its own slice of the log. While live,
 * the running step's bar grows against how long that step usually takes,
 * and a row flashes once when its state changes.
 */
export function StepSpine({ steps, log, live, now, runningSince }: StepSpineProps) {
    const reduceMotion = useReducedMotion();
    const baseId = useId();
    const [open, setOpen] = useState<Set<number>>(
        () => new Set(steps.filter((item) => item.state === 'failed').map((item) => item.step.position)),
    );
    const [announcement, setAnnouncement] = useState('');
    const [settled, setSettled] = useState(false);
    const previous = useRef<Map<number, StepState> | null>(null);
    const flashes = useRef(new Map<number, HTMLSpanElement>());

    const signature = steps.map((item) => `${item.step.position}:${item.state}`).join(',');

    useEffect(() => {
        const before = previous.current;
        previous.current = new Map(steps.map((item) => [item.step.position, item.state]));
        if (!before) {
            setSettled(true);
            return;
        }
        const changed = steps.filter((item) => {
            const was = before.get(item.step.position);
            return was !== undefined && was !== item.state;
        });
        if (changed.length === 0) {
            return;
        }
        setAnnouncement(changed.map((item) => `${item.step.label}: ${spoken(item.state)}.`).join(' '));
        // A step that just failed opens on its slice of the log.
        const failed = changed.filter((item) => item.state === 'failed').map((item) => item.step.position);
        if (failed.length > 0) {
            setOpen((current) => new Set([...current, ...failed]));
        }
        if (reduceMotion) {
            return;
        }
        for (const item of changed) {
            const flash = flashes.current.get(item.step.position);
            if (flash && typeof flash.animate === 'function') {
                // A colour wash, not movement: 600 ms on plain ease.
                flash.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 600, easing: 'ease' });
            }
        }
        // The signature carries every state; the array itself is rebuilt on each render.
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [signature]);

    const running = steps.find((item) => item.state === 'running');
    const runningMs = running && runningSince !== null ? Math.max(0, now - runningSince) : 0;
    const widths = steps.map((item) => {
        if (ran(item.state)) {
            return Math.max(0, item.step.duration_ms ?? 0);
        }
        if (item.state === 'running') {
            return Math.max(runningMs, typicalMs(item.step));
        }
        return 0;
    });
    // While live, the clock also leaves room for the steps still to come.
    const ahead = live
        ? steps.filter((item) => item.state === 'pending').reduce((sum, item) => sum + typicalMs(item.step), 0)
        : 0;
    const scale = widths.reduce((sum, value) => sum + value, 0) + ahead;
    let clock = 0;

    function toggle(position: number) {
        setOpen((current) => {
            const next = new Set(current);
            if (next.has(position)) {
                next.delete(position);
            } else {
                next.add(position);
            }
            return next;
        });
    }

    return (
        <>
            <ol className="flex flex-col">
                {steps.map((item, index) => {
                    const { step, state } = item;
                    const left = scale > 0 ? (clock / scale) * 100 : 0;
                    const width = scale > 0 ? (widths[index] / scale) * 100 : 0;
                    clock += widths[index];
                    const expected = state === 'running' ? typicalMs(step) : 0;
                    const fill = state === 'running' && scale > 0 ? (runningMs / scale) * 100 : width;
                    const sliceId = `${baseId}-slice-${step.position}`;
                    const canOpen = item.slice !== null && state !== 'pending' && state !== 'skipped';
                    const isOpen = canOpen && open.has(step.position);

                    const title: ReactNode = (
                        <span className="flex min-w-0 flex-col md:flex-row md:items-baseline md:gap-2.5">
                            <span
                                className={cn(
                                    'flex shrink-0 items-center gap-1 text-[12.5px] font-medium text-fg',
                                    textTone[state],
                                )}
                            >
                                <span className="min-w-0 truncate">{step.label}</span>
                                <span className="sr-only"> ({spoken(state)})</span>
                                {canOpen && (
                                    <ChevronRight
                                        size={14}
                                        aria-hidden="true"
                                        className={cn('ui-chevron shrink-0 text-fg-2', isOpen && 'rotate-90')}
                                    />
                                )}
                            </span>
                            {step.command && (
                                <span className="min-w-0 truncate font-mono text-xs text-fg-muted">{step.command}</span>
                            )}
                        </span>
                    );

                    return (
                        <li
                            key={step.position}
                            className={cn(
                                'relative flex flex-col rounded-md px-4 py-1',
                                index < steps.length - 1 && 'row-rule [--rule-inset:16px]',
                                state === 'failed' && 'bg-danger-muted',
                                state === 'running' && 'ui-shimmer',
                            )}
                        >
                            <span
                                ref={(element) => {
                                    if (element) {
                                        flashes.current.set(step.position, element);
                                    } else {
                                        flashes.current.delete(step.position);
                                    }
                                }}
                                aria-hidden="true"
                                className="pointer-events-none absolute inset-0 rounded-md bg-info-muted opacity-0"
                            />
                            <div className="relative grid min-h-8 grid-cols-[14px_minmax(0,1fr)_auto] items-center gap-x-3 md:grid-cols-[14px_minmax(0,24rem)_minmax(0,1fr)_4.5rem]">
                                <Glyph key={state} state={state} animate={settled} />
                                {canOpen ? (
                                    <button
                                        type="button"
                                        onClick={() => toggle(step.position)}
                                        aria-expanded={isOpen}
                                        aria-controls={sliceId}
                                        className="-mx-1.5 min-w-0 rounded-md px-1.5 py-0.5 text-left hover:bg-hover"
                                    >
                                        {title}
                                    </button>
                                ) : (
                                    title
                                )}
                                <span aria-hidden="true" className="relative h-2 max-md:hidden">
                                    <span className="absolute inset-x-0 top-1/2 h-px -translate-y-1/2 bg-line-muted" />
                                    {state === 'running' && scale > 0 && (
                                        <>
                                            {/* How long this step usually takes, as a faint track the bar grows along. */}
                                            <span
                                                className="absolute top-0 h-2 rounded-[2px] bg-info-muted ring-1 ring-info-line ring-inset"
                                                style={{ left: `${left}%`, width: `${(expected / scale) * 100}%` }}
                                            />
                                            {/*
                                             * The bar spans the step's whole slot and is clipped to the
                                             * time run so far: the clip moves (linear, one tick long),
                                             * never the width.
                                             */}
                                            <span
                                                className="ui-stripes absolute top-0 h-2 rounded-[2px] transition-[clip-path] duration-1000 ease-linear motion-reduce:transition-none"
                                                style={{
                                                    left: `${left}%`,
                                                    width: `${width}%`,
                                                    clipPath: `inset(0 min(calc(100% - 2px), ${width > 0 ? 100 - (fill / width) * 100 : 100}%) 0 0 round 2px)`,
                                                }}
                                            >
                                                <Shimmer />
                                            </span>
                                        </>
                                    )}
                                    {ran(state) && scale > 0 && (
                                        <span
                                            className={cn(
                                                'absolute top-0 h-2 min-w-[2px] rounded-[2px]',
                                                barTone[state],
                                            )}
                                            style={{ left: `min(${left}%, calc(100% - 2px))`, width: `${width}%` }}
                                        />
                                    )}
                                </span>
                                <span
                                    className={cn(
                                        'nums text-right font-mono text-xs whitespace-nowrap',
                                        textTone[state] ?? 'text-fg-muted',
                                    )}
                                >
                                    {state === 'skipped' ? (
                                        <span className="font-sans">skipped</span>
                                    ) : state === 'running' && runningSince !== null ? (
                                        <>
                                            <Elapsed since={runningSince} now={now} />
                                            <span className="sr-only"> so far, usually {formatDuration(expected)}</span>
                                        </>
                                    ) : ran(state) && step.duration_ms !== null && step.duration_ms !== undefined ? (
                                        formatDuration(step.duration_ms)
                                    ) : null}
                                </span>
                            </div>
                            {canOpen && item.slice && (
                                <div id={sliceId} hidden={!isOpen} className="relative mt-1.5 mb-1.5 md:ml-[26px]">
                                    {isOpen && (
                                        <>
                                            <LogSlice
                                                lines={log}
                                                from={item.slice.from}
                                                to={item.slice.to}
                                                label={`${step.label}: log lines ${lineNumber(log, item.slice.from)} to ${lineNumber(log, item.slice.to)}`}
                                            />
                                            {/* Over the slice's top right corner, so it costs no row of its own. */}
                                            <a
                                                href={lineHash({
                                                    from: lineNumber(log, item.slice.from),
                                                    to: lineNumber(log, item.slice.to),
                                                })}
                                                onClick={(event) => {
                                                    if (event.metaKey || event.ctrlKey) {
                                                        return;
                                                    }
                                                    event.preventDefault();
                                                    goToLines({
                                                        from: lineNumber(log, item.slice!.from),
                                                        to: lineNumber(log, item.slice!.to),
                                                    });
                                                }}
                                                className="nums absolute top-1.5 right-2 rounded-sm bg-code px-1.5 font-sans text-xs leading-[22px] font-medium text-code-muted hover:text-code-fg hover:underline max-sm:static max-sm:mt-1 max-sm:inline-block max-sm:bg-transparent max-sm:px-0 max-sm:text-fg-muted"
                                            >
                                                {item.slice.from === item.slice.to
                                                    ? `Line ${lineNumber(log, item.slice.from)} in the full log ↓`
                                                    : `Lines ${lineNumber(log, item.slice.from)}–${lineNumber(log, item.slice.to)} in the full log ↓`}
                                            </a>
                                        </>
                                    )}
                                </div>
                            )}
                        </li>
                    );
                })}
            </ol>
            <p role="status" aria-live="polite" className="sr-only">
                {announcement}
            </p>
        </>
    );
}
