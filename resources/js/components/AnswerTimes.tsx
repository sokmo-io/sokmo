import { useState, type CSSProperties, type ReactNode } from 'react';

import { Card, CardHeader, CardBody } from '@/components/Card';
import { Change } from '@/components/Change';
import { LineChart, RangeControl, TableToggle, type ChartMark, type LinePoint } from '@/components/charts';
import { CheckBars } from '@/components/site/CheckBars';
import { SiteNow } from '@/components/site/SiteNow';
import { useNow } from '@/hooks/useNow';
import { useOnDemand } from '@/hooks/useOnDemand';
import { usePersistentChoice } from '@/hooks/usePersistentChoice';
import { announce } from '@/lib/announce';
import { answersNow } from '@/lib/answersNow';
import { formatDateTime, formatLatency, formatNumber, formatTime, plural, shortSha } from '@/lib/format';
import { inLastHour, markDeploys, passed } from '@/lib/health';
import type { DeploymentRow, HealthCheck, SiteAnswerTimes, SiteStatus } from '@/types/models';

const ranges = ['1h', '24h', '7d', '30d'] as const;
type AnswerRange = (typeof ranges)[number];

const HOUR = 3_600_000;
const HEIGHT = 112;
const words: Record<AnswerRange, string> = {
    '1h': 'the last hour',
    '24h': 'the last 24 hours',
    '7d': 'the last 7 days',
    '30d': 'the last 30 days',
};
const props: Record<AnswerRange, string | undefined> = {
    '1h': undefined,
    '24h': 'answers_day',
    '7d': 'answers_week',
    '30d': 'answers_month',
};

/** The range on show, and the prop that a poll has to bring for it. */
export function useAnswerRange(day: SiteAnswerTimes) {
    const [saved, save] = usePersistentChoice('sokmo:answer-range', ranges, '1h');
    // On the first day there are only a few hours yet, but the last hour has its checks.
    const [early, setEarly] = useState(() => !drawn(day));
    // Here and not in the card, because the card has another place while the site is down.
    const [table, setTable] = useState(false);
    const range: AnswerRange = early && saved === '24h' ? '1h' : saved;
    return {
        range,
        prop: props[range],
        table,
        setTable,
        setRange: (next: AnswerRange) => {
            setEarly(false);
            save(next);
            announce(`The chart shows ${words[next]}.`);
        },
    };
}

function markOf(
    at: string,
    sha: string | null | undefined,
    count: number,
    back: boolean,
    time: (at: string) => string = formatTime,
): ChartMark {
    const deploy = count > 1 ? `${formatNumber(count)} deploys, last ${shortSha(sha)}` : `Deploy ${shortSha(sha)}`;
    return { at, back, label: `${deploy}${back ? ' went back' : ''} · ${time(at)}` };
}

/** How fast the site answered its health checks, with the deploys that may have changed it. */
export function AnswerTimes({
    path,
    status,
    pulse,
    deployments,
    day,
    week,
    month,
    view: { range, prop, setRange, table, setTable },
}: {
    path: string;
    status: SiteStatus;
    pulse: HealthCheck[];
    deployments: DeploymentRow[];
    day: SiteAnswerTimes;
    week?: SiteAnswerTimes;
    month?: SiteAnswerTimes;
    view: ReturnType<typeof useAnswerRange>;
}) {
    const kept = { '1h': undefined, '24h': day, '7d': week, '30d': month }[range];
    const { failed, retry } = useOnDemand(prop, range === '1h' || kept !== undefined);

    const checks = inLastHour(pulse, day.at);
    let note: ReactNode;
    let chart: ReactNode;
    if (range === '1h') {
        note = checks.length > 0 && `${table ? 'Every' : 'Each bar is one'} check of ${path}, about one each minute.`;
        chart = (
            <LastHour path={path} checks={checks} deployments={deployments} at={day.at} table={table}>
                {pulse.length > 0 ? 'No checks in the last hour.' : 'Each check becomes a bar here.'}
            </LastHour>
        );
    } else if (kept) {
        note = drawn(kept) && (
            <>
                Typical, with a band up to the slowest 5%.{' '}
                {kept.every > 3600 ? 'A point is 6 hours.' : 'A point is an hour.'} {keptSince(kept)}
            </>
        );
        chart = <Kept times={kept} range={range} table={table} />;
    } else {
        chart = (
            <Quiet>
                {failed ? (
                    <>
                        Couldn’t load {words[range]}.{' '}
                        <button type="button" onClick={retry} className="tap-compact text-accent-fg hover:underline">
                            Try again
                        </button>
                    </>
                ) : (
                    'Loading…'
                )}
            </Quiet>
        );
    }
    const now = answersNow({ status, pulse, day, now: useNow(30_000) });
    return (
        <Card as="section" aria-labelledby="answers-title" className="@container">
            <CardHeader
                id="answers-title"
                title="Answer time"
                icon="clock"
                actions={now.state === 'answers' && now.change && <Change change={now.change} />}
            />
            <CardBody className="grid grid-cols-1 gap-x-8 gap-y-4 @min-[44rem]:grid-cols-[212px_minmax(0,1fr)]">
                <SiteNow now={now} path={path} />
                <div className="min-w-0">
                    {/* It stays while the chart below it changes, so the pressed range keeps the focus. */}
                    <div className="mb-4 flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
                        <p className="min-w-0 flex-1 basis-60 text-[12px] leading-4 text-pretty text-fg-muted max-sm:order-last max-sm:basis-full">
                            {note}
                        </p>
                        <div className="flex items-center gap-2">
                            <RangeControl label="Answer time" options={ranges} value={range} onChange={setRange} />
                            <TableToggle on={table} onChange={setTable} />
                        </div>
                    </div>
                    {chart}
                </div>
            </CardBody>
        </Card>
    );
}

/** As tall as the chart with its axis and note, so that nothing below moves. A phone has no room for that. */
function Quiet({ children }: { children: ReactNode }) {
    return (
        <p
            className="flex items-center text-[12px] leading-normal text-fg-muted sm:min-h-(--chart)"
            style={{ '--chart': `${HEIGHT + 16}px` } as CSSProperties}
        >
            <span>{children}</span>
        </p>
    );
}

const hourBefore = (at: string) => new Date(Date.parse(at) - HOUR).toISOString();

function LastHour({
    path,
    checks,
    deployments,
    at,
    table,
    children,
}: {
    path: string;
    checks: HealthCheck[];
    deployments: DeploymentRow[];
    at: string;
    table: boolean;
    /** What stands here without checks. */
    children: ReactNode;
}) {
    if (checks.length === 0) return <Quiet>{children}</Quiet>;
    // One that failed before it touched the live release changed nothing for a visitor.
    const touched = deployments.flatMap(({ sha, live_at, went_back_at }) => {
        const moment = went_back_at ?? live_at;
        if (!moment || Date.parse(moment) < Date.parse(hourBefore(at))) return [];
        return [markOf(moment, sha, 1, Boolean(went_back_at))];
    });
    const marked = markDeploys(checks, touched.reverse());
    if (!table) return <CheckBars checks={marked} path={path} height={HEIGHT - 6} />;
    const points: LinePoint[] = marked.map((check) => ({
        t: check.checked_at,
        v: passed(check) ? check.response_ms : null,
        status: check.status_code ? `HTTP ${check.status_code}` : undefined,
        missing: check.status_code ? 'failed' : 'no answer',
        fault: true,
        deploy: check.deploy,
    }));
    const good = points.filter((point) => typeof point.v === 'number').length;
    return (
        <LineChart
            label={`Answer time of ${plural(checks.length, 'check')} in the last hour, ${formatNumber(good)} good`}
            points={points}
            format={formatLatency}
            height={HEIGHT}
            grid
            yMin={0}
            yAtLeast={100}
            padTop={14}
            range="1h"
            axis="time"
            from={hourBefore(at)}
            to={at}
            since={checks[0].checked_at}
            table={table}
        />
    );
}

const answeredSteps = (times: SiteAnswerTimes) => times.steps.filter((step) => step.typical !== undefined);
/** Two points are no line. */
const drawn = (times: SiteAnswerTimes) => answeredSteps(times).length >= 3;

function keptSince({ since, from }: SiteAnswerTimes) {
    return since && Date.parse(since) > Date.parse(from) ? `Kept since ${formatDateTime(since)}.` : undefined;
}

function Kept({ times, range, table }: { times: SiteAnswerTimes; range: AnswerRange; table: boolean }) {
    const every = times.every * 1000;
    const start = Date.parse(times.from);
    const checks = times.steps.reduce((sum, step) => sum + step.checks, 0);
    const good = answeredSteps(times);
    if (!drawn(times)) {
        return (
            <Quiet>
                {checks === 0
                    ? `No checks in ${words[range]}.`
                    : good.length === 0
                      ? `None of ${plural(checks, 'check')} in ${words[range]} got a good answer.`
                      : `Typically ${formatLatency(good.at(-1)!.typical)}, from ${plural(checks, 'check')}. The chart needs answers from ${times.every > 3600 ? 'three quarters of a day' : 'three hours'}.`}{' '}
                {keptSince(times)}
            </Quiet>
        );
    }
    const points: LinePoint[] = times.steps.map((step, i) => ({
        t: new Date(start + i * every).toISOString(),
        v: step.typical,
        lo: step.slowest === undefined ? null : step.typical,
        hi: step.slowest,
        status: step.checks
            ? `${plural(step.checks, 'check')}${step.failed ? `, ${formatNumber(step.failed)} failed` : ''}`
            : undefined,
        missing: step.checks ? 'no good answer' : 'no checks',
        fault: step.checks > 0,
    }));
    return (
        <LineChart
            key={every}
            className="animate-fade-in"
            label={`Typical answer time in ${words[range]}, last ${formatLatency(good.at(-1)!.typical)}`}
            points={points}
            high="slowest 5% over"
            format={formatLatency}
            height={HEIGHT}
            grid
            yMin={0}
            yAtLeast={100}
            padTop={14}
            range={range}
            axis="time"
            from={times.from}
            to={times.at}
            since={times.since}
            every={every}
            gap={2.5 * 60_000}
            marks={times.deploys.map((deploy) =>
                markOf(deploy.at, deploy.sha, deploy.count, deploy.went_back, formatDateTime),
            )}
            table={table}
        />
    );
}
