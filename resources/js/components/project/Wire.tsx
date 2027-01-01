import { partName } from '@/components/icons/Chips';
import { Icon, type IconSource } from '@/components/Icon';
import { Check, Help, Link as Chain, X } from '@/components/icons';
import { cn } from '@/lib/cn';
import { formatList, plural, pluralWord } from '@/lib/format';
import type { ProjectLink, ProjectServer } from '@/types/pages';

const looks: Record<ProjectLink['state'], { line: string; node: string; dot?: string; icon: IconSource }> = {
    works: {
        line: 'border-accent-fg',
        node: 'border-accent-fg text-accent-fg',
        dot: 'bg-accent-fg',
        icon: Check,
    },
    ready: {
        line: 'border-accent-fg',
        node: 'border-accent-fg text-accent-fg',
        dot: 'bg-accent-fg',
        icon: Check,
    },
    broken: {
        line: 'border-danger-fg',
        node: 'border-danger-fg text-danger-fg',
        dot: 'bg-danger-fg',
        icon: X,
    },
    waiting: { line: 'border-dashed border-line-strong', node: 'border-line-strong text-fg-muted', icon: Chain },
    unknown: { line: 'border-dashed border-line-strong', node: 'border-line-strong text-fg-muted', icon: Help },
};

export function networkWords({ state, network }: ProjectLink): { icon?: 'network' | 'https'; text: string } {
    if (!network && state === 'unknown') return { text: 'Unknown' };
    if (!network || state === 'waiting') return { text: 'Not connected yet' };
    return network === 'private' ? { icon: 'network', text: 'Private network' } : { icon: 'https', text: 'Encrypted' };
}

/** The facts behind the mark on the line. */
export function linkWords(link: ProjectLink, app: string, server: ProjectServer, keeper: ProjectServer): string {
    if (keeper.unreachable_since) return `${keeper.name} does not answer.`;
    if (link.state === 'broken')
        return `${keeper.name} answers, but ${formatList(keeper.stopped.map(partName))} on it ${pluralWord(keeper.stopped.length, 'does', 'do')} not.`;
    if (link.state === 'ready') return `${app} reaches ${keeper.name}. No site uses that yet.`;
    if (link.state === 'waiting') {
        return link.sites === 0 ? `No site on ${app} uses ${keeper.name} yet.` : 'Not connected yet.';
    }
    if (server.unreachable_since) return `Without an answer from ${app}, nobody can tell.`;
    if (link.state === 'unknown')
        return `${keeper.name} answers, but no site on ${app} that uses it is known to be up.`;
    return `${keeper.name} answers. ${link.up} of ${plural(link.sites, 'site')} on ${app} that ${
        link.sites === 1 ? 'uses' : 'use'
    } it ${link.up === 1 ? 'is' : 'are'} up.`;
}

export function WireLabel({ link, className }: { link: ProjectLink; className?: string }) {
    const { icon, text } = networkWords(link);
    return (
        <span
            className={cn('flex items-center gap-[5px] text-[12px] leading-4 whitespace-nowrap text-fg-2', className)}
        >
            {icon && <Icon name={icon} size={14} className="text-fg-muted" />}
            {text}
        </span>
    );
}

/**
 * The line from an app server's card to the card of its database server. It fills the whole gap between them,
 * so both ends touch. Side by side it runs at the height of the servers' icons; under each other, below them.
 */
export function Wire({
    link,
    facts,
    low = false,
    rows = [],
    tree = false,
}: {
    link: ProjectLink;
    facts: string;
    /** The cards have the lower kind of head. */
    low?: boolean;
    /** Where the middle of each row is that has its database on the other side, from the top of the gap. */
    rows?: number[];
    /** On a phone the cards stand on a branch of `Branch` instead. */
    tree?: boolean;
}) {
    const look = looks[link.state];
    return (
        <div
            data-wire={link.state}
            className={cn(
                'pointer-events-none relative z-[1]',
                tree ? 'hidden @min-[640px]/page:block' : 'h-14 @min-[640px]/page:h-auto',
            )}
        >
            {rows.map((middle) => (
                <i
                    key={middle}
                    data-row-line
                    aria-hidden="true"
                    className={cn(
                        'absolute inset-x-0 hidden h-px @min-[640px]/page:block',
                        link.state === 'works' ? 'bg-line-strong' : 'bg-line',
                    )}
                    style={{ top: middle }}
                />
            ))}
            <i
                data-line
                aria-hidden="true"
                className={cn(
                    'absolute inset-y-0 left-[34px] border-l-2 @min-[640px]/page:inset-x-0 @min-[640px]/page:bottom-auto @min-[640px]/page:border-t-2 @min-[640px]/page:border-l-0',
                    low ? `@min-[640px]/page:top-[34px]` : `@min-[640px]/page:top-8`,
                    look.line,
                )}
            />
            {look.dot && (
                <i
                    data-dot
                    aria-hidden="true"
                    className={cn(
                        'absolute -bottom-1 left-[31px] size-2 rounded-full @min-[640px]/page:-right-1 @min-[640px]/page:bottom-auto @min-[640px]/page:left-auto',
                        low ? `@min-[640px]/page:top-[31px]` : `@min-[640px]/page:top-[29px]`,
                        look.dot,
                    )}
                />
            )}
            <span
                data-node
                role="img"
                aria-label={facts}
                title={facts}
                className={cn(
                    'pointer-events-auto absolute top-[17px] left-6 grid size-[22px] place-items-center rounded-full border-2 bg-canvas @min-[640px]/page:left-[calc(50%-11px)]',
                    low ? `@min-[640px]/page:top-6` : `@min-[640px]/page:top-[22px]`,
                    look.node,
                )}
            >
                <Icon name={look.icon} size={12} />
            </span>
            <WireLabel
                link={link}
                className={cn(
                    'absolute top-5 left-[58px] @min-[640px]/page:inset-x-0 @min-[640px]/page:justify-center',
                    low ? `@min-[640px]/page:top-0.5` : `@min-[640px]/page:top-0`,
                )}
            />
        </div>
    );
}

/** On a phone several app servers hang on one line, which leads to the database server below them. */
export function Branch({ link, first, last }: { link: ProjectLink; first: boolean; last: boolean }) {
    const look = looks[link.state];
    return (
        <span
            aria-hidden="true"
            data-branch
            className="pointer-events-none absolute inset-y-0 -left-[29px] z-[1] w-7 @min-[640px]/page:hidden"
        >
            {!first && <i className={cn('absolute -top-px left-[13px] h-9 border-l-2', look.line)} />}
            <i
                className={cn(
                    'absolute top-[33px] left-[13px] right-0 border-t-2 border-l-2',
                    first && 'rounded-tl-xl',
                    last ? '-bottom-[25px]' : '-bottom-[13px]',
                    look.line,
                )}
            />
            {look.dot && (
                <>
                    <i className={cn('absolute top-[30px] -right-1 size-2 rounded-full', look.dot)} />
                    {last && <i className={cn('absolute -bottom-[29px] left-2.5 size-2 rounded-full', look.dot)} />}
                </>
            )}
        </span>
    );
}
