import { usePermissions } from '@/hooks/usePermissions';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { SegBar } from '@/components/charts';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { useFirstRun } from '@/components/FirstRun';
import { PageHeader } from '@/components/PageHeader';
import { byUrgency, ServerGroups, useServerGroups, siteRank } from '@/components/ServerRack';
import { useCurrentProject } from '@/components/ProjectSwitcher';
import { useListNav } from '@/hooks/useHotkeys';
import { useLivePoll } from '@/hooks/useLivePoll';
import { whoCan } from '@/lib/firstRun';
import { plural } from '@/lib/format';
import type { ServerSummary } from '@/types/models';
import type { ServersIndexPageProps } from '@/types/pages';

function state(server: ServerSummary) {
    return server.unreachable_since ? 'unreachable' : server.status;
}

/**
 * Every server as a card (direction E): its state, size and address, CPU,
 * memory and disk as level bars, and its sites. Problems first, then by name.
 */
export default function ServersIndex({ servers }: ServersIndexPageProps) {
    const { manage } = usePermissions();
    const project = useCurrentProject();
    const run = useFirstRun();
    const settingUp = servers.some((server) => server.status === 'provisioning');
    const groups = useServerGroups(byUrgency(servers));
    const ordered = groups.flatMap((group) => group.servers);

    useLivePoll(settingUp, 4000, ['servers', 'fleet']);
    const nav = useListNav(ordered.map((server) => `/servers/${server.id}`));

    const sites = servers.flatMap((server) => server.sites ?? []);
    const counts = { waiting: 0, ready: 0, provisioning: 0, failed: 0, unreachable: 0 };
    servers.forEach((server) => {
        counts[state(server)] += 1;
    });
    const down = sites.filter((site) => siteRank(site) === 0).length;

    return (
        <>
            <PageHeader
                title="Servers"
                description={
                    servers.length > 0
                        ? `${plural(servers.length, 'server')} · ${plural(sites.length, 'site')}${down > 0 ? ` · ${down} down` : ''}`
                        : undefined
                }
                actions={
                    manage &&
                    servers.length > 0 && (
                        <Button href="/servers/create" icon="server" variant="primary">
                            Add a server
                        </Button>
                    )
                }
            />

            {servers.length === 0 ? (
                <EmptyState
                    art="servers"
                    title={project ? `No servers in ${project.name}` : 'No servers yet'}
                    action={
                        manage && (
                            <EmptyStateAction href="/servers/create">
                                {project ? 'Add a server' : 'Add your first server'}
                            </EmptyStateAction>
                        )
                    }
                >
                    {manage
                        ? 'Connect a fresh Ubuntu 24.04 or 26.04 LTS server for sites, PostgreSQL or both.'
                        : `Ask ${whoCan(run?.managers)} to connect a server.`}
                </EmptyState>
            ) : (
                <Card as="section" aria-labelledby="servers-title">
                    <CardHeader
                        id="servers-title"
                        title={project?.name ?? 'All servers'}
                        icon="server"
                        description="Problems first"
                        actions={
                            servers.length > 1 && (
                                <SegBar
                                    label="Servers by state"
                                    className="w-56 max-sm:hidden"
                                    height={5}
                                    segments={[
                                        { key: 'ready', label: 'Ready', value: counts.ready, tone: 'ok' },
                                        {
                                            key: 'waiting',
                                            label: 'Waiting for setup',
                                            value: counts.waiting,
                                            tone: 'off',
                                        },
                                        { key: 'setup', label: 'Setting up', value: counts.provisioning, tone: 'info' },
                                        { key: 'failed', label: 'Failed', value: counts.failed, tone: 'bad' },
                                        {
                                            key: 'unreachable',
                                            label: 'Unreachable',
                                            value: counts.unreachable,
                                            tone: 'bad',
                                        },
                                    ]}
                                />
                            )
                        }
                    />
                    <ServerGroups groups={groups} rowProps={nav.rowProps} offset={0} />
                </Card>
            )}
        </>
    );
}
