import { Link } from '@inertiajs/react';
import { useDeferredValue, useMemo } from 'react';

import { Card, CardHeader } from '@/components/Card';
import { Cell, columnsFrom, DataTable, Row, type Column } from '@/components/DataTable';
import { ChevronRight } from '@/components/icons';
import { PartMark, partName } from '@/components/icons/Chips';
import { ListToolbar } from '@/components/ListToolbar';
import { AddProgram, ServerPrograms } from '@/components/server/ServerPrograms';
import { ShortList } from '@/components/ShortList';
import { StatusMark } from '@/components/StatusLed';
import { Time } from '@/components/Time';
import { useTableSort } from '@/hooks/useTableSort';
import { useUrlState } from '@/hooks/useUrlState';
import { cn } from '@/lib/cn';
import { hasSecondProgram, programNames } from '@/lib/databasePrograms';
import { compareText, exactBytes, formatBytes, plural } from '@/lib/format';
import { tabHref } from '@/lib/serverParts';
import { searchRows } from '@/lib/siteSearch';
import { cellLabel, cellTone, siteCellState } from '@/lib/siteState';
import { sortRows, type Sorting } from '@/lib/sort';
import type { ServerShowPageProps } from '@/types/pages';

type Hosted = NonNullable<ServerShowPageProps['databases']>[number];

/** From this many on there is a search. */
const SEARCH_FROM = 6;
/** So many are on the overview of a server that only keeps databases. */
const FEW = 5;

/** The rows, with the largest first where the sizes are known, and what to say about them. */
function useDatabases({ server, databases = [], database_sizes }: ServerShowPageProps) {
    const keeps = server.role === 'database';
    const available = server.status === 'ready' && !server.unreachable_since;
    // Only a server that keeps databases for others tells them.
    const sizes = keeps && available ? database_sizes : undefined;
    const known = Object.values(sizes ?? {});
    const measured = known.length > 0 ? sizes : undefined;
    // One program of the server may be down.
    const counted = known.length < databases.length ? `${known.length} of ${databases.length}` : 'all';
    const rows = useMemo(
        () =>
            databases.toSorted(
                (a, b) =>
                    (measured?.[b.name] ?? -1) - (measured?.[a.name] ?? -1) || compareText(a.site_name, b.site_name),
            ),
        [databases, measured],
    );
    const columns = useMemo<Array<Column<Hosted>>>(
        () => [
            { key: 'site', label: 'Site', width: 'minmax(12rem, 1fr)', value: (db) => db.site_name },
            { key: 'database', label: 'Database', width: 'minmax(9rem, 1fr)', value: (db) => db.name },
            ...(keeps
                ? [
                      {
                          key: 'server',
                          label: 'Site runs on',
                          width: 'minmax(8rem, 0.7fr)',
                          value: (db: Hosted) => db.app_server,
                      },
                  ]
                : []),
            ...(measured
                ? [{ key: 'size', label: 'Size', width: '11rem', value: (db: Hosted) => measured[db.name] }]
                : []),
        ],
        [keeps, measured],
    );
    const words = !keeps
        ? programNames(server.programs).join(' and ')
        : databases.length === 0
          ? ''
          : measured
            ? `${formatBytes(known.reduce((sum, size) => sum + size, 0))} in ${counted}`
            : sizes || !available
              ? 'Sizes unavailable'
              : 'Loading sizes…';
    // Where there is one program, its mark on every row would say nothing.
    const marked = hasSecondProgram(server.programs);
    return { rows, columns, words, measured, largest: Math.max(...known, 1), keeps, marked };
}

type Databases = ReturnType<typeof useDatabases>;

function DatabaseTable({
    label,
    list: { columns, measured, largest, keeps, marked },
    rows,
    sorting,
    onSort,
}: {
    label: string;
    list: Databases;
    rows: Hosted[];
    sorting?: Sorting;
    onSort?: (next: Sorting) => void;
}) {
    return (
        <DataTable
            label={label}
            columns={columns}
            stack="44rem"
            sorting={sorting}
            onSort={onSort}
            className={cn(!onSort && '[&_thead]:rounded-t-lg')}
            order={measured ? 'largest first' : 'names of sites'}
        >
            {rows.map((db) => {
                const state = siteCellState(db);
                const size = measured?.[db.name];
                return (
                    <Row
                        key={db.site_id}
                        className={cn(
                            'min-h-12 items-center py-2.5 transition-colors duration-100 hover:bg-hover',
                            // Stacked: the site and its size, then the rest under the name.
                            '@max-[44rem]:flex @max-[44rem]:flex-wrap @max-[44rem]:gap-y-0.5',
                            // A phone has two lines: the database and its site's server share the second.
                            "max-sm:before:order-1 max-sm:before:w-full max-sm:before:content-['']",
                            columnsFrom['44rem'],
                        )}
                    >
                        <Cell head className="flex items-center gap-2.5 @max-[44rem]:min-w-0 @max-[44rem]:flex-1">
                            <StatusMark tone={cellTone[state]} label={cellLabel[state]} />
                            <Link
                                href={`/sites/${db.site_id}/database`}
                                title={db.site_name}
                                className="stretch-link min-w-0 truncate py-1 text-[13px] font-medium text-fg"
                            >
                                {db.site_name}
                            </Link>
                        </Cell>
                        <Cell
                            title={db.name}
                            className="truncate font-mono text-[12px] text-fg-2 max-sm:order-2 max-sm:flex-1 max-sm:basis-0 @max-[44rem]:pl-[19px] @max-[44rem]:text-fg-muted sm:@max-[44rem]:order-2 sm:@max-[44rem]:basis-full"
                        >
                            {marked && db.kind && (
                                <span title={partName(db.kind)} className="mr-2 inline-block align-[-3px]">
                                    <PartMark part={db.kind} size={14} />
                                    <span className="sr-only">{partName(db.kind)}: </span>
                                </span>
                            )}
                            {db.name}
                        </Cell>
                        {keeps && (
                            <Cell
                                title={db.app_server}
                                className="truncate text-[12px] text-fg-muted max-sm:order-3 max-sm:max-w-[45%] sm:@max-[44rem]:order-3 sm:@max-[44rem]:basis-full sm:@max-[44rem]:pl-[19px]"
                            >
                                <span className="@min-[44rem]:hidden">on </span>
                                {db.app_server}
                            </Cell>
                        )}
                        {measured && (
                            <Cell className="flex items-center gap-3 text-[12px] text-fg-muted sm:@max-[44rem]:order-1">
                                <span
                                    aria-hidden="true"
                                    className="block h-1 w-20 overflow-hidden rounded-[2px] bg-line-muted @max-[44rem]:hidden"
                                >
                                    {size !== undefined && (
                                        <i
                                            className="block h-full rounded-[2px] bg-accent-fg/60"
                                            style={{ width: `${Math.max((size / largest) * 100, 2)}%` }}
                                        />
                                    )}
                                </span>
                                <span
                                    className="nums whitespace-nowrap"
                                    title={size === undefined ? undefined : exactBytes(size)}
                                >
                                    {size === undefined ? 'Unavailable' : formatBytes(size)}
                                </span>
                            </Cell>
                        )}
                    </Row>
                );
            })}
        </DataTable>
    );
}

/** Every database on a server and whose it is. */
export function ServerDatabases({ page }: { page: ServerShowPageProps }) {
    const list = useDatabases(page);
    const { rows, columns, words } = list;
    const [query, setQuery] = useUrlState('q', '');
    const [adding, setAdding] = useUrlState('add', '');
    const typed = useDeferredValue(query).trim();
    const [sorting, setSorting] = useTableSort('sokmo:server-databases-sort', columns);
    const many = rows.length >= SEARCH_FROM;
    const shown = useMemo(
        () =>
            searchRows(sortRows(rows, columns, sorting), many ? typed : '', (db) => [
                db.site_name,
                `${db.name} ${db.app_server}`,
            ]),
        [rows, columns, sorting, typed, many],
    );
    return (
        <div className="flex flex-col gap-3.5">
            <ServerPrograms page={page} onAdd={setAdding} />
            <Card as="section" aria-labelledby="databases-title">
                <h2 id="databases-title" className="sr-only">
                    Databases on {page.server.name}
                </h2>
                {many && (
                    <ListToolbar
                        noun="databases"
                        placeholder="Search by site or database"
                        query={query}
                        onQuery={setQuery}
                    />
                )}
                <p role="status" className="sr-only">
                    {typed && `${shown.length} of ${plural(rows.length, 'database')}.`}
                </p>
                {shown.length > 0 ? (
                    <DatabaseTable
                        label="Databases"
                        list={list}
                        rows={shown}
                        sorting={sorting}
                        onSort={many ? setSorting : undefined}
                    />
                ) : (
                    <p className="px-4 py-6 text-center text-ui text-fg-muted">
                        {rows.length > 0 ? `No database matches “${typed}”.` : 'No databases yet.'}
                    </p>
                )}
                <p className="flex flex-wrap justify-between gap-x-4 gap-y-0.5 border-t border-line px-4 py-2.5 text-[12px] text-fg-muted">
                    <span>Each site gets its own database when you create it.</span>
                    <span className="nums">{[plural(rows.length, 'database'), words].filter(Boolean).join(' · ')}</span>
                </p>
            </Card>
            {page.open_logins && <OpenLogins open={page.open_logins} />}
            {page.kept_databases && <KeptDatabases kept={page.kept_databases} marked={list.marked} />}
            <AddProgram page={page} asked={adding} onAsk={setAdding} />
        </div>
    );
}

/** Logins of removed sites that the server has not closed yet. */
function OpenLogins({ open }: { open: NonNullable<ServerShowPageProps['open_logins']> }) {
    return (
        <Card as="section" aria-labelledby="open-title">
            <CardHeader
                id="open-title"
                icon="user"
                title="Access of removed sites"
                description="Sokmo tries to close it until this server says that it is closed. The data stays."
            />
            <ShortList
                rows={open}
                noun="login"
                label="Access of removed sites"
                placeholder="Search by login or domain"
                textOf={({ name, domain }) => [name, domain]}
                className="divide-y divide-line-muted border-t border-line"
            >
                {({ name, domain }) => (
                    <li
                        key={`${name} ${domain}`}
                        className="flex flex-wrap items-baseline gap-x-4 gap-y-0.5 px-4 py-2.5 text-[12px]"
                    >
                        <span className="min-w-0 flex-[1_1_9rem] font-mono [overflow-wrap:anywhere] text-fg">
                            {name}
                        </span>
                        <span className="min-w-0 flex-[2_1_14rem] [overflow-wrap:anywhere] text-fg-muted">
                            May still be open for {domain}, which was removed
                        </span>
                    </li>
                )}
            </ShortList>
        </Card>
    );
}

/** Databases whose site was removed, or uses another one now. */
function KeptDatabases({
    kept,
    marked,
}: {
    kept: NonNullable<ServerShowPageProps['kept_databases']>;
    marked: boolean;
}) {
    return (
        <Card as="section" aria-labelledby="kept-title">
            <CardHeader
                id="kept-title"
                icon="database"
                title="Kept without a site"
                description="Their sites were removed or use another database now."
            />
            <ShortList
                rows={kept}
                noun="database"
                label="Kept without a site"
                placeholder="Search by database or domain"
                textOf={({ name, domain }) => [name, domain]}
                className="divide-y divide-line-muted border-t border-line"
            >
                {({ name, kind, domain, kept_at, confirmed }) => (
                    <li
                        key={`${kind} ${name}`}
                        className="flex flex-wrap items-baseline gap-x-4 gap-y-0.5 px-4 py-2.5 text-[12px]"
                    >
                        <span className="min-w-0 flex-[1_1_9rem] font-mono [overflow-wrap:anywhere] text-fg">
                            {marked && (
                                <span title={partName(kind)} className="mr-2 inline-block align-[-3px]">
                                    <PartMark part={kind} size={14} />
                                    <span className="sr-only">{partName(kind)}: </span>
                                </span>
                            )}
                            {name}
                        </span>
                        <span className="min-w-0 flex-[2_1_14rem] [overflow-wrap:anywhere] text-fg-muted">
                            From {domain}, kept <Time at={kept_at} mode="near" />
                        </span>
                        <span className="whitespace-nowrap text-fg-muted">
                            {confirmed ? 'Still here at the last check' : 'Not confirmed by the server'}
                        </span>
                    </li>
                )}
            </ShortList>
        </Card>
    );
}

/** The first databases, on the overview. The rest are on their own page. */
export function FirstDatabases({ page }: { page: ServerShowPageProps }) {
    const list = useDatabases(page);
    const { rows, words } = list;
    return (
        <Card as="section" aria-labelledby="databases-title">
            <CardHeader
                id="databases-title"
                icon="database"
                title="Databases"
                description={rows.length > 0 && words}
                actions={
                    rows.length > FEW && (
                        <Link
                            href={tabHref(page.server.id, 'databases')}
                            className="tap-compact inline-flex items-center gap-1 text-fg-muted hover:text-fg hover:underline"
                        >
                            See all
                            <span className="sr-only"> {plural(rows.length, 'database')}</span>
                            <ChevronRight size={14} aria-hidden="true" />
                        </Link>
                    )
                }
            />
            {rows.length > 0 ? (
                <DatabaseTable label={`Databases on ${page.server.name}`} list={list} rows={rows.slice(0, FEW)} />
            ) : (
                <p className="px-4 pb-4 text-ui text-fg-muted">
                    No databases yet. Choose this server when creating a site.
                </p>
            )}
        </Card>
    );
}
