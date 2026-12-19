import type { ReactNode } from 'react';

import { cn } from '@/lib/cn';

import { Icon, type IconSource } from './Icon';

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
    decimals = 0,
    unit,
    foot,
    alarm = false,
    mono = false,
    className,
}: {
    label: string;
    tone?: KpiTone;
    /** A 14 px line icon in front of the label, in the tone's colour. */
    icon?: IconSource;
    /** A number counts up; text (a sha) is shown as is. */
    value: number | string;
    decimals?: number;
    unit?: ReactNode;
    foot?: ReactNode;
    /** Red outline and figure: this number is the problem. */
    alarm?: boolean;
    /** Set a text value (a sha) in mono; other text is in the interface face. */
    mono?: boolean;
    className?: string;
}) {
    return (
        <div
            className={cn(
                'ui-lift min-w-0 rounded-lg border bg-panel px-3.5 pt-[13px] pb-3',
                alarm
                    ? 'border-danger-line bg-[linear-gradient(180deg,var(--color-danger-muted),transparent_70%)]'
                    : 'border-line hover:border-line-strong hover:bg-subtle',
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
            <p className="mt-3 flex items-baseline gap-1.5 whitespace-nowrap">
                {typeof value === 'number' ? (
                    <CountUp
                        value={value}
                        decimals={decimals}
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
                        {value}
                    </span>
                )}
                {unit && <small className="num text-[11.5px] text-fg-subtle">{unit}</small>}
            </p>
            {foot && <p className="num mt-[7px] truncate text-[11px] text-fg-muted">{foot}</p>}
        </div>
    );
}
