import { Link } from '@inertiajs/react';
import { useEffect, useRef } from 'react';

import { PartCount } from '@/components/PartCount';
import { cn } from '@/lib/cn';
import type { ServerPart } from '@/lib/serverParts';
import type { ServerTab } from '@/types/pages';

/** The parts of a server's page, up to the width where they are a menu beside it (see PlaceMenu). */
export function ServerTabs({ tab, parts }: { tab: ServerTab; parts: ServerPart[] }) {
    const row = useRef<HTMLElement>(null);
    // On a phone the row scrolls sideways: keep the open tab in view, also when the page opens on it.
    useEffect(() => {
        const open = row.current?.querySelector<HTMLElement>('[aria-current="page"]');
        if (!open || !row.current) return;
        const { left, right } = open.getBoundingClientRect();
        const box = row.current.getBoundingClientRect();
        if (left < box.left || right > box.right) {
            row.current.scrollTo({
                left: row.current.scrollLeft + (left - box.left) - (box.width - (right - left)) / 2,
                behavior: window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth',
            });
        }
    }, [tab]);
    return (
        <nav
            ref={row}
            aria-label="Parts of this server"
            className="-mx-3.5 flex gap-1 overflow-x-auto border-b border-line px-3.5 [scrollbar-width:none] lg:hidden sm:mx-0 sm:gap-5 sm:px-0"
        >
            {parts.map((part) => (
                <Link
                    key={part.tab}
                    href={part.href}
                    preserveScroll
                    prefetch
                    aria-current={part.tab === tab ? 'page' : undefined}
                    className={cn(
                        'tap-compact focus-inset relative -mb-px flex h-[46px] min-w-11! shrink-0 items-center justify-center gap-1.5 border-b-2 px-1 text-[12.5px] whitespace-nowrap transition-colors duration-[120ms]',
                        part.tab === tab
                            ? 'border-accent-fg font-medium text-fg'
                            : 'border-transparent text-fg-muted hover:text-fg',
                    )}
                >
                    <span className="trim-text">{part.label}</span>
                    {part.count && <PartCount count={part.count} />}
                </Link>
            ))}
        </nav>
    );
}
