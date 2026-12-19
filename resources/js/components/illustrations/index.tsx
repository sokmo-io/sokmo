import type { ReactNode } from 'react';

import { cn } from '@/lib/cn';

/*
 * Empty-state art: small line drawings in graphite with one touch of the
 * brand green, on a 120 x 96 grid with 1.5px strokes. Each has one slow,
 * subtle movement that plays a few times and then rests (none under
 * reduced motion). Decorative: the words beside them say what is empty.
 */

export type ArtName = 'sites' | 'servers' | 'deploys' | 'agents' | 'diary' | 'not-found' | 'server-error' | 'search';

const line = 'stroke-line-strong';
const soft = 'stroke-fg-subtle';
const green = 'stroke-accent-fg';

function Frame({ children, className }: { children: ReactNode; className?: string }) {
    return (
        <svg
            viewBox="0 0 120 96"
            width={120}
            height={96}
            fill="none"
            strokeWidth={1.5}
            strokeLinecap="round"
            strokeLinejoin="round"
            aria-hidden="true"
            focusable="false"
            className={cn('shrink-0', className)}
        >
            {/* a faint ground line */}
            <path d="M14 86h92" className="stroke-line" />
            {children}
        </svg>
    );
}

const arts: Record<ArtName, ReactNode> = {
    // A browser window with a blinking cursor where the first domain goes.
    sites: (
        <>
            <rect x="22" y="18" width="76" height="56" rx="6" className={line} />
            <path d="M22 30h76" className={line} />
            <circle cx="30" cy="24" r=".8" className={soft} />
            <circle cx="35" cy="24" r=".8" className={soft} />
            <rect x="34" y="42" width="40" height="10" rx="3" className={soft} />
            <path d="M40 47h14" className={green} />
            <path d="M58 44v6" className={cn(green, 'ui-art-blink')} />
            <path d="M34 60h26" className="stroke-line" />
        </>
    ),
    // Two server units, the lower one dashed: room for a server; a lamp blinks.
    servers: (
        <>
            <rect x="28" y="22" width="64" height="20" rx="4" className={line} />
            <rect x="28" y="50" width="64" height="20" rx="4" strokeDasharray="3 4" className={soft} />
            <path d="M38 32h4M60 32h22" className={line} />
            <circle cx="38" cy="60" r="1" className={cn(green, 'ui-art-blink')} />
            <path d="M60 60h22" strokeDasharray="2 4" className={soft} />
        </>
    ),
    // An arrow going up out of a tray, floating gently.
    deploys: (
        <>
            <path d="M34 58v10c0 2.2 1.8 4 4 4h44c2.2 0 4-1.8 4-4V58" className={line} />
            <g className="ui-art-float">
                <path d="M60 60V24M50 34l10-10 10 10" className={green} />
            </g>
            <path d="M44 80h32" className="stroke-line" strokeDasharray="2 4" />
        </>
    ),
    // An agent's head with two dots orbiting it: waiting for a first call.
    agents: (
        <>
            <rect x="44" y="38" width="32" height="26" rx="7" className={line} />
            <path d="M60 38v-8" className={line} />
            <circle cx="60" cy="28" r="1.6" className={green} />
            <path d="M54 50v2M66 50v2" className={soft} />
            <path d="M38 48v6M82 48v6" className={line} />
            <g className="ui-art-orbit">
                <circle cx="60" cy="48" r="26" className="stroke-line" strokeDasharray="2 5" />
                <circle cx="86" cy="48" r="2" className="fill-accent-fg stroke-none" />
                <circle cx="34" cy="48" r="1.5" className="fill-fg-subtle stroke-none" />
            </g>
        </>
    ),
    // An open book with blank lines and a pen that taps.
    diary: (
        <>
            <path d="M60 28c-8-5-18-6-28-4v44c10-2 20-1 28 4 8-5 18-6 28-4V24c-10-2-20-1-28 4z" className={line} />
            <path d="M60 28v44" className={line} />
            <path d="M38 36h14M38 44h10M68 36h14M68 44h10" className="stroke-line" />
            <path d="M68 52h8" className={cn(green, 'ui-art-blink')} />
        </>
    ),
    // A map pin over a dashed path that ends nowhere.
    'not-found': (
        <>
            <path d="M24 74c10-8 22-4 30-10s10-16 22-14" className={soft} strokeDasharray="3 4" />
            <g className="ui-art-float">
                <path d="M84 50c-6-7-10-12-10-17a10 10 0 0 1 20 0c0 5-4 10-10 17z" className={line} />
                <circle cx="84" cy="33" r="3" className={green} />
            </g>
            <path d="M20 70l8 8M28 70l-8 8" className="stroke-danger-fg" />
        </>
    ),
    // A server with a broken health line and a red lamp that breathes.
    'server-error': (
        <>
            <rect x="28" y="26" width="64" height="40" rx="5" className={line} />
            <path d="M28 40h64" className={line} />
            <path d="M36 54h8l4-6 5 12 4-8h6" className={soft} />
            <path d="M68 54h16" className={soft} strokeDasharray="2 3" />
            <circle cx="38" cy="33" r="1.6" className={cn('fill-danger-fg stroke-none', 'ui-art-blink')} />
            <path d="M46 33h12" className="stroke-line" />
        </>
    ),
    // A lens over rows: nothing matches.
    search: (
        <>
            <path d="M30 30h40M30 40h28M30 50h34" className="stroke-line" />
            <g className="ui-art-float">
                <circle cx="72" cy="52" r="12" className={line} />
                <path d="M81 61l9 9" className={green} />
            </g>
        </>
    ),
};

/** One empty-state drawing by name. */
export function EmptyArt({ name, className }: { name: ArtName; className?: string }) {
    return <Frame className={className}>{arts[name]}</Frame>;
}

/**
 * The login page's hero: the site health grid as a quiet field of cells,
 * mostly healthy, one deploying (moving stripes), one slow. It fades in once.
 */
export function HealthFieldArt({ className }: { className?: string }) {
    const cols = 14;
    const rows = 9;
    const special: Record<number, 'info' | 'warn' | 'off'> = {
        31: 'info',
        58: 'warn',
        87: 'off',
        100: 'off',
        102: 'info',
    };
    return (
        <div
            aria-hidden="true"
            className={cn('ui-cells-in grid gap-[7px]', className)}
            style={{ gridTemplateColumns: `repeat(${cols}, minmax(0, 1fr))` }}
        >
            {Array.from({ length: cols * rows }, (_, i) => {
                const fade = 1 - Math.hypot((i % cols) - cols * 0.7, Math.floor(i / cols) - rows * 0.35) / 13;
                return (
                    <span
                        key={i}
                        data-state={special[i]}
                        className="ui-cell pointer-events-none"
                        style={{ ['--i' as string]: i, opacity: Math.max(0.12, Math.min(1, fade)) }}
                    />
                );
            })}
        </div>
    );
}
