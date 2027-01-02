import { Link } from '@inertiajs/react';

import { Card, CardHeader } from '@/components/Card';
import { MeterBar } from '@/components/Meters';
import { ProviderChip, providerName } from '@/components/icons/Chips';
import { Flag } from '@/components/icons/Flag';
import { ServerFoot, SetupBar } from '@/components/ServerRack';
import { ServerUsage } from '@/components/ServerWide';
import { StateShape } from '@/components/StateShape';
import { Time } from '@/components/Time';
import { useInProject } from '@/hooks/useInProject';
import type { useListNav } from '@/hooks/useHotkeys';
import { cn } from '@/lib/cn';
import { formatDiskUse, formatMemoryUse, formatNumber, formatPercent, plural, UNKNOWN } from '@/lib/format';
import { restWord, serverWord } from '@/lib/overview';
import { placeOf } from '@/lib/places';
import { setupLabels } from '@/lib/status';
import type { ServerSummary } from '@/types/models';
import type { MapServer, OverviewMap } from '@/types/pages';

import { SiteMarks } from './SiteMarks';

type RowProps = ReturnType<typeof useListNav>['rowProps'];

function EndWord({ server, className }: { server: MapServer; className?: string }) {
    const inProject = useInProject();
    const { text, href, settled } = serverWord(server, inProject);
    const look = cn(
        'shrink-0 text-right text-[12px] whitespace-nowrap',
        settled ? 'text-fg-muted' : 'text-fg',
        className,
    );
    return href ? (
        <Link href={href} className={cn('tap-compact relative z-10 hover:underline', look)}>
            {text}
        </Link>
    ) : (
        <span className={look}>{text}</span>
    );
}

/** The name and the state on one line, and under it a mark for each site. */
function ServerHead({ server, level: Name = 'span' }: { server: MapServer; level?: 'h2' | 'span' }) {
    return (
        <div className="flex min-h-5 min-w-0 items-center justify-between gap-3">
            <Name
                className={cn(
                    'min-w-0 font-mono [overflow-wrap:anywhere]',
                    Name === 'h2' ? 'text-title' : 'text-[12.5px]',
                )}
            >
                <Link href={`/servers/${server.id}`} prefetch title={server.name} className="stretch-link text-fg">
                    {server.name}
                </Link>
            </Name>
            <EndWord server={server} />
        </div>
    );
}

/** The worst servers with their sites, and one line for the rest. */
export function ServerMap({
    map,
    total,
    wide,
    rowProps,
}: {
    map: OverviewMap;
    total: number;
    /** It has the whole width: two columns. */
    wide: boolean;
    rowProps: RowProps;
}) {
    const inProject = useInProject();
    const { rest } = map;
    return (
        <Card as="section" aria-labelledby="servers-title" className="@container flex flex-col">
            <CardHeader
                id="servers-title"
                icon="server"
                title="Servers"
                actions={
                    <Link href={inProject('/servers')} className="tap-compact text-accent-fg hover:underline">
                        All {plural(total, 'server')}
                    </Link>
                }
            />
            <ul className={cn('grid grid-cols-1 content-start pb-2', wide && '@min-[48rem]:grid-cols-2')}>
                {map.servers.map((server, index) => (
                    <li
                        key={server.id}
                        {...rowProps(index)}
                        className={cn(
                            'kbd-row relative flex min-w-0 flex-col justify-center gap-1.5 px-4 py-2 transition-colors duration-100 hover:bg-hover max-lg:min-h-11 pointer-coarse:min-h-11',
                            wide && '@min-[48rem]:justify-start',
                        )}
                    >
                        <ServerHead server={server} />
                        <SiteMarks server={server} />
                    </li>
                ))}
            </ul>
            {rest && (
                <Link
                    href={inProject('/servers')}
                    className="focus-inset mt-auto flex min-h-11 items-center gap-2.5 rounded-b-lg border-t border-line px-4 py-2 text-[12px] text-fg-muted hover:bg-hover hover:text-fg"
                >
                    <StateShape state={rest.unsettled ? 'slow' : 'up'} />
                    <span className="text-fg-2">{plural(rest.servers, 'more server')}</span>
                    <span className="ml-auto text-right">{restWord(rest)}</span>
                </Link>
            )}
        </Card>
    );
}

function Level({ label, percent, amount }: { label: string; percent?: number | null; amount?: string }) {
    const known = typeof percent === 'number';
    return (
        <>
            <span aria-hidden="true" className="text-fg-2">
                {label}
            </span>
            <MeterBar label={label} percent={percent} />
            <span className="text-right whitespace-nowrap text-fg-muted">
                {known ? (amount ?? formatPercent(percent)) : UNKNOWN}
            </span>
        </>
    );
}

/** How full one server is, or what stops Sokmo from knowing. */
function ServerLevels({ server }: { server: ServerSummary }) {
    const labels = setupLabels(server);
    const total = labels.length;
    const done = Math.min(Math.max(server.provision_step, 0), total);
    if (server.unreachable_since) {
        return (
            <p className="text-[12px] text-fg-muted">
                Sokmo cannot connect to it <Time at={server.unreachable_since} prefix="since " mode="datetime" />
            </p>
        );
    }
    if (server.status === 'unknown') return null;
    if (server.status === 'waiting') return <p className="text-[12px] text-fg-muted">It is not connected yet.</p>;
    if (server.status !== 'ready') {
        const failed = server.status === 'failed';
        return (
            <div className="flex flex-col gap-2 text-[12px] text-fg-muted">
                <p>
                    {failed ? 'The setup failed at' : 'Setting up,'} step {Math.min(done + 1, total)} of {total}:{' '}
                    {labels[Math.min(done, total - 1)]}
                </p>
                <SetupBar total={total} done={done} failed={failed} />
            </div>
        );
    }
    const cpu = server.cpu_percent;
    return (
        <div className="grid flex-1 grid-cols-[auto_minmax(0,1fr)_auto] content-evenly items-center gap-x-4 gap-y-3 text-[12px]">
            <Level
                label="CPU load"
                percent={cpu}
                amount={
                    typeof cpu === 'number' && server.cpus
                        ? `${formatPercent(cpu)} of ${formatNumber(server.cpus)} vCPU`
                        : undefined
                }
            />
            <Level
                label="Memory"
                percent={server.mem_used_percent}
                amount={server.mem_bytes ? formatMemoryUse(server.mem_bytes) : undefined}
            />
            <Level
                label="Disk"
                percent={server.disk_used_percent}
                amount={server.disk_bytes ? formatDiskUse(server.disk_bytes) : undefined}
            />
        </div>
    );
}

/** The only server, as high as the list of sites beside it. */
function RoomyServer({ line, server }: { line: MapServer; server: ServerSummary }) {
    const place = placeOf(server.provider, server.region);
    const provider = providerName(server.provider);
    return (
        <>
            <div className="flex flex-col gap-1">
                <ServerHead server={line} level="h2" />
                {(place?.country || provider) && (
                    <p className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[12px] text-fg-muted">
                        {place?.country && (
                            <span className="inline-flex items-center gap-1.5">
                                <Flag country={place.country} />
                                {place.name}
                            </span>
                        )}
                        {provider && <ProviderChip provider={server.provider} />}
                    </p>
                )}
            </div>
            <ServerUsage
                server={server}
                className="flex-1 divide-line-muted border-y border-line-muted"
                rowClassName="py-2"
            />
            <ServerFoot server={server} />
        </>
    );
}

/** With a few servers there is room for how full they are. */
export function FewServers({
    servers,
    map,
    marks,
    wide,
    roomy,
    rowProps,
}: {
    servers: ServerSummary[];
    map: OverviewMap;
    /** The sites have no list of their own. */
    marks: boolean;
    /** It has the whole width: the servers stand side by side. */
    wide: boolean;
    /** The only server, with room to fill. */
    roomy: boolean;
    rowProps: RowProps;
}) {
    const ordered = map.servers.flatMap((line) => {
        const server = servers.find(({ id }) => id === line.id);
        return server ? [{ line, server }] : [];
    });
    return (
        <Card as="section" aria-label="Servers" className="@container flex flex-col">
            <ul
                className={cn(
                    'grid flex-1 divide-line',
                    wide
                        ? '@max-[48rem]:divide-y @min-[48rem]:auto-cols-fr @min-[48rem]:grid-flow-col @min-[48rem]:divide-x'
                        : 'auto-rows-fr divide-y',
                )}
            >
                {ordered.map(({ line, server }, index) => (
                    <li
                        key={server.id}
                        {...rowProps(index)}
                        className={cn(
                            'kbd-row relative flex min-w-0 flex-col px-4 pt-3 transition-colors duration-100 hover:bg-hover',
                            roomy ? 'gap-2.5 pb-3' : 'gap-3.5 pb-4',
                        )}
                    >
                        {roomy && server.status === 'ready' && !server.unreachable_since ? (
                            <RoomyServer line={line} server={server} />
                        ) : (
                            <>
                                <ServerHead server={line} level="h2" />
                                {marks && <SiteMarks server={line} />}
                                <ServerLevels server={server} />
                            </>
                        )}
                    </li>
                ))}
            </ul>
        </Card>
    );
}
