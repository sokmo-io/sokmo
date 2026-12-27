import { Bars } from '@/components/charts';
import { formatLatency, formatNumber, formatTime } from '@/lib/format';
import { passed, type ChartCheck } from '@/lib/health';

/** A few bars stay slim, in px. */
const WIDEST = 40;
const GAP = 3;

/** One bar for each check of the last hour: its height is the answer time, and one that failed is red to the top. */
export function CheckBars({ checks, path, height }: { checks: ChartCheck[]; path: string; height: number }) {
    const good = checks.filter(passed).length;
    const ends = [formatTime(checks[0]?.checked_at), formatTime(checks.at(-1)?.checked_at)];
    return (
        // The times below a few bars stand no wider than the bars, but two of them need this much room.
        <div style={{ maxWidth: Math.max(2, checks.length) * (WIDEST + GAP) - GAP }}>
            <Bars
                height={height}
                gap={GAP}
                barMax={WIDEST}
                label={`${formatNumber(good)} of ${formatNumber(checks.length)} checks answered ok`}
                format={formatLatency}
                data={checks.map((check) => ({
                    id: check.checked_at,
                    label: String(check.status_code),
                    detail: `${path} · ${check.status_code || 'No answer'} · ${formatTime(check.checked_at)}`,
                    deploy: check.deploy,
                    parts: [
                        {
                            value: check.response_ms ?? 0,
                            tone: passed(check) ? 'ok' : 'bad',
                            name: passed(check) ? 'OK' : 'Failed',
                            display: check.response_ms == null ? 'time not known' : undefined,
                        },
                    ],
                    fullHeight: !passed(check),
                }))}
                axis={
                    checks.length === 1
                        ? [ends[0]]
                        : [ends[0], checks.some((check) => check.deploy) ? 'Ticks mark deploys' : '', ends[1]]
                }
            />
        </div>
    );
}
