import { Link, router } from '@inertiajs/react';
import { useEffect, useState, type ReactNode } from 'react';

import { PlainSummary } from '@/components/PlainSummary';
import { ConfirmButton } from '@/components/Actions';
import { StatusBadge } from '@/components/Badge';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Cell, columnsFrom, DataTable, Row, type Column } from '@/components/DataTable';
import { Banner } from '@/components/FormAlert';
import { HorizonCard } from '@/components/horizon/HorizonCard';
import { SettingRow } from '@/components/PhoneRows';
import { Skeleton } from '@/components/Skeleton';
import { Time } from '@/components/Time';
import { Unknown } from '@/components/Unknown';
import { formatDuration, formatNumber } from '@/lib/format';
import { useLivePoll } from '@/hooks/useLivePoll';
import { useTableSort } from '@/hooks/useTableSort';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { sortRows, UNSORTED } from '@/lib/sort';
import { TABLE_LOCKED } from '@/lib/databaseChoice';
import { queueWords, USUAL_QUEUE, withoutWorkers } from '@/lib/queue';
import { siteTabHref } from '@/lib/siteParts';
import { lookFor, processStatus } from '@/lib/status';
import type { HorizonChoice, HorizonNow } from '@/types/horizon';
import { usualWorkers } from '@/lib/horizon';
import type { Daemon, SiteDetail } from '@/types/models';
import type { Locked, QueueStatus, SiteQueue } from '@/types/pages';

/** `shop-example-com-worker@.service` → `…-worker@1.service` up to `@count`. */
function workerInstances(unit: string, count: number): string[] {
    return unit.includes('@.') ? Array.from({ length: count }, (_, i) => unit.replace('@.', `@${i + 1}.`)) : [unit];
}

/** The settings are saved before the server gets them, so what they say about the workers can be wrong until then. */
const isSetUp = (site: SiteDetail) => (site.setup_status ?? 'ok') === 'ok' && !site.setup_waiting;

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
    const queues = site.queues ?? [];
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
                ) : queues.length === 0 ? (
                    'Takes jobs from the default queue.'
                ) : (
                    <>
                        Queues, first to last:{' '}
                        <span className="font-mono text-fg [overflow-wrap:anywhere]">{queues.join(' → ')}</span>
                    </>
                )}
            </p>
            {!jobless && !isSetUp(site) && <p>Until the setup is done, the workers can still take others.</p>}
        </div>
    );
}

type QueueRow = QueueStatus['queues'][number];
type FailedJob = QueueStatus['failed'][number];

const queueColumns: Array<Column<QueueRow>> = [
    { key: 'queue', label: 'Queue', width: 'minmax(0, 1fr)', value: (row) => row.queue },
    { key: 'pending', label: 'Pending', width: '5.5rem', align: 'right', value: (row) => row.pending },
    { key: 'oldest', label: 'Oldest', width: '5.5rem', align: 'right', value: (row) => row.oldest_seconds },
    { key: 'running', label: 'Running', width: '5.5rem', align: 'right', value: (row) => row.reserved },
    { key: 'failed', label: 'Failed', width: '5.5rem', align: 'right', value: (row) => row.failed },
];

// The server sends the latest 50, so the heads do not sort: a sort would leave out the older ones.
const failedColumns: Array<Column<FailedJob>> = [
    { key: 'job', label: 'Job', width: 'minmax(0, 1fr)' },
    { key: 'queue', label: 'Queue', width: 'minmax(8rem, 0.5fr)' },
    { key: 'when', label: 'Failed at', width: '8.5rem' },
    { key: 'actions', label: 'Actions', width: '8.5rem', quiet: true },
    // Its cell takes a line of its own under the others.
    { key: 'error', label: 'Error', width: '', className: 'sr-only absolute!' },
];

const queueRow = cn(
    'items-center py-2.5 @max-[36rem]:grid @max-[36rem]:grid-cols-2 @max-[36rem]:gap-y-1.5',
    columnsFrom['36rem'],
);

const queueProps = [
    'queue',
    'queue_status',
    'worker_states',
    'horizon',
    'horizon_now',
    'daemons',
    'site',
    'can_deploy',
];

interface QueueProps {
    site: SiteDetail;
    worker?: Daemon;
    states?: string[] | null;
    queue?: SiteQueue;
    status?: QueueStatus | Locked | null;
    horizon?: HorizonChoice | null;
    horizonNow?: HorizonNow | null;
    canDeploy: boolean;
}

export function QueuePanel(props: QueueProps) {
    const { site, queue = USUAL_QUEUE, status: read, horizon, horizonNow, canDeploy } = props;
    const locked = read === 'locked';
    const status = locked ? null : read;
    const unread = locked ? TABLE_LOCKED : 'Queue status is unavailable. Check site setup and the server connection.';
    // What the environment says is not what runs before the restart.
    const settled = !queue.waits_for_restart;
    const inDatabase = settled && queue.driver === 'database';
    const workers = !settled || withoutWorkers(queue.driver) === null;
    // The connection that the workers read. Unknown for the app's own ones and for a failover.
    const readsFrom = !settled || queue.driver === 'failover' || queue.driver === 'other' ? null : queue.connection;
    const reads =
        usualWorkers(site, horizonNow) && readsFrom && isSetUp(site) && site.queues?.length ? site.queues : null;
    /** What no worker reads any more: the connection of a failed job, or its queue. */
    const strayFrom = ({ connection, queue: name }: Pick<FailedJob, 'connection' | 'queue'>) => {
        if (readsFrom && connection && connection !== readsFrom) return connection;
        // PHP records the whole address of a queue in Amazon SQS, and an app can add to the name.
        return reads && !name.includes('/') && !reads.includes(name) ? `queue ${name}` : undefined;
    };
    const strays = [...new Set((status?.origins ?? status?.failed ?? []).flatMap((job) => strayFrom(job) ?? []))];
    // With more than the latest 50, an older agent does not say where the others came from.
    const othersUnknown = !status?.origins && status?.failed.length === 50;
    const waiting = (status?.queues ?? []).filter((row) => inDatabase || row.pending + row.reserved > 0);
    const noTable = (name: string) => status?.state === 'ready' && status.missing_tables?.includes(name);
    const store = status?.failed_store;
    // Sokmo changes a failed job with the app's own command, which works where the app keeps them.
    const canChange = canDeploy && store === 'here';
    // Without the tables there is nothing to tell when the app would not write into them.
    const hidden =
        status?.state === 'missing'
            ? !inDatabase && (!workers || store !== 'here')
            : status?.state === 'unsupported' && !workers;
    const [running, setRunning] = useState<string | null>(null);
    const busy = running !== null;
    const roomy = useRoomy();
    const [error, setError] = useState<string>();
    const [sorting, setSorting] = useTableSort('sokmo:queues-sort', queueColumns);
    useEffect(() => {
        router.reload({ only: queueProps });
    }, [site.id]);
    useLivePoll(!busy, 15000, queueProps);

    function run(action: 'retry' | 'retry_all' | 'forget' | 'flush', job_id?: string) {
        if (busy) return;
        setError(undefined);
        setRunning(`${action} ${job_id ?? ''}`);
        router.post(
            `/sites/${site.id}/queue`,
            { action, job_id },
            {
                only: queueProps,
                preserveScroll: true,
                onError: (errors) => setError(errors.queue ?? errors.job_id ?? 'Could not update the queue.'),
                onFinish: () => setRunning(null),
            },
        );
    }

    const jobActions = (job: FailedJob) =>
        canChange &&
        job.job_id && (
            <>
                <Button
                    size="sm"
                    variant="default"
                    disabled={busy && running !== `retry ${job.job_id}`}
                    loading={running === `retry ${job.job_id}`}
                    onClick={() => run('retry', job.job_id)}
                >
                    Retry
                </Button>
                <Button
                    size="sm"
                    variant="danger"
                    disabled={busy && running !== `forget ${job.job_id}`}
                    loading={running === `forget ${job.job_id}`}
                    onClick={() => run('forget', job.job_id)}
                >
                    Delete
                </Button>
            </>
        );

    return (
        <div className="flex min-w-0 flex-col gap-3.5 text-ui tabular-nums">
            <WhereJobsGo site={site} queue={queue} />
            {site.horizon || horizonNow?.there ? (
                <HorizonCard site={site} choice={horizon} now={horizonNow} />
            ) : (
                <Workers {...props} queue={queue} />
            )}
            {error && <Banner tone="danger">{error}</Banner>}
            {status === undefined ? (
                workers && (
                    <QueuesLoading queues={!inDatabase ? null : site.queues?.length ? site.queues : ['default']} />
                )
            ) : status === null ? (
                !workers ? null : roomy ? (
                    <p role="status" className="text-fg-muted">
                        {unread}
                    </p>
                ) : (
                    <Banner role="status" tone="warning">
                        {unread}
                    </Banner>
                )
            ) : hidden ? null : status.state === 'unsupported' ? (
                <Banner tone="info">
                    This site has no database that Sokmo can look into, so its jobs are not listed here.
                </Banner>
            ) : status.state === 'missing' && !status.missing_tables?.length ? (
                <Banner tone="info" title="Sokmo cannot tell which queue tables are there">
                    To look, the server of the database needs sokmo-agent 0.17.0.
                </Banner>
            ) : status.state === 'missing' ? (
                <Banner
                    tone="info"
                    title={
                        inDatabase
                            ? 'This app has no queue tables. Run its migrations.'
                            : 'Failed jobs need the queue tables. Run the migrations.'
                    }
                >
                    Include the queue tables in your migrations and deploy, or run{' '}
                    <code>{site.runtime === 'php' ? 'php artisan' : `./${site.binary_name}`} migrate --force</code> in
                    the current release.
                </Banner>
            ) : (
                <>
                    {inDatabase && noTable('jobs') && (
                        <Banner tone="info" title="This app has no table for its jobs. Run its migrations." />
                    )}
                    {((inDatabase && !noTable('jobs')) || waiting.length > 0) && (
                        <Card as="section">
                            <CardHeader
                                id="queues-title"
                                icon="worker"
                                title={
                                    inDatabase
                                        ? 'Jobs by queue'
                                        : readsFrom
                                          ? 'Left in the database'
                                          : 'Jobs in the database'
                                }
                                description={!inDatabase && readsFrom ? 'The workers do not take these.' : undefined}
                            />
                            {waiting.length === 0 ? (
                                <p className="px-4 pb-4 text-fg-muted">No jobs in any queue.</p>
                            ) : (
                                <DataTable
                                    labelledBy="queues-title"
                                    columns={queueColumns}
                                    stack="36rem"
                                    sorting={sorting}
                                    onSort={waiting.length > 1 ? setSorting : undefined}
                                >
                                    {sortRows(waiting, queueColumns, sorting).map((row) => (
                                        <Row key={row.queue} className={queueRow}>
                                            <Cell head className="@max-[36rem]:col-span-2">
                                                <code className="[overflow-wrap:anywhere]">{row.queue}</code>
                                            </Cell>
                                            <Count label="Pending" value={row.pending} />
                                            <Count
                                                label="Oldest"
                                                value={
                                                    row.oldest_seconds === null ? (
                                                        <Unknown label="No jobs waiting" />
                                                    ) : (
                                                        formatDuration(row.oldest_seconds * 1000)
                                                    )
                                                }
                                            />
                                            <Count label="Running" value={row.reserved} />
                                            <Count label="Failed" value={row.failed} />
                                        </Row>
                                    ))}
                                </DataTable>
                            )}
                        </Card>
                    )}
                    {(workers || status.failed.length > 0) && (
                        <Card as="section">
                            <CardHeader
                                id="failed-title"
                                icon="worker"
                                title="Failed jobs"
                                description={status.failed.length === 50 ? 'Latest 50' : undefined}
                                actions={
                                    canChange &&
                                    status.failed.length > 0 && (
                                        <>
                                            <ConfirmButton
                                                size="sm"
                                                question="Retry all failed jobs?"
                                                description={`The app will requeue every failed job, including those outside this list.${
                                                    strays.length > 0
                                                        ? ` No worker takes those from ${strays.join(', ')}.`
                                                        : othersUnknown
                                                          ? ' Sokmo cannot tell where the older ones go back to.'
                                                          : ''
                                                }`}
                                                confirmLabel="Retry all"
                                                disabled={busy}
                                                onConfirm={() => run('retry_all')}
                                            >
                                                Retry all
                                            </ConfirmButton>
                                            <ConfirmButton
                                                size="sm"
                                                variant="danger"
                                                question="Delete all failed jobs?"
                                                description="This permanently removes every failure, including those outside this list."
                                                confirmLabel="Delete all failed"
                                                disabled={busy}
                                                onConfirm={() => run('flush')}
                                            >
                                                Delete all failed
                                            </ConfirmButton>
                                        </>
                                    )
                                }
                            />
                            {status.failed.length > 0 && store !== 'here' && (
                                <p className="px-4 pb-3 text-xs text-fg-muted">
                                    {store === 'elsewhere'
                                        ? 'This app keeps its failed jobs elsewhere now. Sokmo does not change these.'
                                        : 'The app may keep its failed jobs elsewhere now, so Sokmo does not change these.'}
                                </p>
                            )}
                            {strays.length > 0 && (
                                <p className="px-4 pb-3 text-xs text-fg-muted">
                                    No worker takes jobs from <code>{strays.join(', ')}</code> now.
                                    {store === 'here' && ' Retry sends them back there.'}
                                </p>
                            )}
                            {status.failed.length === 0 ? (
                                <p className="px-4 pb-4 text-fg-muted">
                                    {store === 'elsewhere'
                                        ? 'This app keeps its failed jobs elsewhere.'
                                        : store !== 'here'
                                          ? 'None in this database. The app may keep its failed jobs elsewhere.'
                                          : noTable('failed_jobs')
                                            ? 'This app has no table for its failed jobs. Run its migrations.'
                                            : 'No failed jobs.'}
                                </p>
                            ) : !roomy ? (
                                <ul className="divide-y divide-line-muted">
                                    {status.failed.map((job, index) => (
                                        <li key={job.job_id || index}>
                                            <SettingRow
                                                mono="name"
                                                name={job.name}
                                                note={job.error.split(/\r?\n/, 1)[0]}
                                                bad
                                                about={
                                                    <>
                                                        Queue {job.queue}
                                                        {strayFrom(job) && ` from ${strayFrom(job)}`} ·{' '}
                                                        <Time at={job.failed_at} mode="date" />
                                                    </>
                                                }
                                            >
                                                <pre className="max-h-72 overflow-y-auto rounded-md bg-subtle p-3 text-xs whitespace-pre-wrap [overflow-wrap:anywhere]">
                                                    {job.error || 'No error text.'}
                                                </pre>
                                                <div className="flex justify-end gap-2">{jobActions(job)}</div>
                                            </SettingRow>
                                        </li>
                                    ))}
                                </ul>
                            ) : (
                                <DataTable labelledBy="failed-title" columns={failedColumns} stack="44rem">
                                    {status.failed.map((job, index) => (
                                        <Row
                                            key={job.job_id || index}
                                            className={cn(
                                                'items-center gap-y-1 py-3 @max-[44rem]:flex @max-[44rem]:flex-wrap',
                                                columnsFrom['44rem'],
                                            )}
                                        >
                                            <Cell head className="[overflow-wrap:anywhere] @max-[44rem]:w-full">
                                                <code>{job.name}</code>
                                            </Cell>
                                            <Cell className="text-fg-muted [overflow-wrap:anywhere]">
                                                {job.queue}
                                                {strayFrom(job) && (
                                                    <span className="block text-xs">from {strayFrom(job)}</span>
                                                )}
                                            </Cell>
                                            <Cell className="text-xs text-fg-muted">
                                                <Time at={job.failed_at} mode="date" />
                                            </Cell>
                                            <Cell className="flex justify-end gap-2 @max-[44rem]:order-1 @max-[44rem]:w-full @max-[44rem]:justify-start @max-[44rem]:empty:hidden">
                                                {jobActions(job)}
                                            </Cell>
                                            <Cell className="col-span-full @max-[44rem]:w-full">
                                                <details className="group/plain text-xs [overflow-wrap:anywhere]">
                                                    <PlainSummary className="text-danger-fg hover:text-danger-fg">
                                                        {job.error.split(/\r?\n/, 1)[0] || 'Show error'}
                                                    </PlainSummary>
                                                    <pre className="mt-2 max-h-72 overflow-y-auto rounded-md bg-subtle p-3 whitespace-pre-wrap">
                                                        {job.error}
                                                    </pre>
                                                </details>
                                            </Cell>
                                        </Row>
                                    ))}
                                </DataTable>
                            )}
                        </Card>
                    )}
                </>
            )}
        </div>
    );
}

/** The usual workers, and that an app with Laravel Horizon can have that in their place. */
function Workers({
    site,
    worker,
    states,
    queue,
    horizon,
}: Pick<QueueProps, 'site' | 'worker' | 'states' | 'horizon'> & { queue: SiteQueue }) {
    return (
        <Card as="section">
            <CardHeader title="Workers" icon="worker" description="Updates every 15 seconds" />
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

/** The connection of the app, and what that means for its jobs. */
function WhereJobsGo({ site, queue }: { site: SiteDetail; queue: SiteQueue }) {
    const { title, note } = queueWords(queue);
    const counted = queue.in_site_redis && !queue.waits_for_restart;
    return (
        <Card as="section">
            <CardHeader
                icon="worker"
                title={title}
                under={
                    <span className="flex flex-wrap gap-x-3">
                        {queue.connection && (
                            <code className="[overflow-wrap:anywhere]">QUEUE_CONNECTION={queue.connection}</code>
                        )}
                        {note && <span>{note}</span>}
                    </span>
                }
                actions={
                    <Button size="sm" variant="default" href={siteTabHref(site.id, counted ? 'redis' : 'environment')}>
                        {counted ? 'Open Redis' : 'Environment'}
                    </Button>
                }
            />
        </Card>
    );
}

/**
 * The two cards as they usually are: a row for each queue the workers take, and no failed jobs. Null: the jobs wait
 * outside the database, and only the failed ones come.
 */
function QueuesLoading({ queues }: { queues: string[] | null }) {
    const bar = <Skeleton className="w-6" />;
    return (
        <>
            <p role="status" className="sr-only">
                Reading queues…
            </p>
            {queues && (
                <Card as="section">
                    <CardHeader id="queues-title" icon="worker" title="Jobs by queue" />
                    <DataTable
                        labelledBy="queues-title"
                        columns={queueColumns}
                        stack="36rem"
                        sorting={UNSORTED}
                        onSort={queues.length > 1 ? () => {} : undefined}
                    >
                        {queues.map((queue) => (
                            <Row key={queue} className={queueRow}>
                                <Cell head className="@max-[36rem]:col-span-2">
                                    <code className="[overflow-wrap:anywhere]">{queue}</code>
                                </Cell>
                                <Count label="Pending" value={bar} />
                                <Count label="Oldest" value={bar} />
                                <Count label="Running" value={bar} />
                                <Count label="Failed" value={bar} />
                            </Row>
                        ))}
                    </DataTable>
                </Card>
            )}
            <Card as="section">
                <CardHeader icon="worker" title="Failed jobs" />
                <p className="px-4 pb-4">
                    <Skeleton className="w-28" />
                </p>
            </Card>
        </>
    );
}

function Count({ label, value }: { label: string; value: ReactNode }) {
    return (
        <Cell className="nums flex justify-between gap-2 @min-[36rem]:justify-end">
            <span aria-hidden="true" className="text-xs text-fg-muted @min-[36rem]:hidden">
                {label}
            </span>
            {typeof value === 'number' ? formatNumber(value) : value}
        </Cell>
    );
}
