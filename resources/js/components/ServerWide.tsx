import { Link } from '@inertiajs/react';

import {
    formatDiskUse,
    formatMemoryUse,
    formatNumber,
    formatPercent,
    formatServerSize,
    plural,
    UNKNOWN,
} from '@/lib/format';
import { cn } from '@/lib/cn';
import { placeOf } from '@/lib/places';
import { listedLook } from '@/lib/serverState';
import { siteCellState, siteRank } from '@/lib/siteState';
import type { IconName, Tone } from '@/lib/status';
import type { ServerSummary } from '@/types/models';

import { Button } from './Button';
import { Card } from './Card';
import { SegBar } from './charts';
import { Icon } from './Icon';
import { ProviderChip, providerName } from './icons/Chips';
import { Flag } from './icons/Flag';
import { MeterBar, meterTone } from './Meters';
import { RackUnit, ServerFoot, StateWord, type RackServer } from './ServerRack';
import { RoleChip } from './ServerRole';
import { Time } from './Time';
import { ServerAddress } from './ServerAddress';

/** It names this many sites. With more, it counts their states and names the first ones. */
const NAMED = 4;

const figure: Partial<Record<Tone, string>> = { warn: 'text-attention-fg', bad: 'text-danger-fg' };

function Level({
    name,
    icon,
    percent,
    amount,
    beside,
    className,
}: {
    name: string;
    icon: IconName;
    percent: number | null | undefined;
    amount?: string;
    beside: boolean;
    className?: string;
}) {
    const tone = meterTone(percent);
    return (
        <li
            className={cn(
                'grid flex-1 grid-cols-[6rem_minmax(0,1fr)] content-center items-center gap-x-4 gap-y-2',
                beside && 'max-sm:min-w-0 max-sm:grid-cols-1 max-sm:content-start max-sm:gap-y-1.5',
                className,
            )}
        >
            <span className="flex items-center gap-1.5 text-ui text-fg-muted">
                <Icon name={icon} size={14} className="shrink-0" />
                {name}
            </span>
            <span
                className={cn(
                    'flex items-baseline justify-between gap-3',
                    beside && 'max-sm:flex-col max-sm:items-start max-sm:gap-0',
                )}
            >
                <span className={cn('display nums text-[20px] leading-6', figure[tone] ?? 'text-fg')}>
                    {typeof percent === 'number' ? formatPercent(percent) : UNKNOWN}
                </span>
                <span
                    className={cn(
                        'nums text-[12px] text-fg-muted',
                        beside && 'max-sm:text-[11px] max-sm:tracking-tight max-sm:whitespace-nowrap',
                    )}
                >
                    {amount ?? 'Not measured'}
                </span>
            </span>
            <MeterBar
                label={name}
                percent={percent}
                className={cn('col-span-full h-2 rounded-full [&>i]:rounded-full', tone === 'ok' && '[&>i]:bg-cell-ok')}
            />
        </li>
    );
}

const outOf = (use: string) => use.replace(/\s\/\s/, ' of ');

/** How busy and how full one server is, in rows that share the height there is. */
export function ServerUsage({
    server,
    beside = false,
    className,
    rowClassName,
}: {
    server: ServerSummary;
    /** On a phone the three stand beside each other. */
    beside?: boolean;
    className?: string;
    rowClassName: string;
}) {
    return (
        <ul
            aria-label="Usage"
            className={cn(
                'flex flex-col divide-y',
                beside && 'max-sm:flex-row max-sm:divide-x max-sm:divide-y-0',
                className,
            )}
        >
            <Level
                name="CPU"
                icon="cpu"
                percent={server.cpu_percent}
                beside={beside}
                amount={server.cpus ? `of ${plural(server.cpus, 'core')}` : undefined}
                className={rowClassName}
            />
            <Level
                name="Memory"
                icon="memory"
                percent={server.mem_used_percent}
                beside={beside}
                amount={server.mem_bytes ? outOf(formatMemoryUse(server.mem_bytes)) : undefined}
                className={rowClassName}
            />
            <Level
                name="Disk"
                icon="disk"
                percent={server.disk_used_percent}
                beside={beside}
                amount={server.disk_bytes ? outOf(formatDiskUse(server.disk_bytes)) : undefined}
                className={rowClassName}
            />
        </ul>
    );
}

/** The only server of a list, over its whole width: how busy and how full it is, and its sites by name. */
export function ServerWide({ server }: { server: RackServer }) {
    const href = `/servers/${server.id}`;
    const look = listedLook(server);
    const place = placeOf(server.provider, server.region);
    // The levels below say the size with what is used of it.
    const size = server.mem_bytes ? null : formatServerSize(server.size_label);
    const sites = [...server.sites].sort((a, b) => siteRank(a) - siteRank(b) || a.name.localeCompare(b.name));
    const count = (state: string) => sites.filter((site) => siteCellState(site) === state).length;
    const users = new Set(server.hosted?.map((link) => link.site_id)).size;
    const measured = [server.cpu_percent, server.mem_used_percent, server.disk_used_percent].some(
        (percent) => typeof percent === 'number',
    );
    return (
        <Card as="article" aria-labelledby="only-server" className="flex flex-col overflow-hidden">
            <header className="flex flex-wrap items-center gap-x-4 gap-y-3 px-4 py-3.5">
                <div className="flex min-w-0 flex-[1_1_16rem] flex-col gap-1.5">
                    <div className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1">
                        <h2
                            id="only-server"
                            className="min-w-0 text-[16px] leading-6 font-semibold text-fg [overflow-wrap:anywhere]"
                        >
                            <Link href={href} className="tap-compact hover:underline">
                                {server.name}
                            </Link>
                        </h2>
                        <StateWord tone={look.tone} label={look.label} />
                    </div>
                    <div className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1.5 text-[12px] text-fg-muted">
                        <RoleChip role={server.role} />
                        {size && <span className="nums">{size}</span>}
                        <ServerAddress ip={server.ip_address} />
                        {place?.country && (
                            <span className="inline-flex items-center gap-1.5">
                                <Flag country={place.country} />
                                {place.name}
                            </span>
                        )}
                        {providerName(server.provider) && <ProviderChip provider={server.provider} />}
                    </div>
                </div>
                <Button href={href} variant="default" className="max-sm:w-full">
                    Open the server
                </Button>
            </header>
            {Boolean(server.open_alerts?.length) && (
                <p className="border-t border-attention-line bg-attention-muted px-4 py-2 text-[12.5px] font-medium text-attention-fg">
                    Open alerts · {server.open_alerts?.join(' · ')}
                </p>
            )}
            <div className="grid flex-1 grid-cols-1 border-t border-line lg:grid-cols-2">
                {server.unreachable_since ? (
                    <div className="flex flex-col justify-center gap-1 bg-danger-muted px-4 py-4 text-[12.5px] text-danger-fg">
                        <strong className="font-semibold">
                            <Time at={server.unreachable_since} mode="date" prefix="Unreachable since " />
                        </strong>
                        <p className="[overflow-wrap:anywhere]">{server.metrics_error}</p>
                    </div>
                ) : (
                    <>
                        <ServerUsage
                            server={server}
                            beside
                            rowClassName="px-4 py-3 max-sm:px-2.5 max-sm:first:pl-4 max-sm:last:pr-4"
                            className={cn(!measured && 'max-sm:hidden')}
                        />
                        {!measured && (
                            <p className="px-4 py-3 text-ui text-fg-muted sm:hidden">
                                CPU, memory and disk are not measured yet.
                            </p>
                        )}
                    </>
                )}
                <div className="flex min-w-0 flex-col border-line max-lg:border-t lg:border-l">
                    {server.role === 'database' ? (
                        <p className="flex flex-1 items-center gap-3 px-4 py-4 text-ui text-fg-muted">
                            <Icon name="database" size={20} className="shrink-0 text-fg-2" />
                            <span>
                                <b className="font-medium text-fg">{plural(server.database_count ?? 0, 'database')}</b>
                                {users > 0 && ` for ${plural(users, 'site')}`}
                            </span>
                        </p>
                    ) : sites.length === 0 ? (
                        <p className="flex flex-1 items-center px-4 py-4 text-ui text-fg-muted">
                            No sites on this server yet.
                        </p>
                    ) : (
                        <>
                            {sites.length > NAMED && (
                                <div className="border-b border-line-muted px-4 py-3">
                                    <SegBar
                                        label={`Sites on ${server.name}`}
                                        className="gap-2"
                                        segments={[
                                            { key: 'bad', label: 'Down', value: count('bad'), tone: 'bad' },
                                            { key: 'warn', label: 'Slow', value: count('warn'), tone: 'warn' },
                                            {
                                                key: 'failed',
                                                label: 'Deploy failed',
                                                value: count('failed'),
                                                tone: 'warn',
                                            },
                                            { key: 'info', label: 'Deploying', value: count('info'), tone: 'info' },
                                            { key: 'ok', label: 'Healthy', value: count('ok'), tone: 'ok' },
                                            { key: 'off', label: 'No data', value: count('off'), tone: 'off' },
                                        ]}
                                    />
                                </div>
                            )}
                            <ul className="rows-inset flex-1 divide-y">
                                {sites.slice(0, NAMED).map((site) => (
                                    <RackUnit key={site.id} site={site} />
                                ))}
                            </ul>
                            {sites.length > NAMED && (
                                <Link
                                    href={`${href}/sites`}
                                    className="focus-inset flex min-h-10 items-center border-t border-line-muted px-4 text-[12px] text-fg-muted hover:bg-hover hover:text-fg"
                                >
                                    See all {formatNumber(sites.length)} sites
                                </Link>
                            )}
                        </>
                    )}
                </div>
            </div>
            <ServerFoot server={server} className="border-t border-line px-4 py-2.5" />
        </Card>
    );
}
