import type { LogLine } from '@/types/models';

/** Fired with a LineRange when something outside the viewer points at lines of the full log. */
export const LOG_LINES_EVENT = 'sokmo:log-lines';

/** 1-based, inclusive. */
export interface LineRange {
    from: number;
    to: number;
}

export function parseLineHash(hash: string): LineRange | null {
    const match = /^#L(\d+)(?:-L?(\d+))?$/.exec(hash);
    if (!match) {
        return null;
    }
    const a = Number(match[1]);
    const b = match[2] ? Number(match[2]) : a;
    return { from: Math.min(a, b), to: Math.max(a, b) };
}

export function lineHash(range: LineRange): string {
    return range.from === range.to ? `#L${range.from}` : `#L${range.from}-L${range.to}`;
}

/**
 * Points the address bar at lines of the full log and tells the viewer.
 * replaceState keeps Inertia's page state and makes no history entry or visit.
 */
export function goToLines(range: LineRange): void {
    window.history.replaceState(window.history.state, '', lineHash(range));
    window.dispatchEvent(new CustomEvent<LineRange>(LOG_LINES_EVENT, { detail: range }));
}

/** The number a person sees for a line: the backend's `n`, else its place from 1. */
export function lineNumber(lines: LogLine[], index: number): number {
    return lines[index]?.n ?? index + 1;
}

/** The index of the line numbered `n`, or -1. */
export function lineIndex(lines: LogLine[], n: number): number {
    const guess = n - 1;
    if (guess >= 0 && guess < lines.length && lineNumber(lines, guess) === n) {
        return guess;
    }
    return lines.findIndex((line, index) => lineNumber(lines, index) === n);
}

export type Row =
    /** `run` is the unfolded run that this line is the first of. */
    { type: 'line'; index: number; run?: number[] } | { type: 'fold'; indices: number[] };
