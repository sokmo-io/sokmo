import { useId, useRef, useState, type KeyboardEvent, type PointerEvent, type ReactNode } from 'react';

import { cn } from '@/lib/cn';
import { formatClock } from '@/lib/format';

import { useSeen, useWidth } from './hooks';

/*
 * A small line chart in E's manner: a 1.5px line with a soft area under it,
 * an optional p95 band, a dashed threshold, a dot at the latest value.
 * It draws in from left to right the first time it is seen. Pointer or
 * arrow keys move a crosshair with the value and time. A missing reading
 * is a gap, never a zero.
 */

export interface LinePoint {
    v: number | null | undefined;
    /** ISO time or label, for the readout. */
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
    yMax?: number;
    format?: (value: number) => string;
    /** A second line on its own scale (load next to CPU). */
    overlay?: { values: Array<number | null | undefined>; label: string; format: (value: number) => string };
    grid?: boolean;
    dot?: boolean;
    /** Axis labels under the chart, left to right. */
    axis?: ReactNode[];
    className?: string;
    padTop?: number;
}

function smooth(pts: Array<[number, number]>): string {
    if (pts.length === 0) return '';
    let d = `M${pts[0][0].toFixed(1)} ${pts[0][1].toFixed(1)}`;
    for (let i = 0; i < pts.length - 1; i++) {
        const p0 = pts[i - 1] ?? pts[i];
        const p1 = pts[i];
        const p2 = pts[i + 1];
        const p3 = pts[i + 2] ?? p2;
        const c1 = [p1[0] + (p2[0] - p0[0]) / 6, p1[1] + (p2[1] - p0[1]) / 6];
        const c2 = [p2[0] - (p3[0] - p1[0]) / 6, p2[1] - (p3[1] - p1[1]) / 6];
        d += `C${c1[0].toFixed(1)} ${c1[1].toFixed(1)} ${c2[0].toFixed(1)} ${c2[1].toFixed(1)} ${p2[0].toFixed(1)} ${p2[1].toFixed(1)}`;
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

export function readoutTime(t: string | null | undefined): string {
    if (!t) return '';
    return /^\d{4}-\d{2}-\d{2}T/.test(t) ? formatClock(t) : t;
}

export function LineChart({
    points,
    label,
    height = 60,
    tone = 'neutral',
    threshold,
    yMin,
    yMax,
    format = (v) => String(Math.round(v)),
    overlay,
    grid = false,
    dot = true,
    axis,
    className,
    padTop = 8,
}: LineChartProps) {
    const [box, width] = useWidth<HTMLDivElement>();
    const svgRef = useRef<SVGSVGElement>(null);
    const seen = useSeen(svgRef);
    const [hover, setHover] = useState<number | null>(null);
    const gradientId = useId().replace(/:/g, '');

    const values = points.map((p) => p.v);
    const finite = values.filter((v): v is number => v !== null && v !== undefined && Number.isFinite(v));
    const bandHi = points.map((p) => p.hi).filter((v): v is number => typeof v === 'number');
    const bandLo = points.map((p) => p.lo).filter((v): v is number => typeof v === 'number');
    const lo = yMin ?? Math.min(...finite, ...bandLo, threshold ? threshold.value : Infinity);
    let hi = yMax ?? Math.max(...finite, ...bandHi, threshold ? threshold.value * 1.08 : -Infinity);
    if (!Number.isFinite(hi) || hi <= lo) hi = lo + 1;
    const padBottom = 2;
    const endPad = dot ? 6 : 1;
    const n = Math.max(points.length - 1, 1);
    const x = (i: number) => (i / n) * Math.max(width - endPad, 1);
    const y = (v: number) => padTop + (1 - (v - lo) / (hi - lo)) * (height - padTop - padBottom);

    const segs = width > 0 ? runs(values, x, y) : [];
    const last = (() => {
        for (let i = values.length - 1; i >= 0; i--) {
            const v = values[i];
            if (v !== null && v !== undefined && Number.isFinite(v)) return i;
        }
        return -1;
    })();

    const overlayFinite = overlay?.values.filter((v): v is number => typeof v === 'number') ?? [];
    const oHi = overlayFinite.length ? Math.max(...overlayFinite) * 1.15 : 1;
    const oy = (v: number) => padTop + (1 - v / (oHi || 1)) * (height - padTop - padBottom);
    const overlaySegs = overlay && width > 0 ? runs(overlay.values, x, oy) : [];

    let bandPath = '';
    if (width > 0 && bandHi.length > 1) {
        const top: Array<[number, number]> = [];
        const bottom: Array<[number, number]> = [];
        points.forEach((p, i) => {
            if (typeof p.hi === 'number' && typeof p.lo === 'number') {
                top.push([x(i), y(p.hi)]);
                bottom.push([x(i), y(p.lo)]);
            }
        });
        bandPath = `${smooth(top)}L${bottom
            .reverse()
            .map(([a, b]) => `${a.toFixed(1)} ${b.toFixed(1)}`)
            .join('L')}Z`;
    }

    const colour = stroke[tone];
    const thresholdColour = threshold ? stroke[threshold.tone ?? 'bad'] : '';

    function pick(clientX: number) {
        const rect = svgRef.current?.getBoundingClientRect();
        if (!rect || points.length === 0) return;
        const i = Math.round(((clientX - rect.left) / Math.max(rect.width - endPad, 1)) * n);
        setHover(Math.max(0, Math.min(points.length - 1, i)));
    }

    function onKey(event: KeyboardEvent) {
        if (event.key === 'ArrowLeft' || event.key === 'ArrowRight') {
            event.preventDefault();
            const step = event.key === 'ArrowLeft' ? -1 : 1;
            setHover((h) => Math.max(0, Math.min(points.length - 1, (h ?? (last >= 0 ? last : 0)) + step)));
        } else if (event.key === 'Escape') {
            setHover(null);
        }
    }

    const hp = hover !== null ? points[hover] : null;
    const hv = hp?.v;
    const tipLeft = hover !== null ? x(hover) : 0;

    return (
        <div className={cn('relative min-w-0', className)}>
            <div ref={box} className="relative w-full" style={{ height }}>
                <svg
                    ref={svgRef}
                    width={width || '100%'}
                    height={height}
                    viewBox={width ? `0 0 ${width} ${height}` : undefined}
                    role="img"
                    aria-label={label}
                    tabIndex={0}
                    onPointerMove={(e: PointerEvent) => pick(e.clientX)}
                    onPointerLeave={() => setHover(null)}
                    onFocus={() => setHover(last >= 0 ? last : null)}
                    onBlur={() => setHover(null)}
                    onKeyDown={onKey}
                    className="block touch-pan-y overflow-visible rounded-sm outline-none focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-(--color-ring)"
                >
                    <defs>
                        <linearGradient id={gradientId} x1="0" y1="0" x2="0" y2="1">
                            <stop offset="0" stopColor={colour} stopOpacity={0.16} />
                            <stop offset="1" stopColor={colour} stopOpacity={0} />
                        </linearGradient>
                    </defs>
                    {grid &&
                        [1, 2, 3].map((k) => {
                            const gy = padTop + ((height - padTop - padBottom) * k) / 4;
                            return <line key={k} x1={0} x2={width} y1={gy} y2={gy} stroke="var(--color-line-muted)" />;
                        })}
                    {bandPath && (
                        <path
                            d={bandPath}
                            fill={colour}
                            opacity={0.1}
                            className={seen ? 'motion-safe:animate-fade-in' : 'opacity-0'}
                        />
                    )}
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
                        const area = `${line}L${seg[seg.length - 1][0].toFixed(1)} ${height}L${seg[0][0].toFixed(1)} ${height}Z`;
                        return (
                            <g key={k}>
                                <path
                                    d={area}
                                    fill={`url(#${gradientId})`}
                                    className={
                                        seen ? 'motion-safe:animate-[fade-in_600ms_var(--ease-out)_both]' : 'opacity-0'
                                    }
                                />
                                <path
                                    d={line}
                                    pathLength={1}
                                    fill="none"
                                    stroke={colour}
                                    strokeWidth={1.5}
                                    strokeLinecap="round"
                                    strokeLinejoin="round"
                                    className={seen ? 'ui-draw' : 'opacity-0'}
                                />
                            </g>
                        );
                    })}
                    {overlaySegs.map((seg, k) => (
                        <path
                            key={`o${k}`}
                            d={smooth(seg)}
                            pathLength={1}
                            fill="none"
                            stroke="var(--color-info-fg)"
                            strokeWidth={1.25}
                            strokeDasharray="0"
                            strokeOpacity={0.85}
                            className={seen ? 'ui-draw' : 'opacity-0'}
                        />
                    ))}
                    {dot && last >= 0 && width > 0 && hover === null && (
                        <g
                            className={
                                seen ? 'motion-safe:animate-[fade-in_200ms_var(--ease-out)_500ms_both]' : 'opacity-0'
                            }
                        >
                            <circle cx={x(last)} cy={y(values[last] as number)} r={4.5} fill="var(--color-panel)" />
                            <circle cx={x(last)} cy={y(values[last] as number)} r={2.5} fill={colour} />
                        </g>
                    )}
                    {hover !== null && width > 0 && (
                        <g aria-hidden="true">
                            <line x1={tipLeft} x2={tipLeft} y1={0} y2={height} stroke="var(--color-line-strong)" />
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
                    <div
                        aria-hidden="true"
                        className="pointer-events-none absolute bottom-full z-20 mb-1.5 -translate-x-1/2 rounded-md border border-line-strong bg-overlay px-2 py-1.5 text-[11.5px] leading-tight whitespace-nowrap text-fg shadow-popover motion-safe:animate-fade-in"
                        style={{ left: Math.min(Math.max(tipLeft, 48), Math.max(width - 48, 48)) }}
                    >
                        <span className="num font-medium">{typeof hv === 'number' ? format(hv) : 'no reading'}</span>
                        {typeof hp.hi === 'number' && <span className="num text-fg-muted"> · p95 {format(hp.hi)}</span>}
                        {overlay && typeof overlay.values[hover] === 'number' && (
                            <span className="num text-info-fg">
                                {' '}
                                · {overlay.label} {overlay.format(overlay.values[hover] as number)}
                            </span>
                        )}
                        {hp.t && (
                            <span className="mt-0.5 block font-mono text-[10.5px] text-fg-muted">
                                {readoutTime(hp.t)}
                            </span>
                        )}
                    </div>
                )}
            </div>
            {axis && (
                <div className="mt-1.5 flex justify-between font-mono text-[10.5px] text-fg-subtle">
                    {axis.map((a, i) => (
                        <span key={i}>{a}</span>
                    ))}
                </div>
            )}
        </div>
    );
}
