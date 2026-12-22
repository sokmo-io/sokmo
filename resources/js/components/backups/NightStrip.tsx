import { useRef, useState, type KeyboardEvent, type PointerEvent } from 'react';

import { Button } from '@/components/Button';
import { ChartTable } from '@/components/charts/ChartTable';
import { scrubIndex } from '@/components/charts/Scrub';
import { nightNote, nightWords } from '@/lib/backups';
import { cn } from '@/lib/cn';
import { calendarDay, calendarNight, formatBytes, formatDuration, formatTime } from '@/lib/format';
import { toneText } from '@/lib/status';
import type { BackupNight } from '@/types/models';

import { NightLegend, NightMark } from './NightMark';

const size = (night: BackupNight) => (night.bytes === null ? null : formatBytes(night.bytes));

function facts(night: BackupNight): string {
    const took = night.seconds !== null && night.bytes !== null ? `took ${formatDuration(night.seconds * 1000)}` : null;
    return [night.at && formatTime(night.at), size(night), took].filter(Boolean).join(', ');
}

/**
 * The last nights of a site: a mark for what happened, and under it a bar for the size of the copy.
 * It is one control. Hover and the arrow keys read a night, a press opens its copy.
 */
export function NightStrip({
    nights,
    table,
    onOpen,
}: {
    nights: BackupNight[];
    /** Show the numbers instead. */
    table: boolean;
    /** Opens the copy of a night. */
    onOpen: (backupId: string) => void;
}) {
    const [at, setAt] = useState<number | null>(null);
    // A finger has no hover: its first tap reads the night, and a button opens the copy.
    const [tapped, setTapped] = useState(false);
    const box = useRef<HTMLDivElement>(null);
    const most = Math.max(...nights.map((night) => night.bytes ?? 0), 1);
    const last = nights.length - 1;
    const night = at === null ? null : nights[at];
    const openable = night?.backup_id ?? null;

    if (table) {
        return (
            <ChartTable
                label="Backups of the last nights"
                high="Size"
                rows={nights.toReversed().map((night) => ({
                    key: night.date,
                    time: calendarNight(night.date),
                    value: nightWords[night.state].label,
                    high: size(night) ?? '',
                    note: nightNote(night) ?? (night.at ? formatTime(night.at) : ''),
                }))}
            />
        );
    }

    function place(event: PointerEvent<HTMLElement>): number {
        const { left, width } = event.currentTarget.getBoundingClientRect();
        return Math.max(0, Math.min(last, Math.floor(((event.clientX - left) / width) * nights.length)));
    }

    function onKeyDown(event: KeyboardEvent) {
        if ((event.key === 'Enter' || event.key === ' ') && openable) {
            event.preventDefault();
            onOpen(openable);
            return;
        }
        const next = scrubIndex(event.key, at ?? last, nights.length);
        if (next !== undefined) {
            event.preventDefault();
            setAt(next);
            setTapped(false);
        }
    }

    const spoken = (night: BackupNight) =>
        [calendarNight(night.date), nightWords[night.state].label, facts(night), nightNote(night)]
            .filter(Boolean)
            .join(', ');

    return (
        <div
            ref={box}
            onBlur={(event) => {
                if (box.current?.contains(event.relatedTarget)) return;
                setAt(null);
                setTapped(false);
            }}
        >
            <div
                role="slider"
                tabIndex={0}
                aria-label="Backups of the last nights"
                aria-valuemin={1}
                aria-valuemax={nights.length}
                aria-valuenow={(at ?? last) + 1}
                aria-valuetext={spoken(nights[at ?? last])}
                onKeyDown={onKeyDown}
                onFocus={() => setAt((at) => at ?? last)}
                onPointerMove={(event) => event.pointerType === 'mouse' && setAt(place(event))}
                onPointerLeave={(event) => event.pointerType === 'mouse' && !tapped && setAt(null)}
                onClick={(event) => {
                    const index = place(event as unknown as PointerEvent<HTMLElement>);
                    setAt(index);
                    if ((event.nativeEvent as globalThis.PointerEvent).pointerType === 'touch') setTapped(true);
                    else if (nights[index].backup_id) onOpen(nights[index].backup_id);
                }}
                className={cn(
                    'grid touch-pan-y auto-cols-fr grid-flow-col rounded-md select-none',
                    openable && 'cursor-pointer',
                )}
            >
                {nights.map((night, index) => (
                    <span
                        key={night.date}
                        className={cn(
                            'flex flex-col items-center rounded-md pt-2 pb-1 transition-colors duration-[120ms]',
                            index === at && 'bg-hover',
                        )}
                    >
                        <NightMark state={night.state} size={14} />
                        <span className="mt-2 flex h-7 items-end">
                            <i
                                className={cn(
                                    'ui-reveal-y block w-1.5 rounded-t-[2px]',
                                    index === at ? 'bg-fg-2' : 'bg-cell-neutral/60',
                                )}
                                style={{ height: night.bytes ? Math.max(2, (night.bytes / most) * 28) : 0 }}
                            />
                        </span>
                        <span className="num w-full border-t border-line pt-1 text-center font-mono text-[10px] leading-4 text-fg-subtle">
                            {Number(night.date.slice(-2))}
                        </span>
                    </span>
                ))}
            </div>
            <div className="mt-1.5 flex min-h-10 flex-wrap items-start gap-x-3 gap-y-1 text-[12px] leading-5 sm:min-h-5">
                {night ? (
                    <>
                        <p aria-hidden="true" className="line-clamp-2 min-w-0 flex-1 text-fg-muted">
                            <span className="font-medium text-fg">{calendarNight(night.date)}</span>{' '}
                            <span className={toneText[nightWords[night.state].tone]}>
                                {nightWords[night.state].label}
                            </span>
                            {facts(night) && <span className="nums"> · {facts(night)}</span>}
                            {nightNote(night) && ` · ${nightNote(night)}`}
                        </p>
                        {tapped && openable && (
                            <Button size="sm" variant="default" onClick={() => onOpen(openable)}>
                                Details
                            </Button>
                        )}
                    </>
                ) : (
                    <>
                        <NightLegend states={nights.map((night) => night.state)} className="leading-5" />
                        <p className="ml-auto flex items-center gap-1.5 text-[11.5px] text-fg-subtle max-sm:ml-0">
                            <i aria-hidden="true" className="block h-2.5 w-1 rounded-t-[1px] bg-cell-neutral/60" />
                            size, up to {formatBytes(most)}
                        </p>
                    </>
                )}
            </div>
            <span className="sr-only">
                From {calendarDay(nights[0].date)} to {calendarDay(nights[last].date)}
            </span>
        </div>
    );
}
