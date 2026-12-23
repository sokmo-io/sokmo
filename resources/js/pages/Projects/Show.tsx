import { Link, usePage } from '@inertiajs/react';
import { useState, type ReactNode } from 'react';

import { AddSites } from '@/components/AddSites';
import { backedUpWords } from '@/components/Backups';
import { StatusPill } from '@/components/Badge';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { PageHeader } from '@/components/PageHeader';
import { DeleteProject, ProjectDialog } from '@/components/ProjectDialogs';
import { RoleChip } from '@/components/ServerRole';
import { SiteKind, SiteMark } from '@/components/SiteMark';
import { Time } from '@/components/Time';
import { useLivePoll } from '@/hooks/useLivePoll';
import { usePermissions } from '@/hooks/usePermissions';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { formatNumber, plural } from '@/lib/format';
import { deploymentStatus, lookFor, serverStatus, siteStatus, type Tone } from '@/lib/status';
import type { ProjectServer, ProjectShowPageProps } from '@/types/pages';

const liveProps = [
    'project',
    'counts',
    'servers',
    'sites',
    'deployments',
    'status_page',
    'backups',
    'site_problems',
    'site_problems_total',
    'fleet',
];

interface Problem {
    key: string;
    tone: 'bad' | 'warn';
    href: string;
    title: string;
    detail: ReactNode;
}

/** Servers first, because one of them can explain many sites. */
function problemsOf({ servers, site_problems }: ProjectShowPageProps): Problem[] {
    const problems: Problem[] = [];
    for (const server of servers) {
        const common = { key: server.id, href: `/servers/${server.id}` };
        const affected = server.sites > 0 && `${plural(server.sites, 'site')} here`;
        if (server.unreachable_since) {
            problems.push({
                ...common,
                tone: 'bad',
                title: `${server.name} does not answer`,
                detail: (
                    <>
                        {affected && `${affected} · `}
                        <Time at={server.unreachable_since} prefix="since " />
                    </>
                ),
            });
        } else if (server.status === 'failed') {
            problems.push({ ...common, tone: 'bad', title: `Setup of ${server.name} failed`, detail: affected });
        } else if (server.open_alerts.length > 0) {
            problems.push({
                ...common,
                tone: 'warn',
                title: `Open alerts on ${server.name}`,
                detail: server.open_alerts.join(' · '),
            });
        }
    }
    for (const site of site_problems) {
        problems.push({
            key: site.id,
            tone: 'bad',
            href: `/sites/${site.id}`,
            title: site.down ? `${site.name} is down` : `Setup of ${site.name} failed`,
            detail: (
                <>
                    on {site.server}
                    {site.since && (
                        <>
                            {' · '}
                            <Time at={site.since} prefix="since " />
                        </>
                    )}
                </>
            ),
        });
    }
    return problems.sort((a, b) => Number(a.tone === 'warn') - Number(b.tone === 'warn'));
}

const dots: Record<Tone, string> = {
    ok: 'bg-success-fg',
    info: 'bg-info-fg',
    warn: 'bg-attention-fg',
    bad: 'bg-danger-fg',
    done: 'bg-fg-subtle',
    neutral: 'bg-fg-subtle',
};

function Dot({ tone }: { tone: Tone }) {
    return <i aria-hidden="true" className={cn('size-1.5 shrink-0 rounded-full', dots[tone])} />;
}

const row = 'relative flex min-h-12 items-center gap-3 px-4 py-2 text-ui transition-colors duration-100 hover:bg-hover';

/** One product or client: what is wrong with it, then what it is made of. */
export default function ProjectShow(props: ProjectShowPageProps) {
    const { project, counts, servers, sites, deployments, status_page, backups, site_problems, site_problems_total } =
        props;
    const { projects = [], fleet } = usePage().props;
    const { manage } = usePermissions();
    const [renaming, setRenaming] = useState(false);
    const [adding, setAdding] = useState(false);
    const [removing, setRemoving] = useState(false);

    const busy = counts.sites_deploying > 0 || servers.some((server) => server.status === 'provisioning');
    useLivePoll(busy, 4000, liveProps);
    useLivePoll(!busy && servers.length > 0, 15_000, liveProps);

    const total = counts.sites_up + counts.sites_down + counts.sites_deploying + counts.sites_waiting;
    const problems = problemsOf(props);
    const unlisted = site_problems_total - site_problems.length;
    const several = projects.length > 1;
    const team = fleet.counts;
    const elsewhere = team ? team.sites_up + team.sites_down + team.sites_deploying + team.sites_waiting - total : 0;
    const canAdd = manage && elsewhere > 0;
    const query = `?project=${project.id}`;
    const failing = problems.some((problem) => problem.tone === 'bad');

    return (
        <>
            <PageHeader
                icon="folder"
                crumbs={[
                    { label: 'Projects', href: '/projects' },
                    {
                        label: project.name,
                        switcher: several
                            ? {
                                  label: 'Switch to another project',
                                  placeholder: 'Find a project',
                                  find: (query) =>
                                      projects
                                          .filter(({ name }) => name.toLowerCase().includes(query.trim().toLowerCase()))
                                          .map(({ id, name }) => ({
                                              label: name,
                                              href: `/projects/${id}`,
                                              current: id === project.id,
                                          })),
                              }
                            : undefined,
                    },
                ]}
                title={project.name}
                badge={
                    total > 0 && (
                        <StatusPill tone={failing ? 'bad' : problems.length > 0 ? 'warn' : 'ok'}>
                            {problems.length > 0
                                ? plural(problems.length + unlisted, 'problem')
                                : `${formatNumber(counts.sites_up)} of ${formatNumber(total)} up`}
                        </StatusPill>
                    )
                }
                actions={
                    manage && (
                        <>
                            <Button variant="default" onClick={() => setRenaming(true)}>
                                Rename
                            </Button>
                            {several && total === 0 && servers.length === 0 && (
                                <Button variant="danger" onClick={() => setRemoving(true)}>
                                    Delete
                                </Button>
                            )}
                            {total > 0 && (
                                <Button href={'/sites/create' + query} icon="site">
                                    Create a site
                                </Button>
                            )}
                        </>
                    )
                }
            />

            {problems.length > 0 && (
                <Card as="section" aria-labelledby="problems-title">
                    <CardHeader id="problems-title" title="Needs a look" icon="alert" />
                    <ul className="divide-y divide-line-muted">
                        {problems.map(({ key, tone, href, title, detail }) => (
                            <li key={key} className={row}>
                                <Dot tone={tone} />
                                <div className="min-w-0 flex-1 sm:flex sm:items-baseline sm:justify-between sm:gap-4">
                                    <Link
                                        href={href}
                                        className="stretch-link font-medium text-fg [overflow-wrap:anywhere]"
                                    >
                                        {title}
                                    </Link>
                                    <p className="text-[12px] text-fg-muted [overflow-wrap:anywhere] sm:text-right">
                                        {detail}
                                    </p>
                                </div>
                            </li>
                        ))}
                        {unlisted > 0 && (
                            <li className={row}>
                                <Link
                                    href={`/sites${query}&status=down`}
                                    className="stretch-link text-accent-fg hover:underline"
                                >
                                    {plural(unlisted, 'more site')} with a problem
                                </Link>
                            </li>
                        )}
                    </ul>
                </Card>
            )}

            <div className="grid items-start gap-3.5 xl:grid-cols-[minmax(0,1fr)_344px]">
                <div className="grid min-w-0 gap-3.5">
                    <Card as="section" aria-labelledby="sites-title">
                        <CardHeader
                            id="sites-title"
                            title="Sites"
                            icon="site"
                            description={
                                total > sites.length
                                    ? `${formatNumber(sites.length)} of ${formatNumber(total)}, problems first`
                                    : undefined
                            }
                            actions={
                                <>
                                    {canAdd && total > 0 && (
                                        <button
                                            type="button"
                                            onClick={() => setAdding(true)}
                                            className="tap-compact rounded-sm text-accent-fg hover:underline"
                                        >
                                            Add sites
                                        </button>
                                    )}
                                    {total > sites.length && (
                                        <Link href={'/sites' + query} className="text-accent-fg hover:underline">
                                            See all
                                            <span className="sr-only"> sites of {project.name}</span>
                                        </Link>
                                    )}
                                </>
                            }
                        />
                        {sites.length === 0 ? (
                            <EmptyState
                                bare
                                art="sites"
                                level="h3"
                                title="No sites yet"
                                action={
                                    canAdd ? (
                                        <span className="flex flex-wrap justify-center gap-2">
                                            <Button variant="default" href={'/sites/create' + query}>
                                                Create a site
                                            </Button>
                                            <Button onClick={() => setAdding(true)}>Add sites</Button>
                                        </span>
                                    ) : (
                                        manage && (
                                            <EmptyStateAction href={'/sites/create' + query}>
                                                Create a site
                                            </EmptyStateAction>
                                        )
                                    )
                                }
                            >
                                {canAdd
                                    ? 'Add sites you already have, or create a new one here.'
                                    : 'A site is an app from GitHub on a server of yours.'}
                            </EmptyState>
                        ) : (
                            <ul className="divide-y divide-line-muted">
                                {sites.map((site) => {
                                    const look = lookFor(siteStatus, site.status);
                                    return (
                                        <li key={site.id} className={row}>
                                            <SiteMark site={site} size={18} />
                                            <div className="min-w-0 flex-1">
                                                <span className="flex min-w-0 items-center gap-1.5">
                                                    <Link
                                                        href={`/sites/${site.id}`}
                                                        title={site.name}
                                                        className="stretch-link min-w-0 font-medium text-fg [overflow-wrap:anywhere] max-sm:block max-sm:truncate"
                                                    >
                                                        {site.name}
                                                    </Link>
                                                    <SiteKind site={site} />
                                                </span>
                                                <p
                                                    title={site.domain}
                                                    className="text-[12px] text-fg-muted [overflow-wrap:anywhere] max-sm:truncate"
                                                >
                                                    {site.domain}
                                                </p>
                                            </div>
                                            <span className="min-w-0 max-w-40 truncate font-mono text-[11.5px] text-fg-muted max-sm:hidden">
                                                {site.server_name}
                                            </span>
                                            <span className="flex shrink-0 items-center gap-1.5 text-[12px] text-fg-2 sm:w-20">
                                                <Dot tone={look.tone} />
                                                {look.label}
                                            </span>
                                        </li>
                                    );
                                })}
                            </ul>
                        )}
                    </Card>

                    {deployments.length > 0 && (
                        <Card as="section" aria-labelledby="deploys-title">
                            <CardHeader
                                id="deploys-title"
                                title="Latest deploys"
                                icon="rocket"
                                actions={
                                    <Link href={'/deployments' + query} className="text-accent-fg hover:underline">
                                        See all
                                        <span className="sr-only"> deploys of {project.name}</span>
                                    </Link>
                                }
                            />
                            <ul className="divide-y divide-line-muted">
                                {deployments.map((deployment) => {
                                    const look = lookFor(deploymentStatus, deployment.status);
                                    return (
                                        <li key={deployment.id} className={row}>
                                            <div className="min-w-0 flex-1">
                                                <Link
                                                    href={`/deployments/${deployment.id}`}
                                                    title={deployment.message ?? undefined}
                                                    className="stretch-link line-clamp-2 text-fg [overflow-wrap:anywhere] max-sm:line-clamp-1"
                                                >
                                                    {deployment.message || 'Commit message unavailable'}
                                                </Link>
                                                <p
                                                    title={deployment.site}
                                                    className="font-mono text-[11px] text-fg-muted [overflow-wrap:anywhere] max-sm:truncate"
                                                >
                                                    {deployment.site} · {deployment.sha} ·{' '}
                                                    <Time at={deployment.created_at} mode="short" />
                                                </p>
                                            </div>
                                            <StatusPill tone={look.tone}>{look.label}</StatusPill>
                                        </li>
                                    );
                                })}
                            </ul>
                        </Card>
                    )}
                </div>

                <div className="grid min-w-0 gap-3.5">
                    <Card as="section" aria-labelledby="servers-title">
                        <CardHeader
                            id="servers-title"
                            title="Servers"
                            icon="server"
                            actions={
                                manage && (
                                    <Link href={'/servers/create' + query} className="text-accent-fg hover:underline">
                                        Add a server
                                    </Link>
                                )
                            }
                        />
                        {servers.length === 0 ? (
                            <p className="px-4 pb-4 text-ui text-fg-muted">
                                None yet. Its sites can also run on servers of other projects.
                            </p>
                        ) : (
                            <ServerList servers={servers} />
                        )}
                    </Card>

                    {backups.sites > 0 && (
                        <Card as="section" aria-labelledby="backups-title">
                            <CardHeader
                                id="backups-title"
                                title="Backups"
                                icon="backup"
                                actions={
                                    <Link
                                        href={'/backups' + (several ? query : '')}
                                        className="text-accent-fg hover:underline"
                                    >
                                        See all
                                        <span className="sr-only"> backups of {project.name}</span>
                                    </Link>
                                }
                            />
                            <div className="grid gap-1 px-4 pb-4 text-ui text-fg-muted">
                                <p className="text-fg">{backedUpWords(backups)}</p>
                                {backups.unplanned > 0 && (
                                    <p>{`${plural(backups.unplanned, 'site')} without a schedule.`}</p>
                                )}
                                {backups.next_run_at && (
                                    <p>
                                        <Time at={backups.next_run_at} mode="datetime" prefix="Next " />
                                    </p>
                                )}
                            </div>
                        </Card>
                    )}

                    {(status_page || (manage && total > 0)) && (
                        <Card as="section" aria-labelledby="status-page-title">
                            <CardHeader id="status-page-title" title="Status page" icon="health" />
                            {status_page ? (
                                <div className={row}>
                                    <Link
                                        href={`/status-pages/${status_page.id}`}
                                        className="stretch-link min-w-0 flex-1 text-fg [overflow-wrap:anywhere]"
                                    >
                                        {status_page.name}
                                    </Link>
                                    <span className="flex items-center gap-1.5 text-[12px] text-fg-2">
                                        <Dot tone={status_page.published ? 'ok' : 'neutral'} />
                                        {status_page.published ? 'Public' : 'Not public'}
                                    </span>
                                </div>
                            ) : (
                                <p className="px-4 pb-4 text-ui text-fg-muted">
                                    Show visitors which of these sites are up.{' '}
                                    <Link
                                        href={'/status-pages/create' + query}
                                        className="text-accent-fg hover:underline"
                                    >
                                        Create a status page
                                    </Link>
                                </p>
                            )}
                        </Card>
                    )}
                </div>
            </div>

            <AddSites open={adding} project={project} close={() => setAdding(false)} />
            <ProjectDialog open={renaming} project={project} close={() => setRenaming(false)} />
            <DeleteProject project={removing ? project : null} close={() => setRemoving(false)} />
        </>
    );
}

const SERVERS_SHOWN = 10;
const SERVERS_ON_PHONE = 4;

/** Its own servers first, then the ones it shares. */
function ServerList({ servers }: { servers: ProjectServer[] }) {
    const [all, setAll] = useState(false);
    const sorted = servers.toSorted((a, b) => Number(!!a.project) - Number(!!b.project));
    const most = useRoomy() ? SERVERS_SHOWN : SERVERS_ON_PHONE;
    const cut = !all && servers.length > most + 1;
    return (
        <ul className="divide-y divide-line-muted">
            {(cut ? sorted.slice(0, most) : sorted).map((server) => (
                <ServerRow key={server.id} server={server} />
            ))}
            {cut && (
                <li className={row}>
                    <button
                        type="button"
                        onClick={() => setAll(true)}
                        className="stretch-link text-accent-fg hover:underline"
                    >
                        Show all {formatNumber(servers.length)} servers
                    </button>
                </li>
            )}
        </ul>
    );
}

function ServerRow({ server }: { server: ProjectServer }) {
    const look = lookFor(serverStatus, server.status);
    const tone = server.unreachable_since ? 'bad' : server.open_alerts.length > 0 ? 'warn' : look.tone;
    return (
        <li className={row}>
            <Dot tone={tone} />
            <div className="min-w-0 flex-1">
                <Link
                    href={`/servers/${server.id}`}
                    title={server.name}
                    className="stretch-link font-mono text-[12.5px] font-medium text-fg [overflow-wrap:anywhere] max-sm:block max-sm:truncate"
                >
                    {server.name}
                </Link>
                <p
                    title={server.project ? `From ${server.project}` : undefined}
                    className="text-[12px] text-fg-muted [overflow-wrap:anywhere] max-sm:truncate"
                >
                    {server.unreachable_since
                        ? 'Unreachable'
                        : server.open_alerts.length > 0
                          ? 'Open alert'
                          : look.label}
                    {server.sites > 0 && ` · ${plural(server.sites, 'site')}`}
                    {server.project && ` · from ${server.project}`}
                </p>
            </div>
            <RoleChip role={server.role} />
        </li>
    );
}
