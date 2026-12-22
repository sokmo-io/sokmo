import { Time } from '@/components/Time';
import { Tip } from '@/components/Tip';
import { medianTip, p95Tip, passed } from '@/lib/health';
import { cn } from '@/lib/cn';
import { formatLatency, formatTime, plural } from '@/lib/format';
import type { HealthCheck } from '@/types/models';

/** One check: a list row may send it without its time. */
export interface PulseCheck {
    status_code: number;
    /** Missing when the check got no answer. */
    response_ms?: number | null;
    checked_at?: HealthCheck['checked_at'];
}

type Health = 'ok' | 'client' | 'fail';

function healthOf(check: PulseCheck): Health {
    if (passed(check)) {
        return 'ok';
    }
    if (check.status_code >= 400 && check.status_code < 500) {
        return 'client';
    }
    return 'fail';
}

/** " in 41 ms", or nothing when the time is unknown. */
function answerTime(check: PulseCheck): string {
    return typeof check.response_ms === 'number' ? ` in ${formatLatency(check.response_ms)}` : '';
}

function quantile(values: number[], q: number): number | null {
    if (values.length === 0) {
        return null;
    }
    const sorted = [...values].sort((a, b) => a - b);
    const i = (sorted.length - 1) * q;
    const lo = Math.floor(i);
    const hi = Math.ceil(i);
    return Math.round(sorted[lo] + (sorted[hi] - sorted[lo]) * (i - lo));
}

/** A round top for the scale, so bar heights read against a stated ceiling. */
function ceiling(ms: number): number {
    const steps = [50, 100, 200, 300, 500, 1000, 2000, 5000, 10000];
    return steps.find((step) => step >= ms) ?? Math.ceil(ms / 10000) * 10000;
}

const barTone: Record<Health, string> = {
    ok: 'bg-cell-ok',
    client: 'bg-cell-warn',
    fail: 'bg-cell-bad',
};

interface PulseProps {
    checks: PulseCheck[];
    /** Slots to draw; checks not made yet show as faint stubs on the left. */
    slots?: number;
    /** `full` for a site page, `compact` for a list row. */
    variant?: 'full' | 'compact';
    /** Pixel height of the compact strip (22 by default). */
    height?: number;
    className?: string;
}

/**
 * The health strip (direction E): the last checks as small rounded bars,
 * oldest on the left. A passing check is a healthy-green bar whose height
 * is its response time against a round ceiling; a failed check is a
 * full-height red bar (a 4xx amber), so a bad stretch reads at a glance
 * and, by height, without colour. Checks not made yet are faint stubs,
 * never zeros.
 */
export function Pulse({ checks, slots = 60, variant = 'full', height: compactHeight = 22, className }: PulseProps) {
    const recent = checks.slice(-slots);
    const passing = recent.filter((check) => healthOf(check) === 'ok');
    const failing = recent.length - passing.length;
    const timed = passing.map((check) => check.response_ms).filter((ms): ms is number => typeof ms === 'number');
    const p50 = quantile(timed, 0.5);
    const p95 = quantile(timed, 0.95);
    const slowest = timed.length > 0 ? Math.max(...timed) : 0;
    const top = ceiling(Math.max(slowest, 1));
    const empty = Math.max(0, slots - recent.length);
    const last = recent.at(-1);
    const compact = variant === 'compact';
    const height = compact ? compactHeight : 56;

    const summary =
        recent.length === 0
            ? 'No health checks yet.'
            : `${passing.length} of ${recent.length} recent health checks passed` +
              (failing > 0 ? `, ${failing} failed` : '') +
              (p50 !== null ? `, typical response ${formatLatency(p50)}` : '') +
              (last ? `, last answer ${last.status_code}${answerTime(last)}` : '') +
              '.';

    const strip = (
        <div
            role="img"
            aria-label={summary}
            className={cn(
                'flex items-end',
                compact ? (slots > 30 ? 'gap-px' : 'gap-[2px]') : 'gap-[3px] max-sm:gap-[2px]',
            )}
            style={{ height }}
        >
            {Array.from({ length: empty }, (_, index) => (
                <span
                    key={`empty-${index}`}
                    className={cn('min-w-0 flex-1 rounded-[1.5px] bg-cell-off', compact ? 'h-[2px]' : 'h-[3px]')}
                />
            ))}
            {recent.map((check, index) => {
                const health = healthOf(check);
                const ok = health === 'ok';
                // A passing bar keeps a visible floor so a fast check never vanishes.
                const share = ok ? Math.max(0.28, Math.min(1, (check.response_ms ?? top) / top)) : 1;
                return (
                    <span
                        key={`${check.checked_at ?? ''}-${index}`}
                        title={`${check.status_code}${answerTime(check)}${check.checked_at ? `, ${formatTime(check.checked_at)}` : ''}`}
                        className={cn(
                            'min-w-0 flex-1',
                            compact ? 'rounded-[1.5px]' : 'rounded-[2px]',
                            barTone[health],
                            !compact && 'transition-opacity duration-100 hover:opacity-80',
                        )}
                        style={{ height: `${share * 100}%` }}
                    />
                );
            })}
        </div>
    );

    if (compact) {
        return <div className={cn('w-full', className)}>{strip}</div>;
    }

    return (
        <figure className={cn('flex min-w-0 flex-col gap-2', className)}>
            <figcaption className="flex flex-wrap items-baseline gap-x-4 gap-y-1 font-mono text-[11.5px] text-fg-muted">
                <span>
                    <b className="font-medium text-fg">
                        {passing.length}/{recent.length}
                    </b>{' '}
                    ok
                    {failing > 0 && (
                        <>
                            {' · '}
                            <b className="font-medium text-danger-fg">{failing}</b> failed
                        </>
                    )}
                </span>
                {p50 !== null && (
                    <Tip text={medianTip}>
                        <span>
                            p50 <b className="font-medium text-fg">{formatLatency(p50)}</b>
                        </span>
                    </Tip>
                )}
                {p95 !== null && (
                    <Tip text={p95Tip}>
                        <span>
                            p95 <b className="font-medium text-fg">{formatLatency(p95)}</b>
                        </span>
                    </Tip>
                )}
                {last && (
                    <span className="max-sm:basis-full">
                        last{' '}
                        <b className={cn('font-medium', healthOf(last) === 'ok' ? 'text-fg' : 'text-danger-fg')}>
                            {last.status_code}
                        </b>
                        {answerTime(last)}
                        {last.checked_at && <Time at={last.checked_at} prefix=" · " className="font-sans" />}
                    </span>
                )}
                {recent.length === 0 && (
                    <span className="font-sans">No checks yet. The first one runs after the first deploy.</span>
                )}
            </figcaption>
            {strip}
            {p50 !== null && (
                <p className="touch-only text-xs text-fg-muted">
                    p50 · {medianTip}. p95 · {p95Tip}.
                </p>
            )}
            <div aria-hidden="true" className="flex justify-between font-mono text-[10.5px] text-fg-subtle">
                <span>
                    {recent.length < slots
                        ? `${recent.length} of ${plural(slots, 'check')} so far`
                        : `${plural(slots, 'check')} ago`}
                </span>
                <span>bar = response, top {formatLatency(top)}</span>
                <span>now</span>
            </div>
        </figure>
    );
}
