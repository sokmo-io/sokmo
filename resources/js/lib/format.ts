/*
 * How the panel writes numbers, sizes, durations, plurals and dates. Screens use these helpers and
 * nothing else. Logs, exports, copied text and form values keep their raw values.
 *
 * Sizes are in GB. A disk counts in 1000s, as on its label, and memory in 1024s, as it is sold: a server
 * bought with 64 GB reads 62.7 GB, not a puzzling 67.4 GB.
 */

type Maybe<T> = T | null | undefined;

/** What an unknown value shows. In JSX use <Unknown>, which also says it in words. */
export const UNKNOWN = '—';

const NBSP = '\u00a0';

function known(value: Maybe<number>): value is number {
    return typeof value === 'number' && Number.isFinite(value);
}

// ---------------------------------------------------------------- numbers

const numberFormats = new Map<string, Intl.NumberFormat>();

/** Displayed negatives take a real minus sign (U+2212). */
function digits(value: number, options: Intl.NumberFormatOptions): string {
    const key = JSON.stringify(options);
    let format = numberFormats.get(key);
    if (!format) {
        format = new Intl.NumberFormat('en', { signDisplay: 'negative', ...options });
        numberFormats.set(key, format);
    }
    return format.format(value).replace('-', '\u2212');
}

/** "12,480", or "0.60" with two decimals. Every digit, for exact values and columns. */
export function formatNumber(value: Maybe<number>, decimals = 0): string {
    return known(value) ? digits(value, { minimumFractionDigits: decimals, maximumFractionDigits: decimals }) : UNKNOWN;
}

/** "7", "1.2K", "48.2K": at most three significant digits, for tiles and axes. */
export function formatCompact(value: Maybe<number>): string {
    return known(value) ? digits(value, { notation: 'compact', maximumSignificantDigits: 3 }) : UNKNOWN;
}

/** Load average: "0.62", "12.4", "128". */
export function formatLoad(value: Maybe<number>): string {
    return formatNumber(value, known(value) && value >= 9.995 ? (value >= 99.95 ? 0 : 1) : 2);
}

/** A percentage without its sign, for a figure that draws the unit on its own. */
export function percentDigits(value: Maybe<number>, decimals = 0): string {
    if (!known(value)) {
        return UNKNOWN;
    }
    const step = 10 ** -decimals;
    if (value > 0 && value < step) {
        return `<${formatNumber(step, decimals)}`;
    }
    // One failed check in a thousand is not 100 %.
    const shown = value < 100 && value > 100 - step ? 100 - step : value;
    return formatNumber(shown, shown === 0 || shown === 100 ? 0 : decimals);
}

/** "42%", "99.5%", "<0.1%"; only a real zero reads "0%", only a full share reads "100%". */
export function formatPercent(value: Maybe<number>, decimals = 0): string {
    return known(value) ? `${percentDigits(value, decimals)}%` : UNKNOWN;
}

// ---------------------------------------------------------------- plurals

const pluralRules = new Intl.PluralRules('en');
const listFormat = new Intl.ListFormat('en');
const choiceFormat = new Intl.ListFormat('en', { type: 'disjunction' });

/** Sorts names: "site 9" comes before "site 10", and case does not matter. */
export const compareText = new Intl.Collator('en', { numeric: true, sensitivity: 'base' }).compare;

/** "memory", "memory and disk", "CPU load, memory, and disk". */
export function formatList(names: string[]): string {
    return listFormat.format(names);
}

/** "Dana", "Dana or Alex", "Dana, Alex, or Robin". */
export function formatChoice(names: string[]): string {
    return choiceFormat.format(names);
}

/** The word that goes with a count: "site" or "sites", "is" or "are". */
export function pluralWord(count: number, one: string, many = `${one}s`): string {
    return pluralRules.select(count) === 'one' ? one : many;
}

/** "1 site", "1,240 sites". */
export function plural(count: number, one: string, many?: string): string {
    return `${formatNumber(count)} ${pluralWord(count, one, many)}`;
}

// ---------------------------------------------------------------- sizes

const byteUnits = ['B', 'kB', 'MB', 'GB', 'TB', 'PB'];

/** The unit that leaves at most three digits before the point. */
function unitIndex(value: number, base: number): number {
    let index = 0;
    while (Math.round(value) >= 1000 && index < byteUnits.length - 1) {
        value /= base;
        index += 1;
    }
    return index;
}

function size(value: Maybe<number>, base: number): string {
    if (!known(value)) {
        return UNKNOWN;
    }
    const index = unitIndex(value, base);
    const scaled = value / base ** index;
    return `${digits(scaled, { maximumFractionDigits: index === 0 || scaled >= 99.95 ? 0 : 1 })}${NBSP}${byteUnits[index]}`;
}

/** Disks, databases and files: "512 MB", "41.9 GB". */
export function formatBytes(bytes: Maybe<number>): string {
    return size(bytes, 1000);
}

/** Memory and swap: "985 MB", "3.8 GB". */
export function formatMemory(bytes: Maybe<number>): string {
    return size(bytes, 1024);
}

/** Megabytes in the one unit of a picture, so its numbers can be compared: "0.2 GB". What runs is never 0. */
export function formatGigabytes(mb: number): string {
    return `${digits(mb > 0 ? Math.max(mb / 1024, 0.1) : 0, { maximumFractionDigits: 1 })}${NBSP}GB`;
}

function sizeOf([used, total]: [number, number], base: number): string {
    const index = unitIndex(total, base);
    const figure = (value: number) => {
        const scaled = value / base ** index;
        return digits(scaled, { maximumFractionDigits: index === 0 || scaled >= 99.95 ? 0 : 1 });
    };
    return `${figure(used)}${NBSP}/${NBSP}${figure(total)}${NBSP}${byteUnits[index]}`;
}

/** Used of total in the unit of the total: "10.1 / 25.2 GB". */
export function formatDiskUse(bytes: [number, number]): string {
    return sizeOf(bytes, 1000);
}

/** "1.4 / 1.9 GB". */
export function formatMemoryUse(bytes: [number, number]): string {
    return sizeOf(bytes, 1024);
}

/** "41,943,040 bytes", for a title. */
export function exactBytes(bytes: number): string {
    return plural(bytes, 'byte');
}

/** One unit and one decimal for a whole column of sizes; the unit goes in its header. */
export function bytesColumn(values: number[]): { unit: string; format: (bytes: number) => string } {
    const index = unitIndex(Math.max(0, ...values), 1000);
    const decimals = index === 0 ? 0 : 1;
    return {
        unit: byteUnits[index],
        format: (bytes) => {
            const scaled = bytes / 1000 ** index;
            return scaled > 0 && scaled < 0.1 && decimals ? '<0.1' : formatNumber(scaled, decimals);
        },
    };
}

/**
 * The size stored when a server connects ("3915 MB · 2 vCPU · 78 GB") counts in 1024s: show it in
 * the panel's units. A label someone typed stays as it is.
 */
export function formatServerSize(label: Maybe<string>): string {
    const measured = /^(\d+) MB · (\d+) vCPU · (\d+) GB$/.exec(label ?? '');
    if (!measured) {
        return label ?? '';
    }
    const [, ram, cpus, disk] = measured.map(Number);
    return `${formatMemory(ram * 1024 ** 2)} · ${cpus}${NBSP}vCPU · ${formatBytes(Math.round((disk * 1024 ** 3) / 1e9) * 1e9)}`;
}

// ---------------------------------------------------------------- durations

/** A response time for a tile that draws the figure ("412", "1.23") and its unit ("ms", "s") apart. */
export function latencyFigure(ms: number): { value: number; unit: string; format: (value: number) => string } {
    if (Math.round(ms) < 1000) {
        return { value: ms, unit: 'ms', format: (value) => formatNumber(value) };
    }
    const seconds = ms / 1000;
    const decimals = seconds < 9.995 ? 2 : seconds < 99.95 ? 1 : 0;
    return { value: seconds, unit: 's', format: (value) => formatNumber(value, decimals) };
}

/** "412 ms", "1.23 s". */
export function formatLatency(ms: Maybe<number>): string {
    if (!known(ms)) {
        return UNKNOWN;
    }
    const { value, unit, format } = latencyFigure(ms);
    return `${format(value)}${NBSP}${unit}`;
}

const spans: Array<[seconds: number, unit: string]> = [
    [86400, 'd'],
    [3600, 'h'],
    [60, 'min'],
    [1, 's'],
];

/** "0.9 s", "41 s", "2 min 5 s", "3 d 4 h": how long something took or has been up. */
export function formatDuration(ms: Maybe<number>): string {
    if (!known(ms)) {
        return UNKNOWN;
    }
    if (ms <= 0) {
        return `0${NBSP}s`;
    }
    if (ms < 100) {
        return `<0.1${NBSP}s`;
    }
    if (ms < 9950) {
        return `${formatNumber(ms / 1000, 1)}${NBSP}s`;
    }
    const total = Math.round(ms / 1000);
    const first = spans.findIndex(([seconds]) => total >= seconds);
    let rest = total;
    return spans
        .slice(first, first + 2)
        .map(([seconds, unit]) => {
            const count = Math.floor(rest / seconds);
            rest %= seconds;
            return count > 0 ? `${count}${NBSP}${unit}` : '';
        })
        .filter(Boolean)
        .join(' ');
}

/** "0:07", "2:41", "1:02:03": a stopwatch, never negative. */
export function formatElapsed(ms: number): string {
    const total = Math.max(0, Math.floor(ms / 1000));
    const hours = Math.floor(total / 3600);
    const minutes = Math.floor((total % 3600) / 60);
    const seconds = String(total % 60).padStart(2, '0');
    return hours > 0 ? `${hours}:${String(minutes).padStart(2, '0')}:${seconds}` : `${minutes}:${seconds}`;
}

/** A stopwatch in words: "12 seconds", "2 minutes 41 seconds". */
export function spokenElapsed(ms: number): string {
    const total = Math.max(0, Math.floor(ms / 1000));
    const minutes = Math.floor(total / 60);
    const seconds = plural(total % 60, 'second');
    return minutes > 0 ? `${plural(minutes, 'minute')} ${seconds}` : seconds;
}

// ---------------------------------------------------------------- dates, in the viewer's time zone

function toDate(value: string | Date): Date | null {
    const date = new Date(value);
    return Number.isNaN(date.getTime()) ? null : date;
}

function day(date: Date, options: Intl.DateTimeFormatOptions = {}): string {
    return date.toLocaleDateString('en-GB', { day: 'numeric', month: 'short', ...options }).replace(/,/g, '');
}

/** The year only when it is not this year. */
function yearUnless(now: Date, date: Date): Intl.DateTimeFormatOptions {
    return date.getFullYear() === now.getFullYear() ? {} : { year: 'numeric' };
}

function clock(date: Date): string {
    return date.toLocaleTimeString('en-GB', {
        hour: '2-digit',
        minute: '2-digit',
        second: '2-digit',
        hourCycle: 'h23',
    });
}

/** "17:53:24". A value that already starts with HH:MM:SS keeps that part. */
export function formatClock(value: Maybe<string | Date>): string {
    if (!value) {
        return '';
    }
    const plain = typeof value === 'string' && /^\s*(\d{2}:\d{2}:\d{2})/.exec(value);
    if (plain) {
        return plain[1];
    }
    const date = toDate(value);
    return date ? clock(date) : String(value);
}

/** "17:53", or nothing without a readable time. */
export function formatTime(value: Maybe<string>): string {
    const date = value ? toDate(value) : null;
    return date ? clock(date).slice(0, 5) : '';
}

/** "19 Dec", "19 Dec 2025" in another year. */
export function formatDate(value: string, now: Date = new Date()): string {
    const date = toDate(value);
    return date ? day(date, yearUnless(now, date)) : value;
}

/** "19 Dec 17:53": a date and time that reads well inside a sentence. */
export function formatDateTime(value: string, now: Date = new Date()): string {
    return `${formatDate(value, now)} ${formatTime(value)}`.trim();
}

const minute = 60;
const hour = 3600;

function startOfDay(date: Date): number {
    return new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime();
}

/** Whole calendar days between two dates in the viewer's zone: 0 today, 1 yesterday. */
function daysBetween(date: Date, now: Date): number {
    return Math.round((startOfDay(now) - startOfDay(date)) / 86400000);
}

type Age = { count: number; unit: 'minute' | 'hour' | 'day' | 'month' | 'year' };

/** How long ago, in one unit; negative in the future, null within 45 seconds. */
function age(date: Date, now: number): Age | null {
    const seconds = Math.round((now - date.getTime()) / 1000);
    const sign = Math.sign(seconds);
    const size = Math.abs(seconds);
    if (size < 45) {
        return null;
    }
    if (size < hour) {
        return { count: sign * Math.min(59, Math.max(1, Math.round(size / minute))), unit: 'minute' };
    }
    if (size < 24 * hour) {
        return { count: sign * Math.min(23, Math.round(size / hour)), unit: 'hour' };
    }
    const days = Math.abs(daysBetween(date, new Date(now)));
    if (days < 60) {
        return { count: sign * days, unit: 'day' };
    }
    return days < 365
        ? { count: sign * Math.round(days / 30.4), unit: 'month' }
        : { count: sign * Math.floor(days / 365), unit: 'year' };
}

const relativeDays = new Intl.RelativeTimeFormat('en-GB', { numeric: 'auto', style: 'short' });
const relativeCounts = new Intl.RelativeTimeFormat('en-GB', { numeric: 'always', style: 'short' });

/** "just now", "3 min ago", "yesterday", "in 3 days". */
export function timeAgo(value: string, now: number = Date.now()): string {
    const date = toDate(value);
    if (!date) {
        return value;
    }
    const past = age(date, now);
    if (!past) {
        return 'just now';
    }
    const format = past.unit === 'day' ? relativeDays : relativeCounts;
    return format.format(-past.count, past.unit).replace(/(\d) /, `$1${NBSP}`);
}

const shortUnits: Record<Age['unit'], string> = { minute: 'min', hour: 'h', day: 'd', month: 'mo', year: 'y' };

/** "now", "5 min", "14 h", "3 d": the age in a list's narrow time column. */
export function shortAgo(value: string, now: number = Date.now()): string {
    const date = toDate(value);
    if (!date) {
        return '';
    }
    const past = age(date, now);
    return past && past.count > 0 ? `${past.count}${NBSP}${shortUnits[past.unit]}` : 'now';
}

/** "GMT+8", the viewer's offset, for absolute times. */
function zoneName(date: Date): string {
    const part = new Intl.DateTimeFormat('en-GB', { timeZoneName: 'shortOffset' })
        .formatToParts(date)
        .find((p) => p.type === 'timeZoneName');
    return part?.value ?? '';
}

/** "Fri 19 Dec 2026, 17:53:24 GMT+8": the full time, for titles and screen readers. */
export function formatAbsolute(value: string): string {
    const date = toDate(value);
    return date
        ? `${day(date, { weekday: 'short', year: 'numeric' })}, ${clock(date)} ${zoneName(date)}`.trim()
        : value;
}

/** A calendar date including the year, such as "24 February 2027". */
export function formatFullDay(value: string): string {
    const date = toDate(value);
    return date ? day(date, { month: 'long', year: 'numeric', timeZone: 'UTC' }) : value;
}

/** "Nov 2030", for a day such as "2030-11-14" that is the same everywhere. */
export function formatMonth(value: string): string {
    const date = toDate(value);
    return date ? day(date, { day: undefined, month: 'short', year: 'numeric', timeZone: 'UTC' }) : value;
}

/** "17:53" today, "Yesterday 17:53", "16 Dec 17:53", "16 Dec 2025" in another year. */
export function formatDay(value: string, now: Date = new Date()): string {
    const date = toDate(value);
    if (!date) {
        return value;
    }
    const days = daysBetween(date, now);
    if (days === 0) {
        return formatTime(value);
    }
    if (days === 1) {
        return `Yesterday ${formatTime(value)}`;
    }
    return date.getFullYear() === now.getFullYear() ? formatDateTime(value, now) : formatDate(value, now);
}

/** "this morning 01:13", "yesterday 01:13", "tonight 01:13", "16 Dec 01:13": a night as people say it. */
export function formatNear(value: string, now: Date = new Date()): string {
    const date = toDate(value);
    if (!date) {
        return value;
    }
    const days = daysBetween(date, now);
    const time = formatTime(value);
    // What began just now is not ahead: the clock of a page moves on only now and then.
    const past = date.getTime() <= now.getTime() + 2 * 60_000;
    if (days === 0) {
        return `${past ? (date.getHours() < 12 ? 'this morning' : 'today') : date.getHours() < 6 ? 'tonight' : 'today'} ${time}`;
    }
    if (days === 1) {
        return `yesterday ${time}`;
    }
    if (days === -1) {
        return `${date.getHours() < 6 ? 'tonight' : 'tomorrow'} ${time}`;
    }
    return formatDateTime(value, now);
}

/** "today", "yesterday", "Sunday" in the last week, else "8 Dec": the day alone, in as few words as it takes. */
export function formatDayName(value: string, now: Date = new Date()): string {
    const date = toDate(value);
    if (!date) {
        return value;
    }
    const days = daysBetween(date, now);
    if (days === 0) {
        return 'today';
    }
    if (days === 1) {
        return 'yesterday';
    }
    return days > 1 && days < 7 ? date.toLocaleDateString('en-GB', { weekday: 'long' }) : formatDate(value, now);
}

/** "1 day 4 h", "3 h 20 min": how much time lies between two moments, in words. */
export function formatSpan(ms: number): string {
    const minutes = Math.max(1, Math.round(ms / 60_000));
    const days = Math.floor(minutes / 1440);
    const hours = Math.floor((minutes % 1440) / 60);
    if (days > 0) {
        return [plural(days, 'day'), hours > 0 && days < 14 && `${hours}${NBSP}h`].filter(Boolean).join(' ');
    }
    return [hours > 0 && `${hours}${NBSP}h`, minutes % 60 > 0 && `${minutes % 60}${NBSP}min`].filter(Boolean).join(' ');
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
    return day(date, { weekday: 'short', ...yearUnless(now, date) });
}

/** A calendar day from the server ("2026-12-19") as "19 Dec". It is a date, not a moment: no zone moves it. */
export function calendarDay(date: string, now: Date = new Date()): string {
    const noon = toDate(`${date}T12:00:00Z`);
    return noon ? day(noon, { timeZone: 'UTC', ...yearUnless(now, noon) }) : date;
}

/** "Wed 17 Dec", of a date without a time. */
export function calendarNight(date: string): string {
    return `${calendarWeekday(date)} ${calendarDay(date)}`;
}

/** "Fri" of a calendar day such as 2026-12-18. */
export function calendarWeekday(date: string): string {
    return new Date(`${date}T12:00:00Z`).toLocaleDateString('en-GB', { weekday: 'short', timeZone: 'UTC' });
}

/** The calendar day of a moment in a time zone, such as 2026-12-18. A zone that nobody knows counts as UTC. */
export function calendarDayIn(zone: string, value: string): string {
    try {
        return new Intl.DateTimeFormat('en-CA', { timeZone: zone }).format(new Date(value));
    } catch {
        return new Date(value).toISOString().slice(0, 10);
    }
}

/** The local calendar day of a timestamp, as a stable key ("2026-12-19"). */
export function dayKey(value: string): string {
    const date = toDate(value);
    if (!date) {
        return value;
    }
    return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, '0')}-${String(date.getDate()).padStart(2, '0')}`;
}

// ---------------------------------------------------------------- names

/** The first seven characters of a commit SHA. */
export function shortSha(sha: Maybe<string>): string {
    return sha ? sha.slice(0, 7) : '';
}

/** Servers are often told apart by the last letters, so a long name is cut in the middle. */
export function shortened(name: string, most: number): string {
    const end = Math.floor(most / 2);
    return name.length > most ? `${name.slice(0, most - end - 2)}…${name.slice(-end)}` : name;
}

/** Initials for an avatar: "Asyraf Hussin" → "AH". */
export function initials(name: string): string {
    const parts = name.trim().split(/\s+/).filter(Boolean);
    const letters = parts.length > 1 ? parts[0][0] + parts[parts.length - 1][0] : (parts[0] ?? '?').slice(0, 2);
    return letters.toUpperCase();
}
