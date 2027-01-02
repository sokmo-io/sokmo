import { Commit } from '@/components/Commit';
import { Link } from '@inertiajs/react';

import { StatusPill } from '@/components/Badge';
import { Card, CardHeader } from '@/components/Card';
import { Cell, columnsFrom, DataTable, Row, type Column } from '@/components/DataTable';
import { AfterLiveWarning } from '@/components/deploy/AfterLiveWarning';
import { previewDeploy } from '@/components/deploy/DeployDialog';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { releaseLook } from '@/components/Release';
import { ReleaseTrack, servingDeploy } from '@/components/ReleaseTrack';
import { Time } from '@/components/Time';
import { useChangedKeys } from '@/hooks/useChanges';
import { useListMotion } from '@/hooks/useListMotion';
import { cn } from '@/lib/cn';
import { firstLine } from '@/lib/commit';
import { formatDuration, plural } from '@/lib/format';
import { siteTabHref, siteTabVisit } from '@/lib/siteParts';
import type { Readiness } from '@/lib/siteReadiness';
import { byWhom } from '@/lib/status';
import type { DeploymentRow, SiteDetail } from '@/types/models';
import type { SiteShowPageProps } from '@/types/pages';

// The newest 20, so the heads do not sort: a sort would leave out the older ones.
const releaseColumns: Array<Column<DeploymentRow>> = [
    { key: 'release', label: 'Release', width: '5.5rem' },
    { key: 'status', label: 'Status', width: '7rem' },
    { key: 'commit', label: 'Commit', width: 'minmax(0, 1fr)' },
    { key: 'when', label: 'When', width: '3.5rem', align: 'right' },
];

/**
 * The site's releases, newest on top, as E's rows: the sha, a state pill,
 * the commit message with who shipped it, and when. Rows sit flush with the
 * card; the serving release gets a 2px accent bar on the card's left edge and
 * its Serving pill, nothing louder. A release that was rolled back is struck
 * through.
 */
function ReleaseLineage({
    repo,
    deployments,
    liveRelease,
    down,
    repeated,
}: {
    repo?: string;
    deployments: SiteShowPageProps['deployments'];
    liveRelease?: number | null;
    /** The site is down. */
    down: boolean;
    repeated?: number[];
}) {
    const liveId = servingDeploy(deployments, liveRelease)?.id;
    const looks = deployments.map((deployment) => releaseLook(deployment, deployment.id === liveId, down));
    const changed = useChangedKeys(Object.fromEntries(deployments.map(({ id }, i) => [id, looks[i].word])));
    const list = useListMotion<HTMLDivElement>(deployments.map(({ id }) => id));
    return (
        <div ref={list} className="relative">
            <DataTable label="Releases" columns={releaseColumns} stack="36rem">
                {deployments.map((deployment, index) => {
                    const { state, word, note, tone } = looks[index];
                    return (
                        <Row
                            key={deployment.id}
                            data-item={deployment.id}
                            className={cn(
                                'group/ident items-center gap-y-1 py-2.5 transition-colors duration-[120ms] hover:bg-hover',
                                '@max-[36rem]:grid @max-[36rem]:grid-cols-[auto_minmax(0,1fr)_auto]',
                                // On a phone: what it is and when, then how it went. The rest is on its page.
                                'max-sm:gap-x-2 max-sm:gap-y-1',
                                columnsFrom['36rem'],
                                'last:rounded-b-inner',
                                state === 'live' && 'bg-subtle shadow-[inset_2px_0_0_var(--color-accent-fg)]',
                            )}
                        >
                            <Cell
                                head
                                title={deployment.sha}
                                className="font-mono text-[12px] font-medium text-fg max-sm:col-start-2 max-sm:row-start-2 max-sm:flex max-sm:gap-2 max-sm:font-normal max-sm:text-fg-muted"
                            >
                                <Commit row sha={deployment.sha} repo={repo} />
                                {deployment.release_id && repeated?.includes(deployment.release_id) && (
                                    <small className="block text-fg-muted">#{deployment.release_id}</small>
                                )}
                            </Cell>
                            <Cell className="flex flex-col items-start gap-0.5 max-sm:col-start-1 max-sm:row-start-2 max-sm:flex-row max-sm:items-center">
                                <span
                                    className={cn(
                                        'ui-flash relative rounded-full',
                                        changed.has(deployment.id) && 'ui-changed',
                                    )}
                                >
                                    <StatusPill tone={tone}>{word}</StatusPill>
                                </span>
                                {note && <span className="px-2 text-[11px] text-danger-fg">{note}</span>}
                            </Cell>
                            <Cell className="@max-[36rem]:col-span-full @max-[36rem]:row-start-2 max-sm:col-span-2! max-sm:row-start-1!">
                                <Link
                                    href={`/deployments/${deployment.id}`}
                                    className={cn(
                                        'stretch-link block text-[12.5px] [overflow-wrap:anywhere] @min-[36rem]:line-clamp-2 max-sm:truncate max-sm:text-[13px] max-sm:leading-5',
                                        state === 'rolled-back' ? 'text-fg-muted line-through' : 'text-fg',
                                    )}
                                    title={deployment.message}
                                >
                                    {firstLine(deployment.message) || 'Commit message unavailable'}
                                </Link>
                                <AfterLiveWarning deployment={deployment} />
                                <small className="block nums text-[11.5px] text-fg-subtle max-sm:hidden">
                                    {byWhom(deployment.trigger, deployment.actor)}
                                    {deployment.duration_ms !== null &&
                                        deployment.duration_ms !== undefined &&
                                        ` · ${formatDuration(deployment.duration_ms)}`}
                                </small>
                            </Cell>
                            <Cell className="nums text-right text-[11.5px] text-fg-subtle @max-[36rem]:col-start-3 @max-[36rem]:row-start-1">
                                <Time at={deployment.live_at ?? deployment.created_at} mode="short" />
                            </Cell>
                        </Row>
                    );
                })}
            </DataTable>
        </div>
    );
}

function NoReleases({ site, state, canDeploy }: { site: SiteDetail; state: Readiness; canDeploy: boolean }) {
    return (
        <EmptyState
            art="deploys"
            title="No deployments yet"
            level="h3"
            guide={canDeploy && state.setUp && 'first-release'}
            action={
                canDeploy &&
                state.setUp && (
                    <EmptyStateAction onClick={() => previewDeploy(site.id)} loading={state.deploying}>
                        Deploy now
                    </EmptyStateAction>
                )
            }
        >
            {!state.setUp
                ? (site.finish_removal ?? 'Finish site setup before the first deploy.')
                : canDeploy
                  ? `Deploy the latest build from ${site.branch ?? 'your branch'}.`
                  : 'Ask a team member with deploy access to ship the first build.'}
        </EmptyState>
    );
}

/** The releases of a site. With `shown` only the newest ones, and a link to all of them. */
export function Releases({
    site,
    deployments,
    releases_kept,
    state,
    canDeploy,
    shown,
}: Pick<SiteShowPageProps, 'site' | 'deployments' | 'releases_kept'> & {
    state: Readiness;
    canDeploy: boolean;
    shown?: number;
}) {
    const all = shown === undefined;
    const down = site.status === 'down';
    return (
        <section aria-labelledby="deploys-title" className={all ? 'flex flex-col' : undefined}>
            {deployments.length === 0 ? (
                <>
                    <h2 id="deploys-title" className="sr-only">
                        Releases
                    </h2>
                    <NoReleases site={site} state={state} canDeploy={canDeploy} />
                </>
            ) : (
                <Card>
                    <CardHeader
                        id="deploys-title"
                        title="Releases"
                        icon="release"
                        beside={all}
                        description={releases_kept ? `keeps ${releases_kept}` : undefined}
                        actions={
                            !all && deployments.length > shown ? (
                                <Link
                                    href={siteTabHref(site.id, 'deployments')}
                                    {...siteTabVisit('deployments')}
                                    className="rounded-sm text-accent-fg hover:underline max-sm:-my-2.5"
                                >
                                    All {plural(deployments.length, 'deploy')}
                                </Link>
                            ) : undefined
                        }
                    />
                    <ReleaseTrack deployments={deployments} liveRelease={site.release_id} down={down} />
                    <ReleaseLineage
                        repo={site.repository}
                        down={down}
                        deployments={deployments.slice(0, shown)}
                        liveRelease={site.release_id}
                        repeated={site.repeated_releases}
                    />
                </Card>
            )}
        </section>
    );
}
