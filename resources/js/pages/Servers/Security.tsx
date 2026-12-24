import { Link } from '@inertiajs/react';
import { useState } from 'react';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { EmptyState } from '@/components/EmptyState';
import { Icon } from '@/components/Icon';
import { ProviderMark } from '@/components/icons/Chips';
import { PageHeader } from '@/components/PageHeader';
import { GroupTile, MiddleName, SayLine, SeenText, Tick } from '@/components/security/bits';
import { cn } from '@/lib/cn';
import { plural } from '@/lib/format';
import { groupLook, notKnown, sayFleet, securityGroups, standingWords } from '@/lib/security';
import { tabHref } from '@/lib/serverParts';
import type { ServersSecurityPageProps } from '@/types/pages';
import type { SecurityFleet, SecurityFleetServer, SecurityStanding } from '@/types/security';

const CHIPS = 8;

const cells: Record<SecurityStanding, string> = {
    fine: 'bg-cell-quiet text-success-fg',
    look: 'bg-attention-fg text-on-cell',
    accepted: 'bg-raised text-fg-2 shadow-[inset_0_0_0_1px_var(--s-line-strong)]',
    not_read: 'text-fg-muted shadow-[inset_0_0_0_1px_var(--s-line-strong)]',
    does_not_apply: 'text-line-strong shadow-[inset_0_0_0_1px_var(--s-line)]',
};

/** What stands for a server without an answer to show. */
function without(server: SecurityFleetServer, agent: string): string | null {
    if (!server.looked_at) return server.supported ? 'Not looked at yet' : `Needs agent ${agent}`;
    if (server.old) return 'The last look is too old';
    if (server.groups) return null;
    if (server.count > 0) return 'Something to look at';
    return server.unread > 0 ? 'Not all could be read' : 'Fine';
}

/** Those with something to look at first, then those that nobody knows about. */
const urgency = (server: SecurityFleetServer) => (server.count > 0 ? 0 : notKnown(server) ? 1 : 2);

function Things({ fleet }: { fleet: SecurityFleet }) {
    const names = new Map(fleet.servers.map((server) => [server.id, server.name]));
    return (
        <Card as="section" aria-labelledby="things-title">
            <CardHeader id="things-title" title="To look at" icon="warning" />
            <ul>
                {fleet.things.map((thing) => {
                    const shown = thing.servers.length > CHIPS ? thing.servers.slice(0, CHIPS - 1) : thing.servers;
                    const rest = thing.servers.length - shown.length;
                    return (
                        <li
                            key={`${thing.check}:${thing.title}`}
                            className="mx-3.5 flex min-h-15 flex-wrap items-center gap-x-3 gap-y-2.5 border-t border-line-muted py-2.5 sm:mx-4"
                        >
                            <GroupTile icon={groupLook(thing.group).icon} />
                            <div className="grid min-w-0 flex-1 basis-48 grid-cols-1 gap-1">
                                <h3 className="text-[13px] leading-5 font-semibold text-pretty text-fg [overflow-wrap:anywhere]">
                                    {thing.title}
                                </h3>
                                <ul className="flex flex-wrap gap-1.5">
                                    {shown.map(([id, count]) => (
                                        <li key={id} className="max-w-full min-w-0">
                                            <Link
                                                href={tabHref(id, 'security')}
                                                className="tap-compact flex rounded-md border border-line bg-subtle px-[7px] py-0.5 font-mono text-[12px] leading-4 text-fg-2 hover:border-line-strong hover:text-fg"
                                            >
                                                <MiddleName name={names.get(id) ?? ''} />
                                                {count > 1 && <span className="ml-1.5 text-fg-muted">{count}</span>}
                                            </Link>
                                        </li>
                                    ))}
                                    {rest > 0 && (
                                        <li className="py-[3px] text-[12px] leading-4 text-fg-muted">
                                            and {rest} more
                                        </li>
                                    )}
                                </ul>
                            </div>
                            {thing.servers.length === 1 && (
                                <Button
                                    href={tabHref(thing.servers[0][0], 'security')}
                                    variant="default"
                                    className="max-sm:w-full"
                                >
                                    What to do
                                </Button>
                            )}
                        </li>
                    );
                })}
            </ul>
        </Card>
    );
}

function ServerTile({ server, agent, hidden }: { server: SecurityFleetServer; agent: string; hidden: boolean }) {
    const instead = without(server, agent);
    const look = server.count > 0;
    return (
        <Link
            href={tabHref(server.id, 'security')}
            className={cn(
                'grid min-w-0 items-center gap-2 rounded-xl border bg-subtle px-3 pt-2.5 pb-[11px] transition-colors duration-[120ms] hover:border-line-strong hover:bg-hover min-[380px]:max-sm:grid-cols-[minmax(0,1fr)_148px] max-sm:py-2',
                look ? 'border-attention-line' : 'border-line',
                hidden && 'max-sm:hidden',
            )}
        >
            <MiddleName name={server.name} className="font-mono text-[12.5px] leading-[18px] font-medium text-fg" />
            {instead || !server.groups ? (
                <span
                    className={cn(
                        'flex h-6 min-w-0 items-center gap-1.5 text-[12px] leading-4',
                        look ? 'text-attention-fg' : 'text-fg-muted',
                    )}
                >
                    <Tick state={instead === 'Fine' ? 'fine' : look ? 'look' : 'not_read'} small />
                    {instead}
                </span>
            ) : (
                <span className="grid grid-cols-5 gap-1">
                    {securityGroups.map(({ group, label, icon }) => {
                        const state = server.groups![group];
                        return (
                            <span
                                key={group}
                                title={`${label}: ${standingWords[state]}`}
                                className={cn('grid h-6 place-items-center rounded-md', cells[state])}
                            >
                                <Icon name={icon} size={14} />
                                <span className="sr-only">
                                    {label} {standingWords[state]}
                                </span>
                            </span>
                        );
                    })}
                </span>
            )}
        </Link>
    );
}

/** No last tile stands alone in its row, where another number of columns can avoid it. */
const columns = (tiles: number) =>
    cn(
        tiles % 3 === 1 && tiles % 2 === 0 ? 'sm:grid-cols-2' : 'sm:grid-cols-3',
        tiles % 4 === 1 && tiles % 3 !== 1 ? 'md:grid-cols-3' : 'md:grid-cols-4',
    );

/** Every server as a tile with the state of its five parts. */
function Tiles({ fleet }: { fleet: SecurityFleet }) {
    const [all, setAll] = useState(false);
    const servers = fleet.servers.toSorted((a, b) => urgency(a) - urgency(b));
    const quiet = servers.filter((server) => urgency(server) === 2).length;
    const folded = !all && quiet > 3;
    return (
        <Card as="section" aria-labelledby="tiles-title">
            <CardHeader
                id="tiles-title"
                title="Servers"
                icon="server"
                actions={
                    servers.some((server) => server.groups) && (
                        <ul className="flex gap-4 text-[12px] text-fg-muted max-sm:hidden">
                            {securityGroups.map(({ group, label, icon }) => (
                                <li key={group} className="flex items-center gap-1.5">
                                    <Icon name={icon} size={14} />
                                    {label}
                                </li>
                            ))}
                        </ul>
                    )
                }
            />
            <div className={cn('grid gap-2 px-3.5 pt-1 pb-3.5 sm:px-4 sm:pb-4', columns(servers.length))}>
                {servers.map((server) => (
                    <ServerTile
                        key={server.id}
                        server={server}
                        agent={fleet.agent_needed}
                        hidden={folded && urgency(server) === 2}
                    />
                ))}
            </div>
            {folded && (
                <button
                    type="button"
                    onClick={() => setAll(true)}
                    className="focus-inset flex min-h-13 w-full items-center gap-3 rounded-b-lg border-t border-line px-3.5 text-left text-[13px] font-medium text-fg hover:bg-hover sm:hidden"
                >
                    <Tick state="fine" />
                    <span className="flex-1">{plural(quiet, 'server')} are fine</span>
                    <Icon name="more" size={16} className="text-fg-muted" />
                </button>
            )}
        </Card>
    );
}

const roles = { app: 'App server', database: 'Database server', app_database: 'App and database server' } as const;

/** One of a few servers: its five parts in words. */
function ServerCard({ server, agent }: { server: SecurityFleetServer; agent: string }) {
    const href = tabHref(server.id, 'security');
    const instead = without(server, agent);
    const rows = server.old ? null : server.rows;
    return (
        <Card as="article" className="flex flex-col">
            <h2 className="flex items-center gap-3 px-3.5 pt-3.5 pb-3 sm:px-4">
                <span className="grid size-9 shrink-0 place-items-center rounded-lg border border-line-strong bg-raised text-fg-2">
                    <ProviderMark provider={server.provider} size={18} />
                </span>
                <span className="grid min-w-0 gap-px">
                    <Link href={href} className="tap-compact min-w-0 hover:underline">
                        <MiddleName
                            name={server.name}
                            className="font-mono text-[14px] leading-5 font-medium text-fg"
                        />
                    </Link>
                    <span className="text-[12px] leading-4 font-normal text-fg-muted">
                        {server.sites > 0 ? plural(server.sites, 'site') : roles[server.role]}
                    </span>
                </span>
            </h2>
            {rows ? (
                <ul className="px-3.5 sm:px-4">
                    {rows.map(({ group, state, title, fact }) => {
                        const { label, icon } = groupLook(group);
                        const look = state === 'look';
                        return (
                            <li
                                key={group}
                                className="flex min-h-[46px] items-center gap-2.5 border-t border-line-muted py-1.5 text-[12.5px] leading-[18px]"
                            >
                                <Icon name={icon} size={16} className={look ? 'text-attention-fg' : 'text-fg-muted'} />
                                <span className="w-16 shrink-0 font-medium text-fg">{label}</span>
                                <span
                                    className={cn(
                                        'min-w-0 flex-1 text-pretty',
                                        look ? 'text-attention-fg' : 'text-fg-muted',
                                    )}
                                >
                                    {title ??
                                        (state === 'does_not_apply' ? (
                                            'Nothing of this here'
                                        ) : state === 'not_read' ? (
                                            'Could not be read'
                                        ) : fact ? (
                                            <SeenText seen={fact} />
                                        ) : (
                                            'Fine'
                                        ))}
                                </span>
                                {look ? (
                                    <Button href={href} size="sm" variant="default">
                                        What to do
                                    </Button>
                                ) : (
                                    <Tick state={state} />
                                )}
                                <span className="sr-only">{standingWords[state]}</span>
                            </li>
                        );
                    })}
                </ul>
            ) : (
                <p className="mx-3.5 flex min-h-[46px] items-center gap-2.5 border-t border-line-muted text-[12.5px] text-fg-muted sm:mx-4">
                    <Tick state={instead === 'Fine' ? 'fine' : server.count > 0 ? 'look' : 'not_read'} />
                    {instead}
                </p>
            )}
        </Card>
    );
}

/** The security of all servers. The same thing on several of them stands once. */
export default function ServersSecurity({ fleet, can_manage: manage }: ServersSecurityPageProps) {
    const { servers } = fleet;
    const sites = servers.reduce((sum, server) => sum + server.sites, 0);
    const few = servers.length <= 4;
    return (
        <>
            <PageHeader
                title="Security"
                crumbs={[{ label: 'Servers', href: '/servers' }, { label: 'Security' }]}
                backLink={{ href: '/servers', label: 'Servers' }}
                description={
                    servers.length > 0 ? `${plural(servers.length, 'server')} · ${plural(sites, 'site')}` : undefined
                }
            />
            {servers.length === 0 ? (
                <EmptyState art="servers" title="No servers yet">
                    Once a server is set up, Sokmo looks at its security every hour.
                </EmptyState>
            ) : (
                <>
                    <SayLine say={sayFleet(servers)}>
                        {!manage && servers.some((server) => server.count > 0) && ' Owners and admins see what it is.'}
                    </SayLine>
                    {few ? (
                        <div className={cn('grid gap-3.5', servers.length > 1 && 'lg:grid-cols-2')}>
                            {servers.map((server) => (
                                <ServerCard key={server.id} server={server} agent={fleet.agent_needed} />
                            ))}
                        </div>
                    ) : (
                        <>
                            {fleet.things.length > 0 && <Things fleet={fleet} />}
                            <Tiles fleet={fleet} />
                        </>
                    )}
                </>
            )}
        </>
    );
}
