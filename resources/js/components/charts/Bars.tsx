import { useRef, useState, type KeyboardEvent } from 'react';

import { cn } from '@/lib/cn';

import { useSeen } from './hooks';

/*
 * Vertical bars, optionally stacked: a muted base (succeeded, ok) with a
 * red cap (failed) on top. They grow up once when first seen. Hover or the
 * arrow keys show one bar's numbers.
 */

export interface BarDatum {
    label: string;
    /** Segments bottom to top. */
    parts: Array<{ value: number; tone: 'ok' | 'bad' | 'warn' | 'info' | 'neutral'; name: string }>;
    /** A longer label for the readout (a date, a sha). */
    detail?: string;
}

const fill: Record<string, string> = {
    ok: 'var(--color-cell-ok)',
    bad: 'var(--color-cell-bad)',
    warn: 'var(--color-cell-warn)',
    info: 'var(--color-cell-info)',
    neutral: 'var(--color-fg-muted)',
};

export function Bars({
    data,
    label,
    height = 64,
    format = (v: number) => String(v),
    axis,
    className,
    gap = 3,
    barMax,
}: {
    data: BarDatum[];
    label: string;
    height?: number;
    format?: (value: number) => string;
    axis?: [string, string] | [string, string, string];
    className?: string;
    gap?: number;
    /** The widest a bar may get, in px (few bars stay slim). */
    barMax?: number;
}) {
    const ref = useRef<HTMLDivElement>(null);
    const seen = useSeen(ref);
    const [hover, setHover] = useState<number | null>(null);
    const max = Math.max(1, ...data.map((d) => d.parts.reduce((sum, p) => sum + p.value, 0)));

    function onKey(event: KeyboardEvent) {
        if (event.key === 'ArrowLeft' || event.key === 'ArrowRight') {
            event.preventDefault();
            const step = event.key === 'ArrowLeft' ? -1 : 1;
            setHover((h) => Math.max(0, Math.min(data.length - 1, (h ?? data.length - 1) + step)));
        } else if (event.key === 'Escape') {
            setHover(null);
        }
    }

    const hd = hover !== null ? data[hover] : null;

    return (
        <div className={cn('relative min-w-0', className)}>
            <div
                ref={ref}
                role="img"
                aria-label={label}
                tabIndex={0}
                onKeyDown={onKey}
                onFocus={() => setHover(data.length - 1)}
                onBlur={() => setHover(null)}
                onPointerLeave={() => setHover(null)}
                className="relative flex items-end rounded-sm outline-none focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-(--color-ring)"
                style={{ height, gap }}
            >
                {data.map((d, i) => {
                    const total = d.parts.reduce((sum, p) => sum + p.value, 0);
                    return (
                        <div
                            key={i}
                            onPointerEnter={() => setHover(i)}
                            style={barMax ? { maxWidth: barMax } : undefined}
                            className={cn(
                                'flex h-full min-w-0 flex-1 flex-col-reverse justify-start transition-[filter] duration-[120ms]',
                                hover === i && 'brightness-125',
                            )}
                        >
                            {total === 0 ? (
                                <span className="block h-[2px] rounded-[1px] bg-line" />
                            ) : (
                                <span
                                    className={cn(
                                        'flex flex-col-reverse overflow-hidden rounded-[2px]',
                                        seen ? 'ui-grow-y' : 'scale-y-0',
                                    )}
                                    style={{
                                        height: `${Math.max(6, (total / max) * 100)}%`,
                                        transformOrigin: 'bottom',
                                        animationDelay: `${Math.min(i, 30) * 8}ms`,
                                    }}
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
                    <div
                        aria-hidden="true"
                        className="pointer-events-none absolute bottom-full z-20 mb-1.5 -translate-x-1/2 rounded-md border border-line-strong bg-overlay px-2 py-1.5 text-[11.5px] leading-tight whitespace-nowrap text-fg shadow-popover motion-safe:animate-fade-in"
                        style={{ left: `clamp(56px, ${((hover + 0.5) / data.length) * 100}%, calc(100% - 56px))` }}
                    >
                        <span className="font-medium">{hd.detail ?? hd.label}</span>
                        {hd.parts.map((p) => (
                            <span
                                key={p.name}
                                className="mt-0.5 flex items-center gap-1.5 font-mono text-[10.5px] text-fg-muted"
                            >
                                <i className="size-2 rounded-[2px]" style={{ background: fill[p.tone] }} />
                                {p.name} <b className="ml-auto pl-2 font-medium text-fg">{format(p.value)}</b>
                            </span>
                        ))}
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
