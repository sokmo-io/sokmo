import { describe, expect, it } from 'vite-plus/test';

import { siteDetail } from './siteTesting';
import type { RedisChange, RedisNow, SiteRedis } from '@/types/redis';

import {
    answerOf,
    isHigh,
    jobsInRedis,
    keeper,
    keptBy,
    linesFor,
    newsOf,
    placesOnAdd,
    queueNews,
    setupStates,
    sidesOf,
    yourLines,
} from './redis';

const MIB = 1024 * 1024;
const line = (key: string, now: string | null, value: string | null, why: 'your_value' | null = null) => ({
    key,
    now,
    hidden: false,
    new: value,
    new_hidden: false,
    why,
});
const page = (more: Partial<SiteRedis> = {}): SiteRedis => ({
    redis: null,
    connected: false,
    places: { cache: false, queue: false, sessions: false },
    settings: {
        connection: [line('REDIS_HOST', null, '/run/shop-redis/redis.sock')],
        cache: [line('CACHE_STORE', 'database', 'redis')],
        queue: [line('QUEUE_CONNECTION', 'database', 'redis')],
        sessions: [line('SESSION_DRIVER', null, 'redis')],
    },
    wrote: [],
    unfit: null,
    agent: null,
    room: { memory: 3891, most: 1024, others: 0 },
    choices: [64, 128, 256],
    suggested: 128,
    highest: 1024,
    least: 16,
    ran: true,
    horizon: false,
    unwatched: null,
    queue_elsewhere: false,
    queue_blocked: null,
    shares_user_with: [],
    socket: '/run/shop-redis/redis.sock',
    ...more,
});
const has = (places: Partial<SiteRedis['places']> = {}, more: Partial<SiteRedis> = {}) =>
    page({
        redis: { id: 7, limit_mb: 128, version: '8.1.1', unsure: false },
        connected: true,
        places: { cache: false, queue: false, sessions: false, ...places },
        ...more,
    });
const now = (used: number, more: Partial<NonNullable<RedisNow['status']>> = {}): RedisNow => ({
    status: {
        running: true,
        version: '8.1.1',
        used_bytes: used * MIB,
        limit_bytes: 128 * MIB,
        jobs: 0,
        ...more,
    },
    waiting: { state: 'none' },
});
const site = siteDetail({ server_name: 'fra-app-1', database_kind: 'mariadb' });
const clock = Date.parse('2026-12-28T12:00:00Z');
const change = (more: Partial<RedisChange> = {}): RedisChange => ({
    id: 1,
    kind: 'add',
    limit_mb: 128,
    places: { cache: true, queue: false, sessions: false },
    step: 'server',
    state: 'running',
    actor: 'Alex',
    error: null,
    note: null,
    note_about: null,
    created_at: '2026-12-28T11:58:00Z',
    finished_at: null,
    ...more,
});
const says = (one: SiteRedis, read?: RedisNow | null, last?: RedisChange) => {
    const { tone, title, text } = answerOf({ page: one, now: read, change: last, site, clock });
    return [tone, `${title} ${text}`.trim()];
};

describe('where a site keeps things', () => {
    it('calls the database of the site by its name', () => {
        expect(keeper('database', site)).toEqual({ name: 'MariaDB', part: 'mariadb' });
        expect(keeper(null, site).name).toBe('MariaDB');
        expect(keeper('database', { database_kind: 'sqlite' }).name).toBe('SQLite');
        expect(keeper('sync', site).name).toBe('No queue');
        expect(keeper('sqs', site).name).toBe('sqs');
    });

    it('puts the three into groups, and shows Redis first in the plan', () => {
        const plan = page({
            settings: { ...page().settings, cache: [line('CACHE_STORE', 'file', 'redis')] },
        });
        expect(keptBy(plan, site).map(({ keeper: at, places }) => [at.name, places])).toEqual([
            ['Files on the server', ['cache']],
            ['MariaDB', ['queue', 'sessions']],
        ]);
        expect(keptBy(plan, site, placesOnAdd(plan)).map(({ keeper: at, places }) => [at.name, places])).toEqual([
            ['Redis', ['cache']],
            ['MariaDB', ['queue', 'sessions']],
        ]);
    });

    it('goes back to the place that the server names', () => {
        const one = has(
            { cache: true },
            {
                settings: { ...page().settings, cache: [line('CACHE_STORE', 'redis', 'file')] },
            },
        );
        expect(sidesOf(one, 'cache', site)).toEqual({
            now: { name: 'Redis', part: 'redis' },
            other: { name: 'Files on the server' },
        });
    });

    it('goes on with what somebody chose, and moves a queue only when it is empty', () => {
        const chosen = { cache: false, queue: true, sessions: true };
        const last = change({ state: 'failed', places: chosen });
        const half = page({ redis: { id: 7, limit_mb: 64, version: null, unsure: false } });
        expect(placesOnAdd(half, last, now(0))).toEqual(chosen);
        const jobs: RedisNow = { ...now(0), waiting: { state: 'some', jobs: 3 } };
        expect(placesOnAdd(half, last, jobs)).toEqual({ ...chosen, queue: false });
        expect(placesOnAdd({ ...half, queue_elsewhere: true }, last, now(0)).queue).toBe(false);
        // Somebody moved the cache since, and it stays there.
        const moved = { ...half, places: { cache: true, queue: false, sessions: false } };
        expect(placesOnAdd(moved, last, now(0))).toEqual({ ...chosen, cache: true });
        // Nothing is left of an addition that the server refused.
        expect(placesOnAdd(page(), last, now(0))).toEqual({ cache: true, queue: false, sessions: false });
    });

    it('writes the lines of what moves, and asks about those of a person', () => {
        const one = page({
            settings: { ...page().settings, cache: [line('CACHE_STORE', 'file', 'redis', 'your_value')] },
        });
        const lines = linesFor(one, placesOnAdd(one));
        expect(lines.map(({ key }) => key)).toEqual(['REDIS_HOST', 'CACHE_STORE']);
        expect(yourLines(lines).map(({ key }) => key)).toEqual(['CACHE_STORE']);
    });
});

describe('the queue', () => {
    const at = keeper('database', site);

    it('moves only when the server counted none', () => {
        expect(queueNews(undefined, at)).toEqual({ moves: false });
        expect(queueNews({ state: 'none' }, at)).toEqual({ moves: true, words: 'No jobs are waiting in MariaDB.' });
        expect(queueNews({ state: 'some', jobs: 18 }, at)).toEqual({
            moves: false,
            words: '18 jobs in MariaDB are not done yet. Move the queue once they are.',
        });
        expect(queueNews({ state: 'some', jobs: 1 }, keeper('redis', site)).words).toBe(
            '1 job in Redis is not done yet. Redis keeps it even when full.',
        );
        expect(queueNews({ state: 'unknown', why: 'no_answer' }, at).moves).toBe(false);
    });

    it('counts what stops the removal', () => {
        expect(jobsInRedis(has({ queue: true }), now(10, { jobs: 3 }))).toBe(3);
        // The queue moved away, and jobs stayed behind.
        expect(jobsInRedis(has(), now(10, { jobs: 2 }))).toBe(2);
        // Jobs in the database are no reason to keep Redis.
        expect(jobsInRedis(has(), { ...now(10), waiting: { state: 'some', jobs: 9 } })).toBe(0);
        expect(jobsInRedis(has(), null)).toBe(0);
    });
});

describe('the sentence at the top', () => {
    it('says what the site really uses it for', () => {
        expect(says(has({ cache: true }), now(60))).toEqual([
            'ok',
            'Redis is running. shop keeps saved answers there, so pages load faster.',
        ]);
        expect(says(has({ queue: true, sessions: true }), now(60))).toEqual([
            'ok',
            'Redis is running. shop keeps background jobs and sign-ins there.',
        ]);
        // Neither cache nor queue: that is a good state, and nothing says that it is unused.
        expect(says(has(), now(1))).toEqual(['ok', 'Redis is running. Your code can keep anything there.']);
    });

    it('asks for room from 80 percent on', () => {
        expect(isHigh(now(102))).toBe(false);
        expect(isHigh(now(103))).toBe(true);
        expect(says(has({ queue: true }), now(119, { jobs: 18 }))).toEqual([
            'warn',
            'Redis is almost full. 18 jobs are not done yet. Raise the limit to make room for new jobs.',
        ]);
        expect(says(has({ cache: true }), now(119))[1]).toBe(
            'Redis is almost full. Raise the limit to make room for new data.',
        );
    });

    it('tells no answer from a Redis that does not run', () => {
        expect(says(has(), null)[1]).toContain('Sokmo cannot read Redis now.');
        expect(says(has(), now(0, { running: false, stopped: true }))[0]).toBe('bad');
        expect(says(has(), now(0, { running: false }))).toEqual([
            'warn',
            'Redis does not answer. It may only be busy. Sokmo asks again by itself.',
        ]);
        expect(says(has({}, { connected: false }), now(1))[1]).toContain('shop does not use it');
    });

    it('says why there can be none', () => {
        const old = page({ agent: { server: 'a', has: '0.18.0', needs: '0.19.0' } });
        expect(says(old)[1]).toContain('Redis needs sokmo-agent 0.19.0, and this server has 0.18.0.');
        const full = page({ highest: null, room: { memory: 957, most: 134, others: 128 } });
        expect(says(full)[1]).toContain('may have 134 MB');
        expect(says(full)[1]).toContain('128 MB of it, and one needs at least 16 MB');
        expect(says(page({ unfit: 'own_redis' }))[1]).toContain('uses a Redis of its own');
        expect(says(page())[1]).toContain('Your site works without Redis.');
    });

    it('follows a change, and tells a failure for three days', () => {
        expect(says(page(), undefined, change())[0]).toBe('busy');
        expect(says(page(), undefined, change({ step: 'undo', error: 'It did not answer.' }))[1]).toBe(
            'The old settings are going back. It did not answer.',
        );
        const failed = change({ state: 'failed', error: 'No room on the disk.', finished_at: '2026-12-27T12:00:00Z' });
        expect(says(page(), undefined, failed)).toEqual(['bad', 'Redis was not added. No room on the disk.']);
        expect(newsOf(failed, clock + 3 * 86_400_000)).toBeNull();
        expect(newsOf(change({ state: 'done', finished_at: '2026-12-28T11:59:00Z' }), clock)).toBeNull();
    });
});

it('shows how far the setup is', () => {
    expect(setupStates(null)).toBeNull();
    expect(setupStates(change())).toEqual(['running', 'pending', 'pending']);
    expect(setupStates(change({ step: 'environment' }))).toEqual(['ok', 'running', 'running']);
    expect(setupStates(change({ step: 'undo' }))).toEqual(['ok', 'rolled-back', 'running']);
    expect(setupStates(change({ kind: 'limit' }))).toBeNull();
    expect(setupStates(change({ state: 'failed' }))).toBeNull();
});
