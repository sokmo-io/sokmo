import type { ReactNode } from 'react';

import { cn } from '@/lib/cn';
import type { GuideName } from '@/lib/guides';

import { Button, type ButtonProps } from './Button';
import { GuideLink } from './GuideLink';
import { EmptyArt, type ArtName } from './illustrations';

interface EmptyStateProps {
    art: ArtName;
    title: ReactNode;
    children: ReactNode;
    action?: ReactNode;
    /** How to begin. For somebody who may do it. */
    guide?: GuideName | false;
    level?: 'h1' | 'h2' | 'h3';
    /** Inside a card or another surface that already provides a border. */
    bare?: boolean;
}

export function EmptyStateAction(props: ButtonProps) {
    return (
        <Button
            {...props}
            variant="default"
            className="h-auto min-h-8! max-w-full pointer-coarse:min-h-9! [overflow-wrap:anywhere] whitespace-normal!"
        />
    );
}

export function EmptyState({ title, children, action, guide, art, level = 'h2', bare = false }: EmptyStateProps) {
    const Heading = level;

    return (
        <section
            className={cn(
                '@container',
                bare ? 'px-4 py-6' : 'rounded-lg border border-dashed border-line-strong/70 bg-panel/40 px-6 py-8',
            )}
        >
            <div
                className={cn(
                    'grid grid-cols-1 items-center gap-4',
                    action
                        ? 'sm:@min-[30rem]:grid-cols-[120px_minmax(0,1fr)_auto]'
                        : 'sm:@min-[19rem]:grid-cols-[120px_minmax(0,1fr)]',
                )}
            >
                <EmptyArt name={art} />
                <div className="flex min-w-0 max-w-[52ch] flex-col gap-1.5 [overflow-wrap:anywhere]">
                    <Heading className="text-[15px] leading-snug font-semibold tracking-[-0.01em] text-balance text-fg">
                        {title}
                    </Heading>
                    <div className="text-[12.5px] leading-relaxed text-pretty text-fg-muted">{children}</div>
                    {guide && <GuideLink to={guide} />}
                </div>
                {action && (
                    <div className="flex flex-wrap items-center justify-end gap-2 sm:max-w-48 sm:justify-self-end sm:@min-[48rem]:max-w-none">
                        {action}
                    </div>
                )}
            </div>
        </section>
    );
}
