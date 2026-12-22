import { Link } from '@inertiajs/react';

import { Card, CardHeader } from '@/components/Card';
import { ShortList } from '@/components/ShortList';
import { Topology } from '@/components/Topology';
import { exactBytes, formatBytes } from '@/lib/format';
import type { ServerShowPageProps } from '@/types/pages';

/** What a database server hosts, and for whom. */
export function ServerDatabases({ page }: { page: ServerShowPageProps }) {
    const { server, databases = [], database_sizes } = page;
    const available = server.status === 'ready' && !server.unreachable_since;
    const sizes = available ? database_sizes : undefined;
    const known = Object.values(sizes ?? {});
    const largest = Math.max(...known, 1);
    const unknown = !available || (sizes && known.length === 0);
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
            {databases.length > 0 && (
                <div className="border-b border-line px-4 pt-1 pb-4">
                    <Topology
                        database={server}
                        links={databases.map((db) => ({
                            site: {
                                id: db.site_id,
                                name: db.site_name,
                                status: db.status,
                                response_ms: db.response_ms,
                            },
                            app: { id: db.app_server_id, name: db.app_server },
                            network: db.network,
                        }))}
                    />
                </div>
            )}
            {databases.length ? (
                <ShortList
                    rows={rows}
                    noun="database"
                    label={`Databases on ${server.name}`}
                    placeholder="Search by database or site"
                    textOf={(db) => [db.name, db.site_name]}
                    className="mx-4 mb-3 divide-y divide-line text-ui"
                >
                    {(db) => (
                        <li key={db.site_id} className="flex items-center justify-between gap-4 py-3">
                            <div className="min-w-0 flex-1">
                                <code className="block truncate text-fg">{db.name}</code>
                                <p className="mt-0.5 truncate text-[12px] text-fg-muted">
                                    Used by{' '}
                                    <Link
                                        className="tap-compact text-fg-2 hover:underline"
                                        href={'/sites/' + db.site_id + '?tab=database'}
                                    >
                                        {db.site_name}
                                    </Link>
                                </p>
                            </div>
                            {sizes && !unknown && (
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
