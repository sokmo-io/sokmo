import { router } from '@inertiajs/react';
import { useEffect, useState, type ReactNode } from 'react';

import { ConfirmButton } from '@/components/Actions';
import { StatusBadge } from '@/components/Badge';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Banner } from '@/components/FormAlert';
import { Time } from '@/components/Time';
import { Unknown } from '@/components/Unknown';
import { formatDuration, formatNumber } from '@/lib/format';
import { useLivePoll } from '@/hooks/useLivePoll';
import { lookFor, processStatus } from '@/lib/status';
import type { Daemon, SiteDetail } from '@/types/models';
import type { QueueStatus } from '@/types/pages';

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

const queueProps = ['queue_status', 'worker_states', 'daemons', 'site', 'can_deploy'];

interface QueueProps {
    site: SiteDetail;
    worker?: Daemon;
    states?: string[] | null;
    status?: QueueStatus | null;
    canDeploy: boolean;
}

export function QueuePanel({ site, worker, states, status, canDeploy }: QueueProps) {
    const [running, setRunning] = useState<string | null>(null);
    const busy = running !== null;
    const [error, setError] = useState<string>();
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
            {!status ? (
                <p role="status" className="text-fg-muted">
                    {status === undefined
                        ? 'Reading queues…'
                        : 'Queue status is unavailable. Check site setup and the server connection.'}
                </p>
            ) : status.state === 'unsupported' ? (
                <Banner tone="info">
                    Sokmo can show jobs only for the database queue driver. Check <code>QUEUE_CONNECTION</code> in
                    Environment.
                </Banner>
            ) : status.state === 'missing' ? (
                <Banner tone="info" title="This app has no queue tables. Run its migrations.">
                    Include the queue tables in your migrations and deploy, or run{' '}
                    <code>./{site.binary_name} migrate --force</code> in the current release.
                </Banner>
            ) : (
                <>
                    <Card as="section">
                        <CardHeader title="Jobs by queue" />
                        <ul className="mx-4 mb-3 divide-y divide-line">
                            {status.queues.length === 0 && (
                                <li className="py-2 text-fg-muted">No jobs in any queue.</li>
                            )}
                            {status.queues.map((row, index) => (
                                <li
                                    key={index}
                                    className="flex flex-col gap-2 py-2 sm:flex-row sm:items-center sm:justify-between"
                                >
                                    <code className="[overflow-wrap:anywhere]">{row.queue}</code>
                                    <dl className="grid shrink-0 grid-cols-2 gap-2 sm:w-96 sm:grid-cols-4 sm:text-right">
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
                                    </dl>
                                </li>
                            ))}
                        </ul>
                    </Card>
                    <Card as="section">
                        <CardHeader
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
                        <ul className="mx-4 mb-3 divide-y divide-line">
                            {status.failed.length === 0 && <li className="py-2 text-fg-muted">No failed jobs.</li>}
                            {status.failed.map((job, index) => (
                                <li
                                    key={job.job_id || index}
                                    className="flex flex-wrap items-start justify-between gap-2 py-3"
                                >
                                    <div className="min-w-0 flex-1 basis-60 [overflow-wrap:anywhere]">
                                        <div className="flex flex-wrap items-baseline gap-x-3 gap-y-1">
                                            <code>{job.name}</code>
                                            <span className="text-fg-muted">{job.queue}</span>
                                            <Time className="text-xs text-fg-muted" at={job.failed_at} mode="date" />
                                        </div>
                                        <details className="mt-1 text-xs">
                                            <summary className="cursor-pointer text-danger-fg">
                                                {job.error.split(/\r?\n/, 1)[0] || 'Show error'}
                                            </summary>
                                            <pre className="mt-2 max-h-72 overflow-y-auto rounded-md bg-subtle p-3 whitespace-pre-wrap">
                                                {job.error}
                                            </pre>
                                        </details>
                                    </div>
                                    {canDeploy && job.job_id && (
                                        <div className="flex gap-2">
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
                                        </div>
                                    )}
                                </li>
                            ))}
                        </ul>
                    </Card>
                </>
            )}
        </div>
    );
}

function Count({ label, value }: { label: string; value: ReactNode }) {
    return (
        <div>
            <dt className="text-xs text-fg-muted">{label}</dt>
            <dd>{typeof value === 'number' ? formatNumber(value) : value}</dd>
        </div>
    );
}
