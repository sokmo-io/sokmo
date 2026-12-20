import { usePermissions } from '@/hooks/usePermissions';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { SegBar } from '@/components/charts';
import { EmptyState } from '@/components/EmptyState';
import { PageHeader } from '@/components/PageHeader';
import { ServerCard, siteRank } from '@/components/ServerRack';
import { useListNav } from '@/hooks/useHotkeys';
import { useLivePoll } from '@/hooks/useLivePoll';
import { plural } from '@/lib/format';
import type { ServersIndexPageProps } from '@/types/pages';

const serverRank: Record<string, number> = { failed: 0, provisioning: 1, waiting: 2, ready: 3 };

/**
 * Every server as a card (direction E): its state, size and address, its
 * sites as cells, and CPU, memory and disk as level bars. Problems first:
 * a failed setup, then servers setting up, then the rest by name.
 */
export default function ServersIndex({ servers }: ServersIndexPageProps) {
    const { manage } = usePermissions();
    const settingUp = servers.some((server) => server.status === 'provisioning');
    const ordered = [...servers].sort(
        (a, b) => (serverRank[a.status] ?? 3) - (serverRank[b.status] ?? 3) || a.name.localeCompare(b.name),
    );

    useLivePoll(settingUp, 4000, ['servers', 'fleet']);
    const nav = useListNav(ordered.map((server) => `/servers/${server.id}`));

    const sites = servers.flatMap((server) => server.sites ?? []);
    const counts = { waiting: 0, ready: 0, provisioning: 0, failed: 0 };
    servers.forEach((server) => {
        if (server.status in counts) counts[server.status] += 1;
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
                    action={
                        manage && (
                            <Button href="/servers/create" icon="server" variant="primary">
                                Add your first server
                            </Button>
                        )
                    }
                >
                    Paste the IP of a fresh Ubuntu 24.04 server. Sokmo sets it up with a deploy user, SSH keys only, a
                    firewall, PostgreSQL and Caddy.
                </EmptyState>
            ) : (
                <Card as="section" aria-labelledby="servers-title">
                    <CardHeader
                        id="servers-title"
                        title="All servers"
                        icon="server"
                        description="problems first · each cell is a site"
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
                                            label: 'Waiting for its key',
                                            value: counts.waiting,
                                            tone: 'off',
                                        },
                                        { key: 'setup', label: 'Setting up', value: counts.provisioning, tone: 'info' },
                                        { key: 'failed', label: 'Failed', value: counts.failed, tone: 'bad' },
                                    ]}
                                />
                            )
                        }
                    />
                    <ul className="grid grid-cols-1 gap-2.5 px-4 pt-1 pb-4 md:grid-cols-2 xl:grid-cols-3">
                        {ordered.map((server, index) => (
                            <ServerCard key={server.id} server={server} {...nav.rowProps(index)} />
                        ))}
                    </ul>
                </Card>
            )}
        </>
    );
}
