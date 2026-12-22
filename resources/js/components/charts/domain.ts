const STEPS = [1, 2, 2.5, 5, 10];
const HEADROOM = 1.05;

/** The first 1, 2, 2.5 or 5 times a power of ten that is not below the value. */
export function niceCeil(value: number): number {
    if (!(value > 0) || !Number.isFinite(value)) return 1;
    const exponent = Math.floor(Math.log10(value));
    // Dividing keeps 0.25 exact, where 2.5 * 0.1 is not.
    const scaled = (step: number) => (exponent < 0 ? step / 10 ** -exponent : step * 10 ** exponent);
    return scaled(STEPS.find((step) => scaled(step) >= value * (1 - 1e-9)) ?? 10);
}

/**
 * The top of a scale for values up to `max`. The top it had stays while the values fit under it. A line or a
 * smallest top (`atLeast`) may sit on the edge; only the values need room above them.
 */
export function niceTop(max: number, held?: number | null, atLeast = 0): number {
    if (held != null && Math.max(max, atLeast) <= held) return held;
    return niceCeil(Math.max(max * HEADROOM, atLeast));
}

/** Round values from one end of a scale to the other, in at most `most` equal steps. */
export function valueTicks(low: number, high: number, most: number): number[] {
    const size = 10 ** Math.floor(Math.log10((high - low) / most));
    for (const step of [1, 1.25, 2, 2.5, 5, 10, 12.5, 20].map((round) => round * size)) {
        const count = Math.round((high - low) / step);
        if (count <= most && Math.abs(low + count * step - high) < step * 1e-6) {
            return Array.from({ length: count + 1 }, (_, i) => low + ((high - low) * i) / count);
        }
    }
    return [low, high];
}

/** A scale that does not start at zero: both ends sit on a round step. */
export function niceRange(min: number, max: number, held?: [number, number] | null): [number, number] {
    if (held && min >= held[0] && max <= held[1]) return held;
    if (!Number.isFinite(min) || !Number.isFinite(max)) return [0, 1];
    const step = niceCeil((max - min || Math.abs(max) || 1) / 4);
    const low = Math.floor(min / step) * step;
    const high = Math.ceil((max + (max - min) * (HEADROOM - 1)) / step) * step;
    return [low, high === low ? low + step : high];
}
