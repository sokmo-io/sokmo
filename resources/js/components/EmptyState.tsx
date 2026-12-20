import { ActionBar } from '@/components/ActionBar';
import type { ReactNode } from 'react';

import { cn } from '@/lib/cn';

import type { IconSource } from './Icon';
import { EmptyArt, type ArtName } from './illustrations';

interface EmptyStateProps {
    /** Accepted for older call sites; the drawing is chosen with `art`. */
    icon?: IconSource;
    /** A line drawing above the words (no sites yet, a quiet diary…). */
    art?: ArtName;
    title: string;
    children: ReactNode;
    action?: ReactNode;
    /** Kept for older call sites. */
    backdrop?: string;
    /** Heading level, so the empty state fits the page outline. */
    level?: 'h1' | 'h2' | 'h3';
    className?: string;
    /** Less air and no panel, for an empty state inside a section that already has one. */
    bare?: boolean;
}

/**
 * Nothing here yet: an optional drawing, what this place will hold in one
 * sentence, and the one step that fills it. On its own it sits in a dashed
 * panel; `bare` drops the panel for use inside a card.
 */
export function EmptyState({ title, children, action, art, level = 'h2', className, bare = false }: EmptyStateProps) {
    const Heading = level;

    return (
        <section
            className={cn(
                'flex flex-col items-start gap-4 sm:flex-row sm:flex-wrap sm:items-center',
                bare ? 'px-4 py-6' : 'rounded-lg border border-dashed border-line-strong/70 bg-panel/40 px-6 pt-8 pb-9',
                className,
            )}
        >
            {art && <EmptyArt name={art} />}
            <div className="flex min-w-0 max-w-[52ch] sm:flex-[1_1_13rem] flex-col gap-1.5">
                <Heading className="text-[15px] leading-snug font-semibold tracking-[-0.01em] text-balance text-fg">
                    {title}
                </Heading>
                <div className="text-[12.5px] leading-relaxed text-pretty text-fg-muted">{children}</div>
            </div>
            {action && <ActionBar className="ml-auto sm:w-auto">{action}</ActionBar>}
        </section>
    );
}
