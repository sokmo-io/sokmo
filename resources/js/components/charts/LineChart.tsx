import {
    createContext,
    useContext,
    useEffect,
    useId,
    useLayoutEffect,
    useMemo,
    useRef,
    useState,
    type PointerEvent,
    type ReactNode,
} from 'react';

import { cn } from '@/lib/cn';
import {
    calendarDay,
    formatClock,
    formatDate,
    formatDateTime,
    formatDuration,
    formatNumber,
    formatTime,
} from '@/lib/format';

import { Tooltip } from '../Tooltip';

import { ChartTable } from './ChartTable';
import { useScrub } from './Scrub';
import { niceRange, niceTop, valueTicks } from './domain';
import { useWidth } from './hooks';
import { useMorph, type Frame, type Series } from './morph';
import { covers, middle, moment, says, splitRuns, timeLabels, usualGap, type Clock, type Hole } from './time';

export interface LinePoint {
    v: number | null | undefined;
    status?: string;
    /** Why there is no value, such as "no answer". It also names the hole in the line. */
    missing?: string;
    /** There is no value because it failed, not because nobody asked. */
    fault?: boolean;
    deploy?: string;
    /** An ISO time or a calendar day. It places the point, and tells which point is which when the data changes. */
    t?: string | null;
    /** A band around the line (e.g. typical to slowest). */
    lo?: number | null;
    hi?: number | null;
}

export interface ChartMark {
    at: string;
    label: string;
    /** The last release came back. */
    back?: boolean;
}

export type LineTone = 'neutral' | 'bad' | 'ok' | 'info' | 'warn';

const stroke: Record<LineTone, string> = {
    neutral: 'var(--color-accent-fg)',
    bad: 'var(--color-danger-fg)',
    ok: 'var(--color-success-fg)',
    info: 'var(--color-info-fg)',
    warn: 'var(--color-attention-fg)',
};

const Together = createContext<{ at: number | null; point: (at: number | null) => void } | null>(null);

/** Charts of one time: pointing at one shows the same moment in the others. */
export function ChartsTogether({ children }: { children: ReactNode }) {
    const [at, point] = useState<number | null>(null);
    return <Together value={useMemo(() => ({ at, point }), [at])}>{children}</Together>;
}

interface LineChartProps {
    points: LinePoint[];
    /** Spoken summary: what it shows and the latest value. */
    label: string;
    height?: number;
    tone?: LineTone;
    /** A limit: the only dashed line, with its label at the end. */
    threshold?: { value: number; label?: string; tone?: LineTone };
    yMin?: number;
    /** A fixed top. Without it the top is a round number above the data, and stays while the data fits. */
    yMax?: number;
    /** The lowest value the top may have, so that a small value does not look like a peak. */
    yAtLeast?: number;
    /** The range on show. The scale fits the data again when it changes. */
    range?: string;
    format?: (value: number) => string;
    /** Lines at round values, with the values beside them. */
    grid?: boolean;
    /** Room for values of this many characters, so that charts under each other begin at one line. */
    valueRoom?: number;
    /** Fills what is under the line, for a level: how full or how busy. */
    area?: boolean;
    dot?: boolean;
    /** Labels under the chart, left to right, or round times of the viewer's day. */
    axis?: ReactNode[] | 'time';
    className?: string;
    padTop?: number;
    /** What the top of the band is called. */
    high?: string;
    /** The time on show, when it is more than from the first point to the last. */
    from?: string;
    to?: string;
    /** When the readings began. The time before it stays empty, where a hole says that something is missing. */
    since?: string | null;
    /** Each point covers this long from its time on, in ms. Without it a point is one moment. */
    every?: number;
    /** Moments further apart than this have a hole between them, in ms. Usually two missed readings. */
    gap?: number;
    marks?: ChartMark[];
    /** The numbers instead of the drawing. */
    table?: boolean;
    /** The reading at the pointer stands beside the chart instead of in a box over it. Its time stands on the axis. */
    onStop?: (reading: StopReading | null) => void;
}

export interface StopReading {
    /** Nothing when nobody measured. */
    value?: number;
    high?: number;
}

/** A point in a path, to a tenth of a pixel. */
function at([x, y]: number[]): string {
    return `${Math.round(x * 10) / 10} ${Math.round(y * 10) / 10}`;
}

/** Straight from reading to reading: a curve would show values that nobody measured. */
function straight(points: number[][]): string {
    return points.length ? `M${points.map(at).join('L')}` : '';
}

/** Runs without a missing value. */
function unbroken<T>(items: T[], whole: (item: T) => boolean): T[][] {
    const out: T[][] = [[]];
    for (const item of items) {
        if (whole(item)) out[out.length - 1].push(item);
        else out.push([]);
    }
    return out.filter((run) => run.length > 0);
}

function between(from: number | null | undefined, to: number | null | undefined, k: number) {
    return typeof from === 'number' && typeof to === 'number' ? from + (to - from) * k : to;
}

const byPlace: Series<LinePoint> = {
    key: (point) => point.t,
    blend: (from, to, k) => ({
        ...to,
        v: between(from.v, to.v, k),
        lo: between(from.lo, to.lo, k),
        hi: between(from.hi, to.hi, k),
    }),
};
const byTime: Series<LinePoint> = { ...byPlace, timed: true };

function sameLine(a: Frame<LinePoint>, b: Frame<LinePoint>): boolean {
    return (
        a.items.length === b.items.length &&
        a.start === b.start &&
        a.end === b.end &&
        a.scale.every((value, i) => value === b.scale[i]) &&
        a.items.every((p, i) => {
            const q = b.items[i];
            return p.t === q.t && p.v === q.v && p.lo === q.lo && p.hi === q.hi;
        })
    );
}

const DAY = 86_400_000;
/** The width of a character of the small text, at most. */
const CHARACTER = 6.4;
/** The height of the limit's label. */
const LABEL = 13;
/** A hole narrower than this is only a break in the line: its stripes would look like a fault in the drawing. */
const HOLE = 14;

export function readoutTime(t: string | null | undefined): string {
    if (!t) return '';
    return /^\d{4}-\d{2}-\d{2}$/.test(t) ? calendarDay(t) : formatClock(t);
}

/** The length of a hole, and shorter for a narrow one: seconds, or minutes after days, say nothing here. */
function lengths(ms: number): string[] {
    const units = [DAY, DAY / 24, DAY / 1440];
    const minutes = ms < 2 * 60_000 ? ms : Math.round(ms / 60_000) * 60_000;
    const unit = units.find((size) => ms >= 3 * size);
    return [formatDuration(minutes), unit ? formatDuration(Math.round(ms / unit) * unit) : formatDuration(ms)];
}

function stretch(from: number, to: number, long: boolean): string {
    const [start, end] = [new Date(from).toISOString(), new Date(to).toISOString()];
    if (!long) return `${formatTime(start)} to ${formatTime(end)}`;
    const sameDay = formatDate(start) === formatDate(end);
    return `${formatDateTime(start)} to ${sameDay ? formatTime(end) : formatDateTime(end)}`;
}

/** What the pointer or the arrow keys stop at: a point, or a hole without any point in it. */
interface Stop {
    /** Its place on the time axis. */
    x: number;
    point?: LinePoint;
    time: string;
    marks: ChartMark[];
}

export function LineChart({
    points,
    label,
    height = 60,
    tone = 'neutral',
    threshold,
    yMin,
    yMax,
    yAtLeast,
    range = '',
    format = formatNumber,
    grid = false,
    valueRoom = 0,
    area = false,
    dot = true,
    axis,
    className,
    padTop: padding = 8,
    high = 'p95',
    from,
    to,
    since,
    every,
    gap,
    marks = [],
    table = false,
    onStop,
}: LineChartProps) {
    const [box, width] = useWidth<HTMLDivElement>();
    const svgRef = useRef<SVGSVGElement>(null);
    const clip = useId();
    const hatch = useId();

    const times = points.map((p) => moment(p.t));
    // Without a time for each point they stand side by side.
    const timed = times.length > 0 && times.every(Number.isFinite);
    const clock: Clock = timed
        ? {
              from: from ? moment(from) : times[0],
              to: to ? moment(to) : times[times.length - 1] + (every ?? 0),
              every,
              gap: gap ?? usualGap(times),
              since: since ? moment(since) : undefined,
          }
        : { from: 0, to: Math.max(points.length - 1, 1), gap: Infinity };
    const long = timed && clock.to - clock.from > 1.1 * DAY;

    const whole = useMemo(
        () => (timed ? splitRuns(points, clock) : { runs: [], holes: [] }),
        [points, timed, clock.from, clock.to, clock.gap, clock.since, every],
    );
    const stops: Stop[] = points.flatMap((point, i) => {
        if (!timed) return { x: i, point, time: readoutTime(point.t), marks: [] };
        if (!says(point, clock)) return [];
        const [start, end] = covers(times[i], clock);
        const time = every
            ? stretch(start, end, long)
            : long && !/^\d{4}-\d{2}-\d{2}$/.test(point.t!)
              ? formatDateTime(point.t!)
              : readoutTime(point.t);
        return { x: (start + end) / 2, point, time, marks: [] };
    });
    for (const hole of whole.holes) {
        if (hole.item !== undefined) continue;
        const time = `${stretch(hole.from, hole.to, long)} (${lengths(hole.to - hole.from)[0]})`;
        stops.push({ x: (hole.from + hole.to) / 2, time, marks: [] });
    }
    stops.sort((a, b) => a.x - b.x);
    // A mark belongs to the first reading that ends after it.
    const shownMarks = timed ? marks.filter((m) => moment(m.at) >= clock.from && moment(m.at) <= clock.to) : [];
    for (const mark of shownMarks) {
        const after = moment(mark.at) - (every ?? 0) / 2;
        const stop = stops.find((item) => item.x >= after) ?? stops[stops.length - 1];
        stop?.marks.push(mark);
    }
    const marksText = (list: ChartMark[]) =>
        list.length > 3
            ? `${list.length} deploys, last: ${list[list.length - 1].label}`
            : list.map((m) => m.label).join(', ');
    const reading = ({ point: p }: Stop) =>
        typeof p?.v === 'number' ? format(p.v) : p ? (p.missing ?? 'no reading') : 'no data';
    const highOf = ({ point: p }: Stop) => (typeof p?.hi === 'number' && p.hi !== p.v ? `${high} ${format(p.hi)}` : '');
    const notes = (stop: Stop) => [stop.point?.deploy, marksText(stop.marks)].filter(Boolean).join(', ');

    const { hover, setHover, controls } = useScrub(stops.length, label, (i) =>
        [stops[i].time, reading(stops[i]), stops[i].point?.status, highOf(stops[i]), notes(stops[i])]
            .filter(Boolean)
            .join(', '),
    );

    const together = useContext(Together);
    const tell = together?.point;
    const own = hover === null ? null : stops[hover]?.x;
    useEffect(() => {
        if (!tell || typeof own !== 'number') return;
        tell(own);
        return () => tell(null);
    }, [tell, own]);

    const elsewhere = hover === null && stops.length > 0 ? (together?.at ?? null) : null;
    const stop =
        elsewhere === null
            ? hover === null
                ? null
                : stops[hover]
            : stops.reduce((near, each) => (Math.abs(each.x - elsewhere) < Math.abs(near.x - elsewhere) ? each : near));
    const shown = stop ? `${stop.point?.v} ${stop.point?.hi}` : null;
    useLayoutEffect(() => {
        const { v, hi } = stop?.point ?? {};
        onStop?.(stop && { value: v ?? undefined, high: hi ?? undefined });
        // oxlint-disable-next-line react-hooks/exhaustive-deps
    }, [onStop, shown]);

    const readings = points.flatMap((p) => [p.v, p.lo, p.hi]).filter((v): v is number => Number.isFinite(v));
    const least = Math.max(threshold?.value ?? 0, yAtLeast ?? 0);
    const held = useRef<{ range: string; scale: [number, number] } | null>(null);
    const before = held.current?.range === range ? held.current.scale : null;
    const scale =
        yMin === undefined && yMax === undefined
            ? niceRange(Math.min(...readings), Math.max(...readings, least || -Infinity), before)
            : ([yMin ?? Math.min(...readings), yMax ?? niceTop(Math.max(...readings), before?.[1], least)] as [
                  number,
                  number,
              ]);
    held.current = { range, scale };

    const target = { items: points, start: clock.from, end: clock.to, scale };
    const { frame, moving } = useMorph(target, timed ? byTime : byPlace, sameLine);

    if (table) {
        return (
            <ChartTable
                label={label}
                high={points.some((p) => typeof p.hi === 'number') ? high : undefined}
                rows={[...stops].reverse().map((stop) => ({
                    key: `${stop.x} ${stop.time}`,
                    time: stop.time,
                    value: reading(stop),
                    high: typeof stop.point?.hi === 'number' ? format(stop.point.hi) : undefined,
                    note: [stop.point?.status, notes(stop)].filter(Boolean).join(' · '),
                }))}
            />
        );
    }

    // The label of the limit has its own line, also when the limit is the top.
    const padTop = threshold?.label ? Math.max(padding, LABEL + 2) : padding;
    const [lo, topNow] = frame.scale;
    const hi = Number.isFinite(topNow) && topNow > lo ? topNow : lo + 1;
    const padBottom = 2;
    const endPad = dot ? 6 : 1;
    const plot = Math.max(width - endPad, 1);
    const x = (place: number) => ((place - frame.start) / (frame.end - frame.start || 1)) * plot;
    const y = (v: number) => padTop + (1 - (v - lo) / (hi - lo)) * (height - padTop - padBottom);

    const items = frame.items;
    const place = (i: number) => (timed ? middle(moment(items[i].t), clock) : i);
    let runs: number[][];
    let holes: Hole[] = [];
    if (width === 0) {
        runs = [];
    } else if (timed) {
        ({ runs, holes } = moving
            ? splitRuns(items, { ...clock, from: frame.start, to: Math.max(frame.end, clock.to) })
            : whole);
    } else {
        runs = unbroken([...items.keys()], (i) => typeof items[i].v === 'number' && Number.isFinite(items[i].v));
    }
    holes = holes.filter((hole) => hole.fault || x(hole.to) - x(hole.from) >= HOLE);
    const last = runs.at(-1)?.at(-1);
    const highRuns = runs.flatMap((run) => unbroken(run, (i) => typeof items[i].hi === 'number'));
    const lowOf = (i: number) => items[i].lo ?? items[i].v ?? 0;

    const colour = stroke[tone];
    const thresholdColour = threshold ? stroke[threshold.tone ?? 'bad'] : '';
    const ticks = grid && readings.length ? valueTicks(scale[0], scale[1], height < 90 ? 2 : 4) : [];
    const gutter = ticks.length
        ? Math.ceil(Math.max(valueRoom, ...ticks.map((v) => format(v).length)) * CHARACTER) + 8
        : 0;
    const limitTop = threshold ? y(threshold.value) : 0;
    // The label stands on its line, at the end where it hides no reading.
    const labelWidth = (threshold?.label?.length ?? 0) * CHARACTER + 8;
    const hidden = (left: number) =>
        threshold !== undefined &&
        stops.some(({ x: moment, point }) => {
            const px = ((moment - clock.from) / (clock.to - clock.from || 1)) * plot;
            const near = px >= left - 4 && px <= left + labelWidth + 4;
            return near && Math.max(point?.v ?? -Infinity, point?.hi ?? -Infinity) > threshold.value;
        });
    const labelLeft = width > 0 && hidden(width - labelWidth) && !hidden(0);

    // Deploys closer together than their marks are one mark.
    const heads: Array<{ x: number; back: boolean }> = [];
    for (const mark of shownMarks) {
        const head = { x: x(moment(mark.at)), back: mark.back === true };
        const near = heads.at(-1);
        if (near && head.x - near.x < 9) near.back ||= head.back;
        else heads.push(head);
    }

    function pick(clientX: number) {
        const rect = svgRef.current?.getBoundingClientRect();
        if (!rect || stops.length === 0) return;
        const share = (clientX - rect.left) / Math.max(rect.width - endPad, 1);
        const pointed = clock.from + share * (clock.to - clock.from);
        const inside = whole.holes.find((h) => h.item === undefined && pointed > h.from && pointed < h.to);
        const goal = inside ? (inside.from + inside.to) / 2 : pointed;
        let nearest = 0;
        stops.forEach((stop, i) => {
            if (inside ? !stop.point && stop.x === goal : Math.abs(stop.x - goal) < Math.abs(stops[nearest].x - goal))
                nearest = i;
        });
        setHover(nearest);
    }

    const hv = stop?.point?.v;
    const tipLeft = stop ? x(stop.x) : 0;
    /** Half of the time's box. */
    const room = ((stop?.time.length ?? 0) * CHARACTER) / 2 + 7;
    const timeAt = Math.max(room - 6, Math.min(tipLeft, width - room));
    const showsTime = Boolean(stop && onStop && width > 0);

    return (
        <div className={cn('relative min-w-0', className)}>
            <div className="relative" style={{ marginLeft: gutter }}>
                {ticks.map((v) => (
                    <span
                        key={v}
                        aria-hidden="true"
                        className="nums pointer-events-none absolute right-full mr-2 -translate-y-1/2 text-[11px] leading-none whitespace-nowrap text-fg-subtle"
                        style={{ top: y(v) }}
                    >
                        {format(v)}
                    </span>
                ))}
                <div ref={box} className="relative w-full" style={{ height }}>
                    <svg
                        ref={svgRef}
                        width={width || '100%'}
                        height={height}
                        viewBox={width ? `0 0 ${width} ${height}` : undefined}
                        {...controls}
                        onPointerMove={(e: PointerEvent) => pick(e.clientX)}
                        className="block touch-pan-y overflow-visible rounded-sm"
                    >
                        <defs>
                            {moving && (
                                <clipPath id={clip}>
                                    <rect x={-1} y={-4} width={width + 2} height={height + 8} />
                                </clipPath>
                            )}
                            <pattern
                                id={hatch}
                                width={6}
                                height={6}
                                patternUnits="userSpaceOnUse"
                                patternTransform="rotate(45)"
                            >
                                <line y2={6} stroke="var(--color-danger-fg)" strokeOpacity={0.55} strokeWidth={2} />
                            </pattern>
                        </defs>
                        {width > 0 &&
                            ticks.map((v) => (
                                <line key={v} x2={width} y1={y(v)} y2={y(v)} stroke="var(--color-line-muted)" />
                            ))}
                        <g clipPath={moving ? `url(#${clip})` : undefined}>
                            {holes.map((hole) => (
                                <rect
                                    key={hole.from}
                                    data-hole={hole.fault ? 'fault' : 'unknown'}
                                    x={x(hole.from)}
                                    width={Math.max(1, x(hole.to) - x(hole.from))}
                                    y={padTop}
                                    height={height - padTop - padBottom}
                                    // Nobody asked: a quiet gap. Only a failure is worth stripes.
                                    fill={hole.fault ? `url(#${hatch})` : 'var(--color-hover)'}
                                />
                            ))}
                            {highRuns.map((run) => {
                                // An hour alone is a band as wide as its line.
                                const sides = run.length > 1 ? run.map((i) => [i, 0]) : [-1, 1].map((d) => [run[0], d]);
                                const upper = sides.map(([i, d]) => [x(place(i)) + d, y(items[i].hi!)]);
                                const lower = sides.map(([i, d]) => [x(place(i)) + d, y(lowOf(i))]).reverse();
                                return (
                                    <path
                                        key={run[0]}
                                        data-band=""
                                        d={`${straight([...upper, ...lower])}Z`}
                                        fill={colour}
                                        opacity={0.14}
                                    />
                                );
                            })}
                            {heads.map((head) => (
                                <g key={head.x} data-mark={head.back ? 'back' : 'deploy'}>
                                    <line
                                        x1={head.x}
                                        x2={head.x}
                                        y1={5}
                                        y2={height - padBottom}
                                        stroke="var(--color-fg-muted)"
                                        strokeOpacity={0.5}
                                    />
                                    <path
                                        d={
                                            head.back
                                                ? `M${head.x} 0l4 4l-4 4l-4 -4Z`
                                                : `M${head.x - 3.5} 4a3.5 3.5 0 0 1 7 0a3.5 3.5 0 0 1 -7 0Z`
                                        }
                                        fill={head.back ? 'var(--color-danger-fg)' : 'var(--color-fg-muted)'}
                                    />
                                </g>
                            ))}
                            {threshold && width > 0 && (
                                <line
                                    x1={0}
                                    x2={width}
                                    y1={limitTop}
                                    y2={limitTop}
                                    stroke={thresholdColour}
                                    strokeOpacity={0.7}
                                    strokeDasharray="6 4"
                                />
                            )}
                            {runs.map((run) => {
                                const line = run.map((i) => [x(place(i)), y(items[i].v!)]);
                                return (
                                    <g key={run[0]}>
                                        {area && line.length > 1 && (
                                            <path
                                                data-area=""
                                                d={`${straight([...line, [line.at(-1)![0], y(lo)], [line[0][0], y(lo)]])}Z`}
                                                fill={colour}
                                                opacity={0.1}
                                            />
                                        )}
                                        {line.length === 1 && (
                                            <circle cx={line[0][0]} cy={line[0][1]} r={2} fill={colour} />
                                        )}
                                        <path
                                            data-line=""
                                            d={straight(line)}
                                            fill="none"
                                            stroke={colour}
                                            strokeWidth={1.5}
                                            strokeLinecap="round"
                                            strokeLinejoin="round"
                                        />
                                    </g>
                                );
                            })}
                            {dot && last !== undefined && !stop && (
                                <g>
                                    <circle
                                        cx={x(place(last))}
                                        cy={y(items[last].v!)}
                                        r={4.5}
                                        fill="var(--color-panel)"
                                    />
                                    <circle cx={x(place(last))} cy={y(items[last].v!)} r={2.5} fill={colour} />
                                </g>
                            )}
                            {width > 0 &&
                                items.map(
                                    (p, i) =>
                                        p.deploy && (
                                            <line
                                                key={i}
                                                x1={x(place(i))}
                                                x2={x(place(i))}
                                                y1={0}
                                                y2={6}
                                                stroke="var(--color-fg-muted)"
                                                strokeWidth={2}
                                            />
                                        ),
                                )}
                        </g>
                        {stop && width > 0 && (
                            <g aria-hidden="true">
                                <line x1={tipLeft} x2={tipLeft} y1={0} y2={height} stroke="var(--color-fg-muted)" />
                                {typeof hv === 'number' && (
                                    <circle
                                        cx={tipLeft}
                                        cy={y(hv)}
                                        r={3}
                                        fill={colour}
                                        stroke="var(--color-panel)"
                                        strokeWidth={1.5}
                                    />
                                )}
                            </g>
                        )}
                    </svg>
                    {holes.map((hole) => {
                        const room = x(hole.to) - x(hole.from) - 14;
                        const [full, short] = lengths(hole.to - hole.from);
                        const text = [`${hole.word} · ${full}`, `${hole.word} · ${short}`, full, short].find(
                            (words) => words.length * CHARACTER <= room,
                        );
                        return (
                            text && (
                                <span
                                    key={hole.from}
                                    data-length=""
                                    aria-hidden="true"
                                    className={cn(
                                        'nums pointer-events-none absolute -translate-1/2 rounded-sm bg-panel px-1 py-0.5 text-[11px] leading-none whitespace-nowrap',
                                        hole.fault ? 'text-danger-fg' : 'text-fg-muted',
                                    )}
                                    style={{ left: x((hole.from + hole.to) / 2), top: (height + padTop) / 2 }}
                                >
                                    {text}
                                </span>
                            )
                        );
                    })}
                    {threshold?.label && (
                        <span
                            data-limit=""
                            className={cn(
                                'nums pointer-events-none absolute rounded-sm bg-panel/85 px-1 text-[11px] whitespace-nowrap',
                                labelLeft ? 'left-0' : 'right-0',
                            )}
                            style={{ color: thresholdColour, lineHeight: `${LABEL}px`, top: limitTop - LABEL - 1 }}
                        >
                            {threshold.label}
                        </span>
                    )}
                    {stop && !onStop && (
                        <Tooltip
                            delay={0}
                            className="pointer-events-none absolute bottom-full z-20 mb-1.5 -translate-x-1/2 w-max max-w-[min(100%,200px)] nums rounded-md border border-line-strong bg-overlay px-2 py-1.5 text-[11.5px] leading-tight whitespace-normal text-fg shadow-popover"
                            style={{ left: Math.max(Math.min(width / 2, 100), Math.min(tipLeft, width - 100)) }}
                        >
                            <span className="font-medium">{reading(stop)}</span>
                            {stop.point?.status && <span> · {stop.point.status}</span>}
                            {highOf(stop) && <span className="block text-fg-muted">{highOf(stop)}</span>}
                            {elsewhere === null && (stop.time || notes(stop)) && (
                                <span className="mt-0.5 block text-[11px] text-fg-muted">
                                    {stop.time}
                                    {notes(stop) && <span className="block text-fg">{notes(stop)}</span>}
                                </span>
                            )}
                        </Tooltip>
                    )}
                </div>
                {axis === 'time' && (
                    <div aria-hidden="true" className="nums relative mt-1.5 h-3.5 text-[11px] text-fg-subtle">
                        {showsTime && (
                            <span
                                data-time=""
                                className="absolute -top-1 z-10 -translate-x-1/2 rounded-md border border-line-strong bg-overlay px-1.5 py-0.5 leading-4 whitespace-nowrap text-fg"
                                style={{ left: timeAt }}
                            >
                                {stop?.time}
                            </span>
                        )}
                        {width > 0 &&
                            timed &&
                            timeLabels(clock, plot, width).map((time) => {
                                const iso = new Date(time).toISOString();
                                const midnight = formatTime(iso) === '00:00';
                                const left = ((time - clock.from) / (clock.to - clock.from)) * plot;
                                // The box would leave half of it.
                                if (showsTime && Math.abs(left - timeAt) < room + 3.5 * CHARACTER) return null;
                                return (
                                    <span
                                        key={time}
                                        className="absolute -translate-x-1/2 leading-3 whitespace-nowrap"
                                        style={{ left }}
                                    >
                                        {midnight ? formatDate(iso) : formatTime(iso)}
                                    </span>
                                );
                            })}
                    </div>
                )}
            </div>
            {Array.isArray(axis) && (
                <div
                    className="nums mt-1.5 flex justify-between text-[11px] text-fg-muted"
                    style={{ marginLeft: gutter }}
                >
                    {axis.map((a, i) => (
                        <span key={i}>{a}</span>
                    ))}
                </div>
            )}
        </div>
    );
}
