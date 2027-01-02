import { router } from '@inertiajs/react';
import { useEffect, useRef } from 'react';

import { Card } from '@/components/Card';
import { Banner, FormAlert } from '@/components/FormAlert';
import { HorizonCard } from '@/components/horizon/HorizonCard';
import { FailedJobs } from '@/components/queue/FailedJobs';
import { JobsByQueue } from '@/components/queue/JobsByQueue';
import { QueueAnswer, WhereJobsGo } from '@/components/queue/QueueAnswer';
import { useQueueActions } from '@/components/queue/useQueueActions';
import { Workers } from '@/components/queue/Workers';
import { useLivePoll } from '@/hooks/useLivePoll';
import { TABLE_LOCKED } from '@/lib/databaseChoice';
import { takenByWorkers, USUAL_QUEUE, waitsInDatabase, withoutWorkers } from '@/lib/queue';
import { jobsNow, type QueueSeen } from '@/lib/queueHealth';
import type { HorizonChoice, HorizonNow } from '@/types/horizon';
import type { Daemon, SiteDetail } from '@/types/models';
import type { Locked, QueueStatus, SiteQueue } from '@/types/pages';

// The tab already has the worker unit. Only its live states need another reading.
const queueProps = ['queue', 'queue_status', 'worker_states', 'horizon', 'horizon_now', 'site', 'can_deploy'];

interface QueueProps {
    site: SiteDetail;
    worker?: Daemon;
    states?: string[] | null;
    queue?: SiteQueue;
    status?: QueueStatus | Locked | null;
    horizon?: HorizonChoice | null;
    horizonNow?: HorizonNow | null;
    canDeploy: boolean;
    canManage?: boolean;
    /** Asks before it restarts the workers. Missing when nobody can do it now. */
    onRestart?: () => void;
    restartError?: string | null;
}

export function QueuePanel(props: QueueProps) {
    const { site, worker, queue = USUAL_QUEUE, status, states, horizon, horizonNow, canDeploy, canManage } = props;
    const seen: QueueSeen = { site, queue, status, states, horizonNow };
    const byHorizon = Boolean(site.horizon || horizonNow?.there);
    const actions = useQueueActions(site.id, queueProps);
    // The answer to another action, such as a restart, comes without what only this page asks for.
    const unread = status === undefined;
    const previous = useRef<{ id: string; unread: boolean } | null>(null);
    useEffect(() => {
        const last = previous.current;
        previous.current = { id: site.id, unread };
        if (last?.id !== site.id || (unread && !last.unread)) router.reload({ only: queueProps });
    }, [site.id, unread]);
    useLivePoll(!actions.busy, 15000, queueProps);

    return (
        <div className="flex min-w-0 flex-col gap-3.5 text-ui tabular-nums">
            {byHorizon ? (
                <>
                    <HorizonCard site={site} choice={horizon} now={horizonNow} />
                    <Card as="section" className="[&>div]:border-t-0">
                        <WhereJobsGo site={site} queue={queue} />
                    </Card>
                </>
            ) : (
                <QueueAnswer seen={seen} canManage={canManage === true} onRestart={props.onRestart} />
            )}
            <FormAlert title="Restart failed" messages={[props.restartError]} />
            <FormAlert messages={[actions.error]} />
            <NoTables seen={seen} byHorizon={byHorizon} />
            {status && status !== 'locked' && (
                <>
                    <Queues seen={seen} status={status} />
                    {status.failed.length > 0 && (
                        <FailedJobs
                            status={status}
                            taken={takenByWorkers(seen)}
                            canDeploy={canDeploy}
                            actions={actions}
                        />
                    )}
                </>
            )}
            {/* Together with the numbers, so that nothing on the page moves. */}
            {!byHorizon && (states !== undefined || !unread) && (
                <Workers
                    site={site}
                    worker={worker}
                    states={states}
                    queue={queue}
                    horizon={horizon}
                    canManage={canManage === true}
                    onRestart={props.onRestart}
                />
            )}
        </div>
    );
}

/** One row for each queue, when the picture above does not say all of it. */
function Queues({ seen, status }: { seen: QueueSeen; status: QueueStatus }) {
    const inDatabase = waitsInDatabase(seen.queue);
    const { from } = takenByWorkers(seen);
    const jobs = jobsNow(seen);
    if (!jobs) return null;
    const rows = status.queues.filter((row) => inDatabase || row.pending + row.reserved > 0);
    if (rows.length < (inDatabase ? 2 : 1)) return null;
    return (
        <JobsByQueue
            rows={rows}
            title={inDatabase ? 'Jobs by queue' : from ? 'Left in the database' : 'Jobs in the database'}
            description={!inDatabase && from ? 'The workers do not take these.' : undefined}
            nobodyTakes={inDatabase ? jobs.untaken.map((row) => row.queue) : []}
        />
    );
}

/** Why no failed jobs are listed, when the jobs themselves are somewhere else and the answer above is about them. */
function NoTables({ seen: { site, queue, status }, byHorizon }: { seen: QueueSeen; byHorizon: boolean }) {
    if (byHorizon && (status === null || status === 'locked'))
        return (
            <Banner role="status" tone="warning">
                {status ? TABLE_LOCKED : 'Queue status is unavailable. Check site setup and the server connection.'}
            </Banner>
        );
    if (!status || status === 'locked' || waitsInDatabase(queue)) return null;
    // Without a worker nothing writes into the tables.
    if (!queue.waits_for_restart && withoutWorkers(queue.driver)) return null;
    if (status.state === 'unsupported')
        return (
            <Banner tone="info">
                This site has no database that Sokmo can look into, so its jobs are not listed here.
            </Banner>
        );
    if (status.state !== 'missing' || status.failed_store !== 'here') return null;
    if (!status.missing_tables?.length)
        return (
            <Banner tone="info" title="Sokmo cannot tell which queue tables are there">
                To look, the server of the database needs sokmo-agent 0.17.0.
            </Banner>
        );
    return (
        <Banner tone="info" title="Failed jobs need the queue tables. Run the migrations.">
            Include the queue tables in your migrations and deploy, or run{' '}
            <code>{site.runtime === 'php' ? 'php artisan' : `./${site.binary_name}`} migrate --force</code> in the
            current release.
        </Banner>
    );
}
