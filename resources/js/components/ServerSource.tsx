import { Link } from '@inertiajs/react';

import { cn } from '@/lib/cn';

import { Icon } from './Icon';
import { ProviderMark } from './icons/Chips';

const sources = [
    {
        key: 'existing',
        href: '/servers/create',
        title: 'Connect a machine',
        text: 'Run one command on a server you have.',
    },
    {
        key: 'droplet',
        href: '/servers/create/digitalocean',
        title: 'Create a droplet',
        text: 'Sokmo makes it in your DigitalOcean account.',
    },
] as const;

/** The two ways to add a server. */
export function ServerSource({ current }: { current: (typeof sources)[number]['key'] }) {
    return (
        <nav aria-label="Ways to add a server" className="@container">
            <ul className="grid grid-cols-1 gap-2 @md:grid-cols-2 @md:gap-3.5">
                {sources.map((source) => (
                    <li key={source.key} className="grid">
                        <Link
                            href={source.href}
                            aria-current={source.key === current ? 'page' : undefined}
                            className={cn(
                                'ui-lift flex min-h-14 items-center gap-3 rounded-lg border px-3.5 py-2.5',
                                source.key === current
                                    ? 'border-accent-line bg-accent-muted'
                                    : 'border-line bg-subtle hover:border-line-strong',
                            )}
                        >
                            <span className="grid size-5 shrink-0 place-items-center text-fg-2">
                                {source.key === 'droplet' ? (
                                    <ProviderMark provider="digitalocean" />
                                ) : (
                                    <Icon name="terminal" size={18} />
                                )}
                            </span>
                            <span className="grid min-w-0 gap-0.5">
                                <span className="text-ui font-medium text-fg">{source.title}</span>
                                <span className="text-[12px] leading-snug text-fg-muted">{source.text}</span>
                            </span>
                        </Link>
                    </li>
                ))}
            </ul>
        </nav>
    );
}
