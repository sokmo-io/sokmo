import { Tip } from '@/components/Tip';
import { Link } from '@inertiajs/react';
import { cn } from '@/lib/cn';
import { formatPercent, UNKNOWN } from '@/lib/format';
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

function usage(label: string, percent: number | null | undefined) {
    const resource = label === 'MEM' ? 'Memory' : label === 'DISK' ? 'Disk space' : label;
    return typeof percent === 'number'
        ? `${resource} usage: ${formatPercent(percent)}`
        : `${resource} usage not measured`;
}

/** The bar alone. A missing value is a hatched track. */
export function MeterBar({
    label,
    percent,
    tone,
    lively = false,
    className,
}: {
    label: string;
    percent: number | null | undefined;
    /** The bar is part of a picture: green while there is room. */
    lively?: boolean;
    /** When something other than the level decides the colour, such as how fast it fills. */
    tone?: ReturnType<typeof meterTone>;
    className?: string;
}) {
    const has = typeof percent === 'number';
    const value = has ? Math.round(percent) : 0;
    const level = tone ?? meterTone(value);
    return (
        <span
            role={has ? 'meter' : undefined}
            aria-label={has ? `${label} ${formatPercent(percent)} used` : `${label} not measured`}
            aria-valuenow={has ? value : undefined}
            aria-valuemin={has ? 0 : undefined}
            aria-valuemax={has ? 100 : undefined}
            className={cn(
                'block h-1 overflow-hidden rounded-[2px]',
                has ? 'bg-line' : 'bg-[repeating-linear-gradient(-45deg,var(--color-line)_0_2px,transparent_2px_5px)]',
                className,
            )}
        >
            {has && (
                <i
                    className={cn(
                        'ui-meter block h-full rounded-[inherit]',
                        lively && level === 'ok' ? 'bg-cell-ok' : fill[level],
                    )}
                    style={{ ['--v' as string]: `${clamp(value)}%` }}
                />
            )}
        </span>
    );
}

interface MiniMeterProps {
    href?: string;
    label: string;
    /** A 14 px icon before the label (cpu, memory, disk). */
    icon?: IconName;
    percent: number | null | undefined;
    /** The amount behind the figure: "1.4 / 1.9 GB", "2 vCPU". */
    amount?: string;
    className?: string;
}

/**
 * A level as one mono line (direction E): a short label, a 4px bar, the
 * amount and the figure. Ink until it wants a look (amber from 80 %, red from 90 %). A
 * missing value is a hatched track and a dash, never an empty bar that
 * reads as zero.
 */
export function MiniMeter({ href, label, icon, percent, amount, className }: MiniMeterProps) {
    const has = typeof percent === 'number';
    const value = has ? Math.round(percent) : 0;
    const tone = meterTone(has ? value : null);
    const row = (
        <div
            className={cn(
                'grid items-center gap-2.5 font-mono text-[10.5px] text-fg-muted',
                icon ? 'grid-cols-[52px_minmax(0,1fr)_auto_30px]' : 'grid-cols-[34px_minmax(0,1fr)_auto_30px]',
                // In a narrow card the bar gets a line of its own.
                '@max-[17rem]:grid-cols-[minmax(0,1fr)_auto_30px] @max-[17rem]:gap-y-1',
                className,
            )}
        >
            <span aria-hidden="true" className="flex items-center gap-1.5">
                {icon && <Icon name={icon} size={14} className="text-fg-2" />}
                {label}
            </span>
            <MeterBar label={label} percent={percent} className="@max-[17rem]:order-last @max-[17rem]:col-span-full" />
            <span className="w-[96px] text-right whitespace-nowrap text-fg-subtle">{has && amount}</span>
            <span
                aria-hidden="true"
                className={cn('text-right', has ? (figure[tone] ?? 'text-fg-2') : 'text-fg-subtle')}
            >
                {has ? formatPercent(percent) : UNKNOWN}
            </span>
        </div>
    );
    return (
        <Tip text={usage(label, percent)}>
            {href ? (
                <Link
                    href={href}
                    // Too low for a finger: a tap goes to the card, which opens the same page.
                    className="relative z-10 max-lg:pointer-events-none max-lg:min-h-0! pointer-coarse:pointer-events-none pointer-coarse:min-h-0!"
                >
                    {row}
                </Link>
            ) : (
                row
            )}
        </Tip>
    );
}
