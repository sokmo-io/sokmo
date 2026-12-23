/** A stretch of time without a value. */
export interface Hole {
    from: number;
    to: number;
    /** What is missing there: "no data", "no answer". */
    word: string;
    /** It was asked and failed. Without this nobody asked, or nobody heard the answer. */
    fault?: boolean;
    /** Its place in the readings, when a reading without a value says so. */
    item?: number;
}

export interface Reading {
    v: number | null | undefined;
    t?: string | null;
    missing?: string;
    fault?: boolean;
}

export interface Clock {
    from: number;
    to: number;
    /** How long each reading covers from its time on, in ms. Without it a reading is one moment. */
    every?: number;
    /** Two readings further apart than this have a hole between them, in ms. So long may the next one take. */
    gap: number;
    /** When the readings began. The time before it is empty, not a hole. */
    since?: number;
}

export function moment(t: string | null | undefined): number {
    return t ? Date.parse(t) : NaN;
}

/** One missed reading is not a hole yet; two are. */
export function usualGap(times: number[]): number {
    const steps = times
        .slice(1)
        .map((time, i) => time - times[i])
        .sort((a, b) => a - b);
    return steps.length ? 2.5 * steps[Math.floor(steps.length / 2)] : Infinity;
}

export function covers(start: number, { every = 0, to }: Pick<Clock, 'every' | 'to'>): [number, number] {
    return [start, Math.max(start, Math.min(start + every, to))];
}

/** Where a reading stands: the middle of the time it covers. */
export function middle(start: number, clock: Pick<Clock, 'every' | 'to'>): number {
    const [from, to] = covers(start, clock);
    return (from + to) / 2;
}

/**
 * An empty period says nothing before the readings began, nor when it has only just begun: the first reading of
 * the hour is still to come.
 */
export function says(item: Reading, clock: Clock): boolean {
    if (typeof item.v === 'number' || item.fault) return true;
    const [start, end] = covers(moment(item.t), clock);
    const running = clock.every !== undefined && start + clock.every > clock.to;
    return end > (clock.since ?? -Infinity) && !(running && end - start <= clock.gap);
}

/** The unbroken runs of readings, as places in `items`, and the holes between them. */
export function splitRuns(items: Reading[], clock: Clock): { runs: number[][]; holes: Hole[] } {
    const { from, to, every, gap, since = -Infinity } = clock;
    const runs: number[][] = [];
    const holes: Hole[] = [];
    // With `every` each hour is there or not. Moments are a hole only from a certain distance.
    const least = every ? every / 2 : gap;
    let run: number[] = [];
    /** Until when the time is explained. */
    let known = Math.max(from, since);
    /** A reading without a value whose hole ends at the next one that has a value. */
    let open: Hole | null = null;
    const close = () => {
        if (run.length) runs.push(run);
        run = [];
    };
    items.forEach((item, i) => {
        if (!says(item, clock)) return;
        const [start, end] = covers(moment(item.t), clock);
        if (start - known > least) {
            close();
            if (open) open.to = known;
            open = null;
            holes.push({ from: known, to: start, word: 'no data' });
        }
        if (typeof item.v === 'number' && Number.isFinite(item.v)) {
            if (open) open.to = start;
            open = null;
            run.push(i);
        } else {
            close();
            const word = item.missing ?? 'no data';
            if (open && (open.word !== word || open.fault !== item.fault)) {
                open.to = start;
                open = null;
            }
            // Between moments nobody knows when it stopped, so the hole starts at the last value.
            if (!open)
                holes.push(
                    (open = {
                        from: every ? start : Math.min(known, start),
                        to: end,
                        word,
                        fault: item.fault,
                        item: i,
                    }),
                );
            open.to = end;
        }
        known = Math.max(known, end);
    });
    close();
    if (to - known > least) holes.push({ from: known, to, word: 'no data' });
    return { runs, holes: holes.filter((hole) => hole.to > hole.from) };
}

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;
const STEPS = [5, 10, 15, 30, 60, 120, 180, 240, 360, 720].map((minutes) => minutes * MINUTE);
const DAYS = [1, 2, 3, 5, 7, 10, 15];

/**
 * Round moments on the viewer's clock, at most `most` of them: whole hours of the day, or midnights. They come
 * from the calendar, so a day of 23 or 25 hours keeps its midnights.
 */
export function timeTicks(from: number, to: number, most: number): number[] {
    const span = to - from;
    if (!(span > 0) || most < 1) return [];
    const step = span < 3 * DAY ? STEPS.find((size) => span / size <= most) : undefined;
    const days = step ? 1 : (DAYS.find((count) => span / DAY / count <= most) ?? Math.ceil(span / DAY / most));
    const ticks = new Set<number>();
    const day = new Date(from);
    day.setHours(0, 0, 0, 0);
    for (; day.getTime() <= to; day.setDate(day.getDate() + 1)) {
        const [y, m, d] = [day.getFullYear(), day.getMonth(), day.getDate()];
        if (!step) {
            // Counted from a fixed day, so that the marks stay on their days while the window moves.
            if (Math.round(Date.UTC(y, m, d) / DAY) % days === 0) ticks.add(day.getTime());
            continue;
        }
        for (let at = 0; at < DAY; at += step) ticks.add(new Date(y, m, d, 0, at / MINUTE).getTime());
    }
    return [...ticks].filter((time) => time >= from && time <= to).sort((a, b) => a - b);
}

/** Half the width of a label, and the least distance between two. */
const HALF = 18;
const APART = 42;

/**
 * The times written under a chart whose readings are `plot` px wide in a box of `width` px. One time alone gives
 * no scale: with less than two that fit, the steps get smaller.
 */
export function timeLabels({ from, to }: Pick<Clock, 'from' | 'to'>, plot: number, width: number): number[] {
    const left = (time: number) => ((time - from) / (to - from)) * plot;
    const most = Math.max(2, Math.floor(plot / 66));
    let labels: number[] = [];
    for (let count = most; count < most + 4 && labels.length < 2; count++) {
        const next: number[] = [];
        for (const time of timeTicks(from, to, count)) {
            const last = next.at(-1);
            const fits = left(time) > HALF && left(time) < width - HALF;
            if (fits && (last === undefined || left(time) - left(last) >= APART)) next.push(time);
        }
        if (next.length > labels.length) labels = next;
    }
    return labels;
}
