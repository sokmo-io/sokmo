import { Link } from '@inertiajs/react';

import { ProviderChip, providerName } from '@/components/icons/Chips';
import { DetailsToggle } from '@/components/PhoneRows';
import { ServerAddress } from '@/components/ServerAddress';
import { RoleChip } from '@/components/ServerRole';
import { Time } from '@/components/Time';
import { cn } from '@/lib/cn';
import { programNames } from '@/lib/databasePrograms';
import { formatServerSize } from '@/lib/format';
import type { ServerDetail } from '@/types/models';
import type { ServerTab } from '@/types/pages';

import { useServerProject } from './EditServer';

/** The line under the name of a server. On a phone most of it waits behind a button. */
export function ServerFacts({
    server,
    tab,
    open,
    onToggle,
}: {
    server: ServerDetail;
    tab: ServerTab | null;
    open: boolean;
    onToggle: () => void;
}) {
    const inProject = useServerProject(server);
    const provider = providerName(server.provider);
    const ready = server.status === 'ready';
    const meta = [
        server.ssh_port && server.ssh_port !== 22 ? `port ${server.ssh_port}` : null,
        // A server that is ready has the rest beside its charts.
        ...(ready ? [] : [formatServerSize(server.size_label), ...programNames(server.programs)]),
    ]
        .filter(Boolean)
        .join(' · ');
    return (
        <span
            id="server-facts"
            className={cn(
                'flex flex-wrap items-center gap-x-3 gap-y-1 text-ui text-fg-muted',
                tab && !open && 'max-sm:[&_[data-more]]:hidden',
            )}
        >
            {/* On wide screens it stands in the menu of the server. */}
            <ServerAddress ip={server.ip_address} className={cn('text-[12px] text-fg-2', tab && 'lg:hidden')} />
            {server.second_ip_address && (
                <span data-more="" className="flex max-w-full min-w-0 flex-wrap items-center gap-x-1.5">
                    <ServerAddress ip={server.second_ip_address} className="text-[12px] text-fg-2" />
                    {/* A database server keeps the ports closed that the panel tries. */}
                    {server.second_ip_answers === false && server.role !== 'database' && (
                        <span title="Sokmo tried ports 443 and 80. It tries again once a day.">
                            no answer from outside
                        </span>
                    )}
                </span>
            )}
            {meta && <span className="nums [overflow-wrap:anywhere]">{meta}</span>}
            <span data-more="" className="flex flex-wrap items-center gap-x-3 gap-y-1">
                <RoleChip role={server.role} />
                {!ready && provider && (
                    <span className="inline-flex items-center gap-1.5">
                        <ProviderChip provider={server.provider} />
                    </span>
                )}
                {!ready && server.created_at && <Time at={server.created_at} mode="date" prefix="added " focusable />}
                {ready && inProject && (
                    <Link
                        href={`/projects/${inProject.id}`}
                        className="tap-compact hover:text-fg hover:underline [overflow-wrap:anywhere]"
                    >
                        Project · {inProject.name}
                    </Link>
                )}
            </span>
            {tab && <DetailsToggle open={open} controls="server-facts" onToggle={onToggle} />}
        </span>
    );
}
