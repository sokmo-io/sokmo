import { cn } from '@/lib/cn';
import { formatElapsed, spokenElapsed } from '@/lib/format';

/**
 * A ticking stopwatch from `since` to now, in tabular mono so the digits
 * never shift. Screen readers get no per-second updates: it is not live.
 */
export function Elapsed({ since, now, className }: { since: number; now: number; className?: string }) {
    const ms = now - since;
    return (
        <time
            dateTime={`PT${Math.max(0, Math.floor(ms / 1000))}S`}
            title={spokenElapsed(ms)}
            className={cn('nums font-mono', className)}
        >
            {formatElapsed(ms)}
        </time>
    );
}
