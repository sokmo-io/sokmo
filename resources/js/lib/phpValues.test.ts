import { expect, it } from 'vite-plus/test';

import type { PhpValues } from '@/types/models';

import { nextPhp, phpChanged, phpUse, withPhp } from './phpValues';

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
