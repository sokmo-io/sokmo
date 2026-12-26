import { useMemo, useState, type ReactNode } from 'react';

import { Card, CardHeader, CardBody } from '@/components/Card';
import { ChartTable, TableToggle } from '@/components/charts/ChartTable';
import { Icon, type IconSource } from '@/components/Icon';
import { Moon } from '@/components/icons';
import { Time } from '@/components/Time';
import { useNow } from '@/hooks/useNow';
import { useRovingFocus } from '@/hooks/useRovingFocus';
import { covered, enoughNights, nightNote, nightWords } from '@/lib/backups';
import { cn } from '@/lib/cn';
import {
    calendarDay,
    calendarDayIn,
    calendarNight,
    dayKey,
    formatBytes,
    formatDateTime,
    formatDuration,
    formatTime,
} from '@/lib/format';
import { toneText } from '@/lib/status';
import type { Backup, BackupNight, NightState } from '@/types/models';
import type { SiteBackups } from '@/types/pages';

import { signs, StateMark } from './StateMark';
import { IconTile } from '@/components/Tile';

/** The boxes of the nights. The sign inside says the state without its colour. */
const looks: Record<NightState, string> = {
    saved: 'border-success-line bg-success-muted text-success-fg',
    tested: 'border-success-line bg-success-muted text-success-fg',
    failed: 'border-danger-line bg-danger-muted text-danger-fg',
    missed: 'border-dashed border-attention-fg/60 bg-attention-muted text-attention-fg',
    running: 'border-info-line bg-info-muted text-info-fg',
    due: 'border-line-strong text-fg-muted',
    unknown: 'border-dashed border-line-strong text-fg-subtle',
};

const size = (night: BackupNight) => (night.bytes === null ? null : formatBytes(night.bytes));

/** The night is a date of the schedule. Where the reader has another date at that moment, both are named. */
const at = ({ at: moment, date }: BackupNight) =>
    moment && (dayKey(moment) === date ? formatTime(moment) : `${formatDateTime(moment)} your time`);

function facts(night: BackupNight): string {
    const took = night.seconds !== null && night.bytes !== null ? `took ${formatDuration(night.seconds * 1000)}` : null;
    return [at(night), size(night), took].filter(Boolean).join(', ');
}

const spoken = (night: BackupNight) =>
    [calendarNight(night.date), nightWords[night.state].label, facts(night), nightNote(night)]
        .filter(Boolean)
        .join(', ');

function Legend({ nights }: { nights: BackupNight[] }) {
    const count = (test: (state: NightState) => boolean) => nights.filter(({ state }) => test(state)).length;
    const parts: Array<{ state: NightState; count: number; label: string }> = [
        { state: 'saved', count: count(covered), label: 'saved' },
        ...(['failed', 'missed', 'running', 'due'] as const).map((state) => ({
            state,
            count: count((other) => other === state),
            label: nightWords[state].label,
        })),
    ];
    return (
        <span role="list" aria-label="How the nights went" className="flex flex-wrap items-center gap-x-4 gap-y-1">
            {parts
                .filter(({ count }) => count > 0)
                .map(({ state, count, label }) => (
                    <span role="listitem" key={state} className="flex items-center gap-1.5 whitespace-nowrap">
                        <StateMark state={state} size={14} />
                        <span>
                            <b className="nums font-medium text-fg">{count}</b> {label}
                        </span>
                    </span>
                ))}
        </span>
    );
}

/**
 * The last nights as large marks. The arrow keys go from one to the next, and a press opens the copy of a night.
 * What there is to say about a night stands in the place of the legend while somebody is on it.
 */
function NightMarks({
    nights,
    title,
    today,
    onOpen,
}: {
    nights: BackupNight[];
    title: string;
    /** Its date, in the time zone of the nights. */
    today: string;
    onOpen: (backupId: string) => void;
}) {
    const [table, setTable] = useState(false);
    const [on, setOn] = useState<string | null>(null);
    const { row, item } = useRovingFocus(nights[nights.length - 1].date);
    const night = nights.find(({ date }) => date === on);

    return (
        <>
            <CardHeader
                id="nights-title"
                icon="scheduler"
                title={title}
                actions={<TableToggle on={table} onChange={setTable} />}
                description={
                    night && !table ? (
                        <span aria-hidden="true" className="line-clamp-2 sm:line-clamp-1" title={spoken(night)}>
                            <span className="font-medium text-fg">{calendarNight(night.date)}</span>{' '}
                            <span className={toneText[nightWords[night.state].tone]}>
                                {nightWords[night.state].label}
                            </span>
                            {facts(night) && <span className="nums"> · {facts(night)}</span>}
                            {nightNote(night) && ` · ${nightNote(night)}`}
                        </span>
                    ) : (
                        <Legend nights={nights} />
                    )
                }
            />
            <CardBody>
                {table ? (
                    <ChartTable
                        label="Backups of the last nights"
                        high="Size"
                        rows={nights.toReversed().map((night) => ({
                            key: night.date,
                            time: <span className="whitespace-nowrap">{calendarNight(night.date)}</span>,
                            value: nightWords[night.state].label,
                            high: size(night) ?? '',
                            note: nightNote(night) ?? at(night) ?? '',
                        }))}
                    />
                ) : (
                    <ol
                        aria-label="Backups of the last nights"
                        {...row}
                        onBlur={(event) => {
                            row.onBlur(event);
                            if (!event.currentTarget.contains(event.relatedTarget)) setOn(null);
                        }}
                        onPointerLeave={(event) => event.pointerType === 'mouse' && setOn(null)}
                        className="-mx-[3px] grid grid-cols-7 gap-y-3 md:grid-cols-14"
                    >
                        {nights.map((night, index) => {
                            const icon = signs[night.state];
                            const roving = item(night.date);
                            const isToday = night.date === today;
                            const bad = night.state === 'failed' || night.state === 'missed';
                            const { backup_id } = night;
                            return (
                                <li key={night.date} className="min-w-0">
                                    <button
                                        type="button"
                                        {...roving}
                                        aria-label={(isToday ? 'Today, ' : '') + spoken(night)}
                                        aria-haspopup={backup_id ? 'dialog' : undefined}
                                        onFocus={() => {
                                            roving.onFocus();
                                            setOn(night.date);
                                        }}
                                        onPointerEnter={(event) => event.pointerType === 'mouse' && setOn(night.date)}
                                        onClick={() => (backup_id ? onOpen(backup_id) : setOn(night.date))}
                                        className={cn(
                                            // The space between two nights is part of the buttons: with seven beside each other, a finger needs it.
                                            'group flex w-full min-w-0! flex-col items-center gap-1.5 rounded-md px-[3px]',
                                            !backup_id && 'cursor-default',
                                        )}
                                    >
                                        <span
                                            className={cn(
                                                'grid h-10 w-full place-items-center rounded-md border transition-colors duration-[120ms]',
                                                looks[night.state],
                                                isToday && 'border-current',
                                                backup_id && 'group-hover:border-current',
                                            )}
                                        >
                                            {icon && <Icon name={icon} size={18} />}
                                        </span>
                                        <span
                                            className={cn(
                                                'nums text-[11.5px] leading-4 whitespace-nowrap',
                                                isToday || bad
                                                    ? toneText[nightWords[night.state].tone]
                                                    : 'text-fg-muted',
                                                isToday && 'font-medium',
                                            )}
                                        >
                                            {isToday
                                                ? 'Today'
                                                : index === 0 || night.date.endsWith('-01')
                                                  ? calendarDay(night.date)
                                                  : Number(night.date.slice(-2))}
                                        </span>
                                    </button>
                                </li>
                            );
                        })}
                    </ol>
                )}
            </CardBody>
        </>
    );
}

/** The nights behind, and what comes next. Under three nights there is nothing to compare yet. */
export function NightsCard({
    backups,
    known,
    schedule,
    onOpen,
}: {
    backups: SiteBackups;
    known: Backup[];
    /** What happens by itself from now on, or that nothing does. */
    schedule: ReactNode;
    onOpen: (backupId: string) => void;
}) {
    const now = useNow(60_000);
    const { plan } = backups;
    // A copy that is no longer in the list cannot be opened.
    const nights = useMemo(
        () =>
            backups.nights.map((night) =>
                known.some(({ id }) => id === night.backup_id) ? night : { ...night, backup_id: null },
            ),
        [backups.nights, known],
    );
    const enough = backups.last_good !== null && enoughNights(nights.map((night) => night.state));
    if (!enough && !schedule) return null;
    return (
        <Card as="section" aria-labelledby={enough ? 'nights-title' : 'schedule-title'}>
            {enough && (
                <NightMarks
                    nights={nights}
                    title={`Last ${nights.length} ${plan?.every === 'six_hours' ? 'days' : 'nights'}`}
                    // Without a schedule only the server knows the time zone, and its last night is today.
                    today={
                        plan
                            ? calendarDayIn(plan.time_zone, new Date(now).toISOString())
                            : nights[nights.length - 1].date
                    }
                    onOpen={onOpen}
                />
            )}
            {schedule && <div className={cn(enough && 'border-t border-line')}>{schedule}</div>}
        </Card>
    );
}

/** One row: a picture, what it is, and its button. */
export function ScheduleRow({
    icon,
    title,
    children,
    actions,
}: {
    icon: IconSource;
    title: ReactNode;
    children: ReactNode;
    actions: ReactNode;
}) {
    return (
        <div className="flex flex-wrap items-center gap-x-4 gap-y-3 px-4 py-3.5">
            <div className="flex min-w-0 flex-[1_1_15rem] items-center gap-3">
                <IconTile icon={icon} className="max-sm:self-start" />
                <div className="flex min-w-0 flex-col gap-0.5 text-[12.5px] leading-[18px] text-pretty [overflow-wrap:anywhere] text-fg-muted">
                    <h3 id="schedule-title" className="text-[13px] leading-5 font-medium text-fg">
                        {title}
                    </h3>
                    {children}
                </div>
            </div>
            {actions && <div className="ml-auto flex flex-wrap justify-end gap-2">{actions}</div>}
        </div>
    );
}

/** What happens by itself while the schedule is on. */
export function NextBackup({ backups, change }: { backups: SiteBackups; change: ReactNode }) {
    const { plan, last_good } = backups;
    if (!plan) return null;
    // The card above names the place of the newest copy already.
    const elsewhere = plan.storage_name && plan.storage_name !== last_good?.storage ? plan.storage_name : null;
    const keeps =
        plan.keeps_old === 'restore_test'
            ? 'Until a restore test works, Sokmo deletes no old copies.'
            : plan.keeps_old === 'backup'
              ? plan.state === 'good' && plan.storage_name
                  ? // The newest copy is in another place, and the schedule brings none.
                    `Until a new copy reaches ${plan.storage_name}, Sokmo deletes no old ones.`
                  : 'Until a new copy works, Sokmo deletes no old ones.'
              : null;
    return (
        <ScheduleRow
            icon={Moon}
            title={
                <>
                    Next backup <Time at={plan.next_run_at} mode="near" fallback="soon" />
                </>
            }
            actions={change}
        >
            <p>
                {[
                    plan.every === 'six_hours' ? 'Every 6 hours' : 'Every night',
                    `kept for ${plan.keep_days} days`,
                    elsewhere && `to ${elsewhere}`,
                ]
                    .filter(Boolean)
                    .join(' · ')}
            </p>
            {keeps && <p>{keeps}</p>}
        </ScheduleRow>
    );
}
