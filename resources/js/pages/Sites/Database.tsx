import { Link, router } from '@inertiajs/react';
import { useEffect, useState, type ReactNode } from 'react';

import { CopyButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { CommandText } from '@/components/CommandBox';
import { CopyConnection, ShowPassword } from '@/components/database/AppLogin';
import { Logins } from '@/components/database/Logins';
import { NewPassword } from '@/components/database/NewPassword';
import { DatabaseSpace } from '@/components/database/Space';
import { Banner } from '@/components/FormAlert';
import { FoldedCard } from '@/components/Phone';
import { PartMark, partName } from '@/components/icons/Chips';
import { SiteMark } from '@/components/SiteMark';
import { Skeleton } from '@/components/Skeleton';
import { StatusMark } from '@/components/StatusLed';
import { Unknown } from '@/components/Unknown';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { NO_BACKUPS, TABLE_LOCKED } from '@/lib/databaseChoice';
import { exactBytes, formatBytes, plural } from '@/lib/format';
import type { SiteDetail } from '@/types/models';
import type { Locked, SiteDatabase, SiteShowPageProps, SshAccess } from '@/types/pages';

type Host = SiteShowPageProps['database_host'];

export function DatabasePanel({
    site,
    database: read,
    disk,
    access,
    host,
    passwordChange,
    canManage = false,
}: {
    site: Pick<SiteDetail, 'id' | 'name' | 'runtime' | 'favicon_url' | 'server_name' | 'database_kind'>;
    database?: SiteDatabase | Locked | null;
    disk?: [number, number] | null;
    access?: SshAccess;
    host?: Host;
    passwordChange?: SiteShowPageProps['database_login_change'];
    canManage?: boolean;
}) {
    const [busy, setBusy] = useState(false);
    function load(refresh: boolean) {
        router.reload({
            only: ['database', 'database_disk', 'ssh_access', 'database_host', 'database_choice'],
            headers: refresh ? { 'X-Sokmo-Refresh': 'database' } : {},
            onStart: () => setBusy(true),
            onFinish: () => setBusy(false),
        });
    }
    useEffect(() => load(false), [site.id, host?.network]);
    const locked = read === 'locked';
    const database = locked ? null : read;
    const loading = database === undefined;
    const facts = database?.facts;
    const name = host?.database ?? database?.name;
    const program = partName(site.database_kind ?? 'postgresql');
    const postgres = program === partName('postgresql');
    return (
        <div className="flex min-w-0 flex-col gap-3.5 text-ui tabular-nums">
            <div
                className={cn(
                    'flex items-center gap-x-4 gap-y-2',
                    !loading && !facts && 'max-sm:flex-col max-sm:items-stretch',
                )}
            >
                {loading || facts ? (
                    <p
                        className="flex min-w-0 flex-1 items-start gap-2 text-[13px] leading-5 text-fg-2"
                        role={loading ? 'status' : undefined}
                    >
                        <span className="grid h-5 place-items-center">
                            <StatusMark tone={facts ? 'ok' : 'neutral'} />
                        </span>
                        {facts ? (
                            <span>
                                <b className="font-medium text-fg">
                                    {program} {facts.release ?? facts.version}
                                </b>{' '}
                                answers.
                            </span>
                        ) : (
                            'Reading the database…'
                        )}
                    </p>
                ) : (
                    <div className="min-w-0 flex-1" role="status">
                        <Banner tone="warning">
                            {locked
                                ? TABLE_LOCKED
                                : 'Sokmo cannot read the database now. Check site setup and the server connection.'}
                        </Banner>
                    </div>
                )}
                <Button variant="default" size="sm" icon="refresh" loading={busy} onClick={() => load(true)}>
                    Refresh
                </Button>
            </div>
            {facts?.encoding && (
                <Banner tone="warning" folded title="This database is not in UTF-8">
                    {facts.encoding === 'SQL_ASCII'
                        ? 'It is in SQL_ASCII: PostgreSQL does not check the text that your app saves, and lengths, sorting and capital letters can be wrong outside English.'
                        : `It is in ${facts.encoding}: a letter that this encoding does not have cannot be saved.`}{' '}
                    Sokmo leaves it as it is, because a change could damage your data.{' '}
                    {database?.new_in_utf8
                        ? 'A new database on this server is in UTF-8.'
                        : 'New databases on this server are in UTF-8 when it has sokmo-agent 0.17.0 or newer.'}
                </Banner>
            )}
            <div className={cn('grid grid-cols-1 gap-3.5', (loading || facts) && 'xl:grid-cols-[minmax(0,1fr)_336px]')}>
                <div className="contents xl:flex xl:min-w-0 xl:flex-col xl:gap-3.5">
                    <AppConnection
                        site={site}
                        host={host}
                        name={name}
                        user={host?.database ?? database?.role}
                        loading={loading}
                        answers={!!facts}
                        canManage={canManage}
                        tunnel={access?.database_tunnel}
                        waits={access?.database_waits}
                        foot={<NewPassword site={site} change={passwordChange} canManage={canManage} />}
                    />
                    <FromYourComputer
                        siteId={site.id}
                        kind={site.database_kind}
                        access={access}
                        host={host}
                        name={name}
                        user={host?.database ?? database?.role}
                        canManage={canManage}
                    />
                    {postgres ? (
                        <Logins
                            siteId={site.id}
                            tunnel={access?.database_tunnel}
                            elsewhere={access?.database_elsewhere}
                            canManage={canManage}
                        />
                    ) : (
                        <NotYet kind={program}>Sokmo cannot make logins for people in {program} yet.</NotYet>
                    )}
                    <LargestTables facts={facts} loading={loading} />
                </div>
                {(loading || facts) && (
                    <DatabaseSpace
                        server={host?.name ?? site.server_name}
                        facts={facts}
                        disk={disk}
                        loading={loading}
                        className="max-xl:order-first max-sm:order-none"
                    />
                )}
            </div>
        </div>
    );
}

/** What this kind of database cannot do yet, said where a person would look for it. */
function NotYet({ kind, children }: { kind: string; children: ReactNode }) {
    return (
        <Card as="section" aria-label={`Not possible with ${kind} yet`}>
            <CardHeader title="Logins for people" icon="user" />
            <p className="border-t border-line-muted p-4 pt-3 text-[12.5px] leading-[18px] text-fg-2">{children}</p>
        </Card>
    );
}

/** A SQLite database is a file, so there is no login and no server to ask. */
export function DatabaseFile({ baseDir }: { baseDir: string }) {
    const file = `${baseDir}/shared/database.sqlite`;
    return (
        <Card as="section" aria-labelledby="database-file-title">
            <CardHeader id="database-file-title" title="One file" icon="database" />
            <div className="flex flex-col gap-4 border-t border-line-muted p-4 pt-3">
                <div className="flex min-w-0 items-center gap-3.5">
                    <PartMark part="sqlite" size={30} />
                    <div className="min-w-0">
                        <p className="text-[13px] leading-5 font-medium text-fg">SQLite</p>
                        <p className="text-[12.5px] leading-[18px] text-fg-2">
                            Every release of the app opens the same file. A deploy never replaces it.
                        </p>
                    </div>
                </div>
                <CommandLine label="Copy path" value={file} />
                <p className="text-[12.5px] leading-[18px] text-fg-2">
                    {NO_BACKUPS} The file goes with the site when you delete it, so copy it first if you need the data.
                </p>
            </div>
        </Card>
    );
}

/** The app, what it signs in with, and its database. */
function AppConnection({
    site,
    host,
    name,
    user,
    loading,
    answers,
    canManage,
    tunnel,
    waits,
    foot,
}: {
    site: Pick<SiteDetail, 'id' | 'name' | 'runtime' | 'favicon_url' | 'server_name' | 'database_kind'>;
    host?: Host;
    name?: string;
    user?: string;
    loading: boolean;
    /** The database answered just now, so the line to it is green. */
    answers: boolean;
    canManage: boolean;
    tunnel?: string | null;
    waits?: boolean;
    foot: ReactNode;
}) {
    const unknown = loading ? <Skeleton className="w-20" /> : <Unknown />;
    const line = answers ? 'bg-cell-ok' : 'bg-line-strong';
    const way = !host
        ? 'Same server'
        : host.network === 'private'
          ? 'Private network'
          : host.network === 'public'
            ? 'Internet, encrypted'
            : 'Waiting for setup';
    return (
        <Card as="section" aria-labelledby="app-login-title">
            <CardHeader id="app-login-title" title="How your app gets in" icon="link" />
            <div className="flex flex-col gap-4 border-t border-line-muted p-4 pt-3">
                <p className="text-[12.5px] leading-[18px] text-fg-2">
                    Sokmo made this login and gave it to the app. There is nothing for you to copy.
                </p>
                <dl className="grid grid-cols-[minmax(0,1fr)_minmax(28px,0.5fr)_minmax(0,1fr)] items-center gap-y-2">
                    <End
                        label="App"
                        mark={<SiteMark site={site} size={22} />}
                        name={site.name}
                        place={host && site.server_name}
                    />
                    <div aria-hidden="true" className="relative flex items-center">
                        <i className={cn('size-1.5 shrink-0 rounded-full', line)} />
                        <i className={cn('h-px flex-1', line)} />
                        <i className={cn('size-1.5 shrink-0 rounded-full', line)} />
                        <span className="absolute inset-x-1 top-full pt-1 text-center text-[11.5px] leading-4 text-fg-muted max-sm:hidden">
                            {way}
                        </span>
                    </div>
                    <End
                        label="Database"
                        mark={<PartMark part={site.database_kind ?? 'postgresql'} size={22} />}
                        name={name ?? unknown}
                        place={
                            host && (
                                <Link
                                    className="tap-compact font-mono text-fg-2 underline"
                                    href={'/servers/' + host.id}
                                >
                                    {host.name}
                                </Link>
                            )
                        }
                    />
                    <p className="col-span-3 text-center text-[11.5px] leading-4 text-fg-muted sm:sr-only">{way}</p>
                </dl>
                <dl className="grid grid-cols-1 divide-line-muted rounded-lg border border-line bg-sunken max-sm:divide-y sm:grid-cols-[minmax(0,1.15fr)_minmax(0,1fr)] sm:divide-x">
                    <div className="flex min-h-14 min-w-0 flex-col justify-center px-3.5 py-2.5">
                        <dt className="text-[11.5px] leading-4 text-fg-muted">User</dt>
                        <dd className="font-mono text-[12.5px] leading-5 text-fg [overflow-wrap:anywhere]">
                            {user ?? unknown}
                        </dd>
                    </div>
                    <div className="flex min-h-14 min-w-0 items-center gap-3 px-3.5 py-2.5">
                        <div className="min-w-0 flex-1">
                            <dt className="text-[11.5px] leading-4 text-fg-muted">Password</dt>
                            <dd className="truncate text-[12.5px] leading-5 text-fg">
                                {canManage ? (
                                    <>
                                        <span aria-hidden="true" className="tracking-[0.15em] text-fg-2">
                                            ••••••••••
                                        </span>
                                        <span className="sr-only">Hidden</span>
                                    </>
                                ) : (
                                    'Owners and admins can see it'
                                )}
                            </dd>
                        </div>
                        {canManage && <ShowPassword siteId={site.id} tunnel={tunnel} waits={waits} />}
                    </div>
                </dl>
            </div>
            {foot}
        </Card>
    );
}

function End({ label, mark, name, place }: { label: string; mark: ReactNode; name: ReactNode; place?: ReactNode }) {
    return (
        <div className="flex min-w-0 items-center gap-3 rounded-lg border border-line-strong bg-subtle px-3.5 py-3 max-sm:flex-col max-sm:items-start max-sm:gap-2 max-sm:px-3">
            <span className="grid h-6 min-w-6 shrink-0 place-items-center">{mark}</span>
            <div className="w-full min-w-0">
                <dt className="text-[11.5px] leading-4 text-fg-muted">{label}</dt>
                <dd
                    title={typeof name === 'string' ? name : undefined}
                    className="text-[13px] leading-5 font-medium text-fg max-sm:line-clamp-2 max-sm:min-h-10 max-sm:[overflow-wrap:anywhere] sm:truncate"
                >
                    {name}
                </dd>
                {place && <dd className="truncate text-[11.5px] leading-4 text-fg-muted">on {place}</dd>}
            </div>
        </div>
    );
}

function FromYourComputer({
    siteId,
    kind,
    access,
    host,
    name,
    user,
    canManage,
}: {
    siteId: string;
    kind?: SiteDetail['database_kind'];
    access?: SshAccess;
    host?: Host;
    name?: string;
    user?: string;
    canManage: boolean;
}) {
    const tunnel = access?.database_tunnel;
    const near =
        (kind ?? 'postgresql') === 'postgresql'
            ? `postgres://${user}@127.0.0.1:5433`
            : `mysql://${user}@127.0.0.1:3307`;
    const roomy = useRoomy();
    const steps = (
        <>
            {access?.database_elsewhere ? (
                <div className="flex flex-wrap items-center gap-x-4 gap-y-3 p-4">
                    <p className="min-w-0 flex-[1_1_16rem] text-[12.5px] leading-[18px] text-fg-2">
                        Your app does not use the address of the database that Sokmo made, so there is no tunnel to it.
                    </p>
                    <Link className="tap-compact text-[12.5px] text-fg underline" href={`/sites/${siteId}/environment`}>
                        Check the address in Environment
                    </Link>
                </div>
            ) : !tunnel ? (
                <div className="flex flex-wrap items-center gap-x-4 gap-y-3 p-4">
                    <p className="min-w-0 flex-[1_1_16rem] text-[12.5px] leading-[18px] text-fg-2">
                        {access?.database_waits
                            ? 'The server does not have the latest change yet, so the tunnel is not ready. Sokmo tries again within five minutes.'
                            : 'The database is not open to the internet. You reach it over SSH, and for that you need a key on this site.'}
                    </p>
                    <Link
                        className="tap-compact text-[12.5px] text-fg underline"
                        href={`/sites/${siteId}/settings`}
                        onSuccess={() => {
                            document.getElementById('ssh-access-title')?.scrollIntoView({ block: 'center' });
                        }}
                    >
                        SSH access in Settings
                    </Link>
                </div>
            ) : (
                <ol className="divide-y divide-line-muted">
                    <Step number={1} title="Open the tunnel">
                        <p>
                            Run this in a terminal and leave it open.
                            {host &&
                                ` It goes through the app server to the database server ${
                                    host.network === 'private'
                                        ? 'over the private network.'
                                        : 'over an encrypted internet connection.'
                                }`}
                        </p>
                        <CommandLine label="Copy command" value={tunnel} />
                    </Step>
                    <Step
                        number={2}
                        title="Paste the connection"
                        action={canManage && <CopyConnection siteId={siteId} />}
                    >
                        {canManage ? (
                            <p>Host, port, database, user and password in one go. The password is not shown.</p>
                        ) : (
                            <>
                                <p>The password is in the site’s environment. Owners and admins can see it here.</p>
                                <CommandLine label="Copy address" value={name && user && `${near}/${name}`} />
                            </>
                        )}
                    </Step>
                </ol>
            )}
        </>
    );
    // Hardly anybody opens a tunnel on a phone.
    if (!roomy)
        return (
            <FoldedCard icon="terminal" title="Look inside from your computer" line="With a database app, over SSH">
                <div className="-mx-4 border-t border-line-muted">{steps}</div>
            </FoldedCard>
        );
    return (
        <Card as="section" aria-labelledby="from-computer-title">
            <CardHeader
                id="from-computer-title"
                title="Look inside from your computer"
                icon="terminal"
                description="With a database app such as TablePlus or DBeaver"
            />
            <div className="border-t border-line-muted">{steps}</div>
        </Card>
    );
}

function Step({
    number,
    title,
    action,
    children,
}: {
    number: number;
    title: string;
    action?: ReactNode;
    children: ReactNode;
}) {
    return (
        <li className="grid grid-cols-[24px_minmax(0,1fr)] gap-x-3 px-4 py-3.5">
            <span
                aria-hidden="true"
                className="nums grid size-6 place-items-center rounded-full bg-raised text-[12px] font-semibold text-fg"
            >
                {number}
            </span>
            <div className="flex min-w-0 flex-wrap items-center gap-x-4 gap-y-3">
                <div className="flex min-w-0 flex-[1_1_15rem] flex-col gap-1.5 text-[12.5px] leading-[18px] text-fg-muted">
                    <h3 className="text-[13px] leading-6 font-medium text-fg">{title}</h3>
                    {children}
                </div>
                {action}
            </div>
        </li>
    );
}

function CommandLine({ label, value }: { label: string; value?: string }) {
    return (
        <div className="flex items-center gap-3 rounded-lg border border-line bg-sunken py-1.5 pr-1.5 pl-3">
            <code className="min-w-0 flex-1 text-[12px] leading-[18px] text-fg [overflow-wrap:anywhere]">
                {value ? <CommandText value={value} /> : <Skeleton className="w-64" />}
            </code>
            <CopyButton size="sm" aria-label={label} value={value ?? ''} className={value ? undefined : 'invisible'} />
        </div>
    );
}

function LargestTables({ facts, loading }: { facts?: SiteDatabase['facts']; loading: boolean }) {
    const tables = facts?.largest ?? [];
    const most = Math.max(1, ...tables.map((table) => table.bytes));
    if (!loading && !facts) return null;
    return (
        <Card as="section" aria-labelledby="largest-title" className="xl:flex-1">
            <CardHeader
                id="largest-title"
                title="Largest tables"
                icon="database"
                description={
                    facts && facts.tables > tables.length
                        ? `${tables.length} of ${plural(facts.tables, 'table')}, with indexes`
                        : 'With indexes'
                }
            />
            {facts && tables.length === 0 ? (
                <p className="border-t border-line-muted p-4 pt-3 text-fg-muted" role="status">
                    No tables yet. Your app makes them when its migrations run.
                </p>
            ) : (
                <ol aria-labelledby="largest-title" className="border-t border-line-muted py-2">
                    {(loading ? Array.from({ length: 5 }, () => null) : tables).map((table, index) => (
                        <li
                            key={table?.name ?? index}
                            className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-5 gap-y-1.5 px-4 py-2 sm:grid-cols-[minmax(0,1fr)_minmax(0,1.3fr)_76px]"
                        >
                            <code title={table?.name} className="truncate text-[12.5px] leading-5 text-fg">
                                {table ? table.name.replace(/^public\./, '') : <Skeleton className="w-32" />}
                            </code>
                            <span
                                title={table ? exactBytes(table.bytes) : undefined}
                                className="nums text-right text-[12.5px] leading-5 whitespace-nowrap text-fg-2 sm:order-last"
                            >
                                {table ? formatBytes(table.bytes) : <Skeleton className="w-12" />}
                            </span>
                            <span
                                aria-hidden="true"
                                className="block h-2 overflow-hidden rounded-[3px] bg-raised max-sm:col-span-2"
                            >
                                <i
                                    className={cn(
                                        'block h-full min-w-[3px] rounded-[3px] bg-cell-ok',
                                        !table && 'hidden',
                                    )}
                                    style={{ width: `${((table?.bytes ?? 0) / most) * 100}%` }}
                                />
                            </span>
                        </li>
                    ))}
                </ol>
            )}
        </Card>
    );
}
