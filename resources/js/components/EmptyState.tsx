import type { ReactNode } from 'react';

import { cn } from '@/lib/cn';
import { Icon, type IconSource } from './Icon';

interface EmptyStateProps {
    /** A line icon above the title, as Primer's Blankslate visual. */
    icon: IconSource;
    title: string;
    children: ReactNode;
    action?: ReactNode;
    /** Kept for older call sites; the look is neutral now. */
    backdrop?: string;
    /** Heading level, so the empty state fits the page outline. */
    level?: 'h1' | 'h2' | 'h3';
    className?: string;
    /** No border, for an empty state inside a box that already has one. */
    bare?: boolean;
}

/**
 * Primer's Blankslate: an icon, a title, one line of context and one clear
 * next step.
 */
export function EmptyState({ icon, title, children, action, level = 'h2', className, bare = false }: EmptyStateProps) {
    const Heading = level;

    return (
        <section
            className={cn(
                'flex flex-col items-center gap-3 px-6 py-10 text-center',
                !bare && 'rounded-md border border-line bg-canvas',
                className,
            )}
        >
            <Icon name={icon} size={24} className="text-fg-muted" />
            <div className="flex max-w-md flex-col gap-1">
                <Heading className="text-lg leading-snug font-semibold text-balance text-fg">{title}</Heading>
                <div className="text-sm leading-relaxed text-pretty text-fg-muted">{children}</div>
            </div>
            {action && <div className="flex flex-wrap justify-center gap-2 pt-1">{action}</div>}
        </section>
    );
}
