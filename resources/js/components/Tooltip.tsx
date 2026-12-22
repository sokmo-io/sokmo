import { useEffect, useState, type CSSProperties, type ReactNode, type Ref } from 'react';

import { cn } from '@/lib/cn';
import { keyboardInput } from '@/lib/motion';

let openTips = 0;
let closedAt = -Infinity;
const WARM_MS = 400;

interface TooltipProps {
    children: ReactNode;
    className?: string;
    style?: CSSProperties;
    /** The side that points at the target, where it grows from. */
    origin?: 'bottom' | 'left';
    /** How long the first tooltip waits, in ms. */
    delay?: number;
    id?: string;
    focus?: boolean;
    ref?: Ref<HTMLDivElement>;
}

/** Without an id the shell is visual only, as on the sidebar and charts. */
export function Tooltip({
    children,
    className,
    style,
    origin = 'bottom',
    delay = 500,
    id,
    focus = keyboardInput(),
    ref,
}: TooltipProps) {
    const [warm] = useState(() => openTips > 0 || performance.now() - closedAt < WARM_MS);
    const [elapsed, setElapsed] = useState(false);
    const instant = focus || warm;
    const visible = instant || !delay || elapsed;

    // A pointer passing through before the delay expires shouldn't warm the next tip.
    useEffect(() => {
        if (!visible) {
            const timer = window.setTimeout(() => setElapsed(true), delay);
            return () => window.clearTimeout(timer);
        }
        openTips += 1;
        return () => {
            openTips -= 1;
            closedAt = performance.now();
        };
    }, [delay, visible]);

    if (!visible) return null;
    return (
        <div
            ref={ref}
            id={id}
            role={id ? 'tooltip' : undefined}
            aria-hidden={id ? undefined : true}
            data-instant={instant ? '' : undefined}
            className={cn('ui-tip-in', className)}
            style={
                {
                    '--tip-origin': origin === 'left' ? 'left center' : 'bottom center',
                    ...style,
                } as CSSProperties
            }
        >
            {children}
        </div>
    );
}
