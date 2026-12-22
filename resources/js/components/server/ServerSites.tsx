import { Link } from '@inertiajs/react';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { CellGrid } from '@/components/charts';
import { ChevronRight } from '@/components/icons';
import { RackUnit, siteCell } from '@/components/ServerRack';
import { ShortList } from '@/components/ShortList';
import { StatusMark } from '@/components/StatusLed';
import { cn } from '@/lib/cn';
import { formatNumber, plural } from '@/lib/format';
import { cellTone, siteCellState, siteRank, type SiteCellState } from '@/lib/siteState';
import type { ServerDetail, SiteUnit } from '@/types/models';

import { FEW_SITES, tabHref } from '@/lib/serverParts';

function byUrgency(sites: SiteUnit[]): SiteUnit[] {
    return [...sites].sort(
        (a, b) => siteRank(a) - siteRank(b) || a.name.localeCompare(b.name) || a.domain.localeCompare(b.domain),
    );
}

const words: Array<[SiteCellState, string]> = [
    ['bad', 'down'],
    ['warn', 'slow'],
    ['failed', 'with a failed deploy'],
    ['info', 'deploying'],
    ['off', 'not deployed yet'],
    ['ok', 'up'],
];

/** What the marks of the cells say: "1 down, 3 slow, 36 up". */
function summary(sites: SiteUnit[]): string {
    const states = sites.map(siteCellState);
    return words
        .map(([state, word]) => [states.filter((each) => each === state).length, word] as const)
        .flatMap(([count, word]) => (count > 0 ? [`${formatNumber(count)} ${word}`] : []))
        .join(', ');
}

const NAMED = 4;

/** The ones that are not simply up, by name: a mark alone does not tell which site it is. */
function Standing({ sites }: { sites: SiteUnit[] }) {
    const cells = sites.filter((site) => siteCellState(site) !== 'ok').map(siteCell);
    if (cells.length === 0) return null;
    return (
        <ul className="mt-3 grid grid-cols-[repeat(auto-fit,minmax(min(15rem,100%),1fr))] gap-x-8 text-[12.5px] leading-[18px]">
            {cells.slice(0, NAMED).map((cell) => (
                <li key={cell.id} className="flex min-w-0 items-center gap-2 border-t border-line-muted py-2">
                    <StatusMark tone={cellTone[cell.state]} size={10} />
                    <Link
                        href={cell.href}
                        title={cell.name}
                        className="tap-compact min-w-0 truncate font-medium text-fg hover:underline"
                    >
                        {cell.name}
                    </Link>
                    <span className="nums ml-auto shrink-0 text-fg-muted">
                        {cell.state === 'warn' ? `${cell.stateLabel}, ${cell.detail}` : cell.stateLabel}
                    </span>
                </li>
            ))}
        </ul>
    );
}

export function ServerSites({
    server,
    sites,
    manage = false,
    short = false,
}: {
    server: ServerDetail;
    sites: SiteUnit[];
    manage?: boolean;
    /** The overview: many sites are cells without rows. */
    short?: boolean;
}) {
    const ordered = byUrgency(sites);
    const troubled = sites.filter((site) => ['bad', 'warn', 'failed'].includes(siteCellState(site)));
    const troubledOrMoving = sites.some((site) => siteCellState(site) !== 'ok');
    const cells = ordered.length > FEW_SITES && (
        <div className={cn('px-4', short && troubledOrMoving ? 'pb-1.5' : 'pb-3.5')}>
            <CellGrid fill={short} cells={ordered.map(siteCell)} label={`Sites on ${server.name}`} />
            {short && <Standing sites={ordered} />}
        </div>
    );
    return (
        <Card as="section" aria-labelledby="sites-title">
            <CardHeader
                id="sites-title"
                title="Sites on this server"
                icon={short ? undefined : 'site'}
                description={short ? cells && summary(sites) : `${plural(sites.length, 'site')} · problems first`}
                actions={
                    short && cells ? (
                        <Link
                            href={tabHref(server.id, 'sites')}
                            className="tap-compact inline-flex items-center gap-1 text-fg-muted hover:text-fg hover:underline"
                        >
                            See all
                            <span className="sr-only"> {plural(sites.length, 'site')}</span>
                            <ChevronRight size={14} aria-hidden="true" />
                        </Link>
                    ) : (
                        manage && (
                            <>
                                <Button href={`/status-pages/create?server=${server.id}`} size="sm" variant="invisible">
                                    Create a status page
                                </Button>
                                {!short && (
                                    <span className="contents lg:hidden">
                                        <Button href={`/sites/create?server=${server.id}`} size="sm" variant="primary">
                                            Add a site
                                        </Button>
                                    </span>
                                )}
                            </>
                        )
                    )
                }
            />
            {short && cells ? (
                cells
            ) : (
                <ShortList
                    rows={ordered}
                    noun="site"
                    label={`Sites on ${server.name}`}
                    placeholder="Search by name or domain"
                    textOf={(site) => [site.name, site.domain]}
                    above={cells}
                    className="flex flex-col divide-y border-t border-line"
                >
                    {(site) => (
                        <RackUnit
                            key={site.id}
                            site={site}
                            // The sentence on top of the overview tells of a single one.
                            told={short && troubled.length === 1 && troubled[0].id === site.id}
                        />
                    )}
                </ShortList>
            )}
        </Card>
    );
}
