import { Link } from '@inertiajs/react';
import { ChevronDown, Plus, RotateCcw } from 'lucide-react';
import { useState } from 'react';

import { cn } from '@/lib/cn';
import { shortSha } from '@/lib/format';
import { lookFor, provisionLabels, runtimeLabel, serverStatus, siteStatus } from '@/lib/oyen';
import type { ServerSummary, SiteUnit } from '@/types/models';

import { Badge, StatusBadge } from './Badge';
import { Card } from './Card';
import { Icon } from './Icon';
import { MiniMeter } from './Meters';
import { PawSteps } from './PawSteps';
import { StatusLed, ledFor } from './StatusLed';

function unitNote(site: SiteUnit): string {
    if (site.note) {
        return site.note;
    }
    return [
        runtimeLabel[site.runtime] ?? site.runtime,
        shortSha(site.release_sha),
        site.response_ms !== null && site.response_ms !== undefined ? `${site.response_ms} ms` : '',
    ]
        .filter(Boolean)
        .join(' · ');
}

/**
 * One site as a list row, as a GitHub repository row: status dot, domain,
 * a muted line of detail and the state label on the right.
 */
export function RackUnit({ site, server }: { site: SiteUnit; server?: string }) {
    const look = lookFor(siteStatus, site.status);
    return (
        <li className="min-w-0">
            <Link
                href={`/sites/${site.id}`}
                className="focus-inset flex min-h-12 items-center gap-3 px-4 py-2 transition-colors duration-100 hover:bg-subtle"
            >
                <StatusLed state={ledFor(site.status)} />
                <span className="flex min-w-0 flex-auto flex-col gap-0.5">
                    <span className="text-sm font-medium text-fg [overflow-wrap:anywhere]">{site.domain}</span>
                    <span className="truncate font-mono text-xs text-fg-muted">
                        {unitNote(site)}
                        {server && ` · ${server}`}
                    </span>
                </span>
                {site.status !== 'up' && <StatusBadge look={look} className="max-sm:hidden" />}
            </Link>
        </li>
    );
}

const statusRank: Record<string, number> = { down: 0, deploying: 1, waiting: 2, up: 3 };

export function siteRank(site: SiteUnit): number {
    return statusRank[site.status] ?? 2;
}

function lowerFirst(text: string): string {
    return text.charAt(0).toLowerCase() + text.slice(1);
}

function serverMeta(server: Pick<ServerSummary, 'ip_address' | 'size_label'>): string {
    return [server.ip_address, server.size_label].filter(Boolean).join(' · ');
}

/** CPU, memory and disk as three small bars. Nothing when the numbers are stale. */
export function ServerMeters({ server, className }: { server: ServerSummary; className?: string }) {
    const any = [server.cpu_percent, server.mem_used_percent, server.disk_used_percent].some(
        (value) => value !== null && value !== undefined,
    );
    if (!any) {
        return null;
    }
    return (
        <div className={cn('grid grid-cols-1 gap-1', className)}>
            <MiniMeter label="CPU" percent={server.cpu_percent} />
            <MiniMeter label="RAM" percent={server.mem_used_percent} />
            <MiniMeter label="Disk" percent={server.disk_used_percent} />
        </div>
    );
}

function RebootLabel({ server }: { server: ServerSummary }) {
    if (!server.reboot_required) {
        return null;
    }
    return (
        <Link href={`/servers/${server.id}#health-title`} className="rounded-full">
            <Badge tone="warn">
                <RotateCcw size={12} aria-hidden="true" />
                Reboot needed
            </Badge>
        </Link>
    );
}

/** Where provisioning is: "Step 4 of 7: install PostgreSQL 17", with a segmented bar. */
export function ProvisionProgress({ server, className }: { server: ServerSummary; className?: string }) {
    const failed = server.status === 'failed';
    const total = provisionLabels.length;
    const done = Math.min(Math.max(server.provision_step, 0), total);
    const current = provisionLabels[Math.min(done, total - 1)];
    return (
        <div className={cn('flex min-w-0 flex-col gap-1.5', className)}>
            <PawSteps total={total} done={done} failed={failed} />
            <p className="text-xs text-fg-muted">
                {failed ? (
                    <>
                        <span className="font-medium text-danger-fg">Step {done + 1} failed:</span>{' '}
                        {lowerFirst(current)}.
                    </>
                ) : done >= total ? (
                    'All set. Moving in.'
                ) : (
                    <>
                        <span className="nums font-medium text-fg">
                            Step {done + 1} of {total}:
                        </span>{' '}
                        {lowerFirst(current)}.
                    </>
                )}
            </p>
        </div>
    );
}

/**
 * A compact server row for the Overview: name, address, state, and either
 * the meters or the setup progress.
 */
export function ServerRow({ server }: { server: ServerSummary }) {
    const look = lookFor(serverStatus, server.status);
    const count = server.sites?.length ?? 0;
    return (
        <li className="flex min-w-0 flex-wrap items-center gap-x-4 gap-y-2 px-4 py-3">
            <div className="flex min-w-0 flex-[1_1_200px] items-center gap-3">
                <Icon name="server" size={16} className="text-fg-muted" />
                <div className="flex min-w-0 flex-col gap-0.5">
                    <Link
                        href={`/servers/${server.id}`}
                        className="text-sm font-medium text-fg [overflow-wrap:anywhere] hover:text-accent-fg hover:underline"
                    >
                        {server.name}
                    </Link>
                    <span className="truncate font-mono text-xs text-fg-muted">
                        {serverMeta(server)}
                        {server.status === 'ready' && ` · ${count} ${count === 1 ? 'site' : 'sites'}`}
                    </span>
                </div>
            </div>
            {server.status === 'ready' ? (
                <div className="flex min-w-0 flex-[1_1_220px] items-center gap-3">
                    <ServerMeters server={server} className="min-w-0 flex-1" />
                    <RebootLabel server={server} />
                </div>
            ) : (
                <div className="flex min-w-0 flex-[1_1_220px] items-center gap-3">
                    <ProvisionProgress server={server} className="flex-1" />
                    <StatusBadge look={look} />
                </div>
            )}
        </li>
    );
}

/** Racks show this many sites; the rest fold behind a button. */
const RACK_UNITS = 6;

interface ServerRackProps {
    server: ServerSummary;
    className?: string;
}

/**
 * A server as a GitHub-style box: a header with its name, address, state and
 * meters, then its sites as rows, problems first.
 */
export function ServerRack({ server, className }: ServerRackProps) {
    const look = lookFor(serverStatus, server.status);
    const sites = server.sites ?? [];
    const [expanded, setExpanded] = useState(false);
    const ordered = [...sites].sort((a, b) => siteRank(a) - siteRank(b));
    const visible = expanded ? ordered : ordered.slice(0, RACK_UNITS);
    const hidden = ordered.length - visible.length;
    const listId = `rack-${server.id}`;
    const ready = server.status === 'ready';

    return (
        <Card as="article" className={cn('flex min-w-0 flex-col', className)}>
            <header className="flex flex-wrap items-center gap-x-4 gap-y-2 rounded-t-md border-b border-line bg-subtle px-4 py-3">
                <div className="flex min-w-0 flex-[1_1_220px] items-center gap-3">
                    <Icon name="server" size={16} className="text-fg-muted" />
                    <div className="flex min-w-0 flex-col gap-0.5">
                        <h3 className="text-sm leading-tight font-semibold">
                            <Link
                                href={`/servers/${server.id}`}
                                className="[overflow-wrap:anywhere] hover:text-accent-fg hover:underline"
                            >
                                {server.name}
                            </Link>
                        </h3>
                        <span className="truncate font-mono text-xs text-fg-muted">{serverMeta(server)}</span>
                    </div>
                </div>
                <div className="flex flex-wrap items-center gap-2">
                    <RebootLabel server={server} />
                    <StatusBadge look={look} />
                </div>
                {ready && <ServerMeters server={server} className="w-full sm:grid-cols-3 sm:gap-4" />}
            </header>

            {!ready ? (
                <ProvisionProgress server={server} className="px-4 py-3" />
            ) : sites.length > 0 ? (
                <>
                    <ul
                        id={listId}
                        className="flex flex-col divide-y divide-line-muted"
                        aria-label={`Sites on ${server.name}`}
                    >
                        {visible.map((site) => (
                            <RackUnit key={site.id} site={site} />
                        ))}
                    </ul>
                    {ordered.length > RACK_UNITS && (
                        <button
                            type="button"
                            aria-expanded={expanded}
                            aria-controls={listId}
                            onClick={() => setExpanded((value) => !value)}
                            className="focus-inset flex h-10 items-center justify-center gap-1.5 rounded-b-md border-t border-line-muted text-[13px] font-medium text-fg-muted hover:bg-subtle hover:text-fg"
                        >
                            <ChevronDown
                                size={14}
                                aria-hidden="true"
                                className={cn('transition-transform duration-150', expanded && 'rotate-180')}
                            />
                            {expanded ? 'Show fewer' : `Show ${hidden} more ${hidden === 1 ? 'site' : 'sites'}`}
                        </button>
                    )}
                </>
            ) : (
                <p className="flex flex-wrap items-center gap-x-2 px-4 py-4 text-sm text-fg-muted">
                    No sites on this server yet.
                    <Link
                        href={`/sites/create?server=${server.id}`}
                        className="inline-flex items-center gap-1 font-medium text-accent-fg hover:underline"
                    >
                        <Plus size={14} aria-hidden="true" />
                        Add one
                    </Link>
                </p>
            )}
        </Card>
    );
}
