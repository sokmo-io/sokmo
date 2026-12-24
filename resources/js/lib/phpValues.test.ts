import { expect, it } from 'vite-plus/test';

import type { PhpMore, PhpValues } from '@/types/models';

import {
    aboutMore,
    FINISH_SECONDS,
    maxMemory,
    nextPhp,
    phpChanges,
    phpCap,
    phpHelp,
    phpHit,
    phpMost,
    phpNumbers,
    phpRaised,
    phpTooSmall,
    phpUse,
    withMore,
    withPhp,
} from './phpValues';

const usual: PhpValues['usual'] = {
    memory: 128,
    processes: 16,
    start: 'ready',
    upload: 64,
    seconds: 30,
    fields: 1000,
};
const uploads: PhpMore = {
    ini: 'max_file_uploads',
    name: 'Files in one upload',
    about: '',
    unit: '',
    switch: false,
    least: 1,
    most: 500,
    step: 10,
    usual: 20,
    from_off: null,
};
const timeout: PhpMore = {
    ...uploads,
    ini: 'request_terminate_timeout',
    name: 'End a request after',
    unit: 's',
    least: 30,
    most: 3600,
    step: 30,
    usual: 0,
    from_off: 300,
};
const values = {
    usual,
    more: [uploads, timeout],
    chosen: {},
    memory: { total: 3891, kept: 1152, database: true },
    neighbours: 2,
} as unknown as PhpValues;

it('stores only what differs from the default', () => {
    const more = withPhp({}, 'memory', 256, usual);
    expect(more).toEqual({ memory: 256 });
    expect(withPhp(more, 'start', 'needed', usual)).toEqual({ memory: 256, start: 'needed' });
    expect(withPhp(more, 'memory', 128, usual)).toEqual({});
    expect(phpChanges(values, {}, more)).toEqual([
        { key: 'memory', name: 'Memory for one request', was: '128\u00A0MB', now: '256\u00A0MB' },
    ]);
    expect(phpChanges(values, more, more)).toEqual([]);
});

it('goes from step to step and stops at the ends', () => {
    const ends: [number, number] = [32, 2048];
    expect(nextPhp(phpNumbers.memory, 128, true, ends)).toBe(160);
    expect(nextPhp(phpNumbers.memory, 130, true, ends)).toBe(160);
    expect(nextPhp(phpNumbers.memory, 130, false, ends)).toBe(128);
    expect(nextPhp(phpNumbers.memory, 2048, true, ends)).toBe(2048);
    expect(nextPhp(phpNumbers.memory, 32, false, ends)).toBe(32);
});

it('stores the values that few apps need in the same way', () => {
    const more = withMore({ memory: 256 }, uploads, 50);
    expect(more).toEqual({ memory: 256, more: { max_file_uploads: 50 } });
    expect(withMore(withMore(more, timeout, 300), uploads, 20).more).toEqual({ request_terminate_timeout: 300 });
    expect(withMore(more, uploads, 20)).toEqual({ memory: 256 });
    const all = withMore({ ...more, block_commands: true }, timeout, 300);
    expect(phpChanges(values, { memory: 256 }, all).map(({ was, now }) => [was, now])).toEqual([
        ['Off', 'On'],
        ['20', '50'],
        ['Off', '300\u00A0s'],
    ]);
});

it('goes from off to a sensible number, and back to off', () => {
    const about = aboutMore(timeout);
    expect(nextPhp(about, 0, true, [30, 3600])).toBe(300);
    expect(nextPhp(about, 60, false, [30, 3600])).toBe(30);
    expect(nextPhp(about, 30, false, [30, 3600])).toBe(0);
    expect(nextPhp(maxMemory(256, 4096), 0, true, [256, 4096])).toBe(512);
});

it('counts the most memory that a request may ask for', () => {
    expect(phpUse(values, { max_memory: 512, processes: 4 })).toMatchObject({ memory: 512, most: 2048 });
    expect(phpUse({ ...values, max_memory_since: '8.5' }, { max_memory: 512 })).toMatchObject({ memory: 128 });
    // It is never less than what each request has anyway.
    expect(withPhp({ max_memory: 256 }, 'memory', 512, usual)).toEqual({ memory: 512, max_memory: 512 });
});

it('warns about memory only when somebody chose too much', () => {
    expect(phpUse(values, {})).toMatchObject({ most: 2048, room: 2739, free: 691, tooMuch: false });
    expect(phpUse(values, { memory: 192 })).toMatchObject({ most: 3072, free: -333, tooMuch: true });
    // On 1 GB the defaults alone are above the room.
    const small = { ...values, usual: { ...usual, processes: 4 }, memory: { total: 957, kept: 600, database: true } };
    expect(phpUse(small, {})).toMatchObject({ free: 357 - 512, tooMuch: false });
    expect(phpUse(small, { processes: 3 })).toMatchObject({ tooMuch: false });
    expect(phpUse(small, { processes: 5 })).toMatchObject({ tooMuch: true });
});

it('has no picture before the server was read', () => {
    expect(phpUse({ ...values, memory: null }, {})).toBeNull();
    expect(phpUse({ ...values, usual: { ...usual, processes: null } }, {})).toBeNull();
});

const at = '2026-12-22T04:00:00Z';
const used = (more: object = {}, hits: object = {}): PhpValues =>
    ({
        ...values,
        limits: {
            memory: [32, 2048],
            processes: [1, 64],
            upload: [1, 2048],
            seconds: [5, 3600],
            fields: [100, 100_000],
            max_memory: [32, 4096],
            job_memory: [128, 4096],
        },
        used: { read_at: at, since: at, requests: 9, processes: { most: 5, at }, ...more, hits },
    }) as unknown as PhpValues;

it('gives the most that was used in the unit of the value', () => {
    const { used: seen } = used({ memory: { most: 62 * 1024 ** 2, at }, seconds: { most: 1500, at } });
    expect(phpMost(seen!, 'memory')).toEqual({ value: 62, at });
    expect(phpMost(seen!, 'seconds')?.value).toBe(1.5);
    expect(phpMost(seen!, 'processes')?.value).toBe(5);
    expect(phpMost(seen!, 'upload')).toBeNull();
});

it('forgets a limit that was hit before the values changed', () => {
    const hit = { count: 3, last: at };
    const seen = used({}, { memory: hit });
    expect(phpHit(seen, 'memory')).toEqual(hit);
    expect(phpHit(seen, 'seconds')).toBeNull();
    expect(phpHit({ ...seen, changed_at: '2026-12-22T03:59:00Z' }, 'memory')).toEqual(hit);
    expect(phpHit({ ...seen, changed_at: '2026-12-22T04:01:00Z' }, 'memory')).toBeNull();
});

it('suggests what helps and fits the server', () => {
    // 16 with 192 MB do not fit, 14 do, and no more than 5 were busy.
    expect(phpHelp(used(), {}, 'memory')).toEqual({ memory: 192, processes: 14 });
    expect(phpHelp(used({ processes: { most: 15, at } }), {}, 'memory')).toBeNull();
    expect(phpHelp(used({ processes: undefined }), {}, 'memory')).toBeNull();
    expect(phpHelp({ ...used(), memory: { total: 7937, kept: 1500, database: true } }, {}, 'memory')).toEqual({
        memory: 192,
    });
    expect(phpHelp(used(), {}, 'processes')).toEqual({ processes: 21 });
    expect(phpHelp({ ...used(), chosen: { memory: 256 } }, { memory: 256 }, 'processes')).toBeNull();
    expect(phpHelp(used(), {}, 'seconds')).toEqual({ seconds: 60 });
    expect(phpHelp({ ...used(), chosen: { seconds: 600 } }, { seconds: 600 }, 'seconds')).toBeNull();
    expect(phpHelp(used(), {}, 'fields')).toEqual({ fields: 2500 });
});

it('suggests a limit when the app gives a page more memory than the limit says', () => {
    const page = (mb: number, at = '2026-12-23T10:00:00Z') => used({ memory: { most: mb * 1024 ** 2, at } });
    expect(phpRaised(page(128))).toBeNull();
    expect(phpRaised(page(143))?.value).toBe(143);
    // What a page took before the values changed says nothing about them.
    expect(phpRaised({ ...page(143), changed_at: '2026-12-23T11:00:00Z' })).toBeNull();
    const large = { total: 63_000, kept: 1500, database: true };
    // Both, because PHP gives nothing to an app that asks for more than the most.
    expect(phpCap({ ...page(143), memory: large }, {})).toEqual({ memory: 256, max_memory: 256 });
    // With room to grow: 250 of 256 MB would be the next page that fails.
    expect(phpCap({ ...page(250), memory: large }, {})).toEqual({ memory: 512, max_memory: 512 });
    // No fewer processes than were busy at once.
    const quiet = page(143);
    expect(phpCap(quiet, {})).toEqual({ memory: 256, max_memory: 256, processes: 10 });
    quiet.used = { ...quiet.used!, processes: { most: 11, at: '2026-12-23T10:00:00Z' } };
    expect(phpCap(quiet, {})).toBeNull();
    expect(phpCap({ ...page(4000), memory: large }, {})).toBeNull();
});

it('knows when the largest page has no room any more', () => {
    const page = (mb: number) => used({ memory: { most: mb * 1024 ** 2, at: '2026-12-23T10:00:00Z' } });
    expect(phpTooSmall(page(100), {})).toBeNull();
    expect(phpTooSmall(page(100), { memory: 64 })).toBe(100);
    expect(phpTooSmall(page(203), { max_memory: 160 })).toBe(203);
    expect(phpTooSmall(page(203), { memory: 256, max_memory: 256 })).toBeNull();
    // It raises its own limit, so a lower normal one changes nothing for it.
    expect(phpTooSmall(page(203), { memory: 64 })).toBeNull();
});

it('gives open requests as long as the pool file does', () => {
    const [pool] = Object.values(
        import.meta.glob<string>('../../../ops/templates/site-php-web.conf', {
            query: '?raw',
            import: 'default',
            eager: true,
        }),
    );
    expect(pool).toContain(`\nprocess_control_timeout = ${FINISH_SECONDS}s\n`);
});
