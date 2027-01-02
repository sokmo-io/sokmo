import { LastCheck } from '@/components/ServerRack';
import { Tip } from '@/components/Tip';
import { usePermissions } from '@/hooks/usePermissions';
import { Link, usePage } from '@inertiajs/react';
import { Logs, Rocket } from '@/components/icons';
import { memo, useCallback, useDeferredValue, useMemo, type ComponentProps } from 'react';

import { Card } from '@/components/Card';
import { Checkbox } from '@/components/Checkbox';
import { SelectionBar } from '@/components/MoveToProject';
import { Cell, cellFrom, columnsFrom, DataTable, Row, type Column } from '@/components/DataTable';
import type { CellState } from '@/components/charts';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { GroupSection } from '@/components/GroupSection';
import { SiteKind, SiteTile } from '@/components/SiteMark';
import { Commit } from '@/components/Commit';
import { StateDot } from '@/components/FilterTiles';
import { ListToolbar, type ActiveFilter } from '@/components/ListToolbar';
import { ExtensionMark } from '@/components/php/ExtensionMark';
import { PhpFilters, phpValueWords, phpWord } from '@/components/php/PhpFilters';
import { lookLines, NeedsALook } from '@/components/NeedsALook';
import { Pulse } from '@/components/Pulse';
import { SortPicker } from '@/components/SortPicker';
import { cellLabel, siteCellState, siteRank } from '@/lib/siteState';
import { Time } from '@/components/Time';
import { Unknown } from '@/components/Unknown';
import { DefaultMark } from '@/components/visitors/DefaultSite';
import { previewDeploy } from '@/components/deploy/DeployDialog';
import { useChangedKeys } from '@/hooks/useChanges';
import { useGroupedList } from '@/hooks/useGroupedList';
import { useOpenGroups } from '@/hooks/useOpenGroups';
import type { PhpSites } from '@/hooks/usePhpSites';
import { usePersistentChoice } from '@/hooks/usePersistentChoice';
import type { Selection } from '@/hooks/useSelection';
import { useSitesPoll } from '@/hooks/useSitesPoll';
import { useTableSort } from '@/hooks/useTableSort';
import { useUrlState } from '@/hooks/useUrlState';
import { useRoomy } from '@/hooks/useWide';
import { announce } from '@/lib/announce';
import { cn } from '@/lib/cn';
import { compareText, formatList, formatNumber, plural } from '@/lib/format';
import { groupingChoices, type Grouping } from '@/lib/groups';
import { groupingsOf, groupSites, startsOpen } from '@/lib/siteGroups';
import { searchSites } from '@/lib/siteSearch';
import { sortRows, timeValue, UNSORTED, type Sorting } from '@/lib/sort';
import { lookFor, siteStatus } from '@/lib/status';
import { failing, troubles } from '@/lib/troubles';
import { kindName } from '@/lib/kinds';
import type { PublicId, Runtime, SiteRow, SiteStatus } from '@/types/models';
import type { UnreachableServer } from '@/types/pages';
import type { Project } from '@/types/shared';
import { RuntimeMark } from '@/components/icons/Chips';
import { Picker } from '@/components/Picker';

/** Links from other lists lead to these; they are no choices of their own. */
type LinkedFilter = 'problem' | 'after-deploy' | 'worker-stopped' | `answer-${number}`;
type SiteState = SiteStatus | 'slow' | 'failed-deploy';
type MarkedFilter = SiteState | 'laravel-ended';
type StateFilter = 'all' | MarkedFilter;
type StatusFilter = StateFilter | LinkedFilter;

const stateFilters: Array<{ value: StateFilter; label: string }> = [
    { value: 'all', label: 'All' },
    { value: 'down', label: 'Down' },
    { value: 'slow', label: 'Slow' },
    { value: 'failed-deploy', label: 'Deploy failed' },
    { value: 'deploying', label: 'Deploying' },
    { value: 'unchecked', label: 'Not checked' },
    { value: 'unknown', label: 'Unknown' },
    { value: 'up', label: 'Up' },
    { value: 'waiting', label: 'Waiting' },
    { value: 'laravel-ended', label: 'No more security fixes' },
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
    if (status === 'worker-stopped') {
        return { label: 'Queue workers stopped', matches: (site) => Boolean(site.worker_failed) };
    }
    const code = /^answer-(\d{1,3})$/.exec(status)?.[1];
    if (code === undefined) return null;
    return {
        label: code === '0' ? 'Down without an answer' : `Down with ${Number(code) >= 400 ? 'error ' : ''}${code}`,
        matches: (site) => failedAnswer(site) === Number(code),
    };
}

/** A slow site is up, but its row says Slow, so the filters keep the two apart. The same after a failed deploy. */
function stateOf(site: SiteRow): SiteState {
    const cell = siteCellState(site);
    return cell === 'warn' ? 'slow' : cell === 'failed' ? 'failed-deploy' : site.status;
}

function matchesStatus(site: SiteRow, status: StatusFilter) {
    if (status === 'laravel-ended') return Boolean(site.laravel_ended);
    return status === 'all' || stateOf(site) === status;
}

function statusCounts(sites: SiteRow[], wanted: (site: SiteRow) => boolean) {
    const result = Object.fromEntries(stateFilters.map(({ value }) => [value, 0])) as Record<StateFilter, number>;
    sites.forEach((site) => {
        if (!wanted(site)) return;
        result.all += 1;
        if (matchesStatus(site, 'laravel-ended')) result['laravel-ended'] += 1;
        const state = stateOf(site);
        if (state in result) {
            result[state] += 1;
        }
    });
    return result;
}

/** Past this many sites, the search box, filters and server select appear. */
const SEARCH_FROM = 6;

/** The page's own order: problems first, then by name. */
function byProblem(a: SiteRow, b: SiteRow): number {
    return Number(failing(b)) - Number(failing(a)) || siteRank(a) - siteRank(b) || byName(a, b);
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

const columns: Array<Column<SiteRow>> = [
    { key: 'name', label: 'Site', width: 'minmax(10rem, 1fr)', value: (site) => site.name },
    { key: 'status', label: 'Status', width: '5.5rem' },
    {
        key: 'response',
        label: 'Response',
        width: '5.5rem',
        align: 'right',
        value: (site) => site.response_ms,
        ways: ['fastest first', 'slowest first'],
    },
    {
        key: 'deploy',
        label: 'Last deploy',
        width: '22cqi',
        value: (site) => timeValue(site.last_deploy_at),
        ways: ['oldest first', 'newest first'],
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
const health: Column<SiteRow> = { key: 'health', label: 'Health', width: '6rem', from: '62rem' };
const projectColumn = { key: 'project', label: 'Project', width: '7.5rem', resize: 'sokmo:sites-width-project' };
const sortable = [...columns, { ...projectColumn, value: true }];

const noServers: UnreachableServer[] = [];

/** A list with these filters, in the same project and grouping. */
function filtered(page: string, filters: Record<string, string>): string {
    const query = new URLSearchParams(typeof window === 'undefined' ? '' : window.location.search);
    if (page === '/servers') query.delete('group');
    Object.entries(filters).forEach(([name, value]) => query.set(name, value));
    return `${page}?${query}`;
}

interface SitesListProps {
    sites: SiteRow[];
    /** The list of one server. Then no row, filter or group names a server. */
    server?: { id: PublicId; name: string };
    /** Name the server on each row when the page has no server heading. */
    showServer?: boolean;
    unreachable?: UnreachableServer[];
    /** The list holds only this project. */
    project?: Project | null;
    /** The filters for PHP, where the server applies them. */
    php?: PhpSites;
    /** For choosing several sites, where the page has a button for it. */
    selection?: Selection;
}

/** Many sites: search, filters, groups and one row each. The page of all sites and the page of a server share it. */
export function SitesList(props: SitesListProps) {
    const { sites, server: home, unreachable = noServers, project, php, selection } = props;
    const { deploy: canDeploy } = usePermissions();
    const roomy = useRoomy();
    const busy = sites.some((site) => site.removing || site.status === 'deploying');
    const [query, setQuery] = useUrlState('q', '');
    const [status, setStatusRaw] = useUrlState('status', 'all');
    const [urlServer, setServer] = useUrlState('server', '');
    const server = home ? '' : urlServer;
    const [urlKind, setKind] = useUrlState('kind', '');
    const kind = Object.hasOwn(kindName, urlKind) ? (urlKind as Runtime) : '';
    const [urlSort, setUrlSort] = useUrlState('sort', '');
    const [savedSort, saveSort] = useTableSort('sokmo:sites-sort', sortable);
    const deferredQuery = useDeferredValue(query);

    // No event says that the checks stopped, so it also asks while nothing happens.
    useSitesPoll(busy, 4000, home ? ['fleet', 'server'] : ['fleet', 'unreachable_servers'], 'throttle', 15_000);

    const servers = useMemo(() => [...new Set(sites.map((site) => site.server_name))].sort(), [sites]);

    /** One kind is no choice, unless the address asks for another one. */
    const kinds = useMemo(() => {
        const count = new Map<Runtime, number>();
        for (const { runtime } of sites) count.set(runtime, (count.get(runtime) ?? 0) + 1);
        if (kind && !count.has(kind)) count.set(kind, 0);
        const list = [...count].sort(([a], [b]) => compareText(kindName[a], kindName[b]));
        return list.length > 1 || kind ? list : [];
    }, [sites, kind]);
    const wanted = useCallback(
        (site: SiteRow) => (!server || site.server_name === server) && (!kind || site.runtime === kind),
        [server, kind],
    );

    const linked = linkedFilter(status);
    const counts = useMemo(() => statusCounts(sites, wanted), [sites, wanted]);

    const statusFilter = (linked || stateFilters.some((f) => f.value === status) ? status : 'all') as StatusFilter;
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
    const inProjects = projects.length > 1 && !project && grouping !== 'project';
    const place = grouping !== 'server' && props.showServer ? 'server' : inProjects ? 'project' : null;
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
            .filter((site) => (linked ? linked.matches(site) : matchesStatus(site, statusFilter)) && wanted(site))
            .sort(grouped ? byGroup : byProblem);
        return sortRows(searchSites(matching, deferredQuery), shownColumns, sorting);
    }, [sites, deferredQuery, statusFilter, wanted, sorting, grouped, byGroup, shownColumns]);

    const words = deferredQuery.trim();
    const extension = php?.filter?.extension;
    const values = php?.filter?.values;
    const filtering = words || server || kind || statusFilter !== 'all' || extension || values;
    const filter = filtering ? [words, server, kind, statusFilter, extension?.id, values].join('\n') : null;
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
        return lookLines(troubles(sites, here, listed), all, (page, { server: name, ...filters }) =>
            home && page === '/sites'
                ? filtered(`/servers/${home.id}/sites`, filters)
                : filtered(page, name ? { server: name, ...filters } : filters),
        );
    }, [grouped, filter, sites, unreachable, project, home?.id]);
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

    const line = (site: SiteRow, index: number) => (
        <SiteLine
            key={site.id}
            site={site}
            hasPulse={hasPulse}
            place={place}
            fact={sorting.replace('-', '')}
            projectName={place === 'project' ? projectNames.get(site.project_id) : undefined}
            php={phpWord(site)}
            canDeploy={canDeploy}
            changed={changed.has(String(site.id))}
            picked={selection?.on ? selection.chosen.has(site.id) : undefined}
            onPick={selection?.toggle}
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

    /**
     * A link can open a short list with a filter: it says so, and how to get out of it. A short list also has the bar
     * when an app needs an update, because no row says that.
     */
    const bar = sites.length >= SEARCH_FROM || filter !== null || sites.some((site) => site.laravel_ended);
    const headless = bar && !roomy;
    const state = linked ?? stateFilters.find(({ value }) => value === statusFilter);
    const active: ActiveFilter[] = [
        ...(state && statusFilter !== 'all'
            ? [
                  {
                      label: state.label,
                      mark: <StateDot className={linked ? 'bg-danger-fg' : statusDot[statusFilter as MarkedFilter]} />,
                      off: () => setStatusRaw('all'),
                  },
              ]
            : []),
        ...(server ? [{ label: server, off: () => setServer('') }] : []),
        ...(kind
            ? [
                  {
                      label: kindName[kind as Runtime],
                      mark: <RuntimeMark runtime={kind as Runtime} size={15} />,
                      off: () => setKind(''),
                  },
              ]
            : []),
        ...(php && extension
            ? [
                  {
                      label: extension.name,
                      mark: <ExtensionMark one={extension} size={14} />,
                      off: () => php.set({ extension: '' }),
                  },
              ]
            : []),
        ...(php && values ? [{ label: phpValueWords[values], off: () => php.set({ values: '' }) }] : []),
    ];

    return (
        <Card
            as="section"
            aria-label={home ? `Sites on ${home.name}` : project ? `Sites in ${project.name}` : 'All sites'}
        >
            {bar && (
                <ListToolbar
                    noun="sites"
                    placeholder="Search by name or domain"
                    query={query}
                    onQuery={setQuery}
                    status={statusFilter}
                    statuses={[
                        ...stateFilters
                            .filter(
                                ({ value }) =>
                                    value === 'all' ||
                                    counts[value] > 0 ||
                                    (value === 'laravel-ended' && value === statusFilter),
                            )
                            .map(({ value, label }) => ({
                                value: value as StatusFilter,
                                label,
                                count: counts[value],
                                full: value === 'laravel-ended',
                                dot: value === 'all' ? undefined : statusDot[value],
                            })),
                        ...(linked
                            ? [
                                  {
                                      value: statusFilter,
                                      label: linked.label,
                                      count: sites.filter((site) => linked.matches(site) && wanted(site)).length,
                                      dot: 'bg-danger-fg',
                                  },
                              ]
                            : []),
                    ]}
                    onStatus={setStatusRaw}
                    active={active}
                    left={plural(shown.length, 'site')}
                    grouping={grouping}
                    groupings={groupings}
                    onGrouping={groupBy}
                    groups={all}
                >
                    {servers.length > 1 && (
                        <Picker
                            label="Server"
                            size="bar"
                            value={server}
                            searchPlaceholder="Find a server"
                            options={[
                                { value: '', label: 'All servers' },
                                ...servers.map((name) => ({ value: name, label: name })),
                            ]}
                            onChange={setServer}
                            className="max-w-56"
                        />
                    )}
                    {kinds.length > 0 && (
                        <Picker
                            label="Framework"
                            size="bar"
                            value={kind}
                            options={[
                                { value: '', label: 'All frameworks' },
                                ...kinds.map(([runtime, count]) => ({
                                    value: runtime,
                                    label: kindName[runtime],
                                    hint: formatNumber(count),
                                    icon: <RuntimeMark runtime={runtime} size={15} />,
                                })),
                            ]}
                            onChange={setKind}
                        />
                    )}
                    {php && <PhpFilters php={php} />}
                    {headless && (
                        <SortPicker columns={shownColumns} sorting={sorting} order={table.order} onSort={sort} />
                    )}
                </ListToolbar>
            )}
            {look.length > 0 && <NeedsALook lines={look} rowProps={nav.rowProps} className="border-b border-line" />}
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
                                setKind('');
                                if (extension || values) php?.set({ extension: '', values: '' });
                            }}
                        >
                            Clear the filters
                        </EmptyStateAction>
                    }
                >
                    No site matches the current search and filters.
                </EmptyState>
            ) : !grouped ? (
                <DataTable label="Sites" {...table} head={!roomy ? 'read' : 'stays'}>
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
                                head={group === firstOpen && roomy ? 'scrolls' : 'read'}
                            >
                                {rows.map((site, index) => line(site, at + 1 + index))}
                            </DataTable>
                        </GroupSection>
                    ))}
                </div>
            )}
            {selection && (
                <SelectionBar selection={selection} kind="site" items={sites} shown={shown.map((site) => site.id)} />
            )}
        </Card>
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
            ['cell-hollow', count('unchecked') + count('unknown') + count('waiting')],
            ['bg-cell-quiet', count('up')],
        ],
    };
}

const statusDot: Record<MarkedFilter, string> = {
    'laravel-ended': 'bg-attention-fg',
    up: 'bg-success-fg',
    down: 'bg-danger-fg',
    slow: 'bg-attention-fg',
    'failed-deploy': 'bg-attention-fg',
    deploying: 'bg-info-fg',
    unchecked: 'bg-fg-subtle',
    unknown: 'bg-fg-subtle',
    waiting: 'bg-fg-subtle',
};

interface SiteLineProps {
    site: SiteRow;
    hasPulse: boolean;
    /** What the last column says. */
    place: 'server' | 'project' | null;
    /** What the list is sorted by: on a phone the row has room for that one. */
    fact: string;
    projectName?: string;
    /** What it was found by among the PHP sites. */
    php?: string;
    canDeploy: boolean;
    /** Its status changed in the last poll: the row flashes once. */
    changed?: boolean;
    /** Whether it is chosen, while the list is choosing. */
    picked?: boolean;
    onPick?: (id: PublicId) => void;
    'data-kbd-active'?: true;
    ref?: (node: HTMLElement | null) => void;
}

/** On a phone a row has two lines: name and state, then domain and one fact. The site's page has the rest. */
const factOnly = (shown: boolean) =>
    shown ? 'max-sm:col-start-2 max-sm:row-start-2 max-sm:text-right max-sm:max-w-28' : 'max-sm:hidden';

const action =
    'tap-compact ui-press relative z-[1] inline-flex h-[26px] w-7 shrink-0 items-center justify-center rounded-md text-fg-2 hover:bg-raised hover:text-fg @max-[50rem]:size-8 pointer-coarse:size-9! @max-[50rem]:border @max-[50rem]:border-line';

const nameLine =
    'stretch-link min-w-0 text-[13px] font-medium text-fg [overflow-wrap:anywhere] max-sm:truncate @min-[50rem]:truncate';

const SiteLine = memo(function SiteLine({
    site,
    hasPulse,
    place,
    fact,
    projectName,
    php,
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
            : state === 'warn' || state === 'failed'
              ? cellLabel[state]
              : look.label;
    const shownFact = fact === 'deploy' || (fact === place && place !== null) ? fact : 'response';
    const deployable = canDeploy && site.runtime !== 'unknown' && !site.removing && site.status !== 'deploying';
    return (
        <Row
            {...keys}
            className={cn(
                'group/ident kbd-row ui-flash min-h-14 items-center py-2.5 transition-colors duration-100 hover:bg-hover',
                // Stacked, the lines under the name start where the name does: right of the icon.
                'sm:@max-[50rem]:flex sm:@max-[50rem]:flex-wrap sm:@max-[50rem]:gap-x-2.5 sm:@max-[50rem]:gap-y-1.5 sm:@max-[50rem]:pb-3.5 sm:@max-[50rem]:pl-15',
                "sm:@max-[50rem]:before:order-2 sm:@max-[50rem]:before:w-full sm:@max-[50rem]:before:content-['']",
                'max-sm:grid max-sm:grid-cols-[minmax(0,1fr)_auto] max-sm:gap-y-0.5',
                columnsFrom['50rem'],
                changed && 'ui-changed',
                // Ticking takes the whole row, so its links rest.
                picked !== undefined &&
                    'has-checked:bg-accent-muted [&_a]:pointer-events-none [&_button]:pointer-events-none',
            )}
        >
            <Cell
                head
                className="flex items-center gap-3 max-sm:row-span-2 sm:@max-[50rem]:-ml-11 sm:@max-[50rem]:flex-[1_1_calc(100%-3.5rem)] sm:@max-[50rem]:pr-1"
            >
                {picked === undefined ? (
                    <SiteTile site={site} />
                ) : (
                    <span className="grid size-8 shrink-0 place-items-center">
                        <Checkbox id={`pick-${site.id}`} checked={picked} onCheckedChange={() => onPick?.(site.id)} />
                    </span>
                )}
                <span className="flex min-w-0 flex-col gap-0.5">
                    <span className="flex min-w-0 items-center gap-1.5">
                        {picked === undefined ? (
                            <Link href={`/sites/${site.id}`} prefetch title={site.name} className={nameLine}>
                                {site.name}
                            </Link>
                        ) : (
                            <label htmlFor={`pick-${site.id}`} className={cn(nameLine, 'cursor-pointer')}>
                                {site.name}
                            </label>
                        )}
                        <SiteKind site={site} />
                        {site.default_site && <DefaultMark />}
                        {php && (
                            // Without room for the whole word it goes to the second line, which is hidden.
                            <span
                                title={site.php_changed && `Changed: ${formatList(site.php_changed)}`}
                                className="flex h-4 min-w-0 shrink-[9999] flex-wrap overflow-hidden text-[11.5px] leading-4 text-fg-muted before:h-4 before:w-0"
                            >
                                <span className="whitespace-nowrap">{php}</span>
                            </span>
                        )}
                    </span>
                    <span
                        className={cn(
                            'text-[12px] text-fg-muted [overflow-wrap:anywhere] max-sm:truncate @min-[50rem]:truncate',
                            site.removal_error && 'max-sm:hidden',
                        )}
                        title={site.domain}
                    >
                        {site.domain}
                    </span>
                    {site.removal_error && (
                        <span className="text-xs text-danger-fg max-sm:truncate">{site.removal_error}</span>
                    )}
                </span>
            </Cell>
            <Cell
                className={cn(
                    'flex items-center gap-1.5 text-[12px] font-medium max-sm:justify-end max-sm:whitespace-nowrap @max-[50rem]:order-3 @max-[50rem]:text-[11.5px]',
                    stateText[state],
                )}
            >
                <i aria-hidden="true" className={cn('size-1.5 shrink-0 rounded-full', stateDot[state])} />
                {word}
            </Cell>
            {hasPulse && (
                <Cell className={cellFrom['62rem']}>
                    {site.pulse ? (
                        // Above the row's own link, so that the pointer reaches the bars.
                        <Link href={`/sites/${site.id}`} tabIndex={-1} className="tap-compact relative block w-24">
                            <Pulse strip={site.pulse} />
                        </Link>
                    ) : (
                        <span className="nums text-[11.5px] text-fg-subtle">no checks</span>
                    )}
                </Cell>
            )}
            <Cell
                className={cn(
                    'nums text-[12px] @max-[50rem]:order-3 @max-[50rem]:text-[12px] @min-[50rem]:text-right',
                    factOnly(
                        shownFact === 'response' && (typeof site.response_ms === 'number' || Boolean(site.checked_at)),
                    ),
                    state === 'warn' ? 'text-attention-fg' : 'text-fg-2',
                )}
            >
                {typeof site.response_ms === 'number' ? (
                    <>
                        {formatNumber(site.response_ms)}
                        <span className="text-fg-subtle"> ms</span>
                    </>
                ) : site.checked_at ? (
                    <LastCheck at={site.checked_at} />
                ) : (
                    <Unknown label="No response time yet" />
                )}
            </Cell>
            <Cell
                className={cn(
                    'flex flex-col gap-0.5 text-[12px] @max-[50rem]:order-3 @max-[50rem]:text-[11.5px]',
                    factOnly(shownFact === 'deploy'),
                )}
            >
                {site.release_sha ? (
                    <>
                        {site.release_message && (
                            <span className="truncate text-fg-2 @max-[50rem]:hidden" title={site.release_message}>
                                {site.release_message}
                            </span>
                        )}
                        <span className="flex items-baseline gap-1.5 nums text-[12px] text-fg-muted">
                            <Time at={site.last_deploy_at} mode="short" fallback="time unknown" />
                            <span aria-hidden="true" className="@max-[50rem]:hidden">
                                ·
                            </span>
                            <Commit
                                row
                                copyable
                                sha={site.release_sha}
                                repo={site.repository}
                                // Leave the way to GitHub when only one icon fits.
                                className="shrink-0 @max-[50rem]:hidden pointer-coarse:max-xl:[&>button]:hidden"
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
                        factOnly(shownFact === place),
                    )}
                >
                    <Link
                        href={place === 'server' ? `/servers/${site.server_id}` : `/projects/${site.project_id}`}
                        title={place === 'server' ? site.server_name : projectName}
                        className="tap-compact relative z-[1] block rounded-sm [overflow-wrap:anywhere] hover:text-fg hover:underline max-sm:truncate @min-[50rem]:truncate"
                    >
                        {place === 'server' ? site.server_name : projectName}
                    </Link>
                </Cell>
            )}
            <Cell className="flex justify-end gap-1 max-sm:hidden pointer-coarse:gap-2 @max-[50rem]:order-1">
                <Tip text="Latest log">
                    <Link
                        href={`/sites/${site.id}?open=latest`}
                        aria-label={`Latest log of ${site.name}`}
                        className={cn(action, '@max-[50rem]:hidden')}
                    >
                        <Logs size={16} aria-hidden="true" />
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
                            <Rocket size={16} aria-hidden="true" />
                        </button>
                    </Tip>
                )}
            </Cell>
        </Row>
    );
});

const stateText: Record<CellState, string> = {
    ok: 'text-success-fg',
    warn: 'text-attention-fg',
    failed: 'text-attention-fg',
    info: 'text-info-fg',
    bad: 'text-danger-fg',
    unchecked: 'text-fg-muted',
    unknown: 'text-fg-muted',
    off: 'text-fg-muted',
};

const stateDot: Record<CellState, string> = {
    ok: 'bg-success-fg',
    warn: 'bg-attention-fg',
    failed: 'bg-attention-fg',
    info: 'bg-info-fg',
    bad: 'bg-danger-fg',
    unchecked: 'bg-fg-subtle',
    unknown: 'bg-fg-subtle',
    off: 'bg-fg-subtle',
};
