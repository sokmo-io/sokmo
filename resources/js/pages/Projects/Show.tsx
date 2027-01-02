import { Plus } from '@/components/icons';
import { siteTotal } from '@/hooks/useFleetCounts';
import { Link, usePage } from '@inertiajs/react';
import { useState } from 'react';

import { AddSites } from '@/components/AddSites';
import { StatusPill } from '@/components/Badge';
import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { EmptyState } from '@/components/EmptyState';
import { PageHeader } from '@/components/PageHeader';
import { Making } from '@/components/project/Making';
import { atWork, pillOf, readyForSites } from '@/components/project/pairLook';
import { NeedsALook, problemsOf, TroubleBanner } from '@/components/project/Problems';
import { ProjectMap } from '@/components/project/ProjectMap';
import { Dot } from '@/components/project/ServerParts';
import { LatestDeploys, ProjectBackups, ProjectStatusPage } from '@/components/project/Side';
import { DeleteProject, ProjectDialog } from '@/components/ProjectDialogs';
import { useLivePoll } from '@/hooks/useLivePoll';
import { usePermissions } from '@/hooks/usePermissions';
import { cn } from '@/lib/cn';
import { formatNumber, plural } from '@/lib/format';
import { pictureOf, saysOf, settledOf } from '@/lib/projectMap';
import type { ProjectShowPageProps } from '@/types/pages';

const liveProps = [
    'making',
    'project',
    'counts',
    'servers',
    'links',
    'sites',
    'deployments',
    'status_page',
    'backups',
    'site_problems',
    'site_problems_total',
    'fleet',
];

/** One product or client: what is wrong with it, then its servers, sites and databases in one picture. */
export default function ProjectShow(props: ProjectShowPageProps) {
    const { project, making, counts, servers, links, sites, deployments, status_page, backups } = props;
    const { projects = [], fleet } = usePage().props;
    const { manage } = usePermissions();
    const [renaming, setRenaming] = useState(false);
    const [adding, setAdding] = useState(false);
    const [removing, setRemoving] = useState(false);

    const busy =
        making.some(atWork) || counts.sites_deploying > 0 || servers.some((server) => server.status === 'provisioning');
    useLivePoll(busy, 4000, liveProps);
    useLivePoll(!busy && servers.length > 0, 15_000, liveProps);

    const total = siteTotal(counts);
    const settled = settledOf(servers, making);
    /** Nothing in the project but the servers that Sokmo makes, so only those show. */
    const onlyMaking = making.length > 0 && total === 0 && settled.length === 0;
    const pill = onlyMaking ? pillOf(making) : undefined;
    const { banners, listed } = problemsOf(props);
    const unlisted = props.site_problems_total - props.site_problems.length;
    const all = banners.length + listed.length + unlisted;
    const bad = banners.length + listed.filter(({ tone }) => tone === 'bad').length;
    const several = projects.length > 1;
    const team = fleet.counts;
    const elsewhere = team ? siteTotal(team) - total : 0;
    const canAdd = manage && elsewhere > 0;
    const query = `?project=${project.id}`;
    const inPicture = new Set(settled.map(({ id }) => id));
    const lines = links.filter((link) => inPicture.has(link.server_id) && inPicture.has(link.database_server_id));
    const picture = pictureOf(settled, lines);
    const says = saysOf({ counts, servers: settled, links: lines }, picture, { bad, all });
    const hasBackups = backups.sites > 0;
    const hasStatusPage = !!status_page || (manage && total > 0);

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
                    pill ? (
                        <StatusPill tone={pill.tone}>{pill.label}</StatusPill>
                    ) : (
                        total > 0 && (
                            <StatusPill
                                tone={bad > 0 ? 'bad' : all > 0 ? 'warn' : counts.sites_up > 0 ? 'ok' : 'neutral'}
                            >
                                {all > 0
                                    ? plural(all, 'problem')
                                    : counts.sites_unchecked
                                      ? `${formatNumber(counts.sites_unchecked)} not checked`
                                      : `${formatNumber(counts.sites_up)} of ${formatNumber(total)} up`}
                            </StatusPill>
                        )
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
                            {(total > 0 || (onlyMaking && making.some(readyForSites))) && (
                                <Button href={'/sites/create' + query} icon={Plus}>
                                    Create a site
                                </Button>
                            )}
                        </>
                    )
                }
            />

            {banners.map((trouble) => (
                <TroubleBanner key={trouble.server.id} trouble={trouble} />
            ))}

            {making.map((pair) => (
                <Making key={pair.id} pair={pair} servers={servers} />
            ))}

            {settled.length > 0 && banners.length === 0 && (
                <div className="flex flex-wrap items-center gap-x-3 gap-y-2 text-[13px] leading-5 text-fg-2">
                    <p className="flex min-w-0 grow basis-60 items-baseline gap-2.5">
                        <Dot tone={says.tone} className="relative -top-0.5" />
                        <span className="min-w-0 [overflow-wrap:anywhere]">
                            {says.text}
                            {says.more && <span className="max-sm:sr-only"> {says.more}</span>}
                        </span>
                    </p>
                    <div className="flex shrink-0 items-center gap-3 text-[12.5px]">
                        {canAdd && (
                            <Button size="sm" variant="default" onClick={() => setAdding(true)}>
                                Add sites
                            </Button>
                        )}
                        {!sites && (
                            <Link
                                href={'/sites' + query}
                                className="tap-compact rounded-sm text-accent-fg hover:underline"
                            >
                                See all sites
                            </Link>
                        )}
                        {manage && (
                            <Button size="sm" variant="default" href={'/servers/create' + query}>
                                Add a server
                            </Button>
                        )}
                    </div>
                </div>
            )}

            {!onlyMaking && <NeedsALook problems={listed} unlisted={unlisted} query={query} />}

            {servers.length === 0 ? (
                <Card>
                    <EmptyState
                        bare
                        art="sites"
                        title="Nothing here yet"
                        action={
                            manage && (
                                <span className="flex flex-wrap justify-center gap-2">
                                    {canAdd && (
                                        <Button variant="default" onClick={() => setAdding(true)}>
                                            Add sites
                                        </Button>
                                    )}
                                    <Button variant="default" href={'/servers/create' + query}>
                                        Add a server
                                    </Button>
                                    <Button href={'/sites/create' + query}>Create a site</Button>
                                </span>
                            )
                        }
                    >
                        A project shows its servers, sites and databases together.
                    </EmptyState>
                </Card>
            ) : (
                <div hidden={onlyMaking} className="@container/page min-w-0">
                    <div
                        className={cn(
                            'grid gap-3.5 @min-[640px]/page:grid-cols-2',
                            deployments.length > 0
                                ? '@min-[980px]/page:grid-cols-[minmax(0,1fr)_300px] @min-[980px]/page:grid-rows-[auto_1fr] @min-[1100px]/page:grid-cols-[minmax(0,1fr)_344px]'
                                : '@min-[980px]/page:grid-cols-1',
                        )}
                    >
                        <div className="min-w-0 @min-[640px]/page:col-span-2 @min-[980px]/page:col-span-1">
                            <ProjectMap project={project.id} picture={picture} servers={settled} sites={sites} />
                        </div>
                        {deployments.length > 0 && <LatestDeploys project={project} deployments={deployments} />}
                        {(hasBackups || hasStatusPage) && (
                            <div
                                className={cn(
                                    'grid min-w-0 gap-3.5 @min-[980px]/page:col-span-1',
                                    deployments.length === 0 && '@min-[640px]/page:col-span-2',
                                    hasBackups && hasStatusPage && '@min-[980px]/page:grid-cols-2',
                                )}
                            >
                                {hasBackups && (
                                    <ProjectBackups
                                        project={project}
                                        backups={backups}
                                        href={'/backups' + (several ? query : '')}
                                    />
                                )}
                                {hasStatusPage && <ProjectStatusPage page={status_page} query={query} />}
                            </div>
                        )}
                    </div>
                </div>
            )}

            <AddSites open={adding} project={project} close={() => setAdding(false)} />
            <ProjectDialog open={renaming} project={project} close={() => setRenaming(false)} />
            <DeleteProject project={removing ? project : null} close={() => setRemoving(false)} />
        </>
    );
}
