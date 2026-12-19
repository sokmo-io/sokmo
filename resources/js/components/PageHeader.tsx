import { Link } from '@inertiajs/react';
import { ChevronRight } from 'lucide-react';
import type { ReactNode } from 'react';

import { cn } from '@/lib/cn';

import { Icon, type IconSource } from './Icon';

export interface Crumb {
    label: string;
    href?: string;
}

interface PageHeaderProps {
    title: ReactNode;
    /** A line icon shown before the title on wider screens. */
    icon?: IconSource;
    crumbs?: Crumb[];
    description?: ReactNode;
    actions?: ReactNode;
    /** Something next to the title, such as a state label. */
    badge?: ReactNode;
    /** Classes for the actions' row, e.g. `max-sm:w-full` to let them fill a phone's width. */
    actionsClassName?: string;
    className?: string;
}

/**
 * The top of every page, as on GitHub: breadcrumbs, then the title with the
 * page's actions on the same line (they drop below it when there is no
 * room), then one line of description. A rule closes it off.
 */
export function PageHeader({
    title,
    icon,
    crumbs,
    description,
    actions,
    badge,
    actionsClassName,
    className,
}: PageHeaderProps) {
    const long = typeof title === 'string' && title.length > 32;
    return (
        <header className={cn('flex flex-col gap-2 border-b border-line-muted pb-5', className)}>
            {crumbs && crumbs.length > 0 && (
                <nav aria-label="Breadcrumb">
                    <ol className="flex flex-wrap items-center gap-x-1 gap-y-0.5 text-[13px] text-fg-muted">
                        {crumbs.map((crumb, index) => (
                            <li
                                key={`${crumb.label}-${index}`}
                                className="flex min-w-0 items-center gap-1 [overflow-wrap:anywhere]"
                            >
                                {index > 0 && (
                                    <ChevronRight size={14} aria-hidden="true" className="shrink-0 text-fg-subtle" />
                                )}
                                {crumb.href ? (
                                    <Link
                                        href={crumb.href}
                                        className="-mx-1 rounded-sm px-1 py-0.5 hover:text-accent-fg hover:underline hover:underline-offset-2"
                                    >
                                        {crumb.label}
                                    </Link>
                                ) : (
                                    <span aria-current="page" className="font-medium text-fg">
                                        {crumb.label}
                                    </span>
                                )}
                            </li>
                        ))}
                    </ol>
                </nav>
            )}
            <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-3">
                <div className="flex min-w-0 flex-[1_1_auto] flex-wrap items-center gap-x-2.5 gap-y-1.5">
                    {icon && <Icon name={icon} size={20} className="hidden text-fg-muted sm:block" />}
                    <h1
                        className={cn(
                            'min-w-0 font-semibold tracking-[-0.015em] text-balance text-fg [overflow-wrap:anywhere]',
                            long ? 'text-lg leading-snug sm:text-xl' : 'text-xl leading-tight sm:text-2xl',
                        )}
                    >
                        {title}
                    </h1>
                    {badge}
                </div>
                {actions && <div className={cn('flex flex-wrap items-center gap-2', actionsClassName)}>{actions}</div>}
            </div>
            {description && (
                <div className="max-w-3xl text-sm leading-relaxed text-pretty text-fg-muted">{description}</div>
            )}
        </header>
    );
}

/** A section heading, 16px semibold, with an optional line icon and something on the right. */
export function SectionTitle({
    id,
    icon,
    children,
    aside,
    level = 'h2',
    className,
}: {
    id?: string;
    icon?: IconSource;
    children: ReactNode;
    aside?: ReactNode;
    level?: 'h2' | 'h3';
    className?: string;
}) {
    const Heading = level;
    return (
        <div className={cn('flex min-h-8 flex-wrap items-center gap-x-2 gap-y-1', className)}>
            {icon && <Icon name={icon} size={16} className="text-fg-muted" />}
            <Heading id={id} className="text-base leading-tight font-semibold text-fg">
                {children}
            </Heading>
            {aside && <div className="ml-auto text-[13px] text-fg-muted">{aside}</div>}
        </div>
    );
}
