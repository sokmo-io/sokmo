import { expect, it } from 'vite-plus/test';

import type { SiteAnswerTimes } from '@/types/models';

import { changeFromUsual, changeInHour, usualOf } from './change';

const NBSP = '\u00a0';
const change = (now: number | null, usual: number | null, checks = 60) => changeFromUsual(now, usual, checks);

it('calls a change usual until it is more than 5 ms and more than a tenth', () => {
    const usual = { way: 'same', words: 'As usual' };
    expect(change(40, 40)).toEqual(usual);
    // A tenth, but only 4 ms.
    expect(change(24, 20)).toEqual(usual);
    // 30 ms, but less than a tenth.
    expect(change(430, 400)).toEqual(usual);
    expect(change(370, 400)).toEqual(usual);

    expect(change(25, 20)).toMatchObject({ way: 'up', words: `5${NBSP}ms slower than usual` });
    expect(change(440, 400)).toMatchObject({ way: 'up', words: `40${NBSP}ms slower than usual` });
    expect(change(360, 400)).toMatchObject({ way: 'down', words: `40${NBSP}ms faster than usual` });
});

it('asks for a look only when a site is twice as slow', () => {
    expect(change(79, 40)?.look).toBe(false);
    expect(change(80, 40)?.look).toBe(true);
    expect(change(10, 400)?.look).toBe(false);
});

it('says nothing without enough to compare', () => {
    expect(change(null, 40)).toBeNull();
    expect(change(40, null)).toBeNull();
    expect(change(400, 40, 4)).toBeNull();
    expect(change(400, 40, 5)).not.toBeNull();
});

it('takes the middle hour as usual, from three hours on', () => {
    const day = (...typical: Array<number | undefined>) =>
        ({ steps: typical.map((one) => ({ checks: 60, failed: 0, typical: one })) }) as SiteAnswerTimes;
    expect(usualOf(day(undefined, 40, 41))).toBeNull();
    expect(usualOf(day(undefined, 40, 900, 41))).toBe(41);
});

it('compares the newest ten minutes of all sites with their hour', () => {
    const hour = (points: Array<number | null>, typical: number | null = 40) => ({
        typical,
        points: points.map((one) => ({ at: '', typical: one, slowest: null, checks: 1, failed: 0 })),
    });
    const calm = Array.from({ length: 25 }, () => 40);
    expect(changeInHour(hour([...calm, 40, 41, 40, 42, 40]))).toEqual({ way: 'same', words: 'As usual' });
    expect(changeInHour(hour([...calm, 67, 67, 67, 67, 67]))).toMatchObject({
        way: 'up',
        words: `Now 27${NBSP}ms slower`,
    });
    // One slow point is not "now".
    expect(changeInHour(hour([...calm, 40, 40, 40, 40, 900]))?.way).toBe('same');
    // Every site is down since ten minutes: what they did before is not "now".
    const down = Array.from({ length: 5 }, () => null);
    expect(changeInHour(hour([...calm, ...down]))).toBeNull();
    expect(changeInHour(hour([...calm, null, null, null, 40, 40]))).toBeNull();
    expect(changeInHour(hour([...calm, null, 40, 40, 40, null]))?.way).toBe('same');
    expect(changeInHour(hour([40, 90, 90, 90, 90, 90]))).toBeNull();
    // The middle of all answers is 40 here, and that of most points 140. The same all the time is no change.
    const mixed = Array.from({ length: 30 }, (_, i) => (i % 5 < 3 ? 140 : 40));
    expect(changeInHour(hour(mixed, 40))).toEqual({ way: 'same', words: 'As usual' });
    expect(
        changeInHour(
            hour(
                calm.map(() => null),
                null,
            ),
        ),
    ).toBeNull();
});
