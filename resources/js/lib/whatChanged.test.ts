import { describe, expect, it } from 'vite-plus/test';

import type { HealthCheck, SiteAnswerTimes, SiteChange, WhatChanged } from '@/types/models';

import { apart, beforeIt, changeDetail, changeHref, changeSentence, changeStrip, nearestChange } from './whatChanged';

const since = '2026-12-24T06:00:00Z';
const minutesFrom = (minutes: number) => new Date(Date.parse(since) + minutes * 60_000).toISOString();

const change = (minutes: number, more: Partial<SiteChange> = {}): SiteChange => ({
    kind: 'environment',
    what: 'DB_PASSWORD was changed',
    note: 'The app was restarted at once.',
    by: 'Jo',
    agent: false,
    at: minutesFrom(-minutes),
    good_minutes: null,
    deployment: null,
    server: null,
    ...more,
});
const changed = (...changes: SiteChange[]): WhatChanged => ({ since, hours: 48, changes, more: 0, sees_updates: true });

const pulse: HealthCheck[] = Array.from({ length: 60 }, (_, i) => ({
    status_code: i < 54 ? 200 : 500,
    response_ms: 40,
    checked_at: minutesFrom(i - 54),
}));
const day: SiteAnswerTimes = {
    from: minutesFrom(-24 * 60),
    at: since,
    every: 3600,
    since: null,
    steps: Array.from({ length: 24 }, () => ({ checks: 60, failed: 0, typical: 40 })),
    deploys: [],
};

describe('a change before a site went down', () => {
    it('says how long before, who and what else is known', () => {
        expect(beforeIt(change(0), since)).toBe('Just before');
        expect(beforeIt(change(1), since)).toBe('1\u00a0min before');
        expect(beforeIt(change(200), since)).toBe('3\u00a0h 20\u00a0min before');
        expect(changeSentence(change(2), since)).toBe('2 minutes before that: DB_PASSWORD was changed.');
        expect(changeDetail(change(1, { note: null }))).toBe('Jo');
        expect(changeDetail(change(1, { by: null }))).toBe('The app was restarted at once.');
        expect(changeDetail(change(1))).toBe('Jo. The app was restarted at once.');
        expect(changeDetail(change(41, { note: null, good_minutes: 41, by: 'claude', agent: true }))).toBe(
            'claude, an AI agent. The site answered well for 41 minutes after it.',
        );
    });

    it('is near for half an hour', () => {
        expect(nearestChange(changed(change(30)))?.by).toBe('Jo');
        expect(nearestChange(changed(change(31)))).toBeNull();
        expect(nearestChange(changed())).toBeNull();
        expect(nearestChange(null)).toBeNull();
    });

    it('leads to its own page, and nowhere when there is none', () => {
        expect(changeHref('shop', change(1))).toBe('/sites/shop/environment');
        expect(changeHref('shop', change(1, { kind: 'packages', server: 'web' }))).toBe('/servers/web/updates');
        expect(changeHref('shop', change(1, { kind: 'deploy', deployment: 'run' }))).toBe('/deployments/run');
        expect(changeHref('shop', change(1, { kind: 'deploy' }))).toBeNull();
        expect(changeHref('shop', change(1, { kind: 'server', server: 'web-1' }))).toBe('/servers/web-1');
    });
});

describe('the strip above the changes', () => {
    it('marks each change at the first check after it, and leaves out older ones', () => {
        const strip = changeStrip(changed(change(1), change(41), change(300)), pulse, day);
        expect(strip?.range).toBe('last hour');
        expect(strip?.marks.map(({ at }) => at)).toEqual([53 / 60, 13 / 60]);
        expect(strip?.bars.filter((bar) => bar.fullHeight)).toHaveLength(6);
    });

    it('does not let one slow answer press the others flat', () => {
        const slow = pulse.map((check, i) => (i === 20 ? { ...check, response_ms: 4900 } : check));
        const parts = changeStrip(changed(), slow, day)!.bars.map(({ parts: [part] }) => part);
        expect(parts[20]).toMatchObject({ value: 160, display: expect.stringMatching(/^4\.9/) });
        expect(parts[21].value).toBe(40);
    });

    it('shows hours once the last hour has no good check, and nothing after most of a day', () => {
        const allBad = pulse.map((check) => ({ ...check, status_code: 500 }));
        const later = { ...changed(change(120)), since: minutesFrom(-6 * 60) };
        expect(changeStrip(later, allBad, day)?.range).toBe('last 24 hours');
        expect(changeStrip({ ...later, since: minutesFrom(-23 * 60) }, allBad, day)).toBeNull();
        expect(changeStrip(later, [], { ...day, steps: [{ checks: 0, failed: 0 }] })).toBeNull();
    });

    it('keeps the nearest of the marks that would lie on each other', () => {
        const marks = [0.9, 0.88, 0.5].map((at) => ({ change: change(1), at }));
        expect(apart(marks, 0.05).map(({ at }) => at)).toEqual([0.9, 0.5]);
    });
});
