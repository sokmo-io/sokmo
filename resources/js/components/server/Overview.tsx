import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { Banner } from '@/components/FormAlert';
import { useLivePoll } from '@/hooks/useLivePoll';
import { useOnDemand } from '@/hooks/useOnDemand';
import { usePersistentChoice } from '@/hooks/usePersistentChoice';
import { cn } from '@/lib/cn';
import type { ServerAnswer } from '@/lib/serverState';
import type { ServerDetail } from '@/types/models';
import type { ServerShowPageProps } from '@/types/pages';

import { Answer } from './Answer';
import { carries, Contents, Machine } from './Contents';
import type { FixKind } from './FixDialog';
import { NotMeasured, serverRanges, Usage } from './Health';
import { ServerDatabases } from './ServerDatabases';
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
            'metrics',
            'disk',
            'updates',
            'contents',
            'answer_times',
            'deploys_per_day',
            ...(wantsWeek ? ['metrics_week'] : []),
        ],
        'pause',
    );
    const errors = metrics?.latest.errors ?? [];

    return (
        <>
            <Answer answer={answer} page={page} onFix={onFix} />
            <Machine page={page} />
            {available && server.role !== 'database' && sites.length === 0 && (
                <NoSites server={server} manage={manage} />
            )}
            {/* Two cards of one height; everything after them takes the whole width, so no side is left empty. */}
            <div
                className={cn(
                    'grid grid-cols-1 gap-3.5 *:min-w-0',
                    metrics && carries(page) && 'xl:grid-cols-[minmax(0,1fr)_304px]',
                )}
            >
                {metrics ? (
                    <div className="flex flex-col gap-3.5 *:first:grow">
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
                <Contents page={page} beside={Boolean(metrics)} />
            </div>
            {server.role === 'database' && <ServerDatabases page={page} />}
            {sites.length > 0 && <ServerSites server={server} sites={sites} manage={available && manage} short />}
            {sites.length > 0 && <ServerTrends page={page} />}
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
