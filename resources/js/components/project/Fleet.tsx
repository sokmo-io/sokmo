import { tile } from '@/components/Tile';
import { Link } from '@inertiajs/react';
import { useState } from 'react';

import { Card } from '@/components/Card';
import { Icon } from '@/components/Icon';
import { MeterBar } from '@/components/Meters';
import { usePermissions } from '@/hooks/usePermissions';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { areDown } from '@/lib/databasePrograms';
import { formatNumber, plural } from '@/lib/format';
import { percentOf, type MapApp, type MapGroup } from '@/lib/projectMap';
import { lookFor, serverStatus } from '@/lib/status';
import type { ProjectLink, ProjectServer, Use } from '@/types/pages';

import { ConnectRow, TestAgain } from './Connect';
import { LastRow, ProgramRows, ruled } from './Rows';
import { CutName, Dot, Level, ServerFacts, ServerHead, serverTone, useWords } from './ServerParts';
import { linkWords, networkWords, Wire } from './Wire';

const ROWS = 8;
const ROWS_ON_PHONE = 3;

const columns =
    'grid grid-cols-[8px_minmax(0,1fr)_auto] items-center gap-x-2.5 px-4 @min-[640px]/page:grid-cols-[8px_minmax(0,1fr)_88px_88px] @min-[1100px]/page:grid-cols-[8px_minmax(0,1fr)_104px_104px] @min-[1100px]/page:gap-x-3';

function Reading({ what, use, className }: { what: 'Memory' | 'Storage'; use: Use | null; className?: string }) {
    return (
        <span
            className={cn(
                'grid gap-[5px] text-[12px] leading-[14px] whitespace-nowrap text-fg-2 tabular-nums @max-[640px]/page:gap-0 @max-[640px]/page:text-right @max-[640px]/page:leading-[17px]',
                className,
            )}
        >
            <span>
                <span className="text-fg-muted @min-[640px]/page:sr-only">{what} </span>
                {useWords(use, what)}
            </span>
            <MeterBar
                lively
                label={what}
                percent={percentOf(use)}
                className="h-[5px] rounded-[3px] @max-[640px]/page:hidden"
            />
        </span>
    );
}

/** What a row says under the name of its server. */
function rowFacts(server: ProjectServer, note?: string): string {
    if (server.status === 'unknown') return serverStatus.unknown.label;
    const state = server.unreachable_since
        ? 'Does not answer'
        : server.stopped.length > 0
          ? areDown(server.stopped)
          : server.status !== 'ready'
            ? lookFor(serverStatus, server.status).label
            : undefined;
    const alerts = server.open_alerts.length > 0 && !state ? 'Open alert' : undefined;
    return [state ?? alerts, plural(server.sites, 'site'), note, server.project && `from ${server.project}`]
        .filter(Boolean)
        .join(' · ');
}

/** The ones that need a look come first. */
const weight = ({ server }: { server: ProjectServer }) => ({ bad: 0, warn: 1 })[serverTone(server) as string] ?? 2;

/** Servers with their sites and how full they are, the ones that need a look first. */
function ServerTable({ rows, what }: { rows: Array<{ server: ProjectServer; note?: string }>; what: string }) {
    const [all, setAll] = useState(false);
    const most = useRoomy() ? ROWS : ROWS_ON_PHONE;
    const sorted = rows.toSorted((a, b) => weight(a) - weight(b) || b.server.sites - a.server.sites);
    const cut = !all && rows.length > most + 1;
    return (
        <>
            <div
                aria-hidden="true"
                className={cn(
                    columns,
                    'h-[26px] border-t border-line text-[11.5px] text-fg-muted @max-[640px]/page:hidden',
                )}
            >
                <span className="col-start-3">Memory</span>
                <span>Storage</span>
            </div>
            <ul>
                {(cut ? sorted.slice(0, most) : sorted).map(({ server, note }) => (
                    <li
                        key={server.id}
                        className={cn(
                            ruled,
                            columns,
                            'h-[54px] text-[12.5px] transition-colors duration-100 hover:bg-hover @min-[640px]/page:h-[46px]',
                        )}
                    >
                        <Dot tone={serverTone(server)} className="@max-[640px]/page:row-span-2" />
                        <span className="grid min-w-0 grid-cols-[minmax(0,1fr)] @max-[640px]/page:row-span-2">
                            <Link
                                href={`/servers/${server.id}`}
                                prefetch
                                title={server.name}
                                className="stretch-link block font-mono text-[12.5px] leading-[18px] font-medium text-fg"
                            >
                                <CutName name={server.name} />
                            </Link>
                            <span
                                title={rowFacts(server, note)}
                                className="truncate text-[12px] leading-4 text-fg-muted"
                            >
                                {rowFacts(server, note)}
                            </span>
                        </span>
                        <Reading what="Memory" use={server.memory} className="@max-[640px]/page:self-end" />
                        <Reading
                            what="Storage"
                            use={server.storage}
                            className="@max-[640px]/page:col-start-3 @max-[640px]/page:self-start"
                        />
                    </li>
                ))}
                {cut && (
                    <LastRow>
                        <button
                            type="button"
                            onClick={() => setAll(true)}
                            className="tap-compact stretch-link text-accent-fg hover:underline"
                        >
                            Show all {formatNumber(rows.length)} {what}
                        </button>
                    </LastRow>
                )}
            </ul>
        </>
    );
}

function TableHead({ title, sites }: { title: string; sites: number }) {
    return (
        <div className="flex h-16 items-center gap-3 rounded-t-inner px-4">
            <span aria-hidden="true" className={cn(tile.md, 'border border-line-strong bg-raised text-accent-fg')}>
                <Icon name="server" size={18} />
            </span>
            <div className="grid gap-0.5">
                <h2 className="text-answer text-fg">{title}</h2>
                <p className="text-[12px] leading-4 text-fg-muted">{plural(sites, 'site')}</p>
            </div>
        </div>
    );
}

const sum = (servers: ProjectServer[]) => servers.reduce((total, { sites }) => total + sites, 0);

function noteOf({ link, elsewhere }: MapApp, common: string): string | undefined {
    const network = networkWords(link).text;
    return [network !== common && network, ...elsewhere.map(({ name, sites }) => `${formatNumber(sites)} on ${name}`)]
        .filter(Boolean)
        .join(' · ');
}

/** One line for all app servers of a database server: the worst of theirs. */
function together(apps: MapApp[]): ProjectLink {
    const order = ['broken', 'unknown', 'waiting', 'works'];
    const used = apps.filter(({ link }) => link.sites > 0);
    const from = used.length > 0 ? used : apps;
    const works = from.filter(({ link }) => link.state === 'works').length;
    const worst = from.toSorted((a, b) => order.indexOf(a.link.state) - order.indexOf(b.link.state))[0].link;
    const add = (of: 'sites' | 'up' | 'down') => from.reduce((total, { link }) => total + link[of], 0);
    const linked = from.filter(({ link }) => link.network);
    const open = linked.filter(({ link }) => link.network === 'public').length;
    return {
        ...worst,
        // One app server that is down does not cut the line of the others; its own row says it.
        state: worst.state !== 'broken' && works > 0 ? 'works' : worst.state,
        network: linked.length > 0 ? (open * 2 > linked.length ? 'public' : 'private') : null,
        sites: add('sites'),
        up: add('up'),
        down: add('down'),
    };
}

/** Many app servers with one database server: a table on the left, one line, and what it keeps on the right. */
export function FleetGroup({ group: { keeper, apps } }: { group: MapGroup }) {
    const link = together(apps);
    const answers = (apps.find(({ server }) => !server.unreachable_since) ?? apps[0]).server;
    const { text } = networkWords(link);
    const what = `${plural(apps.length, 'app server')}`;
    const { manage } = usePermissions();
    const named = apps.length > 1;
    return (
        <div className="grid @min-[640px]/page:grid-cols-[minmax(0,1fr)_118px_226px] @min-[1100px]/page:grid-cols-[minmax(0,1fr)_118px_266px]">
            <Card as="section" aria-label={`${what} with ${keeper.name}`}>
                <TableHead title={what} sites={sum(apps.map(({ server }) => server))} />
                <ServerTable
                    rows={apps.map((app) => ({ server: app.server, note: noteOf(app, text) }))}
                    what="app servers"
                />
                {manage && (
                    <ul>
                        {apps.map((app) =>
                            app.link.can_connect ? (
                                <ConnectRow key={app.server.id} app={app.server} keeper={keeper} named={named} />
                            ) : (
                                <TestAgain key={app.server.id} app={app} named={named} />
                            ),
                        )}
                    </ul>
                )}
            </Card>
            <Wire link={link} facts={linkWords(link, 'these servers', answers, keeper)} />
            <Card as="section" aria-label={keeper.name} className={cn(link.state === 'broken' && 'border-danger-line')}>
                <ServerHead
                    server={keeper}
                    facts={<ServerFacts server={keeper} placeClass="@min-[640px]/page:@max-[1100px]/page:hidden" />}
                />
                <div className="grid gap-3 px-4 pb-4">
                    <Level what="Memory" use={keeper.memory} />
                    <Level what="Storage" use={keeper.storage} faded={!!keeper.unreachable_since} />
                </div>
                <ul className={cn(keeper.unreachable_since && 'opacity-55')}>
                    <ProgramRows server={keeper} />
                </ul>
            </Card>
        </div>
    );
}

/** The servers of a large project that have no line. */
export function FleetRest({ servers, others }: { servers: ProjectServer[]; others: boolean }) {
    return (
        <Card as="section" aria-label={others ? 'Other servers' : 'Servers'}>
            <TableHead
                title={others ? plural(servers.length, 'other server') : plural(servers.length, 'server')}
                sites={sum(servers)}
            />
            <ServerTable
                rows={servers.map((server) => ({
                    server,
                    note: server.role === 'database' ? 'Database server' : undefined,
                }))}
                what="servers"
            />
        </Card>
    );
}
