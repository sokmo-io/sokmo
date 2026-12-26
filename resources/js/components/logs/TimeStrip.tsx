import { memo, useId, useMemo, useRef, useState, type KeyboardEvent, type PointerEvent } from 'react';

import { Card, CardHeader } from '@/components/Card';
import { useWidth } from '@/components/charts';
import { scrubIndex } from '@/components/charts/Scrub';
import { ArrowDown, Rocket } from '@/components/icons';
import { Tooltip } from '@/components/Tooltip';
import { cn } from '@/lib/cn';
import { formatNumber, plural } from '@/lib/format';
import { clockOf, marksIn, stripOf, type LogDigest, type LogMark, type LogStrip, type StripBar } from '@/lib/logDigest';

const HEIGHT = 76;
/** How near to an edge of the picked part a press still takes that edge. */
const REACH = { mouse: 7, touch: 22 };

interface TimeRange {
    from: number;
    to: number;
}

/** Drawn again only when its own numbers change: most new lines touch the last bar alone. */
const Bar = memo(function Bar({ err, warn, other, top }: Omit<StripBar, 'from'> & { top: number }) {
    const parts = [
        { count: err, look: 'bg-cell-bad' },
        { count: warn, look: 'bg-cell-warn' },
        { count: other, look: 'bg-line-strong' },
    ];
    if (err + warn + other === 0) return <span className="h-px min-w-0 flex-1 bg-line" />;
    return (
        <span className="flex h-full min-w-0 flex-1 flex-col justify-end gap-px">
            {parts.map(
                ({ count, look }) =>
                    count > 0 && (
                        <i
                            key={look}
                            className={cn('block shrink-0 rounded-[2px]', look)}
                            // One error among a thousand lines is still seen.
                            style={{ height: Math.max(4, (count / top) * (HEIGHT - 8)) }}
                        />
                    ),
            )}
        </span>
    );
});

/** "errors 39", with its colour. Only what there is. */
function Legend({ errors, warnings, other }: { errors: number; warnings: number; other: boolean }) {
    const items = [
        { name: 'errors', count: errors, box: 'bg-cell-bad', text: 'text-danger-fg' },
        { name: 'warnings', count: warnings, box: 'bg-cell-warn', text: 'text-attention-fg' },
    ].filter(({ count }) => count > 0);
    if (!items.length) return 'No errors or warnings';
    return (
        <span className="nums inline-flex items-center gap-x-3">
            {items.map(({ name, count, box, text }) => (
                <span key={name} className={cn('inline-flex items-center gap-1.5 whitespace-nowrap', text)}>
                    <i aria-hidden="true" className={cn('size-2 rounded-[2px]', box)} />
                    {name} {formatNumber(count)}
                </span>
            ))}
            {other && (
                <span className="inline-flex items-center gap-1.5">
                    <i aria-hidden="true" className="size-2 rounded-[2px] bg-line-strong" />
                    other
                </span>
            )}
        </span>
    );
}

/** The width of a label in the axis, near enough to keep two of them apart. */
const labelWidth = (text: string) => text.length * 6.3 + 10;

/**
 * When the lines came, by level. Pressing a bar or dragging over some picks that part of the log; the arrow keys,
 * Enter and Shift do the same.
 */
export function TimeStrip({
    digest,
    marks,
    picked,
    count,
    onPick,
    onShow,
}: {
    digest: LogDigest;
    marks: LogMark[];
    picked: TimeRange | null;
    /** How many lines the picked part has. */
    count: number;
    onPick: (range: TimeRange | null) => void;
    /** Brings the lines on the screen, where they are below it. */
    onShow: () => void;
}) {
    const [box, width] = useWidth<HTMLDivElement>();
    const gap = width >= 560 ? 3 : 2;
    const most = width >= 560 ? 60 : 30;
    const strip = useMemo(() => (width ? stripOf(digest, most) : null), [digest, most, width]);
    const [hover, setHover] = useState<number | null>(null);
    const [keyed, setKeyed] = useState(false);
    /** While somebody drags, the lines below wait: only the strip follows the finger. */
    const [draft, setDraft] = useState<TimeRange | null>(null);
    const drag = useRef<{ start: number; end: number; moved: boolean } | null>(null);
    /** Where a choice with Shift starts. */
    const anchor = useRef<number | null>(null);
    const held = useRef<{ step: number; top: number } | null>(null);
    const hint = useId();

    // The width is only known once the card stands, so the card stands first.
    const drawable = useMemo(() => stripOf(digest, 60) !== null, [digest]);
    if (!drawable) return null;

    const bars = strip?.bars ?? [];
    const step = strip?.step ?? 1;
    const highest = Math.max(1, ...bars.map(({ err, warn, other }) => err + warn + other));
    // The scale stays while the bars still fill it, so that they do not all move with each new line.
    const kept = held.current?.step === step ? held.current.top : 0;
    const top = kept >= highest && kept <= highest * 1.6 ? kept : highest * 1.15;
    held.current = { step, top };

    const clock = clockOf(digest.span, step < 60_000);
    const range = draft ?? picked;
    const share = (at: number) => (strip ? Math.min(1, Math.max(0, (at - strip.from) / (strip.to - strip.from))) : 0);
    const place = (at: number) => `calc((100% + ${gap}px) * ${share(at)})`;
    const rangeText = ({ from, to }: TimeRange) => `${clock(from)} to ${clock(to)}`;
    const shown = range && strip && range.to > strip.from && range.from < strip.to ? range : null;
    const deploys = strip ? marksIn(marks, strip, 0.05) : [];

    const barAt = (event: PointerEvent<HTMLElement>) => {
        const rect = event.currentTarget.getBoundingClientRect();
        const at = Math.floor(((event.clientX - rect.left + gap / 2) * bars.length) / (rect.width + gap));
        return Math.max(0, Math.min(at, bars.length - 1));
    };
    const over = (a: number, b: number): TimeRange => ({
        from: bars[Math.min(a, b)].from,
        to: bars[Math.max(a, b)].from + step,
    });
    const same = (a: TimeRange | null, b: TimeRange | null) => a?.from === b?.from && a?.to === b?.to;

    function onPointerDown(event: PointerEvent<HTMLElement>) {
        if (event.button !== 0 || !bars.length) return;
        event.currentTarget.setPointerCapture(event.pointerId);
        const at = barAt(event);
        let start = at;
        if (shown) {
            const rect = event.currentTarget.getBoundingClientRect();
            const x = event.clientX - rect.left;
            const reach = event.pointerType === 'mouse' ? REACH.mouse : REACH.touch;
            const left = Math.abs(x - share(shown.from) * (rect.width + gap));
            const right = Math.abs(x - share(shown.to) * (rect.width + gap));
            const index = (time: number) =>
                Math.max(0, Math.min(bars.length - 1, Math.floor((time - bars[0].from) / step)));
            // An edge moves, and the other one stays.
            if (Math.min(left, right) <= reach) start = left < right ? index(shown.to - 1) : index(shown.from);
        }
        drag.current = { start, end: at, moved: false };
        // A finger may be on its way to scroll the page.
        if (event.pointerType === 'mouse' && start === at) setDraft(over(at, at));
        setHover(null);
    }

    function onPointerMove(event: PointerEvent<HTMLElement>) {
        if (!bars.length) return;
        const at = barAt(event);
        const current = drag.current;
        if (!current) {
            if (event.pointerType === 'mouse') setHover(at);
            return;
        }
        if (at === current.end) return;
        drag.current = { ...current, end: at, moved: true };
        setDraft(over(current.start, at));
    }

    function onPointerUp() {
        const current = drag.current;
        drag.current = null;
        setDraft(null);
        if (!current || !bars.length) return;
        const next = over(current.moved ? current.start : current.end, current.end);
        // A second press on the same bar shows everything again.
        onPick(!current.moved && same(picked, next) ? null : next);
    }

    function cancel() {
        drag.current = null;
        setDraft(null);
        setHover(null);
    }

    const cursor = Math.min(hover ?? bars.length - 1, bars.length - 1);

    function onKeyDown(event: KeyboardEvent<HTMLElement>) {
        if (!bars.length || event.metaKey || event.ctrlKey || event.altKey) return;
        if (event.key === 'Enter' || event.key === ' ') {
            event.preventDefault();
            const one = over(cursor, cursor);
            anchor.current = cursor;
            onPick(same(picked, one) ? null : one);
            return;
        }
        if (event.key === 'Escape') {
            if (picked) {
                event.preventDefault();
                onPick(null);
            }
            return;
        }
        const next = scrubIndex(event.key, cursor, bars.length);
        if (next == null) return;
        event.preventDefault();
        setHover(next);
        if (event.shiftKey) onPick(over((anchor.current ??= cursor), next));
        else anchor.current = next;
    }

    const told = (index: number) => {
        const bar = bars[index];
        if (!bar) return 'No lines';
        const counts = [
            bar.err > 0 && plural(bar.err, 'error'),
            bar.warn > 0 && plural(bar.warn, 'warning'),
            bar.other > 0 && plural(bar.other, 'other line'),
        ].filter(Boolean);
        const live = deploysIn(bar).map(({ sha }) => `${sha} went live`);
        const when = rangeText({ from: bar.from, to: bar.from + step });
        return [when, ...(counts.length ? counts : ['no lines']), ...live].join(', ');
    };
    const deploysIn = (bar: StripBar) => marks.filter(({ at }) => at >= bar.from && at < bar.from + step);

    const tip = hover !== null && !draft ? bars[hover] : null;

    return (
        <Card as="section" aria-labelledby={`${hint}-title`}>
            <CardHeader
                id={`${hint}-title`}
                icon="clock"
                title="When"
                beside
                description={
                    <span className={cn(picked && 'max-sm:hidden')}>
                        <Legend
                            errors={digest.errors}
                            warnings={digest.warnings}
                            other={digest.total > digest.errors + digest.warnings}
                        />
                    </span>
                }
            >
                {/* The lines are often below the screen. On a phone it takes the place of the legend: nothing moves. */}
                {picked && (
                    <button
                        type="button"
                        onClick={onShow}
                        className="tap-compact nums -my-3.5 inline-flex items-center gap-1.5 text-[12px] font-medium text-accent-fg hover:underline max-sm:-mr-3 max-sm:grow max-sm:justify-end"
                    >
                        <ArrowDown size={12} aria-hidden="true" />
                        <span className="trim-text">
                            See {count === 1 ? 'the line' : `the ${plural(count, 'line')}`}
                        </span>
                    </button>
                )}
            </CardHeader>
            <div className="border-t border-line-muted px-4 pt-2 pb-3">
                <div ref={box} className="relative pt-5">
                    {deploys.map(({ at, sha }) => (
                        <span
                            key={`${at}${sha}`}
                            aria-hidden="true"
                            data-mark=""
                            className="pointer-events-none absolute top-0 bottom-[22px] w-0 border-l border-dashed border-line-strong"
                            style={{ left: place(at) }}
                        >
                            <Rocket
                                size={12}
                                className={cn(
                                    'absolute top-0.5 text-fg-muted',
                                    share(at) > 0.95 ? 'right-1.5' : 'left-1.5',
                                )}
                            />
                        </span>
                    ))}
                    <div
                        role="slider"
                        tabIndex={0}
                        aria-label="When the lines came"
                        aria-describedby={hint}
                        aria-valuemin={1}
                        aria-valuemax={Math.max(1, bars.length)}
                        aria-valuenow={cursor + 1}
                        aria-valuetext={told(cursor)}
                        onKeyDown={onKeyDown}
                        onFocus={(event) => {
                            if (!event.currentTarget.matches(':focus-visible')) return;
                            setKeyed(true);
                            setHover((index) => index ?? bars.length - 1);
                        }}
                        onBlur={() => {
                            setKeyed(false);
                            setHover(null);
                        }}
                        onPointerDown={onPointerDown}
                        onPointerMove={onPointerMove}
                        onPointerUp={onPointerUp}
                        onPointerCancel={cancel}
                        onPointerLeave={() => !keyed && setHover(null)}
                        className="relative flex cursor-pointer touch-pan-y items-end rounded-sm select-none"
                        style={{ height: HEIGHT, gap }}
                    >
                        {bars.map(({ from, err, warn, other }) => (
                            <Bar key={from} {...{ err, warn, other }} top={top} />
                        ))}
                        {hover !== null && !draft && (
                            <i
                                aria-hidden="true"
                                className="pointer-events-none absolute inset-y-0 rounded-[3px] bg-fg/10"
                                style={{ left: place(bars[hover]?.from ?? 0), width: barWidth(bars.length, gap) }}
                            />
                        )}
                        {shown && (
                            <span
                                aria-hidden="true"
                                data-picked=""
                                className="pointer-events-none absolute -inset-y-1 rounded-md border border-accent-line bg-accent-muted"
                                style={{
                                    left: `calc(${place(shown.from)} - 1px)`,
                                    right: `calc(100% - ${place(shown.to)} + ${gap - 1}px)`,
                                }}
                            >
                                <i className="absolute top-1/2 -left-1 h-[22px] w-1.5 -translate-y-1/2 rounded-full bg-accent-fg" />
                                <i className="absolute top-1/2 -right-1 h-[22px] w-1.5 -translate-y-1/2 rounded-full bg-accent-fg" />
                            </span>
                        )}
                        {tip && hover !== null && (
                            <Tooltip
                                delay={0}
                                className="pointer-events-none absolute bottom-full z-20 mb-1.5 w-max max-w-[min(100%,220px)] -translate-x-1/2 rounded-md border border-line-strong bg-overlay px-2 py-1.5 text-[11.5px] leading-tight nums text-fg shadow-popover"
                                style={{
                                    left: `clamp(min(50%, 80px), ${((hover + 0.5) / bars.length) * 100}%, calc(100% - 80px))`,
                                }}
                            >
                                <Told
                                    bar={tip}
                                    label={rangeText({ from: tip.from, to: tip.from + step })}
                                    deploys={deploysIn(tip)}
                                />
                            </Tooltip>
                        )}
                    </div>
                    {strip && <Axis {...{ digest, strip, clock, width, shown, share, rangeText }} />}
                </div>
                <p id={hint} className="sr-only">
                    Press Enter to show only these lines, Shift and an arrow key for more of them, and Escape for all.
                </p>
            </div>
        </Card>
    );
}

const barWidth = (bars: number, gap: number) => `calc((100% + ${gap}px) / ${bars} - ${gap}px)`;

function Told({ bar, label, deploys }: { bar: StripBar; label: string; deploys: LogMark[] }) {
    const rows = [
        { name: 'Errors', count: bar.err, look: 'bg-cell-bad' },
        { name: 'Warnings', count: bar.warn, look: 'bg-cell-warn' },
        { name: 'Other', count: bar.other, look: 'bg-line-strong' },
    ].filter(({ count }) => count > 0);
    return (
        <>
            <span className="font-medium whitespace-nowrap">{label}</span>
            {deploys.map(({ sha, at }) => (
                <span key={`${at}${sha}`} className="mt-0.5 flex items-center gap-1.5 text-[11px] text-fg-muted">
                    <Rocket size={12} aria-hidden="true" />
                    <span className="font-mono">{sha}</span> went live
                </span>
            ))}
            {rows.map(({ name, count, look }) => (
                <span key={name} className="mt-0.5 flex items-center gap-1.5 text-[11px] text-fg-muted">
                    <i className={cn('size-2 rounded-[2px]', look)} />
                    {name} <b className="ml-auto pl-2 font-medium text-fg">{formatNumber(count)}</b>
                </span>
            ))}
            {!rows.length && <span className="mt-0.5 block text-[11px] text-fg-muted">No lines</span>}
        </>
    );
}

/** The first, the middle and the last time. The picked part writes its own time over them. */
function Axis({
    digest,
    clock,
    width,
    shown,
    share,
    rangeText,
    strip: { from, to },
}: {
    digest: LogDigest;
    clock: (at: number) => string;
    width: number;
    shown: TimeRange | null;
    share: (at: number) => number;
    rangeText: (range: TimeRange) => string;
    strip: LogStrip;
}) {
    const label = shown && rangeText(shown);
    const half = label ? labelWidth(label) / 2 : 0;
    const middle = shown
        ? Math.min(width - half + 5, Math.max(half - 5, ((share(shown.from) + share(shown.to)) / 2) * width))
        : 0;
    const [first, last] = digest.span ?? [from, to];
    const ticks = [
        { at: 0, text: clock(first), side: 'left-0' },
        { at: width / 2, text: clock((from + to) / 2), side: 'left-1/2 -translate-x-1/2' },
        { at: width, text: clock(last), side: 'right-0' },
    ].filter(({ at, text }) => {
        if (!label) return true;
        const size = labelWidth(text);
        const centre = at === 0 ? size / 2 : at === width ? width - size / 2 : at;
        return Math.abs(centre - middle) > half + size / 2;
    });
    return (
        <p className="nums relative mt-1.5 h-4 text-[11.5px] leading-4 text-fg-muted">
            {ticks.map(({ text, side }) => (
                <span key={side} className={cn('absolute whitespace-nowrap', side)}>
                    {text}
                </span>
            ))}
            {label && (
                <span className="absolute -translate-x-1/2 whitespace-nowrap text-accent-fg" style={{ left: middle }}>
                    {label}
                </span>
            )}
        </p>
    );
}
