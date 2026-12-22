import { Tip } from '@/components/Tip';
import { usePermissions } from '@/hooks/usePermissions';
import { Link } from '@inertiajs/react';
import { ArrowDown, Filter, Rocket, Search, Sort } from '@/components/icons';
import { useDeferredValue, useEffect, useMemo, useRef, useState } from 'react';

import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import type { CellState } from '@/components/charts';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { RuntimeMark, runtimeName } from '@/components/icons/Chips';
import { SiteMark } from '@/components/SiteMark';
import { control } from '@/components/Field';
import { Ident } from '@/components/Ident';
import { Keys } from '@/components/Kbd';
import { PageHeader } from '@/components/PageHeader';
import { useCurrentProject } from '@/components/ProjectSwitcher';
import { Pulse } from '@/components/Pulse';
import { siteCellState } from '@/components/ServerRack';
import { Time } from '@/components/Time';
import { Unknown } from '@/components/Unknown';
import { previewDeploy } from '@/components/deploy/DeployDialog';
import { useChangedKeys } from '@/hooks/useChanges';
import { useHotkey, useListNav } from '@/hooks/useHotkeys';
import { useLivePoll } from '@/hooks/useLivePoll';
import { usePersistentChoice } from '@/hooks/usePersistentChoice';
import { useRovingFocus } from '@/hooks/useRovingFocus';
import { useUrlState } from '@/hooks/useUrlState';
import { announce } from '@/lib/announce';
import { cn } from '@/lib/cn';
import { formatNumber, plural } from '@/lib/format';
import { ariaKeys } from '@/lib/hotkeys';
import { lookFor, siteStatus } from '@/lib/status';
import type { SiteRow, SiteStatus } from '@/types/models';
import type { SitesIndexPageProps } from '@/types/pages';

type StatusFilter = 'all' | SiteStatus;
const sortKeys = ['problems', 'name', 'status', 'response', 'deploy'] as const;
type SortKey = (typeof sortKeys)[number];

const filters: Array<{ value: StatusFilter; label: string }> = [
    { value: 'all', label: 'All' },
    { value: 'down', label: 'Down' },
    { value: 'deploying', label: 'Deploying' },
    { value: 'up', label: 'Up' },
    { value: 'waiting', label: 'Waiting' },
];

/** Problems first: down, then deploying, then waiting, then up. */
const statusRank: Record<string, number> = { down: 0, deploying: 1, waiting: 2, up: 3 };

/** Past this many sites, the search box, filters and server select appear. */
const SEARCH_FROM = 6;

function compare(sort: SortKey, a: SiteRow, b: SiteRow): number {
    const byName = a.name.localeCompare(b.name) || a.domain.localeCompare(b.domain);
    switch (sort) {
        case 'name':
            return byName;
        case 'response':
            // Slowest first; no answer sorts last.
            return (b.response_ms ?? -1) - (a.response_ms ?? -1) || byName;
        case 'deploy':
            // Newest first; never deployed sorts last.
            return (b.last_deploy_at ?? '').localeCompare(a.last_deploy_at ?? '') || byName;
        default:
            return (statusRank[a.status] ?? 9) - (statusRank[b.status] ?? 9) || byName;
    }
}

export default function SitesIndex({ sites }: SitesIndexPageProps) {
    const { manage, deploy: canDeploy } = usePermissions();
    const up = sites.filter((site) => site.status === 'up').length;
    const busy = sites.some((site) => site.removing || site.status === 'deploying');
    const [query, setQuery] = useUrlState('q', '');
    const [status, setStatusRaw] = useUrlState('status', 'all');
    const [server, setServer] = useUrlState('server', '');
    const [urlSort, setUrlSort] = useUrlState('sort', '');
    const [savedSort, saveSort] = usePersistentChoice('sokmo:sites-sort', sortKeys, 'problems');
    const deferredQuery = useDeferredValue(query);
    const searchRef = useRef<HTMLInputElement>(null);
    const sentinel = useRef<HTMLDivElement>(null);
    const [stuck, setStuck] = useState(false);

    useLivePoll(busy, 4000, ['sites', 'fleet', 'palette']);

    useHotkey(
        '/',
        () => {
            searchRef.current?.focus();
            searchRef.current?.select();
        },
        { description: 'Search the sites', group: 'This page', enabled: sites.length >= SEARCH_FROM },
    );

    // The header gets its rule once the list scrolls under it.
    useEffect(() => {
        const node = sentinel.current;
        if (!node) {
            return;
        }
        const observer = new IntersectionObserver(([entry]) => setStuck(!entry.isIntersecting), {
            rootMargin: '-57px 0px 0px 0px',
        });
        observer.observe(node);
        return () => observer.disconnect();
    }, [sites.length]);

    const servers = useMemo(() => [...new Set(sites.map((site) => site.server_name))].sort(), [sites]);

    const counts = useMemo(() => {
        const result: Record<StatusFilter, number> = { all: 0, up: 0, down: 0, deploying: 0, waiting: 0 };
        sites.forEach((site) => {
            if (server && site.server_name !== server) {
                return;
            }
            result.all += 1;
            if (site.status in result) {
                result[site.status] += 1;
            }
        });
        return result;
    }, [sites, server]);

    const statusFilter = (filters.some((f) => f.value === status) ? status : 'all') as StatusFilter;
    const statusRow = useRovingFocus(statusFilter);
    const sortKey = urlSort ? (sortKeys.find((key) => key === urlSort) ?? 'problems') : savedSort;

    function setSort(next: SortKey) {
        setUrlSort(next);
        saveSort(next);
    }

    const shown = useMemo(() => {
        const words = deferredQuery.toLowerCase().split(/\s+/).filter(Boolean);
        return sites
            .filter((site) => {
                if (statusFilter !== 'all' && site.status !== statusFilter) {
                    return false;
                }
                if (server && site.server_name !== server) {
                    return false;
                }
                const haystack =
                    `${site.name} ${site.domain} ${site.server_name} ${site.runtime} ${site.release_sha ?? ''} ${site.release_message ?? ''}`.toLowerCase();
                return words.every((word) => haystack.includes(word));
            })
            .sort((a, b) => compare(sortKey, a, b));
    }, [sites, deferredQuery, statusFilter, server, sortKey]);

    const nav = useListNav(shown.map((site) => `/sites/${site.id}`));
    const changed = useChangedKeys(
        Object.fromEntries(sites.map((site) => [String(site.id), site.status])),
        (id, _from, to) => {
            const site = sites.find((s) => String(s.id) === id);
            if (site && to) {
                announce(`${site.name} (${site.domain}) is now ${lookFor(siteStatus, to).label.toLowerCase()}.`);
            }
        },
    );
    const hasPulse = sites.some((site) => Array.isArray(site.pulse));

    const columns = cn(
        'grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-4',
        hasPulse
            ? '@min-[50rem]:grid-cols-[minmax(0,1.1fr)_6.5rem_6rem_5.5rem_minmax(0,1fr)_7.5rem]'
            : '@min-[50rem]:grid-cols-[minmax(0,1.1fr)_6.5rem_5.5rem_minmax(0,1fr)_7.5rem]',
    );

    return (
        <>
            <PageHeader
                title="Sites"
                description={
                    sites.length > 0
                        ? `${formatNumber(up)} of ${plural(sites.length, 'site')} up. Pick one to view its releases and logs.`
                        : undefined
                }
                actions={
                    manage &&
                    sites.length > 0 && (
                        <Button href="/sites/create" icon="site" variant="primary">
                            Create a site
                        </Button>
                    )
                }
            />

            {sites.length === 0 ? (
                <SitesEmpty />
            ) : (
                <Card as="section" aria-label="All sites">
                    {sites.length >= SEARCH_FROM && (
                        <div role="search" className="flex flex-wrap items-center gap-2 border-b border-line px-4 py-3">
                            <label className="relative flex min-w-0 flex-[1_1_240px]">
                                <span className="sr-only">Search sites</span>
                                <Search
                                    size={14}
                                    aria-hidden="true"
                                    className="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-fg-2"
                                />
                                <input
                                    ref={searchRef}
                                    type="search"
                                    value={query}
                                    onChange={(event) => setQuery(event.target.value)}
                                    onKeyDown={(event) => {
                                        if (event.key === 'Escape' && query === '') {
                                            event.currentTarget.blur();
                                        }
                                    }}
                                    placeholder="Search by name, domain, server or SHA"
                                    aria-keyshortcuts={ariaKeys('/')}
                                    autoComplete="off"
                                    autoCapitalize="none"
                                    spellCheck={false}
                                    className={cn(control, 'pr-8 pl-8 text-ellipsis max-sm:pr-2.5')}
                                />
                                <Keys
                                    keys="/"
                                    className="pointer-events-none absolute top-1/2 right-2 -translate-y-1/2 pointer-coarse:hidden max-sm:hidden"
                                />
                            </label>
                            <div
                                {...statusRow.row}
                                role="toolbar"
                                aria-label="Filter by status"
                                className="flex max-w-full items-center gap-0.5 flex-wrap rounded-md border border-line bg-sunken p-0.5 max-lg:gap-y-3 max-sm:w-full"
                            >
                                <Filter
                                    size={14}
                                    aria-hidden="true"
                                    className="mx-1.5 shrink-0 text-fg-2 max-lg:hidden"
                                />
                                {filters
                                    .filter((filter) => filter.value === 'all' || counts[filter.value] > 0)
                                    .map((filter) => (
                                        <button
                                            key={filter.value}
                                            {...statusRow.item(filter.value)}
                                            type="button"
                                            aria-pressed={statusFilter === filter.value}
                                            onClick={() => setStatusRaw(filter.value)}
                                            className={cn(
                                                'flex h-[26px] shrink-0 max-lg:grow max-lg:justify-center items-center gap-1.5 rounded-[5px] px-2.5 text-[12px] whitespace-nowrap transition-colors duration-100 max-lg:min-w-11! pointer-coarse:h-8',
                                                statusFilter === filter.value
                                                    ? 'bg-raised font-medium text-fg shadow-[0_0_0_1px_var(--color-line-strong)]'
                                                    : 'text-fg-muted hover:bg-hover hover:text-fg',
                                            )}
                                        >
                                            {filter.value !== 'all' && (
                                                <i
                                                    aria-hidden="true"
                                                    className={cn(
                                                        'size-1.5 rounded-full',
                                                        statusDot[filter.value as SiteStatus],
                                                    )}
                                                />
                                            )}
                                            {filter.label}
                                            <span className="num text-[11px] text-fg-subtle">
                                                {counts[filter.value]}
                                            </span>
                                        </button>
                                    ))}
                            </div>
                            {servers.length > 1 && (
                                <label className="flex shrink-0 items-center">
                                    <span className="sr-only">Server</span>
                                    <select
                                        value={server}
                                        onChange={(event) => setServer(event.target.value)}
                                        className={cn(
                                            control,
                                            'w-auto max-w-56 pr-8 text-[12px]',
                                            server && 'font-mono',
                                        )}
                                    >
                                        <option value="">All servers</option>
                                        {servers.map((name) => (
                                            <option key={name} value={name}>
                                                {name}
                                            </option>
                                        ))}
                                    </select>
                                </label>
                            )}
                        </div>
                    )}
                    <p role="status" className="sr-only">
                        {shown.length === sites.length
                            ? `Showing all ${plural(sites.length, 'site')}.`
                            : `Showing ${formatNumber(shown.length)} of ${plural(sites.length, 'site')}.`}
                    </p>
                    {shown.length === 0 ? (
                        <EmptyState
                            bare
                            art="search"
                            title="No matching sites"
                            action={
                                <EmptyStateAction
                                    onClick={() => {
                                        setQuery('');
                                        setStatusRaw('all');
                                        setServer('');
                                    }}
                                >
                                    Clear the filters
                                </EmptyStateAction>
                            }
                        >
                            No site matches the current search and filters.
                        </EmptyState>
                    ) : (
                        <div className="@container flex flex-col">
                            <div ref={sentinel} aria-hidden="true" />
                            <div
                                className={cn(
                                    'lbl sticky top-[var(--stuck-top)] z-10 bg-panel px-4 py-2 tracking-[0.06em] lg:top-0',
                                    columns,
                                    stuck && 'border-b border-line',
                                )}
                            >
                                <span className="flex items-baseline gap-2">
                                    <SortHead sortKey={sortKey} onSort={setSort} value="name" label="Site" />
                                </span>
                                <span className="@max-[50rem]:hidden">Status</span>
                                {hasPulse && (
                                    <span
                                        className="@max-[50rem]:hidden"
                                        title="The last 24 health checks, oldest on the left"
                                    >
                                        Health
                                    </span>
                                )}
                                <SortHead
                                    sortKey={sortKey}
                                    onSort={setSort}
                                    value="response"
                                    label="Resp. ms"
                                    align="right"
                                />
                                <span className="@max-[50rem]:hidden">
                                    <SortHead sortKey={sortKey} onSort={setSort} value="deploy" label="Last deploy" />
                                </span>
                                <span className="@max-[50rem]:hidden">Server</span>
                            </div>
                            <p className="touch-only px-4 pb-2 text-xs text-fg-muted">
                                {sortKey === 'response'
                                    ? 'Sorted by response time, slowest first. Tap Resp. to sort problems first.'
                                    : 'Tap Resp. to sort by response time, slowest first.'}
                            </p>
                            {sortKey === 'problems' && (
                                <p className="sr-only">Sorted with problems first, then by name.</p>
                            )}
                            <ul className="flex flex-col divide-y border-t border-line">
                                {shown.map((site, index) => (
                                    <SiteLine
                                        key={site.id}
                                        site={site}
                                        columns={columns}
                                        hasPulse={hasPulse}
                                        canDeploy={canDeploy}
                                        changed={changed.has(String(site.id))}
                                        onDeploy={() => previewDeploy(site.id)}
                                        {...nav.rowProps(index)}
                                    />
                                ))}
                            </ul>
                        </div>
                    )}
                </Card>
            )}
        </>
    );
}

const statusDot: Record<SiteStatus, string> = {
    up: 'bg-success-fg',
    down: 'bg-danger-fg',
    deploying: 'bg-info-fg',
    waiting: 'bg-fg-subtle',
};

interface SortHeadProps {
    value: SortKey;
    label: string;
    align?: 'left' | 'right';
    sortKey: SortKey;
    onSort: (next: SortKey) => void;
}

/** A column head that sorts by it; pressing it again goes back to problems first. */
function SortHead({ value, label, align = 'left', sortKey, onSort }: SortHeadProps) {
    const on = sortKey === value;
    const order = value === 'name' ? 'A to Z' : value === 'response' ? 'slowest first' : 'newest first';
    const response = value === 'response';
    const name = response ? 'Response time' : label;
    const hint = on ? `Sorted ${order}. Press to sort problems first` : `Sort by ${name.toLowerCase()}, ${order}`;
    const button = (
        <button
            type="button"
            onClick={() => onSort(on ? 'problems' : value)}
            aria-pressed={on}
            aria-label={response ? name : undefined}
            title={response ? undefined : hint}
            className={cn(
                'group/sort inline-flex items-center gap-1 -my-1.5 min-h-6 rounded-sm pointer-coarse:-my-2.5 pointer-coarse:py-2.5 tracking-[inherit] whitespace-nowrap uppercase hover:text-fg',
                // The hidden arrow goes before the label, so the label lines up with its numbers.
                align === 'right' && 'flex-row-reverse justify-self-end',
                on && 'font-medium text-fg',
            )}
        >
            {label}
            {on ? (
                <ArrowDown size={14} aria-hidden="true" className="text-accent-fg" />
            ) : (
                // A hint that the head sorts, shown on hover and keyboard focus only.
                <Sort
                    size={14}
                    aria-hidden="true"
                    className="@min-[50rem]:opacity-0 group-hover/sort:opacity-100 group-focus-visible/sort:opacity-100"
                />
            )}
        </button>
    );
    return response ? <Tip text={hint}>{button}</Tip> : button;
}

interface SiteLineProps {
    site: SiteRow;
    columns: string;
    hasPulse: boolean;
    canDeploy: boolean;
    /** Its status changed in the last poll: the row flashes once. */
    changed?: boolean;
    onDeploy: () => void;
    'data-kbd-active'?: true;
    ref?: (node: HTMLElement | null) => void;
}

function SiteLine({ site, columns, hasPulse, canDeploy, changed, onDeploy, ...keys }: SiteLineProps) {
    const state = site.removing ? 'info' : site.removal_error ? 'bad' : siteCellState(site);
    const look = lookFor(siteStatus, site.status);
    const word = site.removing
        ? 'Removing…'
        : site.removal_error
          ? 'Deletion failed'
          : state === 'warn'
            ? 'Slow'
            : look.label;
    const deployable = canDeploy && !site.removing && site.status !== 'deploying';
    return (
        <li
            {...keys}
            className={cn(
                'kbd-row ui-flash group/row relative transition-colors duration-100 hover:bg-hover',
                changed && 'ui-changed',
            )}
        >
            <div className={cn(columns, 'min-h-14 px-4 py-2.5')}>
                <span className="flex min-w-0 items-center gap-3">
                    <SiteTile site={site} />
                    <span className="flex min-w-0 flex-col gap-0.5">
                        <Link
                            href={`/sites/${site.id}`}
                            title={site.name}
                            className="stretch-link truncate text-[13px] font-medium text-fg"
                        >
                            {site.name}
                            <span className="sr-only @min-[50rem]:hidden">, {word}</span>
                        </Link>
                        <span className="truncate text-[12px] text-fg-muted" title={site.domain}>
                            {site.domain}
                        </span>
                        {site.removal_error && <span className="text-xs text-danger-fg">{site.removal_error}</span>}
                        <span className="flex min-w-0 items-center gap-1.5 pt-0.5 text-[11.5px] text-fg-muted @min-[50rem]:hidden">
                            <i aria-hidden="true" className={cn('size-1.5 shrink-0 rounded-full', stateDot[state])} />
                            <span aria-hidden="true" className={cn('shrink-0 font-medium', stateText[state])}>
                                {word}
                            </span>
                            <span className="truncate font-mono">
                                {site.server_name} ·{' '}
                                <Time at={site.last_deploy_at} mode="short" fallback="no deploys" />
                            </span>
                        </span>
                    </span>
                </span>
                <span
                    className={cn(
                        'inline-flex items-center gap-1.5 text-[12px] font-medium @max-[50rem]:hidden',
                        stateText[state],
                    )}
                >
                    <i aria-hidden="true" className={cn('size-1.5 shrink-0 rounded-full', stateDot[state])} />
                    {word}
                </span>
                {hasPulse && (
                    <span className="@max-[50rem]:hidden">
                        {site.pulse && site.pulse.length > 0 ? (
                            <Pulse checks={site.pulse} slots={24} variant="compact" height={18} className="w-24" />
                        ) : (
                            <span className="font-mono text-[11px] text-fg-subtle">no checks</span>
                        )}
                    </span>
                )}
                <span className="flex items-center justify-end gap-3">
                    <span
                        className={cn(
                            'num text-right text-[12px]',
                            state === 'warn' ? 'text-attention-fg' : 'text-fg-2',
                        )}
                    >
                        {typeof site.response_ms === 'number' ? (
                            <>
                                {formatNumber(site.response_ms)}
                                <span className="sr-only"> ms</span>
                            </>
                        ) : (
                            <Unknown label="No response time yet" />
                        )}
                    </span>
                    {deployable && (
                        <button
                            type="button"
                            aria-label={`Deploy ${site.name}`}
                            onClick={onDeploy}
                            className="tap-compact ui-press relative z-[1] inline-flex size-9 shrink-0 items-center justify-center rounded-md border border-line text-fg-2 @min-[50rem]:not-pointer-coarse:hidden"
                        >
                            <Rocket size={16} aria-hidden="true" />
                        </button>
                    )}
                </span>
                <span className="flex min-w-0 flex-col gap-0.5 text-[12px] @max-[50rem]:hidden">
                    {site.release_sha ? (
                        <>
                            {site.release_message && (
                                <span className="truncate text-fg-2" title={site.release_message}>
                                    {site.release_message}
                                </span>
                            )}
                            <span className="flex items-baseline gap-1.5 font-mono text-[11.5px] text-fg-muted">
                                <Time at={site.last_deploy_at} mode="short" fallback="time unknown" />
                                <span aria-hidden="true">·</span>
                                <Ident
                                    kind="sha"
                                    value={site.release_sha}
                                    repo={site.repository}
                                    // No room for the icons on a tablet; the site's page has them.
                                    className="shrink-0 pointer-coarse:max-xl:[&>:is(a,button)]:hidden"
                                />
                            </span>
                        </>
                    ) : (
                        <span className="text-fg-subtle">
                            {site.status === 'down' ? 'Live release unknown' : 'No deploys yet'}
                        </span>
                    )}
                </span>
                <span className="flex min-w-0 font-mono text-[11.5px] text-fg-muted @max-[50rem]:hidden">
                    <Link
                        href={`/servers/${site.server_id}`}
                        title={site.server_name}
                        className="relative z-[1] min-w-0 content-center truncate rounded-sm hover:text-fg hover:underline"
                    >
                        {site.server_name}
                    </Link>
                </span>
            </div>
            {/* Shown on hover and keyboard focus. With a finger the rocket deploys, and the site's page has the log. */}
            <span className="pointer-events-none absolute inset-y-0 right-3 z-[2] flex items-center opacity-0 transition-opacity duration-100 group-focus-within/row:pointer-events-auto group-focus-within/row:opacity-100 group-hover/row:pointer-events-auto group-hover/row:opacity-100 group-data-[kbd-active]/row:pointer-events-auto group-data-[kbd-active]/row:opacity-100 @max-[50rem]:hidden pointer-coarse:hidden">
                <span className="flex items-center gap-1 rounded-md border border-line-strong bg-raised p-0.5 shadow-popover">
                    <Button size="sm" variant="invisible" href={`/sites/${site.id}?open=latest`}>
                        Log
                    </Button>
                    {deployable && (
                        <Button size="sm" variant="invisible" icon="rocket" onClick={onDeploy}>
                            Deploy
                        </Button>
                    )}
                </span>
            </span>
        </li>
    );
}

/** The site's icon in a tile. Its runtime sits on the corner, unless the runtime's mark is the icon. */
function SiteTile({ site }: { site: SiteRow }) {
    const name = runtimeName(site.runtime);
    return (
        <span
            title={name}
            className="relative flex size-8 shrink-0 items-center justify-center rounded-lg border border-line bg-sunken"
        >
            <SiteMark site={site} size={18} />
            {site.favicon_url && (
                <span className="absolute -right-1 -bottom-1 flex size-4 items-center justify-center rounded-full border border-line bg-panel">
                    <RuntimeMark runtime={site.runtime} size={10} />
                </span>
            )}
            <span className="sr-only">{name}</span>
        </span>
    );
}

const stateText: Record<CellState, string> = {
    ok: 'text-success-fg',
    warn: 'text-attention-fg',
    info: 'text-info-fg',
    bad: 'text-danger-fg',
    off: 'text-fg-muted',
};

const stateDot: Record<CellState, string> = {
    ok: 'bg-success-fg',
    warn: 'bg-attention-fg',
    info: 'bg-info-fg',
    bad: 'bg-danger-fg',
    off: 'bg-fg-subtle',
};

/** No sites: what a site needs first, with links to check each. */
function SitesEmpty() {
    const { manage } = usePermissions();
    const project = useCurrentProject();
    const title = project ? `No sites in ${project.name}` : 'No sites yet';
    if (!manage)
        return (
            <EmptyState art="sites" title={title}>
                Ask an owner or admin to add a site.
            </EmptyState>
        );
    return (
        <EmptyState
            art="sites"
            title={title}
            action={<EmptyStateAction href="/sites/create">Create a site</EmptyStateAction>}
        >
            Connect a GitHub repository and domain to a ready server.
        </EmptyState>
    );
}
