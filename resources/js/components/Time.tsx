import { useNow } from '@/hooks/useNow';
import { cn } from '@/lib/cn';
import { formatAbsolute, formatClock, formatDay, timeAgo } from '@/lib/format';

export type TimeMode = 'relative' | 'short' | 'clock' | 'date';

/** "now", "2m", "14h", "3d": the compact age a feed's right column shows. */
export function shortAgo(value: string, now: number): string {
    const seconds = Math.max(0, Math.round((now - new Date(value).getTime()) / 1000));
    if (!Number.isFinite(seconds)) return '';
    if (seconds < 45) return 'now';
    if (seconds < 3600) return `${Math.max(1, Math.round(seconds / 60))}m`;
    if (seconds < 86400) return `${Math.round(seconds / 3600)}h`;
    if (seconds < 86400 * 60) return `${Math.round(seconds / 86400)}d`;
    return `${Math.round(seconds / (86400 * 30))}mo`;
}

interface TimeProps {
    at: string | null | undefined;
    /**
     * `relative` ("5 minutes ago", refreshed every 30 s) for lists, the
     * default. `short` ("5m") in a feed's narrow time column. `date` ("Yesterday 17:53") where the day matters. `clock`
     * ("17:53:24") only in logs and event rails.
     */
    mode?: TimeMode;
    /** Shown when there is no time. */
    fallback?: string;
    /** Text before the value, read as part of it: "Used " → "Used 5 minutes ago". */
    prefix?: string;
    /** Put it in the tab order, so keyboard users can read the absolute time too (detail headers). */
    focusable?: boolean;
    className?: string;
}

/**
 * The panel's one way to print a time. Always a `<time dateTime>` with the
 * full absolute time ("Fri 19 Dec 2026, 17:53:24 GMT+8") as its title, shown
 * as a tooltip on hover and on keyboard focus, and spoken to screen readers.
 */
export function Time({ at, mode = 'relative', fallback = '', prefix, focusable = false, className }: TimeProps) {
    const now = useNow(mode === 'relative' || mode === 'short' ? 30000 : 60000);
    if (!at) {
        return fallback ? <span className={className}>{fallback}</span> : null;
    }
    const absolute = formatAbsolute(at);
    const shown =
        mode === 'clock'
            ? formatClock(at)
            : mode === 'date'
              ? formatDay(at, new Date(now))
              : mode === 'short'
                ? shortAgo(at, now)
                : timeAgo(at, now);
    return (
        <time
            dateTime={at}
            title={absolute}
            data-tip={absolute}
            tabIndex={focusable ? 0 : undefined}
            className={cn('time-tip whitespace-nowrap', className)}
        >
            {prefix}
            <span aria-hidden={shown === absolute || undefined}>{shown}</span>
            {shown !== absolute && <span className="sr-only">, {absolute}</span>}
        </time>
    );
}
