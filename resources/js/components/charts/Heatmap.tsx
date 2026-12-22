import { useScrub } from './Scrub';

import { cn } from '@/lib/cn';
import { calendarDay, formatPercent } from '@/lib/format';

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

/** "19 Dec · 99.93%", the UTC day the checks were counted on. */
function readout({ date, percent }: DayUptime): string {
    return `${calendarDay(date)} · ${percent === null ? 'no checks' : formatPercent(percent, 2)}`;
}

export function Heatmap({ days, label, className }: { days: DayUptime[]; label: string; className?: string }) {
    const { hover, setHover, controls } = useScrub(days.length, label, (i) => readout(days[i]));
    const first = days[0] ? new Date(`${days[0].date}T00:00:00Z`) : new Date();
    const offset = (first.getUTCDay() + 6) % 7; // Monday first
    const slots: Array<DayUptime | null> = [...Array.from({ length: offset }, () => null), ...days];
    const hd = hover !== null ? days[hover] : null;
    return (
        <div className={cn('relative min-w-0', className)}>
            <div {...controls} className="grid grid-flow-col grid-rows-7 gap-[3px]" style={{ gridAutoColumns: '11px' }}>
                {slots.map((day, i) =>
                    day ? (
                        <i
                            key={day.date}
                            onPointerEnter={() => setHover(i - offset)}
                            className={cn(
                                'block size-[11px] rounded-[2px]',
                                hover === i - offset && 'outline-2 outline-fg',
                            )}
                            style={{ background: tone(day.percent) }}
                        />
                    ) : (
                        <i key={`pad${i}`} />
                    ),
                )}
            </div>
            <div className="mt-1.5 flex justify-between gap-3 font-mono text-[10.5px] text-fg-muted" aria-hidden="true">
                <span>{days[0] && calendarDay(days[0].date)}</span>
                <span>{hd ? readout(hd) : 'today (UTC)'}</span>
            </div>
        </div>
    );
}
