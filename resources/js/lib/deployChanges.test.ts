import { describe, expect, it } from 'vite-plus/test';

import type { DeployChanges, DeploymentStep, GoingBack } from '@/types/models';

import {
    changesLayout,
    commitsTitle,
    failedChecks,
    goesAndStays,
    liveNews,
    noList,
    pathChips,
    slowerThanUsual,
    stepLengths,
    togetherSentence,
    unchanged,
} from './deployChanges';

const at = '2026-12-24T06:00:00Z';
const later = (minutes: number) => Date.parse(at) + minutes * 60_000;
const side = { minutes: 60, checks: 60, failed: 0, ms: 118 };
const commit = (author: string) => ({ sha: '8c1f2ab', title: 'Ship gift cards', author });
const key = (name: string) => ({ name, what: 'new' as const, by: 'Sam', agent: false, at });

const changes = (more: Partial<DeployChanges> = {}): DeployChanges => ({
    source: 'listed',
    commits: [commit('Sam'), commit('Jo')],
    total: 2,
    files: null,
    keys: [],
    more_keys: 0,
    php: [],
    migrations: { names: [], count: 0 },
    compare_url: null,
    before: null,
    nothing_before: true,
    live: true,
    live_from: at,
    live_until: null,
    next: null,
    health: null,
    ...more,
});

const step = (position: number, duration_ms: number, usual: number | null = null): DeploymentStep => ({
    position,
    key: `step_${position}`,
    label: `Step ${position}`,
    status: 'ok',
    duration_ms,
    typical_duration_ms: usual,
});

describe('what went live', () => {
    it('counts commits and people, and says when the list is not whole', () => {
        expect(commitsTitle(changes())).toBe('2 commits by 2 people');
        expect(commitsTitle(changes({ commits: [commit('Sam')], total: 1 }))).toBe('1 commit');
        expect(commitsTitle(changes({ total: 2047 }))).toBe('2,047 commits, the newest 2 are here');
    });

    it('says in one sentence what came with it', () => {
        const all = changes({
            migrations: { names: ['create_gift_cards'], count: 1 },
            keys: [key('GIFT_CARD_KEY')],
            more_keys: 1,
        });
        expect(togetherSentence(all)).toBe(
            '2 commits and 1 migration went live with it. 2 environment keys changed since the release before.',
        );
        expect(pathChips(all).map((chip) => chip.text)).toEqual(['2 commits', '1 migration', '2 keys']);
        expect(togetherSentence(changes({ source: 'missing', commits: [], total: 0 }))).toBe(
            'The list of commits is missing.',
        );
    });

    it('has an own reason for every list that is not there', () => {
        const reasons = Object.entries(noList).filter(([source]) => source !== 'listed');
        expect(reasons).toHaveLength(11);
        expect(new Set(reasons.map(([, reason]) => reason?.why)).size).toBe(11);
    });

    it('says what did not change, and only what is known', () => {
        expect(unchanged(changes())).toBe('No migration ran and no environment key changed.');
        expect(unchanged(changes({ source: 'unknown' }))).toBe('No migration ran.');
        expect(unchanged(changes({ keys: [key('A')], migrations: { names: ['a'], count: 1 } }))).toBeNull();
    });
});

describe('how it goes since then', () => {
    it('is green only when the site is up and not worse than before', () => {
        const health = (verdict: 'same' | 'slower' | 'failing') =>
            liveNews(changes({ health: { verdict, before: side, now: side } }), later(47), false);
        expect(health('same')).toEqual({ tone: 'ok', title: 'Live for 47\u00a0min, and as healthy as before.' });
        expect(health('slower').tone).toBe('quiet');
        expect(health('failing').tone).toBe('warn');
        expect(liveNews(changes(), later(47), true).tone).toBe('bad');
        expect(liveNews(changes(), later(47), false, true).tone).toBe('quiet');
    });

    it('says how long a replaced one was live', () => {
        const replaced = changes({ live: false, live_until: new Date(later(42)).toISOString() });
        expect(liveNews(replaced, later(900), true)).toEqual({ tone: 'quiet', title: 'It was live for 42\u00a0min.' });
    });

    it('counts the failed checks of both sides', () => {
        expect(failedChecks(side, side, true)).toBe('None before, none now');
        expect(failedChecks(side, { ...side, failed: 3 }, false)).toBe('None before, 3 of 60 then');
    });
});

describe('the steps by length', () => {
    it('names the long ones and counts the short ones', () => {
        const lengths = stepLengths([step(1, 60), step(2, 1800), step(3, 40), step(4, 2100)]);
        expect(lengths.long.map((one) => one.position)).toEqual([4, 2]);
        expect([lengths.short.length, lengths.shortMs, lengths.usual]).toEqual([2, 100, null]);
    });

    it('names a single short step and leaves out one that did not run', () => {
        const lengths = stepLengths([step(1, 2000, 1900), step(2, 50, 50), { ...step(3, 0), status: 'skipped' }]);
        expect(lengths.long).toHaveLength(2);
        expect([lengths.short.length, lengths.usual]).toEqual([0, 1950]);
    });

    it('keeps what was left out, but not a way back that nobody needed', () => {
        const tried = { ...step(2, 0), key: 'try_release', status: 'skipped' as const };
        const back = { ...step(3, 0), key: 'rollback', status: 'skipped' as const };
        expect(stepLengths([step(1, 2000), tried, back]).skipped).toEqual([tried]);
    });

    it('names a step that failed, however short it was', () => {
        const failed = { ...step(4, 10), status: 'failed' as const };
        const lengths = stepLengths([step(1, 2100), step(2, 60), step(3, 40), failed]);
        expect(lengths.long).toContain(failed);
        expect(lengths.short).toHaveLength(2);
    });

    it('marks only a step that is clearly slower than usual', () => {
        expect(slowerThanUsual(step(1, 9000, 4000))).toBe(true);
        expect(slowerThanUsual(step(1, 40_000, 36_000))).toBe(false);
        expect(slowerThanUsual(step(1, 1200, 600))).toBe(false);
        expect(slowerThanUsual(step(1, 1800))).toBe(false);
    });
});

it('puts the side column only beside a list of about its height', () => {
    const health = { verdict: 'same' as const, before: side, now: side };
    expect(changesLayout(changes({ health }))).toBe('stack');
    const full = {
        health,
        commits: Array.from({ length: 6 }, () => commit('Sam')),
        keys: [key('A'), key('B')],
        migrations: { names: ['a'], count: 1 },
        files: { total: 42, app: 42, pages: 0, tests: 0, database: 0, more: false },
    };
    expect(changesLayout(changes(full))).toBe('column');
    const keys = ['A', 'B', 'C', 'D', 'E'].map(key);
    const names = keys.map(({ name }) => name);
    expect(changesLayout(changes({ ...full, keys, migrations: { names, count: 5 } }))).toBe('stack');
});

describe('a rollback', () => {
    const back: GoingBack = {
        commits: 6,
        titles: ['Ship gift cards'],
        deploys: 1,
        migrations: { names: ['2026_12_20_101500_create_gift_cards'], count: 1 },
        keys: ['A', 'B', 'C'],
        more_keys: 0,
        php: [],
    };

    it('says what goes away and what stays', () => {
        expect(goesAndStays(back)).toEqual({
            goes: '6 commits',
            titles: ['Ship gift cards'],
            stays: ['1 migration: create_gift_cards', '3 environment keys'],
        });
    });

    it('does not count commits it does not know', () => {
        const unknown = goesAndStays({ ...back, commits: null, deploys: 3 });
        expect(unknown.goes).toBe('The code of 3 deploys');
        expect(unknown.titles).toEqual([]);
    });
});
