import { useState, type CSSProperties, type ReactNode } from 'react';

import { Card, CardHeader } from '@/components/Card';
import { LineChart, RangeControl, TableToggle, type ChartMark, type LinePoint } from '@/components/charts';
import { useOnDemand } from '@/hooks/useOnDemand';
import { usePersistentChoice } from '@/hooks/usePersistentChoice';
import { announce } from '@/lib/announce';
import { formatDateTime, formatLatency, formatNumber, formatTime, plural, shortSha } from '@/lib/format';
import { passed } from '@/lib/health';
import { wentLive } from '@/lib/status';
import type { DeploymentRow, HealthCheck, SiteAnswerTimes } from '@/types/models';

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

const answered = (times: SiteAnswerTimes) => times.steps.filter((step) => step.typical !== undefined).length;

/** The range on show, and the prop that a poll has to bring for it. */
export function useAnswerRange(day: SiteAnswerTimes) {
    const [saved, save] = usePersistentChoice('sokmo:answer-range', ranges, '24h');
    // On the first day there are only a few hours yet, but the last hour has its checks.
    const [early, setEarly] = useState(() => answered(day) < 3);
    const range: AnswerRange = early && saved === '24h' ? '1h' : saved;
    return {
        range,
        prop: props[range],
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
    pulse,
    deployments,
    day,
    week,
    month,
    view: { range, prop, setRange },
}: {
    path: string;
    pulse: HealthCheck[];
    deployments: DeploymentRow[];
    day: SiteAnswerTimes;
    week?: SiteAnswerTimes;
    month?: SiteAnswerTimes;
    view: ReturnType<typeof useAnswerRange>;
}) {
    const [table, setTable] = useState(false);
    const kept = { '1h': undefined, '24h': day, '7d': week, '30d': month }[range];
    const { failed, retry } = useOnDemand(prop, range === '1h' || kept !== undefined);

    let body: ReactNode;
    if (range === '1h') {
        body = <LastHour path={path} pulse={pulse} deployments={deployments} at={day.at} table={table} />;
    } else if (kept) {
        body = <Kept times={kept} range={range} table={table} />;
    } else {
        body = (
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
    return (
        <Card as="section" aria-labelledby="answers-title">
            <CardHeader
                id="answers-title"
                title="Answer time"
                icon="clock"
                actions={
                    <>
                        <RangeControl label="Answer time" options={ranges} value={range} onChange={setRange} />
                        <TableToggle on={table} onChange={setTable} />
                    </>
                }
            />
            <div className="px-4 pt-3 pb-4">{body}</div>
        </Card>
    );
}

/** As tall as the chart with its axis and note, so that nothing below moves. A phone has no room for that. */
function Quiet({ children }: { children: ReactNode }) {
    return (
        <p
            className="flex items-center text-[12px] leading-normal text-fg-muted sm:min-h-(--chart)"
            style={{ '--chart': `${HEIGHT + 42}px` } as CSSProperties}
        >
            <span>{children}</span>
        </p>
    );
}

function Note({ children }: { children: ReactNode }) {
    return <p className="mt-2 text-[11.5px] leading-4 text-fg-muted">{children}</p>;
}

function LastHour({
    path,
    pulse,
    deployments,
    at,
    table,
}: {
    path: string;
    pulse: HealthCheck[];
    deployments: DeploymentRow[];
    at: string;
    table: boolean;
}) {
    const from = new Date(Date.parse(at) - HOUR).toISOString();
    const checks = pulse.filter((check) => check.checked_at >= from.slice(0, 19));
    const points: LinePoint[] = checks.map((check) => ({
        t: check.checked_at,
        v: passed(check) ? check.response_ms : null,
        status: check.status_code ? `HTTP ${check.status_code}` : undefined,
        missing: check.status_code ? 'failed' : 'no answer',
        fault: true,
    }));
    const good = points.filter((point) => typeof point.v === 'number').length;
    if (good < 3) {
        return (
            <Quiet>
                {checks.length === 0
                    ? 'No checks in the last hour.'
                    : `${formatNumber(good)} of ${plural(checks.length, 'check')} in the last hour got a good answer. The chart needs three.`}
            </Quiet>
        );
    }
    return (
        <>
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
                from={from}
                to={at}
                since={pulse[0]?.checked_at}
                marks={deployments
                    .filter((deploy) => wentLive(deploy) || deploy.status === 'rolled_back')
                    .map((deploy) => markOf(deploy.created_at, deploy.sha, 1, deploy.status === 'rolled_back'))
                    .reverse()}
                table={table}
            />
            <Note>Every check of {path}, about one each minute.</Note>
        </>
    );
}

function Kept({ times, range, table }: { times: SiteAnswerTimes; range: AnswerRange; table: boolean }) {
    const every = times.every * 1000;
    const start = Date.parse(times.from);
    const checks = times.steps.reduce((sum, step) => sum + step.checks, 0);
    const good = times.steps.filter((step) => step.typical !== undefined);
    const young = times.since && Date.parse(times.since) > start ? times.since : undefined;
    const since = young && `Kept since ${formatDateTime(young)}.`;
    if (good.length < 3) {
        return (
            <Quiet>
                {checks === 0
                    ? `No checks in ${words[range]}.`
                    : good.length === 0
                      ? `None of ${plural(checks, 'check')} in ${words[range]} got a good answer.`
                      : `Typically ${formatLatency(good.at(-1)!.typical)}, from ${plural(checks, 'check')}. The chart needs answers from ${times.every > 3600 ? 'three quarters of a day' : 'three hours'}.`}{' '}
                {since}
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
        <>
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
            <Note>
                Typical, with a band up to the slowest 5%.{' '}
                {times.every > 3600 ? 'A point is 6 hours.' : 'A point is an hour.'} {since}
            </Note>
        </>
    );
}
