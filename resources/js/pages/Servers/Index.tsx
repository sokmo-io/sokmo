import { Button } from '@/components/Button';
import { EmptyState } from '@/components/EmptyState';
import { PageHeader } from '@/components/PageHeader';
import { ServerRack } from '@/components/ServerRack';
import { useLivePoll } from '@/hooks/useLivePoll';
import { plural } from '@/lib/format';
import type { ServersIndexPageProps } from '@/types/pages';

export default function ServersIndex({ servers }: ServersIndexPageProps) {
    const settingUp = servers.some((server) => server.status === 'provisioning');

    useLivePoll(settingUp, 4000, ['servers']);

    return (
        <>
            <PageHeader
                icon="server"
                title="Servers"
                description={
                    servers.length > 0
                        ? `${plural(servers.length, 'server')}, each with its sites. Problems are listed first.`
                        : undefined
                }
                actions={
                    servers.length > 0 && (
                        <Button href="/servers/create" icon="server">
                            Add a server
                        </Button>
                    )
                }
            />

            {servers.length === 0 ? (
                <EmptyState
                    scene="empty-servers"
                    title="No servers yet"
                    priority
                    action={
                        <Button href="/servers/create" icon="server">
                            Add your first server
                        </Button>
                    }
                >
                    Oyen is waiting in an empty box. Paste the IP of a fresh Ubuntu 24.04 server and Oyen sets it up:
                    the sokmo user, SSH keys only, a firewall, PostgreSQL 17 and Caddy.
                </EmptyState>
            ) : (
                <div className="grid grid-cols-1 items-start gap-4 xl:grid-cols-2">
                    {servers.map((server) => (
                        <ServerRack key={server.id} server={server} />
                    ))}
                </div>
            )}
        </>
    );
}
