/** The states of the page Tuning of a server, with the longest names that a site can have. */
const minutesAgo = (minutes) => new Date(Date.now() - minutes * 60_000).toISOString();
const long = 'acme-logistics-customer-portal-for-europe-and-the-middle-eas';
const site = (name, runtime = 'php') => ({ id: name, name, runtime });
const row = (name, state, reason = null) => ({ name, state, reason });

const report = (more = {}) => ({
    plan: [],
    stay: [],
    direct: 0,
    back: [],
    changed_since: [],
    run: null,
    problem: null,
    postgres: true,
    memory: { total: 3915, system: 384, databases: 768, two: false, sites: 2763 },
    values: { database_memory: 768, connections: 150, php_processes: 16, php_code_cache: 256 },
    ...more,
});
const run = (more) => ({
    direction: 'use',
    state: 'running',
    error: null,
    actor: 'Dana',
    at: minutesAgo(4),
    sites: [row('shop', 'done'), row(long, 'checking'), row('api', 'waiting')],
    ...more,
});

const three = [site('shop'), site(long), site('api', 'rust')];
const forty = Array.from({ length: 40 }, (_, i) =>
    site(i === 3 ? long : `client-${i + 1}`, i % 9 === 4 ? 'rust' : 'php'),
);
const stay = [
    { name: long, why: 'derived' },
    { name: 'blog', why: 'own_settings' },
    { name: 'docs', why: 'other_server' },
    { name: 'old-shop', why: 'mysql' },
    { name: 'admin', why: 'old_release' },
];
const unknown = { database_memory: null, connections: null, php_processes: null, php_code_cache: null };
const failed = `With the new address, /health/of/the/customer/portal did not answer with 200. The old address is back, and the app answers again.`;

export const tuningPages = (server) =>
    Object.entries({
        one: report({ plan: [site('shop')] }),
        plan: report({ plan: three, stay }),
        restarts: report({ plan: [site('api', 'rust')] }),
        forty: report({
            plan: forty,
            stay: [...stay, ...forty.map(({ name }) => ({ name: `${name}-b`, why: 'busy' }))],
        }),
        running: report({ plan: three.slice(1), direct: 1, back: [three[0]], run: run() }),
        'running-forty': report({
            direct: 12,
            run: run({
                sites: forty.map(({ name }, i) => row(name, i < 12 ? 'done' : i === 12 ? 'checking' : 'waiting')),
            }),
        }),
        waiting: report({
            plan: three,
            run: run({ error: 'Sokmo could not connect to web-1. It tries again by itself.' }),
        }),
        undoing: report({
            plan: three,
            run: run({
                error: `Sokmo could not put the address of ${long} back yet. It tries again by itself.`,
                sites: [
                    row('shop', 'done'),
                    row(long, 'undoing', 'The server did not answer while Sokmo changed the address.'),
                    row('api', 'waiting'),
                ],
            }),
        }),
        'changed-on-server': report({
            plan: three,
            run: run({
                state: 'stopped',
                error: `Somebody changed the .env of ${long} on the server meanwhile, so Sokmo left it alone. Compare its DATABASE_URL with the one on the Environment tab.`,
                sites: [
                    row('shop', 'done'),
                    row(
                        long,
                        'left',
                        'The app did not restart. Somebody changed its .env on the server meanwhile, so Sokmo left it alone.',
                    ),
                    row('api', 'untouched'),
                ],
            }),
        }),
        'postgres-waits': report({ memory: null, values: { ...unknown, php_processes: 16, php_code_cache: 256 } }),
        stopped: report({
            plan: three.slice(1),
            direct: 1,
            back: [three[0]],
            run: run({
                state: 'stopped',
                sites: [row('shop', 'done'), row(long, 'kept', failed), row('api', 'untouched')],
            }),
        }),
        done: report({
            direct: 3,
            back: three,
            changed_since: ['blog'],
            stay: [{ name: 'blog', why: 'own_address' }],
            run: run({ state: 'done', sites: three.map(({ name }) => row(name, 'done')) }),
        }),
        'done-forty': report({
            direct: 40,
            back: forty,
            run: run({ state: 'done', sites: forty.map(({ name }) => row(name, 'done')) }),
        }),
        nothing: report(),
        'older-agent': report({
            plan: three,
            problem: 'This needs sokmo-agent 0.10.0 or later, and web-1 has 0.9.0. Sokmo updates it by itself.',
        }),
        away: report({ plan: three, problem: 'web-1 does not answer now.' }),
        'no-postgres': report({
            postgres: false,
            problem: 'There is no PostgreSQL on this server, so there is nothing to change here.',
            memory: null,
            values: { ...unknown, php_processes: 16, php_code_cache: 256 },
        }),
        unknown: report({ memory: null, values: unknown }),
    }).map(([name, tuning]) => ({
        name: `server-tuning-${name}`,
        path: `/servers/${server}/tuning`,
        props: { tuning },
    }));
