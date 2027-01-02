import { Link } from '@inertiajs/react';

import { useQueryParam } from '@/hooks/useQueryParam';
import { cn } from '@/lib/cn';

import { Icon } from './Icon';
import { ProviderMark } from './icons/Chips';
import type { Plan } from './ServerPlan';

const sources = [
    {
        key: 'existing',
        href: '/servers/create',
        one: { title: 'Connect a machine', text: 'Run one command on a server you have.' },
        two: { title: 'Connect your servers', text: 'You have them already. Nothing is bought.' },
    },
    {
        key: 'droplet',
        href: '/servers/create/digitalocean',
        one: { title: 'Create a droplet', text: 'Sokmo makes it in your DigitalOcean account.' },
        two: { title: 'Create droplets', text: 'Sokmo makes both, and DigitalOcean bills you.' },
    },
] as const;

/** The two ways to add a server, or an app server and a database server. What was chosen goes along. */
export function ServerSource({ current, plan }: { current: (typeof sources)[number]['key']; plan: Plan }) {
    const project = useQueryParam('project');
    const different = useQueryParam('different') !== null;
    const query = new URLSearchParams({
        ...(plan !== 'one' && { servers: plan }),
        ...(project && { project }),
        ...(different && { different: '1' }),
    });
    const chosen = query.size > 0 ? `?${query}` : '';
    return (
        <nav aria-label="Ways to add a server" className="@container">
            <ul className="grid grid-cols-1 gap-2 @md:grid-cols-2 @md:gap-3.5">
                {sources.map((source) => {
                    const { title, text } = source[plan === 'two' ? 'two' : 'one'];
                    return (
                        <li key={source.key} className="grid">
                            <Link
                                href={source.href + chosen}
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
                                    <span className="text-ui font-medium text-fg">{title}</span>
                                    <span className="text-[12px] leading-snug text-fg-muted">{text}</span>
                                </span>
                            </Link>
                        </li>
                    );
                })}
            </ul>
        </nav>
    );
}
