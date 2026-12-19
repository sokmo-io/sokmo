import type { ReactNode } from 'react';

import { cn } from '@/lib/cn';
import type { SceneName } from '@/lib/oyen';

import { Scene } from './Art';

interface EmptyStateProps {
    scene: SceneName;
    title: string;
    children: ReactNode;
    action?: ReactNode;
    /** Kept for older call sites; the look is neutral now. */
    backdrop?: string;
    /** Heading level, so the empty state fits the page outline. */
    level?: 'h1' | 'h2' | 'h3';
    className?: string;
    priority?: boolean;
    /** No border, for an empty state inside a box that already has one. */
    bare?: boolean;
}

/**
 * Primer's Blankslate with one small Oyen scene: a moment with nothing in it
 * yet, and one clear next step.
 */
export function EmptyState({
    scene,
    title,
    children,
    action,
    level = 'h2',
    className,
    priority = false,
    bare = false,
}: EmptyStateProps) {
    const Heading = level;

    return (
        <section
            className={cn(
                'flex flex-col items-center gap-3 px-6 py-10 text-center',
                !bare && 'rounded-md border border-line bg-canvas',
                className,
            )}
        >
            <Scene name={scene} alt="" priority={priority} className="h-24 w-auto sm:h-28" />
            <div className="flex max-w-md flex-col gap-1">
                <Heading className="text-lg leading-snug font-semibold text-balance text-fg">{title}</Heading>
                <div className="text-sm leading-relaxed text-pretty text-fg-muted">{children}</div>
            </div>
            {action && <div className="flex flex-wrap justify-center gap-2 pt-1">{action}</div>}
        </section>
    );
}
