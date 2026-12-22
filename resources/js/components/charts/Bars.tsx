import { cn } from '@/lib/cn';
import { formatNumber } from '@/lib/format';

import { Tooltip } from '../Tooltip';

import { useScrub } from './Scrub';

export interface BarDatum {
    label: string;
    /** Segments bottom to top. */
    parts: Array<{ value: number; tone: 'ok' | 'bad' | 'warn' | 'info' | 'neutral'; name: string; display?: string }>;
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
    neutral: 'var(--color-fg-muted)',
};

export function Bars({
    data,
    label,
    height = 64,
    format = formatNumber,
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
    const { hover, setHover, controls } = useScrub(data.length, label, (i) => {
        const d = data[i];
        return [d.detail ?? d.label, ...d.parts.map((p) => p.name + ' ' + (p.display ?? format(p.value))), d.deploy]
            .filter(Boolean)
            .join(', ');
    });
    const max = Math.max(1, ...data.map((d) => (d.fullHeight ? 0 : d.parts.reduce((sum, p) => sum + p.value, 0))));

    const hd = hover !== null ? data[hover] : null;

    return (
        <div className={cn('relative min-w-0', className)}>
            <div
                {...controls}
                onPointerMove={(event) => {
                    const rect = event.currentTarget.getBoundingClientRect();
                    const index = Math.floor(
                        ((event.clientX - rect.left + gap / 2) * data.length) / (rect.width + gap),
                    );
                    setHover(Math.max(0, Math.min(index, data.length - 1)));
                }}
                className="relative flex touch-pan-y items-end rounded-sm outline-none focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-(--color-ring)"
                style={{ height, gap, maxWidth: barMax && (barMax + gap) * data.length - gap }}
            >
                {data.map((d, i) => {
                    const total = d.parts.reduce((sum, p) => sum + p.value, 0);
                    return (
                        <div
                            key={i}
                            style={barMax ? { maxWidth: barMax } : undefined}
                            className={cn(
                                'relative flex h-full min-w-0 flex-1 flex-col-reverse justify-start',
                                hover === i && 'brightness-125',
                            )}
                        >
                            {d.deploy && (
                                <i className="absolute -top-2 left-1/2 h-1.5 w-0.5 -translate-x-1/2 bg-fg-muted" />
                            )}
                            {hover === i && (
                                <i className="pointer-events-none absolute inset-y-0 left-1/2 z-10 w-px bg-fg ring-1 ring-panel/60" />
                            )}
                            {d.fullHeight ? (
                                <span className="block h-full rounded-[2px] bg-cell-bad" />
                            ) : total === 0 ? (
                                <span className="block h-[2px] rounded-[1px] bg-line" />
                            ) : (
                                <span
                                    className="flex flex-col-reverse overflow-hidden rounded-[2px]"
                                    style={{ height: `${Math.max(6, (total / max) * 100)}%` }}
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
                                className="mt-0.5 flex items-center gap-1.5 font-mono text-[10.5px] text-fg-muted"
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
                <div className="mt-1.5 flex justify-between font-mono text-[10.5px] text-fg-muted">
                    {axis.map((a, i) => (
                        <span key={i}>{a}</span>
                    ))}
                </div>
            )}
        </div>
    );
}
