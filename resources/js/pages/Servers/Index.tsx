import { usePermissions } from '@/hooks/usePermissions';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { SegBar } from '@/components/charts';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { PageHeader } from '@/components/PageHeader';
import { ServerCard, serverGrid, siteRank } from '@/components/ServerRack';
import { useListNav } from '@/hooks/useHotkeys';
import { useLivePoll } from '@/hooks/useLivePoll';
import { plural } from '@/lib/format';
import type { ServerSummary } from '@/types/models';
import type { ServersIndexPageProps } from '@/types/pages';

const serverRank = { unreachable: 0, failed: 1, provisioning: 2, waiting: 3, ready: 4 };

function state(server: ServerSummary) {
    return server.unreachable_since ? 'unreachable' : server.status;
}

/**
 * Every server as a card (direction E): its state, size and address, its
 * sites as cells, and CPU, memory and disk as level bars. Problems first:
 * unreachable hosts, failed setups and servers setting up, then the rest by name.
 */
export default function ServersIndex({ servers }: ServersIndexPageProps) {
    const { manage } = usePermissions();
    const settingUp = servers.some((server) => server.status === 'provisioning');
    const ordered = [...servers].sort(
        (a, b) => serverRank[state(a)] - serverRank[state(b)] || a.name.localeCompare(b.name),
    );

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
                    title="No servers yet"
                    action={manage && <EmptyStateAction href="/servers/create">Add your first server</EmptyStateAction>}
                >
                    {manage
                        ? 'Connect a fresh Ubuntu 24.04 or 26.04 LTS server for sites, PostgreSQL or both.'
                        : 'Ask an owner or admin to connect a server.'}
                </EmptyState>
            ) : (
                <Card as="section" aria-labelledby="servers-title">
                    <CardHeader
                        id="servers-title"
                        title="All servers"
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
                    <ul className={serverGrid}>
                        {ordered.map((server, index) => (
                            <ServerCard key={server.id} server={server} {...nav.rowProps(index)} />
                        ))}
                    </ul>
                </Card>
            )}
        </>
    );
}
