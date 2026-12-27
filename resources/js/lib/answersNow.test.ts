import { describe, expect, it } from 'vite-plus/test';

import type { HealthCheck, SiteAnswerTimes, SiteStatus } from '@/types/models';

import { answersNow, downWords } from './answersNow';

const NBSP = '\u00a0';
const at = '2026-12-22T12:00:00Z';
const ago = (minutes: number) => new Date(Date.parse(at) - minutes * 60_000).toISOString();
const day = {
    at,
    steps: Array.from({ length: 24 }, () => ({ checks: 60, failed: 0, typical: 40 })),
} as unknown as SiteAnswerTimes;
/** One check a minute, the newest a minute ago. The last `bad` failed. */
const checks = (count: number, bad = 0, code = 503, newest = 1): HealthCheck[] =>
    Array.from({ length: count }, (_, i) => ({
        checked_at: ago(count - 1 - i + newest),
        status_code: i >= count - bad ? code : 200,
        response_ms: 40,
    }));
const now = (status: SiteStatus, pulse: HealthCheck[], minutesLater = 0) =>
    answersNow({ status, pulse, day, now: Date.parse(at) + minutesLater * 60_000 });

describe('a site that is down', () => {
    it('is down since the first of the failed checks in a row, with what the newest one got', () => {
        expect(now('down', checks(60, 4))).toMatchObject({
            state: 'down',
            words: `Down for 4${NBSP}min`,
            last: null,
            got: 'It answers with error 503',
        });
        expect(now('down', checks(60, 4, 0))).toMatchObject({ got: 'It does not answer' });
    });

    it('knows only a part of it when every check that the page has failed', () => {
        expect(now('down', checks(60, 60))).toMatchObject({ words: `Down for over 1${NBSP}h` });
        // A new site that never answered: these are all the checks there were.
        expect(now('down', checks(12, 12))).toMatchObject({ words: `Down for 12${NBSP}min` });
    });

    it('does not count over a gap in the checks', () => {
        // The panel was off for two hours. Nobody knows how the site was then.
        const before = [...checks(20, 0, 200, 126), ...checks(1, 1, 503, 125)];
        expect(now('down', [...before, ...checks(3, 3)])).toMatchObject({ words: `Down for 3${NBSP}min` });
        // Five minutes between two checks are not a gap yet.
        const slow = [...checks(20, 0, 200, 9), ...checks(1, 1, 503, 8), ...checks(3, 3)];
        expect(now('down', slow)).toMatchObject({ words: `Down for 8${NBSP}min` });
    });

    it('does not count on while the page gets nothing new', () => {
        expect(now('down', checks(60, 4), 4)).toMatchObject({ words: `Down for 8${NBSP}min`, last: null });
        expect(now('down', checks(60, 4), 5)).toMatchObject({ words: 'Down', last: ago(1) });
        expect(now('down', checks(60, 4), 20)).toMatchObject({ words: 'Down', last: ago(1) });
        expect(now('down', [])).toMatchObject({ words: 'Down', last: null, got: undefined });
    });

    it('says for how long', () => {
        const words = (minutes: number, over = false) => downWords({ at: ago(minutes), over }, Date.parse(at));
        expect(words(0.4)).toBe('Just went down');
        expect(words(4.4)).toBe(`Down for 4${NBSP}min`);
        expect(words(133)).toBe(`Down for 2${NBSP}h 13${NBSP}min`);
        expect(words(59.7, true)).toBe(`Down for over 59${NBSP}min`);
        expect(words(61, true)).toBe(`Down for over 1${NBSP}h`);
    });
});

it('compares with what is usual only while the newest check is good', () => {
    expect(now('up', checks(60))).toMatchObject({ state: 'answers', usual: 40, change: { words: 'As usual' } });
    expect(now('up', checks(60, 1))).toMatchObject({ state: 'answers', change: null });
    // Back since a moment ago: one answer is no "last hour" to compare.
    const back = (good: number) => [...checks(60 - good, 60 - good, 503, good + 1), ...checks(good)];
    expect(now('up', back(1))).toMatchObject({ change: null, hour: { answers: 1, whole: false } });
    expect(now('up', back(4))).toMatchObject({ change: null });
    expect(now('up', back(5))).toMatchObject({ change: { words: 'As usual' } });
    // A deploy that takes long pauses the checks: how it was before is not "now".
    expect(now('deploying', checks(60), 4)).toMatchObject({ change: { words: 'As usual' } });
    expect(now('deploying', checks(60), 8)).toMatchObject({ state: 'answers', change: null });
});

it('knows a site without checks from one that is not checked any more', () => {
    expect(now('up', [])).toMatchObject({ state: 'none' });
    expect(now('unchecked', [])).toMatchObject({ state: 'stopped', last: null });
    expect(now('unchecked', checks(60, 0, 200, 90))).toMatchObject({
        state: 'stopped',
        last: ago(90),
        hour: { checks: 0, typical: null },
    });
});

it('calls only a whole hour the last hour, and leaves the slowest 5% out of a few checks', () => {
    expect(now('up', checks(60)).hour).toMatchObject({ checks: 60, whole: true, typical: 40, slowest: 40 });
    expect(now('up', checks(12)).hour).toMatchObject({ checks: 12, whole: false, typical: 40, slowest: null });
    // After a pause, checks from before the hour do not count.
    expect(now('up', [...checks(40, 0, 200, 300), ...checks(3)]).hour).toMatchObject({ checks: 3 });
});
