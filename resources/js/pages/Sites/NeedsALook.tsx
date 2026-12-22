import { Link } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { Time } from '@/components/Time';
import type { useListNav } from '@/hooks/useHotkeys';
import { cn } from '@/lib/cn';
import { formatNumber, plural } from '@/lib/format';
import type { Trouble } from '@/lib/siteGroups';

const LINES = 8;

export interface LookLine {
    key: string;
    href: string;
    title: string;
    detail?: ReactNode;
}

/** This page with these filters, in the same project and grouping. */
function filteredBy(filters: Record<string, string>): string {
    const query = new URLSearchParams(typeof window === 'undefined' ? '' : window.location.search);
    Object.entries(filters).forEach(([name, value]) => query.set(name, value));
    return `/sites?${query}`;
}

function lineOf(trouble: Trouble): LookLine {
    switch (trouble.kind) {
        case 'servers':
            return {
                key: 'servers',
                href: '/servers',
                title: `${formatNumber(trouble.servers)} servers are unreachable`,
                detail: `${plural(trouble.sites, 'site')} affected`,
            };
        case 'server':
            return {
                key: trouble.server.id,
                href: `/servers/${trouble.server.id}`,
                title: `${trouble.server.name} is unreachable`,
                detail: (
                    <>
                        {plural(trouble.sites, 'site')} affected · <Time at={trouble.server.since} prefix="since " />
                    </>
                ),
            };
        case 'sites': {
            const only = trouble.down === trouble.sites;
            return {
                key: trouble.server_id,
                href: filteredBy({ server: trouble.server_name, ...(only && { status: 'down' }) }),
                title: `${plural(trouble.sites, 'site')} on ${trouble.server_name} ${only ? 'are down' : 'have a problem'}`,
                detail: only ? 'Show them' : `${formatNumber(trouble.down)} down`,
            };
        }
        case 'site': {
            const { site } = trouble;
            const down = site.status === 'down';
            return {
                key: site.id,
                href: `/sites/${site.id}`,
                title: down
                    ? `${site.name} is down`
                    : site.removal_error
                      ? `${site.name} could not be deleted`
                      : `Setup of ${site.name} failed`,
                detail: (
                    <>
                        on {site.server_name}
                        {down && site.down_since && (
                            <>
                                {' · '}
                                <Time at={site.down_since} prefix="since " />
                            </>
                        )}
                    </>
                ),
            };
        }
    }
}

/** At most eight lines, then a link to all failing sites. */
export function lookLines(troubles: Trouble[], down: number): LookLine[] {
    const lines = troubles.slice(0, LINES).map(lineOf);
    if (troubles.length > LINES) {
        lines.push(
            down > 0
                ? {
                      key: 'rest',
                      href: filteredBy({ status: 'down' }),
                      title: `Show all ${plural(down, 'site')} that are down`,
                  }
                : // A site that could not be set up waits.
                  { key: 'rest', href: filteredBy({ status: 'waiting' }), title: 'Show all waiting sites' },
        );
    }
    return lines;
}

/** What is wrong, above the groups, so that no group has to move or open for it. */
export function NeedsALook({
    lines,
    rowProps,
}: {
    lines: LookLine[];
    rowProps: ReturnType<typeof useListNav>['rowProps'];
}) {
    return (
        <section aria-labelledby="look-title" className="border-b border-line pt-3 pb-1.5">
            <h2 id="look-title" className="lbl px-4 pb-1.5">
                Needs a look
            </h2>
            <ul>
                {lines.map(({ key, href, title, detail }, index) => (
                    <li
                        key={key}
                        {...rowProps(index)}
                        className="kbd-row relative flex min-h-8 items-center gap-2.5 px-4 py-1 text-ui transition-colors duration-100 hover:bg-hover max-lg:min-h-11 pointer-coarse:min-h-11"
                    >
                        <i
                            aria-hidden="true"
                            className={cn(
                                'size-1.5 shrink-0 rounded-full max-sm:mt-1.5 max-sm:self-start',
                                key !== 'rest' && 'bg-danger-fg',
                            )}
                        />
                        <div className="flex min-w-0 flex-1 flex-wrap items-baseline justify-between gap-x-4 max-sm:flex-col">
                            <Link
                                href={href}
                                className={cn(
                                    'stretch-link [overflow-wrap:anywhere]',
                                    key === 'rest' ? 'text-accent-fg' : 'font-medium text-fg',
                                )}
                            >
                                {title}
                            </Link>
                            {detail && <span className="text-[12px] text-fg-muted">{detail}</span>}
                        </div>
                    </li>
                ))}
            </ul>
        </section>
    );
}
