import type { ReactNode } from 'react';

import { cn } from '@/lib/cn';
import { formatCompact, formatNumber, latencyFigure } from '@/lib/format';

import { Icon, type IconSource } from './Icon';
import { Unknown } from './Unknown';

import { CountUp } from './charts';

export type KpiTone = 'ok' | 'warn' | 'bad' | 'info' | 'neutral' | 'brand';

// The label icon takes the tone's colour; neutral stays readable ink, never the muted grey.
const ink: Record<KpiTone, string> = {
    ok: 'text-success-fg',
    warn: 'text-attention-fg',
    bad: 'text-danger-fg',
    info: 'text-info-fg',
    neutral: 'text-fg-2',
    brand: 'text-accent-fg',
};

const dot: Record<KpiTone, string> = {
    ok: 'bg-success-fg',
    warn: 'bg-attention-fg',
    bad: 'bg-danger-fg',
    info: 'bg-info-fg',
    neutral: 'bg-fg-muted',
    brand: 'bg-accent-fg',
};

/** The figure of a response time tile; the title keeps the milliseconds. */
export function latencyTile(ms: number | null) {
    return ms === null ? { value: null } : { ...latencyFigure(ms), exact: `${formatNumber(ms)}\u00a0ms` };
}

/**
 * A KPI tile (direction E): a tiny mono label with a status icon (or a
 * dot when it has none), one figure
 * that counts up once, a unit, and a mono foot line. A `bad` tile gets a
 * red outline and wash so the one broken number reads first.
 */
export function Kpi({
    label,
    tone = 'neutral',
    icon,
    value,
    format = formatCompact,
    exact,
    unit,
    foot,
    alarm = false,
    mono = false,
    className,
}: {
    label: ReactNode;
    tone?: KpiTone;
    /** A 14 px line icon in front of the label, in the tone's colour. */
    icon?: IconSource;
    /** A number counts up; anything else (a sha, a time) is shown as is; null is unknown. */
    value: number | ReactNode;
    /** How a number is written: at most three significant digits. */
    format?: (value: number) => string;
    /** The exact value, for the title. A shortened count supplies its own. */
    exact?: string;
    unit?: ReactNode;
    foot?: ReactNode;
    /** Red outline and figure: this number is the problem. */
    alarm?: boolean;
    /** Set a text value (a sha) in mono; other text is in the interface face. */
    mono?: boolean;
    className?: string;
}) {
    const shortened = typeof value === 'number' && format === formatCompact && value >= 1000;
    return (
        <div
            className={cn(
                'ui-lift min-w-0 px-3.5 pt-[13px] pb-3 max-sm:px-3 max-sm:pt-2.5 max-sm:pb-2.5',
                alarm
                    ? 'rounded-lg border border-danger-line bg-danger-muted'
                    : 'card-face hover:border-line-strong hover:[--card-tint:var(--color-subtle)]',
                className,
            )}
        >
            <p className="lbl flex items-center gap-[7px]">
                {icon ? (
                    <Icon name={icon} size={14} className={ink[tone]} />
                ) : (
                    <i aria-hidden="true" className={cn('size-1.5 shrink-0 rounded-full', dot[tone])} />
                )}
                <span className="truncate">{label}</span>
            </p>
            <p
                title={exact ?? (shortened ? formatNumber(value) : undefined)}
                className="mt-3 flex items-baseline gap-1.5 whitespace-nowrap max-sm:mt-1.5"
            >
                {typeof value === 'number' ? (
                    <CountUp
                        value={value}
                        format={format}
                        className={cn(
                            'num text-[23px] leading-7 font-medium tracking-[-0.03em] max-sm:text-[21px]',
                            alarm ? 'text-danger-fg' : 'text-fg',
                        )}
                    />
                ) : (
                    <span
                        className={cn(
                            'truncate text-[23px] leading-7 font-medium tracking-[-0.03em] max-sm:text-[20px]',
                            mono && 'num',
                            alarm ? 'text-danger-fg' : 'text-fg',
                        )}
                    >
                        {value ?? <Unknown />}
                    </span>
                )}
                {unit && <small className="num text-[11.5px] text-fg-subtle">{unit}</small>}
            </p>
            {foot && (
                <p
                    title={typeof foot === 'string' ? foot : undefined}
                    className="num mt-[7px] text-[11px] text-fg-muted max-sm:mt-1 lg:not-pointer-coarse:truncate [&_time]:whitespace-normal"
                >
                    {foot}
                </p>
            )}
        </div>
    );
}
