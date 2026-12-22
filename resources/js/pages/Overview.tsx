import { Tip } from '@/components/Tip';
import { medianTip, medianUpTip, p95Tip, passed } from '@/lib/health';
import { RuntimeChip } from '@/components/icons/Chips';
import { PageHeader } from '@/components/PageHeader';
import { PanelReleaseNotice } from '@/components/PanelUpdate';
import { usePermissions } from '@/hooks/usePermissions';
import { useLivePoll } from '@/hooks/useLivePoll';
import { Link } from '@inertiajs/react';
import { useMemo, useState, type ReactNode } from 'react';

import { Banner } from '@/components/Banner';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Bars, RangeControl, CellGrid, LineChart, SegBar, type CellState } from '@/components/charts';
import { openPalette } from '@/components/CommandPalette';
import { FittedDiaryList } from '@/components/DiaryList';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { Check, Plus } from '@/components/icons';
import { Kpi, latencyTile } from '@/components/Kpi';
import {
    siteRank,
    siteCell,
    siteCellState,
    SLOW_MS,
    byUrgency,
    ServerGroups,
    useServerGroups,
    SiteHealthRows,
} from '@/components/ServerRack';
import { Time } from '@/components/Time';
import { Topology, type TopologyLink } from '@/components/Topology';
import { useFleetCounts, type FleetCounts } from '@/hooks/useFleetCounts';
import { useListNav } from '@/hooks/useHotkeys';
import { usePersistentChoice } from '@/hooks/usePersistentChoice';
import { announce } from '@/lib/announce';
import { cn } from '@/lib/cn';
import {
    calendarDay,
    dayHeading,
    formatChange,
    formatCompact,
    formatLatency,
    formatNumber,
    formatPercent,
    latencyFigure,
    percentDigits,
    plural,
    pluralWord,
    shortSha,
} from '@/lib/format';
import { fleetLooks, provisionLabels, tidyNote, type Tone } from '@/lib/status';
import type { OverviewSummary, RecentCheck, ServerSummary, SiteUnit } from '@/types/models';
import type { DeployDay, OverviewPageProps } from '@/types/pages';

interface Located {
    site: SiteUnit;
    server: ServerSummary;
}

function lowerFirst(text: string): string {
    return text.charAt(0).toLowerCase() + text.slice(1);
}

interface Headline {
    title: string;
    lead: string;
    tone: Tone;
}

/**
 * The headline and the line under it. The tone is the worse of the backend's
 * `fleet.overall` and what the counts say, so the page can never say "all
 * good" in green while a site is down; the copy is chosen by count.
 */
function headline(fleet: FleetCounts, summary: OverviewSummary, sites: Located[]): Headline {
    const { down, deploying, downSites, deployingSites } = fleet;
    const total = fleet.known ? fleet.sites : summary.sites_total;
    const up = fleet.known ? fleet.up : summary.sites_up;

    if (fleet.tone === 'bad') {
        if (down === 1 && downSites[0]) {
            const others = total - 1;
            return {
                title: `${downSites[0].name} is down.`,
                lead:
                    others > 0
                        ? `It is failing its health check; the other ${plural(others, 'site')} ${pluralWord(others, 'is', 'are')} fine. If a deploy caused it, Sokmo rolls it back by itself.`
                        : 'It is failing its health check. If a deploy caused it, Sokmo rolls it back by itself.',
                tone: 'bad',
            };
        }
        if (down >= 1) {
            return {
                title:
                    down === total
                        ? total === 1
                            ? 'Your site is down.'
                            : `All ${plural(total, 'site')} are down.`
                        : `${formatNumber(down)} of ${plural(total, 'site')} ${pluralWord(down, 'is', 'are')} down.`,
                lead: 'They are failing their health checks. A deploy that caused it is rolled back by itself.',
                tone: 'bad',
            };
        }
        if (fleet.serversFailed > 0) {
            return {
                title:
                    fleet.serversFailed === 1
                        ? 'A server’s setup failed.'
                        : `${plural(fleet.serversFailed, 'server')} failed to set up.`,
                lead:
                    total > 0 && up === total
                        ? `Your ${plural(total, 'site')} ${pluralWord(total, 'is', 'are')} up. The failed step is below.`
                        : 'The failed step is below.',
                tone: 'bad',
            };
        }
        return {
            title: 'Something needs a look.',
            lead: 'A server or a site failed. The details are below.',
            tone: 'bad',
        };
    }
    if (fleet.tone === 'info') {
        const first = deployingSites[0];
        const sha = first ? sites.find(({ site }) => site.id === first.id)?.site.release_sha : null;
        return {
            title:
                deploying > 1
                    ? `${plural(deploying, 'site')} are deploying.`
                    : first
                      ? `${first.name} is deploying${sha ? ` ${shortSha(sha)}` : ''}.`
                      : 'A deploy is running.',
            lead: 'Health is checked before a release goes live. A bad answer puts the last good release back.',
            tone: 'info',
        };
    }
    if (fleet.tone === 'warn' || fleet.tone === 'done') {
        return {
            title: 'Recovered by a rollback.',
            lead: 'A deploy failed its health check, so the last good release was put back. Your sites are up.',
            tone: 'warn',
        };
    }
    if (total === 0 && fleet.serversWaiting > 0 && fleet.serversWaiting === summary.servers_total) {
        return { title: 'Not set up yet', lead: 'Open a server to finish connecting it.', tone: 'neutral' };
    }
    if (total === 0) {
        return summary.servers_total === 0
            ? {
                  title: 'No servers yet.',
                  lead: 'Sokmo watches nothing until it has a server to look after.',
                  tone: 'neutral',
              }
            : {
                  title: 'Ready for a first site.',
                  lead: 'Your servers are set up. Create a site from a GitHub repository to deploy it.',
                  tone: 'neutral',
              };
    }
    const waiting = total - up;
    return {
        title:
            waiting === 0
                ? total === 1
                    ? 'Your site is up.'
                    : `All ${plural(total, 'site')} are up.`
                : `${formatNumber(up)} of ${plural(total, 'site')} ${pluralWord(up, 'is', 'are')} up.`,
        lead:
            waiting > 0
                ? `${plural(waiting, 'site')} ${pluralWord(waiting, 'is', 'are')} waiting for a first deploy; the rest answer their health checks.`
                : summary.rollbacks_today > 0
                  ? `${plural(summary.rollbacks_today, 'rollback')} today; every site is serving a release that passed its check.`
                  : 'Every site answers its health check.',
        tone: waiting > 0 ? 'neutral' : 'ok',
    };
}

type AttentionKind = 'unreachable' | 'down' | 'setup-failed' | 'deploying' | 'setting-up' | 'server-levels';

interface Attention {
    key: string;
    kind: AttentionKind;
    tone: Tone;
    href: string;
    name: string;
    domain?: string;
    /** What shows it: the failing answer, the release, the step. */
    evidence: string;
    /** When the evidence happened. */
    at?: string | null;
    /** Where it lives, e.g. the server. */
    place?: string;
    progress?: { done: number; failed: boolean };
    /** The evidence is a few characters: it fits beside the name. */
    brief?: boolean;
    /** The evidence is machine text (a sha, an HTTP answer): set it in mono. */
    mono?: boolean;
}

function siteEvidence(site: SiteUnit): string {
    if (site.note) {
        return tidyNote(site.note);
    }
    const sha = shortSha(site.release_sha);
    if (site.status === 'deploying') {
        return sha ? `shipping ${sha}` : 'shipping a new release';
    }
    return [sha, typeof site.response_ms === 'number' ? formatLatency(site.response_ms) : '']
        .filter(Boolean)
        .join(' · ');
}

/** Why SSH failed, without the address that the server's name already stands for. */
function sshReason(error: string | null | undefined): string {
    return error?.replace(/^ssh: connect to host \S+ port \d+: /, 'SSH: ') ?? 'SSH connection failed';
}

/** Everything that wants a look. */
function attentionItems(sites: Located[], servers: ServerSummary[]): Attention[] {
    const items: Attention[] = [];
    for (const { site, server } of sites) {
        if (site.status === 'down' || site.status === 'deploying') {
            items.push({
                key: `site-${site.id}`,
                kind: site.status === 'down' ? 'down' : 'deploying',
                tone: site.status === 'down' ? 'bad' : 'info',
                href: `/sites/${site.id}`,
                name: site.name,
                domain: site.domain,
                evidence: siteEvidence(site),
                at: site.note ? site.deployed_at : null,
                place: server.name,
                mono: true,
            });
        }
    }
    const total = provisionLabels.length;
    for (const server of servers) {
        if (server.unreachable_since) {
            items.push({
                key: `server-${server.id}`,
                kind: 'unreachable',
                tone: 'bad',
                href: `/servers/${server.id}`,
                name: server.name,
                evidence: sshReason(server.metrics_error),
                place: server.ip_address,
            });
            continue;
        }
        if (server.status === 'failed' || server.status === 'provisioning') {
            const done = Math.min(Math.max(server.provision_step, 0), total);
            const step = provisionLabels[Math.min(done, total - 1)];
            const failed = server.status === 'failed';
            items.push({
                key: `server-${server.id}`,
                kind: failed ? 'setup-failed' : 'setting-up',
                tone: failed ? 'bad' : 'info',
                href: `/servers/${server.id}`,
                name: server.name,
                evidence: failed
                    ? `Step ${done + 1} of ${total} failed: ${lowerFirst(step)}`
                    : done >= total
                      ? 'All steps done. Moving in'
                      : `Step ${done + 1} of ${total}: ${lowerFirst(step)}`,
                place: server.ip_address,
                progress: { done, failed },
            });
            continue;
        }
        const notes: string[] = [];
        if (server.open_alerts?.length) {
            notes.push(`Open alerts · ${server.open_alerts.join(' · ')}`);
        }
        if (server.reboot_required) {
            notes.push('a reboot is needed for updates');
        }
        if (notes.length > 0) {
            items.push({
                key: `server-${server.id}`,
                kind: 'server-levels',
                tone: 'warn',
                href: `/servers/${server.id}`,
                name: server.name,
                evidence: notes.join(', ').replace(/^./, (c) => c.toUpperCase()),
                place: server.ip_address,
            });
        }
    }
    return items;
}

// ---------------------------------------------------------------- site states

function isSlow(site: SiteUnit): boolean {
    return site.status === 'up' && typeof site.response_ms === 'number' && site.response_ms >= SLOW_MS;
}

function quantile(sorted: number[], q: number): number {
    if (sorted.length === 0) return NaN;
    const i = (sorted.length - 1) * q;
    const lo = Math.floor(i);
    const hi = Math.ceil(i);
    return sorted[lo] + (sorted[hi] - sorted[lo]) * (i - lo);
}

interface CheckSlot {
    t: string | null;
    p50: number | null;
    p95: number | null;
    errorRate: number | null;
    status: string;
}

/** The overview shows this many servers; the servers page has them all. */
const SHOWN_SERVERS = 6;

/**
 * The fleet's last checks lined up by position from the newest (each site
 * sends its last 24, oldest first): per slot, the median and p95 response
 * time of the good answers, and the share of bad answers.
 */
function checkSlots(sites: SiteUnit[]): CheckSlot[] {
    const pulses = sites.map((site) => site.pulse ?? []).filter((p) => p.length > 0);
    const length = Math.max(0, ...pulses.map((p) => p.length));
    const slots: CheckSlot[] = [];
    for (let k = length - 1; k >= 0; k--) {
        const checks = pulses.map((p) => p[p.length - 1 - k]).filter(Boolean) as RecentCheck[];
        const good = checks.filter(passed);
        const times = good
            .map((c) => c.response_ms)
            .filter((v): v is number => typeof v === 'number')
            .sort((a, b) => a - b);
        slots.push({
            t: checks.find((c) => c.checked_at)?.checked_at ?? null,
            p50: times.length ? quantile(times, 0.5) : null,
            p95: times.length ? quantile(times, 0.95) : null,
            status: `${good.length}/${checks.length} OK`,
            errorRate: checks.length ? ((checks.length - good.length) / checks.length) * 100 : null,
        });
    }
    return slots;
}

function median(values: number[]): number | null {
    const sorted = [...values].sort((a, b) => a - b);
    return sorted.length ? quantile(sorted, 0.5) : null;
}

// ---------------------------------------------------------------- page

export default function Overview({ summary, servers, diary, deploys_per_day }: OverviewPageProps) {
    const fleet = useFleetCounts('overview');
    const look = fleetLooks[fleet.overall] ?? fleetLooks.ok;
    const [hl, setHl] = useState<string | null>(null);

    const { manage, deploy } = usePermissions();
    useLivePoll(
        servers.some((server) => server.status !== 'waiting'),
        15000,
        ['summary', 'servers', 'diary', 'fleet', 'counts', 'project_overall', 'deploys_per_day'],
    );

    const siteServers = servers.filter((server) => server.role !== 'database');
    const databaseServers = servers.filter((server) => server.role === 'database' && server.status === 'ready');
    const sites: Located[] = servers
        .flatMap((server) => (server.sites ?? []).map((site) => ({ site, server })))
        .sort((a, b) => siteRank(a.site) - siteRank(b.site));
    const byId = [...sites].sort(
        (a, b) => a.site.name.localeCompare(b.site.name) || a.site.domain.localeCompare(b.site.domain),
    );
    const head = headline(fleet, summary, sites);
    const attention = attentionItems(sites, servers);
    const slow = sites.filter(({ site }) => isSlow(site));

    const cells = byId.map(({ site, server }) => siteCell(site, server.name));
    const count = (state: CellState) => cells.filter((c) => c.state === state).length;

    // The backend sends an age, so a wrong clock on this computer can't bend it.
    const checkedAt = useMemo(
        () =>
            typeof summary.last_check_seconds === 'number'
                ? new Date(Date.now() - summary.last_check_seconds * 1000).toISOString()
                : null,
        [summary],
    );

    // J and K run down the "needs a look" rows and the server cards.
    const lookRows = attention.slice(0, 12);
    const groups = useServerGroups(byUrgency(servers).slice(0, SHOWN_SERVERS));
    const cards = groups.flatMap((group) => group.servers);
    const nav = useListNav([...lookRows.map((item) => item.href), ...cards.map((s) => `/servers/${s.id}`)]);

    const failing = head.tone === 'bad';
    const top = attention.find((item) => item.tone === 'bad') ?? null;

    const scope = summary.servers_total > 0 && (
        <>
            <span className="num text-fg-2">{formatNumber(summary.sites_total)}</span>{' '}
            {pluralWord(summary.sites_total, 'site')} on{' '}
            <span className="num text-fg-2">{formatNumber(summary.servers_total)}</span>{' '}
            {pluralWord(summary.servers_total, 'server')}
            {deploy && summary.sites_total > 0 && (
                <>
                    {' '}
                    · <Time at={checkedAt} prefix="checked " fallback="not checked yet" />
                </>
            )}
        </>
    );

    return (
        <>
            <PageHeader
                title={
                    <>
                        Fleet overview<span className="sr-only">: {look.title}</span>
                    </>
                }
                description={scope}
                actionsClassName="max-sm:[&>*]:flex-1"
                actions={
                    <>
                        {summary.sites_total > 0 && (
                            <Button
                                onClick={() => openPalette('deploy ')}
                                variant="default"
                                icon="rocket"
                                aria-haspopup="dialog"
                                aria-keyshortcuts="Meta+K Control+K"
                            >
                                Deploy a site
                            </Button>
                        )}
                        {manage &&
                            (siteServers.length > 0 ? (
                                <Button href="/sites/create" icon={Plus}>
                                    New site
                                </Button>
                            ) : (
                                <Button href="/servers/create" icon={Plus}>
                                    Add a server
                                </Button>
                            ))}
                    </>
                }
            />

            <PanelReleaseNotice />

            {head.tone !== 'ok' && head.tone !== 'neutral' && (
                <Banner
                    tone={head.tone === 'bad' ? 'bad' : head.tone === 'info' ? 'info' : 'warn'}
                    title={head.title}
                    meta={
                        top ? (
                            <>
                                {top.domain ?? top.name} · {top.evidence} {top.at && <Time at={top.at} />}
                                {attention.length > 1 && ` · ${plural(attention.length - 1, 'more thing')} below`}
                            </>
                        ) : undefined
                    }
                    actions={
                        failing && fleet.down === 1 && fleet.downSites[0] ? (
                            <Button size="sm" href={`/sites/${fleet.downSites[0].id}`} variant="default">
                                Open site
                            </Button>
                        ) : failing && fleet.down > 1 ? (
                            <Button size="sm" href="/sites?status=down" variant="default">
                                See the {fleet.down} down sites
                            </Button>
                        ) : failing && fleet.serversFailed > 0 && top ? (
                            <Button size="sm" href={top.href} variant="danger" icon="logs">
                                Open the setup log
                            </Button>
                        ) : undefined
                    }
                >
                    <span className="text-fg-2">{head.lead}</span>
                </Banner>
            )}

            {manage && summary.sites_total === 0 && (
                <SetupChecklist
                    servers={siteServers.length}
                    waiting={siteServers.find((s) => s.status === 'waiting')?.id}
                    readyServers={
                        siteServers.filter((server) => server.status === 'ready' && !server.unreachable_since).length
                    }
                    githubConnected={summary.github_connected}
                />
            )}

            {sites.length > 0 && <Kpis summary={summary} fleet={fleet} sites={sites} slow={slow.length} />}

            {sites.length > 0 && (
                <div className="grid grid-cols-1 items-stretch gap-3.5 xl:grid-cols-[minmax(0,1fr)_344px]">
                    <Card
                        as="section"
                        aria-labelledby="health-title"
                        className="grid min-w-0 grid-cols-1 2xl:grid-cols-[minmax(0,1fr)_270px] xl:max-2xl:grid-cols-[minmax(0,1fr)_260px]"
                    >
                        <div className="min-w-0 px-4 pt-3.5 pb-4">
                            <CardHeader
                                id="health-title"
                                title="Site health"
                                icon="health"
                                description={plural(cells.length, 'site')}
                                className="-mx-4 -mt-3.5"
                            />
                            {cells.length <= 5 ? (
                                <div>
                                    <SiteHealthRows cells={cells} highlight={hl} />
                                </div>
                            ) : (
                                <>
                                    <CellGrid
                                        cells={cells}
                                        label={`Site health: ${plural(cells.length, 'site')}. Arrow keys move, Enter opens.`}
                                        highlight={hl}
                                        readout
                                        className="mt-4 max-w-[680px]"
                                    />
                                    <SegBar
                                        className="mt-3.5"
                                        label="Status"
                                        segments={[
                                            { key: 'ok', label: 'Healthy', value: count('ok'), tone: 'ok' },
                                            { key: 'warn', label: 'Slow', value: count('warn'), tone: 'warn' },
                                            { key: 'info', label: 'Deploying', value: count('info'), tone: 'info' },
                                            { key: 'bad', label: 'Down', value: count('bad'), tone: 'bad' },
                                            { key: 'off', label: 'No data', value: count('off'), tone: 'off' },
                                        ]}
                                        keepZero
                                    />
                                </>
                            )}
                            {cells.length > 5 && (
                                <div className="mt-4 grid grid-cols-1 gap-x-6 gap-y-4 border-t border-line pt-3.5 sm:grid-cols-2">
                                    <ByServer servers={servers} />
                                    <ByRuntime sites={sites.map(({ site }) => site)} />
                                </div>
                            )}
                        </div>
                        <NeedsALook
                            summary={
                                count('off') ? (
                                    plural(count('off'), 'site') + ' awaiting a first deploy'
                                ) : checkedAt ? (
                                    <>
                                        {plural(cells.length, 'site')} · <Time at={checkedAt} prefix="last check " />
                                    </>
                                ) : (
                                    'Waiting for the first health check'
                                )
                            }
                            items={attention}
                            slow={slow}
                            onHover={setHl}
                            rowProps={(i) => nav.rowProps(i)}
                        />
                    </Card>

                    <Card as="section" aria-labelledby="diary-title" className="flex min-w-0 flex-col">
                        <CardHeader
                            id="diary-title"
                            title="Diary"
                            icon="diary"
                            description="audit log"
                            actions={
                                diary.length > 0 && (
                                    <Link href="/audit" className="text-accent-fg hover:underline">
                                        View all
                                    </Link>
                                )
                            }
                        />
                        {diary.length === 0 ? (
                            <EmptyState
                                bare
                                art="diary"
                                level="h3"
                                title="A quiet diary"
                                action={<EmptyStateAction href="/audit">View diary</EmptyStateAction>}
                            >
                                Every deploy, rollback and agent visit is noted here.
                            </EmptyState>
                        ) : (
                            <FittedDiaryList
                                entries={diary}
                                stacked={cells.length <= 5 ? Math.max(3, cells.length) : 7}
                            />
                        )}
                    </Card>
                </div>
            )}

            {sites.length > 0 && (
                <Metrics sites={sites.map(({ site }) => site)} days={deploys_per_day} summary={summary} />
            )}

            {databaseServers.length > 0 && (
                <Card as="section" aria-labelledby="connections-title">
                    <CardHeader
                        id="connections-title"
                        title="Database connections"
                        icon="database"
                        description="which sites use which database server"
                    />
                    <ul className="divide-y divide-line px-4">
                        {databaseServers.map((database) => (
                            <li key={database.id} className="py-4">
                                <Topology database={database} links={databaseLinks(database, sites)} linked />
                            </li>
                        ))}
                    </ul>
                </Card>
            )}

            {servers.length > 0 && (
                <Card as="section" aria-labelledby="servers-title">
                    <CardHeader
                        id="servers-title"
                        title="Servers"
                        icon="server"
                        description={
                            servers.length > cards.length
                                ? `${formatNumber(cards.length)} of ${plural(servers.length, 'server')}, problems first`
                                : plural(servers.length, 'server')
                        }
                        actions={
                            <>
                                <Link href="/servers" className="text-accent-fg hover:underline">
                                    {servers.length > cards.length
                                        ? `See all ${formatNumber(servers.length)}`
                                        : 'All servers'}
                                </Link>
                            </>
                        }
                    />
                    <ServerGroups groups={groups} rowProps={nav.rowProps} offset={lookRows.length} />
                </Card>
            )}
        </>
    );
}

function databaseLinks(database: ServerSummary, sites: Located[]): TopologyLink[] {
    return (database.hosted ?? []).flatMap(({ site_id, network }) => {
        const found = sites.find(({ site }) => site.id === site_id);
        return found ? [{ site: found.site, app: found.server, network }] : [];
    });
}

// ---------------------------------------------------------------- KPIs

function Kpis({
    summary,
    fleet,
    sites,
    slow,
}: {
    summary: OverviewSummary;
    fleet: FleetCounts;
    sites: Located[];
    slow: number;
}) {
    const total = fleet.known ? fleet.sites : summary.sites_total;
    const up = fleet.known ? fleet.up : summary.sites_up;
    const downServers = [
        ...new Set(sites.filter(({ site }) => site.status === 'down').map(({ server }) => server.name)),
    ];
    const deploying = sites.filter(({ site }) => site.status === 'deploying');
    const times = sites.map(({ site }) => site.response_ms).filter((v): v is number => typeof v === 'number');
    const sorted = [...times].sort((a, b) => a - b);
    const med = median(times);
    const p95 = sorted.length ? quantile(sorted, 0.95) : null;
    const checks = sites.flatMap(({ site }) => site.pulse ?? []);
    const okChecks = checks.filter(passed).length;
    const okShare = checks.length ? (okChecks / checks.length) * 100 : null;

    return (
        <section aria-label="Key numbers" className="grid grid-cols-2 gap-2 sm:grid-cols-3 sm:gap-2.5 xl:grid-cols-6">
            <Kpi
                label="Sites up"
                icon="site"
                tone="ok"
                value={up}
                unit={`/${formatNumber(total)}`}
                foot={
                    slow > 0
                        ? `${formatNumber(slow)} slow · ≥ ${formatLatency(SLOW_MS)}`
                        : up === total
                          ? 'all healthy'
                          : 'passing checks'
                }
            />
            <Kpi
                label="Down"
                icon="alert"
                tone="bad"
                value={fleet.down}
                unit={pluralWord(fleet.down, 'site')}
                alarm={fleet.down > 0}
                foot={
                    fleet.down === 0
                        ? 'none'
                        : downServers.length === 1
                          ? `${fleet.down === 1 ? '' : 'all '}on ${downServers[0]}`
                          : `on ${plural(downServers.length, 'server')}`
                }
            />
            <Kpi
                label="Deploying"
                icon="rocket"
                tone="info"
                value={fleet.deploying}
                unit="now"
                foot={deploying[0] ? deploying[0].site.name : 'nothing running'}
            />
            <Kpi
                label="Deploys today"
                icon="deploy"
                tone="neutral"
                value={summary.deploys_today}
                foot={
                    summary.rollbacks_today > 0 ? (
                        <span className="text-attention-fg">{plural(summary.rollbacks_today, 'rollback')}</span>
                    ) : (
                        'no rollbacks'
                    )
                }
            />
            <Kpi
                label={
                    <Tip text={medianUpTip}>
                        <span>Median /up</span>
                    </Tip>
                }
                icon="clock"
                tone="neutral"
                {...latencyTile(med)}
                foot={
                    p95 !== null ? (
                        <Tip text={p95Tip}>
                            <span>p95 {formatLatency(p95)}</span>
                        </Tip>
                    ) : (
                        'no answers yet'
                    )
                }
            />
            {okShare !== null ? (
                <Kpi
                    label="Checks ok"
                    icon="health"
                    tone={okShare >= 99.9 ? 'ok' : okShare >= 99 ? 'warn' : 'bad'}
                    value={okShare}
                    format={(value) => percentDigits(value, 1)}
                    exact={formatPercent(okShare, 2)}
                    unit="%"
                    foot={`${formatNumber(okChecks)} of ${plural(checks.length, 'check')}`}
                />
            ) : (
                <Kpi label="Checks ok" icon="health" tone="neutral" value={null} foot="no checks yet" />
            )}
            <p className="touch-only col-span-full text-xs text-fg-muted">
                {medianTip}. p95 · {p95Tip}.
            </p>
        </section>
    );
}

// ---------------------------------------------------------------- health card parts

function ByServer({ servers }: { servers: ServerSummary[] }) {
    const most = Math.max(1, ...servers.map((s) => (s.sites ?? []).length));
    const shown = [...servers].sort((a, b) => (b.sites ?? []).length - (a.sites ?? []).length).slice(0, SHOWN_SERVERS);
    const tones: Array<[CellState, string]> = [
        ['ok', 'bg-cell-ok'],
        ['warn', 'bg-cell-warn'],
        ['info', 'bg-cell-info'],
        ['bad', 'bg-cell-bad'],
        ['off', 'bg-cell-off'],
    ];
    return (
        <div className="min-w-0">
            <p className="lbl mb-2">By server</p>
            <ul className="flex flex-col">
                {shown.map((server) => {
                    const own = server.sites ?? [];
                    return (
                        <li
                            key={server.id}
                            className="grid h-6 grid-cols-[92px_minmax(0,1fr)_26px] items-center gap-2.5 text-[11.5px]"
                        >
                            <span className="truncate font-mono text-fg-2" title={server.name}>
                                {server.name}
                            </span>
                            <span
                                className="ui-reveal-x flex h-1.5 gap-px overflow-hidden rounded-[3px]"
                                aria-hidden="true"
                            >
                                {tones.map(([state, bg]) => {
                                    const n = own.filter((site) => siteCellState(site) === state).length;
                                    return n > 0 ? (
                                        <i
                                            key={state}
                                            className={cn('block h-full', bg)}
                                            style={{ width: `${(n / most) * 100}%` }}
                                        />
                                    ) : null;
                                })}
                                {own.length === 0 && <i className="block h-full w-full bg-line" />}
                            </span>
                            <b className="num text-right font-medium text-fg">{own.length}</b>
                        </li>
                    );
                })}
            </ul>
            {servers.length > shown.length && (
                <Link
                    href="/servers"
                    className="mt-1 inline-block text-[12px] text-fg-muted hover:text-fg hover:underline"
                >
                    +{formatNumber(servers.length - shown.length)} more
                </Link>
            )}
        </div>
    );
}

function ByRuntime({ sites }: { sites: SiteUnit[] }) {
    const counts = new Map<string, number>();
    sites.forEach((site) => counts.set(site.runtime, (counts.get(site.runtime) ?? 0) + 1));
    const rows = [...counts.entries()].sort((a, b) => b[1] - a[1]);
    const most = Math.max(1, ...rows.map(([, n]) => n));
    return (
        <div className="min-w-0">
            <p className="lbl mb-2">By runtime</p>
            <ul className="flex flex-col">
                {rows.map(([runtime, n]) => (
                    <li
                        key={runtime}
                        className="grid h-6 grid-cols-[92px_minmax(0,1fr)_26px] items-center gap-2.5 text-[11.5px]"
                    >
                        <RuntimeChip runtime={runtime} />
                        <span className="flex h-1.5 overflow-hidden rounded-[3px] bg-line" aria-hidden="true">
                            <i className="ui-reveal-x block h-full bg-fg-2" style={{ width: `${(n / most) * 100}%` }} />
                        </span>
                        <b className="num text-right font-medium text-fg">{n}</b>
                    </li>
                ))}
            </ul>
        </div>
    );
}

const lookGroups: Array<{ key: string; label: string; swatch: string; text: string }> = [
    { key: 'down', label: 'Down', swatch: 'bg-cell-bad', text: 'text-danger-fg' },
    { key: 'unreachable', label: 'Unreachable', swatch: 'bg-cell-bad', text: 'text-danger-fg' },
    { key: 'setup-failed', label: 'Setup failed', swatch: 'bg-cell-bad', text: 'text-danger-fg' },
    { key: 'slow', label: 'Slow', swatch: 'bg-cell-warn', text: 'text-attention-fg' },
    { key: 'server-levels', label: 'Server needs a look', swatch: 'bg-cell-warn', text: 'text-attention-fg' },
    { key: 'deploying', label: 'Deploying', swatch: 'bg-cell-info', text: 'text-info-fg' },
    { key: 'setting-up', label: 'Setting up', swatch: 'bg-cell-info', text: 'text-info-fg' },
];

const PEEK = 5;

/** What needs a look, grouped by kind; the first group leads with a big count. */
function NeedsALook({
    summary,
    items,
    slow,
    onHover,
    rowProps,
}: {
    summary: ReactNode;
    items: Attention[];
    slow: Located[];
    onHover: (id: string | null) => void;
    rowProps: (index: number) => object;
}) {
    const all: Array<Attention & { siteId?: string }> = [
        ...items.map((item) => ({
            ...item,
            siteId: item.key.startsWith('site-') ? item.key.slice(5) : undefined,
        })),
        ...slow.map(({ site, server }) => ({
            key: `slow-${site.id}`,
            kind: 'slow' as unknown as AttentionKind,
            tone: 'warn' as Tone,
            href: `/sites/${site.id}`,
            name: site.name,
            domain: site.domain,
            evidence: formatLatency(site.response_ms),
            brief: true,
            place: server.name,
            siteId: site.id,
        })),
    ];
    const groups = lookGroups
        .map((group) => ({ ...group, items: all.filter((item) => (item.kind as string) === group.key) }))
        .filter((group) => group.items.length > 0);
    let row = 0;

    return (
        <aside
            aria-labelledby="look-title"
            className="flex min-w-0 flex-col border-t border-line px-4 py-3.5 xl:border-t-0 xl:border-l"
        >
            <p id="look-title" className="lbl">
                Needs a look
            </p>
            {groups.length === 0 ? (
                <div className="flex flex-1 flex-col items-center justify-center gap-1 py-3 text-center">
                    <span className="grid size-10 place-items-center rounded-xl bg-success-muted text-success-fg">
                        <Check size={20} aria-hidden="true" />
                    </span>
                    <p className="mt-1 font-medium text-fg">All clear</p>
                    <p className="max-w-[200px] text-[12.5px] text-fg-muted">{summary}</p>
                </div>
            ) : (
                groups.map((group, gi) => (
                    <div key={group.key} className={cn(gi > 0 && 'mt-3 border-t border-line pt-2.5')}>
                        {gi === 0 ? (
                            <p className="mt-0.5 mb-2.5 flex items-baseline gap-2">
                                <span className={cn('num text-[22px] font-medium tracking-[-0.02em]', group.text)}>
                                    {group.items.length}
                                </span>
                                <span className="font-medium text-fg-2">{group.label}</span>
                            </p>
                        ) : (
                            <p className="lbl mb-1 flex justify-between">
                                <span>{group.label}</span>
                                <span className={group.text}>{group.items.length}</span>
                            </p>
                        )}
                        <ul>
                            {group.items.slice(0, PEEK).map((item) => (
                                <li
                                    key={item.key}
                                    {...rowProps(row++)}
                                    onPointerEnter={() => item.siteId !== undefined && onHover(item.siteId)}
                                    onPointerLeave={() => onHover(null)}
                                    className="kbd-row relative -mx-2 flex items-start gap-[9px] rounded-md px-2 py-1.5 transition-colors duration-[120ms] hover:bg-hover max-lg:min-h-11 pointer-coarse:min-h-11"
                                >
                                    <i
                                        aria-hidden="true"
                                        className={cn('mt-[5px] size-2 shrink-0 rounded-[2px]', group.swatch)}
                                    />
                                    <div className="min-w-0 flex-1">
                                        <div className="flex items-baseline justify-between gap-2">
                                            <Link
                                                href={item.href}
                                                title={item.name}
                                                onFocus={() => item.siteId !== undefined && onHover(item.siteId)}
                                                onBlur={() => onHover(null)}
                                                className="stretch-link min-w-0 truncate text-[12.5px] text-fg"
                                            >
                                                {item.name}
                                            </Link>
                                            {(item.progress || item.brief) && (
                                                <span className="shrink-0 font-mono text-[11px] text-fg-muted">
                                                    {item.progress
                                                        ? `step ${item.progress.done + (item.progress.failed ? 1 : 0)}/${provisionLabels.length}`
                                                        : item.evidence}
                                                </span>
                                            )}
                                        </div>
                                        {item.domain && (
                                            <p className="truncate text-[11px] text-fg-muted" title={item.domain}>
                                                {item.domain}
                                            </p>
                                        )}
                                        {!item.progress && !item.brief && (
                                            <p
                                                className="mt-0.5 line-clamp-2 font-mono text-[11px] leading-[1.45] text-fg-muted [overflow-wrap:anywhere]"
                                                title={item.evidence}
                                            >
                                                {item.evidence} <Time at={item.at} />
                                            </p>
                                        )}
                                    </div>
                                </li>
                            ))}
                        </ul>
                        {group.items.length > PEEK && (
                            <Link
                                href={
                                    group.key === 'down'
                                        ? '/sites?status=down'
                                        : group.key === 'deploying'
                                          ? '/sites?status=deploying'
                                          : '/sites'
                                }
                                className="mt-1 inline-block text-[12px] text-fg-muted hover:text-fg hover:underline"
                            >
                                +{group.items.length - PEEK} more
                            </Link>
                        )}
                    </div>
                ))
            )}
        </aside>
    );
}

// ---------------------------------------------------------------- metrics

function delta(first: number | null | undefined, last: number | null | undefined) {
    if (typeof first !== 'number' || typeof last !== 'number') return null;
    return last - first;
}

function MetricCard({
    title,
    value,
    unit,
    note,
    change,
    goodWhenDown,
    actions,
    children,
}: {
    title: ReactNode;
    value: ReactNode;
    unit?: string;
    note?: string;
    change?: { value: number; unit: string; decimals?: number } | null;
    /** Lower is better (response time, errors): a drop is green. */
    goodWhenDown?: boolean;
    actions?: ReactNode;
    children: ReactNode;
}) {
    const changed = change ? formatChange(change.value, change.unit, change.decimals) : null;
    const better = change ? change.value < 0 === Boolean(goodWhenDown) : false;
    return (
        <div className="ui-lift min-w-0 rounded-lg border border-line bg-panel pt-[13px] hover:border-line-strong">
            <p className="flex items-center px-3.5 text-[12px] text-fg-2">
                {title}
                {actions && <span className="ml-auto">{actions}</span>}
                {changed && (
                    <span
                        className={cn(
                            'num ml-auto text-[11px] font-medium',
                            changed === '0' ? 'text-fg-subtle' : better ? 'text-success-fg' : 'text-danger-fg',
                        )}
                    >
                        {changed}
                    </span>
                )}
            </p>
            <p className="flex items-baseline gap-1.5 px-3.5 pt-[7px]">
                <span className="num text-[21px] leading-7 font-medium tracking-[-0.03em] text-fg">{value}</span>
                {unit && <small className="num text-[11.5px] text-fg-subtle">{unit}</small>}
            </p>
            {note && <p className="num truncate px-3.5 pt-[3px] text-[10.5px] text-fg-subtle max-sm:hidden">{note}</p>}
            <div className="mt-2">{children}</div>
        </div>
    );
}

const deployRanges = ['7d', '14d'] as const;

/** Response-time and error sparklines from the fleet's last checks, and deploys per day when sent. */
function Metrics({ sites, days, summary }: { sites: SiteUnit[]; days: DeployDay[]; summary: OverviewSummary }) {
    const [range, setRange] = usePersistentChoice('sokmo:overview-range', deployRanges, '14d');
    if (range === '7d') days = days.slice(-7);
    const slots = checkSlots(sites);
    const hasChecks = slots.length >= 2;
    const lastWith = <K extends keyof CheckSlot>(key: K) =>
        [...slots].reverse().find((s) => s[key] !== null)?.[key] ?? null;
    const firstWith = <K extends keyof CheckSlot>(key: K) => slots.find((s) => s[key] !== null)?.[key] ?? null;
    const p50 = lastWith('p50') as number | null;
    const p95 = lastWith('p95') as number | null;
    const err = lastWith('errorRate') as number | null;
    const peakErr = Math.max(0, ...slots.map((s) => s.errorRate).filter((v) => v !== null));
    const pct = (v: number) => formatPercent(v, 1);
    const dayTotal = days.reduce((s, d) => s + d.succeeded + d.failed, 0);
    const dayFailed = days.reduce((s, d) => s + d.failed, 0);

    const cards: ReactNode[] = [];
    if (hasChecks && p50 !== null) {
        const d = delta(firstWith('p50') as number | null, p50);
        const p50Figure = latencyFigure(p50);
        cards.push(
            <MetricCard
                key="p50"
                title={
                    <Tip text={medianUpTip}>
                        <span>Median /up</span>
                    </Tip>
                }
                value={p50Figure.format(p50Figure.value)}
                unit={p50Figure.unit}
                note={
                    slots.at(-1)?.p50 == null
                        ? 'Last passing round'
                        : `all sites · last ${plural(slots.length, 'check')}`
                }
                change={d === null ? null : { value: d, unit: 'ms' }}
                goodWhenDown
            >
                <LineChart
                    label={`Median response time of the last ${plural(slots.length, 'check')}, last measured ${formatLatency(p50)}`}
                    points={slots.map((s) => ({ v: s.p50, t: s.t, status: s.status }))}
                    format={formatLatency}
                    grid
                    yMin={0}
                    height={60}
                    padTop={10}
                />
            </MetricCard>,
        );
    }
    if (hasChecks && p95 !== null) {
        const d = delta(firstWith('p95') as number | null, p95);
        const p95Figure = latencyFigure(p95);
        // The slow line is drawn only when the trace comes near it; otherwise it would flatten the line.
        const peak95 = Math.max(0, ...slots.map((s) => s.p95).filter((v) => v !== null));
        const showSlow = peak95 >= SLOW_MS * 0.5;
        cards.push(
            <MetricCard
                key="p95"
                title={
                    <Tip text={p95Tip}>
                        <span>p95 /up</span>
                    </Tip>
                }
                value={p95Figure.format(p95Figure.value)}
                unit={p95Figure.unit}
                note={
                    slots.at(-1)?.p95 == null
                        ? 'Last passing round'
                        : showSlow
                          ? `line = ${formatLatency(SLOW_MS)} slow`
                          : `band = p50 to p95 · slow is ${formatLatency(SLOW_MS)}`
                }
                change={d === null ? null : { value: d, unit: 'ms' }}
                goodWhenDown
            >
                <LineChart
                    label={`95th percentile response time of the last checks, last measured ${formatLatency(p95)}; slow is ${formatLatency(SLOW_MS)}`}
                    points={slots.map((s) => ({ v: s.p95, t: s.t, status: s.status, lo: s.p50, hi: s.p95 }))}
                    format={formatLatency}
                    threshold={showSlow ? { value: SLOW_MS, tone: 'warn' } : undefined}
                    grid
                    yMin={0}
                    height={60}
                    padTop={10}
                />
            </MetricCard>,
        );
    }
    if (hasChecks && err !== null) {
        cards.push(
            <MetricCard
                key="err"
                title="Failed checks"
                value={percentDigits(err, 1)}
                unit="%"
                note={`peak ${pct(peakErr)} · failed or unreachable`}
                change={{
                    value: err - ((firstWith('errorRate') as number | null) ?? err),
                    unit: 'pt',
                    decimals: 1,
                }}
                goodWhenDown
            >
                <LineChart
                    label={`Share of failed checks across the fleet, now ${pct(err)}, peak ${pct(peakErr)}`}
                    points={slots.map((s) => ({ v: s.errorRate, t: s.t, status: s.status }))}
                    format={pct}
                    tone={peakErr > 0 ? 'bad' : 'neutral'}
                    grid
                    yMin={0}
                    yAtLeast={5}
                    // A share never needs a scale above 100%.
                    yMax={peakErr > 45 ? 100 : undefined}
                    height={60}
                    padTop={10}
                />
            </MetricCard>,
        );
    }
    if (days.length > 0) {
        cards.push(
            <MetricCard
                key="deploys"
                title={
                    <Link
                        href="/deployments"
                        className="-my-1 inline-flex min-h-6 items-center hover:text-fg hover:underline"
                    >
                        Deploys per day
                    </Link>
                }
                actions={
                    <RangeControl
                        label="Deploy history"
                        options={deployRanges}
                        value={range}
                        onChange={(next) => {
                            setRange(next);
                            announce(`Chart shows the last ${Number.parseInt(next)} days.`);
                        }}
                    />
                }
                value={formatCompact(summary.deploys_today)}
                unit="today"
                note={`${formatNumber(dayTotal)} in ${plural(days.length, 'day')} · ${formatNumber(dayFailed)} failed`}
            >
                <div className="px-3.5 pb-3">
                    <Bars
                        label={`Deploys per day for ${plural(days.length, 'day')}: ${formatNumber(dayTotal)} in all, ${formatNumber(dayFailed)} failed or rolled back`}
                        height={48}
                        range={range}
                        data={days.map((d) => ({
                            id: d.date,
                            label: calendarDay(d.date),
                            detail: dayHeading(`${d.date}T12:00:00`),
                            parts: [
                                { value: d.succeeded, tone: 'ok' as const, name: 'shipped' },
                                { value: d.failed, tone: 'bad' as const, name: 'failed' },
                            ],
                        }))}
                    />
                </div>
            </MetricCard>,
        );
    }
    if (cards.length === 0) return null;
    return (
        <section
            aria-label="Metrics"
            className={cn(
                'grid grid-cols-1 gap-2.5 sm:grid-cols-2',
                cards.length === 3 && 'xl:grid-cols-3',
                cards.length >= 4 && 'xl:grid-cols-4',
            )}
        >
            {cards}
        </section>
    );
}

interface ChecklistStep {
    key: string;
    label: string;
    done: boolean;
    /** The state can't be read from here. */
    unknown?: boolean;
    detail: string;
    href: string;
    action: string;
}

/**
 * Until the first site exists: the three steps to get there, each with its
 * state from the page's props. The first open step supplies the next action.
 * GitHub's state is known only when the backend sends `github_connected`.
 */
function SetupChecklist({
    servers,
    readyServers,
    waiting,
    githubConnected,
}: {
    servers: number;
    readyServers: number;
    waiting?: string;
    githubConnected?: boolean | null;
}) {
    const githubUnknown = githubConnected === undefined || githubConnected === null;
    const steps: ChecklistStep[] = [
        {
            key: 'github',
            label: 'Connect GitHub',
            done: githubConnected === true,
            unknown: githubUnknown,
            detail: githubUnknown
                ? 'Register the Sokmo app and install it on your repositories, so pushes start deploys. Skip it if you already did.'
                : 'Register the Sokmo app and install it on your repositories, so pushes start deploys.',
            href: '/github',
            action: 'Connect GitHub',
        },
        {
            key: 'server',
            label: 'Add an app server',
            done: readyServers > 0,
            detail:
                servers > 0
                    ? readyServers > 0
                        ? `${plural(readyServers, 'server')} ready.`
                        : waiting
                          ? 'Waiting for setup'
                          : 'Not set up yet.'
                    : 'Ubuntu 24.04 or 26.04 LTS with root SSH. Sokmo installs a deploy user, a firewall, PostgreSQL and Caddy.',
            href: waiting ? `/servers/${waiting}` : servers ? '/servers' : '/servers/create',
            action: servers ? 'Finish setup' : 'Add a server',
        },
        {
            key: 'site',
            label: 'Create a site',
            done: false,
            detail:
                readyServers > 0
                    ? 'Point a domain and a GitHub repository at a ready server.'
                    : 'Needs a ready server first.',
            href: '/sites/create',
            action: 'Create a site',
        },
    ];
    const current = steps.find((step) => !step.done && !step.unknown) ?? steps.find((step) => !step.done);
    const doneCount = steps.filter((step) => step.done).length;

    return (
        <Card as="section" aria-labelledby="setup-title">
            <EmptyState
                bare
                art={current?.key === 'server' ? 'servers' : 'sites'}
                title={<span id="setup-title">Get to a first deploy</span>}
                action={current && <EmptyStateAction href={current.href}>{current.action}</EmptyStateAction>}
            >
                No sites yet · {doneCount} of {steps.length} setup steps complete.
            </EmptyState>
            <ol className="flex flex-col px-4 pb-2">
                {steps.map((step, index) => {
                    const isCurrent = step === current;
                    const blocked = step.key === 'site' && readyServers === 0;
                    return (
                        <li
                            key={step.key}
                            className="row-rule grid grid-cols-[22px_minmax(0,1fr)] items-start gap-x-3 py-4 [--rule-inset:0px] sm:grid-cols-[22px_minmax(0,1fr)_auto] sm:items-center"
                        >
                            <span
                                aria-hidden="true"
                                className={cn(
                                    'num mt-px grid size-[22px] place-items-center rounded-full border text-[11px] font-medium',
                                    step.done
                                        ? 'border-transparent bg-success-muted text-success-fg'
                                        : isCurrent
                                          ? 'border-accent-line bg-accent-muted text-accent-fg'
                                          : 'border-line-strong text-fg-subtle',
                                )}
                            >
                                {step.done ? <Check size={13} /> : index + 1}
                            </span>
                            <span className="flex min-w-0 flex-col gap-0.5">
                                <span
                                    className={cn('text-[13px] font-medium', step.done ? 'text-fg-muted' : 'text-fg')}
                                >
                                    {step.label}
                                    <span className="sr-only">
                                        {step.done ? ', done' : step.unknown ? ', not checked' : ', to do'}
                                    </span>
                                </span>
                                <span className="text-[12px] text-fg-muted">{step.detail}</span>
                            </span>
                            {!step.done && !blocked && !isCurrent && (
                                <span className="col-start-2 pt-2 sm:col-start-3 sm:pt-0">
                                    <Button href={step.href} variant="default" size="sm">
                                        {step.action}
                                    </Button>
                                </span>
                            )}
                        </li>
                    );
                })}
            </ol>
        </Card>
    );
}
