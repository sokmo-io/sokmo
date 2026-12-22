import { router } from '@inertiajs/react';
import { useEffect, useRef, useState, type ComponentProps } from 'react';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { LineChart, RangeControl, Roll, TableToggle, type LinePoint, type LineTone } from '@/components/charts';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { ChevronRight } from '@/components/icons';
import { MeterBar, meterTone } from '@/components/Meters';
import { Time } from '@/components/Time';
import { announce } from '@/lib/announce';
import { cn } from '@/lib/cn';
import {
    formatBytes,
    formatDate,
    formatDateTime,
    formatDiskUse,
    formatLoad,
    formatMemory,
    formatMemoryUse,
    formatNumber,
    formatPercent,
    formatTime,
    plural,
} from '@/lib/format';
import { toneText, type Tone } from '@/lib/status';
import type { DiskOutlook, MetricsWeek, ServerMetrics } from '@/types/models';
import type { ServerShowPageProps } from '@/types/pages';

import { tabHref } from '@/lib/serverParts';
import { isStale } from '@/lib/serverState';

export const serverRanges = ['1h', '24h', '7d'] as const;

const rangeWords = { '1h': 'Last hour', '24h': 'Last 24 hours', '7d': 'Last 7 days' };

const lineTone: Record<Tone, LineTone> = {
    ok: 'neutral',
    warn: 'warn',
    bad: 'bad',
    info: 'info',
    done: 'neutral',
    neutral: 'neutral',
};

const CHART_H = 120;

const CHART_PAD = 8;

export type ServerRange = (typeof serverRanges)[number];

type Reading = 'cpu_percent' | 'load_1m' | 'mem_used_percent' | 'disk_used_percent';

const HOUR = 3_600_000;

/** A reading comes every 5 minutes. One that is late or missing is not a hole. */
const READING_GAP = 12.5 * 60_000;

/** What all charts of the card share, and the points of one reading. */
interface History {
    points: (pick: Reading) => LinePoint[];
    /** Without it the readings are on their way. */
    ready: boolean;
    /** A day alone is told by the time, a week needs the date too. */
    time: (at: string) => string;
    chart: Pick<
        ComponentProps<typeof LineChart>,
        'from' | 'to' | 'since' | 'every' | 'gap' | 'high' | 'range' | 'table' | 'axis' | 'grid' | 'height' | 'padTop'
    >;
}

function historyOf(metrics: ServerMetrics, week: MetricsWeek | undefined, range: ServerRange, table: boolean): History {
    const shared = { range, table, axis: 'time', grid: true, height: CHART_H, padTop: CHART_PAD } as const;
    if (range === '7d') {
        const start = Date.parse(week?.from ?? metrics.at);
        return {
            ready: week !== undefined,
            time: formatDateTime,
            points: (pick) =>
                (week?.hours ?? []).map((hour, i) => ({
                    t: new Date(start + i * HOUR).toISOString(),
                    v: hour?.[pick]?.[0],
                    lo: hour?.[pick]?.[0],
                    hi: hour?.[pick]?.[1],
                    missing: hour ? 'not measured' : 'no data',
                })),
            chart: {
                ...shared,
                from: week?.from,
                to: week?.at,
                since: week?.since,
                every: HOUR,
                gap: READING_GAP,
                high: 'highest',
            },
        };
    }
    const start = Date.parse(metrics.at) - (range === '1h' ? 1 : 24) * HOUR;
    const series = metrics.series.filter((point) => Date.parse(point.captured_at) >= start);
    return {
        ready: true,
        time: formatTime,
        points: (pick) => series.map((point) => ({ t: point.captured_at, v: point[pick], missing: 'not measured' })),
        chart: {
            ...shared,
            from: new Date(start).toISOString(),
            to: metrics.at,
            since: metrics.since,
            gap: READING_GAP,
        },
    };
}

function peakOf(points: LinePoint[]) {
    let peak: { value: number; at: string } | null = null;
    for (const point of points) {
        const value = point.hi ?? point.v;
        if (typeof value === 'number' && (!peak || value > peak.value)) peak = { value, at: point.t! };
    }
    return peak;
}

/** Stands in for a chart, as tall as the chart and its times. */
function NoTrend({ view }: { view: History }) {
    const words = !view.ready
        ? 'Loading…'
        : Date.parse(view.chart.since ?? '') < Date.parse(view.chart.from ?? '')
          ? 'No readings in this time.'
          : 'Not enough history for a trend yet.';
    return (
        <p className="flex items-center text-[12px] text-fg-subtle" style={{ height: CHART_H + 18 }}>
            {words}
        </p>
    );
}

/** One reading over time: its figure now, what the figure means, and the line. */
function Trend({
    title,
    figure,
    says,
    note,
    view,
    pick,
    limit,
    top,
    format,
    value,
    tone,
}: {
    title: string;
    figure: string;
    says: string;
    note?: string;
    view: History;
    pick: Reading;
    limit?: { value: number; label: string };
    /** The end of the scale, when it has one. */
    top?: number;
    format: (value: number) => string;
    value: number | null | undefined;
    tone: Tone;
}) {
    const points = view.points(pick);
    const enough = points.filter((point) => typeof point.v === 'number').length >= 2;
    const peak = enough ? peakOf(points) : null;
    const highest = peak ? `Highest ${format(peak.value)}, ${view.time(peak.at)}.` : '';
    return (
        <div className="flex min-w-0 flex-col gap-2 px-4 pt-3 pb-3.5">
            <div className="flex min-w-0 flex-wrap items-baseline gap-x-2.5 gap-y-0.5">
                <h3
                    className={cn(
                        'num text-[17px] leading-6 font-semibold tracking-[-0.01em]',
                        tone === 'neutral' ? 'text-fg' : toneText[tone],
                    )}
                >
                    {typeof value === 'number' ? <Roll value={value} text={figure} /> : figure}
                </h3>
                <p className="min-w-0 text-[12px] text-fg-muted">{[says, highest].filter(Boolean).join(' ')}</p>
            </div>
            {enough ? (
                <LineChart
                    key={view.chart.every}
                    {...view.chart}
                    points={points}
                    label={`${title}, ${rangeWords[view.chart.range as ServerRange].toLowerCase()}: now ${figure}. ${highest}`}
                    yMin={0}
                    yMax={top}
                    tone={lineTone[tone]}
                    threshold={limit && { ...limit, tone: 'bad' }}
                    format={format}
                />
            ) : (
                <NoTrend view={view} />
            )}
            {note && <p className="num text-[11.5px] text-fg-muted">{note}</p>}
        </div>
    );
}

const plain = (tone: ReturnType<typeof meterTone>): Tone => (tone === 'ok' ? 'neutral' : tone);

export function NotMeasured() {
    return (
        <Card as="section" aria-labelledby="health-title">
            <CardHeader id="health-title" title="Load, memory and disk" icon="health" />
            <EmptyState
                bare
                art="metrics"
                title="Not measured yet"
                level="h3"
                action={
                    <EmptyStateAction onClick={() => router.reload({ only: ['metrics', 'server', 'disk'] })}>
                        Refresh readings
                    </EmptyStateAction>
                }
            >
                They appear shortly after the server is ready, then every five minutes.
            </EmptyState>
        </Card>
    );
}

/** How busy the server is: load against its cores, and memory. */
export function LoadAndMemory({
    metrics,
    week,
    limits,
    range,
    setRange,
    weekFailed,
    retryWeek,
    said,
}: {
    metrics: ServerMetrics;
    week?: MetricsWeek;
    limits?: ServerShowPageProps['metric_limits'];
    /** The sentence on top says that the readings are old. */
    said: boolean;
    range: ServerRange;
    setRange: (next: ServerRange) => void;
    weekFailed: boolean;
    retryWeek: () => void;
}) {
    const [table, setTable] = useState(false);
    const m = metrics.latest;
    const measured = useRef(m.captured_at);
    useEffect(() => {
        if (measured.current === m.captured_at) return;
        measured.current = m.captured_at;
        const readings = [
            typeof m.load_1m === 'number' && `load ${formatLoad(m.load_1m)}`,
            typeof m.mem_used_percent === 'number' && `memory ${formatPercent(m.mem_used_percent)}`,
            typeof m.disk_used_percent === 'number' && `disk ${formatPercent(m.disk_used_percent)}`,
        ].filter(Boolean);
        if (readings.length > 0) announce(`New readings: ${readings.join(', ')}.`);
    }, [m]);
    const view = historyOf(metrics, week, range, table);
    const stale = isStale(m.captured_at);
    const cores = m.cpus;
    const loadLimit = cores && limits?.cpu ? (limits.cpu / 100) * cores : null;
    const slower = [
        ['5', m.load_5m],
        ['15', m.load_15m],
    ].flatMap(([minutes, load]) => (typeof load === 'number' ? [`${minutes} minutes ${formatLoad(load)}`] : []));

    return (
        <Card as="section" aria-labelledby="health-title">
            <CardHeader
                id="health-title"
                title="Load and memory"
                icon="health"
                className="max-sm:[&>p]:order-none max-sm:[&>p]:ml-auto max-sm:[&>p]:basis-auto"
                description={
                    <Time
                        at={m.captured_at}
                        mode={stale && said ? 'datetime' : undefined}
                        prefix={stale ? 'last measured ' : 'measured '}
                        className={stale && !said ? 'font-medium text-attention-fg' : undefined}
                    />
                }
                actions={
                    <>
                        <RangeControl
                            label="Server history"
                            options={serverRanges}
                            value={range}
                            onChange={(next) => {
                                setRange(next);
                                announce(`Charts show the ${rangeWords[next].toLowerCase()}.`);
                            }}
                        />
                        <TableToggle on={table} onChange={setTable} />
                    </>
                }
            />
            {stale && !said && (
                <p className="border-t border-attention-line bg-attention-muted px-4 py-2 text-[12.5px] text-attention-fg">
                    Sokmo couldn’t measure this server for a while, so these numbers may be out of date.
                </p>
            )}
            {range === '7d' && <WeekNote week={week} failed={weekFailed} retry={retryWeek} />}
            <div className="grid grid-cols-1 divide-y divide-line border-t border-line md:grid-cols-2 md:divide-x md:divide-y-0">
                <Trend
                    title="Load"
                    value={m.load_1m}
                    figure={typeof m.load_1m === 'number' ? `Load ${formatLoad(m.load_1m)}` : 'Load not measured'}
                    says={
                        cores
                            ? `${formatNumber(cores)} keeps ${cores === 1 ? 'the core' : `all ${plural(cores, 'core')}`} busy.`
                            : ''
                    }
                    note={slower.length > 0 ? `Average of the last ${slower.join(', ')}` : undefined}
                    view={view}
                    pick="load_1m"
                    limit={loadLimit ? { value: loadLimit, label: `Alert at ${formatLoad(loadLimit)}` } : undefined}
                    format={formatLoad}
                    tone={plain(meterTone(m.cpu_percent))}
                />
                <Trend
                    title="Memory"
                    value={m.mem_used_bytes}
                    figure={
                        typeof m.mem_used_bytes === 'number' && typeof m.mem_total_bytes === 'number'
                            ? `Memory ${formatMemoryUse([m.mem_used_bytes, m.mem_total_bytes])}`
                            : 'Memory not measured'
                    }
                    says={typeof m.mem_used_percent === 'number' ? `${formatPercent(m.mem_used_percent)} used.` : ''}
                    note={
                        m.swap_total_bytes === 0
                            ? 'No swap'
                            : typeof m.swap_used_bytes === 'number'
                              ? `Swap ${formatMemory(m.swap_used_bytes)} of ${formatMemory(m.swap_total_bytes)}`
                              : undefined
                    }
                    view={view}
                    pick="mem_used_percent"
                    limit={
                        limits?.memory
                            ? { value: limits.memory, label: `Alert at ${formatPercent(limits.memory)}` }
                            : undefined
                    }
                    top={100}
                    format={formatPercent}
                    tone={plain(meterTone(m.mem_used_percent))}
                />
            </div>
        </Card>
    );
}

function WeekNote({ week, failed, retry }: { week?: MetricsWeek; failed: boolean; retry: () => void }) {
    if (failed) {
        return (
            <p className="border-t border-line px-4 py-2.5 text-[12px] text-fg-muted">
                Couldn’t load the last 7 days.{' '}
                <button type="button" onClick={retry} className="tap-compact text-accent-fg hover:underline">
                    Try again
                </button>
            </p>
        );
    }
    if (!week?.since || Date.parse(week.since) <= Date.parse(week.from) + HOUR) return null;
    return (
        <p className="border-t border-line px-4 py-2.5 text-[12px] text-fg-muted">
            Readings since {formatDateTime(week.since)}. Sokmo keeps 7 days.
        </p>
    );
}

/** What the readings of the last days say about the disk. Nothing without them. */
export function diskSays(disk: DiskOutlook | null | undefined, total: number | null | undefined): string {
    if (!disk || disk.grew_bytes === undefined || !disk.over_days) return '';
    const { grew_bytes: grew, over_days: days } = disk;
    if (disk.full_at)
        return `Full around ${formatDate(disk.full_at)}, if it grows as in the last ${plural(days, 'day')}.`;
    if (Math.abs(grew) < (total ?? 0) / 100) return `About the same as ${plural(days, 'day')} ago.`;
    return `${formatBytes(Math.abs(grew))} ${grew > 0 ? 'more' : 'less'} than ${plural(days, 'day')} ago.`;
}

/** One line while there is room. The chart opens by itself when there is not. */
export function DiskCard({
    serverId,
    metrics,
    disk,
    week,
    limits,
    manage,
    open,
    setOpen,
    said,
    weekFailed,
    retryWeek,
}: {
    serverId: string;
    metrics: ServerMetrics;
    disk?: DiskOutlook | null;
    week?: MetricsWeek;
    limits?: ServerShowPageProps['metric_limits'];
    manage: boolean;
    open: boolean;
    setOpen: (open: boolean) => void;
    /** The answer above speaks of the disk already. */
    said: boolean;
    weekFailed: boolean;
    retryWeek: () => void;
}) {
    const m = metrics.latest;
    const own = m.home_same_fs === false;
    const onHome = own && (m.home_used_percent ?? 0) > (m.root_used_percent ?? 0);
    const [used, total, percent] = onHome
        ? [m.home_used_bytes, m.home_total_bytes, m.home_used_percent]
        : [m.root_used_bytes, m.root_total_bytes, m.root_used_percent];
    const view = historyOf(metrics, week, '7d', false);
    const points = view.points('disk_used_percent');
    const enough = points.filter((point) => typeof point.v === 'number').length >= 2;
    const says = diskSays(disk, total);
    const tone = disk?.almost_full ? 'bad' : plain(meterTone(percent));
    const notes = [
        typeof m.root_inodes_used_percent === 'number' &&
            `${formatPercent(m.root_inodes_used_percent)} of the places for files (inodes) used`,
        own &&
            (onHome
                ? `/ ${formatPercent(m.root_used_percent)} used, ${formatBytes(m.root_free_bytes)} free`
                : `/home ${formatPercent(m.home_used_percent)} used, ${formatBytes(m.home_free_bytes)} free`),
    ].filter(Boolean);

    return (
        <Card as="section" aria-labelledby="disk-title">
            <div className="flex flex-wrap items-center gap-x-4 gap-y-2 px-4 py-3">
                <h2 id="disk-title" className="text-title text-fg">
                    Disk{own && (onHome ? ' /home' : ' /')}
                </h2>
                <span className={cn('num text-ui', tone === 'neutral' ? 'text-fg' : toneText[tone])}>
                    {typeof used === 'number' && typeof total === 'number'
                        ? formatDiskUse([used, total])
                        : 'not measured'}
                </span>
                <MeterBar
                    label="Disk"
                    percent={percent}
                    tone={disk?.almost_full ? 'bad' : undefined}
                    className="w-full max-w-44 max-sm:max-w-none"
                />
                <p className="min-w-0 flex-[1_1_14rem] text-ui text-fg-muted empty:hidden">{!said && says}</p>
                <div className="ml-auto flex items-center gap-2">
                    <Button
                        size="sm"
                        variant="invisible"
                        aria-expanded={open}
                        aria-controls="disk-history"
                        onClick={() => setOpen(!open)}
                    >
                        <span className="inline-flex items-center gap-1">
                            Last 7 days
                            <ChevronRight
                                size={14}
                                aria-hidden="true"
                                className={cn('ui-chevron shrink-0', open && 'rotate-90')}
                            />
                        </span>
                    </Button>
                    {manage && (
                        <Button size="sm" variant="default" href={`${tabHref(serverId, 'settings')}#limits`}>
                            Change the alert…
                        </Button>
                    )}
                </div>
            </div>
            <div id="disk-history" hidden={!open}>
                {open && (
                    <>
                        <WeekNote week={week} failed={weekFailed} retry={retryWeek} />
                        <div className="flex flex-col gap-2 border-t border-line px-4 pt-3 pb-3.5">
                            {enough ? (
                                <LineChart
                                    {...view.chart}
                                    points={points}
                                    label={`Disk, last 7 days: now ${formatPercent(percent)}. ${says}`}
                                    yMin={0}
                                    yMax={100}
                                    tone={disk?.almost_full ? 'bad' : lineTone[plain(meterTone(percent))]}
                                    threshold={
                                        limits?.disk
                                            ? {
                                                  value: limits.disk,
                                                  label: `Alert at ${formatPercent(limits.disk)}`,
                                                  tone: 'bad',
                                              }
                                            : undefined
                                    }
                                    format={formatPercent}
                                />
                            ) : (
                                <NoTrend view={view} />
                            )}
                            {notes.length > 0 && <p className="num text-[11.5px] text-fg-muted">{notes.join(' · ')}</p>}
                        </div>
                    </>
                )}
            </div>
        </Card>
    );
}
