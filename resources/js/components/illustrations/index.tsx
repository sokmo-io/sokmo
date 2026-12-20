import { useId } from 'react';

import { cn } from '@/lib/cn';

const arts = {
    servers: (
        <>
            <rect x="7" y="7" width="34" height="12" rx="3" />
            <rect x="7" y="23" width="34" height="12" rx="3" />
            <path d="M12 13h3m-3 16h3M30 13h6m-6 16h6M24 35v6m-8 0h16" />
        </>
    ),
    sites: (
        <>
            <rect x="5" y="8" width="38" height="31" rx="4" />
            <path d="M5 16h38M10 12h1m4 0h1M19 23l-5 5 5 5m10-10 5 5-5 5m-7 1 4-12" />
        </>
    ),
    deploys: (
        <>
            <circle cx="10" cy="34" r="4" />
            <circle cx="10" cy="13" r="4" />
            <path d="M10 17v13m4 4h6a10 10 0 0 0 10-10v-3M22 15l8-8 8 8m-8-8v16" />
        </>
    ),
    keys: (
        <>
            <rect x="1.5" y="6.5" width="60" height="35" rx="4" />
            <g className="stroke-accent-fg">
                <circle cx="25" cy="18.5" r="5.5" />
                <path d="M30.5 18.5h13v4m-5-4v3" />
            </g>
            <path d="M10.5 33.5h24m4 0h14" opacity=".55" />

            <path d="M66.5 23.5h15" strokeDasharray="3 3" opacity=".7" />
            <path d="m78 20 3.5 3.5L78 27" />

            <rect x="86.5" y="6.5" width="32" height="22" rx="4" />
            <path d="m95.5 13.5 4 4-4 4m7 0h7" />
            <rect x="86.5" y="32.5" width="32" height="9" rx="3" />
            <path d="M92 37h1m12 0h8" />
        </>
    ),
    agents: (
        <>
            <path d="M14 8H9a3 3 0 0 0-3 3v26a3 3 0 0 0 3 3h5m20-32h5a3 3 0 0 1 3 3v26a3 3 0 0 1-3 3h-5" />
            <rect x="12" y="17" width="24" height="14" rx="3" />
            <path d="M18 23v2m6-2v2m6-2v2" />
        </>
    ),
    notifications: (
        <>
            <path d="M12 24v-4a12 12 0 0 1 24 0v4q0 6 5 10H7q5-4 5-10ZM20 39a5 5 0 0 0 8 0M24 5v3" />
        </>
    ),
    search: (
        <>
            <circle cx="20" cy="20" r="13" />
            <path d="M30 30l11 11M14 20h12" />
        </>
    ),
    diary: (
        <>
            <rect x="10" y="6" width="29" height="36" rx="3" />
            <path d="M17 6v36m6-26h10m-10 7h7M7 15h5m-5 9h5m-5 9h5" />
        </>
    ),
    'not-found': (
        <>
            <path d="M10 6h20l8 8v28H10zM30 6v8h8M19 21a5 5 0 1 1 8 4q-3 2-3 5m0 4v1" />
        </>
    ),
    'server-error': (
        <>
            <rect x="6" y="8" width="36" height="12" rx="3" />
            <path d="M12 14h2m-2 17h2m7-6H9a3 3 0 0 0-3 3v6a3 3 0 0 0 3 3h12m8-10 12 12m0-12L29 39" />
        </>
    ),
};
export type ArtName = keyof typeof arts;

interface ArtProps {
    className?: string;
    'aria-label'?: string;
}

export function EmptyArt({ name, className, 'aria-label': label }: ArtProps & { name: ArtName }) {
    const width = name === 'keys' ? 120 : 48;
    return (
        <svg
            viewBox={`0 0 ${width} 48`}
            width={width}
            height="48"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.5"
            strokeLinecap="round"
            strokeLinejoin="round"
            aria-hidden={label ? undefined : true}
            aria-label={label}
            role={label ? 'img' : undefined}
            focusable="false"
            className={cn('h-auto max-w-full shrink-0 text-fg-muted', className)}
        >
            {arts[name]}
        </svg>
    );
}

const signals: Record<number, string> = {
    24: 'fill-cell-warn',
    43: 'fill-cell-off',
    60: 'fill-cell-bad',
    82: 'fill-cell-off',
    103: 'fill-cell-warn',
};

export function HealthFieldArt({ className, 'aria-label': label }: ArtProps) {
    const id = useId();
    return (
        <svg
            viewBox="0 0 240 160"
            width="240"
            height="160"
            aria-hidden={label ? undefined : true}
            aria-label={label}
            role={label ? 'img' : undefined}
            focusable="false"
            className={cn('h-auto w-full', className)}
        >
            <defs>
                <radialGradient id={id}>
                    <stop stopColor="var(--s-brand-mark)" stopOpacity=".3" />
                    <stop offset="1" stopColor="var(--s-brand-mark)" stopOpacity="0" />
                </radialGradient>
                <pattern
                    id={id + '-deploy'}
                    patternUnits="userSpaceOnUse"
                    width="6"
                    height="6"
                    patternTransform="rotate(36)"
                >
                    <rect width="6" height="6" className="fill-cell-info" />
                    <rect width="3" height="6" className="fill-cell-info-2" />
                </pattern>
            </defs>
            <ellipse cx="130" cy="80" rx="110" ry="80" fill={`url(#${id})`} />
            {Array.from({ length: 14 * 9 }, (_, i) => {
                const col = i % 14;
                const row = Math.floor(i / 14);
                const fade = Math.hypot(col - 7, row - 4) / 9;
                const deploying = i === 34 || i === 93;
                return (
                    <rect
                        key={i}
                        x={col * 17 + 3}
                        y={row * 17 + 5.5}
                        width="13"
                        height="13"
                        rx="3"
                        opacity={signals[i] || deploying ? 1 : 1 - fade ** 2}
                        className={deploying ? undefined : (signals[i] ?? 'fill-cell-ok')}
                        fill={deploying ? `url(#${id}-deploy)` : undefined}
                    />
                );
            })}
            <g fill="none" className="stroke-accent-fg">
                <rect x="120.5" y="72" width="16" height="16" rx="4.5" />
                <path
                    d="M124 80h2l1.5-3 2 6 1.5-3h2"
                    strokeLinecap="round"
                    strokeLinejoin="round"
                    className="stroke-fg-on-emphasis"
                />
            </g>
        </svg>
    );
}
