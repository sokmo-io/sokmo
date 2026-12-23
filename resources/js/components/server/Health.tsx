import { Link, router } from '@inertiajs/react';
import { useEffect, useRef, useState, type ComponentProps } from 'react';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import {
    ChartsTogether,
    LineChart,
    RangeControl,
    Roll,
    TableToggle,
    type LinePoint,
    type LineTone,
    type StopReading,
} from '@/components/charts';
import { Icon } from '@/components/Icon';
import { meterTone } from '@/components/Meters';
import { Time } from '@/components/Time';
import { useRoomy } from '@/hooks/useWide';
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
    formatPercent,
    formatTime,
    plural,
} from '@/lib/format';
import { toneText, type IconName, type Tone } from '@/lib/status';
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

const CHART_H = 68;
/** Four of them and what follows fit one phone screen. */
const PHONE_CHART_H = 44;

const CHART_PAD = 6;

/** The line of an alert shows once a reading passed it, or is this close now. Until then it is a word below. */
const NEAR = 10;

export type ServerRange = (typeof serverRanges)[number];

type Reading = 'load_1m' | 'cpu_percent' | 'mem_used_percent' | 'disk_used_percent';

const HOUR = 3_600_000;

/** A reading comes every 5 minutes. One that is late or missing is not a hole. */
const READING_GAP = 12.5 * 60_000;

/** A day has 288 readings, more than its chart has room for. */
const STEP = HOUR / 2;

/** The average and the highest of each step, as a week has them of each hour. */
function inSteps(series: ServerMetrics['series'], start: number, end: number, pick: Reading): LinePoint[] {
    const steps = Array.from({ length: Math.ceil((end - start) / STEP) }, (): number[] => []);
    for (const point of series) {
        const value = point[pick];
        const step = Math.min(Math.floor((Date.parse(point.captured_at) - start) / STEP), steps.length - 1);
        if (typeof value === 'number') steps[step]?.push(value);
    }
    return steps.map((values, i) => {
        const average = values.length ? values.reduce((sum, value) => sum + value, 0) / values.length : null;
        return {
            t: new Date(start + i * STEP).toISOString(),
            v: average,
            lo: average,
            hi: values.length ? Math.max(...values) : null,
            missing: 'no data',
        };
    });
}

/** What all charts of the card share, and the points of one reading. */
interface History {
    points: (pick: Reading) => LinePoint[];
    /** Each reading by itself. A step has only the time it began. */
    readings?: (pick: Reading) => LinePoint[];
    /** Without it the readings are on their way. */
    ready: boolean;
    /** A day alone is told by the time, a week needs the date too. */
    time: (at: string) => string;
    chart: Pick<
        ComponentProps<typeof LineChart>,
        | 'from'
        | 'to'
        | 'since'
        | 'every'
        | 'gap'
        | 'high'
        | 'range'
        | 'table'
        | 'axis'
        | 'grid'
        | 'area'
        | 'height'
        | 'padTop'
    > & { height: number };
}

function historyOf(
    metrics: ServerMetrics,
    week: MetricsWeek | undefined,
    range: ServerRange,
    table: boolean,
    height: number,
): History {
    const shared = { range, table, axis: 'time', grid: true, area: true, height, padTop: CHART_PAD } as const;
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
    const end = Date.parse(metrics.at);
    const day = range === '24h';
    // The steps begin on the clock's half hours, so that a past one never changes.
    const start = day ? Math.floor((end - 24 * HOUR) / STEP) * STEP : end - HOUR;
    const series = metrics.series.filter((point) => Date.parse(point.captured_at) >= start);
    const readings = (pick: Reading): LinePoint[] =>
        series.map((point) => ({ t: point.captured_at, v: point[pick], missing: 'not measured' }));
    return {
        ready: true,
        time: formatTime,
        readings,
        points: (pick) => (day ? inSteps(series, start, end, pick) : readings(pick)),
        chart: {
            ...shared,
            from: new Date(start).toISOString(),
            to: metrics.at,
            since: metrics.since,
            ...(day && { every: STEP, high: 'highest' }),
            gap: READING_GAP,
        },
    };
}

function peakOf(points: LinePoint[]) {
    let peak: { value: number; at: string } | null = null;
    let least = Infinity;
    for (const point of points) {
        const value = point.hi ?? point.v;
        if (typeof value !== 'number') continue;
        least = Math.min(least, point.lo ?? value);
        if (!peak || value > peak.value) peak = { value, at: point.t! };
    }
    return peak && { ...peak, steady: peak.value - least <= 1 };
}

/** Stands in for a chart, as tall as the chart and its times. */
function NoTrend({ view }: { view: History }) {
    const words = !view.ready
        ? 'Loading…'
        : Date.parse(view.chart.since ?? '') < Date.parse(view.chart.from ?? '')
          ? 'No readings in this time.'
          : 'Not enough history for a trend yet.';
    return (
        <p className="flex items-center text-[12px] text-fg-subtle" style={{ height: view.chart.height + 20 }}>
            {words}
        </p>
    );
}

/** Round marks of the scale need no decimals. */
const loadOf = (load: number) => (Number.isInteger(load) ? String(load) : formatLoad(load));

/** One lane: how busy or how full it is now, of what, and how it went. From 0 to 100% if nothing else is said. */
function Level({
    name,
    icon,
    percent,
    of,
    amount,
    extra = false,
    says,
    notes = [],
    view,
    pick,
    last = false,
    limit,
    limitsHref,
    tone,
}: {
    name: string;
    icon: IconName;
    percent: number | null | undefined;
    /** A number that is no share: how it is written, and where it is full. */
    of?: { format: (value: number) => string; full?: number | null; words: string };
    amount?: string;
    /** A phone shows the amount only with the table. */
    extra?: boolean;
    /** What the readings mean. Without it: the highest one. */
    says?: string;
    /** More numbers, for who asks for the table. One that matters now shows always. */
    notes?: Array<{ text: string; matters: boolean }>;
    view: History;
    pick: Reading;
    /** The lowest lane has the times of all of them. */
    last?: boolean;
    limit?: number | null;
    limitsHref?: string;
    tone: Tone;
}) {
    const points = view.points(pick);
    const [stop, setStop] = useState<StopReading | null>(null);
    const then = view.chart.table ? null : stop;
    const enough = points.filter((point) => typeof point.v === 'number').length >= 2;
    const peak = enough ? peakOf(view.readings?.(pick) ?? points) : null;
    const format = of?.format ?? formatPercent;
    const most = of ? of.full : limit;
    const steady = peak?.steady && !of;
    const highest = !peak ? '' : steady ? 'Steady' : `Peak ${format(peak.value)}, ${view.time(peak.at)}`;
    const near = Boolean(most) && ((peak?.value ?? 0) >= most! || (percent ?? 0) >= most! - (of ? most! * 0.1 : NEAR));
    const more = notes.filter((note) => note.matters || view.chart.table);
    const alert = of ? of.words : limit ? `Alert at ${formatPercent(limit)}` : '';
    return (
        <div
            className={cn(
                'min-w-0 gap-x-4 px-4',
                // The lanes stand under each other on one time, so a peak in one is seen beside the others.
                view.chart.table
                    ? 'flex flex-col gap-y-3 py-3.5'
                    : 'grid grid-cols-[6.5rem_minmax(0,1fr)] items-center gap-y-1 py-2.5 md:grid-cols-[8.5rem_minmax(0,1fr)_7rem]',
            )}
        >
            <div className="relative min-w-0">
                <h3 className="flex items-center gap-1.5 text-ui text-fg-muted">
                    <Icon name={icon} size={14} className="shrink-0" />
                    {name}
                </h3>
                <p className={cn('mt-0.5 flex min-w-0 flex-wrap items-baseline gap-x-2', then && 'opacity-0')}>
                    <span
                        className={cn(
                            'display nums text-[22px] leading-8',
                            tone === 'neutral' ? 'text-fg' : toneText[tone],
                        )}
                    >
                        {typeof percent === 'number' ? <Roll value={percent} text={format(percent)} /> : 'Not measured'}
                    </span>
                    {amount && (
                        <span
                            className={cn('nums text-ui text-fg-muted', extra && !view.chart.table && 'max-sm:hidden')}
                        >
                            {amount}
                        </span>
                    )}
                </p>
                {then && (
                    <p
                        aria-hidden="true"
                        className="display nums absolute bottom-0 left-0 text-[22px] leading-8 whitespace-nowrap text-fg"
                        style={{ top: '1.25rem' }}
                    >
                        {then.value === undefined ? 'No data' : format(then.value)}
                    </p>
                )}
            </div>
            {enough ? (
                <LineChart
                    key={view.chart.every}
                    {...view.chart}
                    axis={last ? view.chart.axis : undefined}
                    points={points}
                    label={[
                        `${name}, ${rangeWords[view.chart.range as ServerRange].toLowerCase()}: now ${typeof percent === 'number' ? format(percent) : 'not measured'}`,
                        highest,
                        alert,
                    ]
                        .filter(Boolean)
                        .join('. ')}
                    valueRoom={4}
                    yMin={0}
                    yMax={of ? ((peak?.value ?? 0) <= (of.full ?? 0) ? of.full! : undefined) : 100}
                    yAtLeast={of?.full ?? undefined}
                    tone={lineTone[tone]}
                    threshold={near ? { value: most!, tone: 'bad' } : undefined}
                    format={format}
                    onStop={setStop}
                />
            ) : (
                <NoTrend view={view} />
            )}
            <div
                className={cn(
                    'col-span-full flex flex-wrap items-baseline justify-between gap-x-2 gap-y-0.5 text-[12px] leading-[18px] text-fg-muted',
                    view.chart.table ? 'mt-auto' : 'md:col-span-1 md:flex-col md:items-stretch md:text-right',
                    // On a phone the table has the peaks and limits. The chart says it when one is close.
                    !view.chart.table && !near && !says && more.length === 0 && 'max-sm:hidden',
                )}
            >
                <p className="nums relative min-w-0">
                    <span className={cn(then?.high !== undefined && 'opacity-0')}>{says || highest}</span>
                    {then?.high !== undefined && (
                        <span
                            aria-hidden="true"
                            className="absolute top-0 left-0 whitespace-nowrap text-fg md:right-0 md:left-auto"
                        >
                            Highest {format(then.high)}
                        </span>
                    )}
                </p>
                {alert && (
                    <span className={cn('nums', view.chart.table ? 'ml-auto' : 'max-md:ml-auto')}>
                        {near && (
                            <i
                                aria-hidden="true"
                                className="mr-1.5 inline-block w-3.5 border-t border-dashed border-danger-fg align-middle"
                            />
                        )}
                        {limitsHref ? (
                            <Link href={limitsHref} className="tap-compact hover:text-fg hover:underline">
                                {alert}
                            </Link>
                        ) : (
                            alert
                        )}
                    </span>
                )}
                {more.length > 0 && <p className="nums basis-full">{more.map((note) => note.text).join(' · ')}</p>}
            </div>
        </div>
    );
}

const plain = (tone: ReturnType<typeof meterTone>): Tone => (tone === 'ok' ? 'neutral' : tone);

const outOf = (use: string) => use.replace(/\s\/\s/, ' of ');

export function NotMeasured() {
    return (
        <Card
            as="section"
            aria-labelledby="health-title"
            className="flex flex-wrap items-center gap-x-4 gap-y-2.5 px-4 py-3"
        >
            <Icon name="cpu" size={18} className="shrink-0 text-fg-subtle" />
            <div className="min-w-0 flex-1 basis-56">
                <h2 id="health-title" className="text-title text-fg">
                    CPU, memory and disk are not measured yet
                </h2>
                <p className="text-[12.5px] text-fg-muted">
                    They appear shortly after the server is ready, then every five minutes.
                </p>
            </div>
            <Button
                variant="default"
                size="sm"
                onClick={() => router.reload({ only: ['metrics', 'server', 'disk'] })}
                className="ml-auto"
            >
                Refresh readings
            </Button>
        </Card>
    );
}

/** How busy and how full the server is: three levels on one scale and one time. */
export function Usage({
    serverId,
    metrics,
    disk,
    week,
    limits,
    manage,
    range,
    setRange,
    weekFailed,
    retryWeek,
    said,
}: {
    serverId: string;
    metrics: ServerMetrics;
    disk?: DiskOutlook | null;
    week?: MetricsWeek;
    limits?: ServerShowPageProps['metric_limits'];
    manage: boolean;
    /** What the sentence on top speaks of already. */
    said: 'old' | 'disk' | null;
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
            typeof m.cpu_percent === 'number' && `CPU ${formatPercent(m.cpu_percent)}`,
            typeof m.mem_used_percent === 'number' && `memory ${formatPercent(m.mem_used_percent)}`,
            typeof m.disk_used_percent === 'number' && `disk ${formatPercent(m.disk_used_percent)}`,
        ].filter(Boolean);
        if (readings.length > 0) announce(`New readings: ${readings.join(', ')}.`);
    }, [m]);
    const roomy = useRoomy();
    const view = historyOf(metrics, week, range, table, roomy ? CHART_H : PHONE_CHART_H);
    const stale = isStale(m.captured_at);
    const shared = { view, limitsHref: manage ? `${tabHref(serverId, 'settings')}#limits` : undefined };

    const loads = [
        ['5', m.load_5m],
        ['15', m.load_15m],
    ].flatMap(([minutes, load]) => (typeof load === 'number' ? [`${minutes}\u00a0min\u00a0${formatLoad(load)}`] : []));

    const own = m.home_same_fs === false;
    const onHome = own && (m.home_used_percent ?? 0) > (m.root_used_percent ?? 0);
    const [used, total, percent, places] = onHome
        ? [m.home_used_bytes, m.home_total_bytes, m.home_used_percent, m.home_inodes_used_percent]
        : [m.root_used_bytes, m.root_total_bytes, m.root_used_percent, m.root_inodes_used_percent];
    const other = onHome
        ? `/ ${formatPercent(m.root_used_percent)} used, ${formatBytes(m.root_free_bytes)} free`
        : `/home ${formatPercent(m.home_used_percent)} used, ${formatBytes(m.home_free_bytes)} free`;

    return (
        <Card as="section" aria-labelledby="health-title" className="flex flex-col">
            <CardHeader
                id="health-title"
                title="Usage"
                beside
                className="mb-0 max-sm:gap-y-2.5 max-sm:[&>div]:basis-full max-sm:[&_[role=toolbar]]:flex-1 max-sm:[&_[role=toolbar]>button]:flex-1"
                description={
                    <>
                        <Time
                            at={m.captured_at}
                            mode={stale && said === 'old' ? 'datetime' : undefined}
                            prefix={stale ? 'last measured ' : 'measured '}
                            className={stale && said !== 'old' ? 'font-medium text-attention-fg' : undefined}
                        />
                        {range === '7d' && week?.since && Date.parse(week.since) > Date.parse(week.from) + HOUR && (
                            <> · first reading {formatDateTime(week.since)}</>
                        )}
                    </>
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
            {stale && said !== 'old' && (
                // A phone says it once: in the time beside the title.
                <p className="border-t border-attention-line bg-attention-muted px-4 py-2 text-[12.5px] text-attention-fg max-sm:hidden">
                    Sokmo couldn’t measure this server for a while, so these numbers may be out of date.
                </p>
            )}
            {range === '7d' && weekFailed && <WeekFailed retry={retryWeek} />}
            <ChartsTogether>
                <div
                    className={cn(
                        'grid flex-1 grid-cols-1 divide-y divide-line-muted',
                        table && 'md:grid-cols-2 xl:grid-cols-4 md:divide-x md:divide-y-0',
                    )}
                >
                    <Level
                        {...shared}
                        name="Load"
                        icon="bolt"
                        percent={m.load_1m}
                        of={{ format: loadOf, full: m.cpus, words: m.cpus ? plural(m.cpus, 'core') : '' }}
                        amount={loads.join(' · ')}
                        extra
                        pick="load_1m"
                        limitsHref={undefined}
                        tone={plain(meterTone(m.cpu_percent))}
                    />
                    <Level
                        {...shared}
                        name="CPU"
                        icon="cpu"
                        percent={m.cpu_percent}
                        pick="cpu_percent"
                        limit={limits?.cpu}
                        tone={plain(meterTone(m.cpu_percent))}
                    />
                    <Level
                        {...shared}
                        name="Memory"
                        icon="memory"
                        percent={m.mem_used_percent}
                        amount={
                            typeof m.mem_used_bytes === 'number' && typeof m.mem_total_bytes === 'number'
                                ? outOf(formatMemoryUse([m.mem_used_bytes, m.mem_total_bytes]))
                                : undefined
                        }
                        notes={
                            m.swap_total_bytes === 0
                                ? [{ text: 'No swap', matters: false }]
                                : typeof m.swap_used_bytes === 'number'
                                  ? [
                                        {
                                            text: `Swap ${formatMemory(m.swap_used_bytes)} of ${formatMemory(m.swap_total_bytes)}`,
                                            matters: (m.swap_used_percent ?? 0) >= 50,
                                        },
                                    ]
                                  : []
                        }
                        pick="mem_used_percent"
                        limit={limits?.memory}
                        tone={plain(meterTone(m.mem_used_percent))}
                    />
                    <Level
                        {...shared}
                        name={own ? `Disk ${onHome ? '/home' : '/'}` : 'Disk'}
                        icon="disk"
                        percent={percent}
                        amount={
                            typeof used === 'number' && typeof total === 'number'
                                ? outOf(formatDiskUse([used, total]))
                                : undefined
                        }
                        says={said === 'disk' ? undefined : diskSays(disk, total)}
                        notes={[
                            ...(own ? [{ text: other, matters: true }] : []),
                            ...(typeof places === 'number'
                                ? [
                                      {
                                          text: `${formatPercent(places)} of the places for files (inodes) used`,
                                          matters: places >= 80,
                                      },
                                  ]
                                : []),
                        ]}
                        last
                        pick="disk_used_percent"
                        limit={limits?.disk}
                        tone={disk?.almost_full ? 'bad' : plain(meterTone(percent))}
                    />
                </div>
            </ChartsTogether>
        </Card>
    );
}

function WeekFailed({ retry }: { retry: () => void }) {
    return (
        <p className="border-t border-line px-4 py-2.5 text-[12px] text-fg-muted">
            Couldn’t load the last 7 days.{' '}
            <button type="button" onClick={retry} className="tap-compact text-accent-fg hover:underline">
                Try again
            </button>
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
