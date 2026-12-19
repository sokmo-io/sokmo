import { useId } from 'react';

import { cn } from '@/lib/cn';

const plus = <path d="M-3 0h6M0-3v6" />;
const green = 'text-accent-fg';
const metal = 'fill-raised stroke-fg-muted';
const recess = 'fill-inset stroke-line-strong';
const fine = 'stroke-fg-muted';
const faint = 'stroke-line-strong';

function Guides() {
    return (
        <g className={faint} strokeWidth="1">
            <path
                d="M24 40h192M24 80h192M24 120h192M40 24v112M80 24v112M120 24v112M160 24v112M200 24v112"
                strokeDasharray="1 5"
            />
            <g transform="translate(40 40)">{plus}</g>
            <g transform="translate(200 40)">{plus}</g>
            <g transform="translate(40 120)">{plus}</g>
            <g transform="translate(200 120)">{plus}</g>
        </g>
    );
}

function Sites() {
    return (
        <>
            <path d="M29 135h182m-156 5h34m56 0h14" className={faint} />
            <rect x="63" y="124" width="22" height="10" rx="2" className={metal} />
            <rect x="155" y="124" width="22" height="10" rx="2" className={metal} />
            <path d="M55 43 69 26q2-3 6-3h90q4 0 6 3l14 17" className={metal} />
            <path d="M78 29h84m-89 5h94" className={faint} />
            <rect x="53" y="40" width="134" height="88" rx="8" className={metal} />
            <rect x="64" y="49" width="112" height="70" rx="5" className={recess} />
            {[55, 76, 96, 113].map((y) => (
                <path key={y} d={`M58 ${y}h1m122 0h1`} className={fine} strokeWidth="2" />
            ))}
            <g className={green}>
                <rect
                    x="71"
                    y="56"
                    width="98"
                    height="35"
                    rx="4"
                    strokeDasharray="4 4"
                    fill="currentColor"
                    fillOpacity=".08"
                />
                <rect x="108" y="64" width="24" height="19" rx="3" fill="currentColor" fillOpacity=".12" />
                <path d="M108 70h24m-20-3h1" />
                <path d="M117.5 76.5h5m-2.5-2.5v5" className="ui-art-blink" />
            </g>
            <rect x="71" y="98" width="98" height="14" rx="3" className={recess} />
            <path d="M78 105h2m5 0h2m57-2v4m5-4v4m5-4v4m5-4v4" className={fine} />
        </>
    );
}

function Servers() {
    return (
        <>
            <path d="M36 134h163m-113 5h34" className={faint} />
            <path d="M97 18C90 31 56 64 56 88a41 41 0 0 0 82 0c0-24-34-57-41-70Z" className={metal} />
            <path d="M66 72q3-9 14-23M74 113q10 11 25 10" className={fine} />
            {[68, 88].map((y) => (
                <g key={y} transform={`translate(73 ${y})`}>
                    <rect width="48" height="16" rx="4" className="fill-panel" />
                    <circle cx="8" cy="8" r="2" fill="currentColor" stroke="none" />
                    <path d="M15 8h7m9 0h9" className={fine} />
                </g>
            ))}
            <path d="M121 96h16c13 0 7 28 24 28q14 0 14-15V92" className={fine} strokeWidth="5" />
            <path d="M121 96h16c13 0 7 28 24 28q14 0 14-15V92" className="stroke-raised" strokeWidth="2" />
            <g className={green}>
                <path d="M169 68V58m12 10V58" strokeWidth="3" />
                <path d="M163 68h24v8q0 9-8 11v5h-8v-5q-8-2-8-11Z" className="fill-panel" />
                <path d="M161 68h28v5h-28z" fill="currentColor" fillOpacity=".2" />
                <path d="M171 79h8" />
                <path d="m160 55-5-5m20 0v-7m15 12 5-5" className="ui-art-blink" />
            </g>
        </>
    );
}

function Deploys() {
    return (
        <>
            <path d="M22 101h79m38 0h79" className={fine} />
            <path
                d="M54 101c24 0 22 32 46 32h39c23 0 24-32 47-32M44 101v-7q0-28 27-28h9"
                className={fine}
                strokeDasharray="3 5"
            />
            <circle cx="44" cy="101" r="7" className={metal} />
            <circle cx="196" cy="101" r="7" className={metal} />
            <circle cx="80" cy="66" r="3" className={metal} />
            <path d="M37 101h14m138 0h14" className={fine} />
            <path d="m78 97 4 4-4 4m82-8 4 4-4 4" />
            <g className={green}>
                <circle cx="120" cy="101" r="19" strokeDasharray="4 4" fill="currentColor" fillOpacity=".08" />
                <circle cx="120" cy="101" r="10" strokeOpacity=".5" />
                <path d="M120 73v15" strokeDasharray="2 4" />
                <g className="ui-art-float">
                    <path d="m120 20 24 13v23l-24 13-24-13V33z" className="fill-panel" />
                    <path d="m120 46 24-13v23l-24 13z" fill="currentColor" fillOpacity=".22" />
                    <path d="m96 33 24 13m-12-19.5 24 13v9l5-2.75v-9l-24-13" fill="currentColor" fillOpacity=".13" />
                    <path d="m102 51 6 3" />
                </g>
            </g>
        </>
    );
}

function Agents() {
    return (
        <>
            <path d="M40 75c-31 0-26 54 6 54h18c16 0 22-13 39-13h10" className={fine} strokeWidth="6" />
            <path d="M40 75c-31 0-26 54 6 54h18c16 0 22-13 39-13h10" className="stroke-raised" strokeWidth="3" />
            <rect x="38" y="66" width="19" height="18" rx="3" className={metal} />
            <path d="M44 67v16m5-16v16M69 54V43" />
            <circle cx="69" cy="40" r="3" className={metal} />
            <path d="M92 61h17v7H92zm0 21h17v7H92z" className={metal} />
            <rect x="54" y="54" width="39" height="42" rx="10" className={metal} />
            <rect x="86" y="51" width="9" height="48" rx="3" className="fill-panel" />
            <rect x="60" y="65" width="20" height="20" rx="6" className={recess} />
            <path d="M67 73v4m6-4v4" strokeWidth="2.5" />
            <g className={green}>
                <g className="ui-art-float">
                    <path
                        d="M164 68a24 24 0 1 1 0 14h-10v8h-10v-8h-9l-7-7 7-7z"
                        fill="currentColor"
                        fillOpacity=".13"
                    />
                    <circle cx="192" cy="75" r="7" className="fill-panel" />
                    <path d="M137 74h23" />
                </g>
                <path d="m115 50-3-7m11 10 5-7m-13 54-3 7m11-10 5 7" />
            </g>
            <circle cx="118" cy="116" r="4" className={metal} />
        </>
    );
}

function Diary() {
    return (
        <>
            <path d="M28 130h184m-135 5h31" className={faint} />
            <path d="M46 52q39-6 74 8 35-14 74-8v72q-38-6-68 4h-12q-30-10-68-4z" className={metal} />
            <path d="M51 47q36-8 69 8 33-16 69-8v71q-36-6-69 8-33-14-69-8z" className={recess} />
            <path d="M57 40q36-6 63 11 27-17 63-11v72q-36-6-63 11-27-17-63-11z" className="fill-panel" />
            <path d="M120 51v72q-5-4-11-6V46z" fill="currentColor" fillOpacity=".09" stroke="none" />
            <path d="M120 51v72" />
            <g className={fine} strokeDasharray="1 5" strokeWidth="2">
                <path d="M69 72q19-1 34 5M69 83q19-1 34 5M69 94q12-1 22 2M137 78q14-6 34-6M137 89q11-5 23-5" />
            </g>
            <path d="M69 56q12-1 22 2" />
            <g className={green}>
                <path d="M151 40v25l7-6 7 4V38q-7 0-14 2Z" fill="currentColor" fillOpacity=".2" />
                <g className="ui-art-float">
                    <path d="M123 15a11 11 0 1 0 11 13 11 11 0 0 1-11-13Z" fill="currentColor" fillOpacity=".18" />
                    <g transform="translate(99 29)">{plus}</g>
                    <g transform="translate(144 17)">{plus}</g>
                </g>
            </g>
        </>
    );
}

function NotFound() {
    return (
        <>
            {Array.from({ length: 24 }, (_, i) => (
                <rect
                    key={i}
                    x={41 + (i % 6) * 22}
                    y={38 + Math.floor(i / 6) * 22}
                    width="16"
                    height="16"
                    rx="4"
                    className={i === 11 ? green : i % 5 === 0 ? recess : metal}
                    strokeDasharray={i === 11 ? '3 3' : undefined}
                    opacity={i === 11 ? 1 : 0.85 - Math.abs((i % 6) - 3) * 0.13}
                />
            ))}
            <g className={green}>
                <path d="M159 68c25 0 16-45 40-35 19 8-6 30-6 45" strokeDasharray="3 5" />
                <g className="ui-art-float">
                    <g transform="translate(193 96) rotate(14)">
                        <rect x="-13" y="-13" width="26" height="26" rx="6" fill="currentColor" fillOpacity=".16" />
                        <path d="M-4-4a4 4 0 1 1 6 3.5Q0 .5 0 2" strokeWidth="2" />
                        <circle cy="7" r="1.25" fill="currentColor" stroke="none" />
                    </g>
                </g>
            </g>
            <path d="M181 122h24m-18 5h12" className={faint} />
        </>
    );
}

function ServerError() {
    return (
        <>
            <path d="M30 134h180m-118 5h65" className={faint} />
            <rect x="65" y="40" width="110" height="92" rx="4" className={recess} />
            {[29, 104].map((y) => (
                <g key={y} transform={`translate(56 ${y})`}>
                    <rect width="128" height="25" rx="5" className={metal} />
                    <circle cx="12" cy="12.5" r="3" className={recess} />
                    <path d="M23 12.5h16m49-3v6m6-6v6m6-6v6m6-6v6m6-6v6" className={fine} />
                </g>
            ))}
            <rect x="56" y="59" width="128" height="40" rx="5" className="fill-panel" />
            <path d="M65 69h110M65 89h110" className={faint} strokeDasharray="1 5" />
            <g className="text-danger-fg">
                <circle
                    cx="68"
                    cy="41.5"
                    r="7"
                    fill="currentColor"
                    fillOpacity=".15"
                    stroke="none"
                    className="ui-art-blink"
                />
                <circle cx="68" cy="41.5" r="3" fill="currentColor" />
                <path d="M27 79h47l6-8 9 19 11-28 9 17h6m20 0h10l5-6 7 12 5-6h51" strokeWidth="2.5" />
                <path d="m117 88 5-6m6-6 5-6m-13-1 3 5m4 10 3 5" />
            </g>
        </>
    );
}

function Search() {
    return (
        <>
            {[37, 69, 101].map((y) => (
                <g key={y} transform={`translate(48 ${y})`}>
                    <rect width="127" height="24" rx="5" className={metal} />
                    <rect x="8" y="7" width="10" height="10" rx="2" className={recess} />
                    <path d="M27 12h36m7 0h18m20 0h9" className={fine} />
                </g>
            ))}
            <g className="ui-art-float">
                <path d="m166 96 25 25" className={fine} strokeWidth="10" />
                <path d="m166 96 25 25" className="stroke-raised" strokeWidth="7" />
                <circle cx="145" cy="75" r="32" className="fill-panel" />
                <g className={green}>
                    <circle cx="145" cy="75" r="26" fill="currentColor" fillOpacity=".08" />
                    <path d="M125 75h40" strokeDasharray="2 5" strokeWidth="2" />
                </g>
            </g>
        </>
    );
}

const arts = {
    sites: Sites,
    servers: Servers,
    deploys: Deploys,
    agents: Agents,
    diary: Diary,
    'not-found': NotFound,
    'server-error': ServerError,
    search: Search,
};
export type ArtName = keyof typeof arts;

interface ArtProps {
    className?: string;
    'aria-label'?: string;
}

export function EmptyArt({ name, className, 'aria-label': label }: ArtProps & { name: ArtName }) {
    const Scene = arts[name];
    return (
        <svg
            viewBox="0 0 240 160"
            width="240"
            height="160"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.5"
            strokeLinecap="round"
            strokeLinejoin="round"
            aria-hidden={label ? undefined : true}
            aria-label={label}
            role={label ? 'img' : undefined}
            focusable="false"
            className={cn('h-auto max-w-full shrink-0 text-fg-2', className)}
        >
            <Guides />
            <Scene />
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
