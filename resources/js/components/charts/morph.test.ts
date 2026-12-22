import { expect, it } from 'vite-plus/test';

import { joinItems, morphBetween, type Frame, type Series } from './morph';

interface Point {
    t: string;
    v: number;
}
const points = (from: number, to: number, v = (n: number) => n): Point[] =>
    Array.from({ length: to - from }, (_, i) => ({ t: `t${from + i}`, v: v(from + i) }));
const series: Series<Point> = {
    key: (point) => point.t,
    blend: (from, to, k) => ({ ...to, v: from.v + (to.v - from.v) * k }),
};
const frame = (items: Point[], top = 10): Frame<Point> => ({ items, start: 0, end: items.length - 1, scale: [0, top] });

it('zooms from a day to its last hour over the same points', () => {
    const morph = morphBetween(frame(points(0, 288), 100), frame(points(276, 288), 20), series)!;
    const first = morph.at(0);
    expect([first.start, first.end, first.scale]).toEqual([0, 287, [0, 100]]);
    const last = morph.at(1);
    expect([last.start, last.end, last.scale]).toEqual([276, 287, [0, 20]]);
    expect(last.items).toHaveLength(288);
    expect(morph.place(0)).toBe(276);
});

it('slides when a reading comes in and the oldest one leaves', () => {
    const morph = morphBetween(frame(points(0, 5)), frame(points(1, 6, (n) => n * 2)), series)!;
    expect(morph.at(0).items.map((p) => p.t)).toEqual(['t0', 't1', 't2', 't3', 't4', 't5']);
    expect(morph.at(0).items[2].v).toBe(2);
    expect(morph.at(1).items[2].v).toBe(4);
    expect([morph.at(1).start, morph.at(1).end]).toEqual([1, 5]);
});

it('goes on from the middle of an earlier change', () => {
    const half = morphBetween(frame(points(0, 9), 10), frame(points(6, 9), 5), series)!.at(0.5);
    const back = morphBetween(half, frame(points(0, 9), 10), series)!;
    expect(back.at(0).start).toBeCloseTo(half.start);
    expect(back.at(0).end).toBeCloseTo(half.end);
    expect(back.at(0).scale).toEqual(half.scale);
    expect(back.at(1).start).toBe(0);
});

it('has no way between sets with nothing in common, without keys or in another order', () => {
    expect(joinItems(points(0, 3), points(5, 8), series.key)).toBeNull();
    expect(joinItems(points(0, 3), points(0, 3), () => null)).toBeNull();
    expect(joinItems(points(0, 3), points(0, 3).reverse(), series.key)).toBeNull();
});
