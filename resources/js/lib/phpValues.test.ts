import { expect, it } from 'vite-plus/test';

import type { PhpValues } from '@/types/models';

import { nextPhp, phpChanged, phpHelp, phpHit, phpMost, phpUse, withPhp } from './phpValues';

const usual: PhpValues['usual'] = {
    memory: 128,
    processes: 16,
    start: 'ready',
    upload: 64,
    seconds: 30,
    fields: 1000,
};
const values = { usual, chosen: {}, memory: { total: 3891, kept: 1152 }, neighbours: 2 } as unknown as PhpValues;

it('stores only what differs from the default', () => {
    const more = withPhp({}, 'memory', 256, usual);
    expect(more).toEqual({ memory: 256 });
    expect(withPhp(more, 'start', 'needed', usual)).toEqual({ memory: 256, start: 'needed' });
    expect(withPhp(more, 'memory', 128, usual)).toEqual({});
    expect(phpChanged({}, more)).toEqual(['memory']);
    expect(phpChanged(more, more)).toEqual([]);
});

it('goes from step to step and stops at the ends', () => {
    const ends: [number, number] = [32, 2048];
    expect(nextPhp('memory', 128, true, ends)).toBe(160);
    expect(nextPhp('memory', 130, true, ends)).toBe(160);
    expect(nextPhp('memory', 130, false, ends)).toBe(128);
    expect(nextPhp('memory', 2048, true, ends)).toBe(2048);
    expect(nextPhp('memory', 32, false, ends)).toBe(32);
});

it('warns about memory only when somebody chose too much', () => {
    expect(phpUse(values, {})).toMatchObject({ most: 2048, room: 2739, free: 691, tooMuch: false });
    expect(phpUse(values, { memory: 192 })).toMatchObject({ most: 3072, free: -333, tooMuch: true });
    // On 1 GB the defaults alone are above the room.
    const small = { ...values, usual: { ...usual, processes: 4 }, memory: { total: 957, kept: 600 } };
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
    expect(phpHelp({ ...used(), memory: { total: 7937, kept: 1500 } }, {}, 'memory')).toEqual({ memory: 192 });
    expect(phpHelp(used(), {}, 'processes')).toEqual({ processes: 21 });
    expect(phpHelp({ ...used(), chosen: { memory: 256 } }, { memory: 256 }, 'processes')).toBeNull();
    expect(phpHelp(used(), {}, 'seconds')).toEqual({ seconds: 60 });
    expect(phpHelp({ ...used(), chosen: { seconds: 600 } }, { seconds: 600 }, 'seconds')).toBeNull();
    expect(phpHelp(used(), {}, 'fields')).toEqual({ fields: 2500 });
});
