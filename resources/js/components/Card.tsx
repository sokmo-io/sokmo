import type { ComponentPropsWithoutRef, ElementType, ReactNode } from 'react';

import { cn } from '@/lib/cn';

import { Icon, type IconSource } from './Icon';

/*
 * A section of a page: a graphite panel with one hairline and 8px corners
 * (direction E). Its heading row is compact (13px title, muted sub-line);
 * rows inside take a hover fill and are split by inset hairlines.
 *
 * Tinted tones are callouts (a failed setup, a likely cause): a soft wash
 * of the status colour with a thin tinted outline.
 */

export type CardTone = 'default' | 'subtle' | 'success' | 'attention' | 'danger' | 'done' | 'accent';

const tones: Record<CardTone, string> = {
    default: 'plane',
    subtle: 'rounded-lg border border-line bg-subtle',
    success: 'rounded-lg border border-success-line bg-success-muted',
    attention: 'rounded-lg border border-attention-line bg-attention-muted',
    danger: 'rounded-lg border border-danger-line bg-danger-muted',
    done: 'rounded-lg border border-line bg-subtle',
    accent: 'rounded-lg border border-accent-line bg-accent-muted',
};

type CardElement = 'div' | 'section' | 'article' | 'aside' | 'li' | 'header' | 'figure' | 'form' | 'ul' | 'ol';

type CardProps<T extends CardElement> = {
    as?: T;
    tone?: CardTone;
    /** A dashed outline, for something not there yet. */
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
            className={cn(
                'min-w-0 text-fg',
                tones[tone],
                dashed && 'rounded-lg border border-dashed border-line-strong bg-transparent',
                className,
            )}
            {...(rest as Record<string, unknown>)}
        >
            {children}
        </Component>
    );
}

/** A section's heading row: a 13px title, a muted sub-line beside it, quiet actions on the right. */
export function CardHeader({
    title,
    id,
    icon,
    level = 'h2',
    description,
    actions,
    className,
    children,
}: {
    title?: ReactNode;
    id?: string;
    /** A 16 px line icon before the title, in readable ink. */
    icon?: IconSource;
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
                'card-header flex min-h-11 flex-wrap items-center gap-x-2.5 gap-y-1 px-4 pt-3 pb-2',
                className,
            )}
        >
            {title !== undefined && (
                <div className="flex min-w-0 flex-[1_1_auto] flex-wrap items-baseline gap-x-2.5 gap-y-0.5">
                    <Heading id={id} className="flex items-center gap-2 text-title text-fg">
                        {icon && <Icon name={icon} size={16} className="text-fg-2" />}
                        {title}
                    </Heading>
                    {description && <p className="min-w-0 text-[12px] leading-4 text-fg-muted">{description}</p>}
                </div>
            )}
            {children}
            {actions && (
                <div className="ml-auto flex flex-wrap items-center justify-end gap-2 text-[12px]">{actions}</div>
            )}
        </div>
    );
}
