import { useMemo } from 'react';
import { Plus } from '@/components/icons';
import { router, usePage } from '@inertiajs/react';
import { usePermissions } from '@/hooks/usePermissions';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { SegBar } from '@/components/charts';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { useFirstRun } from '@/components/FirstRun';
import { Menu } from '@/components/Menu';
import { PageHeader } from '@/components/PageHeader';
import { byUrgency, FEW_SERVERS, ServerGroups, useRack, useServerGroups } from '@/components/ServerRack';
import { ServerWide } from '@/components/ServerWide';
import { SelectButton, SelectionBar } from '@/components/MoveToProject';
import { ProjectFilter } from '@/components/ProjectFilter';
import { useListNav } from '@/hooks/useHotkeys';
import { useSelection, type Selection } from '@/hooks/useSelection';
import { useSitesPoll } from '@/hooks/useSitesPoll';
import { useUrlState } from '@/hooks/useUrlState';
import { useRoomy } from '@/hooks/useWide';
import { whoCan } from '@/lib/firstRun';
import { formatNumber, plural } from '@/lib/format';
import { listedLooks, listedOf } from '@/lib/serverState';
import type { ServerSummary, SiteUnit } from '@/types/models';
import type { ServersIndexPageProps } from '@/types/pages';
import type { Project } from '@/types/shared';

import { ServerTable } from './ServerTable';
import { chosenState, inState } from './states';

/** Up to a dozen servers are cards with their sites. More are a table. */
export default function ServersIndex({ servers, sites, site_counts: counts, project }: ServersIndexPageProps) {
    const { manage } = usePermissions();
    const { projects = [] } = usePage().props;
    const run = useFirstRun();
    const roomy = useRoomy();
    const ready = servers.some((server) => server.status === 'ready');
    const settingUp = servers.some((server) => server.status === 'provisioning');

    useSitesPoll(settingUp, 4000, ['servers', 'project', 'site_counts', 'fleet'], 'pause', 15_000);
    const selection = useSelection(useMemo(() => servers.map((server) => server.id), [servers]));
    // Projects come up once there is something to sort: a second project or a long list.
    const canMove = manage && servers.length > 1 && (projects.length > 1 || servers.length > 10);
    const total = counts
        ? servers.reduce((sum, server) => sum + (counts[server.id]?.total ?? 0), 0)
        : (sites?.length ?? 0);
    const down = counts
        ? servers.reduce((sum, server) => sum + (counts[server.id]?.down ?? 0), 0)
        : (sites ?? []).filter((site) => site.status === 'down').length;

    return (
        <>
            <PageHeader
                title="Servers"
                description={
                    servers.length > 0
                        ? `${plural(servers.length, 'server')} · ${plural(total, 'site')}${down > 0 ? ` · ${down} down` : ''}`
                        : undefined
                }
                actionsClassName="max-sm:w-auto"
                menu={
                    ready &&
                    !roomy && (
                        <Menu
                            size="md"
                            label="More about the servers"
                            items={[
                                {
                                    label: 'Security of all servers',
                                    icon: 'security',
                                    onSelect: () => router.visit('/servers/security'),
                                },
                            ]}
                        />
                    )
                }
                actions={
                    servers.length > 0 && (
                        <>
                            {ready && roomy && (
                                <Button href="/servers/security" icon="security" variant="default">
                                    Security
                                </Button>
                            )}
                            {canMove && roomy && <SelectButton selection={selection} />}
                            {manage && (
                                <Button
                                    href={'/servers/create' + (project ? `?project=${project.id}` : '')}
                                    icon={Plus}
                                    variant="primary"
                                >
                                    Add a server
                                </Button>
                            )}
                        </>
                    )
                }
            />

            {canMove && !roomy ? (
                <div className="flex gap-2">
                    <ProjectFilter project={project} className="max-w-none min-w-0 flex-1" />
                    <SelectButton selection={selection} />
                </div>
            ) : (
                <ProjectFilter project={project} />
            )}

            {servers.length === 0 ? (
                <EmptyState
                    art="servers"
                    title={project ? `No servers in ${project.name}` : 'No servers yet'}
                    guide={manage && 'connect-server'}
                    action={
                        manage && (
                            <EmptyStateAction href={'/servers/create' + (project ? `?project=${project.id}` : '')}>
                                {project ? 'Add a server' : 'Add your first server'}
                            </EmptyStateAction>
                        )
                    }
                >
                    {manage
                        ? 'Connect a fresh Ubuntu 24.04 or 26.04 LTS server for sites, PostgreSQL or both.'
                        : `Ask ${whoCan(run?.managers)} to connect a server.`}
                </EmptyState>
            ) : counts ? (
                <ServerTable servers={servers} counts={counts} project={project} selection={selection} />
            ) : (
                <ServerCards servers={servers} sites={sites ?? []} project={project} selection={selection} />
            )}
        </>
    );
}

/**
 * Every server as a card (direction E): its state, size and address, CPU,
 * memory and disk as level bars, and its sites. Problems first, then by name.
 */
function ServerCards({
    servers,
    sites,
    project,
    selection,
}: {
    servers: ServerSummary[];
    sites: SiteUnit[];
    project?: Project | null;
    selection: Selection;
}) {
    const roomy = useRoomy();
    const [status, setStatus] = useUrlState('status', 'all');
    const state = chosenState(status);
    const all = useRack(servers, sites);
    const rack = state ? inState(all, state.value) : all;
    const groups = useServerGroups(byUrgency(rack), !project);
    const ordered = groups.flatMap((group) => group.servers);
    const nav = useListNav(ordered.map((server) => `/servers/${server.id}`));

    const bar = (
        <SelectionBar selection={selection} kind="server" items={servers} shown={ordered.map((server) => server.id)} />
    );
    if (all.length === 1 && all[0].status === 'ready') return <ServerWide server={all[0]} />;
    // A list of two needs no heading, order or picture of its states.
    if (all.length <= FEW_SERVERS && !state && groups.length === 1 && !groups[0].project)
        return (
            <>
                <ServerGroups groups={groups} rowProps={nav.rowProps} offset={0} selection={selection} few />
                {bar}
            </>
        );

    return (
        <Card as="section" aria-labelledby="servers-title">
            <CardHeader
                id="servers-title"
                title={project ? 'Servers' : 'All servers'}
                icon="server"
                beside
                description="Problems first"
            />
            {servers.length > 1 && roomy && (
                <div className="border-t border-line px-4 py-3">
                    <SegBar
                        label="Servers by state"
                        className="w-full"
                        height={5}
                        segments={listedLooks.toReversed().map(({ value, label, tone }) => ({
                            key: value,
                            label,
                            value: all.filter((server) => listedOf(server) === value).length,
                            tone: tone === 'neutral' || tone === 'done' ? 'off' : tone,
                        }))}
                    />
                </div>
            )}
            {state && (
                <p className="flex flex-wrap items-center justify-between gap-x-4 gap-y-1 border-t border-line px-4 py-2 text-ui text-fg-2">
                    {state.label}: {formatNumber(rack.length)} of {plural(servers.length, 'server')}
                    <Button size="sm" variant="default" onClick={() => setStatus('all')}>
                        Show all
                    </Button>
                </p>
            )}
            <ServerGroups groups={groups} rowProps={nav.rowProps} offset={0} selection={selection} />
            {bar}
        </Card>
    );
}
