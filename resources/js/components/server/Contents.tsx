import { Link } from '@inertiajs/react';
import { Fragment, useState, type ReactNode } from 'react';

import { Card, CardHeader } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { Icon } from '@/components/Icon';
import { PlaceName } from '@/components/icons/Flag';
import {
    BrandMark,
    PartMark,
    partName,
    ProviderMark,
    providerName,
    RuntimeMark,
    runtimeName,
    runtimeTint,
} from '@/components/icons/Chips';
import { ChevronRight } from '@/components/icons';
import { Logo } from '@/components/Logo';
import { Time } from '@/components/Time';
import { networkLabel } from '@/components/Topology';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { programNames } from '@/lib/databasePrograms';
import { placeOf } from '@/lib/places';
import { formatBytes, formatDuration, formatNumber, formatServerSize, plural } from '@/lib/format';
import { hasTab, tabHref } from '@/lib/serverParts';
import { siteTabHref } from '@/lib/siteParts';
import type { IconName } from '@/lib/status';
import type { ServerContents, ServerShowPageProps } from '@/types/pages';

const NAMED = 2;
const runtimes = ['php', 'rust', 'go'] as const;
const link = 'tap-compact [overflow-wrap:anywhere] hover:underline';

const Line = ({ name }: { name: IconName }) => <Icon name={name} size={16} className="shrink-0 text-fg-subtle" />;

/** One thing it carries: its mark and name, and on the right how many, with a word more under it. */
function Fact({
    mark,
    name,
    more,
    children,
}: {
    mark: ReactNode;
    name: string;
    more?: ReactNode;
    children: ReactNode;
}) {
    return (
        // The rows share the height of the cards beside them, so this one never ends in an empty half.
        <div className="flex flex-auto items-center gap-2.5 border-t border-line-muted py-1.5 text-[12.5px] leading-[18px]">
            <span className="grid size-4 shrink-0 place-items-center">{mark}</span>
            <dt className="shrink-0 text-fg-muted">{name}</dt>
            <dd className="nums ml-auto min-w-0 text-right font-medium text-fg [overflow-wrap:anywhere]">
                {children}
                {more && <span className="block text-[12px] font-normal text-fg-muted">{more}</span>}
            </dd>
        </div>
    );
}

/** How much of the whole it is, as a bar. The number stands beside it. */
function Share({ count, of, className }: { count: number; of: number; className: string }) {
    return (
        <span aria-hidden="true" className="h-2 min-w-0 flex-1 overflow-hidden rounded-[3px] bg-line-muted">
            <i
                className={cn('block h-full min-w-1 rounded-[3px] bg-current', className)}
                style={{ width: `${(Math.min(count, of) / of) * 100}%` }}
            />
        </span>
    );
}

/** The other servers by name, as far as there is room. */
function Others({ servers, databases = false }: { servers: Array<{ id: string; name: string }>; databases?: boolean }) {
    return (
        <>
            {servers.slice(0, NAMED).map(({ id, name }, i) => (
                <Fragment key={id}>
                    {i > 0 && ', '}
                    <Link href={tabHref(id, databases ? 'databases' : 'overview')} className={link}>
                        {name}
                    </Link>
                </Fragment>
            ))}
            {servers.length > NAMED && ` and ${formatNumber(servers.length - NAMED)} more`}
        </>
    );
}

/** What this server carries, and under it what the machine is: from the top of the page to the end of the charts. */
export function AboutServer({ page, tall }: { page: ServerShowPageProps; tall: boolean }) {
    const { server, sites, contents } = page;
    const carries = contents && (sites.length > 0 || (server.role !== 'app' && contents.databases > 0));
    return (
        <Card as="section" aria-labelledby="contents-title" className={cn('flex flex-col', !tall && 'self-start')}>
            <CardHeader id="contents-title" icon="server" title="This server" />
            <div
                className={cn(
                    'grid flex-1 grid-cols-1 gap-x-8 px-4 pb-2 xl:flex xl:flex-col',
                    carries && 'sm:grid-cols-2',
                )}
            >
                {carries && <Contents page={page} contents={contents} />}
                <Machine page={page} under={Boolean(carries)} />
            </div>
        </Card>
    );
}

function Contents({ page, contents }: { page: ServerShowPageProps; contents: ServerContents }) {
    const { server, sites } = page;
    const keeps = server.role === 'database';
    const {
        databases,
        others,
        backed_up: backedUp,
        workers,
        workers_failed: stopped,
        worker_failed_site: onlySite,
    } = contents;
    const counts = runtimes
        .map((runtime) => ({ runtime, count: sites.filter((site) => site.runtime === runtime).length }))
        .filter(({ count }) => count > 0);
    const kinds = contents.database_kinds ?? ['postgresql'];
    const lastBackup = contents.last_backup_at && (
        <Time at={contents.last_backup_at} prefix={keeps ? '' : 'last one '} />
    );
    return (
        <div className="flex flex-col xl:contents">
            {keeps ? (
                <div className="xl:mb-3">
                    <p className="display nums text-[20px] leading-7 text-fg">
                        <Link href={tabHref(server.id, 'databases')} className="tap-compact hover:underline">
                            {plural(databases, 'database')}
                        </Link>
                    </p>
                    <p className="mt-2 flex">
                        <Share of={databases} count={backedUp} className="text-accent-fg/65" />
                    </p>
                    <p className="nums mt-2 text-[12.5px] leading-[18px] text-fg-muted">
                        {backedUp === 0
                            ? 'None is backed up yet'
                            : backedUp >= databases
                              ? 'All are backed up'
                              : `${formatNumber(backedUp)} backed up, ${formatNumber(databases - backedUp)} not yet`}
                    </p>
                </div>
            ) : (
                <div className="xl:mb-3">
                    <p className="display nums text-[20px] leading-7 text-fg">
                        <Link href={tabHref(server.id, 'sites')} className="tap-compact hover:underline">
                            {plural(sites.length, 'site')}
                        </Link>
                    </p>
                    <ul className="mt-1.5 flex flex-col gap-y-1 text-[12.5px] leading-6 text-fg-muted">
                        {counts.map(({ runtime, count }) => (
                            <li key={runtime} className="flex items-center gap-2.5">
                                <RuntimeMark runtime={runtime} />
                                <span className="w-8 shrink-0">{runtimeName(runtime)}</span>
                                <Share of={sites.length} count={count} className={runtimeTint(runtime)} />
                                <span className="nums w-8 shrink-0 text-right font-medium text-fg">
                                    {formatNumber(count)}
                                </span>
                            </li>
                        ))}
                    </ul>
                </div>
            )}
            <dl className="mt-3 flex flex-1 flex-col xl:contents">
                {keeps && others.length > 0 && (
                    <Fact mark={<Line name="server" />} name="Used by" more={networkLabel(page.databases ?? [])}>
                        <Others servers={others} />
                    </Fact>
                )}
                {!keeps && databases > 0 && (
                    <Fact
                        mark={kinds.length === 1 ? <PartMark part={kinds[0]} /> : <Line name="database" />}
                        name="Databases"
                        more={
                            others.length > 0 ? (
                                <>
                                    on <Others servers={others} databases />
                                </>
                            ) : (
                                programNames(server.programs).join(' · ')
                            )
                        }
                    >
                        {hasTab('databases', page.lists) ? (
                            <Link href={tabHref(server.id, 'databases')} className={link}>
                                {formatNumber(databases)}
                            </Link>
                        ) : (
                            formatNumber(databases)
                        )}
                    </Fact>
                )}
                {databases > 0 && (
                    <Fact
                        mark={<Line name="backup" />}
                        name={keeps ? 'Last backup' : 'Backed up'}
                        more={!keeps && (lastBackup || (backedUp > 0 && 'the first one is still to come'))}
                    >
                        <Link
                            href={tabHref(server.id, 'backups')}
                            className={cn(link, backedUp === 0 && 'text-attention-fg')}
                        >
                            {backedUp === 0
                                ? 'Not yet'
                                : keeps
                                  ? lastBackup || 'Still to come'
                                  : backedUp >= databases
                                    ? 'All'
                                    : `${formatNumber(backedUp)} of ${formatNumber(databases)}`}
                        </Link>
                    </Fact>
                )}
                {/* The workers of its sites run on their own servers. */}
                {!keeps && workers > 0 && (
                    <Fact
                        mark={<Line name="worker" />}
                        name="Queue workers"
                        more={
                            stopped > 0 ? (
                                <Link
                                    href={
                                        onlySite
                                            ? siteTabHref(onlySite, 'queue')
                                            : `${tabHref(server.id, 'sites')}?status=worker-stopped`
                                    }
                                    className="tap-compact text-danger-fg hover:underline"
                                >
                                    stopped on {plural(stopped, 'site')}
                                </Link>
                            ) : (
                                'all running'
                            )
                        }
                    >
                        {formatNumber(workers)}
                    </Fact>
                )}
            </dl>
        </div>
    );
}

const placeOfPanel = (server: ServerShowPageProps['server']) => (server.runs_panel ? 'Runs here' : null);

/** What the machine is made of: it hardly ever changes, so it comes last. */
function Machine({ page, under }: { page: ServerShowPageProps; under: boolean }) {
    const { server, contents } = page;
    const roomy = useRoomy();
    const [open, setOpen] = useState(false);
    const uptime = server.unreachable_since ? null : page.metrics?.latest.uptime_seconds;
    // "16 GB · 8 vCPU · 160 GB": memory, cores and disk.
    const parts = formatServerSize(server.size_label).split(' · ').filter(Boolean);
    const known = (unit: RegExp) => parts.filter((part) => unit.test(part));
    const [memory, storage] = known(/(MB|GB|TB)$/);
    const place = placeOf(server.provider, server.region);
    const latest = page.metrics?.latest;
    const cores = latest?.cpus ?? Number.parseInt(known(/vCPU$/)[0] ?? '', 10);
    const disk = latest?.root_total_bytes;
    const specs = [cores > 0 && plural(cores, 'core'), memory && `${memory} RAM`].filter(Boolean).join(' · ');
    const room = typeof disk === 'number' ? formatBytes(disk) : storage;
    const facts: Array<{ mark: ReactNode; name: string; value: ReactNode; more?: ReactNode }> = [
        { mark: <BrandMark name="ubuntu" />, name: 'Ubuntu', value: server.os_version },
        {
            mark: server.web_server && <BrandMark name={server.web_server} />,
            name: 'Web server',
            value: server.web_server && partName(server.web_server),
        },
        // Said beside its databases, once it has some.
        ...(contents?.databases && !contents.others.length
            ? []
            : (server.programs ?? [])
                  .filter(({ state }) => state === 'ready')
                  .map(({ kind, version }) => ({
                      mark: <PartMark part={kind} />,
                      name: partName(kind),
                      value: version,
                  }))),
        { mark: <Logo wordmark={false} size={15} />, name: 'Sokmo panel', value: placeOfPanel(server) },
        { mark: <Logo wordmark={false} size={15} />, name: 'Sokmo agent', value: server.agent_version },
        { mark: <Line name="cpu" />, name: 'Specs', value: specs, more: room && `${room} disk` },
        {
            mark: <ProviderMark provider={server.provider} size={16} />,
            name: (place && providerName(server.provider)) || 'Provider',
            value: place ? <PlaceName place={place} /> : providerName(server.provider),
        },
        {
            mark: <Line name="price" />,
            name: 'Price',
            value: contents?.price_monthly && `$${Number(contents.price_monthly)} a month`,
        },
        {
            mark: <Line name="clock" />,
            name: 'Uptime',
            value: typeof uptime === 'number' && formatDuration(uptime * 1000),
        },
    ];
    const list = (
        <dl
            aria-label="The machine"
            className={cn(
                'flex flex-col xl:contents',
                under && roomy ? 'sm:max-xl:*:first:border-t-0' : '*:first:border-t-0',
            )}
        >
            {facts
                .filter(({ value }) => value)
                .map(({ mark, name, value, more }) => (
                    <Fact key={name} mark={mark} name={name} more={more}>
                        {value}
                    </Fact>
                ))}
        </dl>
    );
    if (roomy) return list;
    return (
        <>
            <button
                type="button"
                aria-haspopup="dialog"
                onClick={() => setOpen(true)}
                className={cn(
                    'focus-inset -mx-4 -mb-2 flex min-h-11 items-center gap-2.5 rounded-b-lg px-4 py-2 text-left text-[12.5px] leading-[18px] active:bg-hover',
                    under && 'border-t border-line-muted',
                )}
            >
                <span className="grid size-4 shrink-0 place-items-center">
                    <Line name="server" />
                </span>
                <span className="shrink-0 text-fg-muted">Machine</span>
                <span className="nums ml-auto min-w-0 truncate font-medium text-fg">
                    {specs || (server.os_version && `Ubuntu ${server.os_version}`)}
                </span>
                <ChevronRight size={14} aria-hidden="true" className="-mr-1 shrink-0 text-fg-subtle" />
            </button>
            <Dialog open={open} onClose={() => setOpen(false)} title="The machine">
                {list}
            </Dialog>
        </>
    );
}
