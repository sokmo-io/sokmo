import type { ReactNode } from 'react';

import { cn } from '@/lib/cn';

type Look = 'ok' | 'warn' | 'bad' | 'busy' | 'quiet' | 'missing';
type Mark = 'check' | 'cross' | 'minus' | 'key' | 'clock' | 'question' | 'lock';

interface Way {
    database: Look;
    /** From the server to the middle, and from there to the bucket. */
    sent: Look;
    kept: Look;
    bucket: Look;
    middle: Look;
    mark?: Mark;
}

const good: Way = { database: 'ok', sent: 'ok', kept: 'ok', bucket: 'ok', middle: 'ok', mark: 'check' };

/** What is wrong, and where on the way from the server to the bucket. */
const ways = {
    safe: good,
    key: { ...good, middle: 'warn', mark: 'key' },
    unopened: { ...good, middle: 'quiet', mark: 'question' },
    overdue: { ...good, middle: 'warn', mark: 'clock' },
    unplanned: { ...good, sent: 'missing', middle: 'warn', mark: 'clock' },
    missed: { ...good, sent: 'warn', kept: 'missing', middle: 'warn', mark: 'minus' },
    failed: { ...good, sent: 'bad', kept: 'missing', middle: 'bad', mark: 'cross' },
    /** The server sent it and the bucket said no. The copies from before are still there. */
    refused: { ...good, kept: 'bad', middle: 'bad', mark: 'cross' },
    broken: { ...good, bucket: 'bad', kept: 'bad', middle: 'bad', mark: 'cross' },
    outside: { ...good, kept: 'warn', bucket: 'missing', middle: 'warn', mark: 'minus' },
    other: { database: 'bad', sent: 'bad', kept: 'missing', bucket: 'quiet', middle: 'bad', mark: 'cross' },
    /** Before the first copy, without a bucket and with one. */
    nowhere: { database: 'ok', sent: 'missing', kept: 'missing', bucket: 'missing', middle: 'missing' },
    ready: { database: 'ok', sent: 'missing', kept: 'missing', bucket: 'quiet', middle: 'missing' },
    making: { database: 'ok', sent: 'busy', kept: 'busy', bucket: 'quiet', middle: 'busy', mark: 'lock' },
    opening: { database: 'ok', sent: 'ok', kept: 'busy', bucket: 'ok', middle: 'busy', mark: 'question' },
    unsent: { database: 'ok', sent: 'ok', kept: 'bad', bucket: 'bad', middle: 'bad', mark: 'cross' },
    lost: { database: 'ok', sent: 'bad', kept: 'missing', bucket: 'quiet', middle: 'bad', mark: 'cross' },
    unread: { database: 'bad', sent: 'bad', kept: 'missing', bucket: 'quiet', middle: 'bad', mark: 'cross' },
} satisfies Record<string, Way>;

export type WayState = keyof typeof ways;

const ink: Record<Look, string> = {
    ok: 'text-cell-ok',
    warn: 'text-attention-fg',
    bad: 'text-danger-fg',
    busy: 'text-info-fg',
    quiet: 'text-fg-subtle',
    missing: 'text-fg-subtle',
};

const deep = 'fill-[color-mix(in_srgb,currentColor_18%,var(--color-panel))]';
const light = 'fill-[color-mix(in_srgb,currentColor_38%,var(--color-panel))]';

const marks: Record<Mark, ReactNode> = {
    check: <path d="m-9 0 6 6L10-7" />,
    cross: <path d="m-7-7 14 14m0-14L-7 7" />,
    minus: <path d="M-8 0H8" />,
    clock: <path d="M0-9V0l6 4" />,
    question: <path d="M-5-5a5 5 0 1 1 7.5 4.4Q0 1 0 4M0 10v.1" />,
    key: (
        <>
            <circle cx="-4" cy="4" r="4.5" />
            <path d="M-.6.6 8-8M4.5-4.5l3 3" />
        </>
    ),
    lock: (
        <>
            <rect x="-8" y="-2" width="16" height="11" rx="2.5" />
            <path d="M-4.5-2v-3a4.5 4.5 0 0 1 9 0v3" />
        </>
    ),
};

function Line({ look, d, cut }: { look: Look; d: string; cut: [number, number] }) {
    const broken = look === 'bad' || look === 'warn';
    return (
        <g className={ink[look]} stroke="currentColor" strokeLinecap="round">
            <path d={d} strokeWidth="1.5" strokeDasharray={look === 'missing' ? '1 7' : '4 6'} />
            {broken && (
                <g transform={`translate(${cut.join(' ')})`}>
                    <circle r="9" className="fill-panel" stroke="none" />
                    <path d="m-5 5 4-10m2 10 4-10" strokeWidth="1.5" />
                </g>
            )}
        </g>
    );
}

/** The way of the data: from the database on the server, through a check, into the bucket. The words say the same. */
export function WayPicture({ state, className }: { state: WayState; className?: string }) {
    const { database, sent, kept, bucket, middle, mark }: Way = ways[state];
    const gone = bucket === 'missing';
    return (
        <svg
            viewBox="26 28 408 122"
            fill="none"
            aria-hidden="true"
            focusable="false"
            data-way={state}
            className={cn('block', className)}
        >
            <Line look={sent} d="M138 105h22c20 0 16-28 38-28h4" cut={[179, 91]} />
            <Line look={kept} d="M262 77h13c22 0 19 28 39 28h27" cut={[295, 91]} />

            <g
                className="text-fg-subtle"
                stroke="currentColor"
                strokeWidth="1.5"
                strokeLinejoin="round"
                strokeLinecap="round"
            >
                <path d="M34 55 58 39h56l18 14-19 12H38Z" className={light} />
                <path d="m113 65 19-12v60l-19 14Z" className={deep} />
                <rect x="34" y="53" width="79" height="74" rx="7" className={deep} />
                {[57, 80, 103].map((y) => (
                    <g key={y}>
                        <rect x="38" y={y} width="71" height="19" rx="3.5" className="fill-panel" />
                        <circle cx="47" cy={y + 9.5} r="2.3" className="fill-cell-ok" stroke="none" />
                        <path d={`M55 ${y + 9.5}h5`} strokeWidth="1.5" strokeLinecap="round" />
                    </g>
                ))}
            </g>

            <g className={ink[database]} stroke="currentColor" strokeWidth="1.5">
                <path d="M78 89v39c0 7 13 13 30 13s30-6 30-13V89Z" className={deep} />
                <ellipse cx="108" cy="89" rx="30" ry="11" className={light} />
                <path d="M78 102c0 7 13 12 30 12s30-5 30-12m-60 13c0 7 13 12 30 12s30-5 30-12" />
            </g>

            <g
                className={ink[middle]}
                transform="translate(232 77)"
                stroke="currentColor"
                strokeLinejoin="round"
                strokeLinecap="round"
            >
                <path
                    d="M0-28 25-18v16C25 13 12 25 0 31-12 25-25 13-25-2v-16Z"
                    className={middle === 'missing' ? 'fill-none' : deep}
                    strokeWidth="1.5"
                    strokeDasharray={middle === 'missing' ? '3 5' : undefined}
                />
                {mark && <g strokeWidth="1.5">{marks[mark]}</g>}
            </g>

            <g
                className={ink[bucket]}
                stroke="currentColor"
                strokeLinejoin="round"
                strokeLinecap="round"
                strokeWidth="1.5"
                strokeDasharray={gone ? '4 5' : undefined}
            >
                <path
                    d="M334 109c-14 0-25-10-25-23 0-11 8-21 19-23 3-17 17-29 35-29 17 0 31 11 35 27 16 0 29 11 29 25s-11 23-26 23Z"
                    className={cn(gone ? 'fill-none' : deep, 'text-fg-subtle')}
                />
                <path d="M343 89 351 132c1 6 12 10 27 10s26-4 27-10l8-43Z" className={gone ? 'fill-panel' : light} />
                <ellipse cx="378" cy="89" rx="35" ry="11.5" className={gone ? 'fill-panel' : light} />
                {!gone && (
                    <>
                        <ellipse cx="378" cy="89" rx="28" ry="7.5" className="fill-panel" strokeWidth="1.5" />
                        <path d="M351 99c1 18 12 30 27 30s26-12 27-30" />
                    </>
                )}
            </g>
        </svg>
    );
}
