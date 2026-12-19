import type { ComponentPropsWithoutRef, ElementType, ReactNode } from 'react';

import { cn } from '@/lib/cn';

/*
 * The panel's box, as Primer's Box/BorderBox: a 1px border, 6px corners and
 * no shadow. Tinted tones are for callouts only (a failed setup, a warning).
 */

export type CardTone = 'default' | 'subtle' | 'success' | 'attention' | 'danger' | 'done' | 'accent';

const tones: Record<CardTone, string> = {
    default: 'border-line bg-canvas',
    subtle: 'border-line bg-subtle',
    success: 'border-success-line bg-success-muted',
    attention: 'border-attention-line bg-attention-muted',
    danger: 'border-danger-line bg-danger-muted',
    done: 'border-done-line bg-done-muted',
    accent: 'border-accent-line bg-accent-muted',
};

type CardElement = 'div' | 'section' | 'article' | 'aside' | 'li' | 'header' | 'figure' | 'form' | 'ul' | 'ol';

type CardProps<T extends CardElement> = {
    as?: T;
    tone?: CardTone;
    /** A dashed border, for something not there yet. */
    dashed?: boolean;
    children?: ReactNode;
} & Omit<ComponentPropsWithoutRef<T>, 'children'>;

export function Card<T extends CardElement = 'div'>({
    as,
    tone = 'default',
    dashed = false,
    className,
    children,
    ...rest
}: CardProps<T>) {
    const Component: ElementType = as ?? 'div';
    return (
        <Component
            className={cn('min-w-0 rounded-md border text-fg', tones[tone], dashed && 'border-dashed', className)}
            {...(rest as Record<string, unknown>)}
        >
            {children}
        </Component>
    );
}

/** A box's header row, as on GitHub: subtle fill, a rule under it, title on the left, actions on the right. */
export function CardHeader({
    title,
    id,
    level = 'h2',
    description,
    actions,
    className,
    children,
}: {
    title?: ReactNode;
    id?: string;
    level?: 'h2' | 'h3';
    description?: ReactNode;
    actions?: ReactNode;
    className?: string;
    children?: ReactNode;
}) {
    const Heading = level;
    return (
        <div
            className={cn(
                'flex min-h-12 flex-wrap items-center gap-x-3 gap-y-2 rounded-t-md border-b border-line bg-subtle px-4 py-2.5',
                className,
            )}
        >
            {title !== undefined && (
                <div className="flex min-w-0 flex-[1_1_auto] flex-col gap-0.5">
                    <Heading id={id} className="text-sm leading-tight font-semibold text-fg">
                        {title}
                    </Heading>
                    {description && <p className="text-xs text-fg-muted">{description}</p>}
                </div>
            )}
            {children}
            {actions && <div className="ml-auto flex flex-wrap items-center gap-2">{actions}</div>}
        </div>
    );
}
