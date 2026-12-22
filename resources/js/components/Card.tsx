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
    beside = false,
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
    /** The subtitle is a few words: it stays on the title's line on a phone too. */
    beside?: boolean;
    actions?: ReactNode;
    className?: string;
    children?: ReactNode;
}) {
    const Heading = level;
    return (
        <div
            className={cn(
                // One line: title on the left; subtitle and actions on the right.
                'card-header flex min-h-11 flex-wrap items-center gap-x-3 gap-y-0.5 px-4 pt-3 pb-2 sm:flex-nowrap',
                className,
            )}
        >
            {title !== undefined && (
                <Heading
                    id={id}
                    className="flex min-w-0 items-center gap-2 text-title text-fg sm:shrink-0 sm:whitespace-nowrap"
                >
                    {icon && <Icon name={icon} size={16} className="shrink-0 text-fg-2" />}
                    {title}
                </Heading>
            )}
            {children}
            {/* Wide screens: the subtitle sits on the right as quiet meta, before any actions.
                Phones: actions stay on the title's line and the subtitle takes its own line below. */}
            {description && (
                <p
                    className={cn(
                        'min-w-0 text-[12px] leading-4 text-fg-muted sm:ml-auto sm:text-right',
                        beside ? 'max-sm:ml-auto' : 'max-sm:order-last max-sm:basis-full',
                    )}
                >
                    {description}
                </p>
            )}
            {actions && (
                <div
                    className={cn(
                        'flex max-w-full shrink-0 flex-wrap items-center justify-end gap-2 text-[12px] [&>a]:inline-flex [&>a]:min-h-6 [&>a]:items-center [&>a]:leading-4',
                        description ? 'max-sm:ml-auto' : 'ml-auto',
                    )}
                >
                    {actions}
                </div>
            )}
        </div>
    );
}
