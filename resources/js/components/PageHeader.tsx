import { ActionBar } from '@/components/ActionBar';
import { Link } from '@inertiajs/react';
import { createContext, useContext, type ReactNode } from 'react';
import { createPortal } from 'react-dom';

import { cn } from '@/lib/cn';
import type { TrailStop } from '@/lib/trail';

import { CrumbSwitcher, type Switcher } from './CrumbSwitcher';
import { Icon, type IconSource } from './Icon';
import { useTopbarSlot, MobileBackSlot } from './TopbarSlot';

/** The page that led here, with its filters and scroll position. */
export const CameFrom = createContext<TrailStop | null>(null);

/** The site, deploy or form that sent you to a page of the main menu, so you can finish there. */
export const ReturnLink = createContext<{ href: string; label: string; scroll: number } | null>(null);

export interface Crumb {
    label: string;
    href?: string;
    /** A ▾ after the crumb that switches to a sibling (another site, another deploy). */
    switcher?: Switcher;
}

interface PageHeaderProps {
    title: ReactNode;
    truncateTitle?: boolean;
    /** A line icon shown before the title on wider screens. */
    icon?: IconSource;
    crumbs?: Crumb[];
    backLink?: { href: string; label: string; scroll?: number };
    description?: ReactNode;
    actions?: ReactNode;
    /** Something next to the title, such as a state label. */
    badge?: ReactNode;
    /** Classes for the actions' row, e.g. `max-sm:w-full` to let them fill a phone's width. */
    actionsClassName?: string;
    className?: string;
}

/** Says where it goes. On a phone it is an arrow in the top bar, beside the name of the page. */
function BackButton({ to, mobile }: { to: { href: string; label: string; scroll?: number }; mobile?: boolean }) {
    const { href, label, scroll } = to;
    const frame = 'rounded-md border border-line-strong bg-control text-fg';
    return (
        <Link
            href={href}
            onSuccess={
                scroll === undefined
                    ? undefined
                    : () => void window.requestAnimationFrame(() => window.scrollTo(0, scroll))
            }
            aria-label={`Back to ${label}`}
            title={`Back to ${label}`}
            className={
                mobile
                    ? 'group grid size-11 shrink-0 place-items-center'
                    : cn(
                          frame,
                          'ui-press mb-2 inline-flex h-8 max-w-[280px] items-center gap-[7px] self-start pr-3 pl-2.5 text-[12.5px] font-medium hover:bg-control-hover max-lg:hidden',
                      )
            }
        >
            {mobile ? (
                <span className={cn(frame, 'grid size-9 place-items-center group-active:bg-control-hover')}>
                    <Icon name="arrow-left" size={16} />
                </span>
            ) : (
                <>
                    <Icon name="arrow-left" size={16} />
                    <span className="trim-text truncate py-1">{label}</span>
                </>
            )}
        </Link>
    );
}

function Crumbs({ crumbs }: { crumbs: Crumb[] }) {
    return (
        <nav aria-label="Breadcrumb" className="flex min-w-0 items-center gap-2 max-lg:hidden">
            <ol className="flex min-w-0 items-center gap-x-2 text-[13px] text-fg-muted">
                {crumbs.map((crumb, index) => (
                    <li
                        key={`${crumb.label}-${index}`}
                        // Finger-sized links leave no room for the whole path here: ← goes to the parent.
                        className="flex min-w-0 items-center gap-1 [overflow-wrap:anywhere] pointer-coarse:has-[a]:min-w-11 max-xl:pointer-coarse:not-last:hidden"
                    >
                        {index > 0 && (
                            <span aria-hidden="true" className="mr-1 text-line-strong max-xl:pointer-coarse:hidden">
                                /
                            </span>
                        )}
                        {crumb.href ? (
                            <Link
                                href={crumb.href}
                                title={crumb.label}
                                className="-mx-1 content-center truncate rounded-sm px-1 py-1 hover:text-fg hover:underline hover:decoration-line-strong hover:underline-offset-4"
                            >
                                {crumb.label}
                            </Link>
                        ) : (
                            <span
                                title={crumb.label}
                                aria-current={index === crumbs.length - 1 ? 'page' : undefined}
                                className="truncate aria-[current=page]:font-medium aria-[current=page]:text-fg"
                            >
                                {crumb.label}
                            </span>
                        )}
                        {crumb.switcher && <CrumbSwitcher {...crumb.switcher} />}
                    </li>
                ))}
            </ol>
        </nav>
    );
}

/**
 * The top of every page, as direction E: a 21px title with its state beside
 * it and the page's actions on the right (they drop below on a phone), then
 * one muted line. A page below another one has a Back button over its title;
 * the breadcrumb goes up into the desktop top bar. On smaller screens there is
 * no breadcrumb, and the Back button goes into the top bar.
 * `icon` is accepted for older call sites and not drawn: the title says it.
 */
export function PageHeader({
    title,
    truncateTitle,
    crumbs: ownCrumbs,
    backLink: ownBackLink,
    description,
    actions,
    badge,
    actionsClassName,
    className,
}: PageHeaderProps) {
    const slot = useTopbarSlot();
    const mobileSlot = useContext(MobileBackSlot);
    const from = useContext(ReturnLink);
    const crumbs: Crumb[] | undefined =
        ownCrumbs ?? (from && typeof title === 'string' ? [from, { label: title }] : undefined);
    const cameFrom = useContext(CameFrom);
    const parent = crumbs?.slice(0, -1).findLast((crumb) => crumb.href);
    const above = parent?.href ? { href: parent.href, label: parent.label } : null;
    const back = crumbs ? (ownBackLink ?? (ownCrumbs ? cameFrom : from) ?? above) : null;
    const switcher = crumbs?.at(-1)?.switcher;
    const compact = typeof title === 'string' && !badge;
    const long = typeof title === 'string' && title.length > 32;
    const hasCrumbs = crumbs !== undefined && crumbs.length > 0;
    return (
        <header
            className={cn(
                'flex flex-col gap-2 pb-1',
                compact && !description && !actions && 'max-lg:sr-only',
                className,
            )}
        >
            {hasCrumbs && !slot && <Crumbs crumbs={crumbs} />}
            {hasCrumbs && slot && createPortal(<Crumbs crumbs={crumbs} />, slot)}
            {back && mobileSlot && createPortal(<BackButton mobile to={back} />, mobileSlot)}
            {back && <BackButton to={back} />}
            <div className="flex flex-wrap items-end justify-between gap-x-4 gap-y-3">
                <div className="flex min-w-0 flex-[1_1_auto] flex-col gap-[5px]">
                    <div
                        className={cn(
                            'flex min-w-0 items-center gap-x-2.5 gap-y-1.5',
                            truncateTitle ? 'max-sm:flex-wrap' : 'flex-wrap',
                            compact && 'max-lg:sr-only',
                        )}
                    >
                        <h1
                            className={cn(
                                'min-w-0 font-semibold tracking-[-0.02em] text-balance text-fg [overflow-wrap:anywhere]',
                                long
                                    ? 'text-[17px] leading-6 sm:text-[19px]'
                                    : 'text-[19px] leading-tight sm:text-display',
                            )}
                        >
                            {title}
                        </h1>
                        {badge}
                        {switcher && (
                            <span className="ml-auto shrink-0 lg:hidden">
                                <CrumbSwitcher {...switcher} />
                            </span>
                        )}
                    </div>
                    {description && (
                        <div className="max-w-[80ch] text-[12.5px] leading-relaxed text-pretty text-fg-muted">
                            {description}
                        </div>
                    )}
                </div>
                {actions && <ActionBar className={cn('page-actions sm:w-auto', actionsClassName)}>{actions}</ActionBar>}
            </div>
        </header>
    );
}

/** A section heading, 13px semibold, with something on the right. `icon` is accepted and not drawn. */
export function SectionTitle({
    id,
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
            <Heading id={id} className="text-title text-fg">
                {children}
            </Heading>
            {aside && <div className="ml-auto text-[12px] text-fg-muted">{aside}</div>}
        </div>
    );
}
