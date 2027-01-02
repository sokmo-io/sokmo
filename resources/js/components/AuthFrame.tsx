import type { ReactNode } from 'react';

import { Icon, type IconSource } from '@/components/Icon';
import { Logo } from '@/components/Logo';
import { tile } from '@/components/Tile';
import { ToastViewport } from '@/components/Toast';
import { cn } from '@/lib/cn';

/** What Sokmo does, in four lines: the account pages' right-hand column on wide screens. */
const FEATURES: Array<{ icon: IconSource; title: string; text: string }> = [
    {
        icon: 'github',
        title: 'Push to deploy',
        text: 'GitHub Actions or your own server builds each push. Then it goes live by itself.',
    },
    {
        icon: 'rollback',
        title: 'Safe releases',
        text: 'A failed health check puts the last good release back in seconds.',
    },
    {
        icon: 'server',
        title: 'PHP, Rust and Go',
        text: 'Laravel apps in each of them, side by side on servers you own, with a database and HTTPS.',
    },
    {
        icon: 'agent',
        title: 'Built for agents',
        text: 'Claude Code and Codex deploy over MCP, and every step goes in the Diary.',
    },
];

/**
 * Standalone account and error pages. Account pages (`aside`, the default): the form in a calm
 * column on the left, what Sokmo does on the right (wide screens only). Error pages: one column.
 */
export function AuthFrame({
    children,
    aside = true,
    features = aside,
    panel = true,
    beside,
    flash = false,
}: {
    children: ReactNode;
    /** Account page: narrow form column with full-width actions. False for error pages. */
    aside?: boolean;
    /** Show what Sokmo does beside the form on wide screens. Off for a consent screen. */
    features?: boolean;
    /** Put the content on a card. */
    panel?: boolean;
    /** Stands beside the form on wide screens, in place of what Sokmo does. */
    beside?: ReactNode;
    /** Show the server's messages in the corner, for a page that does not show them itself. */
    flash?: boolean;
}) {
    return (
        <div className={cn('app-height grid grid-cols-1 bg-canvas text-fg', features && 'lg:grid-cols-2')}>
            <div className="flex min-w-0 flex-col pt-[env(safe-area-inset-top)] pr-[max(1rem,env(safe-area-inset-right))] pb-[env(safe-area-inset-bottom)] pl-[max(1rem,env(safe-area-inset-left))]">
                <main
                    className={cn(
                        'mx-auto flex w-full flex-1 flex-col justify-center gap-8 py-12',
                        aside
                            ? // The submit button spans the column, as sign-in forms usually do.
                              'auth-column max-w-[380px] [&_.action-bar]:justify-stretch [&_.action-bar>:is(a,button)]:flex-1'
                            : 'max-w-2xl',
                    )}
                >
                    <a href="/" className="self-center rounded-md" aria-label="Sokmo">
                        <Logo size={24} />
                    </a>
                    {panel ? <div className="plane flex flex-col p-6 sm:p-7">{children}</div> : children}
                </main>
            </div>
            {features && beside && (
                <aside
                    aria-label="The invitation"
                    className="hidden flex-col justify-center border-l border-line bg-sunken px-14 py-16 lg:flex xl:px-20"
                >
                    {beside}
                </aside>
            )}
            {features && !beside && (
                <aside
                    aria-label="What Sokmo does"
                    className="hidden flex-col justify-center border-l border-line bg-sunken px-14 py-16 lg:flex xl:px-20"
                >
                    <div className="flex max-w-[26rem] flex-col gap-8">
                        <p className="text-[22px] leading-snug font-semibold tracking-[-0.02em] text-balance text-fg">
                            Deploy Laravel apps to your own servers, and keep them up.
                        </p>
                        <ul className="flex flex-col gap-5">
                            {FEATURES.map((feature) => (
                                <li key={feature.title} className="flex gap-3.5">
                                    <span
                                        aria-hidden="true"
                                        className={cn(tile.md, 'border border-line bg-panel text-fg-2')}
                                    >
                                        <Icon name={feature.icon} size={18} />
                                    </span>
                                    <span className="flex flex-col gap-0.5">
                                        <span className="text-[13px] font-medium text-fg">{feature.title}</span>
                                        <span className="text-[12.5px] leading-relaxed text-fg-muted">
                                            {feature.text}
                                        </span>
                                    </span>
                                </li>
                            ))}
                        </ul>
                        <p className="text-[12px] text-fg-subtle">Open source · MIT · self-hosted</p>
                    </div>
                </aside>
            )}
            <ToastViewport flash={flash} />
        </div>
    );
}
