import type { IconSource } from '@/components/Icon';
import { Link } from '@inertiajs/react';
import { useLayoutEffect, useRef, useState, type ReactNode } from 'react';

import { Card, CardHeader } from '@/components/Card';
import { Change } from '@/components/Change';
import { Bars, LineChart } from '@/components/charts';
import { Figure } from '@/components/Figure';
import { Time } from '@/components/Time';
import { changeInHour, type AnswerChange } from '@/lib/change';
import { cn } from '@/lib/cn';
import { calendarDay, formatDuration, formatLatency, formatNumber, plural } from '@/lib/format';
import type { DiaryEntry } from '@/types/models';
import type { AnswerTimes, DeployDay } from '@/types/pages';

const HEIGHT = 92;
/** The line below a chart: when it begins and ends. */
const AXIS = 22;

/** A chart with its axis, as tall as the card beside it leaves room for. */
function Plot({ children }: { children: (height: number) => ReactNode }) {
    const box = useRef<HTMLDivElement>(null);
    const [height, setHeight] = useState(HEIGHT);
    useLayoutEffect(() => {
        const element = box.current;
        if (!element || typeof ResizeObserver === 'undefined') return;
        const measure = () => setHeight(Math.max(HEIGHT, element.clientHeight - AXIS));
        measure();
        const observer = new ResizeObserver(measure);
        observer.observe(element);
        return () => observer.disconnect();
    }, []);
    return (
        // The chart lies over the box, so that it follows its height and never sets it.
        <div ref={box} className="relative flex-1" style={{ minHeight: HEIGHT + AXIS }}>
            <div className="absolute inset-x-0 bottom-0">{children(height)}</div>
        </div>
    );
}

export function Trend({
    id,
    icon,
    title,
    range,
    figure,
    note,
    change,
    foot,
    empty = false,
    children,
}: {
    id: string;
    icon: IconSource;
    title: string;
    /** At the right of the title, where a card with a `change` has that. */
    range?: string;
    figure: ReactNode;
    note?: ReactNode;
    /** How the figure moved, when the panel keeps what it was before. */
    change?: AnswerChange | null;
    /** The one that stands out, in a line under the chart. */
    foot?: ReactNode;
    /** There is nothing to draw: on a phone the sentence for it is all there is. */
    empty?: boolean;
    children: ReactNode;
}) {
    return (
        <Card as="section" aria-labelledby={id} className={cn('flex flex-col', !foot && 'pb-3.5')}>
            <CardHeader
                id={id}
                icon={icon}
                title={title}
                description={range}
                beside
                actions={change && <Change change={change} />}
            />
            <Figure value={figure} name={note} className={cn('px-4 pb-3', empty && 'max-sm:hidden')} />
            <div className="flex flex-1 flex-col px-4">{children}</div>
            {foot && (
                <p className="mt-3 flex items-center gap-2 border-t border-line px-4 py-2.5 text-[12px] leading-[18px] text-fg-muted">
                    {foot}
                </p>
            )}
        </Card>
    );
}

/** Where a chart would be, while there is nothing to draw. */
function Quiet({ children }: { children: ReactNode }) {
    return (
        <p
            className="grid flex-1 place-items-center rounded-md border border-dashed border-line px-4 text-center text-[12px] text-pretty text-fg-muted max-sm:min-h-0! max-sm:place-items-start max-sm:border-0 max-sm:px-0 max-sm:text-left max-sm:text-ui"
            style={{ minHeight: HEIGHT + AXIS }}
        >
            {children}
        </p>
    );
}

const Loading = () => <div className="flex-1 rounded-md bg-hover" style={{ minHeight: HEIGHT + AXIS }} />;

/** Each point of the hour has the checks of two minutes. */
const POINT = 120_000;

/** With fewer sites the slowest 5% is not even one answer. */
const SHARES_FROM = 10;

/** The slowest 5% is worth a band only with enough sites. */
export function AnswerTimeCard({ times, sites, foot }: { times?: AnswerTimes; sites: number; foot?: ReactNode }) {
    const typical = times?.typical ?? null;
    const shares = sites >= SHARES_FROM;
    const points = times?.points ?? [];
    // The newest point has only just begun.
    const unasked = points.length - 1 - points.findLastIndex((point) => point.checks > 0);
    const silent = unasked > 1 ? `no checks for ${formatDuration(unasked * POINT)}` : '';
    return (
        <Trend
            id="answers-title"
            foot={foot}
            icon="clock"
            title="Answer time"
            change={times && !silent ? changeInHour(times) : null}
            empty={Boolean(times) && typical === null}
            figure={typical === null ? (times ? 'None' : ' ') : formatLatency(Math.round(typical))}
            note={
                typical !== null &&
                ['typical, last hour', silent || (shares && 'band to the slowest 5%')].filter(Boolean).join(', ')
            }
        >
            {!times ? (
                <Loading />
            ) : typical === null ? (
                <Quiet>No site answered a check in the last hour.</Quiet>
            ) : (
                <Plot>
                    {(height) => (
                        <LineChart
                            points={points.map((point) => ({
                                t: point.at,
                                v: point.typical,
                                lo: shares ? point.typical : null,
                                hi: shares ? point.slowest : null,
                                missing: point.checks > 0 ? 'no answer' : 'no check',
                                fault: point.checks > 0,
                                status: point.failed > 0 ? `${plural(point.failed, 'check')} failed` : undefined,
                            }))}
                            label={`Typical answer time in the last hour, ${formatLatency(Math.round(typical))}`}
                            high={shares ? 'slowest 5% over' : undefined}
                            height={height}
                            yMin={0}
                            yAtLeast={100}
                            grid
                            format={(ms) => formatLatency(Math.round(ms))}
                            every={POINT}
                            since={points.find((point) => point.checks > 0)?.at}
                            axis="time"
                        />
                    )}
                </Plot>
            )}
        </Trend>
    );
}

export function DeploysCard({ days, foot }: { days: DeployDay[]; foot?: ReactNode }) {
    const today = days.at(-1);
    const count = today ? today.succeeded + today.went_back + today.failed : 0;
    const any = (part: 'succeeded' | 'went_back' | 'failed') => days.some((day) => day[part] > 0);
    const notes = [
        today?.went_back && `${formatNumber(today.went_back)} went back`,
        today?.failed && `${formatNumber(today.failed)} failed`,
    ].filter(Boolean);
    const legend = [
        any('went_back') && { name: 'went back', colour: 'bg-cell-warn' },
        any('failed') && { name: 'failed', colour: 'bg-cell-bad' },
    ].filter((entry) => entry !== false);
    const empty = !any('succeeded') && legend.length === 0;
    return (
        <Trend
            id="deploys-title"
            foot={foot}
            empty={empty}
            icon="release"
            title="Deployments"
            range={`${days.length} days`}
            figure={count > 0 ? `${formatNumber(count)} today` : 'None today'}
            note={notes.join(', ')}
        >
            {empty ? (
                <Quiet>No deploy in the last {days.length} days.</Quiet>
            ) : (
                <Plot>
                    {(height) => (
                        <Bars
                            data={days.map((day) => ({
                                id: day.date,
                                label: calendarDay(day.date),
                                parts: [
                                    { value: day.succeeded, tone: 'neutral', name: 'live' },
                                    ...(any('failed')
                                        ? [{ value: day.failed, tone: 'bad' as const, name: 'failed' }]
                                        : []),
                                    ...(any('went_back')
                                        ? [{ value: day.went_back, tone: 'warn' as const, name: 'went back' }]
                                        : []),
                                ],
                            }))}
                            label={`Deploys a day in the last ${days.length} days, ${formatNumber(count)} today`}
                            height={height - 21}
                            scale={(top) => `${formatNumber(top)} a day`}
                            gap={4}
                            axis={[
                                calendarDay(days[0].date),
                                <span key="legend" className="flex gap-3">
                                    {legend.map(({ name, colour }) => (
                                        <span key={name} className="flex items-center gap-1.5">
                                            <i aria-hidden="true" className={cn('size-2 rounded-[2px]', colour)} />
                                            {name}
                                        </span>
                                    ))}
                                </span>,
                                'today',
                            ]}
                        />
                    )}
                </Plot>
            )}
        </Trend>
    );
}

export function LatestCard({ entries, className }: { entries: DiaryEntry[]; className?: string }) {
    return (
        <Card as="section" aria-labelledby="latest-title" className={cn('flex flex-col pb-2', className)}>
            <CardHeader
                id="latest-title"
                icon="diary"
                title="Latest"
                actions={
                    <Link href="/audit" className="tap-compact text-accent-fg hover:underline">
                        Open the Diary
                    </Link>
                }
            />
            {entries.length === 0 ? (
                <p className="px-4 py-2 text-ui text-fg-muted">Nothing happened yet.</p>
            ) : (
                <ol>
                    {entries.map((entry) => (
                        <li
                            key={entry.id}
                            className="relative flex items-baseline gap-4 px-4 py-[7px] text-[12.5px] pointer-coarse:py-3.5 leading-[1.4] transition-colors duration-100 has-[a]:hover:bg-hover"
                        >
                            <p
                                title={`${entry.actor_name} ${entry.text}`}
                                className="line-clamp-2 min-w-0 flex-1 text-fg-2 [overflow-wrap:anywhere]"
                            >
                                <b className="font-medium text-fg">{entry.actor_name}</b>{' '}
                                {entry.target_url ? (
                                    <Link href={entry.target_url} className="stretch-link">
                                        {entry.text}
                                    </Link>
                                ) : (
                                    entry.text
                                )}
                            </p>
                            <Time at={entry.time} mode="short" className="shrink-0 text-[12px] text-fg-muted" />
                        </li>
                    ))}
                </ol>
            )}
        </Card>
    );
}
