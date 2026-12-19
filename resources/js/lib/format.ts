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

/** Initials for an avatar: "Asyraf Hussin" → "AH". */
export function initials(name: string): string {
    const parts = name.trim().split(/\s+/).filter(Boolean);
    const letters = parts.length > 1 ? parts[0][0] + parts[parts.length - 1][0] : (parts[0] ?? '?').slice(0, 2);
    return letters.toUpperCase();
}

export function plural(count: number, one: string, many = `${one}s`): string {
    return `${count} ${count === 1 ? one : many}`;
}
