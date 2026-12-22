import { Tip } from '@/components/Tip';
import { usePermissions } from '@/hooks/usePermissions';
import { Link, usePage } from '@inertiajs/react';
import { Logs, Rocket } from '@/components/icons';
import { memo, useDeferredValue, useMemo, type ComponentProps } from 'react';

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
import { GroupSection } from '@/components/GroupSection';
import { RuntimeMark, runtimeName } from '@/components/icons/Chips';
import { SiteMark } from '@/components/SiteMark';
import { control } from '@/components/Field';
import { Ident } from '@/components/Ident';
import { ListToolbar } from '@/components/ListToolbar';
import { lookLines, NeedsALook } from '@/components/NeedsALook';
import { PageHeader } from '@/components/PageHeader';
import { Pulse } from '@/components/Pulse';
import { siteCellState } from '@/components/ServerRack';
import { Time } from '@/components/Time';
import { Unknown } from '@/components/Unknown';
import { previewDeploy } from '@/components/deploy/DeployDialog';
import { useChangedKeys } from '@/hooks/useChanges';
import { useGroupedList } from '@/hooks/useGroupedList';
import { useOpenGroups } from '@/hooks/useOpenGroups';
import { usePersistentChoice } from '@/hooks/usePersistentChoice';
import { useSelection } from '@/hooks/useSelection';
import { useSitesPoll } from '@/hooks/useSitesPoll';
import { useTableSort } from '@/hooks/useTableSort';
import { useUrlState } from '@/hooks/useUrlState';
import { announce } from '@/lib/announce';
import { cn } from '@/lib/cn';
import { compareText, formatNumber, plural } from '@/lib/format';
import { groupingChoices, type Grouping } from '@/lib/groups';
import { groupingsOf, groupSites, startsOpen } from '@/lib/siteGroups';
import { searchSites } from '@/lib/siteSearch';
import { sortRows, timeValue, UNSORTED, type Sorting } from '@/lib/sort';
import { lookFor, siteStatus } from '@/lib/status';
import { failing, troubles } from '@/lib/troubles';
import type { PublicId, SiteRow, SiteStatus } from '@/types/models';
import type { SitesIndexPageProps, UnreachableServer } from '@/types/pages';

/** Links from other lists lead to these; they are no choices of their own. */
type LinkedFilter = 'problem' | 'after-deploy' | `answer-${number}`;
type SiteState = SiteStatus | 'slow';
type StateFilter = 'all' | SiteState;
type StatusFilter = StateFilter | LinkedFilter;

const stateFilters: Array<{ value: StateFilter; label: string }> = [
    { value: 'all', label: 'All' },
    { value: 'down', label: 'Down' },
    { value: 'slow', label: 'Slow' },
    { value: 'deploying', label: 'Deploying' },
    { value: 'up', label: 'Up' },
    { value: 'waiting', label: 'Waiting' },
];

/** The answer of a site that is down; 0 when there was none. */
const failedAnswer = ({ status, pulse }: SiteRow) =>
    status === 'down' && pulse ? (pulse.codes?.[pulse.ms.length - 1] ?? 200) : null;

/** What a link to `?status=` shows, or null when it is one of the choices. */
function linkedFilter(status: string): { label: string; matches: (site: SiteRow) => boolean } | null {
    if (status === 'problem') return { label: 'With a problem', matches: failing };
    if (status === 'after-deploy') {
        return { label: 'Down after a deploy', matches: (site) => Boolean(site.after_deploy) };
    }
    const code = /^answer-(\d{1,3})$/.exec(status)?.[1];
    if (code === undefined) return null;
    return {
        label: code === '0' ? 'Down without an answer' : `Down with ${Number(code) >= 400 ? 'error ' : ''}${code}`,
        matches: (site) => failedAnswer(site) === Number(code),
    };
}

/** A slow site is up, but its row says Slow, so the filters keep the two apart. */
const stateOf = (site: SiteRow): SiteState => (siteCellState(site) === 'warn' ? 'slow' : site.status);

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

/** This page or the servers page with these filters, in the same project and grouping. */
function filtered(page: string, filters: Record<string, string>): string {
    const query = new URLSearchParams(typeof window === 'undefined' ? '' : window.location.search);
    if (page !== '/sites') query.delete('group');
    Object.entries(filters).forEach(([name, value]) => query.set(name, value));
    return `${page}?${query}`;
}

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

    useSitesPoll(busy, 4000, ['fleet', 'unreachable_servers']);

    const servers = useMemo(() => [...new Set(sites.map((site) => site.server_name))].sort(), [sites]);

    const linked = linkedFilter(status);
    const counts = useMemo(() => {
        const result = Object.fromEntries(stateFilters.map(({ value }) => [value, 0])) as Record<StateFilter, number>;
        sites.forEach((site) => {
            if (server && site.server_name !== server) {
                return;
            }
            result.all += 1;
            const state = stateOf(site);
            if (state in result) {
                result[state] += 1;
            }
        });
        return result;
    }, [sites, server]);

    const statusFilter = (linked || stateFilters.some((f) => f.value === status) ? status : 'all') as StatusFilter;
    const filters = Number(statusFilter !== 'all') + Number(server !== '');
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
                    (linked ? linked.matches(site) : statusFilter === 'all' || stateOf(site) === statusFilter) &&
                    (!server || site.server_name === server),
            )
            .sort(grouped ? byGroup : byProblem);
        return sortRows(searchSites(matching, deferredQuery), shownColumns, sorting);
    }, [sites, deferredQuery, statusFilter, server, sorting, grouped, byGroup, shownColumns]);

    const words = deferredQuery.trim();
    const filter = words || server || statusFilter !== 'all' ? [words, server, statusFilter].join('\n') : null;
    const openGroups = useOpenGroups('sokmo:sites-groups', startsOpen(sites.length), filter);
    const groups = useMemo(
        () => (grouped ? groupSites(shown, grouping, projects) : null),
        [shown, grouped, grouping, projects],
    );
    const look = useMemo(() => {
        if (!grouped || filter !== null) return [];
        const silent = unreachable.map(({ id, name, since }) => ({
            id,
            name,
            status: 'ready' as const,
            unreachable_since: since,
            open_alerts: [],
            sites: sites.filter((site) => site.server_id === id).length,
        }));
        const here = silent.filter((server) => server.sites > 0);
        // One line for them all counts what the servers page then lists.
        const listed = !project && here.length === silent.length;
        const all = {
            down: sites.filter((site) => site.status === 'down').length,
            failing: sites.filter(failing).length,
        };
        return lookLines(troubles(sites, here, listed), all, filtered);
    }, [grouped, filter, sites, unreachable, project]);
    const { sections, firstOpen, nav, toggle, all } = useGroupedList({
        above: look,
        groups,
        rows: shown,
        first: filter !== null && shown.length > FIRST_ROWS ? BEST_ROWS : FIRST_ROWS,
        openGroups,
        hrefOf: (site) => `/sites/${site.id}`,
    });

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
                        <ListToolbar
                            noun="sites"
                            placeholder="Search by name or domain"
                            query={query}
                            onQuery={setQuery}
                            status={statusFilter}
                            statuses={[
                                ...stateFilters
                                    .filter(({ value }) => value === 'all' || counts[value] > 0)
                                    .map(({ value, label }) => ({
                                        value: value as StatusFilter,
                                        label,
                                        count: counts[value],
                                        dot: value === 'all' ? undefined : statusDot[value],
                                    })),
                                ...(linked
                                    ? [
                                          {
                                              value: statusFilter,
                                              label: linked.label,
                                              count: sites.filter(
                                                  (site) =>
                                                      linked.matches(site) && (!server || site.server_name === server),
                                              ).length,
                                              dot: 'bg-danger-fg',
                                          },
                                      ]
                                    : []),
                            ]}
                            onStatus={setStatusRaw}
                            folds={groupings.length > 0}
                            filters={filters}
                            grouping={grouping}
                            groupings={groupings}
                            onGrouping={groupBy}
                            groups={all}
                        >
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
                        </ListToolbar>
                    )}
                    {look.length > 0 && (
                        <NeedsALook lines={look} rowProps={nav.rowProps} className="border-b border-line" />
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
                                    noun="site"
                                    open={open}
                                    onToggle={() => toggle(group.id)}
                                    {...marksOf(
                                        group.items,
                                        unreachable.some(({ id }) => id === group.id),
                                    )}
                                    selection={selection}
                                    nav={nav.rowProps(at)}
                                    left={group.items.length - rows.length}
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

/** What the line of a group says about its sites. */
function marksOf(sites: SiteRow[], unreachable: boolean): Pick<ComponentProps<typeof GroupSection>, 'notes' | 'bar'> {
    const count = (state: SiteState) => sites.filter((site) => stateOf(site) === state).length;
    const down = count('down');
    return {
        notes: [
            down > 0 && { text: `${formatNumber(down)} down`, tone: 'bad' },
            unreachable && { text: 'unreachable', tone: 'bad' },
        ],
        bar: [
            ['bg-cell-bad', down],
            ['bg-cell-warn', count('slow')],
            ['bg-cell-info', count('deploying')],
            ['cell-hollow', count('waiting')],
            ['bg-cell-quiet', count('up')],
        ],
    };
}

const statusDot: Record<SiteState, string> = {
    up: 'bg-success-fg',
    down: 'bg-danger-fg',
    slow: 'bg-attention-fg',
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
