import type { ReactNode } from 'react';

import { Card, CardHeader } from '@/components/Card';
import { Cell, columnsFrom, DataTable, Row, type Column } from '@/components/DataTable';
import { Unknown } from '@/components/Unknown';
import { useTableSort } from '@/hooks/useTableSort';
import { cn } from '@/lib/cn';
import { formatNumber } from '@/lib/format';
import { jobAge } from '@/lib/queueHealth';
import { sortRows } from '@/lib/sort';
import type { QueueStatus } from '@/types/pages';

type QueueRow = QueueStatus['queues'][number];

const queueColumns: Array<Column<QueueRow>> = [
    { key: 'queue', label: 'Queue', width: 'minmax(0, 1fr)', value: (row) => row.queue },
    { key: 'pending', label: 'Pending', width: '5.5rem', align: 'right', value: (row) => row.pending },
    { key: 'oldest', label: 'Oldest', width: '5.5rem', align: 'right', value: (row) => row.oldest_seconds },
    { key: 'reserved', label: 'Reserved', width: '5.5rem', align: 'right', value: (row) => row.reserved },
    { key: 'failed', label: 'Failed', width: '5.5rem', align: 'right', value: (row) => row.failed },
];

const queueRow = cn(
    'items-center py-2.5 @max-[36rem]:grid @max-[36rem]:grid-cols-2 @max-[36rem]:gap-y-1.5',
    columnsFrom['36rem'],
);

/** The jobs in the database of the site, one row for each queue. */
export function JobsByQueue({
    rows,
    title,
    description,
    nobodyTakes,
}: {
    rows: QueueRow[];
    title: string;
    description?: string;
    /** The names of the queues that no worker takes. */
    nobodyTakes: string[];
}) {
    const [sorting, setSorting] = useTableSort('sokmo:queues-sort', queueColumns);
    return (
        <Card as="section">
            <CardHeader id="queues-title" icon="layers" title={title} description={description} />
            <DataTable
                labelledBy="queues-title"
                columns={queueColumns}
                stack="36rem"
                sorting={sorting}
                onSort={rows.length > 1 ? setSorting : undefined}
            >
                {sortRows(rows, queueColumns, sorting).map((row) => (
                    <Row key={row.queue} className={queueRow}>
                        <Cell head className="@max-[36rem]:col-span-2">
                            <code className="[overflow-wrap:anywhere]">{row.queue}</code>
                            {nobodyTakes.includes(row.queue) && (
                                <span className="block text-xs font-normal text-danger-fg">No worker takes it</span>
                            )}
                        </Cell>
                        <Count label="Pending" value={row.pending} />
                        <Count
                            label="Oldest"
                            value={
                                row.oldest_seconds === null ? (
                                    <Unknown label="No jobs waiting" />
                                ) : (
                                    jobAge(row.oldest_seconds)
                                )
                            }
                        />
                        <Count label="Reserved" value={row.reserved} />
                        <Count label="Failed" value={row.failed} />
                    </Row>
                ))}
            </DataTable>
        </Card>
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
