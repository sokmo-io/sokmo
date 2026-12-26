import type { ReactNode } from 'react';

/*
 * The marks for a state, drawn once in a box of 12 by 12. StatusMark, StepIcon and StateMark all show these:
 *   done      a check
 *   failed    a cross; below 12 px, where a cross cannot be read, a diamond
 *   running   a ring with its top half filled
 *   waiting   an empty ring
 *   missed    a dash (amber), and in grey: skipped, or not included
 *   up        a dot
 *   look      a triangle: it works, and asks for a look
 */
export type MarkShape = 'done' | 'failed' | 'running' | 'waiting' | 'dash' | 'up' | 'look';

const line = {
    fill: 'none',
    stroke: 'currentColor',
    strokeWidth: 1.5,
    strokeLinecap: 'round',
    strokeLinejoin: 'round',
} as const;

const shapes: Record<MarkShape, ReactNode> = {
    done: <path d="M2.25 6.4 4.9 9 9.75 3.25" {...line} />,
    failed: <path d="m2.75 2.75 6.5 6.5m0-6.5-6.5 6.5" {...line} />,
    running: (
        <>
            <circle cx="6" cy="6" r="4.25" {...line} />
            <path d="M1.75 6A4.25 4.25 0 0 1 10.25 6Z" fill="currentColor" />
        </>
    ),
    waiting: <circle cx="6" cy="6" r="3.75" {...line} />,
    dash: <path d="M2.75 6h6.5" {...line} />,
    up: <circle cx="6" cy="6" r="4" fill="currentColor" />,
    look: <path d="M6 2.2 10.3 9.8H1.7Z" {...line} fill="currentColor" />,
};

/** The inside of an <svg viewBox="0 0 12 12">. */
export function MarkDrawing({ shape, size }: { shape: MarkShape; size: number }) {
    if (shape === 'failed' && size < 12) return <path d="M6 1 11 6 6 11 1 6Z" fill="currentColor" />;
    return shapes[shape];
}
