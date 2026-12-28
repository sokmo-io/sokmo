import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vite-plus/test';

import type { Project } from '@/lib/findings';
import { redisFor } from '@/lib/newSiteRedis';
import type { ServerOption } from '@/types/models';

import { RedisFields } from './RedisFields';
import type { NewSite } from './useNewSite';

vi.mock('@inertiajs/react', () => ({ Link: 'a' }));

type Offer = NonNullable<ServerOption['redis']>;
const offer: Offer = { limit_mb: 64, memory: 'enough' };
const code = (kind: string, more: object = {}) =>
    ({ kind: { value: kind, certainty: 'found', file: 'x' }, running: [], ...more }) as unknown as Project;
const uses = (value: string, file: string) => ({ redis: { value, file, certainty: 'found' as const } });
const horizon = code('laravel_php', {
    ...uses('laravel/horizon', 'composer.json'),
    running: [{ feature: 'horizon', certainty: 'found', file: 'composer.json', supported: true }],
});

function seen({
    wish = null,
    project = null,
    redis = offer,
    queues = [],
    error,
    place = 'local',
}: {
    wish?: boolean | null;
    project?: Project | null;
    redis?: Offer;
    queues?: string[];
    error?: string;
    place?: string;
} = {}) {
    const server = { name: 'web-1', redis } as ServerOption;
    const site = {
        redis: redisFor({ wish, project, runtime: 'php', server }),
        database: { place, kind: 'mysql' },
        server,
        form: { data: { queues }, clearErrors: vi.fn(), setData: vi.fn() },
        errors: { redis: error },
    } as unknown as NewSite;
    return renderToStaticMarkup(<RedisFields site={site} />);
}

const picked = (html: string) =>
    [...html.matchAll(/<input[^>]*>/g)].map(([input]) => input).find((input) => input.includes('checked'));

it('suggests Redis only when the code asks for it, and says what does', () => {
    const plain = seen();
    expect(picked(plain)).toContain('value="no"');
    expect(plain).not.toContain('Suggested');
    expect(plain).toContain('Redis is fast memory beside your app.');
    expect(plain).toContain('Your code can keep anything there. You can also add it later.');
    expect(plain).toContain('Cache and jobs are in MySQL.');

    const asked = seen({ project: code('laravel_php', uses('predis/predis', 'composer.json')) });
    expect(picked(asked)).toContain('value="yes"');
    expect(asked).toMatch(/Suggested/);
    expect(asked).toMatch(/Your app asks for Redis: <code>predis\/predis<\/code> in composer.json/);
    expect(asked).toContain('up to 64 MB');
    // What a person chose stays.
    expect(picked(seen({ wish: false, project: horizon }))).toContain('value="no"');
    expect(picked(seen({ wish: true }))).toContain('value="yes"');
});

it('says the truth about Horizon on both sides of the choice', () => {
    const on = seen({ project: horizon });
    expect(on).toContain('The usual workers do the jobs at first, and look only at the queue default');
    expect(on).toContain('name them under Advanced.');
    expect(on).toContain('Once the site runs, you can choose Horizon in Settings.');
    expect(seen({ project: horizon, queues: ['high', 'mail'] })).toContain('high and mail');
    expect(seen({ project: horizon, wish: false })).toContain('Horizon works only with Redis.');
});

it('suggests none on a small server, and offers it all the same', () => {
    const html = seen({ project: horizon, redis: { limit_mb: 32, memory: 'small' } });
    expect(picked(html)).toContain('value="no"');
    expect(html).toContain('web-1 has little memory');
    expect(html).not.toContain('disabled');
});

it('suggests none while nobody knows the memory of the server', () => {
    const unread: Offer = { limit_mb: 64, memory: 'unknown' };
    const html = seen({ project: horizon, redis: unread });
    expect(picked(html)).toContain('value="no"');
    expect(html).not.toContain('Suggested');
    expect(html).toContain('does not know yet how much memory web-1 has');
    expect(picked(seen({ wish: true, project: horizon, redis: unread }))).toContain('value="yes"');
});

it('cannot be chosen where the server has no room, and says why', () => {
    const refusal = 'All Redis on web-1 together may have 64 MB.';
    const html = seen({ wish: true, project: horizon, redis: { limit_mb: null, memory: 'enough', refusal } });
    expect(picked(html)).toContain('value="no"');
    expect(html).toContain('disabled');
    expect(html).toContain('Not possible yet.');
    expect(html).toContain(refusal);
    expect(html).not.toContain('Suggested');
});

it('keeps a Rust app without the feature out of Redis', () => {
    const server = { name: 'web-1', redis: offer } as ServerOption;
    const of = (built: boolean | null) =>
        redisFor({ wish: true, project: code('laravel_rust', { built_with_redis: built }), runtime: 'rust', server });
    expect(of(false).chosen).toBe(false);
    expect(of(false).refusal).toContain('Cargo.toml');
    expect(of(true).chosen).toBe(true);
    // Nobody could read it, so a person may know better.
    expect(of(null).chosen).toBe(true);
});

it('shows what the server answered, and no database that is not there', () => {
    expect(seen({ error: 'There is no room now.' })).toContain('There is no room now.');
    expect(seen({ place: 'none' })).toContain('Nothing more to install.');
});

it('sends the limit that the card shows', () => {
    const server = { name: 'web-1', redis: { limit_mb: 32, memory: 'enough' } } as ServerOption;
    expect(redisFor({ wish: true, runtime: 'php', server }).sent).toBe(32);
    expect(redisFor({ wish: false, runtime: 'php', server }).sent).toBeNull();
});

it('counts the memory with the Redis that is chosen, and without it', () => {
    const redis: Offer = { limit_mb: 64, kept_mb: 134, memory: 'enough', php_full: 'It holds about 17.' };
    const on = (wish: boolean, more: Partial<ServerOption> = {}) =>
        redisFor({ wish, runtime: 'php', server: { name: 'web-1', redis, ...more } as ServerOption });
    expect([on(true).kept, on(true).phpFull]).toEqual([134, 'It holds about 17.']);
    expect([on(false).kept, on(false).phpFull]).toEqual([0, undefined]);
    expect(on(false, { php_full: 'It holds about 19.' }).phpFull).toBe('It holds about 19.');
});

it('has no card without an answer about Redis', () => {
    expect(redisFor({ wish: null, runtime: 'php' }).offered).toBe(false);
    expect(redisFor({ wish: null, runtime: 'php' }).chosen).toBe(false);
});
