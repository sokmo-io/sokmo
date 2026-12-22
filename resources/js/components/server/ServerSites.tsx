import { Link } from '@inertiajs/react';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { CellGrid } from '@/components/charts';
import { ChevronRight } from '@/components/icons';
import { RackUnit, siteCell } from '@/components/ServerRack';
import { ShortList } from '@/components/ShortList';
import { formatNumber, plural } from '@/lib/format';
import { siteCellState, siteRank, type SiteCellState } from '@/lib/siteState';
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
    const cells = ordered.length > FEW_SITES && (
        <div className="px-4 pb-3">
            <CellGrid cells={ordered.map(siteCell)} label={`Sites on ${server.name}`} />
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
                            See all {plural(sites.length, 'site')}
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
                    {(site) => <RackUnit key={site.id} site={site} />}
                </ShortList>
            )}
        </Card>
    );
}
