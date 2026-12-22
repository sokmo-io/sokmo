import { useId } from 'react';

import { cn } from '@/lib/cn';

function Arrow({ x }: { x: number }) {
    return (
        <g transform={`translate(${x} 23.5)`}>
            <path d="M0 0h15" strokeDasharray="3 3" opacity=".7" />
            <path d="M11.5-3.5 15 0l-3.5 3.5" />
        </g>
    );
}

const serverRack = (
    <>
        <rect x="1.5" y="6.5" width="32" height="15" rx="3" />
        <rect x="1.5" y="26.5" width="32" height="15" rx="3" />
        <path d="M7 14h1m12 0h8M7 34h1m12 0h8" />
    </>
);

const windowFrame = (
    <>
        <rect x="1.5" y="6.5" width="60" height="35" rx="4" />
        <path d="M1.5 16.5h60M7.5 11.5h1m4 0h1" />
    </>
);

const browserFrame = (
    <>
        <g transform="translate(57 0)">{windowFrame}</g>
        <path d="M78.5 11.5h32" opacity=".55" />
    </>
);

const overview = (
    <>
        <rect x="86.5" y="8.5" width="32" height="13" rx="3" />
        <rect x="86.5" y="26.5" width="13.5" height="13" rx="3" />
        <rect x="105" y="26.5" width="13.5" height="13" rx="3" />
    </>
);

const phoneWithCode = (
    <>
        <rect x="18.5" y="4.5" width="26" height="40" rx="4.5" />
        <path d="M28.5 9.5h6" opacity=".55" />
        <g className="fill-current stroke-none">
            <circle cx="23.5" cy="24.5" r="1.4" />
            <circle cx="27" cy="24.5" r="1.4" />
            <circle cx="30.5" cy="24.5" r="1.4" />
            <circle cx="35" cy="24.5" r="1.4" />
            <circle cx="38.5" cy="24.5" r="1.4" />
            <circle cx="42" cy="24.5" r="1.4" opacity=".35" />
        </g>
        <path d="M27.5 39.5h8" opacity=".55" />
    </>
);

const arts = {
    verify: (
        <>
            {phoneWithCode}
            <Arrow x={52.5} />
            <path d="M86.5 6.5 99 11v10.5c0 8.5-5.2 14.8-12.5 18.5C79.2 36.3 74 30 74 21.5V11z" />
            <path d="m80.5 23.5 4 4 7.5-8" className="stroke-accent-fg" />
        </>
    ),
    passkey: (
        <>
            {phoneWithCode}
            <Arrow x={52.5} />
            <circle cx="81" cy="24" r="6.5" className="stroke-accent-fg" />
            <path d="M87.5 24h13m-4 0v5m-4.5-5v3.5" className="stroke-accent-fg" />
        </>
    ),
    recovery: (
        <>
            {phoneWithCode}
            <Arrow x={52.5} />
            <rect x="74.5" y="6.5" width="25" height="35" rx="3" />
            <path d="M80 15h14M80 21h14M80 27h9" opacity=".55" />
            <path d="m80.5 34 2.5 2.5 5-5" className="stroke-accent-fg" />
        </>
    ),
    servers: (
        <>
            {windowFrame}
            <path d="m10 24 5 5-5 5" className="stroke-accent-fg" />
            <path d="M21.5 29h16m5 0h9" opacity=".55" />
            <Arrow x={66.5} />
            <g transform="translate(85 0)">{serverRack}</g>
        </>
    ),
    sites: (
        <>
            <circle cx="7.5" cy="11" r="4" />
            <circle cx="7.5" cy="37" r="4" />
            <path d="M7.5 15v18m0-1c0-12 20-4 20-17" />
            <circle cx="27.5" cy="11" r="4" className="stroke-accent-fg" />
            <Arrow x={38.5} />
            {browserFrame}
            <g opacity=".55">
                <path d="M67 24.5h20m-20 8h13" />
                <rect x="95" y="24.5" width="15" height="8" rx="3" />
            </g>
        </>
    ),
    deploys: (
        <>
            <rect x="1.5" y="6.5" width="60" height="35" rx="4" />
            <circle cx="31.5" cy="19" r="5" />
            <path d="M12.5 19h14m10 0h14" />
            <path d="M10.5 33.5h24m4 0h14" opacity=".55" />
            <Arrow x={66.5} />
            <rect x="86.5" y="6.5" width="32" height="35" rx="4" />
            <path d="M86.5 16.5h32M102.5 6.5v10" />
            <rect x="93.5" y="24.5" width="18" height="9" rx="4" />
            <circle cx="107" cy="29" r="2" className="stroke-accent-fg" />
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

            <Arrow x={66.5} />

            <rect x="86.5" y="6.5" width="32" height="22" rx="4" />
            <path d="m95.5 13.5 4 4-4 4m7 0h7" />
            <rect x="86.5" y="32.5" width="32" height="9" rx="3" />
            <path d="M92 37h1m12 0h8" />
        </>
    ),
    agents: (
        <>
            <rect x="5.5" y="12" width="24" height="24" rx="4" />
            <path d="M11.5 8v4m6-4v4m6-4v4M11.5 36v4m6-4v4m6-4v4M1.5 18h4m-4 6h4m-4 6h4M29.5 18h4m-4 6h4m-4 6h4" />
            <rect x="12.5" y="19" width="10" height="10" rx="3" className="stroke-accent-fg" />
            <Arrow x={38.5} />
            {browserFrame}
            <path d="M82.5 26.5h12v3a6 6 0 0 1-12 0zM85.5 22v4.5m6-4.5v4.5m-3 9v6" />
        </>
    ),
    notifications: (
        <>
            <path d="M17.5 6.5v3a11 11 0 0 1 11 11v4q0 5 5 10h-32q5-5 5-10v-4a11 11 0 0 1 11-11" />
            <path d="M13.5 38.5a4.5 4.5 0 0 0 8 0" className="stroke-accent-fg" />
            <Arrow x={38.5} />
            <path d="M62.5 6.5h52a4 4 0 0 1 4 4v20a4 4 0 0 1-4 4h-36l-9 7v-7h-7a4 4 0 0 1-4-4v-20a4 4 0 0 1 4-4Z" />
            <path d="M68.5 16.5h40m-40 8h25" opacity=".55" />
        </>
    ),
    search: (
        <>
            <rect x="1.5" y="8.5" width="117" height="25" rx="4" />
            <circle cx="15.5" cy="20" r="5" />
            <path d="m19 23.5 4 4" />
            <path d="M32.5 15v12" className="stroke-accent-fg" />
        </>
    ),
    diary: (
        <>
            <rect x="1.5" y="6.5" width="60" height="35" rx="4" />
            <path d="M9.5 24h11m20 0h13" />
            <path d="M20.5 24h4l4-10 5 20 4-10h3" className="stroke-accent-fg" />
            <Arrow x={66.5} />
            <rect x="88.5" y="6.5" width="30" height="35" rx="3" />
            <path d="M95.5 6.5v35M86 15h5m-5 9h5m-5 9h5" />
            <path d="M101.5 15.5h11m-11 7h11m-11 7h7" opacity=".55" />
        </>
    ),
    environment: (
        <>
            <rect x="1.5" y="6.5" width="60" height="35" rx="4" />
            <path d="M10 17.5h9m7 0h27M10 30.5h28m7 0h8" />
            <circle cx="22.5" cy="17.5" r="3.5" className="stroke-accent-fg" />
            <circle cx="41.5" cy="30.5" r="3.5" />
            <Arrow x={66.5} />
            <path d="M90.5 6.5h18l10 10v21a4 4 0 0 1-4 4h-24a4 4 0 0 1-4-4v-27a4 4 0 0 1 4-4ZM108.5 6.5v10h10" />
            <path d="M93.5 24.5h18m-18 8h12" opacity=".55" />
        </>
    ),
    storage: (
        <>
            <path d="M5.5 6.5h18l10 10v21a4 4 0 0 1-4 4h-24a4 4 0 0 1-4-4v-27a4 4 0 0 1 4-4ZM23.5 6.5v10h10" />
            <path d="M8.5 24.5h18m-18 8h12" opacity=".55" />
            <Arrow x={42.5} />
            <path d="m68.5 12.5 5 25c1 5.5 33 5.5 34 0l5-25" />
            <ellipse cx="90.5" cy="12.5" rx="22" ry="6" className="stroke-accent-fg" />
            <path d="M73 24.5c6 4 29 4 35 0" opacity=".55" />
        </>
    ),
    metrics: (
        <>
            {serverRack}
            <Arrow x={38.5} />
            <rect x="58.5" y="6.5" width="60" height="35" rx="4" />
            <path d="M67.5 31.5 78 22l10 5.5 9-11 9 3" />
            <circle cx="109" cy="20.5" r="3" className="stroke-accent-fg" />
        </>
    ),
    'not-found': (
        <>
            {windowFrame}
            <path d="M27 24h-6a5 5 0 0 0 0 10h6m9-10h6a5 5 0 0 1 0 10h-6M22 29h5m9 0h5" />
            <path d="m33.5 23-4 12" className="stroke-accent-fg" />
            <Arrow x={66.5} />
            {overview}
        </>
    ),
    'server-error': (
        <>
            <rect x="1.5" y="6.5" width="60" height="15" rx="3" />
            <rect x="1.5" y="26.5" width="60" height="15" rx="3" />
            <path d="M10 14h1m25 0h17M36 34h17" />
            <path d="m8 31.5 5 5m0-5-5 5" className="stroke-accent-fg" />
            <Arrow x={66.5} />
            {overview}
        </>
    ),
};

export type ArtName = keyof typeof arts;

interface ArtProps {
    className?: string;
    'aria-label'?: string;
}

export function EmptyArt({ name }: { name: ArtName }) {
    return (
        <svg
            viewBox="0 0 120 48"
            width="120"
            height="48"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.5"
            strokeLinecap="round"
            strokeLinejoin="round"
            aria-hidden="true"
            focusable="false"
            className="h-auto max-w-full shrink-0 text-fg-muted"
        >
            {arts[name]}
        </svg>
    );
}

const signals: Record<number, string> = {
    24: 'fill-cell-warn',
    43: 'fill-line-strong',
    60: 'fill-cell-bad',
    82: 'fill-line-strong',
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
                        className={deploying ? undefined : (signals[i] ?? 'fill-cell-quiet')}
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
