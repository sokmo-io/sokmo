// The page of a site's queue, with every place where jobs can go and with none of them reaching a worker.

const failure = (job_id, connection, queue) => ({
    job_id,
    name: 'App\\Jobs\\Warehouse\\SynchroniseStockWithTheEuropeanDistributionCentre',
    connection,
    queue,
    failed_at: '2026-12-20T09:14:00Z',
    error: 'cURL error 28: Operation timed out after 30001 milliseconds with 0 bytes received\n#0 app/Jobs/Stock.php(41)',
});
const long = 'acme-logistics-eu-central-production-warehouse-stock-synchronisation-orders.fifo';
const row = (queue, pending, failed) => ({
    queue,
    pending,
    reserved: 0,
    failed,
    oldest_seconds: pending ? 7260 : null,
});
const status = (more = {}) => ({ state: 'ready', failed_store: 'here', queues: [], failed: [], ...more });
const queue = (driver, connection = driver, waits_for_restart = false) => ({ connection, driver, waits_for_restart });

export function queuePages(site) {
    const page = (name, props) => ({
        name: `site-queue-${name}`,
        path: `/sites/${site}/queue`,
        props: { site: { workers: 2, queues: [long, 'default'] }, ...props },
    });
    return [
        page('database', {
            queue: queue('database'),
            queue_status: status({
                queues: [row(long, 12, 1), row('default', 0, 0)],
                failed: [failure('83', 'database', long)],
            }),
        }),
        page('sqs', {
            queue: queue('sqs'),
            queue_status: status({ queues: [row(long, 0, 1)], failed: [failure('83', 'sqs', long)] }),
        }),
        page('changed', {
            queue: queue('sqs'),
            queue_status: status({
                queues: [row('default', 3, 1)],
                failed: [failure('84', 'sqs', long), failure('83', 'database', 'default')],
            }),
        }),
        page('no-tables', { queue: queue('redis'), queue_status: status({ state: 'missing' }) }),
        page('deferred', { queue: queue('deferred'), queue_status: status() }),
        page('own', { queue: queue('other', 'warehouse-orders'), queue_status: status() }),
        // One word that no line can hold, in the head of a card beside a button.
        page('one-word', { queue: queue('other', 'w'.repeat(90)), queue_status: status() }),
        page('waits', {
            queue: queue('sqs', 'sqs', true),
            queue_status: status({ queues: [row(long, 2, 1)], failed: [failure('83', 'database', long)] }),
        }),
        page('elsewhere', {
            queue: queue('database'),
            queue_status: status({
                failed_store: 'elsewhere',
                missing_tables: ['jobs'],
                failed: [failure('83', 'database', long)],
            }),
        }),
    ];
}
