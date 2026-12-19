import { useEffect, useState, type CSSProperties, type ReactNode } from 'react';

import { cn } from '@/lib/cn';
import { keyboardInput } from '@/lib/motion';

/*
 * Tooltip timing, shared by every tooltip in the panel: the first one
 * waits a moment (the stylesheet's --tip-delay) and fades in; while one is
 * open, or for a short while after it closes, the next opens at once with
 * no motion. A tooltip shown by keyboard focus is instant too.
 */
let openTips = 0;
let closedAt = -Infinity;
const WARM_MS = 400;

function warm(): boolean {
    return openTips > 0 || performance.now() - closedAt < WARM_MS || keyboardInput();
}

interface TooltipProps {
    children: ReactNode;
    className?: string;
    style?: CSSProperties;
    /** The side that points at the target, where it grows from. */
    origin?: 'bottom' | 'left';
    /** How long the first tooltip waits, in ms. */
    delay?: number;
}

/** A visual tooltip shell (aria-hidden: its target carries the accessible name). Mount it while it shows. */
export function Tooltip({ children, className, style, origin = 'bottom', delay = 250 }: TooltipProps) {
    const [instant] = useState(warm);
    useEffect(() => {
        openTips += 1;
        return () => {
            openTips -= 1;
            closedAt = performance.now();
        };
    }, []);
    return (
        <div
            aria-hidden="true"
            data-instant={instant ? '' : undefined}
            className={cn('ui-tip-in', className)}
            style={
                {
                    '--tip-origin': origin === 'left' ? 'left center' : 'bottom center',
                    '--tip-delay': `${delay}ms`,
                    ...style,
                } as CSSProperties
            }
        >
            {children}
        </div>
    );
}
