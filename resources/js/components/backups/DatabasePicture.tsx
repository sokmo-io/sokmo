import { useLayoutEffect, useRef, type ReactNode } from 'react';

import { Icon } from '@/components/Icon';
import { StatusChip } from '@/components/SettingsNav';
import { carriesTime } from '@/lib/backups';
import { cn } from '@/lib/cn';
import { canMove, EASE_OUT } from '@/lib/motion';

import { Broken } from './Way';

const EASE_IN_OUT = 'cubic-bezier(0.77, 0, 0.175, 1)';

export interface DatabaseBox {
    title: ReactNode;
    /** Its name on the server, once it has one. */
    name?: string | null;
    facts?: ReactNode;
    /** `new`: it is still being made. `going`: this action removes it. */
    look?: 'new' | 'going';
    /** What this action does with it, when that is not plain from the wires. */
    tag?: ReactNode;
}

type Place = 0 | 1;

/** Where a wire from the site ends: the middle of each box. */
const ends = ['M0 50H50V25H100', 'M0 50H50V75H100'];

/**
 * The site and its two databases: its own above, the one from the backup below. A solid line joins
 * the site to the one it uses. A dashed line shows the one it will use after this action. Without
 * `used`, nobody knows which one it uses, and no box says that it does.
 */
export function DatabasePicture({
    site,
    boxes,
    used,
    next,
    broken = false,
    label,
}: {
    site: string;
    boxes: [DatabaseBox, DatabaseBox];
    used?: Place;
    next?: Place;
    /** The site has no database for some seconds. */
    broken?: boolean;
    /** The whole picture in words. */
    label: string;
}) {
    const root = useRef<HTMLDivElement>(null);
    const tag = useRef<HTMLSpanElement>(null);
    const wire = useRef<SVGPathElement>(null);
    const before = useRef<{ used?: Place; top: number }>({ used, top: 0 });

    // When the site changes its database, the tag goes to the other box, and the wire follows.
    useLayoutEffect(() => {
        if (!tag.current || !root.current) {
            before.current = { used, top: 0 };
            return;
        }
        const top = tag.current.getBoundingClientRect().top - root.current.getBoundingClientRect().top;
        const from = before.current;
        before.current = { used, top };
        if (from.used === undefined || from.used === used || !canMove() || !tag.current.animate) return;
        tag.current.animate([{ transform: `translateY(${from.top - top}px)` }, { transform: 'none' }], {
            duration: 480,
            easing: EASE_IN_OUT,
        });
        wire.current?.animate([{ opacity: 0 }, { opacity: 1 }], {
            duration: 280,
            delay: 200,
            fill: 'backwards',
            easing: EASE_OUT,
        });
    });

    return (
        <div
            ref={root}
            role="group"
            aria-label={label}
            className="grid grid-cols-[minmax(4rem,6rem)_1.5rem_minmax(0,1fr)] sm:grid-cols-[minmax(6rem,10rem)_3rem_minmax(0,1fr)]"
        >
            <div className="flex min-w-0 flex-col items-center justify-center gap-1.5 self-center rounded-md border border-line-strong bg-raised px-2 py-3 text-center">
                <Icon name="site" size={16} className="text-fg-2" />
                <span
                    className="line-clamp-3 text-[12.5px] leading-4 font-medium [overflow-wrap:anywhere] text-fg"
                    title={site}
                >
                    {site}
                </span>
            </div>
            <svg
                viewBox="0 0 100 100"
                preserveAspectRatio="none"
                aria-hidden="true"
                focusable="false"
                className="size-full overflow-visible"
            >
                {next !== undefined && next !== used && (
                    <path
                        d={ends[next]}
                        fill="none"
                        stroke="var(--color-cell-info)"
                        strokeWidth="2"
                        strokeDasharray="4 4"
                        vectorEffect="non-scaling-stroke"
                    />
                )}
                {used === undefined ? (
                    <path
                        d={ends.join('')}
                        fill="none"
                        stroke="var(--color-cell-warn)"
                        strokeWidth="2"
                        strokeDasharray="4 5"
                        vectorEffect="non-scaling-stroke"
                    />
                ) : (
                    <path
                        ref={wire}
                        d={ends[used]}
                        fill="none"
                        stroke={broken ? 'var(--color-cell-warn)' : 'var(--color-cell-ok)'}
                        strokeWidth="2"
                        strokeDasharray={broken ? '4 5' : undefined}
                        vectorEffect="non-scaling-stroke"
                    />
                )}
            </svg>
            <ul className="grid min-w-0 grid-rows-[1fr_1fr] gap-2">
                {boxes.map((box, index) => (
                    <li
                        key={index}
                        className={cn(
                            'flex min-w-0 flex-col justify-center gap-1 rounded-md border px-3 py-2.5 transition-colors duration-200',
                            box.look === 'going'
                                ? 'border-dashed border-danger-line bg-danger-muted'
                                : box.look === 'new'
                                  ? 'border-dashed border-line-strong'
                                  : used === index
                                    ? 'border-success-line bg-success-muted'
                                    : 'border-line bg-subtle',
                        )}
                    >
                        <span className="flex min-h-[22px] flex-wrap items-center gap-x-2 gap-y-1">
                            <Icon name="database" size={14} className="shrink-0 text-fg-2" />
                            <span className="min-w-0 flex-[1_1_6rem] text-[12.5px] leading-4 font-medium text-fg">
                                {box.title}
                            </span>
                            {used === index && (
                                <span ref={tag} className="relative z-[1] inline-flex sm:ml-auto">
                                    <StatusChip tone="ok">
                                        <span className="max-[359px]:hidden">the site uses this</span>
                                        <span className="min-[360px]:hidden">in use</span>
                                    </StatusChip>
                                </span>
                            )}
                            {box.tag && <span className="inline-flex sm:ml-auto">{box.tag}</span>}
                        </span>
                        {box.name && (
                            <span className="font-mono text-[11px] [overflow-wrap:anywhere] text-fg-2">
                                <Broken name={box.name} />
                                {carriesTime(box.name) && <span className="text-fg-muted"> (UTC)</span>}
                            </span>
                        )}
                        {box.facts && (
                            <span className="num flex flex-wrap gap-x-3 font-mono text-[11px] text-fg-muted">
                                {box.facts}
                            </span>
                        )}
                    </li>
                ))}
            </ul>
        </div>
    );
}
