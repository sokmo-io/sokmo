import { expect, it } from 'vite-plus/test';

import type { Backup, NightState } from '@/types/models';
import { enoughNights, lastNight, nightsWithout, sizeChange, sizesUpTo, worst } from './backups';
import { formatNear, formatSpan } from './format';

const all = (codes: string): NightState[] =>
    Array.from(
        codes,
        (code) => ({ s: 'saved', f: 'failed', m: 'missed', d: 'due', r: 'running', u: 'unknown' })[code],
    ) as NightState[];

it('counts only nights whose copy should be there', () => {
    expect(lastNight(all('ssfd'))).toBe(2);
    expect(lastNight(all('d'))).toBe(-1);
    expect(nightsWithout(all('sfmd'))).toBe(2);
    expect(nightsWithout(all('fsu'))).toBe(0);
    expect(enoughNights(all('uusfd'))).toBe(false);
    expect(enoughNights(all('uusfs'))).toBe(true);
    expect(worst(all('ssmfs'))).toBe('failed');
    expect(worst([])).toBe('unknown');
});

it('compares a copy with the good ones before it', () => {
    const copy = (id: string, more: Partial<Backup> = {}) =>
        ({
            id,
            site_id: 'a',
            status: 'succeeded',
            bytes: 10,
            created_at: `2026-12-${id}T01:00:00Z`,
            ...more,
        }) as Backup;
    const rows = [copy('23'), copy('22'), copy('21', { status: 'failed' }), copy('20'), copy('19', { site_id: 'b' })];
    expect(sizesUpTo(rows[1], rows, 14).map(({ id }) => id)).toEqual(['20', '22']);
    expect(sizeChange(101, 100)).toBe('about the same size as the one before');
    expect(sizeChange(60, 100)).toBe('40% smaller than the one before');
    expect(sizeChange(240, 100)).toBe('2.4 times the size of the one before');
});

it('names a near night, and says how long a part of the data is', () => {
    const now = new Date(2026, 11, 23, 10, 0);
    const at = (day: number, hour: number) => new Date(2026, 11, day, hour, 13).toISOString();
    expect(formatNear(at(23, 1), now)).toBe('this morning 01:13');
    expect(formatNear(at(22, 1), now)).toBe('yesterday 01:13');
    expect(formatNear(at(24, 1), now)).toBe('tonight 01:13');
    expect(formatNear(at(12, 1), now)).toBe('12 Dec 01:13');
    expect(formatSpan(28 * 3_600_000)).toBe('1 day 4\u00a0h');
    expect(formatSpan(149 * 60_000)).toBe('2\u00a0h 29\u00a0min');
});
