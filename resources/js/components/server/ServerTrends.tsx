import { Link } from '@inertiajs/react';

import { Card, CardHeader } from '@/components/Card';
import { AnswerTimeCard, DeploysCard } from '@/components/overview/Trends';
import { cn } from '@/lib/cn';
import { formatLatency } from '@/lib/format';
import { FEW_SITES } from '@/lib/serverParts';
import { siteCellState } from '@/lib/siteState';
import type { SiteUnit } from '@/types/models';
import type { ServerShowPageProps } from '@/types/pages';

const ROWS = 5;

/** Who takes the longest to answer now. Fewer sites have their times in their rows. */
function SlowestSites({ sites }: { sites: Array<SiteUnit & { response_ms: number }> }) {
    const longest = sites[0].response_ms;
    return (
        <Card as="section" aria-labelledby="slowest-title" className="flex flex-col pb-2.5">
            <CardHeader id="slowest-title" title="Slowest sites" description="now" beside />
            <ul className="flex flex-1 flex-col justify-between">
                {sites.map((site) => {
                    const slow = siteCellState(site) === 'warn';
                    return (
                        <li
                            key={site.id}
                            className="relative flex flex-col justify-center gap-1.5 px-4 py-1.5 transition-colors duration-100 hover:bg-hover pointer-coarse:min-h-11"
                        >
                            <span className="flex items-baseline justify-between gap-3 text-[12.5px] leading-4.5">
                                <Link
                                    href={`/sites/${site.id}`}
                                    title={site.name}
                                    className="stretch-link truncate text-fg"
                                >
                                    {site.name}
                                </Link>
                                <span className={cn('nums shrink-0', slow ? 'text-attention-fg' : 'text-fg-muted')}>
                                    {formatLatency(site.response_ms)}
                                </span>
                            </span>
                            <span aria-hidden="true" className="block h-1 overflow-hidden rounded-[2px] bg-line-muted">
                                <i
                                    className={cn(
                                        'block h-full rounded-[2px]',
                                        slow ? 'bg-attention-fg' : 'bg-accent-fg/60',
                                    )}
                                    style={{ width: `${Math.max((site.response_ms / longest) * 100, 2)}%` }}
                                />
                            </span>
                        </li>
                    );
                })}
            </ul>
        </Card>
    );
}

/** How its sites did lately. */
export function ServerTrends({ page }: { page: ServerShowPageProps }) {
    const { sites, answer_times: times, deploys_per_day: days } = page;
    if (!days) return null;
    const slowest = sites
        .filter((site): site is SiteUnit & { response_ms: number } => site.status === 'up' && !!site.response_ms)
        .sort((a, b) => b.response_ms - a.response_ms)
        .slice(0, ROWS);
    const listed = sites.length > FEW_SITES && slowest.length > 0;
    return (
        <div className={cn('grid grid-cols-1 gap-3.5 md:grid-cols-2', listed && 'xl:grid-cols-3')}>
            <AnswerTimeCard times={times} sites={sites.length} />
            {listed && <SlowestSites sites={slowest} />}
            <div className={cn('grid min-w-0', listed && 'md:max-xl:col-span-2')}>
                <DeploysCard days={days} />
            </div>
        </div>
    );
}
