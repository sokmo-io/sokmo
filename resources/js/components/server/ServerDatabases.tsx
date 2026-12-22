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
    return (
        <Card as="section">
            <CardHeader title="Databases" icon="database" />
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
                    rows={databases}
                    noun="database"
                    label={`Databases on ${server.name}`}
                    placeholder="Search by database or site"
                    textOf={(db) => [db.name, db.site_name]}
                    className="mx-4 mb-3 divide-y divide-line text-ui"
                >
                    {(db) => (
                        <li key={db.site_id} className="flex items-center justify-between gap-4 py-3">
                            <div className="min-w-0">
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
                            {server.unreachable_since || (database_sizes && !(db.name in database_sizes)) ? (
                                <span className="shrink-0 text-fg-muted">Size unavailable</span>
                            ) : database_sizes ? (
                                <span
                                    title={exactBytes(database_sizes[db.name])}
                                    className="shrink-0 tabular-nums text-fg-muted"
                                >
                                    {formatBytes(database_sizes[db.name])}
                                </span>
                            ) : (
                                <span className="shrink-0 text-fg-muted">Loading size…</span>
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
