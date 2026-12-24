import { router } from '@inertiajs/react';
import { useEffect, useState, type ReactNode } from 'react';

import { ConfirmButton } from '@/components/Actions';
import { StatusBadge } from '@/components/Badge';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Cell, columnsFrom, DataTable, Row, type Column } from '@/components/DataTable';
import { Banner } from '@/components/FormAlert';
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
import { lookFor, processStatus } from '@/lib/status';
import type { Daemon, SiteDetail } from '@/types/models';
import type { Locked, QueueStatus } from '@/types/pages';

/** `shop-example-com-worker@.service` → `…-worker@1.service` up to `@count`. */
function workerInstances(unit: string, count: number): string[] {
    return unit.includes('@.') ? Array.from({ length: count }, (_, i) => unit.replace('@.', `@${i + 1}.`)) : [unit];
}

/** The worker's instances and the queues they take jobs from. */
export function WorkerDetail({ daemon, site, states }: { daemon: Daemon; site: SiteDetail; states?: string[] | null }) {
    const instances = workerInstances(daemon.unit_name, site.workers ?? 1);
    const queues = site.queues ?? [];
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
                {queues.length === 0 ? (
                    'Takes jobs from the default queue.'
                ) : (
                    <>
                        Queues, first to last:{' '}
                        <span className="font-mono text-fg [overflow-wrap:anywhere]">{queues.join(' → ')}</span>
                    </>
                )}
            </p>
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
    { key: 'queue', label: 'Queue', width: '8rem' },
    { key: 'when', label: 'Failed at', width: '8.5rem' },
    { key: 'actions', label: 'Actions', width: '8.5rem', quiet: true },
    // Its cell takes a line of its own under the others.
    { key: 'error', label: 'Error', width: '', className: 'sr-only absolute!' },
];

const queueRow = cn(
    'items-center py-2.5 @max-[36rem]:grid @max-[36rem]:grid-cols-2 @max-[36rem]:gap-y-1.5',
    columnsFrom['36rem'],
);

const queueProps = ['queue_status', 'worker_states', 'daemons', 'site', 'can_deploy'];

interface QueueProps {
    site: SiteDetail;
    worker?: Daemon;
    states?: string[] | null;
    status?: QueueStatus | Locked | null;
    canDeploy: boolean;
}

export function QueuePanel({ site, worker, states, status: read, canDeploy }: QueueProps) {
    const locked = read === 'locked';
    const status = locked ? null : read;
    const unread = locked ? TABLE_LOCKED : 'Queue status is unavailable. Check site setup and the server connection.';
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
        canDeploy &&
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
            <Card as="section">
                <CardHeader title="Workers" icon="worker" description="Updates every 15 seconds" />
                <div className="pb-4 pr-4">
                    {worker ? (
                        <WorkerDetail site={site} daemon={worker} states={states ?? null} />
                    ) : (
                        <p className="pl-4 text-fg-muted">No workers configured.</p>
                    )}
                </div>
            </Card>
            {error && <Banner tone="danger">{error}</Banner>}
            {status === undefined ? (
                <QueuesLoading queues={site.queues?.length ? site.queues : ['default']} />
            ) : status === null ? (
                roomy ? (
                    <p role="status" className="text-fg-muted">
                        {unread}
                    </p>
                ) : (
                    <Banner role="status" tone="warning">
                        {unread}
                    </Banner>
                )
            ) : status.state === 'unsupported' ? (
                <Banner tone="info">
                    Sokmo can show jobs only for the database queue driver. Check <code>QUEUE_CONNECTION</code> in
                    Environment.
                </Banner>
            ) : status.state === 'missing' ? (
                <Banner tone="info" title="This app has no queue tables. Run its migrations.">
                    Include the queue tables in your migrations and deploy, or run{' '}
                    <code>{site.runtime === 'php' ? 'php artisan' : `./${site.binary_name}`} migrate --force</code> in
                    the current release.
                </Banner>
            ) : (
                <>
                    <Card as="section">
                        <CardHeader id="queues-title" title="Jobs by queue" />
                        {status.queues.length === 0 ? (
                            <p className="px-4 pb-4 text-fg-muted">No jobs in any queue.</p>
                        ) : (
                            <DataTable
                                labelledBy="queues-title"
                                columns={queueColumns}
                                stack="36rem"
                                sorting={sorting}
                                onSort={status.queues.length > 1 ? setSorting : undefined}
                            >
                                {sortRows(status.queues, queueColumns, sorting).map((row) => (
                                    <Row key={status.queues.indexOf(row)} className={queueRow}>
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
                    <Card as="section">
                        <CardHeader
                            id="failed-title"
                            title="Failed jobs"
                            description={status.failed.length === 50 ? 'Latest 50' : undefined}
                            actions={
                                canDeploy &&
                                status.failed.length > 0 && (
                                    <>
                                        <ConfirmButton
                                            size="sm"
                                            question="Retry all failed jobs?"
                                            description="The app will requeue every failed job, including those outside this list."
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
                        {status.failed.length === 0 ? (
                            <p className="px-4 pb-4 text-fg-muted">No failed jobs.</p>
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
                                                    Queue {job.queue} · <Time at={job.failed_at} mode="date" />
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
                                        <Cell className="text-fg-muted [overflow-wrap:anywhere]">{job.queue}</Cell>
                                        <Cell className="text-xs text-fg-muted">
                                            <Time at={job.failed_at} mode="date" />
                                        </Cell>
                                        <Cell className="flex justify-end gap-2 @max-[44rem]:order-1 @max-[44rem]:w-full @max-[44rem]:justify-start @max-[44rem]:empty:hidden">
                                            {jobActions(job)}
                                        </Cell>
                                        <Cell className="col-span-full @max-[44rem]:w-full">
                                            <details className="text-xs [overflow-wrap:anywhere]">
                                                <summary className="cursor-pointer text-danger-fg">
                                                    {job.error.split(/\r?\n/, 1)[0] || 'Show error'}
                                                </summary>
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
                </>
            )}
        </div>
    );
}

/** The two cards as they usually are: a row for each queue the workers take, and no failed jobs. */
function QueuesLoading({ queues }: { queues: string[] }) {
    const bar = <Skeleton className="w-6" />;
    return (
        <>
            <p role="status" className="sr-only">
                Reading queues…
            </p>
            <Card as="section">
                <CardHeader id="queues-title" title="Jobs by queue" />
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
            <Card as="section">
                <CardHeader title="Failed jobs" />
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
