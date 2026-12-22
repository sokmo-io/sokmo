import { Link, router } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import { CopyButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Cell, DataTable, Row } from '@/components/DataTable';
import { bytesColumn, exactBytes, formatBytes, formatNumber } from '@/lib/format';
import type { SiteDatabase, SshAccess, SiteShowPageProps } from '@/types/pages';

export function DatabasePanel({
    siteId,
    database,
    access,
    host,
}: {
    siteId: string;
    database?: SiteDatabase | null;
    access?: SshAccess;
    host?: SiteShowPageProps['database_host'];
}) {
    const [busy, setBusy] = useState(false);
    function load(refresh: boolean) {
        router.reload({
            only: ['database', 'ssh_access', 'database_host', 'database_choice'],
            headers: refresh ? { 'X-Sokmo-Refresh': 'database' } : {},
            onStart: () => setBusy(true),
            onFinish: () => setBusy(false),
        });
    }
    useEffect(() => load(false), [siteId, host?.network]);
    const facts = database?.facts;
    const sizes = bytesColumn(facts?.largest.map((table) => table.bytes) ?? []);
    const name = host?.database ?? database?.name;
    const role = host?.database ?? database?.role;
    return (
        <div className="grid min-w-0 gap-3.5 text-ui tabular-nums lg:grid-cols-2">
            <Card as="section">
                <CardHeader
                    title={facts ? `PostgreSQL ${facts.version}` : 'Database'}
                    icon="database"
                    actions={
                        <Button size="sm" icon="refresh" loading={busy} onClick={() => load(true)}>
                            Refresh
                        </Button>
                    }
                />
                {host && (
                    <p className="px-4 pb-3 text-ui text-fg-muted">
                        Hosted on{' '}
                        <Link className="tap-compact text-fg underline" href={'/servers/' + host.id}>
                            {host.name}
                        </Link>{' '}
                        ·{' '}
                        {host.network === 'private'
                            ? 'private network'
                            : host.network === 'public'
                              ? 'over the internet, encrypted'
                              : 'awaiting setup'}
                    </p>
                )}
                {database && facts ? (
                    <dl className="mx-4 mb-3 divide-y divide-line">
                        {[
                            ['Database', database.name],
                            ['Role', database.role],
                            ['Size', formatBytes(facts.bytes), exactBytes(facts.bytes)],
                            ['Active connections', formatNumber(facts.connections)],
                            ['Tables', formatNumber(facts.tables)],
                        ].map(([label, value, exact]) => (
                            <div key={label} className="flex flex-wrap justify-between gap-2 py-2">
                                <dt className="text-fg-muted">{label}</dt>
                                <dd title={exact} className="font-mono [overflow-wrap:anywhere]">
                                    {value}
                                </dd>
                            </div>
                        ))}
                    </dl>
                ) : (
                    <p className="px-4 pb-4 text-fg-muted" role="status">
                        {database === undefined
                            ? 'Reading database statistics…'
                            : 'Database statistics are unavailable. Check site setup and the server connection.'}
                    </p>
                )}
            </Card>
            {facts && (
                <Card as="section">
                    <CardHeader id="largest-title" title="Largest tables" description="Including indexes" />
                    {facts.largest.length ? (
                        // Only the five largest, so there is nothing to sort.
                        <DataTable
                            labelledBy="largest-title"
                            columns={[
                                { key: 'name', label: 'Table', width: 'minmax(0, 1fr)' },
                                { key: 'size', label: `Size, ${sizes.unit}`, width: '6rem', align: 'right' },
                            ]}
                        >
                            {facts.largest.map((table) => (
                                <Row key={table.name} className="grid [grid-template-columns:var(--columns)] py-2">
                                    <Cell head>
                                        <code className="[overflow-wrap:anywhere]">{table.name}</code>
                                    </Cell>
                                    <Cell title={exactBytes(table.bytes)} className="num text-right text-fg-muted">
                                        {sizes.format(table.bytes)}
                                    </Cell>
                                </Row>
                            ))}
                        </DataTable>
                    ) : (
                        <p className="px-4 pb-4 text-fg-muted">No tables yet.</p>
                    )}
                </Card>
            )}
            <Card as="section" className="lg:col-span-2">
                <CardHeader title="Connect from your computer" icon="ssh-key" />
                <div className="flex flex-col gap-2 px-4 pb-4 text-fg-muted">
                    {!access?.database_tunnel ? (
                        <p>
                            You need a site key.{' '}
                            <Link
                                className="text-fg underline"
                                href={`/sites/${siteId}?tab=settings`}
                                onSuccess={() => {
                                    document.getElementById('ssh-access-title')?.scrollIntoView({ block: 'center' });
                                }}
                            >
                                SSH access in Settings
                            </Link>
                        </p>
                    ) : name && role ? (
                        <>
                            {host ? (
                                <p>
                                    The tunnel goes through the app server to the database server{' '}
                                    {host.network === 'private'
                                        ? 'over the private network.'
                                        : 'over an encrypted internet connection.'}
                                </p>
                            ) : (
                                <p>
                                    Keep this SSH tunnel open while you use your database client. Tunnels require
                                    sokmo-agent 0.7.3 or later.
                                </p>
                            )}
                            <ConnectionLine label="SSH tunnel" value={access.database_tunnel} />
                            <ConnectionLine
                                label="Connection URL"
                                value={`postgres://${role}@127.0.0.1:5433/${name}`}
                            />
                            <p>
                                Use the password from <code>DATABASE_URL</code> (Secret). Sokmo cannot show it here.
                            </p>
                        </>
                    ) : (
                        <p>Connection details will appear when the database is available.</p>
                    )}
                </div>
            </Card>
        </div>
    );
}

function ConnectionLine({ label, value }: { label: string; value: string }) {
    return (
        <div className="flex items-center gap-3 rounded-md bg-subtle px-3 py-2">
            <code className="min-w-0 flex-1 text-fg [overflow-wrap:anywhere]">{value}</code>
            <CopyButton size="sm" label={`Copy ${label}`} value={value} />
        </div>
    );
}
