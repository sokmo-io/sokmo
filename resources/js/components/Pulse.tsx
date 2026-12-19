import { cn } from '@/lib/cn';
import { timeAgo } from '@/lib/format';
import type { HealthCheck } from '@/types/models';

type Health = 'ok' | 'slow' | 'fail';

function healthOf(check: HealthCheck): Health {
    if (check.status_code >= 200 && check.status_code < 400) {
        return 'ok';
    }
    if (check.status_code >= 400 && check.status_code < 500) {
        return 'slow';
    }
    return 'fail';
}

const barColor: Record<Health, string> = {
    ok: 'bg-success-emphasis',
    slow: 'bg-attention-emphasis',
    fail: 'bg-danger-emphasis',
};

function median(values: number[]): number | null {
    if (values.length === 0) {
        return null;
    }
    const sorted = [...values].sort((a, b) => a - b);
    const middle = Math.floor(sorted.length / 2);
    return sorted.length % 2 ? sorted[middle] : Math.round((sorted[middle - 1] + sorted[middle]) / 2);
}

interface PulseProps {
    checks: HealthCheck[];
    /** Slots to draw; missing checks show as empty slots on the left. */
    slots?: number;
    className?: string;
}

/**
 * The site's heartbeat: one bar per health check, taller when slower,
 * coloured by the answer. A failed check is drawn full height.
 */
export function Pulse({ checks, slots = 60, className }: PulseProps) {
    const recent = checks.slice(-slots);
    const passing = recent.filter((check) => healthOf(check) === 'ok');
    const typical = median(passing.map((check) => check.response_ms));
    const times = passing.map((check) => check.response_ms);
    const fastest = times.length > 0 ? Math.min(...times) : 0;
    const slowest = times.length > 0 ? Math.max(...times) : 0;
    const spread = Math.max(1, slowest - fastest);
    const empty = Math.max(0, slots - recent.length);
    const last = recent.at(-1);

    const summary =
        recent.length === 0
            ? 'No health checks yet.'
            : `${passing.length} of ${recent.length} recent health checks passed` +
              (typical !== null ? `, typical response ${typical} ms` : '') +
              '.';

    return (
        <figure className={cn('flex flex-col gap-2', className)}>
            <div role="img" aria-label={summary} className="flex h-16 items-end gap-[2px]">
                {Array.from({ length: empty }, (_, index) => (
                    <span key={`empty-${index}`} className="h-1 flex-1 rounded-[1px] bg-line-muted" />
                ))}
                {recent.map((check, index) => {
                    const health = healthOf(check);
                    const height =
                        health === 'ok' ? 30 + Math.round(((check.response_ms - fastest) / spread) * 70) : 100;
                    return (
                        <span
                            key={`${check.checked_at}-${index}`}
                            className={cn('flex-1 rounded-[1px]', barColor[health], health === 'ok' && 'opacity-80')}
                            style={{ height: `${height}%` }}
                        />
                    );
                })}
            </div>
            <figcaption className="flex flex-wrap justify-between gap-x-4 gap-y-1 text-xs text-fg-muted">
                <span>
                    <strong className="nums font-semibold text-fg">
                        {passing.length}/{recent.length}
                    </strong>{' '}
                    checks passed
                </span>
                {typical !== null && (
                    <span>
                        typical <strong className="nums font-semibold text-fg">{typical} ms</strong>
                    </span>
                )}
                {last && <span>last check {timeAgo(last.checked_at)}</span>}
            </figcaption>
        </figure>
    );
}
