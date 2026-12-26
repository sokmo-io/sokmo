import { Link, usePage } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { StateDot } from '@/components/FilterTiles';
import { ChevronRight, Site } from '@/components/icons';
import { ProviderMark } from '@/components/icons/Chips';
import { PageHeader } from '@/components/PageHeader';
import { Flow } from '@/components/protection/Flow';
import { StatusMark } from '@/components/StatusLed';
import { useNow } from '@/hooks/useNow';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { formatNumber, plural } from '@/lib/format';
import {
    countOf,
    countsFrom,
    MAYBE_COUNTED,
    maybeCounted,
    HELD,
    OFF_WAITS,
    sayFarMore,
    sumSince,
    UNKNOWN_COUNTED,
    WAITS,
} from '@/lib/protection';
import { siteTabHref } from '@/lib/siteParts';
import type { ProtectionListed, SiteProtection } from '@/types/models';
import type { ProtectionSite, SitesProtectionPageProps } from '@/types/pages';

const crumbs = [{ label: 'Sites', href: '/sites' }, { label: 'Protection' }];

const modes: Array<{ mode: ProtectionListed; name: string; color: string }> = [
    { mode: 'on', name: 'On', color: 'bg-cell-ok' },
    { mode: 'watch', name: 'Watch', color: 'bg-cell-info' },
    { mode: 'off', name: 'Off', color: 'bg-cell-neutral' },
    { mode: 'off_waits', name: WAITS, color: 'bg-cell-warn' },
];

const HERE = '/sites/protection';
/** With fewer sites than this, the list itself is short enough to read. */
const SHORT = 5;

type Need = keyof SitesProtectionPageProps['needs'];

const needed: Record<Need, string> = {
    alerts: 'refuse far more than usual',
    to_look_at: 'finished Watch with something to look at',
    ready: 'finished Watch and found only scanners',
};

/** Protection of all sites: what needs somebody first, then every site with its mode. */
export default function SitesProtection({ counts, needs, held = 0, sites, only }: SitesProtectionPageProps) {
    const total = counts.on + counts.watch + counts.off + counts.off_waits;
    const waiting = needs.alerts.total + needs.to_look_at.total + needs.ready.total;
    if (only)
        return (
            <>
                <PageHeader title="Protection" crumbs={crumbs} />
                <OnlySite only={only} />
            </>
        );
    return (
        <>
            <PageHeader
                title="Protection"
                crumbs={crumbs}
                description={
                    total === 0
                        ? 'Each site gets its own protection. You have no site yet.'
                        : held > 0
                          ? `Sokmo went back to an older copy of itself. The settings of ${plural(held, 'site')} wait until you send them on ${held === 1 ? 'its' : 'their'} Protection tab.`
                          : waiting === 0 &&
                            (counts.on === total
                                ? 'It is on for every site. Nothing needs you.'
                                : 'Nothing needs you now.')
                }
            />
            {waiting > 0 && <Needs needs={needs} waiting={waiting} rest={held > 0 ? 0 : total - waiting} />}
            {total > 0 && <AllSites counts={counts} total={total} sites={sites} />}
        </>
    );
}

function Needs({
    needs: { alerts, to_look_at, ready },
    waiting,
    rest,
}: {
    needs: SitesProtectionPageProps['needs'];
    waiting: number;
    /** So many need nothing. */
    rest: number;
}) {
    const alert = alerts.total === 1 ? alerts.sites[0] : undefined;
    return (
        <Card as="section" aria-labelledby="protection-needs">
            <h2 id="protection-needs" className="px-4 py-3.5 text-[14px] leading-5 font-medium text-pretty">
                {waiting === 1 ? '1 site needs a look.' : `${formatNumber(waiting)} sites need a look.`}
                {rest > 0 && ` The other ${rest === 1 ? 'one needs' : `${formatNumber(rest)} need`} nothing now.`}
            </h2>
            <ul className="divide-y divide-line-muted border-t border-line-muted">
                {alert ? (
                    <NeedRow
                        tone="warn"
                        title={sayFarMore(alert.check, alert.site.domain)}
                        about={`${countOf(alert.check, alert.refused)}${alert.before_days > 0 ? `, ${formatNumber(alert.before)} in the ${plural(alert.before_days, 'day')} before` : ''}.`}
                        href={siteTabHref(alert.site.id, 'protection')}
                        button="See why"
                    />
                ) : (
                    <Group
                        need="alerts"
                        tone="warn"
                        total={alerts.total}
                        sites={alerts.sites.map(({ site }) => site)}
                    />
                )}
                <Group need="to_look_at" tone="warn" {...to_look_at} />
                <Group need="ready" tone="ok" {...ready} />
            </ul>
        </Card>
    );
}

/** Sites that need the same. One of them opens at once, more open as the list below. */
function Group({
    need,
    tone,
    total,
    sites,
}: {
    need: Need;
    tone: 'warn' | 'ok';
    total: number;
    sites: ProtectionSite[];
}) {
    const [first] = sites;
    if (total === 0 || !first) return null;
    const more = total - sites.length;
    const names = sites.map(({ name }) => name);
    const listed =
        more > 0
            ? `${names.join(', ')} and ${formatNumber(more)} more`
            : `${names.slice(0, -1).join(', ')} and ${names.at(-1)}`;
    return total === 1 ? (
        <NeedRow
            tone={tone}
            title={`${first.domain} ${needed[need]}`}
            about={need === 'ready' ? 'It is ready to turn on.' : 'Only you know whether your visitors sent these.'}
            href={siteTabHref(first.id, 'protection')}
            button="Open the site"
        />
    ) : (
        <NeedRow
            tone={tone}
            title={`${formatNumber(total)} sites ${needed[need]}`}
            about={`${listed}.`}
            href={`${HERE}?needs=${need}`}
            button={`See the ${formatNumber(total)} sites`}
        />
    );
}

function NeedRow({
    tone,
    title,
    about,
    href,
    button,
}: {
    tone: 'warn' | 'ok';
    title: string;
    about: string;
    href: string;
    button: string;
}) {
    return (
        <li className="grid grid-cols-[12px_minmax(0,1fr)] items-start gap-x-3.5 gap-y-2.5 px-4 py-3 sm:grid-cols-[12px_minmax(0,1fr)_auto] sm:items-center">
            <span className="grid h-5 place-items-center sm:h-auto">
                <StatusMark tone={tone} size={12} />
            </span>
            <div className="min-w-0">
                <h3 className="text-[13px] leading-5 font-medium text-pretty [overflow-wrap:anywhere]">{title}</h3>
                <p className="text-[12px] leading-4 text-pretty text-fg-muted [overflow-wrap:anywhere]">{about}</p>
            </div>
            <Button
                size="sm"
                variant="default"
                href={href}
                preserveScroll
                className="max-sm:col-start-2 max-sm:justify-self-end"
            >
                {button}
            </Button>
        </li>
    );
}

const tile =
    'ui-press inline-flex h-8 items-center gap-2 rounded-md border px-3 text-[12.5px] max-sm:h-11 max-sm:px-3.5 pointer-coarse:h-11';

function AllSites({
    counts,
    total,
    sites: { rows, page, pages },
}: Pick<SitesProtectionPageProps, 'counts' | 'sites'> & { total: number }) {
    const query = new URLSearchParams(usePage().url.split('?')[1] ?? '');
    const mode = query.get('mode');
    const need = query.get('needs') as Need | null;
    const short = total <= SHORT;
    const at = (next: number) => {
        const to = new URLSearchParams(query);
        to.set('page', String(next));
        return `${HERE}?${to}`;
    };
    const filter = (href: string, chosen: boolean, children: ReactNode) => (
        <Link
            key={href}
            href={href}
            preserveScroll
            aria-current={chosen ? 'true' : undefined}
            className={cn(
                tile,
                chosen
                    ? 'border-accent-line bg-accent-muted text-fg'
                    : 'border-line text-fg-2 hover:border-line-strong',
            )}
        >
            {children}
        </Link>
    );
    return (
        <Card as="section" aria-labelledby="protection-sites" className="overflow-hidden">
            <CardHeader
                id="protection-sites"
                title={need && need in needed ? `Sites that ${needed[need]}` : 'All sites'}
                icon={Site}
            />
            {!short && (
                <div className="flex flex-col gap-3 border-t border-line-muted px-4 py-3.5">
                    <div aria-hidden="true" className="flex h-3 gap-[3px]">
                        {modes.map(
                            ({ mode: one, color }) =>
                                counts[one] > 0 && (
                                    <i
                                        key={one}
                                        className={cn('min-w-1.5 rounded-[4px]', color)}
                                        style={{ flex: `${counts[one]} 1 0` }}
                                    />
                                ),
                        )}
                    </div>
                    <nav aria-label="Show only" className="grid grid-cols-2 gap-1.5 sm:flex sm:flex-wrap">
                        {filter(
                            HERE,
                            !mode && !need,
                            <>
                                All <span className="num font-medium text-fg">{formatNumber(total)}</span>
                            </>,
                        )}
                        {modes.map(
                            ({ mode: one, name, color }) =>
                                (one !== 'off_waits' || counts[one] > 0) &&
                                filter(
                                    `${HERE}?mode=${one}`,
                                    mode === one,
                                    <>
                                        <StateDot className={cn('size-2! rounded-[2px]!', color)} />
                                        {name}{' '}
                                        <span className="num font-medium text-fg">{formatNumber(counts[one])}</span>
                                    </>,
                                ),
                        )}
                    </nav>
                </div>
            )}
            {rows.length === 0 ? (
                <p className="border-t border-line-muted px-4 py-7 text-center text-[12.5px] text-fg-muted">
                    No site is like this now.
                </p>
            ) : (
                <ul className="divide-y divide-line-muted border-t border-line-muted">
                    {rows.map((row) => (
                        <SiteLine
                            key={row.id}
                            row={row}
                            state={!mode}
                            wide={rows.some((one) => one.mode === 'off_waits')}
                        />
                    ))}
                </ul>
            )}
            {rows.some((row) => row.mode === null) && (
                <p className="border-t border-line-muted px-4 py-2.5 text-[12px] leading-[18px] text-pretty text-fg-muted">
                    “Not yet”: these need sokmo-agent 0.16.0 or newer. The server installs it by itself within a day.
                </p>
            )}
            {pages > 1 && (
                <nav
                    aria-label="Pages of the list"
                    className="flex items-center justify-between gap-3 border-t border-line-muted px-4 py-2.5"
                >
                    <span className="text-[12px] text-fg-muted">
                        Page {formatNumber(page)} of {formatNumber(pages)}
                    </span>
                    <span className="flex gap-2">
                        <Button
                            size="sm"
                            variant="default"
                            href={page > 1 ? at(page - 1) : undefined}
                            disabled={page <= 1}
                        >
                            Previous
                        </Button>
                        <Button
                            size="sm"
                            variant="default"
                            href={page < pages ? at(page + 1) : undefined}
                            disabled={page >= pages}
                        >
                            Next
                        </Button>
                    </span>
                </nav>
            )}
        </Card>
    );
}

function SiteLine({
    row: { id, domain, mode, server },
    state,
    wide,
}: {
    row: SitesProtectionPageProps['sites']['rows'][number];
    /** The list holds more than one mode. */
    state: boolean;
    /** One of the rows has a long state. */
    wide: boolean;
}) {
    const shown = modes.find((one) => one.mode === mode);
    return (
        <li>
            <Link
                href={siteTabHref(id, shown ? 'protection' : 'overview')}
                className={cn(
                    'focus-inset grid min-h-10.5 grid-cols-[minmax(0,1fr)_auto_16px] items-center gap-3 px-4 py-2 text-[13px] hover:bg-hover active:bg-hover max-sm:min-h-14 pointer-coarse:min-h-11',
                    wide
                        ? 'sm:grid-cols-[minmax(0,1fr)_148px_minmax(0,220px)_16px]'
                        : 'sm:grid-cols-[minmax(0,1fr)_76px_minmax(0,220px)_16px]',
                )}
            >
                <span className="min-w-0 sm:contents">
                    <span title={domain} className="block truncate leading-5">
                        {domain}
                    </span>
                    <span className="flex min-w-0 items-center gap-1.5 text-[12px] leading-4 text-fg-muted sm:order-3 sm:gap-2.5 sm:text-[13px]">
                        <ProviderMark provider={server.provider} size={14} />
                        <span title={server.name} className="truncate py-px">
                            {server.name}
                        </span>
                    </span>
                </span>
                <span className="flex items-center gap-2 text-fg-2 sm:order-2">
                    {!shown && 'Not yet'}
                    {shown && state && (
                        <>
                            <StateDot className={cn('size-2! rounded-[2px]!', shown.color)} />
                            {shown.name}
                        </>
                    )}
                </span>
                <ChevronRight size={16} aria-hidden="true" className="shrink-0 text-fg-subtle sm:order-4" />
            </Link>
        </li>
    );
}

function sayOnly({ mode, watch, alert, limits, needs_agent, off_waits, held }: SiteProtection): string {
    if (held && !needs_agent) return HELD;
    if (off_waits) return OFF_WAITS;
    if (mode === 'off') return 'Protection is off.';
    if (needs_agent) return needs_agent;
    if (watch?.over) return 'Watch is over. Now you can turn it on.';
    if (watch) return 'Sokmo only counts. Nobody is refused.';
    if (alert) return `${sayFarMore(alert.check)}.`;
    if (limits.on && limits.needs === 'real_address') return 'Protection is on. The limits still wait for you.';
    return 'Protection is on. Nothing needs you.';
}

/** Whoever has one site gets its picture instead of a list with one row. */
function OnlySite({ only: { site, protection } }: { only: NonNullable<SitesProtectionPageProps['only']> }) {
    const now = useNow(60_000);
    const from = protection ? countsFrom(protection, now) : 0;
    const sums = protection && sumSince(protection.hours, from);
    const counted = protection !== null && protection.hours.length > 0;
    const waits = protection?.limits.sign_in.only_watches ? (sums?.sign_in ?? 0) : 0;
    const stopped = (sums?.stopped ?? 0) - waits;
    const unsure = sums?.unknown === true && stopped === 0;
    /** The picture shows what the server does, so there is none while that is something else. */
    const works = protection && (protection.mode === 'off' ? !protection.off_waits : !protection.needs_agent);
    const roomy = useRoomy();
    const open = (
        <Button
            variant="default"
            href={siteTabHref(site.id, protection ? 'protection' : 'overview')}
            className="max-w-60 shrink-0 max-sm:h-11 max-sm:w-full max-sm:max-w-none"
        >
            <span title={site.name} className="truncate">
                Open {site.name}
            </span>
        </Button>
    );
    return (
        <Card as="section" aria-labelledby="protection-only">
            <div className="flex items-center justify-between gap-4 px-4 pt-3.5">
                <h2 id="protection-only" className="min-w-0 text-[14px] leading-5 font-medium text-pretty">
                    {protection
                        ? sayOnly(protection)
                        : 'This needs sokmo-agent 0.16.0 or newer. The server installs it by itself within a day.'}
                </h2>
                {roomy && open}
            </div>
            {works && sums ? (
                <>
                    <Flow
                        site={site}
                        mode={protection.mode}
                        through={counted ? sums.through : undefined}
                        stopped={(counted || protection.mode === 'on') && !unsure ? stopped : undefined}
                    />
                    {sums.unknown && (
                        <p className="-mt-1 px-4 pb-3.5 text-[12px] leading-4 text-fg-muted">{UNKNOWN_COUNTED}</p>
                    )}
                    {maybeCounted(protection.hours, from) && (
                        <p className="-mt-1 px-4 pb-3.5 text-[12px] leading-4 text-fg-muted">{MAYBE_COUNTED}</p>
                    )}
                </>
            ) : (
                <div className="h-3.5" />
            )}
            {!roomy && <div className="px-4 pb-4">{open}</div>}
        </Card>
    );
}
