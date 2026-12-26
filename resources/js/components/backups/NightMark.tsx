import { cn } from '@/lib/cn';
import { nightStates, nightWords } from '@/lib/backups';
import type { NightState } from '@/types/models';

/** A night, or a week of restore tests: `skipped` and `idle` are quiet, nothing is wrong with a copy. */
export type MarkState = NightState | 'skipped' | 'idle';

const rect = (x: number, inset = 0) =>
    `M${x + inset + 2} ${inset}h${6 - 2 * inset}a2 2 0 0 1 2 2v${6 - 2 * inset}a2 2 0 0 1-2 2h-${6 - 2 * inset}a2 2 0 0 1-2-2v-${6 - 2 * inset}a2 2 0 0 1 2-2Z`;

/*
 * A night as a shape of 10 by 10, in the same grammar as a grid of sites: a red diamond failed (a cross from 12 px on), an
 * amber bar is late or missing, a blue half disc is at work, hollow is not known. A check in the
 * square says that a restore of the copy worked.
 */
const shapes: Record<MarkState, { colour: string; path: (x: number) => string; line?: (x: number) => string }> = {
    saved: { colour: 'text-cell-quiet', path: (x) => rect(x) },
    tested: {
        colour: 'text-cell-ok',
        path: (x) => rect(x),
        line: (x) => `M${x + 2.4} 5.2l1.9 1.9 3.4-4`,
    },
    failed: { colour: 'text-cell-bad', path: (x) => `M${x + 5} 0l5 5-5 5-5-5Z` },
    missed: {
        colour: 'text-cell-warn',
        path: (x) => `M${x} 3.5a.5.5 0 0 1 .5-.5h9a.5.5 0 0 1 .5.5v3a.5.5 0 0 1-.5.5h-9a.5.5 0 0 1-.5-.5Z`,
    },
    running: {
        colour: 'text-cell-info',
        path: (x) => `M${x + 0.75} 5a4.25 4.25 0 0 1 8.5 0Z`,
        line: (x) => `M${x + 0.75} 5a4.25 4.25 0 0 0 8.5 0`,
    },
    due: {
        colour: 'text-fg-subtle',
        path: (x) => `M${x + 3.5} 5a1.5 1.5 0 0 1 3 0a1.5 1.5 0 0 1-3 0Z`,
        line: (x) => `${rect(x, 0.6)}`,
    },
    unknown: { colour: 'text-fg-subtle/70', path: () => '', line: (x) => rect(x, 0.6) },
    skipped: {
        colour: 'text-cell-neutral',
        path: (x) => `M${x} 3.5a.5.5 0 0 1 .5-.5h9a.5.5 0 0 1 .5.5v3a.5.5 0 0 1-.5.5h-9a.5.5 0 0 1-.5-.5Z`,
    },
    idle: { colour: 'text-fg-subtle', path: (x) => `M${x + 3.5} 5a1.5 1.5 0 0 1 3 0a1.5 1.5 0 0 1-3 0Z` },
};

function Shapes({ state, places }: { state: MarkState; places: number[] }) {
    const { colour, path, line } = shapes[state];
    return (
        <g className={colour}>
            <path d={places.map(path).join('')} fill="currentColor" />
            {line && (
                <path
                    d={places.map(line).join('')}
                    fill="none"
                    className={state === 'tested' ? 'text-on-cell' : undefined}
                    stroke="currentColor"
                    strokeWidth={state === 'due' || state === 'unknown' ? 1 : 1.5}
                    strokeDasharray={state === 'unknown' ? '1.6 1.4' : undefined}
                    strokeLinecap={state === 'tested' ? 'round' : undefined}
                    strokeLinejoin="round"
                />
            )}
        </g>
    );
}

export function NightMark({ state, size = 10, className }: { state: MarkState; size?: number; className?: string }) {
    return (
        <svg
            viewBox="0 0 10 10"
            width={size}
            height={size}
            aria-hidden="true"
            focusable="false"
            data-mark={state}
            className={cn('shrink-0', className)}
        >
            {state === 'failed' && size >= 12 ? (
                <path
                    d="m2.25 2.25 5.5 5.5m0-5.5-5.5 5.5"
                    fill="none"
                    className="text-danger-fg"
                    stroke="currentColor"
                    strokeWidth="1.25"
                    strokeLinecap="round"
                />
            ) : (
                <Shapes state={state} places={[0]} />
            )}
        </svg>
    );
}

const STEP = 13;

/** Many nights as one picture: a list of 400 sites has 5,600 of them. */
export function NightRow({ states, label, className }: { states: NightState[]; label: string; className?: string }) {
    const present = [...new Set(states)];
    return (
        <svg
            role="img"
            aria-label={label}
            viewBox={`0 0 ${states.length * STEP - 3} 10`}
            width={states.length * STEP - 3}
            height={10}
            className={cn('max-w-full shrink-0', className)}
        >
            {present.map((state) => (
                <Shapes
                    key={state}
                    state={state}
                    places={states.flatMap((other, index) => (other === state ? [index * STEP] : []))}
                />
            ))}
        </svg>
    );
}

/** The shapes that are in the picture, with their words. */
export function NightLegend({ states, className }: { states: NightState[]; className?: string }) {
    return (
        <ul className={cn('flex flex-wrap gap-x-3.5 gap-y-1 text-[11.5px] text-fg-muted', className)}>
            {nightStates
                .filter((state) => states.includes(state))
                .map((state) => (
                    <li key={state} className="flex items-center gap-1.5 whitespace-nowrap">
                        <NightMark state={state} size={9} />
                        {nightWords[state].label}
                    </li>
                ))}
        </ul>
    );
}
