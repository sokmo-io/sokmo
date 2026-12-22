import { useId, useRef, type PointerEvent, type ReactNode } from 'react';

import { cn } from '@/lib/cn';
import { calendarDay, formatClock, formatNumber } from '@/lib/format';

import { Tooltip } from '../Tooltip';

import { useScrub } from './Scrub';
import { niceRange, niceTop } from './domain';
import { useWidth } from './hooks';
import { useMorph, type Frame, type Series } from './morph';

export interface LinePoint {
    v: number | null | undefined;
    status?: string;
    missing?: string;
    deploy?: string;
    /** An ISO time or a calendar day, for the readout. It also tells which point is which when the data changes. */
    t?: string | null;
    /** A band around the line (e.g. p50 to p95). */
    lo?: number | null;
    hi?: number | null;
}

export type LineTone = 'neutral' | 'bad' | 'ok' | 'info' | 'warn';

const stroke: Record<LineTone, string> = {
    neutral: 'var(--color-fg-2)',
    bad: 'var(--color-danger-fg)',
    ok: 'var(--color-success-fg)',
    info: 'var(--color-info-fg)',
    warn: 'var(--color-attention-fg)',
};

interface LineChartProps {
    points: LinePoint[];
    /** Spoken summary: what it shows and the latest value. */
    label: string;
    height?: number;
    tone?: LineTone;
    /** Paint stretches above the threshold in this tone. */
    threshold?: { value: number; label?: string; tone?: LineTone };
    yMin?: number;
    /** A fixed top. Without it the top is a round number above the data, and stays while the data fits. */
    yMax?: number;
    /** The lowest value the top may have, so that a small value does not look like a peak. */
    yAtLeast?: number;
    /** The range on show. The scale fits the data again when it changes. */
    range?: string;
    format?: (value: number) => string;
    grid?: boolean;
    dot?: boolean;
    /** Axis labels under the chart, left to right. */
    axis?: ReactNode[];
    className?: string;
    padTop?: number;
    /** What the top of the band is called. */
    high?: string;
}

/** A point in a path, to a tenth of a pixel. */
function at([x, y]: number[]): string {
    return `${Math.round(x * 10) / 10} ${Math.round(y * 10) / 10}`;
}

function smooth(pts: Array<[number, number]>): string {
    if (pts.length === 0) return '';
    let d = `M${at(pts[0])}`;
    for (let i = 0; i < pts.length - 1; i++) {
        const p0 = pts[i - 1] ?? pts[i];
        const p1 = pts[i];
        const p2 = pts[i + 1];
        const p3 = pts[i + 2] ?? p2;
        const c1 = [p1[0] + (p2[0] - p0[0]) / 6, p1[1] + (p2[1] - p0[1]) / 6];
        const c2 = [p2[0] - (p3[0] - p1[0]) / 6, p2[1] - (p3[1] - p1[1]) / 6];
        d += `C${at(c1)} ${at(c2)} ${at(p2)}`;
    }
    return d;
}

/** Runs of consecutive readings, split where one is missing. */
function runs(values: Array<number | null | undefined>, x: (i: number) => number, y: (v: number) => number) {
    const out: Array<Array<[number, number]>> = [];
    let current: Array<[number, number]> = [];
    values.forEach((v, i) => {
        if (v === null || v === undefined || !Number.isFinite(v)) {
            if (current.length) out.push(current);
            current = [];
            return;
        }
        current.push([x(i), y(v)]);
    });
    if (current.length) out.push(current);
    return out;
}

function between(from: number | null | undefined, to: number | null | undefined, k: number) {
    return typeof from === 'number' && typeof to === 'number' ? from + (to - from) * k : to;
}

const series: Series<LinePoint> = {
    key: (point) => point.t,
    blend: (from, to, k) => ({
        ...to,
        v: between(from.v, to.v, k),
        lo: between(from.lo, to.lo, k),
        hi: between(from.hi, to.hi, k),
    }),
};

function sameLine(a: Frame<LinePoint>, b: Frame<LinePoint>): boolean {
    return (
        a.items.length === b.items.length &&
        a.scale.every((value, i) => value === b.scale[i]) &&
        a.items.every((p, i) => {
            const q = b.items[i];
            return p.t === q.t && p.v === q.v && p.lo === q.lo && p.hi === q.hi;
        })
    );
}

export function readoutTime(t: string | null | undefined): string {
    if (!t) return '';
    return /^\d{4}-\d{2}-\d{2}$/.test(t) ? calendarDay(t) : formatClock(t);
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
    dot = true,
    axis,
    className,
    padTop = 8,
    high,
}: LineChartProps) {
    const [box, width] = useWidth<HTMLDivElement>();
    const svgRef = useRef<SVGSVGElement>(null);
    const { hover, setHover, controls } = useScrub(points.length, label, (i) => {
        const p = points[i];
        return [
            readoutTime(p.t),
            typeof p.v === 'number' ? format(p.v) : (p.missing ?? 'no reading'),
            p.status,
            typeof p.hi === 'number' && p.hi !== p.v && `${high ?? 'p95'} ${format(p.hi)}`,
            p.deploy,
        ]
            .filter(Boolean)
            .join(', ');
    });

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

    const target = { items: points, start: 0, end: Math.max(points.length - 1, 1), scale };
    const { frame, place, moving } = useMorph(target, series, sameLine);
    const clip = useId();
    // One point more than fits on both sides, for the line to come from.
    const first = Math.max(0, Math.floor(frame.start) - 1);
    const drawn = frame.items.slice(first, Math.ceil(frame.end) + 2);
    const [lo, topNow] = frame.scale;
    const hi = Number.isFinite(topNow) && topNow > lo ? topNow : lo + 1;
    const padBottom = 2;
    const endPad = dot ? 6 : 1;
    const plot = Math.max(width - endPad, 1);
    const xOf = (at: number) => ((at - frame.start) / (frame.end - frame.start)) * plot;
    const x = (i: number) => xOf(first + i);
    const y = (v: number) => padTop + (1 - (v - lo) / (hi - lo)) * (height - padTop - padBottom);

    const segs =
        width > 0
            ? runs(
                  drawn.map((p) => p.v),
                  x,
                  y,
              )
            : [];
    const last = drawn.findLastIndex((p) => Number.isFinite(p.v));

    let bandPath = '';
    if (width > 0 && drawn.filter((p) => typeof p.hi === 'number').length > 1) {
        const upper: Array<[number, number]> = [];
        const lower: Array<[number, number]> = [];
        drawn.forEach((p, i) => {
            if (typeof p.hi === 'number' && typeof p.lo === 'number') {
                upper.push([x(i), y(p.hi)]);
                lower.push([x(i), y(p.lo)]);
            }
        });
        bandPath = `${smooth(upper)}L${lower.reverse().map(at).join('L')}Z`;
    }

    const colour = stroke[tone];
    const thresholdColour = threshold ? stroke[threshold.tone ?? 'bad'] : '';

    function pick(clientX: number) {
        const rect = svgRef.current?.getBoundingClientRect();
        if (!rect || points.length === 0) return;
        const i = Math.round(((clientX - rect.left) / Math.max(rect.width - endPad, 1)) * (points.length - 1));
        setHover(Math.max(0, Math.min(points.length - 1, i)));
    }

    const hp = hover !== null ? points[hover] : null;
    const hv = hp?.v;
    const tipLeft = hover !== null ? xOf(place(hover)) : 0;

    return (
        <div className={cn('relative min-w-0', className)}>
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
                    {grid &&
                        [1, 2, 3].map((k) => {
                            const gy = padTop + ((height - padTop - padBottom) * k) / 4;
                            return <line key={k} x1={0} x2={width} y1={gy} y2={gy} stroke="var(--color-line-muted)" />;
                        })}
                    {moving && (
                        <clipPath id={clip}>
                            <rect x={-1} y={-4} width={width + 2} height={height + 8} />
                        </clipPath>
                    )}
                    <g clipPath={moving ? `url(#${clip})` : undefined}>
                        {bandPath && <path d={bandPath} fill={colour} opacity={0.1} />}
                        {threshold && width > 0 && (
                            <line
                                x1={0}
                                x2={width}
                                y1={y(threshold.value)}
                                y2={y(threshold.value)}
                                stroke={thresholdColour}
                                strokeOpacity={0.55}
                                strokeDasharray="3 3"
                            />
                        )}
                        {segs.map((seg, k) => {
                            const line = smooth(seg);
                            return (
                                <g key={k}>
                                    {seg.length === 1 && <circle cx={seg[0][0]} cy={seg[0][1]} r={2} fill={colour} />}
                                    <path
                                        d={line}
                                        fill="none"
                                        stroke={colour}
                                        strokeWidth={1.5}
                                        strokeLinecap="round"
                                        strokeLinejoin="round"
                                    />
                                </g>
                            );
                        })}
                        {dot && last >= 0 && width > 0 && hover === null && (
                            <g>
                                <circle
                                    cx={x(last)}
                                    cy={y(drawn[last].v as number)}
                                    r={4.5}
                                    fill="var(--color-panel)"
                                />
                                <circle cx={x(last)} cy={y(drawn[last].v as number)} r={2.5} fill={colour} />
                            </g>
                        )}
                        {width > 0 &&
                            drawn.map(
                                (p, i) =>
                                    p.deploy && (
                                        <line
                                            key={i}
                                            x1={x(i)}
                                            x2={x(i)}
                                            y1={0}
                                            y2={6}
                                            stroke="var(--color-fg-muted)"
                                            strokeWidth={2}
                                        />
                                    ),
                            )}
                    </g>
                    {hover !== null && width > 0 && (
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
                {hover !== null && hp && (
                    <Tooltip
                        delay={0}
                        className="pointer-events-none absolute bottom-full z-20 mb-1.5 -translate-x-1/2 w-max max-w-[min(100%,200px)] nums rounded-md border border-line-strong bg-overlay px-2 py-1.5 text-[11.5px] leading-tight whitespace-normal text-fg shadow-popover"
                        style={{ left: Math.max(Math.min(width / 2, 100), Math.min(tipLeft, width - 100)) }}
                    >
                        <span className="num font-medium">
                            {typeof hv === 'number' ? format(hv) : (hp.missing ?? 'no reading')}
                        </span>
                        {hp.status && <span> · {hp.status}</span>}
                        {typeof hp.hi === 'number' && hp.hi !== hv && (
                            <span className="num text-fg-muted">
                                {' · '}
                                {high ?? 'p95'} {format(hp.hi)}
                            </span>
                        )}
                        {hp.t && (
                            <span className="mt-0.5 block font-mono text-[10.5px] text-fg-muted">
                                {readoutTime(hp.t)}
                                {hp.deploy && <span className="block text-fg">{hp.deploy}</span>}
                            </span>
                        )}
                    </Tooltip>
                )}
            </div>
            {axis && (
                <div className="mt-1.5 flex justify-between font-mono text-[10.5px] text-fg-muted">
                    {axis.map((a, i) => (
                        <span key={i}>{a}</span>
                    ))}
                </div>
            )}
        </div>
    );
}
