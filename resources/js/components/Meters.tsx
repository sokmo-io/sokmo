import { Tip } from '@/components/Tip';
import { Link } from '@inertiajs/react';
import { cn } from '@/lib/cn';
import type { IconName, Tone } from '@/lib/status';

import { Icon } from './Icon';

/** Quiet ink below 80 %, amber (wants a look) from 80 %, red from 90 %. */
export function meterTone(percent: number | null | undefined): 'ok' | 'warn' | 'bad' | 'neutral' {
    if (percent === null || percent === undefined) {
        return 'neutral';
    }
    return percent >= 90 ? 'bad' : percent >= 80 ? 'warn' : 'ok';
}

// Healthy levels stay quiet (ink); only a level that wants a look takes colour.
const fill: Record<Tone, string> = {
    ok: 'bg-fg-2',
    warn: 'bg-attention-fg',
    bad: 'bg-danger-fg',
    done: 'bg-done-fg',
    neutral: 'bg-fg-2',
    info: 'bg-info-fg',
};

const figure: Partial<Record<Tone, string>> = {
    warn: 'text-attention-fg',
    bad: 'text-danger-fg',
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

function usage(label: string, value: number | null) {
    const resource = label === 'MEM' ? 'Memory' : label === 'DISK' ? 'Disk space' : label;
    return value === null ? `${resource} usage not measured` : `${resource} usage: ${value}%`;
}

interface MiniMeterProps {
    href?: string;
    label: string;
    /** A 14 px icon before the label (cpu, memory, disk). */
    icon?: IconName;
    percent: number | null | undefined;
    className?: string;
}

/**
 * A level as one mono line (direction E): a short label, a 4px bar and the
 * figure. Ink until it wants a look (amber from 80 %, red from 90 %). A
 * missing value is a hatched track and a dash, never an empty bar that
 * reads as zero.
 */
export function MiniMeter({ href, label, icon, percent, className }: MiniMeterProps) {
    const has = typeof percent === 'number';
    const value = has ? Math.round(percent) : 0;
    const tone = meterTone(has ? value : null);
    const row = (
        <div
            className={cn(
                'grid items-center gap-2.5 font-mono text-[10.5px] text-fg-muted',
                icon ? 'grid-cols-[52px_minmax(0,1fr)_38px]' : 'grid-cols-[34px_minmax(0,1fr)_38px]',
                className,
            )}
        >
            <span aria-hidden="true" className="flex items-center gap-1.5">
                {icon && <Icon name={icon} size={14} className="text-fg-2" />}
                {label}
            </span>
            <span
                role={has ? 'meter' : undefined}
                aria-label={has ? `${label} ${value}% used` : `${label} not measured`}
                aria-valuenow={has ? value : undefined}
                aria-valuemin={has ? 0 : undefined}
                aria-valuemax={has ? 100 : undefined}
                className={cn(
                    'h-1 overflow-hidden rounded-[2px]',
                    has
                        ? 'bg-line'
                        : 'bg-[repeating-linear-gradient(-45deg,var(--color-line)_0_2px,transparent_2px_5px)]',
                )}
            >
                {has && (
                    <i
                        className={cn('ui-meter block h-full rounded-[2px]', fill[tone])}
                        style={{ ['--v' as string]: `${clamp(value)}%` }}
                    />
                )}
            </span>
            <span
                aria-hidden="true"
                className={cn('text-right', has ? (figure[tone] ?? 'text-fg-2') : 'text-fg-subtle')}
            >
                {has ? `${value}%` : '—'}
            </span>
        </div>
    );
    return (
        <Tip text={usage(label, has ? value : null)}>
            {href ? (
                <Link href={href} className="tap-compact relative z-10">
                    {row}
                </Link>
            ) : (
                row
            )}
        </Tip>
    );
}

interface MeterFigureProps {
    label: string;
    percent: number | null | undefined;
    className?: string;
}

/**
 * A level as a figure first: a tiny mono label, the percentage in mono and
 * a 3px bar under it filled to the level. Ink until it wants a look (80 %
 * amber, 90 % red, with the word "high" for screen readers so it reads
 * without colour). A missing value says so instead of drawing an empty bar.
 */
export function MeterFigure({ label, percent, className }: MeterFigureProps) {
    const has = percent !== null && percent !== undefined;
    const value = has ? Math.round(percent) : 0;
    const tone = meterTone(has ? value : null);
    return (
        <Tip text={usage(label, has ? value : null)}>
            <div className={cn('flex min-w-0 flex-col gap-1.5', className)}>
                <span className="flex items-baseline justify-between gap-2">
                    <span className="lbl">{label}</span>
                    {has ? (
                        <span className={cn('num text-[12.5px] font-medium text-fg', figure[tone])}>
                            {value}%{tone === 'bad' && <span className="sr-only">, high</span>}
                        </span>
                    ) : (
                        <span className="font-mono text-[11px] text-fg-subtle">n/a</span>
                    )}
                </span>
                <span
                    role={has ? 'meter' : undefined}
                    aria-label={has ? `${label} ${value}% used` : `${label} not measured`}
                    aria-valuenow={has ? value : undefined}
                    aria-valuemin={has ? 0 : undefined}
                    aria-valuemax={has ? 100 : undefined}
                    className={cn(
                        'block h-[3px] overflow-hidden rounded-full',
                        has
                            ? 'bg-line'
                            : 'bg-[repeating-linear-gradient(-45deg,var(--color-line)_0_2px,transparent_2px_5px)]',
                    )}
                >
                    {has && (
                        <span
                            className={cn('ui-meter block h-full rounded-full', fill[tone])}
                            style={{ ['--v' as string]: `${clamp(value)}%` }}
                        />
                    )}
                </span>
            </div>
        </Tip>
    );
}
