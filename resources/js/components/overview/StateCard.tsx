import { Link } from '@inertiajs/react';

import { Card } from '@/components/Card';
import { StateShape } from '@/components/StateShape';
import { Time } from '@/components/Time';
import { useInProject } from '@/hooks/useInProject';
import { cn } from '@/lib/cn';
import { formatNumber } from '@/lib/format';
import { isSilent, overviewSentence, siteStates, stateFill, totalOf } from '@/lib/overview';
import type { OverviewPageProps, OverviewSiteState, SiteStates } from '@/types/pages';

/** One site of 400 is still there to see. */
const LEAST_SHARE = 0.02;

/** Where the part of each state begins, in percent of the bar. */
export function barStarts(states: SiteStates): Record<OverviewSiteState, number> {
    const total = Math.max(totalOf(states), 1);
    const shares = siteStates.map((state) => (states[state] ? Math.max(states[state] / total, LEAST_SHARE) : 0));
    const whole = shares.reduce((sum, share) => sum + share, 0) || 1;
    let start = 0;
    return Object.fromEntries(
        siteStates.map((state, index) => {
            const at = start;
            start += (shares[index] / whole) * 100;
            return [state, Math.round(at * 100) / 100];
        }),
    ) as Record<OverviewSiteState, number>;
}

/** Each part reaches to the end of the bar and lies over the one before it, so that only transforms move. */
function StateBar({ states }: { states: SiteStates }) {
    const starts = barStarts(states);
    return (
        <div aria-hidden="true" className="relative h-2 overflow-hidden rounded-[3px]">
            {siteStates.map((state) => (
                <i
                    key={state}
                    className="absolute inset-0 border-l-2 border-panel bg-panel transition-transform duration-[280ms] ease-in-out first:border-l-0 motion-reduce:transition-none"
                    style={{ transform: `translateX(${starts[state]}%)` }}
                >
                    <i className={cn('block h-full', stateFill[state])} />
                </i>
            ))}
        </div>
    );
}

const quietLink = 'tap-compact text-ui whitespace-nowrap text-accent-fg hover:underline';

/** How all sites are: one sentence, and with many of them a bar with the share of each state. */
export function StateCard({
    summary,
    troubles,
    sites,
    went_back: wentBack,
}: Pick<OverviewPageProps, 'summary' | 'troubles' | 'sites' | 'went_back'>) {
    const inProject = useInProject();
    const states = summary.sites;
    const total = totalOf(states);
    const present = siteStates.filter((state) => states[state] > 0);
    const listed = sites.length === total;
    const silent = isSilent(summary);
    const sentence = overviewSentence(
        summary,
        troubles,
        sites.map((site) => site.name),
    );

    return (
        <Card as="section" aria-labelledby="state-title" className="flex flex-col gap-3.5 px-5 py-4 max-sm:px-4">
            <div className="flex flex-wrap items-baseline justify-between gap-x-6 gap-y-1.5">
                <h2 id="state-title" role="status" className="display text-[21px] leading-7 text-balance text-fg">
                    {sentence}
                </h2>
                {silent ? (
                    <p className="text-ui text-fg-muted">This is what the last ones said.</p>
                ) : wentBack ? (
                    <p className="text-ui text-pretty text-fg-muted">
                        The last deploy of {wentBack.site} failed <Time at={wentBack.at} />, so its last release is
                        back.{' '}
                        <Link href={`/deployments/${wentBack.deployment_id}`} className={quietLink}>
                            See why
                        </Link>
                    </p>
                ) : (
                    !listed && (
                        <Link href={inProject('/sites')} className={quietLink}>
                            Show all sites
                        </Link>
                    )
                )}
            </div>
            {!listed && present.length > 1 && (
                <>
                    <StateBar states={states} />
                    <ul
                        className="-mx-1.5 -my-1 flex flex-wrap gap-x-1.5 max-sm:grid max-sm:grid-cols-3 max-sm:-my-2"
                        aria-label="Sites by state"
                    >
                        {present.map((state) => (
                            <li key={state}>
                                <Link
                                    href={inProject(`/sites?status=${state}`)}
                                    className="tap-compact inline-flex h-7 items-center gap-2 rounded-md px-1.5 text-ui text-fg-muted hover:bg-hover hover:text-fg max-lg:h-9 pointer-coarse:h-11"
                                >
                                    <StateShape state={state} />
                                    <span className="trim-text">
                                        <b className="font-medium text-fg">{formatNumber(states[state])}</b> {state}
                                    </span>
                                </Link>
                            </li>
                        ))}
                    </ul>
                </>
            )}
        </Card>
    );
}
