import { Button } from '@/components/Button';
import { AnswerHead, Card } from '@/components/Card';
import { CommandText } from '@/components/CommandBox';
import type { IconSource } from '@/components/Icon';
import { Check, Warning } from '@/components/icons';
import { Skeleton } from '@/components/Skeleton';
import { IconTile, type IconTone } from '@/components/Tile';
import { cn } from '@/lib/cn';
import { queueWords, withoutWorkers } from '@/lib/queue';
import { queueNews, type QueueLead, type QueueNews, type QueueSeen } from '@/lib/queueHealth';
import { siteTabHref } from '@/lib/siteParts';
import type { SiteDetail } from '@/types/models';
import type { SiteQueue } from '@/types/pages';

import { JobWay } from './JobWay';

const edges: Partial<Record<QueueNews['tone'], string>> = { warn: 'border-attention-line', bad: 'border-danger-line' };
const marks: Record<QueueNews['tone'], { icon: IconSource; tone: IconTone }> = {
    ok: { icon: Check, tone: 'ok' },
    warn: { icon: Warning, tone: 'warn' },
    bad: { icon: Warning, tone: 'bad' },
    busy: { icon: 'worker', tone: 'busy' },
    neutral: { icon: 'worker', tone: 'plain' },
};

/** Whether the jobs are done, the one thing that helps, and the way of a job as a picture. */
export function QueueAnswer({
    seen,
    canManage,
    onRestart,
}: {
    seen: QueueSeen;
    canManage: boolean;
    /** Asks before it restarts the workers. Missing when nobody can do it now. */
    onRestart?: () => void;
}) {
    const { site, queue } = seen;
    const news = queueNews(seen);
    const mark = marks[news?.tone ?? 'neutral'];
    return (
        <Card as="section" aria-labelledby="queue-answer" className={cn(news && edges[news.tone])}>
            <AnswerHead
                id="queue-answer"
                role="status"
                className="px-4 py-4"
                tile={<IconTile size="lg" {...mark} />}
                title={
                    news?.title ?? (
                        <>
                            <span className="sr-only">Reading queues…</span>
                            <Skeleton className="w-52" />
                        </>
                    )
                }
                aside={news?.lead && <Lead lead={news.lead} site={site} canManage={canManage} onRestart={onRestart} />}
            >
                <p className="text-[12.5px] leading-[18px] text-pretty [overflow-wrap:anywhere] text-fg-2">
                    {news ? news.text : <Skeleton className="w-72" />}
                    {news?.command && (
                        <>
                            {' '}
                            <code>
                                <CommandText value={news.command} />
                            </code>
                        </>
                    )}
                </p>
            </AnswerHead>
            {(queue.waits_for_restart || !withoutWorkers(queue.driver)) && <JobWay seen={seen} />}
            <WhereJobsGo site={site} queue={queue} said={news?.title} linked={news?.lead === 'environment'} />
        </Card>
    );
}

const leads: Record<
    Exclude<QueueLead, 'restart' | 'failed'>,
    { words: string; to: 'settings' | 'environment' | 'logs'; query?: string }
> = {
    queues: { words: 'Change the queues', to: 'settings' },
    environment: { words: 'Open Environment', to: 'environment' },
    log: { words: 'Open the log', to: 'logs', query: '?source=worker' },
};

function Lead({
    lead,
    site,
    canManage,
    onRestart,
}: {
    lead: QueueLead;
    site: SiteDetail;
    canManage: boolean;
    onRestart?: () => void;
}) {
    if (lead === 'restart')
        return onRestart ? (
            <Button icon="restart" variant="default" onClick={onRestart}>
                Restart the workers
            </Button>
        ) : null;
    if (lead === 'failed')
        return (
            <Button
                variant="default"
                onClick={() => document.getElementById('failed-title')?.scrollIntoView({ block: 'start' })}
            >
                See the failed jobs
            </Button>
        );
    if (lead === 'queues' && !canManage) return null;
    const { words, to, query = '' } = leads[lead];
    return (
        <Button variant="default" href={siteTabHref(site.id, to) + query}>
            {words}
        </Button>
    );
}

/** The connection of the app, in a quiet line. `said` and `linked`: what stands above is not there twice. */
export function WhereJobsGo({
    site,
    queue,
    said,
    linked = false,
}: {
    site: SiteDetail;
    queue: SiteQueue;
    said?: string;
    linked?: boolean;
}) {
    const { title, note } = queueWords(queue);
    const counted = queue.in_site_redis && !queue.waits_for_restart;
    const told = said === `${title}.`;
    return (
        <div className="flex flex-wrap items-center gap-x-4 gap-y-2 border-t border-line-muted px-4 py-2.5">
            <p className="flex min-w-0 flex-[1_1_12rem] flex-wrap gap-x-2 text-[12px] leading-[18px] text-fg-muted">
                {!told && (
                    <span className="min-w-0 [overflow-wrap:anywhere]">{note ? `${title}. ${note}` : title}</span>
                )}
                {queue.connection && (
                    <code className="[overflow-wrap:anywhere]">QUEUE_CONNECTION={queue.connection}</code>
                )}
            </p>
            {(counted || !linked) && (
                <Button size="sm" variant="default" href={siteTabHref(site.id, counted ? 'redis' : 'environment')}>
                    {counted ? 'Open Redis' : 'Environment'}
                </Button>
            )}
        </div>
    );
}
