import { Link, router } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import { CopyButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { formatBytes } from '@/components/Meters';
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
                            ['Size', formatBytes(facts.bytes)],
                            ['Active connections', facts.connections],
                            ['Tables', facts.tables],
                        ].map(([label, value]) => (
                            <div key={label} className="flex flex-wrap justify-between gap-2 py-2">
                                <dt className="text-fg-muted">{label}</dt>
                                <dd className="font-mono [overflow-wrap:anywhere]">{value}</dd>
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
                    <CardHeader title="Largest tables" description="Including indexes" />
                    {facts.largest.length ? (
                        <ul className="mx-4 mb-3 divide-y divide-line">
                            {facts.largest.map((table) => (
                                <li key={table.name} className="flex justify-between gap-3 py-2">
                                    <code className="[overflow-wrap:anywhere]">{table.name}</code>
                                    <span className="shrink-0 text-fg-muted">{formatBytes(table.bytes)}</span>
                                </li>
                            ))}
                        </ul>
                    ) : (
                        <p className="px-4 pb-4 text-fg-muted">No tables yet.</p>
                    )}
                </Card>
            )}
            <Card as="section" className="lg:col-span-2">
                <CardHeader title="Connect from your computer" icon="ssh-key" />
                <div className="flex flex-col gap-2 px-4 pb-4 text-fg-muted">
                    {host ? (
                        <>
                            <p>
                                Use an SSH account on {host.name} with permission to forward ports. Replace USER with
                                that account.
                            </p>
                            <ConnectionLine
                                label="SSH tunnel"
                                value={`ssh -N -L 5433:127.0.0.1:5432${host.port === 22 ? '' : ' -p ' + host.port} USER@${host.address}`}
                            />
                            {database && (
                                <ConnectionLine
                                    label="Connection URL"
                                    value={`postgres://${database.role}@127.0.0.1:5433/${database.name}`}
                                />
                            )}
                            <p>
                                Use the password from <code>DATABASE_URL</code> in the site’s environment.
                            </p>
                        </>
                    ) : !access?.can_connect ? (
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
                    ) : database ? (
                        <>
                            <p>
                                Keep this SSH tunnel open while you use your database client. Tunnels require
                                sokmo-agent 0.7.3 or later.
                            </p>
                            <ConnectionLine
                                label="SSH tunnel"
                                value={`ssh -N -L 5433:127.0.0.1:5432${access.port === 22 ? '' : ` -p ${access.port}`} ${access.user}@${access.host}`}
                            />
                            <ConnectionLine
                                label="Connection URL"
                                value={`postgres://${database.role}@127.0.0.1:5433/${database.name}`}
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
