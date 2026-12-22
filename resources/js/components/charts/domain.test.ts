import { describe, expect, it } from 'vite-plus/test';

import { niceCeil, niceRange, niceTop } from './domain';

describe('niceCeil', () => {
    it.each([
        [0.02, 0.02],
        [0.21, 0.25],
        [0.3, 0.5],
        [0.9, 1],
        [1, 1],
        [1.45, 2],
        [2.2, 2.5],
        [26, 50],
        [51, 100],
        [730, 1000],
        [1000, 1000],
        [0, 1],
        [Number.NaN, 1],
        [-Infinity, 1],
    ])('rounds %d up to %d', (value, top) => expect(niceCeil(value)).toBe(top));
});

describe('niceTop', () => {
    it('leaves headroom above the data', () => {
        expect(niceTop(1.9)).toBe(2);
        expect(niceTop(1.98)).toBe(2.5);
        expect(niceTop(100)).toBe(200);
    });
    it('holds while the data fits, in both directions', () => {
        expect(niceTop(1.99, 2)).toBe(2);
        expect(niceTop(0.1, 2)).toBe(2);
        expect(niceTop(2.01, 2)).toBe(2.5);
    });
    it('keeps the top when there is nothing to measure', () => {
        expect(niceTop(-Infinity, null)).toBe(1);
        expect(niceTop(-Infinity, 5)).toBe(5);
    });
    it('lets a line sit on the edge', () => {
        expect(niceTop(0.4, null, 1)).toBe(1);
        expect(niceTop(0.98, null, 1)).toBe(2);
        expect(niceTop(0.4, 1, 2)).toBe(2);
    });
});

it('puts both ends of a free scale on a round step and holds them', () => {
    expect(niceRange(212, 288)).toEqual([200, 300]);
    expect(niceRange(220, 260, [200, 300])).toEqual([200, 300]);
    expect(niceRange(190, 260, [200, 300])[0]).toBeLessThanOrEqual(190);
    const [low, high] = niceRange(40, 40);
    expect(low).toBeLessThanOrEqual(40);
    expect(high).toBeGreaterThan(40);
});
