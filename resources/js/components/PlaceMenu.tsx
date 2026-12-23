import { Link, type InertiaLinkProps } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { ArrowLeft } from '@/components/icons';
import { cn } from '@/lib/cn';
import type { PartCount as Count } from '@/lib/placeParts';
import type { IconName, StatusLook } from '@/lib/status';

import type { Switcher } from './CrumbSwitcher';
import { Icon } from './Icon';
import { PartCount } from './PartCount';
import { PlaceCard } from './PlaceCard';

export interface PlaceItem {
    label: string;
    href: string;
    icon: IconName;
    /** `within` on a page below this one, such as a deploy below the deployments. */
    current: 'page' | 'within' | false;
    count?: Count;
    /** Stands under a line: what is set once, not looked at every day. */
    apart?: boolean;
    /** How the link opens it. Without this, it is asked for as soon as the pointer is on it. */
    visit?: Partial<InertiaLinkProps>;
}

interface PlaceMenuProps {
    /** What the place is, such as "This server". Names the column and its links for a screen reader. */
    kind: string;
    name: string;
    /** Its state in a few words. */
    look: StatusLook;
    /** What it looks like: a favicon, or the logo of a provider. */
    mark: ReactNode;
    /** The part of the card below its name. */
    foot?: ReactNode;
    back: { href: string; label: string; scroll?: number };
    /** Goes to another one of the same kind. Without it, the name is only a name. */
    switcher?: Switcher;
    items: PlaceItem[];
}

/**
 * The menu of one place, such as a server, beside the main menu on wide screens. It lives in the
 * layout, so it stays while its pages change. Smaller screens have a strip of tabs in the page.
 */
export function PlaceMenu({ kind, name, look, mark, foot, back, switcher, items }: PlaceMenuProps) {
    const { href, label, scroll } = back;
    return (
        <aside
            aria-label={kind}
            className="sticky top-0 hidden h-screen w-[208px] shrink-0 flex-col self-start overflow-y-auto overscroll-contain border-r border-line bg-canvas supports-[height:100dvh]:h-dvh lg:flex"
        >
            <Link
                href={href}
                onSuccess={
                    scroll === undefined
                        ? undefined
                        : () => void window.requestAnimationFrame(() => window.scrollTo(0, scroll))
                }
                aria-label={`Back to ${label}`}
                title={`Back to ${label}`}
                className="focus-inset flex h-[52px] shrink-0 items-center gap-[7px] border-b border-line px-3.5 text-[12.5px] text-fg-muted transition-colors duration-[120ms] hover:text-fg"
            >
                <ArrowLeft size={16} aria-hidden="true" className="shrink-0" />
                <span className="trim-text truncate py-1">{label}</span>
            </Link>
            <div className="shrink-0 px-2.5 pt-2.5">
                <PlaceCard name={name} look={look} mark={mark} switcher={switcher} foot={foot} />
            </div>
            <nav aria-label={`Pages of ${name}`} className="px-2.5 pt-3 pb-3.5">
                <ul className="flex flex-col gap-px">
                    {items.map((item) => (
                        <li
                            key={item.href}
                            className={cn(
                                item.apart &&
                                    'relative mt-[19px] before:absolute before:inset-x-2 before:-top-2.5 before:h-px before:bg-line-muted',
                            )}
                        >
                            <Link
                                href={item.href}
                                {...(item.visit ?? { prefetch: true })}
                                aria-current={item.current === 'within' ? 'true' : item.current || undefined}
                                className={cn(
                                    'flex h-[30px] items-center gap-2.5 rounded-md px-2 text-[13px] transition-colors duration-[120ms] pointer-coarse:h-10',
                                    item.current ? 'bg-accent-muted text-fg' : 'text-fg-2 hover:bg-hover hover:text-fg',
                                )}
                            >
                                <Icon
                                    name={item.icon}
                                    size={16}
                                    className={cn('shrink-0', item.current ? 'text-accent-fg' : 'text-fg-2')}
                                />
                                <span className="min-w-0 flex-1 truncate">{item.label}</span>
                                {item.count && <PartCount count={item.count} />}
                            </Link>
                        </li>
                    ))}
                </ul>
            </nav>
        </aside>
    );
}
