import { Link } from '@inertiajs/react';

import { CopyButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { FirstRunEmpty, useFirstRun } from '@/components/FirstRun';
import { Plus } from '@/components/icons';
import { PageHeader } from '@/components/PageHeader';
import { StatusChip } from '@/components/SettingsNav';
import { StatusMark } from '@/components/StatusLed';
import { plural } from '@/lib/format';
import { publicTone } from '@/lib/statusPages';
import { cn } from '@/lib/cn';
import type { StatusPagesIndexPageProps } from '@/types/pages';

export default function StatusPagesIndex({ pages, can_manage, has_sites }: StatusPagesIndexPageProps) {
    const run = useFirstRun();
    return (
        <>
            <PageHeader
                title="Status pages"
                description="Public pages that tell your visitors whether your sites work, without a sign-in."
            />
            {pages.length === 0 && run && !has_sites ? (
                <FirstRunEmpty run={run} art="metrics" title="No status pages yet">
                    A status page shows your sites, so it comes after the first one.
                </FirstRunEmpty>
            ) : pages.length === 0 ? (
                <EmptyState
                    art="metrics"
                    title="No status pages yet"
                    guide={can_manage && 'status-pages'}
                    action={
                        can_manage &&
                        (has_sites ? (
                            <EmptyStateAction href="/status-pages/create">Add a status page</EmptyStateAction>
                        ) : (
                            <EmptyStateAction href="/sites/create">Create a site first</EmptyStateAction>
                        ))
                    }
                >
                    {can_manage
                        ? 'Choose the sites to show and share one link. Uptime and outages come from the checks Sokmo already makes every minute.'
                        : 'Ask an owner or admin to add one.'}
                </EmptyState>
            ) : (
                <Card as="section" aria-labelledby="pages-title">
                    <CardHeader
                        id="pages-title"
                        title="Pages"
                        icon="health"
                        className="max-sm:mb-0!"
                        description={plural(pages.length, 'page')}
                        actions={
                            can_manage && (
                                <Button size="sm" icon={Plus} href="/status-pages/create">
                                    Add a status page
                                </Button>
                            )
                        }
                    />
                    <ul className="flex flex-col px-2 pb-2">
                        {pages.map((page) => (
                            <li
                                key={page.id}
                                className={cn(
                                    'relative flex flex-wrap items-center gap-x-4 gap-y-2 rounded-md px-2 py-3 hover:bg-hover [&+&]:before:absolute [&+&]:before:inset-x-2 [&+&]:before:top-0 [&+&]:before:h-px [&+&]:before:bg-line',
                                    'max-sm:flex-nowrap max-sm:gap-x-3 max-sm:py-2.5',
                                )}
                            >
                                <div className="flex min-w-0 flex-[1_1_240px] flex-col gap-1 max-sm:gap-0.5">
                                    <h3
                                        title={page.name}
                                        className="text-[12.5px] font-semibold [overflow-wrap:anywhere] max-sm:truncate max-sm:text-[14px] max-sm:leading-5 max-sm:font-medium"
                                    >
                                        <Link
                                            href={`/status-pages/${page.id}`}
                                            className="after:absolute after:inset-0 after:rounded-md hover:text-accent-fg"
                                        >
                                            {page.name}
                                        </Link>
                                    </h3>
                                    <p className="flex items-center gap-1.5 text-[12px] text-fg-2">
                                        <StatusMark tone={publicTone[page.state]} size={9} />
                                        <span
                                            title={page.headline}
                                            className="min-w-0 [overflow-wrap:anywhere] max-sm:truncate"
                                        >
                                            {page.headline}
                                        </span>
                                        <span className="shrink-0 text-fg-subtle">· {plural(page.sites, 'site')}</span>
                                    </p>
                                </div>
                                <div className="flex items-center gap-2">
                                    <StatusChip tone={page.published ? 'ok' : 'muted'}>
                                        {page.published ? 'published' : 'not published'}
                                    </StatusChip>
                                    {page.published && (
                                        // On a phone the page itself has it.
                                        <span className="relative z-1 max-sm:hidden">
                                            <CopyButton
                                                size="sm"
                                                value={page.url}
                                                label="Copy link"
                                                aria-label={`Copy the link of ${page.name}`}
                                            />
                                        </span>
                                    )}
                                </div>
                            </li>
                        ))}
                    </ul>
                </Card>
            )}
        </>
    );
}
