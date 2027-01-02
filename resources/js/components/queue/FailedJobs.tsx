import type { ReactNode } from 'react';

import { ConfirmButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Cell, columnsFrom, DataTable, Row, type Column } from '@/components/DataTable';
import { SettingRow } from '@/components/PhoneRows';
import { PlainSummary } from '@/components/PlainSummary';
import { Time } from '@/components/Time';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { strayFrom, type Taken } from '@/lib/queue';
import type { QueueStatus } from '@/types/pages';

import type { QueueActions } from './useQueueActions';

type FailedJob = QueueStatus['failed'][number];

// The server sends the latest 50, so the heads do not sort: a sort would leave out the older ones.
const LATEST = 50;
const failedColumns: Array<Column<FailedJob>> = [
    { key: 'job', label: 'Job', width: 'minmax(0, 1fr)' },
    { key: 'queue', label: 'Queue', width: 'minmax(8rem, 0.5fr)' },
    { key: 'when', label: 'Failed at', width: '8.5rem' },
    { key: 'actions', label: 'Actions', width: '8.5rem', quiet: true },
    // Its cell takes a line of its own under the others.
    { key: 'error', label: 'Error', width: '', className: 'sr-only absolute!' },
];

const firstLine = (error: string) => error.split(/\r?\n/, 1)[0];

/** The failed jobs, and what can be done with them when the app keeps them where Sokmo looks. */
export function FailedJobs({
    status,
    taken,
    canDeploy,
    actions,
}: {
    status: QueueStatus;
    taken: Taken;
    canDeploy: boolean;
    actions: QueueActions;
}) {
    const { failed, failed_store: store } = status;
    const roomy = useRoomy();
    // Sokmo changes a failed job with the app's own command, which works where the app keeps them.
    const canChange = canDeploy && store === 'here';
    const from = (job: FailedJob) => strayFrom(taken, job);
    const strays = [...new Set((status.origins ?? failed).flatMap((job) => strayFrom(taken, job) ?? []))];
    // With more than the latest 50, an older agent does not say where the others came from.
    const othersUnknown = !status.origins && failed.length === LATEST;
    const buttons = (job: FailedJob) => canChange && job.job_id && <JobActions id={job.job_id} actions={actions} />;
    return (
        <Card as="section">
            <CardHeader
                id="failed-title"
                icon="badge-failed"
                title="Failed jobs"
                description={failed.length === LATEST ? `Latest ${LATEST}` : undefined}
                actions={canChange && <AllActions actions={actions} strays={strays} othersUnknown={othersUnknown} />}
            />
            {store !== 'here' && (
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
            {roomy ? (
                <DataTable labelledBy="failed-title" columns={failedColumns} stack="44rem">
                    {failed.map((job, index) => (
                        <FailedRow key={job.job_id || index} job={job} from={from(job)} buttons={buttons(job)} />
                    ))}
                </DataTable>
            ) : (
                <ul className="divide-y divide-line-muted">
                    {failed.map((job, index) => (
                        <li key={job.job_id || index}>
                            <SettingRow
                                mono="name"
                                name={job.name}
                                note={firstLine(job.error)}
                                bad
                                about={
                                    <>
                                        Queue {job.queue}
                                        {from(job) && ` from ${from(job)}`} · <Time at={job.failed_at} mode="date" />
                                    </>
                                }
                            >
                                <pre className="max-h-72 overflow-y-auto rounded-md bg-subtle p-3 text-xs whitespace-pre-wrap [overflow-wrap:anywhere]">
                                    {job.error || 'No error text.'}
                                </pre>
                                <div className="flex justify-end gap-2">{buttons(job)}</div>
                            </SettingRow>
                        </li>
                    ))}
                </ul>
            )}
        </Card>
    );
}

function FailedRow({ job, from, buttons }: { job: FailedJob; from?: string; buttons: ReactNode }) {
    return (
        <Row className={cn('items-center gap-y-1 py-3 @max-[44rem]:flex @max-[44rem]:flex-wrap', columnsFrom['44rem'])}>
            <Cell head className="[overflow-wrap:anywhere] @max-[44rem]:w-full">
                <code>{job.name}</code>
            </Cell>
            <Cell className="text-fg-muted [overflow-wrap:anywhere]">
                {job.queue}
                {from && <span className="block text-xs">from {from}</span>}
            </Cell>
            <Cell className="text-xs text-fg-muted">
                <Time at={job.failed_at} mode="date" />
            </Cell>
            <Cell className="flex justify-end gap-2 @max-[44rem]:order-1 @max-[44rem]:w-full @max-[44rem]:justify-start @max-[44rem]:empty:hidden">
                {buttons}
            </Cell>
            <Cell className="col-span-full @max-[44rem]:w-full">
                <details className="group/plain text-xs [overflow-wrap:anywhere]">
                    <PlainSummary className="text-danger-fg hover:text-danger-fg">
                        {firstLine(job.error) || 'Show error'}
                    </PlainSummary>
                    <pre className="mt-2 max-h-72 overflow-y-auto rounded-md bg-subtle p-3 whitespace-pre-wrap">
                        {job.error}
                    </pre>
                </details>
            </Cell>
        </Row>
    );
}

function JobActions({ id, actions: { busy, running, run } }: { id: string; actions: QueueActions }) {
    const button = (action: 'retry' | 'forget', words: string) => (
        <Button
            size="sm"
            variant={action === 'retry' ? 'default' : 'danger'}
            disabled={busy && running !== `${action} ${id}`}
            loading={running === `${action} ${id}`}
            onClick={() => run(action, id)}
        >
            {words}
        </Button>
    );
    return (
        <>
            {button('retry', 'Retry')}
            {button('forget', 'Delete')}
        </>
    );
}

function AllActions({
    actions: { busy, run },
    strays,
    othersUnknown,
}: {
    actions: QueueActions;
    strays: string[];
    othersUnknown: boolean;
}) {
    const warning =
        strays.length > 0
            ? ` No worker takes those from ${strays.join(', ')}.`
            : othersUnknown
              ? ' Sokmo cannot tell where the older ones go back to.'
              : '';
    return (
        <>
            <ConfirmButton
                size="sm"
                question="Retry all failed jobs?"
                description={`The app will requeue every failed job, including those outside this list.${warning}`}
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
    );
}
