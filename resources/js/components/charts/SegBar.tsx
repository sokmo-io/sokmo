import { useRef } from 'react';

import { cn } from '@/lib/cn';
import { formatNumber } from '@/lib/format';

import { useSeen } from './hooks';

/*
 * A distribution as one segmented bar (healthy, slow, deploying, down…),
 * with a legend of counts under it. Segments are cell colours; deploying
 * keeps its moving stripes. Zero segments are left out of the bar but kept
 * in the legend when `keepZero` is set.
 */

export interface Segment {
    key: string;
    label: string;
    value: number;
    /** A CSS colour or a class for the swatch and segment. */
    tone: 'ok' | 'warn' | 'bad' | 'info' | 'off' | 'brand' | 'neutral';
}

const bg: Record<Segment['tone'], string> = {
    ok: 'bg-cell-ok',
    warn: 'bg-cell-warn',
    bad: 'bg-cell-bad',
    info: 'ui-stripes',
    off: 'bg-cell-off',
    brand: 'bg-accent-fg',
    neutral: 'bg-fg-2',
};

export function SegBar({
    segments,
    label,
    total,
    height = 6,
    legend = true,
    keepZero = false,
    className,
}: {
    segments: Segment[];
    label: string;
    /** The bar's full width in units; defaults to the sum. */
    total?: number;
    height?: number;
    legend?: boolean;
    keepZero?: boolean;
    className?: string;
}) {
    const ref = useRef<HTMLDivElement>(null);
    const seen = useSeen(ref);
    const sum = segments.reduce((s, x) => s + x.value, 0);
    const whole = Math.max(total ?? sum, 1);
    return (
        <div className={cn('flex min-w-0 flex-col gap-2.5', className)}>
            <div
                ref={ref}
                role="img"
                aria-label={`${label}: ${segments
                    .filter((s) => s.value > 0)
                    .map((s) => `${formatNumber(s.value)} ${s.label.toLowerCase()}`)
                    .join(', ')}`}
                className={cn(
                    'flex w-full gap-px overflow-hidden rounded-full bg-line',
                    seen ? 'ui-reveal-x' : 'opacity-0',
                )}
                style={{ height }}
            >
                {segments
                    .filter((s) => s.value > 0)
                    .map((s) => (
                        <i
                            key={s.key}
                            className={cn('block h-full', bg[s.tone])}
                            style={{ width: `${(s.value / whole) * 100}%` }}
                        />
                    ))}
            </div>
            {legend && (
                <div className="flex flex-wrap gap-x-4 gap-y-1.5 text-[12px] text-fg-muted" aria-hidden="true">
                    {segments
                        .filter((s) => keepZero || s.value > 0)
                        .map((s) => (
                            <span key={s.key} className="inline-flex items-center gap-1.5">
                                <i className={cn('size-[9px] rounded-[2px]', bg[s.tone])} />
                                {s.label}
                                <b className="num font-medium text-fg">{formatNumber(s.value)}</b>
                            </span>
                        ))}
                </div>
            )}
        </div>
    );
}
