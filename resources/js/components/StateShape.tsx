import { cn } from '@/lib/cn';
import type { OverviewSiteState } from '@/types/pages';

const colour: Record<OverviewSiteState, string> = {
    down: 'text-cell-bad',
    slow: 'text-cell-warn',
    deploying: 'text-cell-info',
    unchecked: 'text-fg-subtle',
    waiting: 'text-fg-subtle',
    up: 'text-cell-ok',
};

/** A state as a shape, so that colour is never the only sign: the same shapes as in a grid of sites. */
export function StateShape({ state, className }: { state: OverviewSiteState; className?: string }) {
    return (
        <svg
            viewBox="0 0 10 10"
            width={10}
            height={10}
            aria-hidden="true"
            focusable="false"
            data-mark={state}
            className={cn('shrink-0', colour[state], className)}
        >
            {state === 'down' && <path d="M5 0 10 5 5 10 0 5Z" fill="currentColor" />}
            {state === 'slow' && <rect y="3" width="10" height="4" rx="1" fill="currentColor" />}
            {state === 'deploying' && (
                <>
                    <circle cx="5" cy="5" r="4.25" fill="none" stroke="currentColor" strokeWidth="1.5" />
                    <path d="M.75 5a4.25 4.25 0 0 1 8.5 0Z" fill="currentColor" />
                </>
            )}
            {(state === 'waiting' || state === 'unchecked') && (
                <rect
                    x="1.1"
                    y="1.1"
                    width="7.8"
                    height="7.8"
                    rx="1.5"
                    fill="none"
                    stroke="currentColor"
                    strokeWidth="1.2"
                />
            )}
            {state === 'up' && <rect x=".5" y=".5" width="9" height="9" rx="2" fill="currentColor" />}
        </svg>
    );
}
