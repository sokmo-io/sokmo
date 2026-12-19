import { useRef, useState } from 'react';

import { cn } from '@/lib/cn';

import { useSeen } from './hooks';

/*
 * A calendar heatmap of daily uptime: one square per day in week columns,
 * oldest on the left. 100 % is the muted healthy green; below 99.9 % amber;
 * below 99 % red; a day without checks is graphite. Hover names the day.
 */

export interface DayUptime {
    /** YYYY-MM-DD */
    date: string;
    /** 0 to 100, or null when nothing was checked that day. */
    percent: number | null;
}

function tone(percent: number | null): string {
    if (percent === null) return 'var(--color-cell-off)';
    if (percent >= 99.9) return 'var(--color-cell-ok)';
    if (percent >= 99) return 'var(--color-cell-warn)';
    return 'var(--color-cell-bad)';
}

export function Heatmap({ days, label, className }: { days: DayUptime[]; label: string; className?: string }) {
    const ref = useRef<HTMLDivElement>(null);
    const seen = useSeen(ref);
    const [hover, setHover] = useState<number | null>(null);
    const first = days[0] ? new Date(`${days[0].date}T00:00:00`) : new Date();
    const offset = (first.getDay() + 6) % 7; // Monday first
    const slots: Array<DayUptime | null> = [...Array.from({ length: offset }, () => null), ...days];
    const hd = hover !== null ? days[hover] : null;
    return (
        <div className={cn('relative min-w-0', className)}>
            <div
                ref={ref}
                role="img"
                aria-label={label}
                className="grid grid-flow-col grid-rows-7 gap-[3px] overflow-hidden"
                style={{ gridAutoColumns: '11px' }}
                onPointerLeave={() => setHover(null)}
            >
                {slots.map((day, i) =>
                    day ? (
                        <i
                            key={day.date}
                            onPointerEnter={() => setHover(i - offset)}
                            className={cn(
                                'block size-[11px] rounded-[2px]',
                                seen ? 'motion-safe:animate-cell-in' : 'opacity-0',
                            )}
                            style={{ background: tone(day.percent), animationDelay: `${Math.min(i, 100) * 3}ms` }}
                        />
                    ) : (
                        <i key={`pad${i}`} />
                    ),
                )}
            </div>
            <div
                className="mt-1.5 flex justify-between gap-3 font-mono text-[10.5px] text-fg-subtle"
                aria-hidden="true"
            >
                <span>{days.length}d ago</span>
                <span>
                    {hd ? `${hd.date} · ${hd.percent === null ? 'no checks' : `${hd.percent.toFixed(2)} %`}` : 'today'}
                </span>
            </div>
        </div>
    );
}
