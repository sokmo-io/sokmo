import { Tip } from '@/components/Tip';
import { Link, router, useHttp } from '@inertiajs/react';
import { useState } from 'react';

import { useNow } from '@/hooks/useNow';
import { usePermissions } from '@/hooks/usePermissions';
import { cn } from '@/lib/cn';
import {
    formatDuration,
    formatLatency,
    formatNumber,
    formatServerSize,
    plural,
    shortAgo,
    shortSha,
} from '@/lib/format';
import { handoff, type InstallCommand } from '@/lib/installCommand';
import { RoleChip } from '@/components/ServerRole';
import { lookFor, provisionLabels, runtimeLabel, siteStatus, tidyNote, type Tone } from '@/lib/status';
import type { RecentCheck, ServerSummary, SiteUnit } from '@/types/models';

import { Button } from './Button';
import { CellGrid, type Cell, type CellState } from './charts';
import { ProviderChip, providerName } from './icons/Chips';
import { MiniMeter } from './Meters';
import { SiteMark } from './SiteMark';
import { Time } from './Time';
import { Unknown } from './Unknown';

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

function lastStamp(pulse: RecentCheck[] | null | undefined): string | number | null {
    const last = pulse?.[pulse.length - 1];
    if (!last) return null;
    return last.checked_at ?? `${pulse!.length}:${last.status_code}:${last.response_ms ?? ''}`;
}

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
        stamp: lastStamp(site.pulse),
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

export const serverGrid =
    'grid grid-cols-[repeat(auto-fit,minmax(min(100%,19rem),1fr))] items-start gap-2.5 px-4 pt-1 pb-4';

/** A server as ServerCard reads it (the summary carries its provider). */
export type ServerCardData = ServerSummary;

/**
 * A server as a card (direction E): state dot, mono name and site count;
 * a mono spec line with the provider's chip; its sites as names or cells;
 * CPU, memory and disk as level bars; when it was measured. A failed setup
 * gets a red outline and the step it stopped at; setting up shows the step
 * with a segmented bar.
 */
export function ServerCard({
    server,
    as: Component = 'li',
    className,
    ...keys
}: {
    server: ServerCardData;
    as?: 'li' | 'article';
    className?: string;
} & Record<string, unknown>) {
    const failed = server.status === 'failed';
    const waiting = server.status === 'waiting';
    const settingUp = server.status === 'provisioning';
    const own = [...(server.sites ?? [])].sort(
        (a, b) => siteRank(a) - siteRank(b) || a.name.localeCompare(b.name) || a.domain.localeCompare(b.domain),
    );
    const total = provisionLabels.length;
    const done = Math.min(Math.max(server.provision_step, 0), total);
    const measured = [server.cpu_percent, server.mem_used_percent, server.disk_used_percent].some(
        (v) => typeof v === 'number',
    );
    const cells = own.map((site) => siteCell(site));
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
    const step = provisionLabels[Math.min(done, total - 1)];

    return (
        <Component
            {...keys}
            className={cn(
                'kbd-row ui-lift relative flex min-w-0 flex-col rounded-lg border bg-sunken px-[13px] py-3',
                failed || server.unreachable_since
                    ? 'border-danger-line bg-danger-muted'
                    : 'border-line hover:border-line-strong',
                className,
            )}
        >
            <div className="flex min-w-0 items-center gap-2">
                <Tip text={stateText}>
                    <Link
                        href={`/servers/${server.id}`}
                        aria-label={`${server.name} status`}
                        className={cn('tap-compact relative z-10 size-[7px] shrink-0 rounded-full', dot)}
                    />
                </Tip>
                <Link
                    href={`/servers/${server.id}`}
                    className="stretch-link min-w-0 lg:truncate font-mono text-[12.5px] font-medium text-fg"
                    title={server.name}
                >
                    {server.name}
                    <span className="sr-only">, {stateText}</span>
                </Link>
                <span className="num ml-auto shrink-0 text-[11px] text-fg-subtle">
                    {server.role === 'database' ? (
                        <>Databases · {formatNumber(server.database_count)}</>
                    ) : (
                        plural(own.length, 'site')
                    )}
                </span>
            </div>
            <p className="mt-[3px] flex min-w-0 flex-wrap items-center gap-1.5 font-mono text-[11px] text-fg-subtle">
                <span className="truncate">
                    {[formatServerSize(server.size_label), server.ip_address].filter(Boolean).join(' · ')}
                </span>
                <RoleChip role={server.role} />
                {server.status === 'ready' && <span className="touch-only">{stateText}</span>}
                {server.agent_version && (
                    <span
                        className={cn('shrink-0', server.agent_needs_attention && 'text-attention-fg')}
                        title={
                            server.agent_needs_attention
                                ? 'sokmo-agent needs attention: open the server to see why.'
                                : 'sokmo-agent on this server, kept current automatically.'
                        }
                    >
                        · agent {server.agent_version}
                        {server.agent_needs_attention && <span className="sr-only"> needs attention</span>}
                    </span>
                )}
                {provider && (
                    <span className="ml-auto inline-flex items-center gap-1.5">
                        <ProviderChip provider={server.provider} />
                    </span>
                )}
            </p>
            {Boolean(server.open_alerts?.length) && (
                <p className="mt-2.5 text-xs font-medium text-attention-fg">
                    Open alerts · {server.open_alerts?.join(' · ')}
                </p>
            )}
            {server.unreachable_since && (
                <div className="mt-2.5 text-[12px] text-danger-fg">
                    <strong>
                        <Time at={server.unreachable_since} mode="date" prefix="Unreachable since " />
                    </strong>
                    <p className="[overflow-wrap:anywhere]">{server.metrics_error}</p>
                </div>
            )}
            {failed && (
                <>
                    <p className="mt-2.5 mb-2 rounded-md bg-danger-muted px-2.5 py-2 text-[12px] text-danger-fg">
                        Setup failed at step {Math.min(done + 1, total)}/{total} · {step}
                    </p>
                    <SetupBar total={total} done={done} failed className="mb-1" />
                </>
            )}
            {waiting && (
                <div className="mt-2.5 rounded-md bg-raised px-2.5 py-2 text-[12px] text-fg-2">
                    {server.command_expires_at ? (
                        <DraftStatus id={server.id} expiresAt={server.command_expires_at} />
                    ) : (
                        'Waiting for setup'
                    )}
                </div>
            )}
            {settingUp && (
                <>
                    <p className="mt-2.5 mb-2 rounded-md bg-info-muted px-2.5 py-2 text-[12px] text-info-fg">
                        Setting up · step {Math.min(done + 1, total)}/{total} · {step}
                    </p>
                    <SetupBar total={total} done={done} className="mb-1" />
                </>
            )}
            {/* A draft has nothing to measure or host yet: its status line is the whole card. */}
            {!waiting && (
                <>
                    {server.role !== 'database' && (
                        <div className="relative z-10 my-3 min-h-8">
                            {cells.length > 0 && cells.length <= 5 ? (
                                <SiteHealthRows cells={cells} />
                            ) : cells.length > 0 ? (
                                <CellGrid cells={cells} size="small" label={`Sites on ${server.name}`} />
                            ) : (
                                <p className="text-[11.5px] text-fg-subtle">
                                    {server.status === 'ready'
                                        ? 'No sites yet.'
                                        : 'Sites can move in once it is set up.'}
                                </p>
                            )}
                        </div>
                    )}
                    <div className={cn('flex flex-col gap-[7px]', server.role === 'database' && 'mt-3')}>
                        <MiniMeter href={`/servers/${server.id}`} label="CPU" icon="cpu" percent={server.cpu_percent} />
                        <MiniMeter
                            href={`/servers/${server.id}`}
                            label="MEM"
                            icon="memory"
                            percent={server.mem_used_percent}
                        />
                        <MiniMeter
                            href={`/servers/${server.id}`}
                            label="DISK"
                            icon="disk"
                            percent={server.disk_used_percent}
                        />
                        <p className="touch-only text-[11px] text-fg-muted">
                            CPU, memory and disk usage. A dash means no measurement.
                        </p>
                    </div>
                    <div className="mt-auto flex justify-between gap-2 pt-3 font-mono text-[10.5px] text-fg-subtle">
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
