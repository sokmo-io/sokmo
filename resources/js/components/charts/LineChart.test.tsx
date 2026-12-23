// @vitest-environment happy-dom
import { act, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { ChartsTogether, LineChart, type LinePoint, type StopReading } from './LineChart';

let root: Root;
let place: HTMLElement;

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(486);
    place = document.body.appendChild(document.createElement('div'));
    root = createRoot(place);
});
afterEach(() => {
    act(() => root.unmount());
    place.remove();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});
const show = (chart: ReactNode) => act(() => root.render(chart));

const time = (minutes: number) => new Date(Date.parse('2026-12-21T00:00:00Z') + minutes * 60_000).toISOString();
/** The x and y of every corner of the lines. */
const lines = () =>
    [...place.querySelectorAll('[data-line]')].map((path) =>
        path
            .getAttribute('d')!
            .slice(1)
            .split('L')
            .map((corner) => corner.split(' ').map(Number)),
    );
const slider = () => place.querySelector('[role=slider]')!;
const press = (key: string) =>
    act(() => {
        slider().dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true }));
    });

/** A day of readings every 5 minutes, without the five hours from 10:00 to 15:00. */
const day: LinePoint[] = Array.from({ length: 289 }, (_, i) => i * 5)
    .filter((minutes) => minutes <= 600 || minutes >= 900)
    .map((minutes) => ({ t: time(minutes), v: minutes % 50 === 0 ? 60 : 0 }));

it('shows five missing hours as a hole of their real width, with their length', () => {
    show(<LineChart label="CPU" points={day} yMin={0} yMax={100} />);

    const [before, after] = lines();
    // 480 px for 24 hours: 20 px for each.
    expect(before.at(-1)![0]).toBe(200);
    expect(after[0][0]).toBe(300);
    const hole = place.querySelector('[data-hole]')!;
    expect([hole.getAttribute('x'), hole.getAttribute('width')]).toEqual(['200', '100']);
    expect(place.textContent).toContain('no data · 5\u00a0h');
});

it('keeps its width while it is hidden, so it is not empty when it comes back', () => {
    let resize: (width: number) => void = () => {};
    vi.stubGlobal(
        'ResizeObserver',
        class {
            constructor(callback: (entries: unknown[]) => void) {
                resize = (width) => act(() => callback([{ contentRect: { width } }]));
            }
            observe() {}
            disconnect() {}
        },
    );
    show(<LineChart label="CPU" points={day} yMin={0} yMax={100} />);
    const before = lines();
    resize(0);
    expect(lines()).toEqual(before);
    resize(246);
    expect(lines()[0].at(-1)![0]).toBe(100);
});

it('goes straight from reading to reading and never below zero', () => {
    show(<LineChart label="CPU" points={day} height={72} yMin={0} yMax={100} />);
    for (const path of place.querySelectorAll('[data-line]')) expect(path.getAttribute('d')).not.toContain('C');
    const ys = lines().flatMap((line) => line.map(([, y]) => y));
    expect(Math.max(...ys)).toBe(70);
    expect(lines().flat()).toHaveLength(day.length);
});

it('names the values, the unit and the limit', () => {
    show(
        <LineChart
            label="CPU"
            points={day}
            grid
            yMin={0}
            yMax={100}
            format={(v) => `${v}%`}
            threshold={{ value: 90, label: 'Alert at 90%' }}
        />,
    );
    for (const words of ['0%', '50%', '100%', 'Alert at 90%']) expect(place.textContent).toContain(words);
});

it('keeps the label of the limit on its line and off the readings', () => {
    const limit = { value: 80, label: 'Alert at 80%' };
    const chart = (late: number) => (
        <LineChart
            label="CPU"
            points={[0, 1, 2, 3].map((minutes) => ({ t: time(minutes), v: minutes > 1 ? late : 20 }))}
            yMin={0}
            yMax={100}
            threshold={limit}
        />
    );
    const label = () => place.querySelector<HTMLElement>('[data-limit]')!;
    const line = () => Number(place.querySelector('[stroke-dasharray]')!.getAttribute('y1'));
    show(chart(20));
    expect(label().className).toContain('right-0');
    expect(parseFloat(label().style.top)).toBeCloseTo(line() - 14);
    show(chart(95));
    expect(label().className).toContain('left-0');
});

it('says the length of a hole in as many words as fit', () => {
    const chart = (minutes: number) => {
        const last = time(1440 - minutes);
        return (
            <LineChart label="CPU" points={[{ t: last, v: 1 }]} from={time(0)} since={last} to={time(1440)} gap={1} />
        );
    };
    const holes = () => [...place.querySelectorAll('[data-length]')].map((span) => span.textContent);
    show(chart(305.4));
    expect(holes()).toContain('no data · 5\u00a0h');
    show(chart(200));
    expect(holes()).toContain('3\u00a0h');
    show(chart(720));
    expect(holes()).toContain('no data · 12\u00a0h');
});

it('stops at the hole with the arrow keys and says how long it is', () => {
    show(<LineChart label="CPU" points={day} yMin={0} yMax={100} />);
    const last = Number(slider().getAttribute('aria-valuemax'));
    expect(last).toBe(day.length + 1);
    const after = day.filter((point) => point.t! >= time(900)).length;
    for (let i = 0; i < after; i++) press('ArrowLeft');
    expect(slider().getAttribute('aria-valuetext')).toMatch(/to .*\(5\sh\), no data$/);
    press('ArrowLeft');
    expect(slider().getAttribute('aria-valuetext')).toMatch(/, 60$/);
});

it('marks deploys at their moment, together when they are close, and names them in the reading', () => {
    show(
        <LineChart
            label="Answer time"
            points={[0, 60, 120, 180].map((minutes) => ({ t: time(minutes), v: 40 }))}
            every={3_600_000}
            to={time(240)}
            marks={[
                { at: time(62), label: 'Deploy aaaaaaa' },
                { at: time(64), label: 'Deploy bbbbbbb went back', back: true },
                { at: time(200), label: 'Deploy ccccccc' },
            ]}
        />,
    );
    expect([...place.querySelectorAll('[data-mark]')].map((mark) => mark.getAttribute('data-mark'))).toEqual([
        'back',
        'deploy',
    ]);
    press('ArrowRight');
    expect(slider().getAttribute('aria-valuetext')).toMatch(/Deploy ccccccc$/);
    press('Home');
    press('ArrowRight');
    expect(slider().getAttribute('aria-valuetext')).toMatch(/Deploy aaaaaaa, Deploy bbbbbbb went back$/);
});

it('draws a band to the slowest answers and calls its top by name', () => {
    const points = [0, 1, 2].map((minutes) => ({ t: time(minutes), v: 40, lo: 40, hi: 90 }));
    show(<LineChart label="Answer time" points={points} high="slowest 5% over" />);
    expect(place.querySelectorAll('[data-band]')).toHaveLength(1);
    expect(slider().getAttribute('aria-valuetext')).toContain('slowest 5% over 90');
    // Dashed is only ever a limit.
    expect(place.querySelector('[stroke-dasharray]')).toBeNull();
    show(<LineChart label="Answer time" points={points} />);
    expect(slider().getAttribute('aria-valuetext')).toContain('p95 90');
});

it('gives the same numbers as a table, newest first, with the hole as a row', () => {
    show(<LineChart label="CPU" points={day} format={(v) => `${v}%`} table />);
    const rows = [...place.querySelectorAll('tbody tr')];
    expect(rows).toHaveLength(day.length + 1);
    expect(rows[0].textContent).toContain('0%');
    expect(rows.filter((row) => row.textContent?.includes('no data'))).toHaveLength(1);
    expect(place.querySelector('svg')).toBeNull();
});

it('draws again after the table, also when it began as a table', () => {
    show(<LineChart label="CPU" points={day} table />);
    show(<LineChart label="CPU" points={day} />);
    expect(lines()).toHaveLength(2);
});

it('still draws points that have no time, side by side', () => {
    show(<LineChart label="Calls" points={[{ v: 1 }, { v: 2 }, { v: null }, { v: 3 }, { v: 4 }]} yMin={0} />);
    expect(lines().map((line) => line.map(([x]) => x))).toEqual([
        [0, 120],
        [360, 480],
    ]);
});

it('tells its reading to the parent, with one time and no box for charts under each other', () => {
    const cpu: (StopReading | null)[] = [];
    const memory: (StopReading | null)[] = [];
    show(
        <ChartsTogether>
            <LineChart label="CPU" points={day} yMin={0} yMax={100} onStop={(reading) => cpu.push(reading)} />
            <LineChart
                label="Memory"
                points={day.map((point) => ({ ...point, v: 40 }))}
                yMin={0}
                yMax={100}
                axis="time"
                onStop={(reading) => memory.push(reading)}
            />
        </ChartsTogether>,
    );
    act(() => {
        slider().dispatchEvent(new PointerEvent('pointermove', { bubbles: true, clientX: 100 }));
    });
    expect(cpu.at(-1)).toMatchObject({ value: expect.any(Number) });
    expect(memory.at(-1)).toMatchObject({ value: 40 });
    expect(document.querySelectorAll('[role=tooltip]')).toHaveLength(0);
    expect(place.querySelectorAll('[data-time]')).toHaveLength(1);

    act(() => {
        slider().dispatchEvent(new PointerEvent('pointerout', { bubbles: true }));
    });
    expect(cpu.at(-1)).toBeNull();
    expect(memory.at(-1)).toBeNull();
    expect(place.querySelectorAll('[data-time]')).toHaveLength(0);
});
