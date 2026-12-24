import { Link } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { Time } from '@/components/Time';
import type { useListNav } from '@/hooks/useHotkeys';
import { cn } from '@/lib/cn';
import { stoppedOn } from '@/lib/databasePrograms';
import { formatNumber, plural } from '@/lib/format';
import type { Trouble } from '@/lib/troubles';

const LINES = 8;
/** Servers are never left out, but some sites are always there. */
const SITES_AT_LEAST = 3;

export interface LookLine {
    key: string;
    href: string;
    title: string;
    detail?: ReactNode;
    /** A link to all of them has none. */
    tone?: 'bad' | 'warn';
}

/** A list with these filters. */
type Filtered = (page: '/sites' | '/servers', filters: Record<string, string>) => string;

const affected = (sites: number) => (sites > 0 ? `${plural(sites, 'site')} affected` : null);

const manyServers = {
    unreachable: (servers: number) => `${formatNumber(servers)} servers do not answer`,
    failed: (servers: number) => `Setup of ${formatNumber(servers)} servers failed`,
    database: (servers: number) => `The database of ${formatNumber(servers)} servers stopped`,
    alerts: (servers: number) => `${formatNumber(servers)} servers have open alerts`,
};

function lineOf(trouble: Trouble, filtered: Filtered): LookLine {
    switch (trouble.kind) {
        case 'servers': {
            const { state, servers } = trouble;
            return {
                key: state,
                href: filtered('/servers', { status: state }),
                title: manyServers[state](servers.length),
                detail:
                    state === 'alerts' || state === 'database'
                        ? servers.map((server) => server.name).join(', ')
                        : affected(servers.reduce((sum, server) => sum + server.sites, 0)),
                tone: state === 'alerts' ? 'warn' : 'bad',
            };
        }
        case 'server': {
            const { state, server } = trouble;
            const line = { key: server.id, href: `/servers/${server.id}` };
            if (state === 'alerts') {
                return {
                    ...line,
                    title: `${server.name} has ${server.open_alerts.length > 1 ? 'open alerts' : 'an open alert'}`,
                    detail: server.open_alerts.join(' · '),
                    tone: 'warn',
                };
            }
            if (state === 'failed') {
                return { ...line, title: `Setup of ${server.name} failed`, tone: 'bad' };
            }
            if (state === 'database') {
                return { ...line, title: stoppedOn(server.marks?.stopped ?? [], server.name), tone: 'bad' };
            }
            const sites = affected(server.sites);
            return {
                ...line,
                title: `${server.name} does not answer`,
                detail: (
                    <>
                        {sites && `${sites} · `}
                        <Time at={server.unreachable_since} prefix="since " />
                    </>
                ),
                tone: 'bad',
            };
        }
        case 'sites': {
            const only = trouble.down === trouble.sites;
            return {
                key: trouble.server_id,
                href: filtered('/sites', { server: trouble.server_name, status: only ? 'down' : 'problem' }),
                title: `${plural(trouble.sites, 'site')} on ${trouble.server_name} ${only ? 'are down' : 'have a problem'}`,
                detail: only ? 'Show them' : `${formatNumber(trouble.down)} down`,
                tone: 'bad',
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
                tone: 'bad',
            };
        }
    }
}

/** A line for each trouble. When the sites are too many, the last line is a link to all of them. */
export function lookLines(
    troubles: Trouble[],
    /** All sites that are down, and all with any problem. */
    sites: { down: number; failing: number },
    filtered: Filtered,
): LookLine[] {
    const isServer = ({ kind }: Trouble) => kind === 'server' || kind === 'servers';
    const room = Math.max(LINES - troubles.filter(isServer).length, SITES_AT_LEAST);
    let left = room;
    const kept = troubles.filter((trouble) => isServer(trouble) || left-- > 0);
    const lines = kept.map((trouble) => lineOf(trouble, filtered));
    if (kept.length < troubles.length) {
        const only = sites.down === sites.failing;
        lines.push({
            key: 'rest',
            href: filtered('/sites', { status: only ? 'down' : 'problem' }),
            title: `Show all ${plural(sites.failing, 'site')} ${only ? 'that are down' : 'with a problem'}`,
        });
    }
    return lines;
}

const dots = { bad: 'bg-danger-fg', warn: 'bg-attention-fg' };

/** What is wrong, above the list, so that no row has to move for it. */
export function NeedsALook({
    lines,
    rowProps,
    className,
}: {
    lines: LookLine[];
    rowProps: ReturnType<typeof useListNav>['rowProps'];
    className?: string;
}) {
    return (
        <section aria-labelledby="look-title" className={cn('pt-3 pb-1.5', className)}>
            <h2 id="look-title" className="lbl px-4 pb-1.5">
                Needs a look
            </h2>
            <ul>
                {lines.map(({ key, href, title, detail, tone }, index) => (
                    <li
                        key={key}
                        {...rowProps(index)}
                        className="kbd-row relative flex min-h-8 items-center gap-2.5 px-4 py-1 text-ui transition-colors duration-100 hover:bg-hover max-lg:min-h-11 pointer-coarse:min-h-11"
                    >
                        <i
                            aria-hidden="true"
                            className={cn(
                                'size-1.5 shrink-0 rounded-full max-sm:mt-1.5 max-sm:self-start',
                                tone && dots[tone],
                            )}
                        />
                        <div className="flex min-w-0 flex-1 flex-wrap items-baseline justify-between gap-x-4 max-sm:flex-col">
                            <Link
                                href={href}
                                className={cn(
                                    'stretch-link [overflow-wrap:anywhere]',
                                    tone ? 'font-medium text-fg' : 'text-accent-fg',
                                )}
                            >
                                {title}
                            </Link>
                            {detail && (
                                <span className="text-[12px] text-fg-muted [overflow-wrap:anywhere]">{detail}</span>
                            )}
                        </div>
                    </li>
                ))}
            </ul>
        </section>
    );
}
