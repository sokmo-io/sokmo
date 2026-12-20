import { usePermissions } from '@/hooks/usePermissions';
import { useLivePoll } from '@/hooks/useLivePoll';
import { Link } from '@inertiajs/react';
import { useMemo, useState, type ReactNode } from 'react';

import { Banner } from '@/components/Banner';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Bars, CellGrid, LineChart, SegBar, type Cell, type CellState } from '@/components/charts';
import { openPalette } from '@/components/CommandPalette';
import { DiaryList } from '@/components/DiaryList';
import { EmptyState } from '@/components/EmptyState';
import { EmptyArt } from '@/components/illustrations';
import { Alert, Check, Plus } from '@/components/icons';
import { Icon } from '@/components/Icon';
import { Kpi } from '@/components/Kpi';
import { meterTone } from '@/components/Meters';
import { siteRank } from '@/components/ServerRack';
import { StepBar } from '@/components/Steps';
import { Time } from '@/components/Time';
import { useFleetCounts, type FleetCounts } from '@/hooks/useFleetCounts';
import { useListNav } from '@/hooks/useHotkeys';
import { useNow } from '@/hooks/useNow';
import { cn } from '@/lib/cn';
import { plural, shortSha } from '@/lib/format';
import { fleetLooks, provisionLabels, runtimeLabel, tidyNote, type IconName, type Tone } from '@/lib/status';
import type { OverviewSummary, RecentCheck, ServerSummary, SiteUnit } from '@/types/models';
import type { DeployDay, OverviewPageProps } from '@/types/pages';

/*
 * The fleet at a glance, as direction E: what is wrong in one banner, six
 * numbers, every site as a cell (coloured by its state, hover to name it,
 * arrows to move, Enter to open), what needs a look grouped by kind, the
 * fleet's response times from the last checks, and each server as a card
 * with its own sites as cells. Every figure comes from the page's props;
 * a chart whose data isn't sent is left out.
 */

/** A site answering slower than this is "slow" (amber). */
const SLOW_MS = 500;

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
                title: `${downSites[0].domain} is down.`,
                lead:
                    others > 0
                        ? `It is failing its health check; the other ${plural(others, 'site')} ${others === 1 ? 'is' : 'are'} fine. If a deploy caused it, Sokmo rolls it back by itself.`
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
                            : `All ${total} sites are down.`
                        : `${down} of ${total} sites are down.`,
                lead: 'They are failing their health checks. A deploy that caused it is rolled back by itself.',
                tone: 'bad',
            };
        }
        if (fleet.serversFailed > 0) {
            return {
                title:
                    fleet.serversFailed === 1
                        ? 'A server’s setup failed.'
                        : `${fleet.serversFailed} servers failed to set up.`,
                lead:
                    total > 0 && up === total
                        ? `Your ${plural(total, 'site')} ${total === 1 ? 'is' : 'are'} up. The failed step is below.`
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
                    ? `${deploying} sites are deploying.`
                    : first
                      ? `${first.domain} is deploying${sha ? ` ${shortSha(sha)}` : ''}.`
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
        return { title: 'Not set up yet', lead: 'Open a server to add its key and start setup.', tone: 'neutral' };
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
                    : `All ${total} sites are up.`
                : `${up} of ${total} sites are up.`,
        lead:
            waiting > 0
                ? `${plural(waiting, 'site')} ${waiting === 1 ? 'is' : 'are'} waiting for a first deploy; the rest answer their health checks.`
                : summary.rollbacks_today > 0
                  ? `${plural(summary.rollbacks_today, 'rollback')} today; every site is serving a release that passed its check.`
                  : 'Every site answers its health check.',
        tone: waiting > 0 ? 'neutral' : 'ok',
    };
}

type AttentionKind = 'down' | 'setup-failed' | 'deploying' | 'setting-up' | 'server-levels';

interface Attention {
    key: string;
    kind: AttentionKind;
    tone: Tone;
    href: string;
    name: string;
    /** What shows it: the failing answer, the release, the step. */
    evidence: string;
    /** Where it lives, e.g. the server. */
    place?: string;
    progress?: { done: number; failed: boolean };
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
    return [sha, site.response_ms !== null && site.response_ms !== undefined ? `${site.response_ms} ms` : '']
        .filter(Boolean)
        .join(' · ');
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
                name: site.domain,
                evidence: siteEvidence(site),
                place: server.name,
                mono: true,
            });
        }
    }
    const total = provisionLabels.length;
    for (const server of servers) {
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
        if (meterTone(server.disk_used_percent) === 'bad') {
            notes.push(`Disk ${Math.round(server.disk_used_percent ?? 0)}% used`);
        }
        if (meterTone(server.mem_used_percent) === 'bad') {
            notes.push(`memory ${Math.round(server.mem_used_percent ?? 0)}% used`);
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

function cellState(site: SiteUnit): CellState {
    switch (site.status) {
        case 'down':
            return 'bad';
        case 'deploying':
            return 'info';
        case 'waiting':
            return 'off';
        default:
            return isSlow(site) ? 'warn' : 'ok';
    }
}

const cellLabel: Record<CellState, string> = {
    ok: 'Healthy',
    warn: 'Slow',
    info: 'Deploying',
    bad: 'Down',
    off: 'No data',
};

function cellDetail(site: SiteUnit): string {
    if (site.status === 'down' || site.status === 'deploying') {
        return siteEvidence(site);
    }
    if (site.status === 'waiting') {
        return 'waiting for a first deploy';
    }
    return typeof site.response_ms === 'number' ? `${site.response_ms} ms` : '';
}

function lastStamp(pulse: RecentCheck[] | null | undefined): string | number | null {
    const last = pulse?.[pulse.length - 1];
    if (!last) return null;
    return last.checked_at ?? `${pulse!.length}:${last.status_code}:${last.response_ms ?? ''}`;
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
}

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
        const good = checks.filter((c) => c.status_code > 0 && c.status_code < 400);
        const times = good
            .map((c) => c.response_ms)
            .filter((v): v is number => typeof v === 'number')
            .sort((a, b) => a - b);
        slots.push({
            t: checks.find((c) => c.checked_at)?.checked_at ?? null,
            p50: times.length ? quantile(times, 0.5) : null,
            p95: times.length ? quantile(times, 0.95) : null,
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
    const fleet = useFleetCounts();
    const look = fleetLooks[fleet.overall] ?? fleetLooks.ok;
    const [hl, setHl] = useState<string | null>(null);

    const { manage, deploy } = usePermissions();
    useLivePoll(
        servers.some((server) => server.status !== 'waiting'),
        15000,
        ['summary', 'servers', 'diary', 'fleet', 'counts', 'deploys_per_day'],
    );

    const sites: Located[] = servers
        .flatMap((server) => (server.sites ?? []).map((site) => ({ site, server })))
        .sort((a, b) => siteRank(a.site) - siteRank(b.site));
    const byId = [...sites].sort((a, b) => a.site.domain.localeCompare(b.site.domain));
    const head = headline(fleet, summary, sites);
    const attention = attentionItems(sites, servers);
    const slow = sites.filter(({ site }) => isSlow(site));

    const cells: Cell[] = byId.map(({ site, server }) => {
        const state = cellState(site);
        return {
            id: site.id,
            name: site.domain,
            state,
            stateLabel: cellLabel[state],
            detail: cellDetail(site),
            place: server.name,
            href: `/sites/${site.id}`,
            stamp: lastStamp(site.pulse),
        };
    });
    const count = (state: CellState) => cells.filter((c) => c.state === state).length;

    // "Updated Ns ago" ticks between polls.
    const loadedAt = useMemo(() => Date.now(), [summary]);
    const now = useNow(1000);
    const checkedSeconds =
        summary.last_check_seconds === null || summary.last_check_seconds === undefined
            ? null
            : summary.last_check_seconds + Math.max(0, Math.round((now - loadedAt) / 1000));

    // J and K run down the "needs a look" rows and the server cards.
    const lookRows = attention.slice(0, 12);
    const nav = useListNav([...lookRows.map((item) => item.href), ...servers.map((s) => `/servers/${s.id}`)]);

    const failing = head.tone === 'bad';
    const top = attention.find((item) => item.tone === 'bad') ?? null;

    const scope = summary.servers_total > 0 && (
        <>
            <span className="num text-fg-2">{summary.sites_total}</span> {summary.sites_total === 1 ? 'site' : 'sites'}{' '}
            on <span className="num text-fg-2">{summary.servers_total}</span>{' '}
            {summary.servers_total === 1 ? 'server' : 'servers'}
            {deploy && summary.sites_total > 0 && (
                <>
                    {' '}
                    ·{' '}
                    {checkedSeconds === null ? (
                        'not checked yet'
                    ) : (
                        <>
                            checked <span className="num text-fg-2">{ago(checkedSeconds)}</span> ago
                        </>
                    )}
                </>
            )}
        </>
    );

    return (
        <>
            <header className="flex flex-wrap items-end gap-x-4 gap-y-3 pb-1">
                <div className="min-w-0 flex-1">
                    <h1 className="text-[19px] leading-tight font-semibold tracking-[-0.02em] text-fg sm:text-display">
                        Fleet overview<span className="sr-only">: {look.title}</span>
                    </h1>
                    {scope && <p className="mt-[5px] text-[12.5px] text-fg-muted">{scope}</p>}
                </div>
                <div className="flex flex-wrap gap-2 max-sm:w-full max-sm:[&>*]:flex-1">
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
                        (summary.servers_total > 0 ? (
                            <Button href="/sites/create" icon={Plus}>
                                New site
                            </Button>
                        ) : (
                            <Button href="/servers/create" icon={Plus}>
                                Add a server
                            </Button>
                        ))}
                </div>
            </header>

            {head.tone !== 'ok' && head.tone !== 'neutral' && (
                <Banner
                    tone={head.tone === 'bad' ? 'bad' : head.tone === 'info' ? 'info' : 'warn'}
                    title={head.title}
                    meta={
                        top ? (
                            <>
                                {top.name} · {top.evidence}
                                {attention.length > 1 && ` · ${plural(attention.length - 1, 'more thing')} below`}
                            </>
                        ) : undefined
                    }
                    actions={
                        failing && fleet.down === 1 && fleet.downSites[0] ? (
                            <Button size="sm" href={`/sites/${fleet.downSites[0].id}`} variant="default">
                                Open {fleet.downSites[0].domain}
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
                    servers={summary.servers_total}
                    waiting={servers.find((s) => s.status === 'waiting')?.id}
                    readyServers={servers.filter((server) => server.status === 'ready').length}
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
                            <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1">
                                <h2 id="health-title" className="text-title text-fg">
                                    Site health
                                </h2>
                                <span className="text-[12px] text-fg-muted">
                                    {plural(cells.length, 'site')} · /up every 30 s
                                </span>
                                <span className="ui-live ml-auto">
                                    <i />
                                    LIVE
                                </span>
                            </div>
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
                            <div className="mt-4 grid grid-cols-1 gap-x-6 gap-y-4 border-t border-line pt-3.5 sm:grid-cols-2">
                                <ByServer servers={servers} />
                                <ByRuntime sites={sites.map(({ site }) => site)} />
                            </div>
                        </div>
                        <NeedsALook items={attention} slow={slow} onHover={setHl} rowProps={(i) => nav.rowProps(i)} />
                    </Card>

                    <Card as="section" aria-labelledby="diary-title" className="flex min-w-0 flex-col">
                        <CardHeader
                            id="diary-title"
                            title="Diary"
                            icon="diary"
                            description="audit log"
                            actions={
                                <Link href="/audit" className="text-accent-fg hover:underline">
                                    View all
                                </Link>
                            }
                        />
                        {diary.length === 0 ? (
                            <EmptyState bare art="diary" level="h3" title="A quiet diary">
                                Every deploy, rollback and agent visit is noted here.
                            </EmptyState>
                        ) : (
                            <DiaryList entries={diary.slice(0, 7)} className="px-2 pb-2" />
                        )}
                    </Card>
                </div>
            )}

            {sites.length > 0 && (
                <Metrics sites={sites.map(({ site }) => site)} days={deploys_per_day} summary={summary} />
            )}

            {servers.length > 0 && (
                <Card as="section" aria-labelledby="servers-title">
                    <CardHeader
                        id="servers-title"
                        title="Servers"
                        icon="server"
                        description={plural(servers.length, 'server')}
                        actions={
                            <>
                                <span className="lbl tracking-[0.06em] max-sm:hidden">each cell is a site</span>
                                <Link href="/servers" className="text-accent-fg hover:underline">
                                    All servers
                                </Link>
                            </>
                        }
                    />
                    <ul className="grid grid-cols-1 gap-2.5 px-4 pt-1 pb-4 md:grid-cols-2 xl:grid-cols-3">
                        {servers.map((server, i) => (
                            <ServerCard key={server.id} server={server} {...nav.rowProps(lookRows.length + i)} />
                        ))}
                    </ul>
                </Card>
            )}
        </>
    );
}

function ago(seconds: number): string {
    if (seconds < 60) return `${seconds}s`;
    if (seconds < 3600) return `${Math.floor(seconds / 60)}m ${String(seconds % 60).padStart(2, '0')}s`;
    return `${Math.floor(seconds / 3600)}h`;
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
    const okChecks = checks.filter((c) => c.status_code > 0 && c.status_code < 400).length;
    const okShare = checks.length ? (okChecks / checks.length) * 100 : null;

    return (
        <section aria-label="Key numbers" className="grid grid-cols-2 gap-2 sm:grid-cols-3 sm:gap-2.5 xl:grid-cols-6">
            <Kpi
                label="Sites up"
                icon="site"
                tone="ok"
                value={up}
                unit={`/${total}`}
                foot={slow > 0 ? `${slow} slow · over ${SLOW_MS} ms` : 'all answer /up'}
            />
            <Kpi
                label="Down"
                icon="alert"
                tone="bad"
                value={fleet.down}
                unit={fleet.down === 1 ? 'site' : 'sites'}
                alarm={fleet.down > 0}
                foot={
                    fleet.down === 0
                        ? 'none'
                        : downServers.length === 1
                          ? `all on ${downServers[0]}`
                          : `on ${plural(downServers.length, 'server')}`
                }
            />
            <Kpi
                label="Deploying"
                icon="rocket"
                tone="info"
                value={fleet.deploying}
                unit="now"
                foot={deploying[0] ? deploying[0].site.domain : 'nothing running'}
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
            {med !== null ? (
                <Kpi
                    label="Median /up"
                    icon="clock"
                    tone="neutral"
                    value={Math.round(med)}
                    unit="ms"
                    foot={p95 !== null ? `p95 ${Math.round(p95)} ms` : undefined}
                />
            ) : (
                <Kpi label="Median /up" icon="clock" tone="neutral" value="n/a" foot="no answers yet" />
            )}
            {okShare !== null ? (
                <Kpi
                    label="Checks ok"
                    icon="health"
                    tone={okShare >= 99.9 ? 'ok' : okShare >= 99 ? 'warn' : 'bad'}
                    value={okShare}
                    decimals={okShare === 100 ? 0 : 2}
                    unit="%"
                    foot={`${okChecks} of ${checks.length} · last checks`}
                />
            ) : (
                <Kpi label="Checks ok" icon="health" tone="neutral" value="n/a" foot="no checks yet" />
            )}
        </section>
    );
}

// ---------------------------------------------------------------- health card parts

function ByServer({ servers }: { servers: ServerSummary[] }) {
    const most = Math.max(1, ...servers.map((s) => s.sites?.length ?? 0));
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
                {servers.map((server) => {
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
                                    const n = own.filter((site) => cellState(site) === state).length;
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
                        <span className="truncate font-mono text-fg-2">Laravel {runtimeLabel[runtime] ?? runtime}</span>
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
    { key: 'setup-failed', label: 'Setup failed', swatch: 'bg-cell-bad', text: 'text-danger-fg' },
    { key: 'slow', label: 'Slow', swatch: 'bg-cell-warn', text: 'text-attention-fg' },
    { key: 'server-levels', label: 'Server needs a look', swatch: 'bg-cell-warn', text: 'text-attention-fg' },
    { key: 'deploying', label: 'Deploying', swatch: 'bg-cell-info', text: 'text-info-fg' },
    { key: 'setting-up', label: 'Setting up', swatch: 'bg-cell-info', text: 'text-info-fg' },
];

const PEEK = 5;

/** What needs a look, grouped by kind; the first group leads with a big count. */
function NeedsALook({
    items,
    slow,
    onHover,
    rowProps,
}: {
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
            name: site.domain,
            evidence: `${site.response_ms} ms`,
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
                <div className="flex flex-1 flex-col items-center justify-center gap-2 py-8 text-center">
                    <span className="grid size-10 place-items-center rounded-xl bg-success-muted text-success-fg">
                        <Check size={20} aria-hidden="true" />
                    </span>
                    <p className="mt-1 font-medium text-fg">All clear</p>
                    <p className="max-w-[200px] text-[12.5px] text-fg-muted">
                        Every site answers its health check. Problems will show up here.
                    </p>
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
                                    className="kbd-row relative -mx-2 flex items-center gap-[9px] rounded-md px-2 py-1.5 transition-colors duration-[120ms] hover:bg-hover"
                                >
                                    <i
                                        aria-hidden="true"
                                        className={cn('size-2 shrink-0 rounded-[2px]', group.swatch)}
                                    />
                                    <Link
                                        href={item.href}
                                        title={item.name}
                                        onFocus={() => item.siteId !== undefined && onHover(item.siteId)}
                                        onBlur={() => onHover(null)}
                                        className="stretch-link min-w-0 truncate text-[12.5px] text-fg"
                                    >
                                        {item.name}
                                    </Link>
                                    <span
                                        className="ml-auto min-w-0 max-w-[55%] shrink truncate text-right font-mono text-[11px] text-fg-muted"
                                        title={item.evidence}
                                    >
                                        {item.progress
                                            ? `step ${item.progress.done + (item.progress.failed ? 1 : 0)}/${provisionLabels.length}`
                                            : item.evidence}
                                    </span>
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
    children,
}: {
    title: string;
    value: ReactNode;
    unit?: string;
    note?: string;
    change?: string | null;
    /** Lower is better (response time, errors): a drop is green. */
    goodWhenDown?: boolean;
    children: ReactNode;
}) {
    const bad = change ? (goodWhenDown ? !change.startsWith('−') && change !== '0' : change.startsWith('−')) : false;
    return (
        <div className="ui-lift min-w-0 rounded-lg border border-line bg-panel pt-[13px] hover:border-line-strong">
            <p className="flex items-center px-3.5 text-[12px] text-fg-2">
                {title}
                {change && (
                    <span
                        className={cn(
                            'num ml-auto text-[11px] font-medium',
                            bad ? 'text-danger-fg' : 'text-success-fg',
                        )}
                    >
                        {change}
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

function signed(n: number, unit: string, digits = 0): string {
    const v = Number(n.toFixed(digits));
    if (v === 0) return '0';
    return `${v > 0 ? '+' : '−'}${Math.abs(v).toFixed(digits)}${unit}`;
}

/** Response-time and error sparklines from the fleet's last checks, and deploys per day when sent. */
function Metrics({ sites, days, summary }: { sites: SiteUnit[]; days: DeployDay[]; summary: OverviewSummary }) {
    const slots = checkSlots(sites);
    const hasChecks = slots.length >= 2 && slots.some((s) => s.p50 !== null);
    const lastWith = <K extends keyof CheckSlot>(key: K) =>
        [...slots].reverse().find((s) => s[key] !== null)?.[key] ?? null;
    const firstWith = <K extends keyof CheckSlot>(key: K) => slots.find((s) => s[key] !== null)?.[key] ?? null;
    const p50 = lastWith('p50') as number | null;
    const p95 = lastWith('p95') as number | null;
    const err = lastWith('errorRate') as number | null;
    const peakErr = Math.max(0, ...slots.map((s) => s.errorRate ?? 0));
    const ms = (v: number) => `${Math.round(v)} ms`;
    const pct = (v: number) => `${v.toFixed(1)} %`;
    const dayTotal = days.reduce((s, d) => s + d.succeeded + d.failed, 0);
    const dayFailed = days.reduce((s, d) => s + d.failed, 0);

    const cards: ReactNode[] = [];
    if (hasChecks && p50 !== null) {
        const d = delta(firstWith('p50') as number | null, p50);
        cards.push(
            <MetricCard
                key="p50"
                title="Median /up"
                value={Math.round(p50)}
                unit="ms"
                note={`all sites · last ${slots.length} checks`}
                change={d === null ? null : signed(d, ' ms')}
                goodWhenDown
            >
                <LineChart
                    label={`Median response time of the last ${slots.length} checks, now ${ms(p50)}`}
                    points={slots.map((s) => ({ v: s.p50, t: s.t }))}
                    format={ms}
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
        // The slow line is drawn only when the trace comes near it; otherwise it would flatten the line.
        const peak95 = Math.max(0, ...slots.map((s) => s.p95 ?? 0));
        const showSlow = peak95 >= SLOW_MS * 0.5;
        cards.push(
            <MetricCard
                key="p95"
                title="p95 /up"
                value={Math.round(p95)}
                unit="ms"
                note={showSlow ? `line = ${SLOW_MS} ms slow` : `band = p50 to p95 · slow is ${SLOW_MS} ms`}
                change={d === null ? null : signed(d, ' ms')}
                goodWhenDown
            >
                <LineChart
                    label={`95th percentile response time of the last checks, now ${ms(p95)}; slow is ${SLOW_MS} ms`}
                    points={slots.map((s) => ({ v: s.p95, t: s.t, lo: s.p50, hi: s.p95 }))}
                    format={ms}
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
                value={err.toFixed(err === 0 ? 0 : 1)}
                unit="%"
                note={`peak ${peakErr.toFixed(1)} % · non-2xx answers`}
                change={signed(err - ((firstWith('errorRate') as number | null) ?? err), ' pt', 1)}
                goodWhenDown
            >
                <LineChart
                    label={`Share of failed checks across the fleet, now ${pct(err)}, peak ${pct(peakErr)}`}
                    points={slots.map((s) => ({ v: s.errorRate, t: s.t }))}
                    format={pct}
                    tone={peakErr > 0 ? 'bad' : 'neutral'}
                    grid
                    yMin={0}
                    yMax={Math.max(5, peakErr * 1.2)}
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
                title="Deploys per day"
                value={summary.deploys_today}
                unit="today"
                note={`${dayTotal} in ${days.length} days · ${dayFailed} failed`}
            >
                <div className="px-3.5 pb-3">
                    <Bars
                        label={`Deploys per day for ${days.length} days: ${dayTotal} in all, ${dayFailed} failed or rolled back`}
                        height={48}
                        data={days.map((d) => ({
                            label: d.date.slice(5),
                            detail: d.date,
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

// ---------------------------------------------------------------- servers

function Level({ label, icon, percent }: { label: string; icon: IconName; percent: number | null | undefined }) {
    const has = typeof percent === 'number';
    const tone = meterTone(percent);
    return (
        <div className="grid grid-cols-[52px_minmax(0,1fr)_38px] items-center gap-2.5 font-mono text-[10.5px] text-fg-muted">
            <span className="flex items-center gap-1.5">
                <Icon name={icon} size={14} className="text-fg-2" />
                {label}
            </span>
            <span
                className={cn(
                    'h-1 overflow-hidden rounded-[2px]',
                    has
                        ? 'bg-line'
                        : 'bg-[repeating-linear-gradient(-45deg,var(--color-line)_0_2px,transparent_2px_5px)]',
                )}
            >
                {has && (
                    <i
                        className={cn(
                            'ui-meter block h-full rounded-[2px]',
                            tone === 'bad' ? 'bg-danger-fg' : tone === 'warn' ? 'bg-attention-fg' : 'bg-fg-2',
                        )}
                        style={{ ['--v' as string]: `${Math.min(100, Math.max(0, percent))}%` }}
                    />
                )}
            </span>
            <span
                className={cn(
                    'text-right',
                    !has
                        ? 'text-fg-subtle'
                        : tone === 'bad'
                          ? 'text-danger-fg'
                          : tone === 'warn'
                            ? 'text-attention-fg'
                            : 'text-fg-2',
                )}
            >
                {has ? `${Math.round(percent)}%` : '—'}
                <span className="sr-only"> {label} used</span>
            </span>
        </div>
    );
}

/** A server as a card: state, name, size, its sites as cells, CPU, memory and disk. */
function ServerCard({ server, ...keys }: { server: ServerSummary } & Record<string, unknown>) {
    const failed = server.status === 'failed';
    const waiting = server.status === 'waiting';
    const settingUp = server.status === 'provisioning';
    const own = [...(server.sites ?? [])].sort((a, b) => a.domain.localeCompare(b.domain));
    const done = Math.min(Math.max(server.provision_step, 0), provisionLabels.length);
    const measured = [server.cpu_percent, server.mem_used_percent, server.disk_used_percent].some(
        (v) => typeof v === 'number',
    );
    const cells: Cell[] = own.map((site) => {
        const state = cellState(site);
        return {
            id: site.id,
            name: site.domain,
            state,
            stateLabel: cellLabel[state],
            detail: cellDetail(site),
            href: `/sites/${site.id}`,
            stamp: lastStamp(site.pulse),
        };
    });
    const dot = waiting ? 'bg-fg-subtle' : failed ? 'bg-danger-fg' : settingUp ? 'bg-info-fg' : 'bg-success-fg';
    return (
        <li
            {...keys}
            className={cn(
                'kbd-row ui-lift relative flex min-w-0 flex-col rounded-lg border bg-sunken px-[13px] py-3',
                failed
                    ? 'border-danger-line bg-[linear-gradient(180deg,var(--color-danger-muted),transparent_55%)]'
                    : 'border-line hover:border-line-strong',
            )}
        >
            <div className="flex min-w-0 items-center gap-2">
                <span aria-hidden="true" className={cn('size-[7px] shrink-0 rounded-full', dot)} />
                <Link
                    href={`/servers/${server.id}`}
                    className="stretch-link min-w-0 truncate font-mono text-[12.5px] font-medium text-fg"
                    title={server.name}
                >
                    {server.name}
                </Link>
                <span className="num ml-auto shrink-0 text-[11px] text-fg-subtle">{plural(own.length, 'site')}</span>
            </div>
            <p className="mt-[3px] flex min-w-0 items-center gap-1.5 truncate font-mono text-[11px] text-fg-subtle">
                {[server.size_label, server.ip_address].filter(Boolean).join(' · ')}
            </p>
            {failed && (
                <>
                    <p className="mt-2.5 mb-2 flex items-center gap-2 rounded-md bg-danger-muted px-2.5 py-2 text-[12px] text-danger-fg">
                        <Alert size={14} aria-hidden="true" className="shrink-0" />
                        <span className="min-w-0 flex-1">
                            Setup failed at step {done + 1}/{provisionLabels.length}
                        </span>
                        <span aria-hidden="true" className="text-[11.5px] underline underline-offset-2">
                            Log
                        </span>
                    </p>
                    <StepBar total={provisionLabels.length} done={done} failed className="mb-2.5" />
                </>
            )}
            {waiting && (
                <p className="mt-2.5 rounded-md bg-raised px-2.5 py-2 text-[12px] text-fg-2">Waiting for its key</p>
            )}
            {settingUp && (
                <>
                    <p className="mt-2.5 mb-2 rounded-md bg-info-muted px-2.5 py-2 text-[12px] text-info-fg">
                        Setting up · step {Math.min(done + 1, provisionLabels.length)}/{provisionLabels.length}:{' '}
                        {provisionLabels[Math.min(done, provisionLabels.length - 1)].toLowerCase()}
                    </p>
                    <StepBar total={provisionLabels.length} done={done} className="mb-2.5" />
                </>
            )}
            <div className="relative z-10 my-3 min-h-8">
                {cells.length > 0 ? (
                    <CellGrid cells={cells} size="small" label={`Sites on ${server.name}`} />
                ) : (
                    <p className="text-[11.5px] text-fg-subtle">No sites yet.</p>
                )}
            </div>
            <div className="flex flex-col gap-[7px]">
                <Level label="CPU" icon="cpu" percent={server.cpu_percent} />
                <Level label="MEM" icon="memory" percent={server.mem_used_percent} />
                <Level label="DISK" icon="disk" percent={server.disk_used_percent} />
            </div>
            <div className="mt-auto flex justify-between gap-2 pt-3 font-mono text-[10.5px] text-fg-subtle">
                <span>
                    {measured && server.metrics_at ? (
                        <Time at={server.metrics_at} mode="short" prefix="measured " />
                    ) : failed ? (
                        'no metrics'
                    ) : (
                        'not measured yet'
                    )}
                </span>
                {server.reboot_required && <span className="text-attention-fg">reboot needed</span>}
            </div>
        </li>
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
 * state from the page's props. The first open step gets the primary button.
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
            href: '/settings/github',
            action: 'Connect GitHub',
        },
        {
            key: 'server',
            label: 'Add a server',
            done: readyServers > 0,
            detail:
                servers > 0
                    ? readyServers > 0
                        ? `${plural(readyServers, 'server')} ready.`
                        : waiting
                          ? 'Waiting for its key'
                          : 'Not set up yet.'
                    : 'Ubuntu 24.04 with root SSH. Sokmo installs a deploy user, a firewall, PostgreSQL and Caddy.',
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
        <Card
            as="section"
            aria-labelledby="setup-title"
            className="grid grid-cols-1 md:grid-cols-[200px_minmax(0,1fr)]"
        >
            <div className="flex items-center justify-center border-b border-line p-6 md:border-r md:border-b-0">
                <EmptyArt name={servers > 0 ? 'sites' : 'servers'} />
            </div>
            <div className="min-w-0">
                <CardHeader
                    id="setup-title"
                    title="Get to a first deploy"
                    icon="rocket"
                    description={servers > 0 ? 'No sites yet' : 'No servers yet'}
                    actions={
                        <span className="num text-fg-muted">
                            {doneCount} of {steps.length} done
                        </span>
                    }
                />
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
                                        className={cn(
                                            'text-[13px] font-medium',
                                            step.done ? 'text-fg-muted' : 'text-fg',
                                        )}
                                    >
                                        {step.label}
                                        <span className="sr-only">
                                            {step.done ? ', done' : step.unknown ? ', not checked' : ', to do'}
                                        </span>
                                    </span>
                                    <span className="text-[12px] text-fg-muted">{step.detail}</span>
                                </span>
                                {!step.done && !blocked && (
                                    <span className="col-start-2 pt-2 sm:col-start-3 sm:pt-0">
                                        <Button href={step.href} variant={isCurrent ? 'primary' : 'default'} size="sm">
                                            {step.action}
                                        </Button>
                                    </span>
                                )}
                            </li>
                        );
                    })}
                </ol>
            </div>
        </Card>
    );
}
