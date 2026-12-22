import { Link } from '@inertiajs/react';

import { Card, CardHeader } from '@/components/Card';
import { ShortList } from '@/components/ShortList';
import { StatusMark } from '@/components/StatusLed';
import { cn } from '@/lib/cn';
import { exactBytes, formatBytes } from '@/lib/format';
import { cellLabel, cellTone, siteCellState } from '@/lib/siteState';
import type { ServerShowPageProps } from '@/types/pages';

/** What a database server hosts, and for whom. */
export function ServerDatabases({ page }: { page: ServerShowPageProps }) {
    const { server, databases = [], database_sizes } = page;
    const available = server.status === 'ready' && !server.unreachable_since;
    const sizes = available ? database_sizes : undefined;
    const known = Object.values(sizes ?? {});
    const largest = Math.max(...known, 1);
    const unknown = !available || (sizes && known.length === 0);
    const measured = sizes !== undefined && !unknown;
    const rows = databases.toSorted((a, b) => (sizes?.[b.name] ?? -1) - (sizes?.[a.name] ?? -1));
    return (
        <Card as="section">
            <CardHeader
                title="Databases"
                beside
                description={
                    databases.length === 0
                        ? undefined
                        : unknown
                          ? 'Sizes unavailable'
                          : sizes
                            ? `${formatBytes(known.reduce((sum, size) => sum + size, 0))} · largest first`
                            : 'Loading sizes…'
                }
            />
            {databases.length ? (
                <ShortList
                    rows={rows}
                    noun="database"
                    label={`Databases on ${server.name}`}
                    placeholder="Search by database or site"
                    textOf={(db) => [db.name, db.site_name]}
                    className={cn(
                        'gap-x-px text-ui [&>li]:border-t [&>li]:border-line',
                        !measured && 'grid grid-cols-1 lg:grid-cols-2',
                    )}
                >
                    {(db) => (
                        <li key={db.site_id} className="flex items-center justify-between gap-4 px-4 py-3">
                            <div
                                className={cn(
                                    'min-w-0 flex-1',
                                    !measured && 'sm:flex sm:items-baseline sm:justify-between sm:gap-4',
                                )}
                            >
                                <code className="block truncate text-fg" title={db.name}>
                                    {db.name}
                                </code>
                                <p className="truncate text-[12px] text-fg-muted max-sm:mt-0.5 sm:max-w-[60%]">
                                    <StatusMark
                                        tone={cellTone[siteCellState(db)]}
                                        label={cellLabel[siteCellState(db)]}
                                        size={9}
                                        className="mr-1.5 inline"
                                    />
                                    Used by{' '}
                                    <Link
                                        className="tap-compact text-fg-2 hover:underline"
                                        href={'/sites/' + db.site_id + '?tab=database'}
                                    >
                                        {db.site_name}
                                    </Link>
                                </p>
                            </div>
                            {measured && (
                                <span className="flex w-24 shrink-0 flex-col gap-1.5 text-right text-[12px] text-fg-muted sm:w-64 sm:flex-row sm:items-center sm:gap-4">
                                    <span
                                        title={db.name in sizes ? exactBytes(sizes[db.name]) : undefined}
                                        className="nums sm:order-last sm:w-20 sm:shrink-0"
                                    >
                                        {db.name in sizes ? formatBytes(sizes[db.name]) : 'Unavailable'}
                                    </span>
                                    <span
                                        aria-hidden="true"
                                        className="block h-1 overflow-hidden rounded-[2px] bg-line-muted sm:flex-1"
                                    >
                                        {db.name in sizes && (
                                            <i
                                                className="block h-full rounded-[2px] bg-accent-fg/60"
                                                style={{ width: `${Math.max((sizes[db.name] / largest) * 100, 2)}%` }}
                                            />
                                        )}
                                    </span>
                                </span>
                            )}
                        </li>
                    )}
                </ShortList>
            ) : (
                <p className="px-4 pb-4 text-ui text-fg-muted">
                    {available ? 'No databases yet. Choose this server when creating a site.' : 'No databases yet.'}
                </p>
            )}
        </Card>
    );
}
