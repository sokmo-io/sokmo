import { Link, usePage, usePoll } from '@inertiajs/react';
import { ArrowRight } from 'lucide-react';

import { OyenIcon } from '@/components/Art';
import { Badge } from '@/components/Badge';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { openPalette } from '@/components/CommandPalette';
import { DiaryList } from '@/components/DiaryList';
import { EmptyState } from '@/components/EmptyState';
import { PageHeader } from '@/components/PageHeader';
import { RackUnit, ServerRow, siteRank } from '@/components/ServerRack';
import { cn } from '@/lib/cn';
import { plural, shortSha } from '@/lib/format';
import { moods } from '@/lib/oyen';
import type { OverviewSummary, ServerSummary, SiteUnit } from '@/types/models';
import type { OverviewPageProps } from '@/types/pages';
import type { OyenMood } from '@/types/shared';

function findSite(servers: ServerSummary[], status: SiteUnit['status']): SiteUnit | undefined {
    for (const server of servers) {
        const site = server.sites.find((candidate) => candidate.status === status);
        if (site) {
            return site;
        }
    }
    return undefined;
}

function checkedAgo(seconds: number | null | undefined): string {
    if (seconds === null || seconds === undefined || !Number.isFinite(seconds)) {
        return '';
    }
    if (seconds < 60) {
        return `Checked ${seconds} s ago`;
    }
    return `Checked ${Math.round(seconds / 60)} min ago`;
}

function heroCopy(mood: OyenMood, summary: OverviewSummary, servers: ServerSummary[]): string {
    const deploying = findSite(servers, 'deploying');
    const down = findSite(servers, 'down');

    switch (mood) {
        case 'focused':
            return deploying
                ? `${deploying.domain} is shipping${deploying.release_sha ? ` ${shortSha(deploying.release_sha)}` : ''}. Its health is checked before anyone sees it.`
                : 'A deploy is running. Oyen checks the health of every release before anyone sees it.';
        case 'shocked':
            return down
                ? `${down.domain} is failing its health check. If a deploy caused it, Oyen rolls it back on his own.`
                : 'Something just failed. Oyen is looking at it; the details are in the diary below.';
        case 'smug':
            return 'A deploy failed its health check, so Oyen put the last good release back. Your sites are up. Open the deploy to see why it failed.';
        default: {
            if (summary.sites_total === 0) {
                return summary.servers_total === 0
                    ? 'No servers yet. Bring one home and Oyen will keep watch over it.'
                    : 'Your servers are ready and waiting for their first site.';
            }
            const rollbacks =
                summary.rollbacks_today > 0
                    ? ` Oyen rolled back ${plural(summary.rollbacks_today, 'deploy')} today and went back to sleep.`
                    : '';
            return `${summary.sites_up} of ${summary.sites_total} sites are up and nothing needs you right now.${rollbacks}`;
        }
    }
}

/** The Overview shows this many sites; the rest are on the Sites page. */
const SITE_ROWS = 8;

export default function Overview({ summary, servers, diary }: OverviewPageProps) {
    const mood = usePage().props.oyen?.mood ?? 'sleepy';
    const look = moods[mood];

    usePoll(15000, { only: ['summary', 'servers', 'diary', 'oyen'] });

    // Every site with its server, problems first.
    const sites = servers
        .flatMap((server) => (server.sites ?? []).map((site) => ({ site, server: server.name })))
        .sort((a, b) => siteRank(a.site) - siteRank(b.site));
    const shownSites = sites.slice(0, SITE_ROWS);
    const checked = checkedAgo(summary.last_check_seconds);

    return (
        <>
            <PageHeader
                title="Overview"
                badge={
                    <span className="inline-flex items-center gap-1.5">
                        <OyenIcon name={look.face} size={20} alt="" className="rounded-full" />
                        <Badge tone={look.chipTone}>{look.chip}</Badge>
                    </span>
                }
                description={
                    <p>
                        <span className="font-medium text-fg">{look.title}</span> {heroCopy(mood, summary, servers)}
                        {checked && <span className="text-fg-subtle"> {checked}.</span>}
                    </p>
                }
                actions={
                    summary.sites_total > 0 ? (
                        <>
                            {summary.servers_total > 0 && (
                                <Button href="/servers/create" variant="default" icon="server">
                                    Add a server
                                </Button>
                            )}
                            <Button
                                icon="deploy"
                                onClick={() => openPalette('deploy ')}
                                aria-haspopup="dialog"
                                aria-keyshortcuts="Meta+K Control+K"
                            >
                                Deploy…
                            </Button>
                        </>
                    ) : (
                        <Button
                            href={summary.servers_total > 0 ? '/sites/create' : '/servers/create'}
                            icon={summary.servers_total > 0 ? 'site' : 'server'}
                        >
                            {summary.servers_total > 0 ? 'Create your first site' : 'Add your first server'}
                        </Button>
                    )
                }
            />

            <ul
                className="grid grid-cols-2 overflow-hidden rounded-md border border-line lg:grid-cols-4"
                aria-label="Today at a glance"
            >
                <Stat
                    label="Sites up"
                    value={`${summary.sites_up}/${summary.sites_total}`}
                    tone={summary.sites_up < summary.sites_total ? 'bad' : undefined}
                />
                <Stat
                    label="Servers"
                    value={String(summary.servers_total)}
                    note={summary.servers_provisioning > 0 ? `${summary.servers_provisioning} setting up` : undefined}
                />
                <Stat label="Deploys today" value={String(summary.deploys_today)} />
                <Stat label="Rollbacks today" value={String(summary.rollbacks_today)} />
            </ul>

            {servers.length === 0 ? (
                <EmptyState
                    scene="empty-servers"
                    title="No servers yet"
                    action={
                        <Button href="/servers/create" icon="server">
                            Add your first server
                        </Button>
                    }
                >
                    Give Oyen a fresh Ubuntu 24.04 server and he sets it up: the sokmo user, a firewall, PostgreSQL and
                    Caddy.
                </EmptyState>
            ) : (
                <div className="grid grid-cols-1 items-start gap-6 xl:grid-cols-[minmax(0,1fr)_340px]">
                    <div className="flex min-w-0 flex-col gap-6">
                        <Card as="section" aria-labelledby="sites-title">
                            <CardHeader
                                id="sites-title"
                                title="Sites"
                                actions={<ViewAll href="/sites" label={`All ${plural(sites.length, 'site')}`} />}
                            />
                            {sites.length === 0 ? (
                                <p className="px-4 py-6 text-sm text-fg-muted">
                                    No sites yet.{' '}
                                    <Link href="/sites/create" className="font-medium text-accent-fg hover:underline">
                                        Create your first site
                                    </Link>
                                </p>
                            ) : (
                                <ul className="flex flex-col divide-y divide-line-muted">
                                    {shownSites.map(({ site, server }) => (
                                        <RackUnit key={site.id} site={site} server={server} />
                                    ))}
                                </ul>
                            )}
                            {sites.length > SITE_ROWS && (
                                <Link
                                    href="/sites"
                                    className="focus-inset flex h-10 items-center justify-center rounded-b-md border-t border-line-muted text-[13px] font-medium text-fg-muted hover:bg-subtle hover:text-fg"
                                >
                                    {sites.length - SITE_ROWS} more on the Sites page
                                </Link>
                            )}
                        </Card>

                        <Card as="section" aria-labelledby="servers-title">
                            <CardHeader
                                id="servers-title"
                                title="Servers"
                                actions={<ViewAll href="/servers" label={`All ${plural(servers.length, 'server')}`} />}
                            />
                            <ul className="flex flex-col divide-y divide-line-muted">
                                {servers.map((server) => (
                                    <ServerRow key={server.id} server={server} />
                                ))}
                            </ul>
                        </Card>
                    </div>

                    <section aria-labelledby="diary-title" className="flex min-w-0 flex-col gap-3">
                        <div className="flex min-h-8 items-center justify-between gap-2">
                            <h2 id="diary-title" className="text-sm font-semibold">
                                Recent activity
                            </h2>
                            <ViewAll href="/audit" label="Full diary" />
                        </div>
                        {diary.length === 0 ? (
                            <p className="text-sm text-fg-muted">
                                Nothing yet. Every deploy, rollback and agent visit is noted here.
                            </p>
                        ) : (
                            <DiaryList entries={diary} />
                        )}
                    </section>
                </div>
            )}
        </>
    );
}

function ViewAll({ href, label }: { href: string; label: string }) {
    return (
        <Link
            href={href}
            className="inline-flex items-center gap-1 rounded-sm text-[13px] text-fg-muted hover:text-accent-fg"
        >
            {label}
            <ArrowRight size={14} aria-hidden="true" />
        </Link>
    );
}

function Stat({ label, value, note, tone }: { label: string; value: string; note?: string; tone?: 'bad' }) {
    return (
        <li className="flex min-w-0 flex-col gap-1 border-line-muted px-4 py-3 not-last:border-r max-lg:nth-2:border-r-0 max-lg:nth-[-n+2]:border-b">
            <span className="text-xs text-fg-muted">{label}</span>
            <span className={cn('nums text-xl leading-tight font-semibold', tone === 'bad' && 'text-danger-fg')}>
                {value}
            </span>
            {note && <span className="text-xs text-attention-fg">{note}</span>}
        </li>
    );
}
