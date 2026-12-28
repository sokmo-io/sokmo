import { Tip } from '@/components/Tip';
import { Link, router, useHttp, usePage } from '@inertiajs/react';
import { useMemo, useState } from 'react';

import { useNow } from '@/hooks/useNow';
import { useRoomy } from '@/hooks/useWide';
import { usePermissions } from '@/hooks/usePermissions';
import type { Selection } from '@/hooks/useSelection';
import { cn } from '@/lib/cn';
import {
    formatDiskUse,
    formatDuration,
    formatMemoryUse,
    formatLatency,
    formatNumber,
    formatPercent,
    formatServerSize,
    plural,
    formatDateTime,
    shortAgo,
    shortSha,
} from '@/lib/format';
import { placeOf } from '@/lib/places';
import { handoff, type InstallCommand } from '@/lib/installCommand';
import { Icon } from '@/components/Icon';
import { RoleChip } from '@/components/ServerRole';
import { countSites, listedLook, listedLooks, listedOf } from '@/lib/serverState';
import { cellLabel, cellTone, siteCellState, siteRank } from '@/lib/siteState';
import { lookFor, provisionLabels, runtimeLabel, siteStatus, tidyNote, type Tone } from '@/lib/status';
import type { PublicId, ServerSummary, SiteUnit } from '@/types/models';
import type { Project } from '@/types/shared';

import { Button } from './Button';
import { SegBar, type Cell, type CellState } from './charts';
import { Checkbox } from './Checkbox';
import { ProviderChip, ProviderMark, providerName } from './icons/Chips';
import { Flag } from './icons/Flag';
import { meterTone, MiniMeter } from './Meters';
import { ServerUpdatesNote } from './ServerUpdates';
import { Skeleton } from './Skeleton';
import { SiteKind, SiteMark, SiteTile } from './SiteMark';
import { Time } from './Time';
import { Unknown } from './Unknown';
import { knownAddress, ServerAddress } from './ServerAddress';

export type RackServer = ServerSummary & { sites: SiteUnit[] };

/** Each server with its own sites. A page gets the two apart, so that it can ask for the sites that changed. */
export function useRack(servers: ServerSummary[], sites: SiteUnit[]): RackServer[] {
    return useMemo(() => {
        const own = new Map<PublicId | undefined, SiteUnit[]>();
        for (const site of sites) {
            const list = own.get(site.server_id);
            if (list) list.push(site);
            else own.set(site.server_id, [site]);
        }
        return servers.map((server) => {
            const here = own.get(server.id) ?? [];
            // The sites come more often than the servers, so they are counted here.
            const marks = { disk_almost_full: false, ...server.marks, ...countSites(here) };
            return { ...server, marks, sites: here };
        });
    }, [servers, sites]);
}

function unitNote(site: SiteUnit): string {
    if (site.note) {
        return tidyNote(site.note);
    }
    return [runtimeLabel[site.runtime] ?? site.runtime, shortSha(site.release_sha)].filter(Boolean).join(' · ');
}

/** One site as a cell for a CellGrid. */
export function siteCell(site: SiteUnit): Cell {
    const state = siteCellState(site);
    const detail =
        site.status === 'down' || site.status === 'deploying'
            ? [unitNote(site), site.note && site.deployed_at && shortAgo(site.deployed_at)].filter(Boolean).join(' · ')
            : site.status === 'waiting'
              ? 'waiting for a first deploy'
              : site.status === 'unchecked' && site.checked_at
                ? `last check ${shortAgo(site.checked_at)} ago`
                : typeof site.response_ms === 'number'
                  ? formatLatency(site.response_ms)
                  : '';
    return {
        id: site.id,
        name: site.name,
        domain: site.domain,
        state,
        stateLabel: cellLabel[state],
        detail,
        href: `/sites/${site.id}`,
        mark: <SiteMark site={site} />,
    };
}

const toneText: Record<Tone, string> = {
    ok: 'text-success-fg',
    warn: 'text-attention-fg',
    bad: 'text-danger-fg',
    info: 'text-info-fg',
    done: 'text-done-fg',
    neutral: 'text-fg-muted',
};

const toneDot: Record<Tone, string> = {
    ok: 'bg-success-fg',
    warn: 'bg-attention-fg',
    bad: 'bg-danger-fg',
    info: 'bg-info-fg',
    done: 'bg-done-fg',
    neutral: 'bg-fg-subtle',
};

/** When a site that is not checked any more was checked last. */
export function LastCheck({ at }: { at: string }) {
    return (
        <span title={`Last check: ${formatDateTime(at)}`} className="whitespace-nowrap text-fg-muted">
            <span className="sr-only">last check </span>
            {shortAgo(at)} ago
        </span>
    );
}

/** A state as a coloured dot and its word, e.g. "● Down". */
export function StateWord({ tone, label, className }: { tone: Tone; label: string; className?: string }) {
    return (
        <span
            className={cn(
                'inline-flex shrink-0 items-center gap-1.5 text-[12px] font-medium',
                toneText[tone],
                className,
            )}
        >
            <i aria-hidden="true" className={cn('size-1.5 shrink-0 rounded-full', toneDot[tone])} />
            {label}
        </span>
    );
}

/**
 * One site as a row inside a panel: its state dot, name, domain, a mono line
 * of detail, and on the right its state in words and response time. Rows
 * take a hover fill; put them in a `divide-y` list inside a Card. On a phone
 * it has two lines, as a row of the list of sites has.
 */
export function RackUnit({ site, server, told }: { site: SiteUnit; server?: string; told?: boolean }) {
    const state = siteCellState(site);
    const label = state === 'warn' || state === 'failed' ? cellLabel[state] : lookFor(siteStatus, site.status).label;
    const noted = !told && Boolean(site.note);
    const measured = site.status !== 'down' && typeof site.response_ms === 'number';
    return (
        <li className="min-w-0 border-line-muted">
            <Link
                href={`/sites/${site.id}`}
                className="focus-inset flex min-h-12 items-center gap-3 px-4 py-2.5 transition-colors duration-100 hover:bg-hover max-sm:min-h-14"
            >
                <i
                    aria-hidden="true"
                    className={cn('size-[7px] shrink-0 rounded-full max-sm:hidden', toneDot[cellTone[state]])}
                />
                <span className="contents max-sm:hidden">
                    <SiteMark site={site} />
                </span>
                <span className="sm:hidden">
                    <SiteTile site={site} />
                </span>
                <span className="flex min-w-0 flex-auto flex-col gap-0.5">
                    <span className="flex min-w-0 items-center gap-1.5">
                        <span className="truncate text-[13px] font-medium text-fg" title={site.name}>
                            {site.name}
                        </span>
                        <SiteKind site={site} />
                    </span>
                    <span
                        className={cn('truncate text-[12px] text-fg-muted', noted && 'max-sm:hidden')}
                        title={site.domain}
                    >
                        {site.domain}
                    </span>
                    {/* A phone has room for one of the two: what happened, or the domain. */}
                    <span
                        className={cn(
                            'truncate font-mono text-[11px] text-fg-subtle',
                            noted ? 'max-sm:leading-[18px]' : 'max-sm:hidden',
                        )}
                    >
                        {unitNote(told ? { ...site, note: undefined } : site)}
                        {!told && site.note && (
                            <>
                                {' '}
                                <Time at={site.deployed_at} />
                            </>
                        )}
                        {server && ` · ${server}`}
                    </span>
                </span>
                <span className="flex shrink-0 items-center gap-4 max-lg:flex-col max-lg:items-end max-lg:gap-1 max-sm:self-start max-sm:pt-px">
                    <StateWord tone={cellTone[state]} label={label} className={cn(state === 'ok' && 'sm:sr-only')} />
                    <span className={cn('num min-w-14 text-right text-[12px] text-fg-2', !measured && 'max-sm:hidden')}>
                        {/* The time of an error says nothing about how fast the site is. */}
                        {measured ? (
                            formatLatency(site.response_ms!)
                        ) : site.status === 'unchecked' && site.checked_at ? (
                            <LastCheck at={site.checked_at} />
                        ) : (
                            <Unknown label={site.status === 'down' ? 'No answer' : 'No response time yet'} />
                        )}
                    </span>
                </span>
            </Link>
        </li>
    );
}

/**
 * Setup progress as one segment per step: done steps ink, the running one
 * with moving blue stripes, a failed one red, the rest a hairline.
 */
export function SetupBar({
    total,
    done,
    failed = false,
    waits = false,
    className,
}: {
    total: number;
    done: number;
    failed?: boolean;
    waits?: boolean;
    className?: string;
}) {
    const current = Math.min(done + 1, total);
    const label =
        done >= total
            ? `All ${total} steps done`
            : waits
              ? `${done} of ${total} steps done, waiting`
              : `Step ${current} of ${total}${failed ? ' failed' : ', running'}`;
    return (
        <div role="img" aria-label={label} className={cn('flex items-center gap-1', className)}>
            {Array.from({ length: total }, (_, index) => (
                <span
                    key={index}
                    className={cn(
                        'h-[3px] flex-1 rounded-full',
                        index < done
                            ? 'bg-fg-muted'
                            : index === done && !waits
                              ? failed
                                  ? 'bg-danger-fg'
                                  : 'ui-stripes h-1'
                              : 'bg-line',
                    )}
                />
            ))}
        </div>
    );
}

export const serverGrid = 'grid grid-cols-[repeat(auto-fit,minmax(min(100%,19rem),1fr))] gap-2.5 px-4 pt-1 pb-4';
/** Under several projects every card keeps its column, or a project with one server would stretch it. */
const groupGrid = 'grid grid-cols-[repeat(auto-fill,minmax(min(100%,19rem),1fr))] gap-2.5 px-4 pt-1 pb-4';
const bareGrid = 'grid grid-cols-[repeat(auto-fit,minmax(min(100%,19rem),1fr))] gap-3.5';
/** Two rows of two: a row of three would leave the fourth alone. */
const fourGrid = 'grid gap-3.5 sm:grid-cols-2';

const serverRank = (server: RackServer) => listedLooks.findIndex(({ value }) => value === listedOf(server));

/** Servers with a problem first, then the rest by name. */
export function byUrgency(servers: RackServer[]): RackServer[] {
    return [...servers].sort((a, b) => serverRank(a) - serverRank(b) || a.name.localeCompare(b.name));
}

/** A card names this many sites. With more, it shows a count for each state. */
const NAMED_SITES = 3;
/** With so few servers each card is wide, and there is room for more names. */
export const FEW_SERVERS = 4;
const NAMED_OF_FEW = 6;

function SiteLine({ cell }: { cell: Cell }) {
    return (
        <li>
            <Link
                href={cell.href}
                title={[cell.name, cell.domain].filter(Boolean).join(' · ')}
                className="-mx-1.5 flex h-7 items-center gap-2 rounded-md px-1.5 text-[12px] hover:bg-hover max-lg:h-11"
            >
                {cell.mark}
                <span className="min-w-0 flex-1 truncate font-medium text-fg">{cell.name}</span>
                {cell.state === 'ok' ? (
                    <span className="num shrink-0 text-fg-muted">
                        <span className="sr-only">{cell.stateLabel} </span>
                        {cell.detail}
                    </span>
                ) : (
                    <StateWord tone={cellTone[cell.state]} label={cell.stateLabel} />
                )}
            </Link>
        </li>
    );
}

/** The sites of one server in the same height for 3 sites or 300. */
function ServerSites({ server, cells, named }: { server: ServerSummary; cells: Cell[]; named: number }) {
    const sitesHref = sitesOn(server);
    if (cells.length <= named) {
        return (
            <ul>
                {cells.map((cell) => (
                    <SiteLine key={cell.id} cell={cell} />
                ))}
            </ul>
        );
    }
    const count = (state: CellState) => cells.filter((cell) => cell.state === state).length;
    const problems = cells.filter((cell) => ['bad', 'warn', 'failed'].includes(cell.state));
    return (
        <>
            <SegBar
                label={`Sites on ${server.name}`}
                className="gap-2 pt-1.5 pb-1"
                segments={[
                    { key: 'bad', label: 'Down', value: count('bad'), tone: 'bad' },
                    { key: 'warn', label: 'Slow', value: count('warn'), tone: 'warn' },
                    { key: 'failed', label: 'Deploy failed', value: count('failed'), tone: 'warn' },
                    { key: 'info', label: 'Deploying', value: count('info'), tone: 'info' },
                    { key: 'ok', label: 'Healthy', value: count('ok'), tone: 'ok' },
                    { key: 'off', label: 'No data', value: count('off'), tone: 'off' },
                ]}
            />
            <ul>
                {problems.slice(0, 1).map((cell) => (
                    <SiteLine key={cell.id} cell={cell} />
                ))}
                <li>
                    <Link
                        href={sitesHref}
                        className="flex h-7 items-center text-[12px] text-fg-muted hover:text-fg hover:underline max-lg:h-11"
                    >
                        See all {formatNumber(cells.length)} sites
                    </Link>
                </li>
            </ul>
        </>
    );
}

const sitesOn = (server: ServerSummary) => `/sites?server=${encodeURIComponent(server.name)}`;

/**
 * A server as a card (direction E): state dot, mono name and site count; its
 * size and address; its role and provider; CPU, memory and disk as level
 * bars; its sites; when it was measured and its agent. The parts keep their
 * place on every card, so a row of cards lines up. What stops a server from
 * being measured (unreachable, setting up, failed) takes the place of the bars.
 */
export function ServerCard({
    server,
    as: Component = 'li',
    className,
    selection,
    few = false,
    ...keys
}: {
    server: RackServer;
    /** It has only one or two others beside it. */
    few?: boolean;
    selection?: Selection;
    as?: 'li' | 'article';
    className?: string;
} & Record<string, unknown>) {
    const sitesHref = sitesOn(server);
    const failed = server.status === 'failed';
    const waiting = server.status === 'waiting';
    const settingUp = server.status === 'provisioning';
    const own = [...server.sites].sort(
        (a, b) => siteRank(a) - siteRank(b) || a.name.localeCompare(b.name) || a.domain.localeCompare(b.domain),
    );
    const total = provisionLabels.length;
    const done = Math.min(Math.max(server.provision_step, 0), total);
    const readings = [server.cpu_percent, server.mem_used_percent, server.disk_used_percent];
    const allMeasured = readings.every((v) => typeof v === 'number');
    const cells = own.map((site) => siteCell(site));
    const users = new Set(server.hosted?.map((link) => link.site_id)).size;
    const state = listedLook(server);
    const stateText = waiting ? 'Waiting for setup' : state.label;
    const provider = providerName(server.provider);
    const place = placeOf(server.provider, server.region);
    const size = formatServerSize(server.size_label);
    const step = provisionLabels[Math.min(done, total - 1)];
    const bad = failed || Boolean(server.unreachable_since);
    const onPage = few && !bad;

    return (
        <Component
            {...keys}
            className={cn(
                'kbd-row ui-lift @container relative flex min-w-0 flex-col rounded-lg px-[13px] py-3',
                // One of a few stands on the page like any card; in a group it is a step lighter than the group.
                bad
                    ? cn('border border-danger-line', few ? 'bg-panel' : 'bg-subtle')
                    : onPage
                      ? 'card-face hover:border-line-strong'
                      : 'border border-line bg-subtle hover:border-line-strong',
                // Ticking takes the whole card, so its links rest.
                selection?.on &&
                    cn(
                        'has-checked:border-accent-line [&_.z-10]:pointer-events-none [&_a]:pointer-events-none',
                        onPage ? 'has-checked:tint-chosen' : 'has-checked:bg-accent-muted',
                    ),
                className,
            )}
        >
            <div className="flex min-w-0 items-center gap-2">
                {selection?.on && (
                    <Checkbox
                        id={`pick-${server.id}`}
                        checked={selection.chosen.has(server.id)}
                        onCheckedChange={() => selection.toggle(server.id)}
                        aria-label={server.name}
                    />
                )}
                <Tip text={stateText}>
                    <Link
                        href={`/servers/${server.id}`}
                        aria-label={`${server.name} status`}
                        className={cn(
                            'tap-compact relative z-10 size-[7px] shrink-0 rounded-full max-lg:pointer-events-none pointer-coarse:pointer-events-none',
                            toneDot[state.tone],
                        )}
                    />
                </Tip>
                {selection?.on ? (
                    <label
                        htmlFor={`pick-${server.id}`}
                        className="stretch-link min-w-0 cursor-pointer font-mono text-[12.5px] font-medium text-fg lg:truncate"
                    >
                        {server.name}
                    </label>
                ) : (
                    <Link
                        href={`/servers/${server.id}`}
                        className="stretch-link min-w-0 lg:truncate font-mono text-[12.5px] font-medium text-fg"
                        title={server.name}
                    >
                        {server.name}
                        {/* Kept at the card's left: after a long name it would widen the page. */}
                        <span className="sr-only left-0">, {stateText}</span>
                    </Link>
                )}
                <span className="num ml-auto shrink-0 text-[11px] text-fg-subtle">
                    {server.role === 'database' ? (
                        <>Databases · {formatNumber(server.database_count)}</>
                    ) : own.length > 0 ? (
                        <Link href={sitesHref} className="tap-compact relative z-10 hover:text-fg hover:underline">
                            {plural(own.length, 'site')}
                        </Link>
                    ) : (
                        plural(0, 'site')
                    )}
                </span>
            </div>
            <p className="mt-[3px] flex min-w-0 flex-wrap items-center gap-x-1.5 font-mono text-[11px] text-fg-subtle">
                {size && <span>{knownAddress(server.ip_address) ? `${size} ·` : size}</span>}
                <ServerAddress ip={server.ip_address} />
            </p>
            <div className="mt-2 flex min-w-0 flex-wrap items-center justify-between gap-2 text-[11px] text-fg-subtle">
                <RoleChip role={server.role} />
                {server.status === 'ready' && !server.unreachable_since && (
                    <span className="touch-only shrink-0">{stateText}</span>
                )}
                {provider && (
                    <span className="inline-flex items-center gap-2">
                        {place?.country && (
                            <span title={place.name} className="inline-flex">
                                <Flag country={place.country} />
                                <span className="sr-only">{place.name}</span>
                            </span>
                        )}
                        <ProviderChip provider={server.provider} />
                    </span>
                )}
            </div>
            {/* A draft has nothing to measure or host yet: its status line is the whole card. */}
            {waiting ? (
                <div className="mt-2.5 rounded-md bg-raised px-2.5 py-2 text-[12px] text-fg-2">
                    {server.droplet_state ? (
                        server.droplet_state === 'failed' ? (
                            'The droplet is not ready'
                        ) : (
                            'Creating the droplet…'
                        )
                    ) : server.command_expires_at ? (
                        <DraftStatus id={server.id} expiresAt={server.command_expires_at} />
                    ) : (
                        'Waiting for setup'
                    )}
                </div>
            ) : (
                <>
                    <div className="mt-3 flex min-h-[62px] flex-col justify-center gap-[7px]">
                        {server.unreachable_since ? (
                            <div className="text-[12px] text-danger-fg">
                                <strong>
                                    <Time at={server.unreachable_since} mode="date" prefix="Unreachable since " />
                                </strong>
                                <p className="line-clamp-2 [overflow-wrap:anywhere]" title={server.metrics_error}>
                                    {server.metrics_error}
                                </p>
                            </div>
                        ) : failed || settingUp ? (
                            <>
                                <p
                                    className={cn(
                                        'rounded-md px-2.5 py-2 text-[12px]',
                                        failed ? 'bg-danger-muted text-danger-fg' : 'bg-info-muted text-info-fg',
                                    )}
                                >
                                    {failed ? 'Setup failed at' : 'Setting up ·'} step {Math.min(done + 1, total)}/
                                    {total} · {step}
                                </p>
                                <SetupBar total={total} done={done} failed={failed} />
                            </>
                        ) : (
                            <>
                                <MiniMeter
                                    href={`/servers/${server.id}`}
                                    label="CPU"
                                    icon="cpu"
                                    percent={server.cpu_percent}
                                    amount={server.cpus ? `${formatNumber(server.cpus)} vCPU` : undefined}
                                />
                                <MiniMeter
                                    href={`/servers/${server.id}`}
                                    label="MEM"
                                    icon="memory"
                                    percent={server.mem_used_percent}
                                    amount={server.mem_bytes ? formatMemoryUse(server.mem_bytes) : undefined}
                                />
                                <MiniMeter
                                    href={`/servers/${server.id}`}
                                    label="DISK"
                                    icon="disk"
                                    percent={server.disk_used_percent}
                                    amount={server.disk_bytes ? formatDiskUse(server.disk_bytes) : undefined}
                                />
                                {!allMeasured && (
                                    <p className="touch-only text-[11px] text-fg-muted">A dash means no measurement.</p>
                                )}
                            </>
                        )}
                    </div>
                    <div className="relative z-10 mt-3 border-t border-line pt-1.5 text-[12px]">
                        {Boolean(server.open_alerts?.length) && (
                            <p className="flex min-h-7 items-center font-medium text-attention-fg">
                                Open alerts · {server.open_alerts?.join(' · ')}
                            </p>
                        )}
                        {server.role === 'database' ? (
                            <p className="flex h-7 items-center gap-2 text-fg-muted">
                                <Icon name="database" size={16} className="text-fg-2" />
                                <span className="flex-1 font-medium text-fg">
                                    {plural(server.database_count ?? 0, 'database')}
                                </span>
                                {users > 0 && `used by ${plural(users, 'site')}`}
                            </p>
                        ) : cells.length > 0 ? (
                            <ServerSites server={server} cells={cells} named={few ? NAMED_OF_FEW : NAMED_SITES} />
                        ) : settingUp ? (
                            <p className="flex h-7 items-center gap-2">
                                <span className="sr-only">Sites can move in once it is set up.</span>
                                <Skeleton className="size-4" />
                                <Skeleton className="w-28" />
                                <Skeleton className="ml-auto w-10" />
                            </p>
                        ) : (
                            <p className="flex h-7 items-center text-fg-subtle">
                                {server.status === 'ready' ? 'No sites yet.' : 'Sites can move in once it is set up.'}
                            </p>
                        )}
                    </div>
                    <ServerFoot server={server} className="mt-auto pt-2.5" />
                </>
            )}
        </Component>
    );
}

/** When the server was measured, what waits on it, and its agent. */
export function ServerFoot({ server, className }: { server: ServerSummary; className?: string }) {
    const readings = [server.cpu_percent, server.mem_used_percent, server.disk_used_percent];
    const measured = readings.some((v) => typeof v === 'number');
    return (
        <div className={cn('flex flex-wrap justify-between gap-x-2 font-mono text-[10.5px] text-fg-subtle', className)}>
            <span>
                {measured && server.metrics_at ? (
                    <Time at={server.metrics_at} prefix="measured " />
                ) : server.status === 'failed' || server.unreachable_since ? (
                    'no metrics'
                ) : server.status === 'provisioning' ? (
                    <>
                        <span className="sr-only">not measured yet</span>
                        <Skeleton className="w-24" />
                    </>
                ) : (
                    'not measured yet'
                )}
            </span>
            {server.reboot_required && (
                <span
                    className="text-attention-fg"
                    title="Some updates work fully only after a restart. Open the server and press Updates."
                >
                    needs a restart
                </span>
            )}
            {/* A restart of the server restarts its programs too. */}
            {!(server.reboot_required && server.updates === 'old_files') && <ServerUpdatesNote note={server.updates} />}
            {server.agent_version && (
                <span
                    className={cn(server.agent_needs_attention && 'text-attention-fg')}
                    title={
                        server.agent_needs_attention
                            ? 'sokmo-agent needs attention: open the server to see why.'
                            : 'sokmo-agent on this server, kept current automatically.'
                    }
                >
                    agent {server.agent_version}
                    {server.agent_needs_attention && <span className="sr-only"> needs attention</span>}
                </span>
            )}
        </div>
    );
}

function DraftStatus({ id, expiresAt }: { id: string; expiresAt: string }) {
    const now = useNow(10000);
    const { manage } = usePermissions();
    const minutes = Math.ceil((Date.parse(expiresAt) - now) / 60000);
    if (minutes > 0) return <>Waiting for the command · expires in {formatDuration(minutes * 60000)}</>;

    return (
        <div className="flex flex-wrap items-center gap-2">
            <span>Command expired · removed after 24 hours</span>
            {manage && <RenewCommand id={id} />}
        </div>
    );
}

function RenewCommand({ id }: { id: string }) {
    const form = useHttp<Record<string, never>, InstallCommand>({});
    const [error, setError] = useState(false);

    async function renew() {
        setError(false);
        try {
            const command = await form.post(`/servers/${id}/connect`);
            if (!command) return;
            handoff(command);
            router.visit(`/servers/${command.id}`);
        } catch {
            setError(true);
        }
    }

    return (
        <>
            <Button size="sm" className="relative z-10" loading={form.processing} onClick={renew}>
                Get a new command
            </Button>
            {error && <span role="alert">Couldn’t get a new command. Reload the page and try again.</span>}
        </>
    );
}

interface ServerGroup {
    project?: Project;
    servers: RackServer[];
    start: number;
}

/** The servers under their projects. One list for a team with one project, or when `byProject` is false. */
export function useServerGroups(servers: RackServer[], byProject = true): ServerGroup[] {
    const { projects = [] } = usePage().props;
    if (projects.length < 2 || !byProject) return [{ servers, start: 0 }];
    const groups = new Map<string | undefined, RackServer[]>();
    for (const server of servers) {
        const group = groups.get(server.project_id) ?? [];
        group.push(server);
        groups.set(server.project_id, group);
    }
    let start = 0;
    return Array.from(groups, ([id, items]) => {
        const group = { project: projects.find((project) => project.id === id), servers: items, start };
        start += items.length;
        return group;
    });
}

/** More about the state of a server, in a few words. */
export function ServerNote({ server }: { server: ServerSummary }) {
    const warn = 'text-[11.5px] text-attention-fg';
    if (server.unreachable_since) {
        return (
            <span className="text-[11.5px] text-fg-muted" title={server.metrics_error}>
                <Time at={server.unreachable_since} mode="short" prefix="for " />
            </span>
        );
    }
    if (server.status === 'failed' || server.status === 'provisioning') {
        const total = provisionLabels.length;
        const step = Math.min(Math.max(server.provision_step, 0) + 1, total);
        return (
            <span className="num text-[11.5px] text-fg-muted">
                step {step} of {total}
            </span>
        );
    }
    if (server.status !== 'ready') return null;
    const state = listedOf(server);
    if (state === 'alerts') return <span className={warn}>{server.open_alerts?.join(' · ')}</span>;
    if (state === 'look') {
        const { slow = 0, failed = 0 } = server.marks ?? {};
        const words = [slow > 0 && `${formatNumber(slow)} slow`, failed > 0 && `${formatNumber(failed)} failed`];
        return (
            <span className={warn} title={failed > 0 ? 'Failed: the last deploy' : undefined}>
                {words.filter(Boolean).join(' · ')}
            </span>
        );
    }
    if (server.reboot_required) return <span className={warn}>Needs a restart</span>;
    return server.agent_needs_attention ? <span className={warn}>Agent needs a look</span> : null;
}

const levelTone = { ok: 'text-fg-2', warn: 'text-attention-fg', bad: 'text-danger-fg', neutral: 'text-fg-subtle' };

/** CPU, memory and disk beside each other. Nothing that was not measured. */
function Levels({ server }: { server: ServerSummary }) {
    const levels = [
        ['CPU', server.cpu_percent],
        ['Mem', server.mem_used_percent],
        ['Disk', server.disk_used_percent],
    ] as const;
    const known = levels.filter(([, percent]) => typeof percent === 'number');
    if (known.length === 0) {
        // Said once: the state tells of readings that stopped, and the page of the server of the rest.
        return listedOf(server) === 'ready' ? <span className="shrink-0 text-fg-subtle">Not measured yet</span> : null;
    }
    return (
        <span className="nums flex shrink-0 gap-2">
            {known.map(([label, percent]) => (
                <span
                    key={label}
                    // The narrowest phones have room for two. The processor is the one that changes by the minute.
                    className={cn('whitespace-nowrap text-fg-muted', label === 'CPU' && 'max-[359px]:hidden')}
                >
                    {label} <span className={levelTone[meterTone(Math.round(percent!))]}>{formatPercent(percent)}</span>
                </span>
            ))}
        </span>
    );
}

/** A server in a list on a phone: two lines. Its page has the rest. */
export function PhoneServer({
    server,
    sites,
    picked,
    onPick,
    ...keys
}: {
    server: ServerSummary;
    sites: { total: number; down: number };
    /** Whether it is chosen, while the list is choosing. */
    picked?: boolean;
    onPick?: (id: PublicId) => void;
    'data-kbd-active'?: true;
    ref?: (node: HTMLElement | null) => void;
}) {
    const state = listedLook(server);
    const name = 'stretch-link min-w-0 truncate text-[13px] font-medium text-fg';
    const count =
        server.role === 'database' ? plural(server.database_count ?? 0, 'database') : plural(sites.total, 'site');
    const measures = server.status === 'ready' && !server.unreachable_since;
    const listed = listedOf(server);
    // Beside its levels a server has room for its sites and what is wrong with them. The rest is a mark.
    const noted = listed === 'alerts' || listed === 'look';
    const waits = server.reboot_required
        ? 'Needs a restart'
        : server.agent_needs_attention
          ? 'Agent needs a look'
          : null;
    return (
        <li
            {...keys}
            data-row=""
            className="kbd-row relative flex min-h-14 items-center gap-3 px-4 py-2.5 transition-colors duration-100 hover:bg-hover has-checked:bg-accent-muted"
        >
            <span className="grid size-7 shrink-0 place-items-center rounded-md border border-line bg-sunken has-[input,button]:border-transparent has-[input,button]:bg-transparent">
                {picked === undefined ? (
                    <ProviderMark provider={server.provider} size={16} />
                ) : (
                    <Checkbox id={`pick-${server.id}`} checked={picked} onCheckedChange={() => onPick?.(server.id)} />
                )}
            </span>
            <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                <span className="flex items-center justify-between gap-3">
                    {picked === undefined ? (
                        <Link href={`/servers/${server.id}`} title={server.name} className={name}>
                            {server.name}
                        </Link>
                    ) : (
                        <label htmlFor={`pick-${server.id}`} className={cn(name, 'cursor-pointer')}>
                            {server.name}
                        </label>
                    )}
                    <StateWord
                        tone={state.tone}
                        label={server.status === 'waiting' ? 'Waiting for setup' : state.label}
                    />
                </span>
                <span className="flex items-center justify-between gap-3 text-[11.5px] leading-[18px] text-fg-muted">
                    <span className="min-w-0 truncate" title={count}>
                        {sites.down > 0 && (
                            <span className="nums text-danger-fg">{formatNumber(sites.down)} down · </span>
                        )}
                        {noted && (
                            <>
                                <ServerNote server={server} /> ·{' '}
                            </>
                        )}
                        <span className="nums">{count}</span>
                    </span>
                    {measures ? (
                        <span className="flex shrink-0 items-center gap-2">
                            {waits && !noted && (
                                <span title={waits} className="text-attention-fg">
                                    <Icon name={server.reboot_required ? 'restart' : 'agent'} size={14} />
                                    <span className="sr-only">{waits}</span>
                                </span>
                            )}
                            <Levels server={server} />
                        </span>
                    ) : (
                        <span className="shrink-0">
                            <ServerNote server={server} />
                        </span>
                    )}
                </span>
            </span>
        </li>
    );
}

export function ServerGroups({
    groups,
    rowProps,
    offset,
    selection,
    few,
}: {
    groups: ServerGroup[];
    /** A few servers stand on the page itself, without a card around them. */
    few?: boolean;
    /** The cards can be ticked. */
    selection?: Selection;
    rowProps: ReturnType<typeof import('@/hooks/useHotkeys').useListNav>['rowProps'];
    offset: number;
}) {
    const roomy = useRoomy();
    return groups.map(({ project, servers, start }) => (
        <div key={start}>
            {project && (
                <h3 className="px-4 pt-4 text-ui font-semibold text-fg-2 [overflow-wrap:anywhere]">
                    <Link
                        href={`/projects/${project.id}`}
                        className="tap-compact relative z-10 hover:text-fg hover:underline"
                    >
                        {project.name}
                    </Link>
                </h3>
            )}
            <ul
                className={
                    !roomy
                        ? cn('divide-y divide-line-muted', few && 'plane')
                        : few
                          ? servers.length === 4
                              ? fourGrid
                              : bareGrid
                          : groups.length > 1
                            ? groupGrid
                            : serverGrid
                }
            >
                {servers.map((server, i) =>
                    roomy ? (
                        <ServerCard
                            key={server.id}
                            server={server}
                            selection={selection}
                            few={few}
                            {...rowProps(offset + start + i)}
                        />
                    ) : (
                        <PhoneServer
                            key={server.id}
                            server={server}
                            sites={{ total: server.sites.length, down: server.marks?.down ?? 0 }}
                            picked={selection?.on ? selection.chosen.has(server.id) : undefined}
                            onPick={selection?.toggle}
                            {...rowProps(offset + start + i)}
                        />
                    ),
                )}
            </ul>
        </div>
    ));
}
