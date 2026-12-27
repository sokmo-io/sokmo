import { Card, CardBody, CardHeader } from '@/components/Card';
import { Bars } from '@/components/charts';
import { Kpi, latencyTile } from '@/components/Kpi';
import { Time } from '@/components/Time';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { formatLatency, formatNumber, formatPercent, formatTime, percentDigits, plural, shortSha } from '@/lib/format';
import { passed as ok, type ChartCheck } from '@/lib/health';
import { deploymentLook } from '@/lib/status';
import type { DeploymentRow, HealthCheck } from '@/types/models';

function pct(sorted: number[], q: number): number | null {
    if (sorted.length === 0) return null;
    const i = (sorted.length - 1) * q;
    const lo = Math.floor(i);
    const hi = Math.ceil(i);
    return sorted[lo] + (sorted[hi] - sorted[lo]) * (i - lo);
}

function goodTimes(checks: HealthCheck[]): number[] {
    return checks
        .filter(ok)
        .map((c) => c.response_ms)
        .filter((v) => typeof v === 'number')
        .sort((a, b) => a - b);
}

/**
 * The last checks of /up as E's strip: one bar per check, its height the
 * response time; a failed check is a full-height red bar. Hover or the
 * arrow keys name the check.
 */
export function HealthStrip({ pulse, path, tall = false }: { pulse: ChartCheck[]; path: string; tall?: boolean }) {
    const checks = pulse.slice(-60);
    const times = goodTimes(checks);
    const roomy = useRoomy();

    const good = checks.filter(ok).length;
    const p50 = pct(times, 0.5);
    const p95 = pct(times, 0.95);
    return (
        <Card as="section" aria-labelledby="pulse-title">
            <CardHeader
                id="pulse-title"
                icon="health"
                title="Health"
                beside
                description={
                    <>
                        last {checks.length > 0 ? plural(checks.length, 'check') : 'checks'} of{' '}
                        <code className="font-mono">{path}</code>
                    </>
                }
                actions={
                    <span className="num flex w-full flex-wrap items-center gap-x-4 gap-y-1 text-[12px] text-fg-muted sm:w-auto">
                        {checks.length > 0 && (
                            <span>
                                <b className="font-medium text-fg">{good}</b>/{checks.length} ok
                            </span>
                        )}
                        {p50 !== null && (
                            <span>
                                p50 <b className="font-medium text-fg">{formatLatency(p50)}</b>
                            </span>
                        )}
                        {p95 !== null && (
                            <span>
                                p95 <b className="font-medium text-fg">{formatLatency(p95)}</b>
                            </span>
                        )}
                    </span>
                }
            />
            <CardBody>
                {checks.length === 0 ? (
                    <p className="rounded-md border border-dashed border-line-strong/70 px-3 py-3 text-[12px] text-fg-subtle max-sm:border-0 max-sm:p-0">
                        No checks yet. Sokmo asks {path} every minute once the site serves a release.
                    </p>
                ) : (
                    <Bars
                        height={tall && roomy ? 82 : 44}
                        gap={3}
                        label={`Health checks: ${good} of ${checks.length} answered ok; p95 ${p95 === null ? 'not known' : formatLatency(p95)}`}
                        format={formatLatency}
                        data={checks.map((check) => ({
                            id: check.checked_at,
                            label: String(check.status_code),
                            detail: `${path} · ${check.status_code || 'No answer'} · ${formatTime(check.checked_at)}`,
                            deploy: check.deploy,
                            parts: [
                                {
                                    value: check.response_ms ?? 0,
                                    tone: ok(check) ? 'ok' : 'bad',
                                    name: ok(check) ? 'OK' : 'Failed',
                                    display: check.response_ms == null ? 'time not known' : undefined,
                                },
                            ],
                            fullHeight: !ok(check),
                        }))}
                        axis={[
                            formatTime(checks[0]?.checked_at),
                            checks.some((c) => c.deploy) ? 'Ticks mark deploys' : '',
                            formatTime(checks.at(-1)?.checked_at),
                        ]}
                    />
                )}
            </CardBody>
        </Card>
    );
}

export function SiteKpis({
    pulse,
    latest,
    liveDeploy,
    sha,
    unknown,
}: {
    pulse: HealthCheck[];
    latest?: DeploymentRow;
    liveDeploy?: DeploymentRow;
    unknown?: boolean;
    sha?: string | null;
}) {
    const times = goodTimes(pulse);
    const p95 = pct(times, 0.95);
    const p50 = pct(times, 0.5);
    const good = pulse.filter(ok).length;
    const share = pulse.length ? (good / pulse.length) * 100 : null;
    const latestLook = latest ? deploymentLook(latest) : null;
    return (
        <section aria-label="Site numbers" className="grid grid-cols-2 gap-2 sm:gap-2.5 lg:grid-cols-4">
            {p95 !== null ? (
                <Kpi
                    label="p95 /up"
                    icon="clock"
                    tone={p95 >= 500 ? 'warn' : 'ok'}
                    {...latencyTile(p95)}
                    foot={p50 !== null ? `p50 ${formatLatency(p50)} · last ${formatNumber(pulse.length)}` : undefined}
                />
            ) : (
                <Kpi label="p95 /up" icon="clock" tone="neutral" value={null} foot="no answers yet" />
            )}
            {share !== null ? (
                <Kpi
                    label="Checks ok"
                    icon="health"
                    tone={share >= 99.9 ? 'ok' : share >= 99 ? 'warn' : 'bad'}
                    value={share}
                    format={(value) => percentDigits(value, 1)}
                    exact={formatPercent(share, 2)}
                    unit="%"
                    foot={`${formatNumber(pulse.length - good)} failed · last ${formatNumber(pulse.length)}`}
                />
            ) : (
                <Kpi label="Checks ok" icon="health" tone="neutral" value={null} foot="no checks yet" />
            )}
            {latest && latestLook ? (
                <Kpi
                    label="Last deploy"
                    icon="deploy"
                    tone={
                        latestLook.tone === 'neutral'
                            ? 'neutral'
                            : latestLook.tone === 'done'
                              ? 'neutral'
                              : latestLook.tone
                    }
                    value={<Time at={latest.created_at} />}
                    foot={
                        <>
                            <span
                                className={cn(
                                    latestLook.tone === 'bad' && 'text-danger-fg',
                                    latestLook.tone === 'warn' && 'text-attention-fg',
                                    latestLook.tone === 'info' && 'text-info-fg',
                                )}
                            >
                                {latestLook.label.toLowerCase()}
                            </span>{' '}
                            · {shortSha(latest.sha)}
                        </>
                    }
                />
            ) : (
                <Kpi label="Last deploy" icon="deploy" tone="neutral" value="none" foot="nothing shipped yet" />
            )}
            <Kpi
                label="Release"
                icon="release"
                tone="brand"
                mono
                value={sha ? shortSha(sha) : unknown ? 'unknown' : 'none'}
                foot={
                    liveDeploy ? (
                        <Time at={liveDeploy.created_at} mode="date" prefix="serving since " />
                    ) : sha ? (
                        'current'
                    ) : (
                        ''
                    )
                }
            />
        </section>
    );
}
