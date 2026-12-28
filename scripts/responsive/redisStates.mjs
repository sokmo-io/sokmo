// The page of a site's Redis in every state. The example server cannot be asked, so its answers stand here.

const MIB = 1024 * 1024;
const minutesAgo = (minutes) => new Date(Date.now() - minutes * 60_000).toISOString();
const longName = 'customer-support-and-warehouse-synchronisation-europe-service';
const longServer = 'acme-logistics-eu-central-production-app-server-01';

const nothing = { cache: false, queue: false, sessions: false };
const usual = { cache: true, queue: false, sessions: false };
const line = (key, now, value, why = null, hidden = false) => ({
    key,
    now,
    hidden,
    new: value,
    new_hidden: false,
    why,
});
const socket = (name) => `/run/${name}-redis/redis.sock`;
const connection = (name) => [
    line('REDIS_HOST', '127.0.0.1', socket(name), 'example_address'),
    line('REDIS_PORT', '6379', '0'),
    line('REDIS_PASSWORD', null, null, 'example_login', true),
    line('REDIS_PREFIX', null, `${name}-12-`, 'fixed_prefix'),
];
const moved = (places) => ({
    cache: [line('CACHE_STORE', places.cache ? 'redis' : 'database', places.cache ? 'database' : 'redis')],
    queue: [
        line('QUEUE_CONNECTION', places.queue ? 'redis' : 'database', places.queue ? 'database' : 'redis'),
        line('REDIS_QUEUE_RETRY_AFTER', null, '1900', 'long_jobs'),
    ],
    sessions: [line('SESSION_DRIVER', places.sessions ? 'redis' : 'database', places.sessions ? 'database' : 'redis')],
});
const wrote = (name) =>
    [...connection(name), ...moved(nothing).cache].map(({ new: value, new_hidden: value_hidden, now, ...rest }) => ({
        ...rest,
        was: now,
        value,
        value_hidden,
    }));

const facts = {
    redis: null,
    connected: false,
    places: nothing,
    settings: { connection: connection('shop'), ...moved(nothing) },
    wrote: [],
    unfit: null,
    agent: null,
    room: { memory: 3891, most: 1024, others: 0 },
    choices: [64, 128, 256, 512, 1024],
    suggested: 128,
    highest: 1024,
    least: 16,
    ran: true,
    horizon: false,
    unwatched: null,
    queue_elsewhere: false,
    shares_user_with: [],
    socket: socket('shop'),
};
const works = (places = usual, more = {}) => ({
    ...facts,
    redis: { id: 1, limit_mb: 128, version: '9.0.1', unsure: false },
    connected: true,
    places,
    settings: { connection: [], ...moved(places) },
    wrote: wrote('shop'),
    ...more,
});
const none = { state: 'none' };
const jobs = (count) => ({ state: 'some', jobs: count });
const answer = (used, waiting = none, status = {}) => ({
    status: { running: true, version: '9.0.1', used_bytes: used * MIB, limit_bytes: 128 * MIB, jobs: 0, ...status },
    waiting,
});
const without = (waiting, status = {}) => ({
    status: { running: false, version: null, used_bytes: null, limit_bytes: null, jobs: null, ...status },
    waiting,
});
const change = (kind, state, step, more = {}) => ({
    id: 1,
    kind,
    limit_mb: 128,
    places: usual,
    step,
    state,
    actor: 'Alexandra Featherstone-Richardson',
    error: null,
    note: null,
    note_about: null,
    created_at: minutesAgo(2),
    finished_at: state === 'done' || state === 'failed' ? minutesAgo(1) : null,
    ...more,
});
const key = { can_connect: true, user: 'shop', host: '203.0.113.10', port: 22 };

/** `chosen`, `project` and `server` come from pages.mjs: the create page with a Laravel PHP repository. */
export function redisCreatePages(chosen, project, server) {
    const found = (value, file) => ({ value, file, certainty: 'found' });
    const asks = (name) => ({ ...project, redis: found(name, 'composer.json') });
    const horizon = {
        ...asks('laravel/horizon'),
        running: [{ feature: 'horizon', certainty: 'found', file: 'composer.json', supported: true }],
    };
    const page = (name, app, { redis = {}, ...more } = {}) =>
        chosen(
            `redis-${name}`,
            app,
            { runtime: 'php', workflow: true, workflow_php: '8.5' },
            {
                path: '/sites/create?server=a',
                repo: 'acme/shop',
                ...more,
                servers: [
                    {
                        ...server,
                        name: 'fra-app-1',
                        ...more.from,
                        redis: { limit_mb: 64, kept_mb: 134, memory: 'enough', ...redis },
                    },
                ],
            },
        );
    return [
        page('plain', project),
        page('suggested', asks('predis/predis')),
        page('horizon', horizon),
        page('horizon-without', horizon, { press: ['Without Redis'] }),
        page('small', horizon, { redis: { limit_mb: 32, kept_mb: 70, memory: 'small' } }),
        page('unread', horizon, { redis: { memory: 'unknown' } }),
        page('full', horizon, {
            redis: {
                php_full:
                    'fra-app-1 has 18 Laravel PHP sites, and its memory holds about 17. One more can slow all of them down. Choose another server, or give this one more memory first.',
            },
        }),
        page('no-room', horizon, {
            from: { name: longServer },
            redis: {
                limit_mb: null,
                refusal: `All Redis on ${longServer} together may have 64 MB, so that the sites keep enough memory. The other sites there have 64 MB of it. One more needs at least 16 MB. Give the server more memory, or make another Redis smaller.`,
            },
        }),
        page('old-agent', asks('ext-redis'), {
            from: { name: longServer },
            redis: {
                refusal: `Redis needs sokmo-agent 0.19.0 or later, and ${longServer} has 0.18.0. Servers install a new agent by themselves within a day of its release.`,
            },
        }),
    ];
}

export function redisPages(site) {
    const page = (name, redis, redis_now, more = {}) => ({
        name: `site-redis-${name}`,
        path: `/sites/${site}/redis`,
        props: {
            redis,
            redis_now,
            redis_change: null,
            can_manage: true,
            ...more,
            site: { name: 'shop', server_name: 'fra-app-1', database_kind: 'postgresql', ...more.site },
        },
    });
    const long = {
        site: { name: longName, server_name: longServer, database_kind: 'mariadb' },
        ssh_access: {
            ...key,
            user: 'customer_support_europe_production',
            host: '2001:db8:85a3:8d3:1319:8a2e:370:7348',
        },
    };
    const longSocket = socket(longName);
    const removal = 'The jobs in Redis are not done. Nothing was removed.';
    return [
        page('none', facts, without(none)),
        page('none-jobs', facts, without(jobs(18))),
        page(
            'none-replaces',
            {
                ...facts,
                settings: { ...facts.settings, cache: [line('CACHE_STORE', 'file', 'redis', 'your_value')] },
            },
            without(none),
        ),
        // Somebody marked the setting as Secret, so its value is not on the page.
        page(
            'none-secret',
            {
                ...facts,
                settings: { ...facts.settings, cache: [line('CACHE_STORE', null, 'redis', 'your_value', true)] },
            },
            without(none),
        ),
        page('not-counted', works({ cache: true, queue: true, sessions: false }), answer(62), {
            redis_change: change('move', 'done', 'environment', {
                note_about: 'not_counted',
                note: 'The queue moved, but Sokmo could not count once more whether a job came in at the last moment. Such a job would still wait in the old queue. If one is missing, move the queue back, and the workers finish it.',
            }),
        }),
        page('works', works(), answer(62), { ssh_access: key }),
        page('works-mysql', works(), answer(3), { site: { database_kind: 'mysql' } }),
        page('works-all', works({ cache: true, queue: true, sessions: true }), answer(62, none)),
        page('works-horizon', works({ cache: true, queue: true, sessions: false }, { horizon: true }), answer(62)),
        page('horizon', works(usual, { horizon: true }), answer(62)),
        page('horizon-on', works({ cache: true, queue: true, sessions: false }, { horizon: true }), answer(62), {
            site: { horizon: true },
        }),
        page('works-own-data', works(nothing), answer(9)),
        page('jobs', works(), answer(62, jobs(18))),
        page('jobs-unknown', works(), answer(62, { state: 'unknown', why: 'other_database' })),
        page('full', works({ cache: true, queue: true, sessions: false }), answer(119, jobs(18), { jobs: 18 })),
        page('asking', works(), undefined),
        page('adding', facts, null, { redis_change: change('add', 'running', 'server') }),
        page('after-setup', { ...facts, ran: false }, without(none), {
            redis_change: change('add', 'queued', 'setup', { places: { cache: true, queue: true, sessions: false } }),
        }),
        page('setup-failed', { ...facts, ran: false }, without(none), {
            site: { setup_status: 'failed', setup_error: 'The database did not answer.' },
            redis_change: change('add', 'queued', 'setup', { places: { cache: true, queue: true, sessions: false } }),
        }),
        page('queue-stays', works(), answer(1, { state: 'unknown', why: 'other_database' }), {
            redis_change: change('add', 'done', 'environment', {
                note_about: 'queue_stays',
                note: 'This site may keep its jobs in another database than its own one, so Sokmo cannot count them. The queue stays where it is.',
            }),
        }),
        page('kept-yours', works(nothing), answer(1), {
            redis_change: change('add', 'done', 'environment', {
                note_about: 'kept_yours',
                note: 'You set CACHE_STORE and QUEUE_CONNECTION yourself, so Sokmo left them as they are. You can move them to Redis on this page.',
            }),
        }),
        page('adding-settings', works(nothing, { connected: false }), answer(1), {
            redis_change: change('add', 'running', 'environment'),
        }),
        page('failed', facts, without(none), {
            redis_change: change('add', 'failed', 'server', {
                error: 'The package server of Ubuntu did not answer, so Redis is not installed. Your site was not changed. Try again in a few minutes.',
            }),
        }),
        page('not-connected', works(nothing, { connected: false, settings: facts.settings }), answer(1), {
            redis_change: change('add', 'failed', 'undo', {
                error: 'With the new settings, /up did not answer with 200. The old settings are back, and the site works with them.',
            }),
        }),
        page('limit', works(), answer(62), { redis_change: change('limit', 'running', 'server', { limit_mb: 256 }) }),
        page('moving', works(), answer(62), { redis_change: change('move', 'running', 'environment') }),
        page('removing', works(), answer(62), { redis_change: change('remove', 'running', 'environment') }),
        page('removal-failed', works(), answer(62), {
            redis_change: change('remove', 'failed', 'server', { error: removal }),
        }),
        page('stopped', works(), without(none, { stopped: true, limit_bytes: 128 * MIB })),
        page('silent', works(), without(none, { limit_bytes: 128 * MIB })),
        page(
            'unsure',
            works(nothing, {
                connected: false,
                settings: facts.settings,
                redis: { id: 1, limit_mb: 128, version: null, unsure: true },
            }),
            { status: null, waiting: none },
            {
                redis_change: change('add', 'failed', 'server', {
                    error: 'fra-app-1 did not answer for two hours, so Sokmo stopped waiting. It asks the server every minute what is there now, and this page then shows it.',
                }),
            },
        ),
        {
            ...page('move-unwatched', works(usual, { unwatched: 'mails' }), answer(62), {
                site: { queues: ['emails'] },
            }),
            press: ['Move to Redis'],
        },
        {
            ...page(
                'remove-unwatched',
                works({ cache: true, queue: true, sessions: false }, { unwatched: 'mails' }),
                answer(62),
                { site: { queues: ['emails'] } },
            ),
            press: ['Remove Redis'],
        },
        page('queue-elsewhere', works(usual, { queue_elsewhere: true }), answer(62)),
        page('none-queue-elsewhere', { ...facts, queue_elsewhere: true }, without(none)),
        page(
            'half-added',
            { ...facts, redis: { id: 1, limit_mb: 128, version: null, unsure: false } },
            without(none, { limit_bytes: 128 * MIB }),
            {
                redis_change: change('add', 'failed', 'server', {
                    error: 'The server was restarted or the work was cut off. Try again. The site goes on as before.',
                }),
            },
        ),
        page(
            'half-removed',
            { ...facts, redis: { id: 1, limit_mb: 128, version: '9.0.1', unsure: true } },
            without(none, { limit_bytes: 128 * MIB, removing: true }),
        ),
        page(
            'long-half-added',
            {
                ...facts,
                settings: { connection: connection(longName), ...moved(nothing) },
                redis: { id: 1, limit_mb: 1024, version: null, unsure: false },
            },
            without(none, { limit_bytes: 1024 * MIB }),
            long,
        ),
        page('unknown', works(), { status: null, waiting: { state: 'unknown', why: 'no_answer' } }),
        page('old-agent', { ...facts, agent: { server: 'a', has: '0.18.0', needs: '0.19.0' } }, null),
        page('no-agent', { ...facts, agent: { server: 'a', has: null, needs: '0.19.0' } }, null),
        page(
            'no-room',
            { ...facts, room: { memory: 957, most: 64, others: 64 }, choices: [], suggested: null, highest: null },
            without(none),
        ),
        page(
            'own',
            { ...facts, unfit: 'own_redis', places: { cache: true, queue: true, sessions: false } },
            without({ state: 'unknown', why: 'other_redis' }),
        ),
        page('one-database', { ...facts, unfit: 'one_database' }, without(none)),
        page('one-connection', { ...facts, unfit: 'one_connection' }, without(none)),
        page('not-built', { ...facts, unfit: 'not_built_with_redis' }, without(none), { site: { runtime: 'rust' } }),
        { ...page('remove', works(), answer(62)), press: ['Remove Redis'] },
        { ...page('change-limit', works(), answer(62)), press: ['Change limit'] },
        page('viewer', works(), answer(62), { can_manage: false }),
        page('viewer-none', facts, without(none), { can_manage: false }),
        page(
            'long',
            works(usual, {
                socket: longSocket,
                wrote: wrote(longName),
                shares_user_with: ['warehouse-stock-synchronisation', 'customer-support-documentation'],
            }),
            answer(62, jobs(1284)),
            long,
        ),
        page(
            'long-none',
            { ...facts, settings: { connection: connection(longName), ...moved(nothing) } },
            without(jobs(1284)),
            long,
        ),
    ];
}
