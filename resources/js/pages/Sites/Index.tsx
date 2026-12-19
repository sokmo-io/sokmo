import { Link } from '@inertiajs/react';
import { useDeferredValue, useMemo, useState } from 'react';

import { GitCommitHorizontal, Search, Server } from 'lucide-react';

import { StatusBadge } from '@/components/Badge';
import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { EmptyState } from '@/components/EmptyState';
import { control } from '@/components/Field';
import { PageHeader } from '@/components/PageHeader';
import { StatusLed, ledFor } from '@/components/StatusLed';
import { useLivePoll } from '@/hooks/useLivePoll';
import { useQueryParam } from '@/hooks/useQueryParam';
import { cn } from '@/lib/cn';
import { plural, shortSha, timeAgo } from '@/lib/format';
import { lookFor, runtimeLabel, siteStatus } from '@/lib/oyen';
import type { SiteStatus } from '@/types/models';
import type { SitesIndexPageProps } from '@/types/pages';

type StatusFilter = 'all' | SiteStatus;

const filters: Array<{ value: StatusFilter; label: string }> = [
    { value: 'all', label: 'All' },
    { value: 'down', label: 'Down' },
    { value: 'deploying', label: 'Deploying' },
    { value: 'up', label: 'Up' },
    { value: 'waiting', label: 'Waiting' },
];

/** Past this many sites, the search box and filters appear. */
const SEARCH_FROM = 6;

export default function SitesIndex({ sites }: SitesIndexPageProps) {
    const up = sites.filter((site) => site.status === 'up').length;
    const busy = sites.some((site) => site.status === 'deploying');
    const [query, setQuery] = useState(useQueryParam('q') ?? '');
    const [status, setStatus] = useState<StatusFilter>('all');
    const deferredQuery = useDeferredValue(query);

    useLivePoll(busy, 4000, ['sites']);

    const counts = useMemo(() => {
        const result: Record<StatusFilter, number> = { all: sites.length, up: 0, down: 0, deploying: 0, waiting: 0 };
        sites.forEach((site) => {
            if (site.status in result) {
                result[site.status] += 1;
            }
        });
        return result;
    }, [sites]);

    const shown = useMemo(() => {
        const words = deferredQuery.toLowerCase().split(/\s+/).filter(Boolean);
        return sites.filter((site) => {
            if (status !== 'all' && site.status !== status) {
                return false;
            }
            const haystack = `${site.domain} ${site.server_name} ${site.runtime}`.toLowerCase();
            return words.every((word) => haystack.includes(word));
        });
    }, [sites, deferredQuery, status]);

    return (
        <>
            <PageHeader
                icon="site"
                title="Sites"
                description={
                    sites.length > 0
                        ? `${up} of ${plural(sites.length, 'site')} up. Pick one to deploy, roll back or read its log.`
                        : undefined
                }
                actions={
                    sites.length > 0 && (
                        <Button href="/sites/create" icon="site">
                            Create a site
                        </Button>
                    )
                }
            />

            {sites.length === 0 ? (
                <EmptyState
                    scene="empty-sites"
                    title="No sites yet"
                    priority
                    action={
                        <Button href="/sites/create" icon="site">
                            Create a site
                        </Button>
                    }
                >
                    Point a domain and a GitHub repo at one of your servers. Rust or Go, Oyen knows how each one builds
                    in CI and deploys.
                </EmptyState>
            ) : (
                <section aria-label="All sites" className="flex flex-col gap-3">
                    {sites.length >= SEARCH_FROM && (
                        <div role="search" className="flex flex-wrap items-center gap-2">
                            <label className="relative flex min-w-0 flex-[1_1_260px]">
                                <span className="sr-only">Search sites</span>
                                <Search
                                    size={16}
                                    strokeWidth={1.75}
                                    aria-hidden="true"
                                    className="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-fg-muted"
                                />
                                <input
                                    type="search"
                                    value={query}
                                    onChange={(event) => setQuery(event.target.value)}
                                    placeholder="Search by domain, server or runtime"
                                    autoComplete="off"
                                    autoCapitalize="none"
                                    spellCheck={false}
                                    className={cn(control, 'pl-8')}
                                />
                            </label>
                            <div
                                role="group"
                                aria-label="Filter by status"
                                className="flex max-w-full overflow-x-auto rounded-md border border-line bg-subtle p-0.5 max-sm:w-full"
                            >
                                {filters
                                    .filter((filter) => filter.value === 'all' || counts[filter.value] > 0)
                                    .map((filter) => (
                                        <button
                                            key={filter.value}
                                            type="button"
                                            aria-pressed={status === filter.value}
                                            onClick={() => setStatus(filter.value)}
                                            className={cn(
                                                'flex h-7 shrink-0 items-center gap-1.5 rounded-[5px] px-2.5 text-[13px] whitespace-nowrap transition-colors duration-100 pointer-coarse:h-9',
                                                status === filter.value
                                                    ? 'bg-canvas font-medium text-fg shadow-sm ring-1 ring-line'
                                                    : 'text-fg-muted hover:text-fg',
                                            )}
                                        >
                                            {filter.label}
                                            <span className="nums rounded-full bg-hover px-1.5 text-xs leading-[18px] text-fg-muted">
                                                {counts[filter.value]}
                                            </span>
                                        </button>
                                    ))}
                            </div>
                        </div>
                    )}
                    <p role="status" className="sr-only">
                        {shown.length === sites.length
                            ? `Showing all ${plural(sites.length, 'site')}.`
                            : `Showing ${shown.length} of ${plural(sites.length, 'site')}.`}
                    </p>
                    {shown.length === 0 ? (
                        <Card className="flex flex-col items-center gap-3 px-6 py-10 text-center">
                            <Search size={20} strokeWidth={1.75} aria-hidden="true" className="text-fg-muted" />
                            <p className="text-sm text-fg-muted [overflow-wrap:anywhere]">
                                No site matches{query ? ` “${query}”` : ''}
                                {status !== 'all' ? ` among the ${status} ones` : ''}.
                            </p>
                            <Button
                                variant="default"
                                size="sm"
                                onClick={() => {
                                    setQuery('');
                                    setStatus('all');
                                }}
                            >
                                Clear the search
                            </Button>
                        </Card>
                    ) : (
                        <Card>
                            <div className="flex min-h-11 items-center rounded-t-md border-b border-line bg-subtle px-4 py-2">
                                <p aria-hidden="true" className="text-[13px] font-medium text-fg">
                                    {shown.length === sites.length
                                        ? plural(sites.length, 'site')
                                        : `${shown.length} of ${plural(sites.length, 'site')}`}
                                </p>
                            </div>
                            <ul className="flex flex-col divide-y divide-line-muted">
                                {shown.map((site) => {
                                    const look = lookFor(siteStatus, site.status);
                                    return (
                                        <li key={site.id}>
                                            <Link
                                                href={`/sites/${site.id}`}
                                                className="focus-inset flex flex-wrap items-center gap-x-4 gap-y-1.5 px-4 py-3 transition-colors duration-100 last:rounded-b-md hover:bg-subtle"
                                            >
                                                <span className="flex min-w-0 flex-[1_1_260px] items-start gap-3">
                                                    <StatusLed
                                                        state={ledFor(site.status)}
                                                        label={look.label}
                                                        className="mt-1.5"
                                                    />
                                                    <span className="flex min-w-0 flex-col gap-0.5">
                                                        <span className="text-sm font-semibold text-fg [overflow-wrap:anywhere]">
                                                            {site.domain}
                                                        </span>
                                                        <span className="flex flex-wrap items-center gap-x-3 gap-y-0.5 text-xs text-fg-muted">
                                                            <span>{runtimeLabel[site.runtime] ?? site.runtime}</span>
                                                            <span className="inline-flex min-w-0 items-center gap-1">
                                                                <Server size={12} aria-hidden="true" />
                                                                <span className="truncate">{site.server_name}</span>
                                                            </span>
                                                            <span className="inline-flex items-center gap-1 font-mono">
                                                                <GitCommitHorizontal size={12} aria-hidden="true" />
                                                                {site.release_sha
                                                                    ? shortSha(site.release_sha)
                                                                    : 'no release yet'}
                                                            </span>
                                                            {site.response_ms !== null &&
                                                                site.response_ms !== undefined && (
                                                                    <span className="nums">{site.response_ms} ms</span>
                                                                )}
                                                        </span>
                                                    </span>
                                                </span>
                                                <span className="flex items-center gap-3 max-sm:pl-5">
                                                    {site.last_deploy_at && (
                                                        <span className="text-xs whitespace-nowrap text-fg-muted">
                                                            Deployed {timeAgo(site.last_deploy_at)}
                                                        </span>
                                                    )}
                                                    <StatusBadge look={look} />
                                                </span>
                                            </Link>
                                        </li>
                                    );
                                })}
                            </ul>
                        </Card>
                    )}
                </section>
            )}
        </>
    );
}
