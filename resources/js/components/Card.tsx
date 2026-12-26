import type { ComponentPropsWithoutRef, ComponentPropsWithRef, ElementType, ReactNode } from 'react';

import { cn } from '@/lib/cn';

import { Icon, type IconSource } from './Icon';
import { ChevronRight } from './icons';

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

/**
 * The head of a card whose title is an answer in a sentence ("The checks stopped"): 14 px, with or without a
 * tile. A card that only has a name takes CardHeader.
 */
export function AnswerHead({
    id,
    title,
    level = 'h2',
    role,
    tile,
    children,
    aside,
    className,
}: {
    id?: string;
    title: ReactNode;
    level?: 'h2' | 'h3';
    /** `status` when the sentence changes while the page is open. */
    role?: 'status';
    /** An IconTile, or another mark before the sentence. */
    tile?: ReactNode;
    /** What stands under the sentence. */
    children?: ReactNode;
    /** At the right: a few quiet words, or the action. */
    aside?: ReactNode;
    className?: string;
}) {
    const Heading = level;
    return (
        <div className={cn('flex min-w-0 flex-wrap items-center gap-x-3 gap-y-2', className)}>
            {tile}
            <div className="flex min-w-0 flex-1 basis-40 flex-col gap-0.5">
                <Heading id={id} role={role} className="text-answer text-pretty text-fg [overflow-wrap:anywhere]">
                    {title}
                </Heading>
                {children}
            </div>
            {aside}
        </div>
    );
}

/** What stands under a CardHeader. The head makes the 12 px above it; tables and lists with lines go without this. */
export function CardBody({ className, ...rest }: ComponentPropsWithRef<'div'>) {
    return <div className={cn('px-4 pb-4', className)} {...rest} />;
}

/** A section's heading row: a 13px title, a muted sub-line beside it, quiet actions on the right. */
export function CardHeader({
    title,
    id,
    icon,
    iconInk = 'text-fg-2',
    level = 'h2',
    description,
    under,
    toggle,
    beside = false,
    actions,
    className,
    children,
}: {
    title: ReactNode;
    id?: string;
    /** The line icon of the thing, the same as in the menu and on other pages. */
    icon: IconSource;
    /** The ink of the icon, when the card asks for something. */
    iconInk?: string;
    level?: 'h2' | 'h3';
    description?: ReactNode;
    /** A sentence on a line of its own, below the title. */
    under?: ReactNode;
    /** The title opens and closes the card, or opens a dialog. */
    toggle?: { open: boolean; onToggle: () => void; controls?: string; dialog?: boolean };
    /** The subtitle is a few words: it stays on the title's line on a phone too. Not with a link or a button there. */
    beside?: boolean;
    actions?: ReactNode;
    className?: string;
    children?: ReactNode;
}) {
    const Heading = level;
    const name = (
        <>
            <Icon name={icon} size={16} className={cn('shrink-0', iconInk)} />
            {title}
        </>
    );
    const below = under && (
        <p className="min-w-0 pl-6 text-[12.5px] leading-[18px] text-pretty text-fg-muted [overflow-wrap:anywhere]">
            {under}
        </p>
    );
    if (toggle) {
        return (
            <Heading className={cn(toggle.open && !toggle.dialog && 'border-b border-line', className)}>
                <button
                    type="button"
                    aria-expanded={toggle.dialog ? undefined : toggle.open}
                    aria-controls={toggle.dialog ? undefined : toggle.controls}
                    aria-haspopup={toggle.dialog ? 'dialog' : undefined}
                    onClick={toggle.onToggle}
                    className="focus-inset flex min-h-11 w-full items-center gap-3 rounded-lg px-4 py-3 text-left transition-colors duration-[120ms] hover:bg-hover"
                >
                    <span className="grid min-w-0 flex-1 gap-0.5">
                        <span
                            id={id}
                            className="flex min-w-0 items-center gap-2 text-title text-fg [overflow-wrap:anywhere]"
                        >
                            {name}
                        </span>
                        {under && (
                            <span className="min-w-0 pl-6 text-[12.5px] leading-[18px] font-normal text-fg-muted">
                                {under}
                            </span>
                        )}
                    </span>
                    <ChevronRight
                        size={16}
                        aria-hidden="true"
                        className={cn(
                            'ui-chevron shrink-0 text-fg-subtle',
                            toggle.open && !toggle.dialog && 'rotate-90',
                        )}
                    />
                </button>
            </Heading>
        );
    }
    const line = (
        <>
            <Heading
                id={id}
                className="flex min-w-0 scroll-mt-24 items-center gap-2 text-title text-fg [overflow-wrap:anywhere]"
            >
                {name}
            </Heading>
            {children}
            {/* Wide screens: the subtitle sits on the right as quiet meta, before any actions.
                Phones: actions stay on the title's line and the subtitle takes its own line below. */}
            {description && (
                <p
                    className={cn(
                        'min-w-0 text-[12px] leading-4 text-fg-muted sm:ml-auto sm:text-right',
                        // Beside a long title a sentence gives way first, down to a narrow column. A few words stay whole.
                        beside
                            ? 'max-sm:ml-auto sm:shrink-0'
                            : 'max-sm:order-last max-sm:basis-full sm:min-w-24 sm:shrink-[99999]',
                    )}
                >
                    {description}
                </p>
            )}
            {actions && (
                <div
                    className={cn(
                        'flex max-w-full shrink-0 flex-wrap items-center justify-end gap-2 text-[12px] [&>a]:inline-flex [&>a]:min-h-6 [&>a]:items-center [&>a]:leading-4',
                        // A link has 44 px for a finger. The head stays as low as one with only words.
                        'max-lg:[&>a:not(.ui-press,.tap-compact)]:-my-2.5 any-pointer-coarse:[&>a:not(.ui-press,.tap-compact)]:-my-2.5',
                        description ? 'max-sm:ml-auto' : 'ml-auto',
                    )}
                >
                    {actions}
                </div>
            )}
        </>
    );
    const row = 'flex flex-wrap items-center gap-x-3 gap-y-0.5 sm:flex-nowrap';
    return under ? (
        <div className={cn('card-header px-4 pt-3 pb-3', className)}>
            <div className={row}>{line}</div>
            {below}
        </div>
    ) : (
        <div className={cn('card-header min-h-11 px-4 pt-3 pb-2', row, className)}>{line}</div>
    );
}
