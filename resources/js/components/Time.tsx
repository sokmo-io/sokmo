import { useNow } from '@/hooks/useNow';
import { cn } from '@/lib/cn';
import { formatAbsolute, formatDate, formatDateTime, formatDay, formatNear, shortAgo, timeAgo } from '@/lib/format';

export type TimeMode = 'relative' | 'short' | 'date' | 'datetime' | 'day' | 'near';

interface TimeProps {
    at: string | null | undefined;
    /**
     * `relative` ("5 min ago") for lists, the default. `short` ("5 min") in a list's narrow time
     * column. `date` ("Yesterday 17:53") where the day matters. Inside a sentence, `datetime`
     * ("19 Dec 17:53"), `near` ("this morning 01:13") or `day` ("19 Dec").
     */
    mode?: TimeMode;
    /** Shown when there is no time. */
    fallback?: string;
    /** Text before the value, read as part of it: "used " → "used 5 min ago". */
    prefix?: string;
    /** Put it in the tab order, so keyboard users can read the absolute time too (detail headers). */
    focusable?: boolean;
    className?: string;
}

const shownAs: Record<TimeMode, (at: string, now: number) => string> = {
    relative: timeAgo,
    short: shortAgo,
    date: (at, now) => formatDay(at, new Date(now)),
    datetime: (at, now) => formatDateTime(at, new Date(now)),
    day: (at, now) => formatDate(at, new Date(now)),
    near: (at, now) => formatNear(at, new Date(now)),
};

/**
 * The panel's one way to print a time. Always a `<time dateTime>` with the
 * full absolute time ("Fri 19 Dec 2026, 17:53:24 GMT+8") as its title, shown
 * as a tooltip on hover and on keyboard focus, and spoken to screen readers.
 */
export function Time({ at, mode = 'relative', fallback = '', prefix, focusable = false, className }: TimeProps) {
    const now = useNow(30000);
    if (!at) {
        return fallback ? <span className={className}>{fallback}</span> : null;
    }
    const absolute = formatAbsolute(at);
    const text = shownAs[mode](at, now);
    const shown = prefix ? text.replace(/^Yesterday/, 'yesterday') : text;
    // The server renders in its own time zone, so the first client render may differ from it.
    return (
        <time
            dateTime={at}
            title={absolute}
            data-tip={absolute}
            tabIndex={focusable ? 0 : undefined}
            className={cn('time-tip whitespace-nowrap', className)}
            suppressHydrationWarning
        >
            {prefix}
            <span suppressHydrationWarning>{shown}</span>
            <span className="sr-only" suppressHydrationWarning>
                , {absolute}
            </span>
        </time>
    );
}
