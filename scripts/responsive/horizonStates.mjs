// Laravel Horizon of a site: the choice in the settings, and how it is on the queue page. The example server cannot be
// asked, so its answers stand here.

// Horizon is a part of Laravel for PHP.
const php = { runtime: 'php', php_version: '8.4' };
const can = { in_app: true, missing: null };
const missing = (part) => ({ in_app: true, missing: part });
const long = 'acme-logistics-eu-central-production-warehouse-stock-synchronisation-orders';
const says = (more = {}) => ({
    redis: 'answers',
    there: true,
    runs: 'horizon',
    processes: 3,
    queues: ['default', 'mail', long],
    quiet: false,
    app_env: 'production',
    app_env_waits: false,
    ...more,
});
const none = { processes: 0, queues: [], quiet: true };
const workers = says({ ...none, there: false, runs: 'nothing', quiet: false });
const failed = { setup_status: 'failed', setup_error: 'The connection to the server was lost.' };

export function horizonPages(site) {
    const settings = (name, horizon, on = false, more = {}) => ({
        name: `site-horizon-settings-${name}`,
        path: `/sites/${site}/settings`,
        props: { site: { ...php, horizon: on, workers: 3, queues: ['default', 'mail'] }, horizon },
        ...more,
    });
    const queue = (name, on, horizon, horizon_now, more = {}) => ({
        name: `site-horizon-queue-${name}`,
        path: `/sites/${site}/queue`,
        props: {
            site: { ...php, horizon: on, workers: 2, queues: ['default', 'mail'], ...more },
            queue: { connection: 'redis', driver: 'redis', waits_for_restart: false },
            queue_status: { state: 'ready', failed_store: 'here', queues: [], failed: [] },
            horizon,
            horizon_now,
        },
    });
    return [
        settings('offered', can),
        settings('chosen', can, true),
        settings('no-agent', missing('agent')),
        settings('no-redis', missing('redis')),
        settings('no-queue', missing('queue')),
        settings('release-without', { in_app: false, missing: null }, true),
        settings('release-not-read', { in_app: null, missing: null }, true),
        queue('off', false, can, null),
        queue('runs', true, can, says()),
        queue('waits', true, can, workers, { setup_waiting: true }),
        queue('setup-failed', true, can, workers, failed),
        queue('setup-failed-back', false, can, says(), failed),
        queue('setup-failed-no-answer', true, can, null, failed),
        queue('no-process', true, can, says(none)),
        queue('restart-first', true, can, says({ ...none, app_env: null, app_env_waits: true })),
        queue('nothing', true, can, says({ ...none, runs: 'nothing' })),
        queue('starts', true, can, says({ ...none, runs: 'nothing', quiet: false })),
        queue('redis-down', true, can, says({ ...none, redis: 'stopped' })),
        queue('redis-silent', true, can, says({ redis: 'silent' })),
        queue('usual-worker', true, { in_app: false, missing: null }, says({ ...none, runs: 'usual_worker' })),
        queue('no-answer', true, can, null),
        queue('missing', true, missing('queue'), null),
    ];
}
