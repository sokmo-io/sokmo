import { Commit } from '@/components/Commit';
import { Link } from '@inertiajs/react';
import { useEffect, useRef } from 'react';

import { backedUpWords } from '@/components/Backups';
import { StatusPill } from '@/components/Badge';
import { Card, CardHeader, CardBody } from '@/components/Card';
import { releaseLook } from '@/components/Release';
import { Time } from '@/components/Time';
import { cn } from '@/lib/cn';
import { firstLine } from '@/lib/commit';
import { plural } from '@/lib/format';
import type { Project } from '@/types/shared';
import type { ProjectShowPageProps } from '@/types/pages';

import { ruled } from './Rows';
import { Dot } from './ServerParts';

const more = 'tap-compact text-accent-fg hover:underline';

/** Rows that found no room stand in a second column, outside the card. Nobody may reach them with a keyboard. */
function useOnlyRowsInView(count: number) {
    const list = useRef<HTMLUListElement>(null);
    useEffect(() => {
        const element = list.current;
        if (!element || typeof ResizeObserver === 'undefined') return;
        const mark = () => {
            const left = element.getBoundingClientRect().left;
            for (const row of element.children) {
                row.toggleAttribute('inert', row.getBoundingClientRect().left > left + 1);
            }
        };
        const observer = new ResizeObserver(mark);
        observer.observe(element);
        return () => observer.disconnect();
    }, [count]);
    return list;
}

/** With fewer deploys the card ends after the last one. */
const FILLS_FROM = 5;

/** Beside the servers it is as high as they are and shows as many deploys as fit. Below them it shows five. */
export function LatestDeploys({
    project,
    deployments,
}: {
    project: Project;
    deployments: ProjectShowPageProps['deployments'];
}) {
    const list = useOnlyRowsInView(deployments.length);
    const fills = deployments.length >= FILLS_FROM;
    return (
        <div
            className="relative min-w-0 @min-[980px]/page:col-start-2 @min-[980px]/page:row-span-2 @min-[980px]/page:row-start-1 @min-[980px]/page:min-h-(--least)"
            style={{ ['--least' as string]: `${Math.min(deployments.length, FILLS_FROM) * 53 + 48}px` }}
        >
            <Card
                as="section"
                aria-labelledby="deploys-title"
                className={cn(
                    'flex flex-col overflow-hidden @min-[980px]/page:absolute @min-[980px]/page:inset-x-0 @min-[980px]/page:top-0',
                    fills ? '@min-[980px]/page:bottom-0' : '@min-[980px]/page:max-h-full',
                )}
            >
                <CardHeader
                    id="deploys-title"
                    title="Deployments"
                    icon="release"
                    className="mb-0! shrink-0"
                    actions={
                        <Link href={`/deployments?project=${project.id}`} className={more}>
                            See all
                            <span className="sr-only"> deployments of {project.name}</span>
                        </Link>
                    }
                />
                <ul
                    ref={list}
                    className="flex min-h-0 flex-1 flex-col overflow-hidden @min-[980px]/page:flex-wrap @max-[980px]/page:[&>li:nth-child(n+6)]:hidden"
                >
                    {deployments.map((deployment) => {
                        const { word, tone } = releaseLook(deployment, deployment.serving ?? false);
                        return (
                            <li
                                key={deployment.id}
                                className={cn(
                                    ruled,
                                    'group/ident flex w-full flex-[1_0_53px] items-center @min-[980px]/page:max-h-[72px] gap-3 px-4 py-2 text-ui transition-colors duration-100 first:before:hidden hover:bg-hover',
                                )}
                            >
                                <div className="min-w-0 flex-1">
                                    <Link
                                        href={`/deployments/${deployment.id}`}
                                        title={deployment.message ?? undefined}
                                        className="stretch-link block truncate text-fg"
                                    >
                                        {firstLine(deployment.message) || 'Commit message unavailable'}
                                    </Link>
                                    <p
                                        title={deployment.site}
                                        className="flex min-w-0 nums text-[11.5px] text-fg-muted"
                                    >
                                        <span className="truncate">{deployment.site}</span>
                                        <span className="shrink-0 whitespace-pre">
                                            {' · '}
                                            <Time at={deployment.created_at} mode="short" /> ·{' '}
                                            <Commit row sha={deployment.sha} repo={deployment.repository} />
                                        </span>
                                    </p>
                                </div>
                                <StatusPill tone={tone}>{word}</StatusPill>
                            </li>
                        );
                    })}
                </ul>
            </Card>
        </div>
    );
}

export function ProjectBackups({
    project,
    backups,
    href,
}: {
    project: Project;
    backups: ProjectShowPageProps['backups'];
    href: string;
}) {
    return (
        <Card as="section" aria-labelledby="backups-title">
            <CardHeader
                id="backups-title"
                title="Backups"
                icon="backup"
                actions={
                    <Link href={href} className={more}>
                        See all
                        <span className="sr-only"> backups of {project.name}</span>
                    </Link>
                }
            />
            <CardBody className="grid gap-1 text-ui text-fg-muted">
                <p className="text-fg">{backedUpWords(backups)}</p>
                {backups.unplanned > 0 && <p>{`${plural(backups.unplanned, 'site')} without a schedule.`}</p>}
                {backups.next_run_at && (
                    <p>
                        <Time at={backups.next_run_at} mode="datetime" prefix="Next " />
                    </p>
                )}
            </CardBody>
        </Card>
    );
}

export function ProjectStatusPage({ page, query }: { page: ProjectShowPageProps['status_page']; query: string }) {
    return (
        <Card as="section" aria-labelledby="status-page-title" className="relative">
            <CardHeader
                id="status-page-title"
                title="Status page"
                icon="health"
                actions={
                    page && (
                        <span className="flex items-center gap-1.5 text-fg-2">
                            <Dot tone={page.published ? 'ok' : 'neutral'} />
                            {page.published ? 'Public' : 'Not public'}
                        </span>
                    )
                }
            />
            {page ? (
                <div className="grid gap-1 px-4 pb-4 text-ui text-fg-muted">
                    <Link
                        href={`/status-pages/${page.id}`}
                        className="stretch-link text-fg [overflow-wrap:anywhere] hover:underline"
                    >
                        {page.name}
                    </Link>
                    <p title={page.address} className="truncate">
                        {page.address}
                    </p>
                </div>
            ) : (
                <p className="px-4 pb-4 text-ui text-fg-muted">
                    Show visitors which of these sites are up.{' '}
                    <Link href={'/status-pages/create' + query} className={more}>
                        Create a status page
                    </Link>
                </p>
            )}
        </Card>
    );
}
