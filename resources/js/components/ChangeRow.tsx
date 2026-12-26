import { tile } from '@/components/Tile';
import { Link } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { Icon } from '@/components/Icon';
import { ChevronRight } from '@/components/icons';
import { PartMark } from '@/components/icons/Chips';
import { cn } from '@/lib/cn';
import type { IconName } from '@/lib/status';

interface ChangeRowProps {
    icon: IconName;
    /** The logo of the program, instead of the icon. */
    logo?: string | null;
    title: string;
    under: ReactNode;
    /** The time in front, for a list that is read by time. Its titles are sentences and may take two lines. */
    when?: string;
    /** How it went, at the end. A phone has no room for it, so it belongs in `under` there. */
    result?: ReactNode;
    /** Just before the trouble. */
    near?: boolean;
    href?: string | null;
    /** What the row opens. */
    children?: ReactNode;
}

/** One change of a site or of a server. It leads to a page, opens, or does neither. */
export function ChangeRow({ icon, logo, title, under, when, result, near = false, href, children }: ChangeRowProps) {
    const timed = when !== undefined;
    const row = (
        <>
            <span
                aria-hidden="true"
                data-change="mark"
                className={cn(
                    tile.md,
                    'row-span-2 self-center border sm:row-span-1',
                    near
                        ? 'border-attention-line bg-attention-muted text-attention-fg'
                        : 'border-line bg-raised text-fg-2',
                )}
            >
                {logo ? <PartMark part={logo} size={18} /> : <Icon name={icon} size={16} />}
            </span>
            {timed && <span className="nums text-[12px] text-fg-muted sm:text-[12.5px] sm:text-fg-2">{when}</span>}
            <span className={cn('min-w-0', timed && 'col-start-2 sm:col-start-3')}>
                <span
                    className={cn(
                        'text-ui text-fg',
                        timed ? 'line-clamp-2 [overflow-wrap:anywhere]' : 'block truncate',
                        near && 'font-medium',
                    )}
                >
                    {title}
                </span>
                <span
                    className={cn(
                        'mt-0.5 text-[12px] text-fg-muted',
                        timed
                            ? 'line-clamp-2 leading-snug [overflow-wrap:anywhere]'
                            : 'flex min-w-0 items-center gap-x-1 leading-4',
                    )}
                >
                    {under}
                </span>
            </span>
            {result && <span className="text-[12px] max-sm:hidden">{result}</span>}
            {(href || children) && (
                <ChevronRight
                    size={14}
                    aria-hidden="true"
                    data-change="arrow"
                    className="ui-chevron col-start-3 row-span-2 row-start-1 shrink-0 self-center text-fg-subtle group-open/change:rotate-90 sm:col-start-4 sm:row-span-1"
                />
            )}
        </>
    );
    const grid = cn(
        'grid w-full grid-cols-[32px_minmax(0,1fr)_14px] items-center gap-x-3 px-4 py-2.5',
        timed ? 'sm:grid-cols-[32px_128px_minmax(0,1fr)_14px]' : 'sm:grid-cols-[32px_minmax(0,1fr)_auto_14px]',
    );
    const pressed = 'focus-inset transition-colors duration-[120ms] hover:bg-hover';
    if (href) {
        return (
            <Link href={href} className={cn(grid, pressed)}>
                {row}
            </Link>
        );
    }
    if (!children) return <div className={grid}>{row}</div>;
    return (
        <details className="group/change">
            <summary className={cn(grid, pressed, 'cursor-pointer list-none [&::-webkit-details-marker]:hidden')}>
                {row}
            </summary>
            {children}
        </details>
    );
}
