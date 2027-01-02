import type { ReactNode } from 'react';

import { ChevronRight } from '@/components/icons';
import { cn } from '@/lib/cn';

/** A line that opens more below it, with the chevron of the panel in place of the mark of the browser. In `<details className="group/plain">`. */
export function PlainSummary({ className, children }: { className?: string; children: ReactNode }) {
    return (
        <summary
            className={cn(
                'flex min-h-7 cursor-pointer list-none items-center gap-1.5 rounded-md hover:text-fg pointer-coarse:min-h-11 [&::-webkit-details-marker]:hidden',
                className,
            )}
        >
            <ChevronRight
                size={14}
                aria-hidden="true"
                className="ui-chevron shrink-0 text-fg-subtle group-open/plain:rotate-90"
            />
            <span className="min-w-0">{children}</span>
        </summary>
    );
}
