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
const status = (more = {}) => ({
    state: 'ready',
    counts_jobs: true,
    failed_store: 'here',
    queues: [],
    failed: [],
    ...more,
});
const queue = (driver, connection = driver, waits_for_restart = false) => ({ connection, driver, waits_for_restart });

export function queuePages(site) {
    const page = (name, props) => ({
        name: `site-queue-${name}`,
        path: `/sites/${site}/queue`,
        props: {
            worker_states: ['active', 'active'],
            ...props,
            site: { workers: 2, queues: [long, 'default'], ...props.site },
        },
    });
    const inDatabase = (name, queue_status, more = {}) =>
        page(name, { queue: queue('database'), queue_status: status(queue_status), ...more });
    const fresh = (name, pending, more = {}) => ({
        ...row(name, pending, 0),
        oldest_seconds: pending ? 4 : null,
        ...more,
    });
    return [
        inDatabase('quiet', {}),
        inDatabase('keeps-up', { queues: [fresh('default', 3, { reserved: 1 })] }),
        inDatabase('failed', {
            queues: [fresh('default', 1, { failed: 38 })],
            failed: ['83', '82', '81'].map((id) => failure(id, 'database', 'default')),
        }),
        inDatabase('no-worker', { queues: [fresh('default', 1), row('reports', 12, 0)] }),
        inDatabase('stopped', { queues: [row('default', 12, 0)] }, { worker_states: ['failed', 'failed'] }),
        inDatabase('one-stopped', { queues: [fresh('default', 2)] }, { worker_states: ['active', 'failed'] }),
        inDatabase('not-started', { queues: [row('default', 12, 0)] }),
        inDatabase('unseen', {}, { queue_status: null, worker_states: null }),
        inDatabase('other-table', { counts_jobs: false, queues: [row('default', 12, 0)] }),
        inDatabase('missing', { state: 'missing', missing_tables: ['jobs', 'failed_jobs'] }),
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
                counts_jobs: false,
                failed_store: 'elsewhere',
                missing_tables: ['jobs'],
                failed: [failure('83', 'database', long)],
            }),
        }),
    ];
}
