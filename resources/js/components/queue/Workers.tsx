import { Link } from '@inertiajs/react';

import { StatusBadge } from '@/components/Badge';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { isSetUp, withoutWorkers, workerQueues } from '@/lib/queue';
import { siteTabHref } from '@/lib/siteParts';
import { lookFor, processStatus } from '@/lib/status';
import type { HorizonChoice } from '@/types/horizon';
import type { Daemon, SiteDetail } from '@/types/models';
import type { SiteQueue } from '@/types/pages';

/** `shop-example-com-worker@.service` → `…-worker@1.service` up to `@count`. */
function workerInstances(unit: string, count: number): string[] {
    return unit.includes('@.') ? Array.from({ length: count }, (_, i) => unit.replace('@.', `@${i + 1}.`)) : [unit];
}

/** The worker's instances and the queues they take jobs from. */
export function WorkerDetail({
    daemon,
    site,
    states,
    queue,
}: {
    daemon: Daemon;
    site: SiteDetail;
    states?: string[] | null;
    queue: SiteQueue;
}) {
    const instances = workerInstances(daemon.unit_name, site.horizon ? 1 : (site.workers ?? 1));
    const queues = workerQueues(site, queue);
    const jobless = !queue.waits_for_restart && withoutWorkers(queue.driver);
    return (
        <div className="flex flex-col gap-1.5 pl-[18px] text-xs text-fg-muted">
            {states !== undefined ? (
                <ul aria-label="Worker instances" className="flex flex-col gap-2">
                    {instances.map((unit, index) => (
                        <li key={unit} className="flex flex-wrap items-center justify-between gap-2">
                            <code className="text-fg [overflow-wrap:anywhere]">{unit}</code>
                            {states?.[index] ? (
                                <StatusBadge look={lookFor(processStatus, states[index])} />
                            ) : (
                                'State unavailable'
                            )}
                        </li>
                    ))}
                </ul>
            ) : (
                instances.length > 1 && (
                    <ul aria-label="Worker instances" className="flex flex-wrap gap-1.5">
                        {instances.map((unit) => (
                            <li key={unit} title={unit} className="font-mono text-meta text-fg-muted">
                                <span aria-hidden="true">@{unit.split('@')[1]?.replace('.service', '')}</span>
                                <span className="sr-only">{unit}</span>
                            </li>
                        ))}
                    </ul>
                )
            )}
            <p>
                {site.horizon ? (
                    'Laravel Horizon is the choice for this site. Its queues are in config/horizon.php.'
                ) : jobless ? (
                    `Gets no jobs, because QUEUE_CONNECTION is ${queue.driver}.`
                ) : queues ? (
                    <>
                        {site.queues?.length ? 'Queues, first to last: ' : 'Takes jobs from '}
                        <span className="font-mono text-fg [overflow-wrap:anywhere]">{queues.join(' → ')}</span>
                    </>
                ) : null}
            </p>
            {!jobless && !isSetUp(site) && <p>Until the setup is done, the workers can still take others.</p>}
        </div>
    );
}

/** The usual workers, and that an app with Laravel Horizon can have that in their place. */
export function Workers({
    site,
    worker,
    states,
    queue,
    horizon,
    canManage,
    onRestart,
}: {
    site: SiteDetail;
    worker?: Daemon;
    states?: string[] | null;
    queue: SiteQueue;
    horizon?: HorizonChoice | null;
    canManage: boolean;
    onRestart?: () => void;
}) {
    return (
        <Card as="section">
            <CardHeader
                title="Workers"
                icon="worker"
                actions={
                    worker && (
                        <>
                            {canManage && (
                                <Button size="sm" variant="default" href={siteTabHref(site.id, 'settings')}>
                                    Change
                                </Button>
                            )}
                            {onRestart && (
                                <Button size="sm" variant="default" icon="restart" onClick={onRestart}>
                                    Restart
                                </Button>
                            )}
                        </>
                    )
                }
            />
            <div className="pr-4 pb-4">
                {worker ? (
                    <WorkerDetail site={site} daemon={worker} states={states ?? null} queue={queue} />
                ) : (
                    <p className="pl-4 text-fg-muted">No workers configured.</p>
                )}
            </div>
            {horizon?.in_app && (
                <p className="border-t border-line-muted px-4 py-3 text-[12.5px] leading-[18px] text-pretty text-fg-muted">
                    Your app has Laravel Horizon, which can run the workers for you.{' '}
                    <Link href={siteTabHref(site.id, 'settings')} className="text-accent-fg hover:underline">
                        Choose it in Settings
                    </Link>
                </p>
            )}
        </Card>
    );
}
