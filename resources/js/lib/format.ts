/** The first seven characters of a commit SHA. */
export function shortSha(sha: string | null | undefined): string {
    return sha ? sha.slice(0, 7) : '';
}

/** "0.9 s", "41 s", "2 min 5 s". */
export function formatDuration(ms: number | null | undefined): string {
    if (ms === null || ms === undefined) {
        return '';
    }
    if (ms < 100) {
        return '<\u00a00.1\u00a0s';
    }
    if (ms < 1000) {
        return `${(ms / 1000).toFixed(1)}\u00a0s`;
    }
    const seconds = ms / 1000;
    if (seconds < 60) {
        return seconds < 10 ? `${seconds.toFixed(1)}\u00a0s` : `${Math.round(seconds)}\u00a0s`;
    }
    const minutes = Math.floor(seconds / 60);
    const rest = Math.round(seconds % 60);
    return rest === 0 ? `${minutes}\u00a0min` : `${minutes}\u00a0min ${rest}\u00a0s`;
}

function toDate(value: string): Date | null {
    const date = new Date(value);
    return Number.isNaN(date.getTime()) ? null : date;
}

/** The one clock format in the panel: 24-hour HH:MM:SS in the viewer's time zone. */
export function clock24(date: Date): string {
    return date.toLocaleTimeString('en-GB', {
        hour: '2-digit',
        minute: '2-digit',
        second: '2-digit',
        hourCycle: 'h23',
    });
}

/** "17:53:24" for an ISO timestamp; a value that already starts with HH:MM:SS keeps that part. */
export function formatClock(value: string | null | undefined): string {
    if (!value) {
        return '';
    }
    const plain = /^\s*(\d{2}:\d{2}:\d{2})/.exec(value);
    if (plain) {
        return plain[1];
    }
    const date = toDate(value);
    return date ? clock24(date) : value;
}

/** "19 Dec 17:53:24", 24-hour, in the viewer's time zone. */
export function formatDateTime(value: string | null | undefined): string {
    if (!value) {
        return '';
    }
    const date = toDate(value);
    if (!date) {
        return value;
    }
    const day = date.toLocaleDateString('en-GB', { day: 'numeric', month: 'short' });
    return `${day} ${clock24(date)}`;
}

/** "17:53:24" for a time today, "18 Dec 17:53:24" for any other day, as the diary page shows it. */
export function formatWhen(value: string | null | undefined, now: Date = new Date()): string {
    if (!value) {
        return '';
    }
    const date = toDate(value);
    if (!date) {
        return formatClock(value);
    }
    return date.toDateString() === now.toDateString() ? clock24(date) : formatDateTime(value);
}

const relative = new Intl.RelativeTimeFormat(undefined, { numeric: 'auto' });

/** "3 minutes ago", "yesterday". Falls back to the raw value. */
export function timeAgo(value: string | null | undefined, now: number = Date.now()): string {
    if (!value) {
        return '';
    }
    const date = toDate(value);
    if (!date) {
        return value;
    }
    const seconds = Math.round((date.getTime() - now) / 1000);
    const abs = Math.abs(seconds);
    if (abs < 45) {
        return 'just now';
    }
    if (abs < 3600) {
        return relative.format(Math.round(seconds / 60), 'minute');
    }
    if (abs < 86400) {
        return relative.format(Math.round(seconds / 3600), 'hour');
    }
    return relative.format(Math.round(seconds / 86400), 'day');
}

function startOfDay(date: Date): number {
    return new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime();
}

/** Whole calendar days between two dates in the viewer's zone: 0 today, 1 yesterday. */
export function daysBetween(date: Date, now: Date): number {
    return Math.round((startOfDay(now) - startOfDay(date)) / 86400000);
}

/** "GMT+8", the viewer's offset, for absolute times. */
function zoneName(date: Date): string {
    const part = new Intl.DateTimeFormat('en-GB', { timeZoneName: 'shortOffset' })
        .formatToParts(date)
        .find((p) => p.type === 'timeZoneName');
    return part?.value ?? '';
}

/** "Fri 19 Dec 2026, 17:53:24 GMT+8": the full time, for titles and screen readers. */
export function formatAbsolute(value: string | null | undefined): string {
    if (!value) {
        return '';
    }
    const date = toDate(value);
    if (!date) {
        return value;
    }
    const day = date.toLocaleDateString('en-GB', { weekday: 'short', day: 'numeric', month: 'short', year: 'numeric' });
    return `${day.replace(/,/g, '')}, ${clock24(date)} ${zoneName(date)}`.trim();
}

/** "17:53" today, "Yesterday 17:53", "16 Dec 17:53", "16 Dec 2025" in another year. */
export function formatDay(value: string | null | undefined, now: Date = new Date(), seconds = false): string {
    if (!value) {
        return '';
    }
    const date = toDate(value);
    if (!date) {
        return value;
    }
    const time = seconds ? clock24(date) : clock24(date).slice(0, 5);
    const days = daysBetween(date, now);
    if (days === 0) {
        return time;
    }
    if (days === 1) {
        return `Yesterday ${time}`;
    }
    if (date.getFullYear() !== now.getFullYear()) {
        return date.toLocaleDateString('en-GB', { day: 'numeric', month: 'short', year: 'numeric' });
    }
    return `${date.toLocaleDateString('en-GB', { day: 'numeric', month: 'short' })} ${time}`;
}

/** A day heading for grouped lists: "Today", "Yesterday", "Tue 16 Dec". */
export function dayHeading(value: string, now: Date = new Date()): string {
    const date = toDate(value);
    if (!date) {
        return value;
    }
    const days = daysBetween(date, now);
    if (days === 0) {
        return 'Today';
    }
    if (days === 1) {
        return 'Yesterday';
    }
    const options: Intl.DateTimeFormatOptions = { weekday: 'short', day: 'numeric', month: 'short' };
    if (date.getFullYear() !== now.getFullYear()) {
        options.year = 'numeric';
    }
    return date.toLocaleDateString('en-GB', options).replace(/,/g, '');
}

/** The local calendar day of a timestamp, as a stable key ("2026-12-19"). */
export function dayKey(value: string): string {
    const date = toDate(value);
    if (!date) {
        return value;
    }
    return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, '0')}-${String(date.getDate()).padStart(2, '0')}`;
}

/** Initials for an avatar: "Asyraf Hussin" → "AH". */
export function initials(name: string): string {
    const parts = name.trim().split(/\s+/).filter(Boolean);
    const letters = parts.length > 1 ? parts[0][0] + parts[parts.length - 1][0] : (parts[0] ?? '?').slice(0, 2);
    return letters.toUpperCase();
}

export function plural(count: number, one: string, many = `${one}s`): string {
    return `${count} ${count === 1 ? one : many}`;
}
