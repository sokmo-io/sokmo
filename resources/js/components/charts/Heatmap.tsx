import type { CellState } from './CellGrid';
import { useScrub } from './Scrub';

import { cn } from '@/lib/cn';
import { calendarDay, formatPercent } from '@/lib/format';

/*
 * A calendar heatmap of daily uptime: one square per day in week columns,
 * oldest on the left. 100 % is the quiet green; below 99.9 % amber with a bar;
 * below 99 % red with a diamond; a day without checks is hollow. Hover names the day.
 */

export interface DayUptime {
    /** YYYY-MM-DD */
    date: string;
    /** 0 to 100, or null when nothing was checked that day. */
    percent: number | null;
}

function stateOf(percent: number | null): CellState | undefined {
    if (percent === null) return 'off';
    if (percent >= 99.9) return undefined;
    return percent >= 99 ? 'warn' : 'bad';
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
        <div className={cn('relative w-full max-w-[330px] min-w-0', className)}>
            <div
                {...controls}
                // A phone has fewer rows, so the days do not stand in weeks there.
                className="ui-cells-days grid grid-flow-col grid-rows-7 gap-[3px] max-sm:grid-rows-5"
                style={{ gridAutoColumns: 'minmax(0, 1fr)' }}
            >
                {slots.map((day, i) =>
                    day ? (
                        <i
                            key={day.date}
                            onPointerEnter={() => setHover(i - offset)}
                            data-state={stateOf(day.percent)}
                            className={cn(
                                'ui-cell aspect-square w-full',
                                hover === i - offset && 'outline-2 outline-fg',
                            )}
                        />
                    ) : (
                        <i key={`pad${i}`} className="max-sm:hidden" />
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
