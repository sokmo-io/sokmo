import { Tip } from '@/components/Tip';
import { usePermissions } from '@/hooks/usePermissions';
import { Link, router, usePage } from '@inertiajs/react';
import { ChevronsUpDown, Filter, Logs, Rocket, Search } from '@/components/icons';
import { memo, useDeferredValue, useMemo, useRef, useState } from 'react';
import { flushSync } from 'react-dom';

import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { Checkbox } from '@/components/Checkbox';
import { SelectButton, SelectionBar } from '@/components/MoveToProject';
import { ProjectFilter } from '@/components/ProjectFilter';
import { ProjectsHint } from '@/components/ProjectsHint';
import { Cell, columnsFrom, DataTable, Row, type Column } from '@/components/DataTable';
import type { CellState } from '@/components/charts';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { SitesEmpty } from '@/components/FirstRun';
import { RuntimeMark, runtimeName } from '@/components/icons/Chips';
import { SiteMark } from '@/components/SiteMark';
import { control } from '@/components/Field';
import { Ident } from '@/components/Ident';
import { Keys } from '@/components/Kbd';
import { PageHeader } from '@/components/PageHeader';
import { Pulse } from '@/components/Pulse';
import { siteCellState } from '@/components/ServerRack';
import { Time } from '@/components/Time';
import { Unknown } from '@/components/Unknown';
import { previewDeploy } from '@/components/deploy/DeployDialog';
import { useChangedKeys } from '@/hooks/useChanges';
import { useHotkey, useListNav } from '@/hooks/useHotkeys';
import { useOpenGroups } from '@/hooks/useOpenGroups';
import { usePersistentChoice } from '@/hooks/usePersistentChoice';
import { useRovingFocus } from '@/hooks/useRovingFocus';
import { useSelection } from '@/hooks/useSelection';
import { useSitesPoll } from '@/hooks/useSitesPoll';
import { useTableSort } from '@/hooks/useTableSort';
import { useUrlState } from '@/hooks/useUrlState';
import { announce } from '@/lib/announce';
import { cn } from '@/lib/cn';
import { compareText, formatNumber, plural } from '@/lib/format';
import { ariaKeys } from '@/lib/hotkeys';
import { groupingsOf, groupSites, startsOpen, troubles, type Grouping } from '@/lib/siteGroups';
import { searchSites } from '@/lib/siteSearch';
import { sortRows, timeValue, UNSORTED, type Sorting } from '@/lib/sort';
import { lookFor, siteStatus } from '@/lib/status';
import type { PublicId, SiteRow, SiteStatus } from '@/types/models';
import type { SitesIndexPageProps, UnreachableServer } from '@/types/pages';

import { groupHeading, GroupSection } from './GroupSection';
import { lookLines, NeedsALook } from './NeedsALook';

type StatusFilter = 'all' | SiteStatus;

const statusFilters: Array<{ value: StatusFilter; label: string }> = [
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

/** The page's own order: problems first, then by name. */
function byProblem(a: SiteRow, b: SiteRow): number {
    return (statusRank[a.status] ?? 9) - (statusRank[b.status] ?? 9) || byName(a, b);
}

/** A group shows this many rows first, and a filter that finds more than this many the best few of each group. */
const FIRST_ROWS = 50;
const BEST_ROWS = 5;

const groupingLabels: Record<Grouping, string> = {
    project: 'Group by project',
    server: 'Group by server',
    none: 'No groups',
};
const groupingChoices = ['auto', 'project', 'server', 'none'] as const;

function byName(a: SiteRow, b: SiteRow): number {
    return compareText(a.name, b.name) || compareText(a.domain, b.domain);
}

function byServer(a: SiteRow, b: SiteRow): number {
    return compareText(a.server_name, b.server_name) || byName(a, b);
}

const healthFrom = '@max-[62rem]:hidden';

const columns: Array<Column<SiteRow>> = [
    { key: 'name', label: 'Site', width: 'minmax(10rem, 1fr)', value: (site) => site.name },
    { key: 'status', label: 'Status', width: '5.5rem' },
    { key: 'response', label: 'Response', width: '5.5rem', align: 'right', value: (site) => site.response_ms },
    {
        key: 'deploy',
        label: 'Last deploy',
        width: '22cqi',
        value: (site) => timeValue(site.last_deploy_at),
        resize: 'sokmo:sites-width-deploy',
    },
    {
        key: 'server',
        label: 'Server',
        width: '7.5rem',
        value: (site) => site.server_name,
        resize: 'sokmo:sites-width-server',
    },
    { key: 'actions', label: 'Actions', width: '3.75rem', quiet: true },
];
const health: Column<SiteRow> = { key: 'health', label: 'Health', width: '6rem', className: healthFrom };
const projectColumn = { key: 'project', label: 'Project', width: '7.5rem', resize: 'sokmo:sites-width-project' };
const sortable = [...columns, { ...projectColumn, value: true }];

const noServers: UnreachableServer[] = [];

export default function SitesIndex({
    sites,
    unreachable_servers: unreachable = noServers,
    project,
    projects_hint,
}: SitesIndexPageProps) {
    const { manage, deploy: canDeploy } = usePermissions();
    const up = sites.filter((site) => site.status === 'up').length;
    const busy = sites.some((site) => site.removing || site.status === 'deploying');
    const [query, setQuery] = useUrlState('q', '');
    const [status, setStatusRaw] = useUrlState('status', 'all');
    const [server, setServer] = useUrlState('server', '');
    const [urlSort, setUrlSort] = useUrlState('sort', '');
    const [savedSort, saveSort] = useTableSort('sokmo:sites-sort', sortable);
    const deferredQuery = useDeferredValue(query);
    const searchRef = useRef<HTMLInputElement>(null);

    useSitesPoll(busy, 4000, ['fleet', 'unreachable_servers']);

    useHotkey(
        '/',
        () => {
            searchRef.current?.focus();
            searchRef.current?.select();
        },
        { description: 'Search the sites', group: 'This page', enabled: sites.length >= SEARCH_FROM },
    );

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

    const statusFilter = (statusFilters.some((f) => f.value === status) ? status : 'all') as StatusFilter;
    const statusRow = useRovingFocus(statusFilter);
    const filters = Number(statusFilter !== 'all') + Number(server !== '');
    // On a phone they wait behind a button that counts them.
    const [filtersOpen, setFiltersOpen] = useState(false);
    const sorting = urlSort || savedSort;

    function sort(next: Sorting) {
        // The address says so too, or a reload would bring back an older choice from it.
        setUrlSort(next === UNSORTED ? 'problems' : next);
        saveSort(next);
    }

    const { projects = [] } = usePage().props;
    const [urlGrouping, setUrlGrouping] = useUrlState('group', '');
    const [savedGrouping, saveGrouping] = usePersistentChoice('sokmo:sites-grouping', groupingChoices, 'auto');
    const groupings = useMemo(() => groupingsOf(sites), [sites]);
    const grouping = groupings.find((way) => way === (urlGrouping || savedGrouping)) ?? groupings[0] ?? 'none';
    const grouped = grouping !== 'none';

    function groupBy(next: Grouping) {
        setUrlGrouping(next);
        saveGrouping(next);
    }

    // In a group the rows do not move either when a site goes down.
    const byGroup = grouping === 'project' ? byServer : byName;
    // Under the server's own line its name in every row says nothing.
    const place = grouping !== 'server' ? 'server' : projects.length > 1 && !project ? 'project' : null;
    const projectNames = useMemo(() => new Map(projects.map(({ id, name }) => [id, name])), [projects]);
    const hasPulse = sites.some((site) => site.pulse);
    const shownColumns = useMemo(
        () =>
            columns.flatMap((column): Array<Column<SiteRow>> => {
                if (column.key === 'response' && hasPulse) return [health, column];
                if (column.key !== 'server' || place === 'server') return [column];
                return place === null ? [] : [{ ...projectColumn, value: (site) => projectNames.get(site.project_id) }];
            }),
        [hasPulse, place, projectNames],
    );

    const shown = useMemo(() => {
        const matching = sites
            .filter(
                (site) =>
                    (statusFilter === 'all' || site.status === statusFilter) &&
                    (!server || site.server_name === server),
            )
            .sort(grouped ? byGroup : byProblem);
        return sortRows(searchSites(matching, deferredQuery), shownColumns, sorting);
    }, [sites, deferredQuery, statusFilter, server, sorting, grouped, byGroup, shownColumns]);

    const words = deferredQuery.trim();
    const filter = words || server || statusFilter !== 'all' ? [words, server, statusFilter].join('\n') : null;
    const openGroups = useOpenGroups(startsOpen(sites.length), filter);
    const groups = useMemo(() => {
        const first = filter !== null && shown.length > FIRST_ROWS ? BEST_ROWS : FIRST_ROWS;
        return grouped ? groupSites(shown, grouping, projects).map((group) => ({ ...group, first })) : [];
    }, [shown, grouped, grouping, projects, filter]);
    const look = useMemo(
        () =>
            grouped && filter === null
                ? lookLines(troubles(sites, unreachable), sites.filter((site) => site.status === 'down').length)
                : [],
        [grouped, filter, sites, unreachable],
    );

    // What J and K go through, from top to bottom.
    const stops: Array<{ href: string } | { group: PublicId }> = look.map(({ href }) => ({ href }));
    const toRow = (site: SiteRow) => ({ href: `/sites/${site.id}` });
    const sections = groups.map((group) => {
        const open = openGroups.isOpen(group.id);
        const rows = !open ? [] : openGroups.isWhole(group.id) ? group.sites : group.sites.slice(0, group.first);
        const at = stops.length;
        stops.push({ group: group.id }, ...rows.map(toRow));
        return { group, open, rows, at };
    });
    if (!grouped) stops.push(...shown.map(toRow));
    const nav = useListNav(
        stops.map((stop) => ('href' in stop ? stop.href : null)),
        (index) => {
            const stop = stops[index];
            if (stop && 'group' in stop) toggle(stop.group);
            else if (stop) router.visit(stop.href);
        },
    );

    function toggle(id: PublicId) {
        flushSync(() => openGroups.setOpen([id], !openGroups.isOpen(id)));
        // Closed from far down, the line would be left above the screen.
        document.getElementById(groupHeading(id))?.scrollIntoView({ block: 'nearest' });
    }

    const changed = useChangedKeys(
        Object.fromEntries(sites.map((site) => [String(site.id), site.status])),
        (id, _from, to) => {
            const site = sites.find((s) => String(s.id) === id);
            if (site && to) {
                announce(`${site.name} (${site.domain}) is now ${lookFor(siteStatus, to).label.toLowerCase()}.`);
            }
        },
    );
    const selection = useSelection(useMemo(() => sites.map((site) => site.id), [sites]));
    // Projects come up once there is something to sort: a second project or a long list.
    const canMove = manage && sites.length > 1 && (projects.length > 1 || sites.length > 10);

    const line = (site: SiteRow, index: number) => (
        <SiteLine
            key={site.id}
            site={site}
            hasPulse={hasPulse}
            place={place}
            projectName={place === 'project' ? projectNames.get(site.project_id) : undefined}
            canDeploy={canDeploy}
            changed={changed.has(String(site.id))}
            picked={selection.on ? selection.chosen.has(site.id) : undefined}
            onPick={selection.toggle}
            {...nav.rowProps(index)}
        />
    );
    const table = {
        columns: shownColumns,
        stack: '50rem',
        sorting,
        onSort: sort,
        order: words
            ? 'best match first'
            : !grouped
              ? 'problems first'
              : grouping === 'project'
                ? 'server, then name'
                : 'name',
    } as const;
    const firstOpen = sections.find(({ open }) => open)?.group;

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
                        <>
                            {canMove && <SelectButton selection={selection} />}
                            <Button
                                href={'/sites/create' + (project ? `?project=${project.id}` : '')}
                                icon="site"
                                variant="primary"
                            >
                                Create a site
                            </Button>
                        </>
                    )
                }
            />

            <ProjectFilter project={project} />
            {projects_hint && !selection.on && <ProjectsHint onSelect={selection.start} />}

            {sites.length === 0 ? (
                <SitesEmpty project={project} />
            ) : (
                <Card as="section" aria-label={project ? `Sites in ${project.name}` : 'All sites'}>
                    {sites.length >= SEARCH_FROM && (
                        <div role="search" className="flex flex-wrap items-center gap-2 border-b border-line px-4 py-3">
                            <label
                                className={cn(
                                    'relative flex min-w-0 flex-[1_1_240px]',
                                    groupings.length > 0 && 'max-sm:basis-32',
                                )}
                            >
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
                                    placeholder="Search by name or domain"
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
                            {groupings.length > 0 && (
                                <Button
                                    variant="default"
                                    icon={Filter}
                                    aria-expanded={filtersOpen}
                                    aria-controls="site-filters"
                                    className="h-11 sm:hidden"
                                    onClick={() => setFiltersOpen(!filtersOpen)}
                                >
                                    Filter
                                    {filters > 0 && (
                                        <span className="num ml-1.5 text-accent-fg">
                                            {filters}
                                            <span className="sr-only"> on</span>
                                        </span>
                                    )}
                                </Button>
                            )}
                            <div
                                id="site-filters"
                                className={cn('contents', groupings.length > 0 && !filtersOpen && 'max-sm:hidden')}
                            >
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
                                    {statusFilters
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
                                                <span className="trim-text">{filter.label}</span>
                                                <span className="trim-text num text-[11px] text-fg-subtle">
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
                                {groupings.length > 0 && (
                                    <div className="flex shrink-0 items-center gap-2 max-sm:w-full">
                                        <label className="flex min-w-0 max-sm:flex-1">
                                            <span className="sr-only">Groups</span>
                                            <select
                                                value={grouping}
                                                onChange={(event) => groupBy(event.target.value as Grouping)}
                                                className={cn(control, 'pr-8 text-[12px] sm:w-auto')}
                                            >
                                                {groupings.map((way) => (
                                                    <option key={way} value={way}>
                                                        {groupingLabels[way]}
                                                    </option>
                                                ))}
                                            </select>
                                        </label>
                                        {sections.length > 0 && (
                                            <Tip text={firstOpen ? 'Close all groups' : 'Open all groups'}>
                                                <button
                                                    type="button"
                                                    aria-label={firstOpen ? 'Close all groups' : 'Open all groups'}
                                                    onClick={() =>
                                                        openGroups.setOpen(
                                                            groups.map((group) => group.id),
                                                            !firstOpen,
                                                        )
                                                    }
                                                    className="tap-compact ui-press inline-flex size-8 shrink-0 items-center justify-center rounded-md border border-line-strong text-fg-2 hover:bg-hover hover:text-fg"
                                                >
                                                    <ChevronsUpDown size={15} aria-hidden="true" />
                                                </button>
                                            </Tip>
                                        )}
                                    </div>
                                )}
                            </div>
                        </div>
                    )}
                    {look.length > 0 && <NeedsALook lines={look} rowProps={nav.rowProps} />}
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
                    ) : !grouped ? (
                        <DataTable label="Sites" {...table}>
                            {shown.map(line)}
                        </DataTable>
                    ) : (
                        <div className="divide-y divide-line">
                            {sections.map(({ group, open, rows, at }) => (
                                <GroupSection
                                    key={group.id}
                                    group={group}
                                    open={open}
                                    onToggle={() => toggle(group.id)}
                                    unreachable={unreachable.some(({ id }) => id === group.id)}
                                    selection={selection}
                                    nav={nav.rowProps(at)}
                                    left={group.sites.length - rows.length}
                                    onShowAll={() => openGroups.showWhole(group.id)}
                                >
                                    <DataTable
                                        label={`Sites of ${group.name}`}
                                        {...table}
                                        head={group === firstOpen ? 'scrolls' : 'read'}
                                    >
                                        {rows.map((site, index) => line(site, at + 1 + index))}
                                    </DataTable>
                                </GroupSection>
                            ))}
                        </div>
                    )}
                    <SelectionBar
                        selection={selection}
                        kind="site"
                        items={sites}
                        shown={shown.map((site) => site.id)}
                    />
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

interface SiteLineProps {
    site: SiteRow;
    hasPulse: boolean;
    /** What the last column says. */
    place: 'server' | 'project' | null;
    projectName?: string;
    canDeploy: boolean;
    /** Its status changed in the last poll: the row flashes once. */
    changed?: boolean;
    /** Whether it is chosen, while the list is choosing. */
    picked?: boolean;
    onPick: (id: PublicId) => void;
    'data-kbd-active'?: true;
    ref?: (node: HTMLElement | null) => void;
}

const action =
    'tap-compact ui-press relative z-[1] inline-flex size-7 shrink-0 items-center justify-center rounded-md text-fg-2 hover:bg-raised hover:text-fg pointer-coarse:size-9 @max-[50rem]:size-9 @max-[50rem]:border @max-[50rem]:border-line';

const nameLine = 'stretch-link text-[13px] font-medium text-fg [overflow-wrap:anywhere] @min-[50rem]:truncate';

const SiteLine = memo(function SiteLine({
    site,
    hasPulse,
    place,
    projectName,
    canDeploy,
    changed,
    picked,
    onPick,
    ...keys
}: SiteLineProps) {
    const state = site.removing ? 'info' : site.removal_error || site.setup_failed ? 'bad' : siteCellState(site);
    const look = lookFor(siteStatus, site.status);
    const word = site.removing
        ? 'Removing…'
        : site.removal_error
          ? 'Deletion failed'
          : site.setup_failed
            ? 'Setup failed'
            : state === 'warn'
              ? 'Slow'
              : look.label;
    const deployable = canDeploy && !site.removing && site.status !== 'deploying';
    return (
        <Row
            {...keys}
            className={cn(
                'kbd-row ui-flash min-h-14 items-center py-2.5 transition-colors duration-100 hover:bg-hover',
                // Stacked, the lines under the name start where the name does: right of the icon.
                '@max-[50rem]:flex @max-[50rem]:flex-wrap @max-[50rem]:gap-x-2.5 @max-[50rem]:gap-y-1.5 @max-[50rem]:pb-3.5 @max-[50rem]:pl-15',
                "@max-[50rem]:before:order-2 @max-[50rem]:before:w-full @max-[50rem]:before:content-['']",
                columnsFrom['50rem'],
                changed && 'ui-changed',
                // Ticking takes the whole row, so its links rest.
                picked !== undefined &&
                    'has-checked:bg-accent-muted [&_a]:pointer-events-none [&_button]:pointer-events-none',
            )}
        >
            <Cell
                head
                className="flex items-center gap-3 @max-[50rem]:-ml-11 @max-[50rem]:flex-[1_1_calc(100%-3.5rem)] @max-[50rem]:pr-1"
            >
                {picked === undefined ? (
                    <SiteTile site={site} />
                ) : (
                    <span className="grid size-8 shrink-0 place-items-center">
                        <Checkbox id={`pick-${site.id}`} checked={picked} onCheckedChange={() => onPick(site.id)} />
                    </span>
                )}
                <span className="flex min-w-0 flex-col gap-0.5">
                    {picked === undefined ? (
                        <Link href={`/sites/${site.id}`} title={site.name} className={nameLine}>
                            {site.name}
                        </Link>
                    ) : (
                        <label htmlFor={`pick-${site.id}`} className={cn(nameLine, 'cursor-pointer')}>
                            {site.name}
                        </label>
                    )}
                    <span
                        className="text-[12px] text-fg-muted [overflow-wrap:anywhere] @min-[50rem]:truncate"
                        title={site.domain}
                    >
                        {site.domain}
                    </span>
                    {site.removal_error && <span className="text-xs text-danger-fg">{site.removal_error}</span>}
                </span>
            </Cell>
            <Cell
                className={cn(
                    'flex items-center gap-1.5 text-[12px] font-medium @max-[50rem]:order-3 @max-[50rem]:text-[11.5px]',
                    stateText[state],
                )}
            >
                <i aria-hidden="true" className={cn('size-1.5 shrink-0 rounded-full', stateDot[state])} />
                {word}
            </Cell>
            {hasPulse && (
                <Cell className={healthFrom}>
                    {site.pulse ? (
                        // Above the row's own link, so that the pointer reaches the bars.
                        <Link href={`/sites/${site.id}`} tabIndex={-1} className="tap-compact relative block w-24">
                            <Pulse strip={site.pulse} />
                        </Link>
                    ) : (
                        <span className="font-mono text-[11px] text-fg-subtle">no checks</span>
                    )}
                </Cell>
            )}
            <Cell
                className={cn(
                    'num text-[12px] @max-[50rem]:order-3 @max-[50rem]:text-[11.5px] @min-[50rem]:text-right',
                    state === 'warn' ? 'text-attention-fg' : 'text-fg-2',
                )}
            >
                {typeof site.response_ms === 'number' ? (
                    <>
                        {formatNumber(site.response_ms)}
                        <span className="text-fg-subtle"> ms</span>
                    </>
                ) : (
                    <Unknown label="No response time yet" />
                )}
            </Cell>
            <Cell className="flex flex-col gap-0.5 text-[12px] @max-[50rem]:order-3 @max-[50rem]:text-[11.5px]">
                {site.release_sha ? (
                    <>
                        {site.release_message && (
                            <span className="truncate text-fg-2 @max-[50rem]:hidden" title={site.release_message}>
                                {site.release_message}
                            </span>
                        )}
                        <span className="flex items-baseline gap-1.5 font-mono text-[11.5px] text-fg-muted">
                            <Time at={site.last_deploy_at} mode="short" fallback="time unknown" />
                            <span aria-hidden="true" className="@max-[50rem]:hidden">
                                ·
                            </span>
                            <Ident
                                kind="sha"
                                value={site.release_sha}
                                repo={site.repository}
                                // No room for the icons on a tablet; the site's page has them.
                                className="shrink-0 @max-[50rem]:hidden pointer-coarse:max-xl:[&>:is(a,button)]:hidden"
                            />
                        </span>
                    </>
                ) : (
                    <span className="text-fg-subtle">
                        {site.status === 'down' ? 'Live release unknown' : 'No deploys yet'}
                    </span>
                )}
            </Cell>
            {place && (
                <Cell
                    className={cn(
                        'text-[11.5px] text-fg-muted @max-[50rem]:order-3',
                        place === 'server' && 'font-mono',
                    )}
                >
                    <Link
                        href={place === 'server' ? `/servers/${site.server_id}` : `/projects/${site.project_id}`}
                        title={place === 'server' ? site.server_name : projectName}
                        className="tap-compact relative z-[1] block rounded-sm [overflow-wrap:anywhere] hover:text-fg hover:underline @min-[50rem]:truncate"
                    >
                        {place === 'server' ? site.server_name : projectName}
                    </Link>
                </Cell>
            )}
            <Cell className="flex justify-end gap-1 pointer-coarse:gap-2 @max-[50rem]:order-1">
                <Tip text="Latest log">
                    <Link
                        href={`/sites/${site.id}?open=latest`}
                        aria-label={`Latest log of ${site.name}`}
                        className={cn(action, '@max-[50rem]:hidden')}
                    >
                        <Logs size={15} aria-hidden="true" />
                    </Link>
                </Tip>
                {deployable && (
                    <Tip text="Deploy">
                        <button
                            type="button"
                            aria-label={`Deploy ${site.name}`}
                            onClick={() => previewDeploy(site.id)}
                            className={action}
                        >
                            <Rocket size={15} aria-hidden="true" />
                        </button>
                    </Tip>
                )}
            </Cell>
        </Row>
    );
});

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
