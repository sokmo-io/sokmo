import { useState } from 'react';

import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { Banner } from '@/components/FormAlert';
import { useLivePoll } from '@/hooks/useLivePoll';
import { useOnDemand } from '@/hooks/useOnDemand';
import { usePersistentChoice } from '@/hooks/usePersistentChoice';
import type { ServerAnswer } from '@/lib/serverState';
import type { ServerDetail } from '@/types/models';
import type { ServerShowPageProps } from '@/types/pages';

import { Answer } from './Answer';
import type { FixKind } from './FixDialog';
import { DiskCard, LoadAndMemory, NotMeasured, serverRanges } from './Health';
import { ServerDatabases } from './ServerDatabases';
import { ServerSites } from './ServerSites';

/** How the server is, how busy it is, how long the disk lasts, and its sites. */
export function Overview({
    page,
    answer,
    onFix,
}: {
    page: ServerShowPageProps;
    answer: ServerAnswer;
    onFix: (kind: FixKind) => void;
}) {
    const { server, sites, metrics, metrics_week: week, disk, metric_limits: limits, can_manage: manage } = page;
    const available = !server.unreachable_since;
    const [range, setRange] = usePersistentChoice('sokmo:server-range', serverRanges, '24h');
    /** Until someone presses, the disk decides. */
    const [diskOpen, setDiskOpen] = useState<boolean | null>(null);
    const showDisk = diskOpen ?? disk?.almost_full ?? false;
    const wantsWeek = Boolean(metrics) && (range === '7d' || showDisk);
    const { failed, retry } = useOnDemand(wantsWeek ? 'metrics_week' : undefined, !wantsWeek || week !== undefined);
    // A server is measured every 5 minutes; a page that stays open shows each measurement within one.
    useLivePoll(
        !server.switching_agent,
        60_000,
        ['metrics', 'disk', 'updates', ...(wantsWeek ? ['metrics_week'] : [])],
        'pause',
    );
    const history = { week, limits, weekFailed: failed, retryWeek: retry };
    const errors = metrics?.latest.errors ?? [];

    return (
        <>
            <Answer answer={answer} page={page} onFix={onFix} />
            {available && server.role !== 'database' && sites.length === 0 && (
                <NoSites server={server} manage={manage} />
            )}
            {metrics ? (
                <>
                    <LoadAndMemory
                        {...history}
                        metrics={metrics}
                        range={range}
                        setRange={setRange}
                        said={answer.trouble === 'stale' || answer.trouble === 'silent'}
                    />
                    <DiskCard
                        {...history}
                        serverId={server.id}
                        metrics={metrics}
                        disk={disk}
                        manage={manage}
                        open={showDisk}
                        setOpen={setDiskOpen}
                        said={answer.trouble === 'disk'}
                    />
                    {errors.length > 0 && (
                        <Banner title="Some measurements couldn’t be read this time">
                            <ul className="list-disc pl-5 font-mono text-[11.5px] [overflow-wrap:anywhere]">
                                {errors.map((error) => (
                                    <li key={error}>{error}</li>
                                ))}
                            </ul>
                        </Banner>
                    )}
                </>
            ) : (
                available && <NotMeasured />
            )}
            {server.role === 'database' && <ServerDatabases page={page} />}
            {sites.length > 0 && <ServerSites server={server} sites={sites} manage={available && manage} short />}
        </>
    );
}

export function NoSites({ server, manage }: { server: ServerDetail; manage: boolean }) {
    return (
        <EmptyState
            art="sites"
            title="Ready for your first site"
            action={
                manage && <EmptyStateAction href={`/sites/create?server=${server.id}`}>Add a site</EmptyStateAction>
            }
        >
            {manage
                ? 'Choose a repository and a domain to deploy on this server.'
                : 'Ask an owner or admin to add a site to this server.'}
        </EmptyState>
    );
}
