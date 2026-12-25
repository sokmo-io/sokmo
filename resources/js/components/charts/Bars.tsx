import { useRef, type ReactNode } from 'react';

import { cn } from '@/lib/cn';
import { formatNumber } from '@/lib/format';

import { Tooltip } from '../Tooltip';

import { niceTop } from './domain';
import { useMorph, type Frame, type Series } from './morph';
import { useScrub } from './Scrub';

export interface BarDatum {
    /** What the bar stands for (a day, a check), so that it is the same bar when the data changes. */
    id?: string | number;
    label: string;
    /** Segments bottom to top. */
    parts: Array<{
        value: number;
        tone: 'ok' | 'bad' | 'warn' | 'info' | 'neutral' | 'grey';
        name: string;
        display?: string;
    }>;
    /** A longer label for the readout (a date, a sha). */
    detail?: string;
    deploy?: string;
    fullHeight?: boolean;
}

const fill: Record<string, string> = {
    ok: 'var(--color-cell-ok)',
    bad: 'var(--color-cell-bad)',
    warn: 'var(--color-cell-warn)',
    info: 'var(--color-cell-info)',
    neutral: 'color-mix(in srgb, var(--color-accent-fg) 60%, var(--color-panel))',
    // What is no state and needs nobody, such as requests that were refused.
    grey: 'var(--color-cell-neutral)',
};

const total = (bar: BarDatum) => bar.parts.reduce((sum, part) => sum + part.value, 0);

const series: Series<BarDatum> = {
    key: (bar) => bar.id,
    blend: (from, to, k) => ({
        ...to,
        parts: to.parts.map((part, i) => {
            const before = from.parts[i]?.value ?? 0;
            return { ...part, value: before + (part.value - before) * k };
        }),
    }),
};

function sameBars(a: Frame<BarDatum>, b: Frame<BarDatum>): boolean {
    return (
        a.items.length === b.items.length &&
        a.scale[0] === b.scale[0] &&
        a.items.every(
            (bar, i) =>
                bar.id === b.items[i].id &&
                bar.parts.length === b.items[i].parts.length &&
                bar.parts.every((part, k) => part.value === b.items[i].parts[k].value),
        )
    );
}

export function Bars({
    data,
    label,
    height = 64,
    format = formatNumber,
    axis,
    className,
    gap = 3,
    barMax,
    range = '',
    scale,
}: {
    data: BarDatum[];
    label: string;
    height?: number;
    format?: (value: number) => string;
    axis?: ReactNode[];
    className?: string;
    gap?: number;
    /** The widest a bar may get, in px (few bars stay slim). */
    barMax?: number;
    /** The range on show. The scale fits the data again when it changes. */
    range?: string;
    /** Names the top of the scale with its unit, such as "25 a day". */
    scale?: (top: number) => string;
}) {
    const { hover, setHover, controls } = useScrub(data.length, label, (i) => {
        const d = data[i];
        return [d.detail ?? d.label, ...d.parts.map((p) => p.name + ' ' + (p.display ?? format(p.value))), d.deploy]
            .filter(Boolean)
            .join(', ');
    });
    const held = useRef<{ range: string; top: number } | null>(null);
    const top = niceTop(
        Math.max(0, ...data.map((bar) => (bar.fullHeight ? 0 : total(bar)))),
        held.current?.range === range ? held.current.top : null,
    );
    held.current = { range, top };
    const { frame, place, moving } = useMorph(
        { items: data, start: 0, end: data.length, scale: [top] },
        series,
        sameBars,
    );
    const slots = Math.max(frame.end - frame.start, 1);
    const max = frame.scale[0];

    const hd = hover !== null ? data[hover] : null;

    return (
        <div className={cn('relative min-w-0', className)}>
            {scale && (
                <p aria-hidden="true" className="border-b border-line nums pb-0.5 text-[11px] leading-4 text-fg-muted">
                    {scale(top)}
                </p>
            )}
            <div
                {...controls}
                onPointerMove={(event) => {
                    const rect = event.currentTarget.getBoundingClientRect();
                    const index = Math.floor(
                        ((event.clientX - rect.left + gap / 2) * data.length) / (rect.width + gap),
                    );
                    setHover(Math.max(0, Math.min(index, data.length - 1)));
                }}
                className="relative flex touch-pan-y items-end rounded-sm"
                style={{
                    height,
                    gap,
                    maxWidth: barMax && (barMax + gap) * slots - gap,
                    overflowX: moving ? 'clip' : undefined,
                }}
            >
                {frame.items.map((d, i) => {
                    const sum = total(d);
                    const hovered = hover !== null && place(hover) === i;
                    return (
                        <div
                            key={d.id ?? i}
                            style={{
                                flex: `0 0 calc((100% + ${gap}px) / ${slots} - ${gap}px)`,
                                // The first bars slide out on the left while the chart moves.
                                marginLeft:
                                    i === 0 && frame.start > 0
                                        ? `calc((100% + ${gap}px) * ${-frame.start / slots})`
                                        : undefined,
                            }}
                            className={cn(
                                'relative flex h-full min-w-0 flex-col-reverse justify-start',
                                hovered && 'brightness-125',
                            )}
                        >
                            {d.deploy && (
                                <i className="absolute -top-2 left-1/2 h-1.5 w-0.5 -translate-x-1/2 bg-fg-muted" />
                            )}
                            {hovered && (
                                <i className="pointer-events-none absolute inset-y-0 left-1/2 z-10 w-px bg-fg ring-1 ring-panel/60" />
                            )}
                            {d.fullHeight ? (
                                <span className="block h-full rounded-[2px] bg-cell-bad" />
                            ) : sum === 0 ? (
                                <span className="block h-[2px] rounded-[1px] bg-line" />
                            ) : (
                                <span
                                    className="flex flex-col-reverse gap-px overflow-hidden rounded-[2px]"
                                    style={{ height: `${Math.max(6, (sum / max) * 100)}%` }}
                                >
                                    {d.parts.map((p, k) =>
                                        p.value > 0 ? (
                                            <span
                                                key={k}
                                                className="block w-full"
                                                style={{
                                                    flex: `${p.value} 0 0`,
                                                    background: fill[p.tone],
                                                    minHeight: 2,
                                                }}
                                            />
                                        ) : null,
                                    )}
                                </span>
                            )}
                        </div>
                    );
                })}
                {hd && hover !== null && (
                    <Tooltip
                        delay={0}
                        className="pointer-events-none absolute bottom-full z-20 mb-1.5 -translate-x-1/2 rounded-md border border-line-strong bg-overlay px-2 py-1.5 text-[11.5px] leading-tight w-max max-w-[min(100%,184px)] nums text-fg shadow-popover"
                        style={{
                            left: `clamp(min(50%, 92px), ${((hover + 0.5) / data.length) * 100}%, calc(100% - 92px))`,
                        }}
                    >
                        <span className="font-medium">{hd.detail ?? hd.label}</span>
                        {hd.deploy && <span className="block font-mono">{hd.deploy}</span>}
                        {hd.parts.map((p) => (
                            <span
                                key={p.name}
                                className="mt-0.5 flex items-center gap-1.5 nums text-[11px] text-fg-muted"
                            >
                                <i className="size-2 rounded-[2px]" style={{ background: fill[p.tone] }} />
                                {p.name}{' '}
                                <b className="ml-auto pl-2 font-medium text-fg">{p.display ?? format(p.value)}</b>
                            </span>
                        ))}
                    </Tooltip>
                )}
            </div>
            {axis && (
                <div className="nums mt-1.5 flex justify-between text-[11px] text-fg-muted">
                    {axis.map((a, i) => (
                        <span key={i}>{a}</span>
                    ))}
                </div>
            )}
        </div>
    );
}
