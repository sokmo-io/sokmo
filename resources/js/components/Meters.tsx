import { useId, type ReactNode } from 'react';

import { cn } from '@/lib/cn';
import type { Tone } from '@/lib/status';

/** Green below 70 %, amber to 90 %, red above. */
export function meterTone(percent: number | null | undefined): Tone {
    if (percent === null || percent === undefined) {
        return 'neutral';
    }
    return percent >= 90 ? 'bad' : percent >= 70 ? 'warn' : 'ok';
}

const fill: Record<Tone, string> = {
    ok: 'bg-success-emphasis',
    warn: 'bg-attention-emphasis',
    bad: 'bg-danger-emphasis',
    done: 'bg-done-emphasis',
    neutral: 'bg-fg-subtle',
    info: 'bg-accent',
};

const stroke: Record<Tone, string> = {
    ok: 'var(--color-success-emphasis)',
    warn: 'var(--color-attention-emphasis)',
    bad: 'var(--color-danger-emphasis)',
    done: 'var(--color-done-emphasis)',
    neutral: 'var(--color-fg-subtle)',
    info: 'var(--color-accent)',
};

function clamp(percent: number): number {
    return Math.max(0, Math.min(100, percent));
}

/** "1.2 GB", "512 MB". */
export function formatBytes(bytes: number | null | undefined): string {
    if (bytes === null || bytes === undefined) {
        return '?';
    }
    const units = ['B', 'KB', 'MB', 'GB', 'TB'];
    let value = bytes;
    let unit = 0;
    while (value >= 1024 && unit < units.length - 1) {
        value /= 1024;
        unit += 1;
    }
    return `${value >= 10 || unit === 0 ? Math.round(value) : value.toFixed(1)} ${units[unit]}`;
}

/** "3 d 4 h", "5 h 12 min". */
export function formatUptime(seconds: number | null | undefined): string {
    if (seconds === null || seconds === undefined) {
        return '?';
    }
    const days = Math.floor(seconds / 86400);
    const hours = Math.floor((seconds % 86400) / 3600);
    const minutes = Math.floor((seconds % 3600) / 60);
    if (days > 0) {
        return `${days} d ${hours} h`;
    }
    return hours > 0 ? `${hours} h ${minutes} min` : `${minutes} min`;
}

interface MiniMeterProps {
    label: string;
    percent: number | null | undefined;
    className?: string;
}

/** A short labelled bar: "CPU ▮▮▮▯ 23%". */
export function MiniMeter({ label, percent, className }: MiniMeterProps) {
    if (percent === null || percent === undefined) {
        return null;
    }
    const value = Math.round(percent);
    const tone = meterTone(value);
    return (
        <div className={cn('flex min-w-0 items-center gap-2 text-xs text-fg-muted', className)}>
            <span className="w-8 shrink-0">{label}</span>
            <span
                role="meter"
                aria-label={`${label} ${value}% used`}
                aria-valuenow={value}
                aria-valuemin={0}
                aria-valuemax={100}
                className="h-1.5 min-w-6 flex-1 overflow-hidden rounded-full bg-line-muted"
            >
                <span className={cn('block h-full rounded-full', fill[tone])} style={{ width: `${clamp(value)}%` }} />
            </span>
            <span
                className={cn(
                    'nums w-9 shrink-0 text-right',
                    tone === 'bad' && 'font-medium text-danger-fg',
                    tone === 'warn' && 'text-attention-fg',
                )}
            >
                {value}%
            </span>
        </div>
    );
}

interface SparklineProps {
    /** Oldest first; null where nothing was measured. */
    values: Array<number | null | undefined>;
    /** The top of the scale; percentages use 100. */
    max?: number;
    tone?: Tone;
    label: string;
    className?: string;
}

/** A tiny line over time, drawn with SVG; gaps where a value is missing. */
export function Sparkline({ values, max, tone = 'ok', label, className }: SparklineProps) {
    const id = useId();
    const width = 160;
    const height = 36;
    const numbers = values.filter((v): v is number => typeof v === 'number');
    if (numbers.length < 2) {
        return <p className={cn('text-xs text-fg-muted', className)}>Not enough history for a 24 h line yet.</p>;
    }
    const top = max ?? Math.max(1, ...numbers) * 1.15;
    const step = width / Math.max(1, values.length - 1);
    const segments: string[][] = [];
    let current: string[] = [];
    values.forEach((value, index) => {
        if (typeof value !== 'number') {
            if (current.length) segments.push(current);
            current = [];
            return;
        }
        const x = (index * step).toFixed(1);
        const y = (height - 2 - (Math.min(value, top) / top) * (height - 4)).toFixed(1);
        current.push(`${x},${y}`);
    });
    if (current.length) segments.push(current);
    const colour = stroke[tone];

    return (
        <svg
            viewBox={`0 0 ${width} ${height}`}
            preserveAspectRatio="none"
            role="img"
            aria-labelledby={id}
            className={cn('block h-9 w-full shrink-0', className)}
            style={{ color: colour }}
        >
            <title id={id}>{label}</title>
            {segments.map((points, index) =>
                points.length === 1 ? (
                    <circle
                        key={index}
                        cx={points[0].split(',')[0]}
                        cy={points[0].split(',')[1]}
                        r="1.6"
                        fill="currentColor"
                    />
                ) : (
                    <g key={index}>
                        <polygon
                            points={`${points[0].split(',')[0]},${height} ${points.join(' ')} ${points[points.length - 1].split(',')[0]},${height}`}
                            fill="currentColor"
                            opacity="0.12"
                        />
                        <polyline
                            points={points.join(' ')}
                            fill="none"
                            stroke="currentColor"
                            strokeWidth="1.5"
                            strokeLinejoin="round"
                            strokeLinecap="round"
                            vectorEffect="non-scaling-stroke"
                        />
                    </g>
                ),
            )}
        </svg>
    );
}

interface GaugeProps {
    label: string;
    percent: number | null | undefined;
    detail?: ReactNode;
    children?: ReactNode;
    /** Text when there is no value, e.g. "No swap". */
    empty?: string;
}

/** A box with a percentage, a bar, a detail line and (as children) a sparkline. */
export function Gauge({ label, percent, detail, children, empty = 'Not measured' }: GaugeProps) {
    const has = percent !== null && percent !== undefined;
    const value = has ? Math.round(percent) : 0;
    const tone = meterTone(has ? value : null);
    return (
        <div className="flex min-w-0 flex-col gap-2 rounded-md border border-line bg-canvas p-4">
            <div className="flex items-baseline justify-between gap-2">
                <span className="text-[13px] font-medium text-fg-muted">{label}</span>
                <span
                    className={cn(
                        'nums text-xl leading-none font-semibold',
                        tone === 'bad' && 'text-danger-fg',
                        tone === 'warn' && 'text-attention-fg',
                        !has && 'text-sm font-normal text-fg-muted',
                    )}
                >
                    {has ? `${value}%` : empty}
                </span>
            </div>
            <span
                role={has ? 'meter' : undefined}
                aria-label={has ? `${label} ${value}% used` : undefined}
                aria-valuenow={has ? value : undefined}
                aria-valuemin={has ? 0 : undefined}
                aria-valuemax={has ? 100 : undefined}
                className="h-1.5 overflow-hidden rounded-full bg-line-muted"
            >
                {has && <span className={cn('block h-full', fill[tone])} style={{ width: `${clamp(value)}%` }} />}
            </span>
            {detail && <p className="text-xs leading-snug text-fg-muted [overflow-wrap:anywhere]">{detail}</p>}
            {children}
        </div>
    );
}
