import { Link } from '@inertiajs/react';

import { Icon } from '@/components/Icon';
import { cellLabel, cellTone, siteCellState } from '@/lib/siteState';
import { StatusMark } from '@/components/StatusLed';
import { cn } from '@/lib/cn';
import { plural } from '@/lib/format';
import type { ServerSummary, SiteUnit } from '@/types/models';

/** One site on an app server that keeps its database on a database server. */
export interface TopologyLink {
    site: Pick<SiteUnit, 'id' | 'name' | 'status' | 'response_ms'>;
    app: Pick<ServerSummary, 'id' | 'name'>;
    network?: string | null;
}

interface AppNode {
    app: TopologyLink['app'];
    links: TopologyLink[];
}

const SHOWN_SITES = 8;

function byApp(links: TopologyLink[]): AppNode[] {
    const nodes = new Map<string, AppNode>();
    for (const link of links) {
        const node = nodes.get(link.app.id) ?? { app: link.app, links: [] };
        node.links.push(link);
        nodes.set(link.app.id, node);
    }
    return [...nodes.values()].sort((a, b) => a.app.name.localeCompare(b.app.name));
}

export function networkLabel(links: Array<Pick<TopologyLink, 'network'>>): string {
    const open = links.filter((link) => link.network === 'public').length;
    if (open === 0) return 'Private network';
    return open === links.length ? 'Internet, encrypted' : 'Private network and internet, encrypted';
}

/**
 * A database server and the app servers whose sites use it. Side by side on a wide screen, with the
 * app servers feeding into the database; on a phone, a tree under the database.
 */
export function Topology({
    database,
    links,
    linked = false,
}: {
    database: Pick<ServerSummary, 'id' | 'name' | 'unreachable_since'>;
    links: TopologyLink[];
    /** Link the database server's name, when the map is not on that server's own page. */
    linked?: boolean;
}) {
    const nodes = byApp(links);
    return (
        <div className="grid grid-cols-1 md:grid-cols-[minmax(0,1fr)_minmax(200px,300px)] md:items-center">
            <div
                className={cn(
                    'flex min-w-0 items-center gap-3 rounded-lg border bg-subtle px-3.5 py-3 md:order-2',
                    database.unreachable_since ? 'border-danger-line' : 'border-line',
                )}
            >
                <span className="text-accent-fg">
                    <Icon name="database" size={18} />
                </span>
                <span className="flex min-w-0 flex-col gap-0.5">
                    <ServerName server={database} linked={linked} />
                    <span
                        className={cn('text-[12px]', database.unreachable_since ? 'text-danger-fg' : 'text-fg-muted')}
                    >
                        {database.unreachable_since ? 'Does not answer' : plural(links.length, 'database')}
                    </span>
                </span>
            </div>

            {nodes.length === 0 ? (
                <p className="pt-2.5 text-[12.5px] text-fg-muted md:order-1 md:pt-0">
                    No site uses this server yet. Choose it when you create a site.
                </p>
            ) : (
                <ul
                    aria-label={`App servers that use ${database.name}`}
                    className="relative min-w-0 after:absolute after:top-1/2 after:right-0 after:hidden after:h-px after:w-7 after:bg-line-strong max-md:pl-4 md:order-1 md:after:block"
                >
                    {nodes.map((node) => (
                        <AppServer key={node.app.id} {...node} />
                    ))}
                </ul>
            )}
        </div>
    );
}

function AppServer({ app, links }: AppNode) {
    return (
        <li className="group relative py-1.5 max-md:pt-3 max-md:pb-0 max-md:pl-5 md:pr-14">
            <Wire />
            <div className="min-w-0 rounded-lg border border-line px-3.5 py-2.5">
                <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-0.5">
                    <span className="flex min-w-0 items-center gap-2 text-fg-muted">
                        <Icon name="server" size={15} />
                        <ServerName server={app} linked />
                    </span>
                    <span className="text-[12px] text-fg-muted">{networkLabel(links)}</span>
                </div>
                <ul aria-label={`Sites on ${app.name}`} className="mt-1.5 flex flex-wrap gap-x-4 gap-y-1">
                    {links.slice(0, SHOWN_SITES).map(({ site }) => {
                        const state = siteCellState(site);
                        return (
                            <li key={site.id} className="flex min-w-0 items-center gap-1.5 text-[12.5px]">
                                <StatusMark tone={cellTone[state]} label={cellLabel[state]} size={9} />
                                <Link
                                    href={`/sites/${site.id}?tab=database`}
                                    className="tap-compact truncate text-fg-2 hover:text-fg hover:underline"
                                >
                                    {site.name}
                                </Link>
                            </li>
                        );
                    })}
                    {links.length > SHOWN_SITES && (
                        <li className="text-[12.5px] text-fg-muted">and {links.length - SHOWN_SITES} more</li>
                    )}
                </ul>
            </div>
        </li>
    );
}

function ServerName({ server, linked }: { server: Pick<ServerSummary, 'id' | 'name'>; linked: boolean }) {
    const className = 'truncate font-mono text-[13px] font-medium text-fg';
    return linked ? (
        <Link href={`/servers/${server.id}`} className={cn('tap-compact hover:underline', className)}>
            {server.name}
        </Link>
    ) : (
        <span className={className}>{server.name}</span>
    );
}

/** The line from one app server into the shared trunk, which ends at the first and last server. */
function Wire() {
    return (
        <span aria-hidden="true" className="text-line-strong">
            <i className="absolute top-1/2 right-7 hidden h-px w-7 bg-current md:block" />
            <i className="absolute top-0 right-7 bottom-0 hidden w-px bg-current group-first:top-1/2 group-last:bottom-1/2 md:block" />
            <i className="absolute top-0 left-0 w-px bg-current group-last:h-8 not-group-last:bottom-0 md:hidden" />
            <i className="absolute top-8 left-0 h-px w-5 bg-current md:hidden" />
        </span>
    );
}
