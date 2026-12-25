import { afterEach, beforeEach, describe, expect, it, vi } from 'vite-plus/test';

import {
    bytesColumn,
    calendarDay,
    calendarDayIn,
    calendarWeekday,
    dayHeading,
    exactBytes,
    formatAbsolute,
    formatBytes,
    formatClock,
    formatCompact,
    formatDate,
    formatDateTime,
    formatDay,
    formatDayName,
    formatDuration,
    formatElapsed,
    formatLatency,
    formatLoad,
    formatDiskUse,
    formatMemory,
    formatMemoryUse,
    formatNumber,
    formatPercent,
    formatServerSize,
    formatTime,
    latencyFigure,
    formatList,
    plural,
    pluralWord,
    shortAgo,
    spokenElapsed,
    timeAgo,
    UNKNOWN,
} from './format';

/** Expected text is written with plain spaces; every number must hold on to its unit. */
const plain = (text: string) => text.replaceAll('\u00a0', ' ');
const sticks = (text: string) => !/\d (B|[kMGT]B|[KMG]iB|ms|s|min|h|d|mo|y|pt)\b/.test(text);

describe('numbers', () => {
    it('groups exact values and shortens tiles to three significant digits', () => {
        expect(formatNumber(12480)).toBe('12,480');
        expect(formatNumber(0)).toBe('0');
        expect(formatNumber(-3.14, 1)).toBe('\u22123.1');
        expect([7, 999, 1200, 48210, 1_250_000].map(formatCompact)).toEqual(['7', '999', '1.2K', '48.2K', '1.25M']);
        expect([0, 0.6, 9.99, 12.34, 128.4].map(formatLoad)).toEqual(['0.00', '0.60', '9.99', '12.3', '128']);
    });

    it('rounds a percentage without hiding a small share or a small loss', () => {
        expect([0, 0.4, 41.6, 99.7, 100].map((v) => formatPercent(v))).toEqual(['0%', '<1%', '42%', '99%', '100%']);
        expect([0, 0.04, 0.1, 12.34, 99.98, 100].map((v) => formatPercent(v, 1))).toEqual([
            '0%',
            '<0.1%',
            '0.1%',
            '12.3%',
            '99.9%',
            '100%',
        ]);
    });

    it('shows an unknown value as a dash, never as zero', () => {
        for (const format of [
            formatNumber,
            formatCompact,
            formatLoad,
            formatPercent,
            formatBytes,
            formatMemory,
            formatLatency,
            formatDuration,
        ]) {
            expect(format(null)).toBe(UNKNOWN);
            expect(format(undefined)).toBe(UNKNOWN);
        }
        expect(formatNumber(NaN)).toBe(UNKNOWN);
    });

    it('joins names into a sentence', () => {
        expect([['disk'], ['memory', 'disk'], ['CPU', 'memory', 'disk']].map(formatList)).toEqual([
            'disk',
            'memory and disk',
            'CPU, memory, and disk',
        ]);
    });

    it('shows used and total in one unit', () => {
        const gib = 1024 ** 3;
        expect(plain(formatDiskUse([10_120_000_000, 25_200_000_000]))).toBe('10.1 / 25.2 GB');
        expect(plain(formatDiskUse([900_000_000, 640_000_000_000]))).toBe('0.9 / 640 GB');
        expect(plain(formatMemoryUse([1.44 * gib, 1.9 * gib]))).toBe('1.4 / 1.9 GB');
        expect(plain(formatMemoryUse([385 * 1024 ** 2, 961 * 1024 ** 2]))).toBe('385 / 961 MB');
    });

    it('picks the plural by rule', () => {
        expect([0, 1, 2, 1240].map((n) => plural(n, 'site'))).toEqual(['0 sites', '1 site', '2 sites', '1,240 sites']);
        expect(plural(2, 'entry', 'entries')).toBe('2 entries');
        expect(pluralWord(1, 'is', 'are')).toBe('is');
    });
});

describe('sizes', () => {
    it('counts disks and databases in 1000s', () => {
        expect([0, 999, 8192, 999_950, 41_943_040, 85_899_345_920, 1e12].map((v) => plain(formatBytes(v)))).toEqual([
            '0 B',
            '999 B',
            '8.2 kB',
            '1 MB',
            '41.9 MB',
            '85.9 GB',
            '1 TB',
        ]);
        expect(exactBytes(41_943_040)).toBe('41,943,040 bytes');
    });

    it('counts memory in 1024s, as it is sold', () => {
        const mib = 1024 ** 2;
        expect([985, 1023, 1967, 3915, 4096, 64208].map((v) => plain(formatMemory(v * mib)))).toEqual([
            '985 MB',
            '1 GB',
            '1.9 GB',
            '3.8 GB',
            '4 GB',
            '62.7 GB',
        ]);
    });

    it('gives a column one unit and one decimal count', () => {
        const column = bytesColumn([412_300_000, 88_000_000, 8192, 0]);
        expect(column.unit).toBe('MB');
        expect([412_300_000, 88_000_000, 8192, 0].map(column.format)).toEqual(['412.3', '88.0', '<0.1', '0.0']);
        expect(bytesColumn([]).unit).toBe('B');
    });

    it('rewrites the measured server size and leaves a typed one alone', () => {
        expect(plain(formatServerSize('3915 MB · 2 vCPU · 78 GB'))).toBe('3.8 GB · 2 vCPU · 84 GB');
        expect(formatServerSize('4 GB · 2 vCPU · FRA1')).toBe('4 GB · 2 vCPU · FRA1');
        expect(formatServerSize(null)).toBe('');
    });
});

describe('durations', () => {
    it('shows response times with at most three digits', () => {
        expect([0, 41, 999.4, 999.6, 1234, 12_340].map((v) => plain(formatLatency(v)))).toEqual([
            '0 ms',
            '41 ms',
            '999 ms',
            '1.00 s',
            '1.23 s',
            '12.3 s',
        ]);
        const { value, unit, format } = latencyFigure(1234);
        expect([format(value), unit]).toEqual(['1.23', 's']);
    });

    it('shows how long something took in its two largest units', () => {
        const cases: Array<[number, string]> = [
            [0, '0 s'],
            [40, '<0.1 s'],
            [2000, '2.0 s'],
            [9960, '10 s'],
            [59_600, '1 min'],
            [119_700, '2 min'],
            [125_000, '2 min 5 s'],
            [5 * 3_600_000, '5 h'],
            [(3 * 24 + 4) * 3_600_000 + 59_000, '3 d 4 h'],
        ];
        for (const [ms, text] of cases) {
            expect(plain(formatDuration(ms))).toBe(text);
            expect(sticks(formatDuration(ms))).toBe(true);
        }
    });

    it('runs a stopwatch in digits and in words', () => {
        expect([-5, 7000, 161_000, 3_723_000].map(formatElapsed)).toEqual(['0:00', '0:07', '2:41', '1:02:03']);
        expect([1000, 61_000, 161_000].map(spokenElapsed)).toEqual([
            '1 second',
            '1 minute 1 second',
            '2 minutes 41 seconds',
        ]);
    });
});

describe('dates', () => {
    const local = (...parts: [number, number, number, number?, number?, number?]) => new Date(...parts).toISOString();
    const now = new Date(2026, 11, 22, 12, 0, 0);

    beforeEach(() => {
        vi.useFakeTimers();
        vi.setSystemTime(now);
    });
    afterEach(() => {
        vi.useRealTimers();
    });

    it('names an age in one unit', () => {
        const cases: Array<[number, string, string]> = [
            [10, 'just now', 'now'],
            [180, '3 min ago', '3 min'],
            [3590, '59 min ago', '59 min'],
            [3600, '1 hr ago', '1 h'],
            [23.8 * 3600, '23 hr ago', '23 h'],
            [24 * 3600, 'yesterday', '1 d'],
            [3 * 86400, '3 days ago', '3 d'],
            [70 * 86400, '2 mo ago', '2 mo'],
            [400 * 86400, '1 yr ago', '1 y'],
        ];
        for (const [seconds, long, short] of cases) {
            const at = new Date(now.getTime() - seconds * 1000).toISOString();
            expect(plain(timeAgo(at))).toBe(long);
            expect(plain(shortAgo(at))).toBe(short);
            expect(sticks(timeAgo(at)) && sticks(shortAgo(at))).toBe(true);
        }
        expect(plain(timeAgo(local(2026, 11, 25, 12)))).toBe('in 3 days');
        expect(timeAgo('soon')).toBe('soon');
    });

    it('uses a month name, and the year only when it is another one', () => {
        expect(formatDay(local(2026, 11, 22, 9, 5))).toBe('09:05');
        expect(formatDay(local(2026, 11, 21, 23, 59))).toBe('Yesterday 23:59');
        expect(formatDay(local(2026, 11, 16, 17, 53))).toBe('16 Dec 17:53');
        expect(formatDay(local(2025, 11, 16, 17, 53))).toBe('16 Dec 2025');
        expect(formatDate(local(2026, 11, 22))).toBe('22 Dec');
        expect(formatDateTime(local(2025, 11, 16, 17, 53))).toBe('16 Dec 2025 17:53');
        expect([local(2026, 11, 22, 8), local(2026, 11, 21), local(2026, 11, 15)].map((at) => dayHeading(at))).toEqual([
            'Today',
            'Yesterday',
            'Tue 15 Dec',
        ]);
        expect(formatAbsolute(local(2026, 11, 22, 9, 5, 7))).toMatch(/^Tue 22 Dec 2026, 09:05:07 (GMT|UTC)/);
    });

    it('names a day in as few words as it takes', () => {
        const now = new Date(2026, 11, 24, 12);
        const names = [24, 23, 20, 18, 8].map((day) => formatDayName(local(2026, 11, day, 23, 5), now));
        expect(names).toEqual(['today', 'yesterday', 'Sunday', 'Friday', '8 Dec']);
    });

    it('keeps the time a log line carries', () => {
        expect(formatClock('17:53:24.611')).toBe('17:53:24');
        expect(formatClock(new Date(2026, 11, 22, 9, 5, 7))).toBe('09:05:07');
        expect(formatTime(local(2026, 11, 22, 9, 5, 7))).toBe('09:05');
        expect(formatTime('not a time')).toBe('');
    });

    it('never moves a calendar day to another zone', () => {
        const zone = process.env.TZ;
        for (const TZ of ['Pacific/Kiritimati', 'Pacific/Pago_Pago']) {
            process.env.TZ = TZ;
            expect(calendarDay('2026-12-19')).toBe('19 Dec');
            expect(calendarDay('2025-12-19')).toBe('19 Dec 2025');
        }
        if (zone === undefined) delete process.env.TZ;
        else process.env.TZ = zone;
    });
});

it('knows the calendar day of a moment in a zone, and takes UTC for a zone it does not know', () => {
    expect(calendarDayIn('Asia/Kuala_Lumpur', '2026-12-24T17:00:00Z')).toBe('2026-12-25');
    expect(calendarDayIn('Nowhere/None', '2026-12-24T17:00:00Z')).toBe('2026-12-24');
    expect(calendarWeekday('2026-12-25')).toBe('Fri');
});

it('is the only place that formats', () => {
    const sources = import.meta.glob<string>('../**/*.{ts,tsx}', { query: '?raw', import: 'default', eager: true });
    const own =
        /\.to(Fixed|Precision|Locale\w*)\(|new Intl\.|\? ''\s*:\s*'s'|=== 1 \? '\w+' : '\w+s'|\$\{\w+\.\w+\} (server|site|deploy|backup|worker|domain)\b/;
    const strays = Object.entries(sources)
        .filter(([file, source]) => !/(^\.\/format|\.test)\.tsx?$/.test(file) && own.test(source))
        .map(([file]) => file);
    expect(Object.keys(sources).length).toBeGreaterThan(100);
    expect(strays).toEqual([]);
});
