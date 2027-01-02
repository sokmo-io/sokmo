import { Link } from '@inertiajs/react';

import { Card, CardHeader } from '@/components/Card';
import { Pulse } from '@/components/Pulse';
import { StateWord } from '@/components/ServerRack';
import { cellLabel, cellTone, siteCellState } from '@/lib/siteState';
import { SiteMark } from '@/components/SiteMark';
import { Time } from '@/components/Time';
import { useInProject } from '@/hooks/useInProject';
import type { useListNav } from '@/hooks/useHotkeys';
import { formatLatency, plural, UNKNOWN } from '@/lib/format';
import { lookFor, siteStatus } from '@/lib/status';
import type { SiteRow } from '@/types/models';

/** A few sites, or the worst of a server's many, with how fast they answered lately. */
export function SitesCard({
    sites,
    total,
    rowProps,
}: {
    sites: SiteRow[];
    total: number;
    rowProps: ReturnType<typeof useListNav>['rowProps'];
}) {
    const inProject = useInProject();
    const checked = sites.some((site) => site.pulse);
    return (
        <Card as="section" aria-labelledby="sites-title" className="@container flex flex-col">
            <CardHeader
                id="sites-title"
                icon="site"
                title="Sites"
                description={checked ? 'answer time and last deploy' : undefined}
            />
            <ul className="flex flex-1 flex-col divide-y divide-line border-t border-line">
                {sites.map((site, index) => {
                    const state = siteCellState(site);
                    const up = state === 'ok';
                    return (
                        <li
                            key={site.id}
                            {...rowProps(index)}
                            className="kbd-row relative flex min-h-[58px] flex-auto items-center gap-3.5 px-4 py-2.5 transition-colors duration-100 hover:bg-hover"
                        >
                            <SiteMark site={site} size={18} />
                            <div className="min-w-0 flex-1">
                                <Link
                                    href={`/sites/${site.id}`}
                                    prefetch
                                    title={site.name}
                                    className="stretch-link block truncate text-[13px] font-medium text-fg"
                                >
                                    {site.name}
                                </Link>
                                <span className="block truncate text-[12px] text-fg-muted" title={site.domain}>
                                    {site.domain}
                                </span>
                            </div>
                            {!up && (
                                <StateWord
                                    tone={cellTone[state]}
                                    label={
                                        state === 'warn' || state === 'failed'
                                            ? cellLabel[state]
                                            : lookFor(siteStatus, site.status).label
                                    }
                                />
                            )}
                            {site.pulse && (
                                <span className="relative z-10 shrink-0 @max-[34rem]:hidden">
                                    <Pulse strip={site.pulse} />
                                </span>
                            )}
                            {checked && (
                                <span className="w-14 shrink-0 text-right text-ui text-fg">
                                    {typeof site.response_ms === 'number' ? formatLatency(site.response_ms) : UNKNOWN}
                                </span>
                            )}
                            <Time
                                at={site.last_deploy_at}
                                className="w-24 shrink-0 text-right text-[12px] text-fg-muted @max-[40rem]:hidden"
                            />
                        </li>
                    );
                })}
            </ul>
            {total > sites.length && (
                <div className="mt-auto flex min-h-11 items-center border-t border-line px-4 py-2 text-[12px]">
                    <Link href={inProject('/sites')} className="tap-compact text-accent-fg hover:underline">
                        Show all {plural(total, 'site')}
                    </Link>
                </div>
            )}
        </Card>
    );
}
