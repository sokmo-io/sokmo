import { Tip } from '@/components/Tip';
import { Link, router, useHttp, usePage } from '@inertiajs/react';
import { useMemo, useState } from 'react';

import { useInProject } from '@/hooks/useInProject';
import { useNow } from '@/hooks/useNow';
import { usePermissions } from '@/hooks/usePermissions';
import type { Selection } from '@/hooks/useSelection';
import { cn } from '@/lib/cn';
import {
    formatDiskUse,
    formatDuration,
    formatMemoryUse,
    formatLatency,
    formatNumber,
    formatServerSize,
    plural,
    shortAgo,
    shortSha,
} from '@/lib/format';
import { handoff, type InstallCommand } from '@/lib/installCommand';
import { Icon } from '@/components/Icon';
import { RoleChip } from '@/components/ServerRole';
import { lookFor, provisionLabels, runtimeLabel, siteStatus, tidyNote, type Tone } from '@/lib/status';
import type { PublicId, ServerSummary, SiteUnit } from '@/types/models';
import type { Project } from '@/types/shared';

import { Button } from './Button';
import { SegBar, type Cell, type CellState } from './charts';
import { Checkbox } from './Checkbox';
import { ProviderChip, providerName } from './icons/Chips';
import { MiniMeter } from './Meters';
import { ServerUpdatesNote } from './ServerUpdates';
import { SiteMark } from './SiteMark';
import { Time } from './Time';
import { Unknown } from './Unknown';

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
        return servers.map((server) => ({ ...server, sites: own.get(server.id) ?? [] }));
    }, [servers, sites]);
}

/** A site answering slower than this is "slow" (amber). */
export const SLOW_MS = 500;

const statusRank: Record<string, number> = { down: 0, deploying: 1, waiting: 2, up: 3 };

/** Problems first: down, deploying, waiting, then up. */
export function siteRank(site: SiteUnit): number {
    return statusRank[site.status] ?? 2;
}

/** A site's cell colour: down red, deploying blue, waiting graphite, slow amber, else healthy. */
export function siteCellState(site: Pick<SiteUnit, 'status' | 'response_ms'>): CellState {
    switch (site.status) {
        case 'down':
            return 'bad';
        case 'deploying':
            return 'info';
        case 'waiting':
            return 'off';
        default:
            return typeof site.response_ms === 'number' && site.response_ms >= SLOW_MS ? 'warn' : 'ok';
    }
}

export const cellLabel: Record<CellState, string> = {
    ok: 'Healthy',
    warn: 'Slow',
    info: 'Deploying',
    bad: 'Down',
    off: 'No data',
};

/** The tone of each cell state, for dots and words beside a cell. */
export const cellTone: Record<CellState, Tone> = {
    ok: 'ok',
    warn: 'warn',
    info: 'info',
    bad: 'bad',
    off: 'neutral',
};

function unitNote(site: SiteUnit): string {
    if (site.note) {
        return tidyNote(site.note);
    }
    return [runtimeLabel[site.runtime] ?? site.runtime, shortSha(site.release_sha)].filter(Boolean).join(' · ');
}

/** One site as a cell for a CellGrid. */
export function siteCell(site: SiteUnit, place?: string): Cell {
    const state = siteCellState(site);
    const detail =
        site.status === 'down' || site.status === 'deploying'
            ? [unitNote(site), site.note && site.deployed_at && shortAgo(site.deployed_at)].filter(Boolean).join(' · ')
            : site.status === 'waiting'
              ? 'waiting for a first deploy'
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
        place,
        href: `/sites/${site.id}`,
        mark: <SiteMark site={site} />,
        stamp: site.checked_at ?? null,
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
 * take a hover fill; put them in a `divide-y` list inside a Card.
 */
export function RackUnit({ site, server }: { site: SiteUnit; server?: string }) {
    const state = siteCellState(site);
    const look = lookFor(siteStatus, site.status);
    const label = state === 'warn' ? 'Slow' : look.label;
    return (
        <li className="min-w-0 border-line-muted">
            <Link
                href={`/sites/${site.id}`}
                className="focus-inset flex min-h-12 items-center gap-3 px-4 py-2.5 transition-colors duration-100 hover:bg-hover"
            >
                <i aria-hidden="true" className={cn('size-[7px] shrink-0 rounded-full', toneDot[cellTone[state]])} />
                <SiteMark site={site} />
                <span className="flex min-w-0 flex-auto flex-col gap-0.5">
                    <span className="truncate text-[13px] font-medium text-fg" title={site.name}>
                        {site.name}
                    </span>
                    <span className="truncate text-[12px] text-fg-muted" title={site.domain}>
                        {site.domain}
                    </span>
                    <span className="truncate font-mono text-[11px] text-fg-subtle">
                        {unitNote(site)}
                        {site.note && (
                            <>
                                {' '}
                                <Time at={site.deployed_at} />
                            </>
                        )}
                        {server && ` · ${server}`}
                    </span>
                </span>
                <span className="flex shrink-0 items-center gap-4 max-lg:flex-col max-lg:items-end max-lg:gap-1">
                    {site.status !== 'up' || state === 'warn' ? (
                        <StateWord tone={cellTone[state]} label={label} />
                    ) : (
                        <span className="sr-only">{label}</span>
                    )}
                    <span className="num w-14 text-right text-[12px] text-fg-2">
                        {typeof site.response_ms === 'number' ? (
                            formatLatency(site.response_ms)
                        ) : (
                            <Unknown label="No response time yet" />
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
    className,
}: {
    total: number;
    done: number;
    failed?: boolean;
    className?: string;
}) {
    const current = Math.min(done + 1, total);
    const label =
        done >= total ? `All ${total} steps done` : `Step ${current} of ${total}${failed ? ' failed' : ', running'}`;
    return (
        <div role="img" aria-label={label} className={cn('flex items-center gap-1', className)}>
            {Array.from({ length: total }, (_, index) => (
                <span
                    key={index}
                    className={cn(
                        'h-[3px] flex-1 rounded-full',
                        index < done
                            ? 'bg-fg-muted'
                            : index === done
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

export function SiteHealthRows({ cells, highlight }: { cells: Cell[]; highlight?: string | null }) {
    return (
        <ul className="divide-y divide-line-muted border-t border-line">
            {cells.map((cell) => (
                <li key={cell.id}>
                    <Link
                        href={cell.href}
                        className={cn(
                            'flex min-h-11 items-center gap-3 rounded-sm py-2 text-[12px] hover:bg-hover',
                            highlight === cell.id && 'bg-hover',
                        )}
                    >
                        {cell.mark}
                        <div className="min-w-0 flex-1 [overflow-wrap:anywhere]">
                            <span className="block truncate font-medium" title={cell.name}>
                                {cell.name}
                            </span>
                            <p className="truncate text-fg-muted" title={cell.domain}>
                                {[cell.domain, cell.place].filter(Boolean).join(' · ')}
                            </p>
                        </div>
                        <div className="flex shrink-0 flex-col-reverse items-end text-right">
                            <span className="num text-fg-muted">{cell.detail}</span>
                            <span className={cn('font-medium', toneText[cellTone[cell.state]])}>{cell.stateLabel}</span>
                        </div>
                    </Link>
                </li>
            ))}
        </ul>
    );
}

export const serverGrid = 'grid grid-cols-[repeat(auto-fit,minmax(min(100%,19rem),1fr))] gap-2.5 px-4 pt-1 pb-4';

function serverRank(server: RackServer): number {
    if (server.unreachable_since) return 0;
    if (server.status === 'failed') return 1;
    if (server.sites.some((site) => site.status === 'down')) return 2;
    if (server.open_alerts?.length) return 3;
    if (server.status === 'provisioning') return 4;
    return server.status === 'waiting' ? 5 : 6;
}

/** Servers with a problem first, then the rest by name. */
export function byUrgency(servers: RackServer[]): RackServer[] {
    return [...servers].sort((a, b) => serverRank(a) - serverRank(b) || a.name.localeCompare(b.name));
}

/** A card names this many sites. With more, it shows a count for each state. */
const NAMED_SITES = 3;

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
function ServerSites({ server, cells }: { server: ServerSummary; cells: Cell[] }) {
    const sitesHref = useSitesOn(server);
    if (cells.length <= NAMED_SITES) {
        return (
            <ul>
                {cells.map((cell) => (
                    <SiteLine key={cell.id} cell={cell} />
                ))}
            </ul>
        );
    }
    const count = (state: CellState) => cells.filter((cell) => cell.state === state).length;
    const problems = cells.filter((cell) => cell.state === 'bad' || cell.state === 'warn');
    return (
        <>
            <SegBar
                label={`Sites on ${server.name}`}
                className="gap-2 pt-1.5 pb-1"
                segments={[
                    { key: 'bad', label: 'Down', value: count('bad'), tone: 'bad' },
                    { key: 'warn', label: 'Slow', value: count('warn'), tone: 'warn' },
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

/** Its sites on the Sites page. A filtered Overview counts only the project's sites on it, so the link does too. */
function useSitesOn(server: ServerSummary): string {
    const overview = usePage().component === 'Overview';
    const inProject = useInProject();
    const path = `/sites?server=${encodeURIComponent(server.name)}`;
    return overview ? inProject(path) : path;
}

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
    ...keys
}: {
    server: RackServer;
    selection?: Selection;
    as?: 'li' | 'article';
    className?: string;
} & Record<string, unknown>) {
    const sitesHref = useSitesOn(server);
    const failed = server.status === 'failed';
    const waiting = server.status === 'waiting';
    const settingUp = server.status === 'provisioning';
    const own = [...server.sites].sort(
        (a, b) => siteRank(a) - siteRank(b) || a.name.localeCompare(b.name) || a.domain.localeCompare(b.domain),
    );
    const total = provisionLabels.length;
    const done = Math.min(Math.max(server.provision_step, 0), total);
    const readings = [server.cpu_percent, server.mem_used_percent, server.disk_used_percent];
    const measured = readings.some((v) => typeof v === 'number');
    const allMeasured = readings.every((v) => typeof v === 'number');
    const cells = own.map((site) => siteCell(site));
    const users = new Set(server.hosted?.map((link) => link.site_id)).size;
    const dot = waiting
        ? 'bg-fg-subtle'
        : failed || server.unreachable_since
          ? 'bg-danger-fg'
          : settingUp
            ? 'bg-info-fg'
            : 'bg-success-fg';
    const stateText = server.unreachable_since
        ? 'Unreachable'
        : waiting
          ? 'Waiting for setup'
          : failed
            ? 'Setup failed'
            : settingUp
              ? 'Setting up'
              : 'Ready';
    const provider = providerName(server.provider);
    const size = [formatServerSize(server.size_label), server.ip_address].filter(Boolean).join(' · ');
    const step = provisionLabels[Math.min(done, total - 1)];

    return (
        <Component
            {...keys}
            className={cn(
                'kbd-row ui-lift @container relative flex min-w-0 flex-col rounded-lg border bg-sunken px-[13px] py-3',
                failed || server.unreachable_since
                    ? 'border-danger-line bg-danger-muted'
                    : 'border-line hover:border-line-strong',
                // Ticking takes the whole card, so its links rest.
                selection?.on &&
                    'has-checked:border-accent-line has-checked:bg-accent-muted [&_.z-10]:pointer-events-none [&_a]:pointer-events-none',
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
                            dot,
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
            <p title={size} className="mt-[3px] lg:truncate font-mono text-[11px] text-fg-subtle">
                {size}
            </p>
            <div className="mt-2 flex min-w-0 flex-wrap items-center justify-between gap-2 text-[11px] text-fg-subtle">
                <RoleChip role={server.role} />
                {server.status === 'ready' && !server.unreachable_since && (
                    <span className="touch-only shrink-0">{stateText}</span>
                )}
                {provider && <ProviderChip provider={server.provider} />}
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
                                <Icon name="database" size={15} className="text-fg-2" />
                                <span className="flex-1 font-medium text-fg">
                                    {plural(server.database_count ?? 0, 'database')}
                                </span>
                                {users > 0 && `used by ${plural(users, 'site')}`}
                            </p>
                        ) : cells.length > 0 ? (
                            <ServerSites server={server} cells={cells} />
                        ) : (
                            <p className="flex h-7 items-center text-fg-subtle">
                                {server.status === 'ready' ? 'No sites yet.' : 'Sites can move in once it is set up.'}
                            </p>
                        )}
                    </div>
                    <div className="mt-auto flex flex-wrap justify-between gap-x-2 pt-2.5 font-mono text-[10.5px] text-fg-subtle">
                        <span>
                            {measured && server.metrics_at ? (
                                <Time at={server.metrics_at} prefix="measured " />
                            ) : failed || server.unreachable_since ? (
                                'no metrics'
                            ) : (
                                'not measured yet'
                            )}
                        </span>
                        {server.reboot_required && <span className="text-attention-fg">reboot needed</span>}
                        <ServerUpdatesNote note={server.updates} />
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
                </>
            )}
        </Component>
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

export function ServerGroups({
    groups,
    rowProps,
    offset,
    selection,
}: {
    groups: ServerGroup[];
    /** The cards can be ticked. */
    selection?: Selection;
    rowProps: ReturnType<typeof import('@/hooks/useHotkeys').useListNav>['rowProps'];
    offset: number;
}) {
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
            <ul className={serverGrid}>
                {servers.map((server, i) => (
                    <ServerCard
                        key={server.id}
                        server={server}
                        selection={selection}
                        {...rowProps(offset + start + i)}
                    />
                ))}
            </ul>
        </div>
    ));
}
