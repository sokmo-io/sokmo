import type { ReactNode } from 'react';

import { cn } from '@/lib/cn';

/** The one large value of a card, and beside it in a few quiet words what it is. */
export function Figure({ value, name, className }: { value: ReactNode; name?: ReactNode; className?: string }) {
    return (
        <p className={cn('flex flex-wrap items-baseline gap-x-2 text-[12px] text-fg-muted', className)}>
            <span className="display text-[20px] leading-7 text-fg">{value}</span>
            {name}
        </p>
    );
}
