import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { Banner } from '@/components/FormAlert';
import { useLivePoll } from '@/hooks/useLivePoll';
import { useOnDemand } from '@/hooks/useOnDemand';
import { usePersistentChoice } from '@/hooks/usePersistentChoice';
import type { ServerAnswer } from '@/lib/serverState';
import type { ServerDetail } from '@/types/models';
import type { ServerShowPageProps } from '@/types/pages';

import { Answer, guideFor } from './Answer';
import { AboutServer } from './Contents';
import type { FixKind } from './FixDialog';
import { NotMeasured, serverRanges, Usage } from './Health';
import { FirstDatabases } from './ServerDatabases';
import { ServerSites } from './ServerSites';
import { ServerTrends } from './ServerTrends';

/** How the server is, how busy and how full it is, and its sites. */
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
    const wantsWeek = Boolean(metrics) && range === '7d';
    const { failed, retry } = useOnDemand(wantsWeek ? 'metrics_week' : undefined, !wantsWeek || week !== undefined);
    // A server is measured every 5 minutes; a page that stays open shows each measurement within one.
    useLivePoll(
        !server.switching_agent,
        60_000,
        [
            // Whether it answers. It has to come with the outage: the sentence at the top uses both.
            'server',
            'metrics',
            'reading',
            'disk',
            'stopped',
            'unchecked_databases',
            'outage',
            'updates',
            'contents',
            'answer_times',
            'deploys_per_day',
            // No event says that a site went down or that the checks stopped.
            'sites',
            'lists',
            'fleet',
            ...(wantsWeek ? ['metrics_week'] : []),
        ],
        'pause',
    );
    const errors = metrics?.latest.errors ?? [];
    // Without charts they stand beside the facts, where the charts would be.
    const lists = (
        <>
            {server.role === 'database' && <FirstDatabases page={page} />}
            {sites.length > 0 && <ServerSites server={server} sites={sites} manage={available && manage} short />}
        </>
    );

    return (
        <>
            {/* Two columns that start and end together; what comes after them takes the whole width. */}
            <div className="grid grid-cols-1 gap-3.5 *:min-w-0 xl:grid-cols-[minmax(0,1fr)_304px]">
                <div className="flex flex-col gap-3.5">
                    <Answer answer={answer} page={page} onFix={onFix} />
                    {available && server.role !== 'database' && sites.length === 0 && (
                        <NoSites server={server} manage={manage} guide={!answer.trouble || !guideFor[answer.trouble]} />
                    )}
                    {metrics ? (
                        <div className="flex grow flex-col gap-3.5 *:first:grow">
                            <Usage
                                serverId={server.id}
                                metrics={metrics}
                                disk={disk}
                                week={week}
                                limits={limits}
                                manage={manage}
                                range={range}
                                setRange={setRange}
                                weekFailed={failed}
                                retryWeek={retry}
                                said={
                                    answer.trouble === 'stale' || answer.trouble === 'silent'
                                        ? 'old'
                                        : answer.trouble === 'disk'
                                          ? 'disk'
                                          : null
                                }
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
                        </div>
                    ) : (
                        available && <NotMeasured />
                    )}
                    {!metrics && lists}
                </div>
                <AboutServer page={page} tall={Boolean(metrics) || sites.length <= 3} />
            </div>
            {metrics && lists}
            {sites.length > 0 && <ServerTrends page={page} />}
        </>
    );
}

export function NoSites({
    server,
    manage,
    guide = true,
}: {
    server: ServerDetail;
    manage: boolean;
    /** Off while the page has the guide for a problem. */
    guide?: boolean;
}) {
    if (server.new_sites === false) {
        return (
            <EmptyState
                art="servers"
                title="This server only runs Sokmo"
                action={
                    manage && (
                        <EmptyStateAction href={`/servers/${server.id}/settings`}>
                            Open server settings
                        </EmptyStateAction>
                    )
                }
            >
                New sites are turned off. {!manage && 'Ask an owner or admin to turn them on.'}
            </EmptyState>
        );
    }
    return (
        <EmptyState
            art="sites"
            title="Ready for your first site"
            guide={manage && guide && 'create-site'}
            action={
                manage && <EmptyStateAction href={`/sites/create?server=${server.id}`}>Create a site</EmptyStateAction>
            }
        >
            {manage
                ? 'Choose a repository and a domain to deploy on this server.'
                : 'Ask an owner or admin to add a site to this server.'}
        </EmptyState>
    );
}
