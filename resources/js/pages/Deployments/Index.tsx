import { Link, router, usePage } from '@inertiajs/react';
import { useState } from 'react';

import { StatusPill } from '@/components/Badge';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { openPalette } from '@/components/CommandPalette';
import { Cell, columnsFrom, DataTable, Row, type Column } from '@/components/DataTable';
import { AfterLiveWarning } from '@/components/deploy/AfterLiveWarning';
import { previewDeploy } from '@/components/deploy/DeployDialog';
import { Elapsed } from '@/components/deploy/Elapsed';
import { FailedBuilds } from '@/components/deploy/FailedBuilds';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { FirstRunEmpty, useFirstRun } from '@/components/FirstRun';
import { PageHeader } from '@/components/PageHeader';
import { FilterSheet } from '@/components/Phone';
import { ProjectFilter } from '@/components/ProjectFilter';
import { releaseLook } from '@/components/Release';
import { Segmented } from '@/components/Segmented';
import { SitePicker } from '@/components/SitePicker';
import { SiteMark } from '@/components/SiteMark';
import { Time } from '@/components/Time';
import { Unknown } from '@/components/Unknown';
import { useChangedKeys } from '@/hooks/useChanges';
import { useListNav } from '@/hooks/useHotkeys';
import { useLeaving } from '@/hooks/useLeaving';
import { useLivePoll } from '@/hooks/useLivePoll';
import { useNow } from '@/hooks/useNow';
import { usePermissions } from '@/hooks/usePermissions';
import { useRoomy } from '@/hooks/useWide';
import { announce } from '@/lib/announce';
import { cn } from '@/lib/cn';
import { Commit } from '@/components/Commit';
import { firstLine } from '@/lib/commit';
import { buildStep } from '@/lib/firstRun';
import { formatDuration, formatNumber, plural } from '@/lib/format';
import { loadsSearchIndex, useSearchIndex } from '@/lib/searchIndex';
import { byWhom, deploymentLook } from '@/lib/status';
import type { FailedBuild, ListedDeployment } from '@/types/models';
import type { DeploymentResult, DeploymentsIndexPageProps, SiteOption } from '@/types/pages';
import { Picker } from '@/components/Picker';

type Filters = DeploymentsIndexPageProps['filters'];

const results: Array<{ value: DeploymentResult | 'all'; label: string }> = [
    { value: 'all', label: 'All' },
    { value: 'running', label: 'Running' },
    { value: 'failed', label: 'Failed' },
    { value: 'rolled_back', label: 'Rolled back' },
    { value: 'succeeded', label: 'Succeeded' },
];

const noFilters: Filters = { site: null, result: null };
const listProps = [
    'deploy_version',
    'project',
    'active',
    'failed_builds',
    'deployments',
    'newer_page',
    'older_page',
    'filters',
    'sites',
    'many_sites',
    'site',
];

/** Two sites on different servers may share a name; then the domain tells them apart. */
function siteOption(site: SiteOption, sites: SiteOption[]): string {
    return sites.some((other) => other.id !== site.id && other.name === site.name)
        ? `${site.name} (${site.domain})`
        : site.name;
}

const about = 'Every deploy, newest first. Pick one to view its steps and log.';

export default function DeploymentsIndex(props: DeploymentsIndexPageProps) {
    const {
        active,
        failed_builds = [],
        deployments,
        newer_page,
        older_page,
        filters,
        sites,
        many_sites,
        project,
    } = props;
    const { url } = usePage();
    const { manage, deploy } = usePermissions();
    const [wanted, setWanted] = useState<Filters | null>(null);
    const leaving = useLeaving();
    const run = useFirstRun();
    const roomy = useRoomy();
    const shown = wanted ?? filters;
    const found = useSearchIndex().index?.sites.find((site) => site.id === shown.site);

    const refresh = [...listProps, 'fleet'];
    useLivePoll(active.length > 0 && !leaving, 3000, refresh, 'pause');
    useLivePoll<string>(
        active.length === 0 && !leaving,
        15_000,
        {
            prop: 'deploy_news',
            changed: (version) => version !== props.deploy_version,
            reload: refresh,
        },
        'pause',
    );

    function filter(next: Filters) {
        setWanted(next);
        router.get(
            '/deployments',
            {
                ...(project && { project: project.id }),
                ...(next.site && { site: next.site }),
                ...(next.result && { result: next.result }),
            },
            {
                only: listProps,
                preserveState: true,
                preserveScroll: true,
                onFinish: (visit) => {
                    if (!visit.interrupted) setWanted(null);
                },
            },
        );
    }

    const filtering = filters.site !== null || filters.result !== null;
    const count = active.length + deployments.length;
    // The picker fills in the name of a site that was just picked.
    const target =
        sites.length === 1
            ? sites[0]
            : [...sites, ...(props.site ? [props.site] : []), ...(found ? [found] : [])].find(
                  (site) => site.id === shown.site,
              );
    const deployButton = (short = false) =>
        deploy &&
        target?.runtime !== 'unknown' &&
        (many_sites || sites.length > 0) && (
            <Button
                icon="rocket"
                aria-haspopup="dialog"
                {...(!target && loadsSearchIndex)}
                onClick={() => (target ? previewDeploy(target.id) : openPalette('deploy '))}
            >
                Deploy<span className={cn(short && 'sr-only')}> {target ? target.name : 'a site'}</span>
            </Button>
        );

    const nothing = count === 0 && failed_builds.length === 0;
    if (nothing && !filtering && !newer_page && !new URLSearchParams(url.split('?')[1]).has('cursor')) {
        return (
            <>
                <PageHeader title="Deployments" />
                <ProjectFilter project={project} />
                {run && buildStep(run)?.key !== 'deploy' ? (
                    <FirstRunEmpty run={run} art="deploys" title="No deploys yet">
                        Every deploy will show here.
                    </FirstRunEmpty>
                ) : sites.length === 0 && !many_sites ? (
                    <EmptyState
                        art="deploys"
                        title="No deploys yet"
                        guide={manage && 'create-site'}
                        action={manage && <EmptyStateAction href="/sites/create">Create a site</EmptyStateAction>}
                    >
                        {manage
                            ? 'Create a site first. Each push to its branch then deploys by itself and shows here.'
                            : 'Ask an owner or admin to add a site. Its deploys will show here.'}
                    </EmptyState>
                ) : (
                    <EmptyState
                        art="deploys"
                        title="No deploys yet"
                        guide={deploy && 'push-to-deploy'}
                        action={deployButton()}
                    >
                        {deploy
                            ? 'Push to a site’s branch, or deploy its latest build now.'
                            : 'Ask a team member with deploy access to ship the first build.'}
                    </EmptyState>
                )}
            </>
        );
    }

    return (
        <>
            <PageHeader title="Deployments" description={roomy && about} actions={roomy && deployButton()} />

            <div role="search" aria-label="Filter deploys" className="flex flex-wrap items-center gap-2">
                <FilterSheet
                    title="Filter deploys"
                    about={about}
                    on={[project, filters.site, filters.result].filter(Boolean).length}
                    summary={
                        [
                            project?.name,
                            shown.site && target?.name,
                            shown.result && results.find(({ value }) => value === shown.result)?.label,
                        ]
                            .filter(Boolean)
                            .join(' · ') || 'All deploys'
                    }
                >
                    <ProjectFilter project={project} className="self-center" />
                    {many_sites && (
                        <SitePicker
                            site={target ?? null}
                            among={({ id, project_id }) => !project || project_id === project.id || id === filters.site}
                            onPick={(site) => filter({ ...shown, site })}
                            className="max-w-64"
                        />
                    )}
                    {sites.length > 1 && (
                        <Picker
                            label="Site"
                            size="bar"
                            value={shown.site ?? ''}
                            searchPlaceholder="Find a site"
                            options={[
                                { value: '', label: 'All sites' },
                                ...sites.map((site) => ({ value: site.id, label: siteOption(site, sites) })),
                            ]}
                            onChange={(site) => filter({ ...shown, site: site || null })}
                            className="max-w-64"
                        />
                    )}
                    <Segmented
                        label="Result"
                        options={results}
                        value={shown.result ?? 'all'}
                        onChange={(value) => filter({ ...shown, result: value === 'all' ? null : value })}
                    />
                </FilterSheet>
                {!roomy && deployButton(true)}
            </div>
            <p role="status" className="sr-only">
                {wanted ? 'Loading deploys…' : `${plural(count, 'deploy')} shown.`}
            </p>

            {nothing ? (
                <EmptyState
                    art="search"
                    title={filters.result === 'running' ? 'Nothing is running' : 'Nothing matches'}
                    action={
                        <EmptyStateAction onClick={() => filter(noFilters)}>
                            {filtering ? 'Clear the filters' : 'View the newest'}
                        </EmptyStateAction>
                    }
                >
                    {filters.result === 'running'
                        ? 'No deploy is waiting or running right now.'
                        : filtering
                          ? 'No deploy matches these filters.'
                          : 'There are no deploys this far back.'}
                </EmptyState>
            ) : (
                <DeployGroups key={url} active={active} failedBuilds={failed_builds} deployments={deployments} />
            )}

            {(newer_page || older_page) && (
                <nav aria-label="Pages" className="flex items-center justify-between gap-2">
                    {newer_page ? (
                        <Button variant="default" href={newer_page}>
                            Newer
                        </Button>
                    ) : (
                        <span />
                    )}
                    {older_page && (
                        <Button variant="default" href={older_page}>
                            Older
                        </Button>
                    )}
                </nav>
            )}
        </>
    );
}

function DeployGroups({
    active,
    failedBuilds,
    deployments,
}: Pick<DeploymentsIndexPageProps, 'active' | 'deployments'> & { failedBuilds: FailedBuild[] }) {
    const all = [...active, ...deployments];
    const nav = useListNav(all.map((deployment) => `/deployments/${deployment.id}`));
    const changed = useChangedKeys(
        Object.fromEntries(all.map((deployment) => [deployment.id, deployment.status])),
        (id) => {
            // Last, because a deploy that ended during the request is in both groups.
            const deployment = all.findLast((entry) => entry.id === id);
            if (deployment) {
                announce(
                    `The deploy of ${deployment.site.name} is now ${deploymentLook(deployment).label.toLowerCase()}.`,
                );
            }
        },
    );
    const row = (deployment: ListedDeployment, index: number) => (
        <DeployRow
            key={deployment.id}
            deployment={deployment}
            changed={changed.has(deployment.id)}
            {...nav.rowProps(index)}
        />
    );

    return (
        <>
            {active.length > 0 && (
                <Card as="section" aria-labelledby="active-title">
                    <CardHeader
                        id="active-title"
                        icon="release"
                        title={
                            <>
                                In progress <span className="nums text-fg-muted">{formatNumber(active.length)}</span>
                            </>
                        }
                        description="Updates by itself"
                    />
                    <DataTable labelledBy="active-title" columns={columns} stack="50rem">
                        {active.map(row)}
                    </DataTable>
                </Card>
            )}
            {failedBuilds.length > 0 && <FailedBuilds builds={failedBuilds} />}
            {deployments.length > 0 && (
                <Card as="section" aria-label="Finished deploys">
                    <DataTable label="Finished deploys" columns={columns} stack="50rem">
                        {deployments.map((deployment, index) => row(deployment, active.length + index))}
                    </DataTable>
                </Card>
            )}
        </>
    );
}

// Newest first, in pages from the server, so the heads do not sort: that would only sort the page on screen.
const columns: Array<Column<ListedDeployment>> = [
    { key: 'site', label: 'Site', width: 'minmax(0, 1fr)' },
    { key: 'commit', label: 'Commit', width: 'minmax(0, 2.1fr)' },
    { key: 'status', label: 'Status', width: '7.5rem' },
    { key: 'took', label: 'Took', width: '4.5rem', align: 'right' },
    { key: 'when', label: 'When', width: '4.5rem', align: 'right' },
];

interface DeployRowProps {
    deployment: ListedDeployment;
    /** Its status changed in the last poll: the row flashes once. */
    changed: boolean;
    'data-kbd-active'?: true;
    ref?: (node: HTMLElement | null) => void;
}

/** A row on a wide screen; on a phone the same parts stack into a card. */
function DeployRow({ deployment, changed, ...keys }: DeployRowProps) {
    const { site } = deployment;
    const { state, word, note, tone } = releaseLook(deployment, deployment.serving);
    // What still runs counts up in place of the time it began.
    const live = deployment.status === 'running' || deployment.status === 'queued';
    return (
        <Row
            {...keys}
            className={cn(
                'group/ident kbd-row ui-flash items-center gap-y-1.5 py-3 transition-colors duration-[120ms] hover:bg-hover @min-[50rem]:min-h-14 @min-[50rem]:py-2.5',
                '@max-[50rem]:grid @max-[50rem]:grid-cols-[minmax(0,1fr)_auto]',
                // On a phone the branch and actor stay on the deploy page.
                'max-sm:gap-y-0.5! max-sm:py-2.5!',
                columnsFrom['50rem'],
                changed && 'ui-changed',
            )}
        >
            <Cell className="flex items-center gap-2.5">
                <SiteMark site={site} size={18} />
                <span className="flex min-w-0 flex-col">
                    <span
                        title={site.name}
                        className="text-[13px] font-medium text-fg [overflow-wrap:anywhere] max-sm:truncate max-sm:text-[14px] max-sm:leading-5"
                    >
                        {site.name}
                    </span>
                    <span className="text-[11.5px] text-fg-muted [overflow-wrap:anywhere] @max-[50rem]:hidden">
                        {site.domain}
                    </span>
                </span>
            </Cell>
            <Cell head className="@max-[50rem]:row-start-2 sm:@max-[50rem]:col-span-2 max-sm:pl-7">
                <Link
                    href={`/deployments/${deployment.id}`}
                    title={deployment.message}
                    className={cn(
                        'stretch-link text-[12.5px] leading-snug [overflow-wrap:anywhere] max-sm:block max-sm:truncate sm:line-clamp-3',
                        state === 'rolled-back' ? 'text-fg-muted line-through' : 'text-fg max-sm:text-fg-2',
                    )}
                >
                    {firstLine(deployment.message) || 'Commit message unavailable'}
                </Link>
                <AfterLiveWarning deployment={deployment} />
                <small className="mt-0.5 block nums text-[11.5px] text-fg-subtle [overflow-wrap:anywhere]">
                    <span className="max-sm:sr-only">
                        {site.branch} · {byWhom(deployment.trigger, deployment.actor)} ·{' '}
                    </span>
                    {/* Last, so the hidden arrow leaves no gap in the line. */}
                    <Commit
                        row
                        sha={deployment.full_sha ?? deployment.sha}
                        repo={site.repository}
                        className="text-fg-2"
                    />
                </small>
            </Cell>
            <Cell className="flex flex-col items-start gap-0.5 @max-[50rem]:col-start-2 @max-[50rem]:row-start-1 @max-[50rem]:items-end max-sm:flex-row-reverse max-sm:items-center!">
                <StatusPill tone={tone}>{word}</StatusPill>
                {note && <span className="px-2 text-[11px] text-danger-fg">{note}</span>}
            </Cell>
            <Cell
                className={cn(
                    'nums text-[11.5px] text-fg-muted sm:@max-[50rem]:row-start-3 @min-[50rem]:text-right',
                    live ? 'max-sm:col-start-2 max-sm:row-start-2 max-sm:text-right' : 'max-sm:sr-only',
                )}
            >
                <Took deployment={deployment} />
            </Cell>
            <Cell
                className={cn(
                    'nums text-right text-[11.5px] text-fg-subtle @max-[50rem]:col-start-2 max-sm:row-start-2 sm:@max-[50rem]:row-start-3',
                    live && 'max-sm:sr-only',
                )}
            >
                <Time at={deployment.created_at} mode="short" />
            </Cell>
        </Row>
    );
}

function Took({ deployment }: { deployment: ListedDeployment }) {
    const { status, started_at, created_at, duration_ms } = deployment;
    const live = status === 'running' || status === 'queued';
    const now = useNow(1000, live);
    const label = status === 'queued' ? 'waiting' : status === 'running' ? 'running' : 'took';
    return (
        <>
            <span className="@min-[50rem]:sr-only">{label} </span>
            {live ? (
                <Elapsed since={Date.parse((status === 'running' && started_at) || created_at)} now={now} />
            ) : duration_ms === null ? (
                <Unknown label="unknown" />
            ) : (
                formatDuration(duration_ms)
            )}
        </>
    );
}
