import { Link } from '@inertiajs/react';

import { StateLabel } from '@/components/Badge';
import { AnswerTimeCard, DeploysCard } from '@/components/overview/Trends';
import { Time } from '@/components/Time';
import { cn } from '@/lib/cn';
import { formatLatency } from '@/lib/format';
import { FEW_SITES } from '@/lib/serverParts';
import { siteCellState } from '@/lib/siteState';
import { deploymentStatus, lookFor } from '@/lib/status';
import type { SiteUnit } from '@/types/models';
import type { ServerShowPageProps } from '@/types/pages';

const name = 'tap-compact min-w-0 truncate font-medium text-fg hover:underline';

/** How its sites did lately, and who stands out. */
export function ServerTrends({ page }: { page: ServerShowPageProps }) {
    const { sites, contents, answer_times: times, deploys_per_day: days } = page;
    if (!days) return null;
    // Fewer sites have their times in their rows.
    const slowest =
        sites.length > FEW_SITES
            ? sites
                  .filter(
                      (site): site is SiteUnit & { response_ms: number } => site.status === 'up' && !!site.response_ms,
                  )
                  .reduce<(SiteUnit & { response_ms: number }) | null>(
                      (most, site) => (most && most.response_ms >= site.response_ms ? most : site),
                      null,
                  )
            : null;
    const deploy = contents?.latest_deploy;
    return (
        <div className="grid grid-cols-1 gap-3.5 md:grid-cols-2">
            <AnswerTimeCard
                times={times}
                sites={sites.length}
                foot={
                    slowest && (
                        <>
                            <span className="shrink-0">Slowest now</span>
                            <Link href={`/sites/${slowest.id}`} title={slowest.name} className={name}>
                                {slowest.name}
                            </Link>
                            <span
                                className={cn(
                                    'nums ml-auto shrink-0',
                                    siteCellState(slowest) === 'warn' && 'text-attention-fg',
                                )}
                            >
                                {formatLatency(slowest.response_ms)}
                            </span>
                        </>
                    )
                }
            />
            <DeploysCard
                days={days}
                foot={
                    deploy && (
                        <>
                            <span className="shrink-0">Latest</span>
                            <Link href={`/deployments/${deploy.id}`} title={deploy.site} className={name}>
                                {deploy.site}
                            </Link>
                            <StateLabel
                                size="sm"
                                className="ml-auto gap-1.5 text-[12px]"
                                look={lookFor(deploymentStatus, deploy.status)}
                            />
                            <Time at={deploy.at} className="shrink-0" />
                        </>
                    )
                }
            />
        </div>
    );
}
