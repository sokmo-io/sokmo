import { tile } from '@/components/Tile';
import { Link, usePage } from '@inertiajs/react';
import { useDeferredValue, useMemo } from 'react';

import { Card } from '@/components/Card';
import { Checkbox } from '@/components/Checkbox';
import { Cell, columnsFrom, DataTable, Row, type Column } from '@/components/DataTable';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { GroupSection } from '@/components/GroupSection';
import { ProviderMark, providerName } from '@/components/icons/Chips';
import { knownAddress, ServerAddress } from '@/components/ServerAddress';
import { StateDot } from '@/components/FilterTiles';
import { ListToolbar } from '@/components/ListToolbar';
import { MeterBar, meterTone } from '@/components/Meters';
import { SelectionBar } from '@/components/MoveToProject';
import { lookLines, NeedsALook } from '@/components/NeedsALook';
import { PhoneServer, ServerNote, StateWord } from '@/components/ServerRack';
import { SortPicker } from '@/components/SortPicker';
import { Unknown } from '@/components/Unknown';
import { useGroupedList } from '@/hooks/useGroupedList';
import { useOpenGroups } from '@/hooks/useOpenGroups';
import { usePersistentChoice } from '@/hooks/usePersistentChoice';
import type { Selection } from '@/hooks/useSelection';
import { useTableSort } from '@/hooks/useTableSort';
import { useUrlState } from '@/hooks/useUrlState';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import {
    compareText,
    formatDiskUse,
    formatMemoryUse,
    formatNumber,
    formatPercent,
    formatServerSize,
    plural,
} from '@/lib/format';
import { PlaceName } from '@/components/icons/Flag';
import { placeOf } from '@/lib/places';
import { groupingChoices, groupRows, several, type Grouping } from '@/lib/groups';
import { searchRows } from '@/lib/siteSearch';
import { sortRows, UNSORTED, type Sorting } from '@/lib/sort';
import { troubles } from '@/lib/troubles';
import { listedLook, listedLooks, listedOf, type ListedState } from '@/lib/serverState';
import type { PublicId, ServerSummary } from '@/types/models';
import type { ServersIndexPageProps } from '@/types/pages';
import type { Project } from '@/types/shared';

import { chosenState, inState, serverFilters } from './states';

/** Up to this many servers, groups start open. A group shows as many rows first. */
const OPEN_TO = 50;

type SiteCounts = NonNullable<ServersIndexPageProps['site_counts']>;

const none = { total: 0, down: 0 };
const levels: [string, string] = ['lowest first', 'highest first'];

const byName = (a: ServerSummary, b: ServerSummary) => compareText(a.name, b.name);

const stateRank = (server: ServerSummary) => listedLooks.findIndex(({ value }) => value === listedOf(server));

const serverPage = (_page: string, filters: Record<string, string>) => {
    const query = new URLSearchParams(typeof window === 'undefined' ? '' : window.location.search);
    Object.entries(filters).forEach(([name, value]) => query.set(name, value));
    return `/servers?${query}`;
};

interface ServerTableProps {
    servers: ServerSummary[];
    counts: SiteCounts;
    project?: Project | null;
    selection: Selection;
}

/** More servers than fit as cards: one row each, under their projects. */
export function ServerTable({ servers, counts, project, selection }: ServerTableProps) {
    const { projects = [] } = usePage().props;
    const [query, setQuery] = useUrlState('q', '');
    const [status, setStatus] = useUrlState('status', 'all');
    const [urlSort, setUrlSort] = useUrlState('sort', '');
    const [urlGrouping, setUrlGrouping] = useUrlState('group', '');
    const [savedGrouping, saveGrouping] = usePersistentChoice('sokmo:servers-grouping', groupingChoices, 'auto');
    const deferredQuery = useDeferredValue(query);
    const roomy = useRoomy();

    const columns = useMemo(
        (): Array<Column<ServerSummary>> => [
            { key: 'name', label: 'Server', width: 'minmax(10rem, 1fr)', value: (server) => server.name },
            { key: 'status', label: 'Status', width: '7.5rem' },
            {
                key: 'sites',
                label: 'Sites',
                width: '6.5rem',
                value: (server) => (server.role === 'database' ? null : (counts[server.id] ?? none).total),
                ways: ['fewest first', 'most first'],
            },
            { key: 'cpu', label: 'CPU', width: '4rem', value: (server) => server.cpu_percent, ways: levels },
            {
                key: 'memory',
                label: 'Memory',
                width: '8.5rem',
                value: (server) => server.mem_used_percent,
                ways: levels,
            },
            { key: 'disk', label: 'Disk', width: '8.5rem', value: (server) => server.disk_used_percent, ways: levels },
        ],
        [counts],
    );
    const [savedSort, saveSort] = useTableSort('sokmo:servers-sort', columns);
    const sorting = urlSort || savedSort;

    function sort(next: Sorting) {
        // The address says so too, or a reload would bring back an older choice from it.
        setUrlSort(next === UNSORTED ? 'problems' : next);
        saveSort(next);
    }

    const groupings: Grouping[] =
        !project && several(servers, (server) => server.project_id) ? ['project', 'none'] : [];
    const grouping = groupings.find((way) => way === (urlGrouping || savedGrouping)) ?? groupings[0] ?? 'none';
    const grouped = grouping === 'project';

    function groupBy(next: Grouping) {
        setUrlGrouping(next);
        saveGrouping(next);
    }

    const state = chosenState(status);
    const words = deferredQuery.trim();
    const filter = words || state ? [words, state?.value].join('\n') : null;

    const shown = useMemo(() => {
        const down = (server: ServerSummary) => (counts[server.id] ?? none).down;
        const matching = (state ? inState(servers, state.value) : [...servers]).sort(
            // In a group the rows do not move when something goes wrong.
            grouped ? byName : (a, b) => stateRank(a) - stateRank(b) || down(b) - down(a) || byName(a, b),
        );
        const found = searchRows(matching, deferredQuery, (server) => [server.name, server.ip_address]);
        return sortRows(found, columns, sorting);
    }, [servers, counts, state, grouped, deferredQuery, columns, sorting]);

    const groups = useMemo(() => {
        if (!grouped) return null;
        const names = new Map(projects.map(({ id, name }) => [id, name]));
        return groupRows(shown, ({ project_id: id = '' }) => [id, names.get(id) ?? 'Another project']);
    }, [grouped, shown, projects]);

    const look = useMemo(() => {
        if (filter !== null) return [];
        const problems = servers.map((server) => ({
            ...server,
            open_alerts: server.open_alerts ?? [],
            sites: (counts[server.id] ?? none).total,
        }));
        return lookLines(troubles([], [...problems].sort(byName)), { down: 0, failing: 0 }, serverPage);
    }, [filter, servers, counts]);

    const openGroups = useOpenGroups('sokmo:servers-groups', servers.length <= OPEN_TO, filter);
    const { sections, firstOpen, nav, toggle, all } = useGroupedList({
        above: look,
        groups,
        rows: shown,
        first: OPEN_TO,
        openGroups,
        hrefOf: (server) => `/servers/${server.id}`,
    });

    const line = (server: ServerSummary, index: number) => (
        <ServerLine
            key={server.id}
            server={server}
            sites={counts[server.id] ?? none}
            picked={selection.on ? selection.chosen.has(server.id) : undefined}
            onPick={selection.toggle}
            {...nav.rowProps(index)}
        />
    );
    const table = {
        columns,
        stack: '50rem',
        sorting,
        onSort: sort,
        order: words ? 'best match first' : grouped ? 'name' : 'problems first',
    } as const;
    const list = (label: string, items: ServerSummary[], at: number, head: 'stays' | 'scrolls' | 'read') =>
        roomy ? (
            <DataTable label={label} {...table} head={head}>
                {items.map((server, index) => line(server, at + index))}
            </DataTable>
        ) : (
            <ul aria-label={label} className="divide-y divide-line-muted">
                {items.map((server, index) => (
                    <PhoneServer
                        key={server.id}
                        server={server}
                        sites={counts[server.id] ?? none}
                        picked={selection.on ? selection.chosen.has(server.id) : undefined}
                        onPick={selection.toggle}
                        {...nav.rowProps(at + index)}
                    />
                ))}
            </ul>
        );

    return (
        <Card as="section" aria-label={project ? `Servers in ${project.name}` : 'All servers'}>
            <ListToolbar
                noun="servers"
                placeholder="Search by name or IP"
                query={query}
                onQuery={setQuery}
                status={state?.value ?? 'all'}
                statuses={[
                    { value: 'all', label: 'All', count: servers.length },
                    ...serverFilters
                        .map((option) => ({ ...option, count: inState(servers, option.value).length }))
                        .filter(
                            ({ value }) =>
                                value === state?.value || servers.some((server) => listedOf(server) === value),
                        ),
                ]}
                onStatus={setStatus}
                active={
                    state
                        ? [
                              {
                                  label: state.label,
                                  mark: state.dot && <StateDot className={state.dot} />,
                                  off: () => setStatus('all'),
                              },
                          ]
                        : []
                }
                left={plural(shown.length, 'server')}
                grouping={grouping}
                groupings={groupings}
                onGrouping={groupBy}
                groups={all}
            >
                {!roomy && <SortPicker columns={columns} sorting={sorting} order={table.order} onSort={sort} />}
            </ListToolbar>
            {look.length > 0 && <NeedsALook lines={look} rowProps={nav.rowProps} className="border-b border-line" />}
            <p role="status" className="sr-only">
                {shown.length === servers.length
                    ? `Showing all ${plural(servers.length, 'server')}.`
                    : `Showing ${formatNumber(shown.length)} of ${plural(servers.length, 'server')}.`}
            </p>
            {shown.length === 0 ? (
                <EmptyState
                    bare
                    art="search"
                    title="No matching servers"
                    action={
                        <EmptyStateAction
                            onClick={() => {
                                setQuery('');
                                setStatus('all');
                            }}
                        >
                            Clear the filters
                        </EmptyStateAction>
                    }
                >
                    No server matches the current search and filters.
                </EmptyState>
            ) : !groups ? (
                list('Servers', shown, look.length, 'stays')
            ) : (
                <div className="divide-y divide-line">
                    {sections.map(({ group, open, rows, at }) => (
                        <GroupSection
                            key={group.id}
                            group={group}
                            noun="server"
                            open={open}
                            onToggle={() => toggle(group.id)}
                            {...marksOf(group.items)}
                            selection={selection}
                            nav={nav.rowProps(at)}
                            left={group.items.length - rows.length}
                            onShowAll={() => openGroups.showWhole(group.id)}
                        >
                            {list(`Servers of ${group.name}`, rows, at + 1, group === firstOpen ? 'scrolls' : 'read')}
                        </GroupSection>
                    ))}
                </div>
            )}
            <SelectionBar
                selection={selection}
                kind="server"
                items={servers}
                shown={shown.map((server) => server.id)}
            />
        </Card>
    );
}

/** What the line of a project says about its servers. */
function marksOf(servers: ServerSummary[]) {
    const count = (...values: ListedState[]) => servers.filter((server) => values.includes(listedOf(server))).length;
    const bad = count('unreachable', 'failed', 'disk', 'down');
    const warn = count('alerts', 'look', 'stale');
    return {
        notes: [
            bad > 0 && { text: `${formatNumber(bad)} in trouble`, tone: 'bad' as const },
            warn > 0 && { text: `${formatNumber(warn)} to look at`, tone: 'warn' as const },
        ],
        bar: [
            ['bg-cell-bad', bad],
            ['bg-cell-warn', warn],
            ['bg-cell-info', count('provisioning')],
            ['cell-hollow', count('waiting')],
            ['bg-cell-quiet', count('ready')],
        ] as Array<[string, number]>,
    };
}

interface ServerLineProps {
    server: ServerSummary;
    sites: { total: number; down: number };
    /** Whether it is chosen, while the list is choosing. */
    picked?: boolean;
    onPick: (id: PublicId) => void;
    'data-kbd-active'?: true;
    ref?: (node: HTMLElement | null) => void;
}

const nameLine =
    'stretch-link font-mono text-[12.5px] font-medium text-fg [overflow-wrap:anywhere] @min-[50rem]:truncate';

function ServerLine({ server, sites, picked, onPick, ...keys }: ServerLineProps) {
    const state = listedLook(server);
    const place = placeOf(server.provider, server.region);
    const size = formatServerSize(server.size_label);
    return (
        <Row
            {...keys}
            className={cn(
                'kbd-row min-h-14 items-center py-2.5 transition-colors duration-100 hover:bg-hover',
                // Stacked, the lines under the name start where the name does: right of the mark.
                '@max-[50rem]:flex @max-[50rem]:flex-wrap @max-[50rem]:gap-x-4 @max-[50rem]:gap-y-1.5 @max-[50rem]:pb-3.5 @max-[50rem]:pl-15',
                "@max-[50rem]:before:order-1 @max-[50rem]:before:-mt-1.5 @max-[50rem]:before:w-full @max-[50rem]:before:content-['']",
                columnsFrom['50rem'],
                // Ticking takes the whole row, so its links rest.
                picked !== undefined &&
                    'has-checked:bg-accent-muted [&_.z-10]:pointer-events-none [&_a]:pointer-events-none',
            )}
        >
            <Cell head className="flex items-center gap-3 @max-[50rem]:-ml-11 @max-[50rem]:w-[calc(100%+2.75rem)]">
                {picked === undefined ? (
                    <span
                        title={providerName(server.provider) ?? undefined}
                        className={cn(tile.sm, 'border border-line bg-sunken')}
                    >
                        <ProviderMark provider={server.provider} size={16} />
                    </span>
                ) : (
                    <span className="grid size-8 shrink-0 place-items-center">
                        <Checkbox id={`pick-${server.id}`} checked={picked} onCheckedChange={() => onPick(server.id)} />
                    </span>
                )}
                <span className="flex min-w-0 flex-col gap-0.5">
                    {picked === undefined ? (
                        <Link href={`/servers/${server.id}`} prefetch title={server.name} className={nameLine}>
                            {server.name}
                        </Link>
                    ) : (
                        <label htmlFor={`pick-${server.id}`} className={cn(nameLine, 'cursor-pointer')}>
                            {server.name}
                        </label>
                    )}
                    <span className="flex min-w-0 flex-wrap items-center gap-x-1.5 font-mono text-[11px] text-fg-muted">
                        <ServerAddress ip={server.ip_address} />
                        {size && <span>{knownAddress(server.ip_address) ? `· ${size}` : size}</span>}
                        {place && (
                            <span>
                                · <PlaceName place={place} />
                            </span>
                        )}
                    </span>
                </span>
            </Cell>
            <Cell className="flex flex-col items-start gap-0.5 @max-[50rem]:flex-row @max-[50rem]:flex-wrap @max-[50rem]:items-baseline @max-[50rem]:gap-x-3">
                <StateWord tone={state.tone} label={state.label} />
                <ServerNote server={server} />
            </Cell>
            <Cell className="flex flex-col items-start gap-0.5 text-[12px] @max-[50rem]:flex-row @max-[50rem]:gap-x-3">
                {server.role === 'database' ? (
                    <span className="num text-fg-2">{plural(server.database_count ?? 0, 'database')}</span>
                ) : (
                    <>
                        <SitesLink server={server} sites={sites.total} />
                        {sites.down > 0 && <SitesLink server={server} sites={sites.down} down />}
                    </>
                )}
            </Cell>
            <Level
                label="CPU"
                percent={server.cpu_percent}
                amount={null}
                className="@max-[50rem]:w-12 @max-[21rem]:w-full @min-[36rem]:@max-[50rem]:flex-1"
            />
            <Level
                label="Memory"
                percent={server.mem_used_percent}
                amount={server.mem_bytes ? formatMemoryUse(server.mem_bytes) : null}
                className={wideLevel}
            />
            <Level
                label="Disk"
                percent={server.disk_used_percent}
                amount={server.disk_bytes ? formatDiskUse(server.disk_bytes) : null}
                className={wideLevel}
            />
        </Row>
    );
}

function SitesLink({ server, sites, down }: { server: ServerSummary; sites: number; down?: boolean }) {
    const text = down ? `${formatNumber(sites)} down` : plural(sites, 'site');
    if (sites === 0) return <span className="num text-fg-subtle">{text}</span>;
    return (
        <Link
            href={`/sites?server=${encodeURIComponent(server.name)}${down ? '&status=down' : ''}`}
            className={cn(
                'num tap-compact relative z-[1] rounded-sm hover:underline',
                down ? 'font-medium text-danger-fg' : 'text-fg-2 hover:text-fg',
            )}
        >
            {text}
            <span className="sr-only"> on {server.name}</span>
        </Link>
    );
}

const wideLevel = '@max-[50rem]:min-w-22 @max-[50rem]:flex-1';

/** How full it is: the real size, and a bar. The processor has only a share. */
function Level({
    label,
    percent,
    amount,
    className,
}: {
    label: string;
    percent: number | null | undefined;
    amount: string | null;
    className: string;
}) {
    const has = typeof percent === 'number';
    const tone = meterTone(has ? Math.round(percent) : null);
    return (
        <Cell className={cn('flex flex-col gap-1.5 @max-[50rem]:order-2', className)}>
            <span
                title={has ? `${label}: ${formatPercent(percent)} used` : undefined}
                className={cn(
                    'num text-[11.5px] whitespace-nowrap',
                    tone === 'bad' ? 'text-danger-fg' : tone === 'warn' ? 'text-attention-fg' : 'text-fg-2',
                )}
            >
                <span className="block text-fg-muted @min-[50rem]:hidden">{label}</span>
                {has ? (amount ?? formatPercent(percent)) : <Unknown label="Not measured" />}
            </span>
            <MeterBar label={label} percent={percent} />
        </Cell>
    );
}
