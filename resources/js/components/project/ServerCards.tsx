import { Link } from '@inertiajs/react';

import { Card } from '@/components/Card';
import { usePermissions } from '@/hooks/usePermissions';
import { cn } from '@/lib/cn';
import { formatNumber, plural, pluralWord } from '@/lib/format';
import { sitesOn, type MapApp, type MapGroup } from '@/lib/projectMap';
import type { ProjectServer, ProjectSite } from '@/types/pages';

import { ConnectRow, ConnectThem, TestAgain } from './Connect';
import {
    DatabaseName,
    DatabaseRow,
    DatabaseSize,
    LastRow,
    LOW_ROW,
    MoreSites,
    ProgramMark,
    ProgramRows,
    ROW,
    ruled,
    SiteName,
    SiteRow,
    SiteState,
} from './Rows';
import { CutName, Level, Levels, ServerFacts, ServerHead, serverTone } from './ServerParts';
import { Branch, linkWords, Wire, WireLabel } from './Wire';

interface PartProps {
    project: string;
    sites: ProjectSite[];
}

function NoSites({ server, project }: { server: ProjectServer; project: string }) {
    const { manage } = usePermissions();
    if (server.sites > 0 || server.role === 'database') return null;
    return (
        <LastRow>
            <span className="flex-1">No sites yet</span>
            {manage && server.status === 'ready' && server.new_sites !== false && (
                <Link
                    href={`/sites/create?project=${project}&server=${server.id}`}
                    className="tap-compact text-accent-fg hover:underline"
                >
                    Create a site
                </Link>
            )}
        </LastRow>
    );
}

/** Sites whose data is somewhere else than on the server beside them. */
function Elsewhere({ app, keeper }: { app: MapApp; keeper: ProjectServer }) {
    const here = app.server.databases.reduce((sum, { count }) => sum + count, 0);
    const uses = (sites: number) => `${plural(sites, 'site')} ${pluralWord(sites, 'uses', 'use')}`;
    const notes = app.elsewhere.map(({ name, sites }) => `${uses(sites)} ${name}`);
    if (here > 0) notes.push(`${plural(here, 'site')} ${pluralWord(here, 'keeps its data', 'keep their data')} here`);
    if (notes.length === 0) return null;
    return (
        <LastRow>
            <span className="[overflow-wrap:anywhere]">
                {notes.join('. ')}, not {keeper.name}.
            </span>
        </LastRow>
    );
}

/** The databases of these rows, and how many more the server keeps for the same sites. */
function Databases({
    app,
    keeper,
    sites,
    low,
}: {
    app: MapApp;
    keeper: ProjectServer;
    sites: ProjectSite[];
    low?: boolean;
}) {
    const rest = app.link.sites - sites.length;
    return (
        <ul className={cn(keeper.unreachable_since && 'opacity-55')}>
            {sites.map((site) => (
                <DatabaseRow key={site.id} site={site} keeper={keeper} low={low} />
            ))}
            {rest > 0 && sites.length > 0 && (
                <LastRow>
                    {formatNumber(rest)} more {pluralWord(rest, 'database')}
                </LastRow>
            )}
            {app.link.sites === 0 && <LastRow>No databases yet</LastRow>}
        </ul>
    );
}

const usersOf = (sites: ProjectSite[], keeper: ProjectServer) =>
    sites.filter(({ database }) => database?.server_id === keeper.id);

// The border, the head and the levels stand above the first row.
const ROWS_FROM = 1 + 64 + 46;
const LOW_ROWS_FROM = 1 + 68;
const middles = (count: number, from: number, height: number) =>
    Array.from({ length: count }, (_, index) => from + index * height + height / 2 - 1);

/** One app server and its database server: each site stands beside its database. */
export function Pair({ group, project, sites }: PartProps & { group: MapGroup }) {
    const { keeper } = group;
    const [app] = group.apps;
    const { manage } = usePermissions();
    const own = sitesOn(sites, app.server.id, keeper.id);
    const users = usersOf(own, keeper);
    return (
        <div className="grid @min-[640px]/page:grid-cols-[minmax(0,1fr)_116px_minmax(0,1fr)] @min-[1100px]/page:grid-cols-[minmax(0,1fr)_126px_minmax(0,1fr)]">
            <Card as="section" aria-label={app.server.name}>
                <ServerHead server={app.server} />
                <Levels server={app.server} className="h-[46px]" />
                <ul>
                    {own.map((site) => (
                        <SiteRow key={site.id} site={site} />
                    ))}
                    <NoSites server={app.server} project={project} />
                    <MoreSites server={app.server} project={project} shown={own.length} />
                    <Elsewhere app={app} keeper={keeper} />
                    {manage && <TestAgain app={app} />}
                </ul>
            </Card>
            {manage && app.link.can_connect ? (
                <ConnectThem app={app.server} keeper={keeper} />
            ) : (
                <Wire
                    link={app.link}
                    facts={linkWords(app.link, app.server.name, app.server, keeper)}
                    rows={middles(users.length, ROWS_FROM, ROW)}
                />
            )}
            <Card
                as="section"
                aria-label={keeper.name}
                className={cn(app.link.state === 'broken' && 'border-danger-line')}
            >
                <ServerHead server={keeper} />
                <Levels server={keeper} className="h-[46px]" />
                <Databases app={app} keeper={keeper} sites={users} />
            </Card>
        </div>
    );
}

function SmallLevels({ server }: { server: ProjectServer }) {
    return (
        <div className="grid w-[118px] shrink-0 gap-1 @max-[340px]/page:w-full">
            <Level what="Memory" use={server.memory} size="small" />
            <Level what="Storage" use={server.storage} size="small" faded={!!server.unreachable_since} />
        </div>
    );
}

/** The levels go under the name on the smallest phones. The icon stays where the line meets it. */
const lowHead =
    '@max-[340px]/page:h-auto @max-[340px]/page:flex-wrap @max-[340px]/page:gap-y-2.5 @max-[340px]/page:pt-[15px] @max-[340px]/page:pb-3';

/** A few app servers with one database server, which has a part for each of them. */
export function Several({ group, project, sites }: PartProps & { group: MapGroup }) {
    const { keeper, apps } = group;
    const { manage } = usePermissions();
    const broken = apps.some(({ link }) => link.state === 'broken');
    return (
        <div
            className="grid gap-y-3 @min-[640px]/page:grid-cols-[minmax(0,1fr)_124px_minmax(0,1fr)] @min-[640px]/page:gap-y-3.5"
            style={{ ['--n' as string]: apps.length }}
        >
            {apps.map((app, index) => {
                const own = sitesOn(sites, app.server.id, keeper.id);
                const place = { ['--r' as string]: index + 1 };
                return (
                    <Card
                        as="section"
                        key={app.server.id}
                        aria-label={app.server.name}
                        className="relative [grid-row:var(--r)] @max-[640px]/page:ml-7 @min-[640px]/page:[grid-column:1]"
                        style={place}
                    >
                        <Branch link={app.link} first={index === 0} last={index === apps.length - 1} />
                        <ServerHead
                            server={app.server}
                            low
                            className={lowHead}
                            facts={
                                <>
                                    {!app.server.unreachable_since && app.server.status === 'ready' && (
                                        <WireLabel
                                            link={app.link}
                                            className="min-w-0 text-fg-muted @min-[640px]/page:hidden"
                                        />
                                    )}
                                    <span
                                        className={cn(
                                            'flex min-w-0 items-center gap-1.5',
                                            !app.server.unreachable_since &&
                                                app.server.status === 'ready' &&
                                                '@max-[640px]/page:hidden',
                                        )}
                                    >
                                        <ServerFacts server={app.server} brief />
                                    </span>
                                </>
                            }
                        >
                            <SmallLevels server={app.server} />
                        </ServerHead>
                        <ul>
                            {own.map((site) => (
                                <SiteRow key={site.id} site={site} low />
                            ))}
                            <NoSites server={app.server} project={project} />
                            <MoreSites server={app.server} project={project} shown={own.length} />
                            <Elsewhere app={app} keeper={keeper} />
                            {manage && app.link.can_connect && <ConnectRow app={app.server} keeper={keeper} />}
                            {manage && <TestAgain app={app} />}
                        </ul>
                    </Card>
                );
            })}
            {apps.map((app, index) => (
                <div
                    key={app.server.id}
                    className="hidden [grid-row:var(--r)] @min-[640px]/page:grid @min-[640px]/page:[grid-column:2]"
                    style={{ ['--r' as string]: index + 1 }}
                >
                    <Wire
                        link={app.link}
                        facts={linkWords(app.link, app.server.name, app.server, keeper)}
                        low
                        tree
                        rows={middles(
                            usersOf(sitesOn(sites, app.server.id, keeper.id), keeper).length,
                            LOW_ROWS_FROM,
                            LOW_ROW,
                        )}
                    />
                </div>
            ))}
            <Card
                as="section"
                aria-label={keeper.name}
                className={cn(
                    '@max-[640px]/page:mt-3 @max-[640px]/page:[grid-row:calc(var(--n)+1)]',
                    '@min-[640px]/page:grid @min-[640px]/page:grid-rows-subgrid @min-[640px]/page:[grid-column:3] @min-[640px]/page:[grid-row:1/span_var(--n)]',
                    broken && 'border-danger-line',
                )}
            >
                {apps.map((app, index) => {
                    const users = usersOf(sitesOn(sites, app.server.id, keeper.id), keeper);
                    return (
                        <div key={app.server.id} className={cn('min-w-0', index > 0 && 'border-t border-line')}>
                            {index === 0 && (
                                <ServerHead server={keeper} low className={lowHead}>
                                    <SmallLevels server={keeper} />
                                </ServerHead>
                            )}
                            <p
                                className={cn(
                                    'flex min-w-0 items-center gap-1 px-4 text-[12px] whitespace-nowrap text-fg-muted @max-[640px]/page:h-[38px] @max-[640px]/page:pt-1.5 @min-[640px]/page:h-[68px]',
                                    index === 0 && '@min-[640px]/page:hidden',
                                )}
                            >
                                For
                                <span
                                    title={app.server.name}
                                    className="min-w-0 font-mono text-[12.5px] font-medium text-fg-2"
                                >
                                    <CutName name={app.server.name} />
                                </span>
                            </p>
                            <Databases app={app} keeper={keeper} sites={users} low />
                        </div>
                    );
                })}
            </Card>
        </div>
    );
}

/** A server without a line. Each site and its database share a row. */
export function Solo({
    server,
    project,
    sites,
    servers,
}: PartProps & { server: ProjectServer; servers: ProjectServer[] }) {
    const own = sitesOn(sites, server.id, server.id);
    const nameOf = (id: string) => servers.find((other) => other.id === id);
    return (
        <Card
            as="section"
            aria-label={server.name}
            className={cn(serverTone(server) === 'bad' && 'border-danger-line')}
        >
            <ServerHead
                server={server}
                className="@max-[640px]/page:h-auto @max-[640px]/page:flex-wrap @max-[640px]/page:py-3.5"
            >
                <Levels
                    server={server}
                    className="w-[330px] gap-6 p-0! @max-[640px]/page:w-full @max-[640px]/page:gap-4 @min-[1100px]/page:w-[400px]"
                />
            </ServerHead>
            <ul className="grid grid-cols-[minmax(0,1fr)_auto] gap-x-3 @min-[640px]/page:grid-cols-[minmax(0,1fr)_minmax(0,1fr)_auto] @min-[640px]/page:gap-x-8 *:col-span-full">
                {own.map((site) => (
                    <li
                        key={site.id}
                        className={cn(
                            ruled,
                            'grid grid-cols-subgrid items-center gap-y-2 px-4 text-[13px] leading-[18px] transition-colors duration-100 hover:bg-hover @max-[640px]/page:py-[11px] @min-[640px]/page:h-[52px]',
                        )}
                    >
                        <div className="flex min-w-0 items-center gap-3">
                            <SiteName site={site} />
                        </div>
                        <div className="flex min-w-0 items-center gap-3 @max-[640px]/page:col-span-full @max-[640px]/page:row-start-2 @max-[640px]/page:gap-2 @max-[640px]/page:pl-8 @max-[640px]/page:empty:hidden">
                            {site.database && (
                                <>
                                    <ProgramMark
                                        kind={site.database.kind}
                                        className="@max-[640px]/page:w-[22px] @max-[640px]/page:[&_svg]:size-[22px]"
                                    />
                                    <DatabaseName
                                        site={site}
                                        database={site.database}
                                        keeper={nameOf(site.database.server_id)}
                                        narrow
                                    />
                                    {site.database.server_id !== server.id && (
                                        <span className="min-w-0 truncate text-[12px] text-fg-muted">
                                            on {nameOf(site.database.server_id)?.name ?? 'another server'}
                                        </span>
                                    )}
                                    <DatabaseSize database={site.database} />
                                </>
                            )}
                        </div>
                        <div className="justify-self-end @max-[640px]/page:col-start-2 @max-[640px]/page:row-start-1">
                            <SiteState site={site} />
                        </div>
                    </li>
                ))}
                {server.role === 'database' && <ProgramRows server={server} />}
                <NoSites server={server} project={project} />
                <MoreSites server={server} project={project} shown={own.length} />
            </ul>
        </Card>
    );
}
