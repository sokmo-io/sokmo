import { afterEach, describe, expect, it } from 'vite-plus/test';

import { valueTicks } from './domain';
import { splitRuns, timeLabels, timeTicks, usualGap } from './time';

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const start = Date.parse('2026-12-21T00:00:00Z');
const reading = (minutes: number, v: number | null = 1) => ({ t: new Date(start + minutes * MINUTE).toISOString(), v });
const hours = (hole: { from: number; to: number }) => [(hole.from - start) / HOUR, (hole.to - start) / HOUR];

describe('splitRuns', () => {
    const day = { from: start, to: start + 24 * HOUR, gap: 12.5 * MINUTE };

    it('finds five hours without a reading, and leaves one late reading alone', () => {
        const times = Array.from({ length: 289 }, (_, i) => i * 5).filter((m) => (m <= 600 || m >= 900) && m !== 60);
        const { runs, holes } = splitRuns(
            times.map((m) => reading(m)),
            day,
        );
        expect(runs).toHaveLength(2);
        expect(holes.map(hours)).toEqual([[10, 15]]);
        expect(holes[0].word).toBe('no data');
    });

    it('has a hole up to now when the readings stopped', () => {
        const { holes } = splitRuns([reading(0), reading(5)], { ...day, to: start + 2 * HOUR });
        expect(holes.map(hours)).toEqual([[5 / 60, 2]]);
    });

    it('leaves the time before the first reading ever empty, but not the time before a later one', () => {
        const late = [reading(600), reading(605)];
        const until = { ...day, to: start + 605 * MINUTE };
        expect(splitRuns(late, { ...until, since: start + 600 * MINUTE }).holes).toEqual([]);
        expect(splitRuns(late, { ...until, since: start - HOUR }).holes.map(hours)).toEqual([[0, 10]]);
    });

    it('gives an hour without checks its exact length, and tells it from an hour that failed', () => {
        const step = (hour: number, v: number | null, fault = false) => ({
            ...reading(hour * 60, v),
            missing: fault ? 'no good answer' : 'no checks',
            fault,
        });
        const { runs, holes } = splitRuns([step(0, 5), step(1, null), step(2, null), step(3, null, true), step(4, 5)], {
            from: start,
            to: start + 4.5 * HOUR,
            every: HOUR,
            gap: Infinity,
        });
        expect(runs).toEqual([[0], [4]]);
        expect(holes.map((hole) => [...hours(hole), hole.word, hole.fault])).toEqual([
            [1, 3, 'no checks', false],
            [3, 4, 'no good answer', true],
        ]);
    });

    it('leaves empty hours from before the first kept one blank', () => {
        const hour = (at: number, v: number | null) => ({ ...reading(at * 60, v), missing: 'no checks' });
        const { runs, holes } = splitRuns([hour(0, null), hour(1, null), hour(2, 5), hour(3, null), hour(4, 5)], {
            from: start,
            to: start + 5 * HOUR,
            every: HOUR,
            gap: Infinity,
            since: start + 2 * HOUR,
        });
        expect(runs).toEqual([[2], [4]]);
        expect(holes.map(hours)).toEqual([[3, 4]]);
    });

    it('waits for the first reading of the hour that has just begun', () => {
        const hour = (at: number, v: number | null, fault = false) => ({ ...reading(at * 60, v), fault });
        const at = (minutes: number, last = hour(2, null)) =>
            splitRuns([hour(0, 5), hour(1, 5), last], {
                from: start,
                to: start + 2 * HOUR + minutes * MINUTE,
                every: HOUR,
                gap: 12.5 * MINUTE,
            }).holes.map(hours);
        expect(at(1)).toEqual([]);
        expect(at(12)).toEqual([]);
        expect(at(30)).toEqual([[2, 2.5]]);
        // A check that failed is there at once.
        expect(at(6, hour(2, null, true))).toEqual([[2, 2.1]]);
    });

    it('takes the usual step from most readings', () => {
        expect(usualGap([0, 1, 2, 3, 60, 61].map((m) => m * MINUTE))).toBe(2.5 * MINUTE);
        expect(usualGap([0])).toBe(Infinity);
    });
});

describe('timeTicks', () => {
    const zone = process.env.TZ;
    afterEach(() => {
        process.env.TZ = zone;
    });
    const clock = (time: number) => {
        const date = new Date(time);
        return `${date.getDate()} ${String(date.getHours()).padStart(2, '0')}:${String(date.getMinutes()).padStart(2, '0')}`;
    };

    it('stands on whole hours of the viewer', () => {
        process.env.TZ = 'Asia/Kolkata';
        const from = Date.parse('2026-12-21T07:17:00Z');
        expect(timeTicks(from, from + 24 * HOUR, 6).map(clock)).toEqual([
            '21 16:00',
            '21 20:00',
            '22 00:00',
            '22 04:00',
            '22 08:00',
            '22 12:00',
        ]);
    });

    it('keeps midnight at midnight when the clocks change', () => {
        process.env.TZ = 'America/New_York';
        const from = Date.parse('2026-10-30T12:00:00Z');
        const ticks = timeTicks(from, from + 7 * 24 * HOUR, 7);
        expect(ticks.map(clock)).toEqual(['31', '1', '2', '3', '4', '5', '6'].map((day) => `${day} 00:00`));
        expect(ticks[2] - ticks[1]).toBe(25 * HOUR);
    });

    it('never gives more than there is room for', () => {
        for (const span of [1, 24, 7 * 24, 30 * 24]) {
            for (const most of [2, 4, 9]) {
                expect(timeTicks(start, start + span * HOUR, most).length).toBeLessThanOrEqual(most + 1);
                expect(timeTicks(start, start + span * HOUR, most).length).toBeGreaterThan(0);
            }
        }
    });
});

it('puts round values on the scale', () => {
    expect(valueTicks(0, 100, 2)).toEqual([0, 50, 100]);
    expect(valueTicks(0, 100, 4)).toEqual([0, 25, 50, 75, 100]);
    expect(valueTicks(0, 250, 2)).toEqual([0, 125, 250]);
    expect(valueTicks(0, 0.5, 2)).toEqual([0, 0.25, 0.5]);
    expect(valueTicks(0, 5, 4)).toEqual([0, 1.25, 2.5, 3.75, 5]);
});

describe('timeLabels', () => {
    it('never puts two times on each other, whatever the time of day and the width', () => {
        for (let minutes = 0; minutes < 24 * 60; minutes += 20) {
            const from = start + minutes * MINUTE;
            for (const span of [HOUR, 24 * HOUR, 7 * 24 * HOUR]) {
                for (let plot = 90; plot <= 700; plot += 10) {
                    const at = timeLabels({ from, to: from + span }, plot, plot + 6).map(
                        (time) => ((time - from) / span) * plot,
                    );
                    expect(at.length).toBeGreaterThan(0);
                    at.slice(1).forEach((left, i) => expect(left - at[i]).toBeGreaterThanOrEqual(42));
                }
            }
        }
    });
});
