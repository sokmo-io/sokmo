import { ActionBar } from '@/components/ActionBar';
import { Link } from '@inertiajs/react';
import { createContext, useContext, type ReactNode } from 'react';
import { createPortal } from 'react-dom';

import { cn } from '@/lib/cn';
import type { TrailStop } from '@/lib/trail';

import { CrumbSwitcher, type Switcher } from './CrumbSwitcher';
import { Icon, type IconSource } from './Icon';
import { useTopbarSlot, MobileBackSlot, MobileNameSlot } from './TopbarSlot';

/** The page that led here, with its filters and scroll position. */
export const CameFrom = createContext<TrailStop | null>(null);

/** The site, deploy or form that sent you to a page of the main menu, so you can finish there. */
export const ReturnLink = createContext<{ href: string; label: string; scroll: number } | null>(null);

export interface Crumb {
    label: string;
    content?: ReactNode;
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
    /** The ⋯ menu. On smaller screens it stands at the end of the title's row, else before the actions. */
    menu?: ReactNode;
    /**
     * The page inside a place whose menu stands beside it on wide screens (PlaceMenu). There this is the
     * title, and the name, state, switcher and Back are in that menu.
     */
    part?: string;
    /** The PartPicker of a place. On smaller screens it is one bar with the menu, and holds the state. */
    pages?: ReactNode;
    /** A page below a part of a place, such as one deploy of a site. Back goes to that part, not out of the place. */
    within?: boolean;
    /** In a place this stands in the top bar instead of the breadcrumb, whose names the menu has. */
    address?: ReactNode;
    /** Something next to the title, such as a state label. */
    badge?: ReactNode;
    /** Classes for the actions' row, e.g. `max-sm:w-full` to let them fill a phone's width. */
    actionsClassName?: string;
    className?: string;
}

/** In the bar of a phone the buttons of the menu are parts of the bar, as tall as it is. */
const barMenu =
    '[&>a]:h-auto! [&>a]:w-12! [&>a]:rounded-none! [&>a]:border-y-0! [&>a]:border-r-0! [&>a]:border-l-line! [&>a]:bg-transparent! [&>a]:text-accent-fg! [&>span>button]:h-auto! [&>span>button]:w-12! [&>span>button]:rounded-l-none! [&>span>button]:border-0! [&>span>button]:bg-transparent!';

interface BackTo {
    href: string;
    label: string;
    scroll?: number;
}

/** The page above. When somebody came from it, with its filters: the menu of the place leads to other pages. */
const oneUp = (back: BackTo | null, above: BackTo | null) =>
    back?.href.split(/[?#]/)[0] === above?.href ? back : above;

/** An arrow at the start of the top bar. `named` says where it goes, when the breadcrumb beside it does not. */
function BackButton({ to, mobile, named }: { to: BackTo; mobile?: boolean; named?: boolean }) {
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
                          'ui-press inline-flex h-8 min-w-8 shrink-0 items-center justify-center gap-[7px] text-[12.5px] font-medium hover:bg-control-hover',
                          named && 'xl:max-w-40 xl:pr-3 xl:pl-2.5',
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
                    {named && <span className="trim-text truncate py-1 max-xl:hidden">{label}</span>}
                </>
            )}
        </Link>
    );
}

function Crumbs({ crumbs, plain }: { crumbs: Crumb[]; plain: boolean }) {
    return (
        <nav aria-label="Breadcrumb" className="flex min-w-0 items-center gap-2">
            <ol className="flex min-w-0 items-center gap-x-2 text-[13px] text-fg-muted">
                {crumbs.map((crumb, index) => (
                    <li
                        key={`${crumb.label}-${index}`}
                        // Finger-sized links leave no room for the whole path here: ← goes to the parent.
                        className={cn(
                            'flex min-w-0 items-center gap-1 [overflow-wrap:anywhere] pointer-coarse:has-[a]:min-w-11 max-xl:pointer-coarse:not-last:hidden',
                            // The whole name stands in the menu beside it, so the name gives way first.
                            plain && 'not-last:max-w-40 not-last:shrink-0',
                        )}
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
                                className="trim-text -mx-1 content-center truncate rounded-sm px-1 py-1 hover:text-fg hover:underline hover:decoration-line-strong hover:underline-offset-4"
                            >
                                {crumb.label}
                            </Link>
                        ) : (
                            <span
                                title={crumb.label}
                                aria-current={index === crumbs.length - 1 ? 'page' : undefined}
                                className="trim-text truncate py-1 aria-[current=page]:font-medium aria-[current=page]:text-fg"
                            >
                                {crumb.content ?? crumb.label}
                            </span>
                        )}
                        {crumb.switcher && !plain && <CrumbSwitcher {...crumb.switcher} />}
                    </li>
                ))}
            </ol>
        </nav>
    );
}

/**
 * The top of every page, as direction E: a 21px title with its state beside
 * it and the page's actions on the right (they drop below on a phone), then
 * one muted line. A page below another one has a Back button and a breadcrumb,
 * both in the top bar, so they take no room here and stay in reach. On smaller
 * screens there is no breadcrumb.
 * `icon` is accepted for older call sites and not drawn: the title says it.
 */
export function PageHeader({
    title,
    truncateTitle,
    crumbs: ownCrumbs,
    backLink: ownBackLink,
    description,
    actions,
    menu,
    badge,
    part,
    pages,
    within,
    address,
    actionsClassName,
    className,
}: PageHeaderProps) {
    const slot = useTopbarSlot();
    const mobileSlot = useContext(MobileBackSlot);
    const nameSlot = useContext(MobileNameSlot);
    const from = useContext(ReturnLink);
    const crumbs: Crumb[] | undefined =
        ownCrumbs ?? (from && typeof title === 'string' ? [from, { label: title }] : undefined);
    const cameFrom = useContext(CameFrom);
    const parent = crumbs?.slice(0, -1).findLast((crumb) => crumb.href);
    const above = parent?.href ? { href: parent.href, label: parent.label } : null;
    const back = crumbs ? (ownBackLink ?? (ownCrumbs ? cameFrom : from) ?? above) : null;
    const up = within ? oneUp(back, above) : back;
    const switcher = crumbs?.at(-1)?.switcher;
    const compact = typeof title === 'string' && !badge;
    const long = typeof title === 'string' && title.length > 32;
    const inPlace = part !== undefined;
    // On a phone the state then has a line of its own, so the buttons stay beside every name.
    const buttons = Boolean(menu) || inPlace;
    const hasCrumbs = crumbs !== undefined && crumbs.length > 0;
    const path = hasCrumbs && (
        <div className="flex min-w-0 items-center gap-3 max-lg:hidden">
            {up && !inPlace && <BackButton to={up} named={!within && up.label !== above?.label} />}
            {address ?? <Crumbs crumbs={crumbs} plain={inPlace} />}
        </div>
    );
    return (
        <header
            className={cn(
                'flex flex-col gap-2 pb-1',
                // On a phone its choice of pages is a card, as far from the next card as any other.
                Boolean(pages) && 'max-lg:pb-0',
                compact && !description && !actions && !menu && !pages && 'max-lg:sr-only',
                className,
            )}
        >
            {slot ? createPortal(path, slot) : path}
            {back && mobileSlot && createPortal(<BackButton mobile to={back} />, mobileSlot)}
            {pages &&
                switcher &&
                nameSlot &&
                createPortal(
                    <CrumbSwitcher
                        {...switcher}
                        className="-ml-2 grid size-11 shrink-0 place-items-center rounded-md text-fg-2 active:bg-hover"
                    />,
                    nameSlot,
                )}
            <div
                className={cn(
                    'flex flex-wrap items-end justify-between gap-x-4 gap-y-3',
                    // Not every page of a place has a line under its title: the buttons keep their spot.
                    (inPlace || within) && 'lg:flex-nowrap lg:items-start',
                    // Only the line under the title is seen there, so it stands level with the buttons.
                    compact && 'max-lg:items-center',
                )}
            >
                <div className="flex min-w-0 flex-[1_1_auto] flex-col gap-[5px]">
                    <div
                        className={cn(
                            'flex min-w-0 items-center gap-x-2.5 gap-y-1.5',
                            truncateTitle ? 'max-sm:flex-wrap' : 'flex-wrap',
                            (compact || Boolean(pages)) && 'max-lg:sr-only',
                        )}
                    >
                        <h1
                            className={cn(
                                buttons && !inPlace && 'max-sm:flex-1',
                                // Without the menu beside it, the top bar has the name already.
                                inPlace && 'max-lg:sr-only',
                                'min-w-0 font-semibold tracking-[-0.02em] text-balance text-fg [overflow-wrap:anywhere]',
                                long
                                    ? 'text-[17px] leading-6 sm:text-[19px]'
                                    : 'text-[19px] leading-tight sm:text-display',
                            )}
                        >
                            {inPlace ? (
                                <>
                                    <span className="lg:hidden">{title}</span>
                                    <span className="max-lg:hidden">{part}</span>
                                </>
                            ) : (
                                title
                            )}
                        </h1>
                        {buttons && badge ? (
                            <span
                                className={cn(
                                    inPlace
                                        ? 'flex min-w-0 flex-1 lg:hidden'
                                        : 'max-sm:order-last max-sm:flex max-sm:basis-full sm:contents',
                                )}
                            >
                                {badge}
                            </span>
                        ) : (
                            badge
                        )}
                        {!pages && (switcher || menu) && (
                            <span className="ml-auto flex shrink-0 items-center gap-2 lg:hidden">
                                {switcher && <CrumbSwitcher {...switcher} />}
                                {menu}
                            </span>
                        )}
                    </div>
                    {pages && (
                        <div
                            role="group"
                            aria-label="Pages and actions"
                            className="flex items-stretch card-face divide-x divide-line sm:max-w-md lg:hidden"
                        >
                            {pages}
                            {menu && <span className={cn('flex shrink-0 divide-x divide-line', barMenu)}>{menu}</span>}
                        </div>
                    )}
                    {description && (
                        <div
                            className={cn(
                                'max-w-[80ch] text-[12.5px] leading-relaxed text-pretty text-fg-muted',
                                inPlace && 'lg:max-w-none',
                            )}
                        >
                            {description}
                        </div>
                    )}
                </div>
                {(actions || menu) && (
                    <ActionBar
                        className={cn(
                            'sm:ml-auto sm:w-auto',
                            !inPlace && 'page-actions',
                            (inPlace || within) && 'lg:shrink-0',
                            !actions && 'max-lg:hidden',
                            actionsClassName,
                        )}
                    >
                        {menu && <span className="contents max-lg:hidden">{menu}</span>}
                        {actions}
                    </ActionBar>
                )}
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
