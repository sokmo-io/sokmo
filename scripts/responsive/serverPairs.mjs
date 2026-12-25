/* An app server and a database server: the order, and every state they can be in on the page of their project. */

const ago = (seconds) => new Date(Date.now() - seconds * 1000).toISOString();

const size = (slug, gb, vcpus, disk_gb, price_monthly, family = 'Basic') => ({
    slug,
    family,
    memory_mb: gb * 1024,
    vcpus,
    disk_gb,
    price_monthly,
    regions: ['fra1', 'ams3', 'sgp1'],
});

const account = { token_hint: '…7f3a', token_changed_at: ago(86_400) };
const offer = {
    catalog: {
        regions: [
            { slug: 'ams3', name: 'Amsterdam 3' },
            { slug: 'fra1', name: 'Frankfurt 1' },
            { slug: 'sgp1', name: 'Singapore 1' },
        ],
        sizes: [
            size('s-1vcpu-1gb', 1, 1, 25, '6.0'),
            size('s-1vcpu-2gb', 2, 1, 50, '12.0'),
            size('s-2vcpu-4gb', 4, 2, 80, '24.0'),
            size('s-4vcpu-8gb', 8, 4, 160, '48.0'),
            size('s-8vcpu-16gb', 16, 8, 320, '96.0'),
            size('g-2vcpu-8gb', 8, 2, 25, '63.0', 'General Purpose'),
            size('g-40vcpu-160gb', 160, 40, 500, '1260.0', 'General Purpose'),
        ],
        images: [
            { slug: 'ubuntu-26-04-x64', name: 'Ubuntu 26.04 LTS' },
            { slug: 'ubuntu-24-04-x64', name: 'Ubuntu 24.04 LTS' },
        ],
    },
    error: null,
    token_problem: false,
};

const order = { missing_address: null, account, offer };
const create = '/servers/create/digitalocean?servers=two';

const steps = {
    app: [
        'Create the droplet',
        'Start the droplet',
        'Check the droplet',
        'Connect over SSH',
        'Install base packages',
        'Create the sokmo user',
        'Allow SSH keys only',
        'Open ports 22, 80 and 443',
        'Install Caddy',
        'Switch to the Sokmo agent',
    ],
    database: [
        'Create the droplet',
        'Start the droplet',
        'Check the droplet',
        'Connect over SSH',
        'Install base packages',
        'Create the sokmo user',
        'Allow SSH keys only',
        'Install PostgreSQL 18',
        'Allow SSH only',
        'Switch to the Sokmo agent',
        'Install MySQL 9.7',
    ],
};
const took = [4000, 31_000, 12_000, 2000, 48_000, 1000, 2000, 3000, 22_000, 9000, 41_000];

/** The steps of one server, where `at` is the one that runs, or that failed. */
const until = (role, at, status = 'running') =>
    steps[role].map((label, index) => ({
        key: label,
        label,
        ...(index < at
            ? { status: 'ok', duration_ms: took[index] }
            : index === at
              ? { status, ...(status === 'running' && { started_at: ago(14) }) }
              : { status: 'pending' }),
    }));

const server = (role, name, over = {}) => ({
    id: `${role}-server`,
    name,
    status: 'ready',
    web_server: 'caddy',
    region: 'fra1',
    provider: 'digitalocean',
    droplet: true,
    ip_address: '203.0.113.24',
    ssh_port: 22,
    size_label: '',
    os_version: '24.04',
    sites: 0,
    steps: until(role, 99),
    failure: null,
    waits_for_you: false,
    reading: {
        at: ago(30),
        mem_used_percent: role === 'app' ? 21 : 38,
        disk_used_percent: role === 'app' ? 6 : 5,
    },
    ...over,
});

const names = {
    short: ['app-1', 'db-1'],
    long: ['acme-logistics-eu-central-production-app', 'acme-logistics-eu-central-production-db1'],
};

const pair = (over = {}, { app, database, name = names.short } = {}) => ({
    id: 'pair',
    state: 'making',
    problem: null,
    message: null,
    detail: null,
    network: null,
    shares_network: true,
    open: false,
    can_test_again: false,
    kind: 'mysql',
    version: '9.7',
    app: server('app', name[0], app),
    database: server('database', name[1], database),
    ...over,
});

const onItsWay = {
    app: { status: 'provisioning', steps: until('app', 8) },
    database: { status: 'provisioning', steps: until('database', 7) },
};
const refused = {
    status: 'waiting',
    steps: until('database', 0, 'failed'),
    failure: {
        part: 'droplet',
        message: 'DigitalOcean has no room for this size in this region now. Try again later, or pick another size.',
        detail: 'Size is not available in this region.',
        may_still_run: false,
        url: 'https://cloud.digitalocean.com/droplets',
        scopes: null,
    },
};
const setupFailed = {
    status: 'failed',
    steps: until('app', 4, 'failed'),
    failure: {
        part: 'setup',
        message: 'The setup of this server stopped.',
        detail: 'E: Could not get lock /var/lib/dpkg/lock-frontend. It is held by process 1187 (unattended-upgr).',
        may_still_run: true,
        url: 'https://cloud.digitalocean.com/droplets/1',
        scopes: null,
    },
};
const token = {
    ...refused,
    failure: {
        ...refused.failure,
        message: 'The token may not create droplets. Make a new token with every scope in the list.',
        detail: null,
        scopes: ['droplet:create', 'droplet:read', 'vpc:read'],
    },
};

const states = {
    making: pair({}, onItsWay),
    'making-long': pair({}, { ...onItsWay, name: names.long }),
    unclear: pair({ unclear: true }, { database: { steps: until('database', 10, 'pending') } }),
    'unclear-long': pair(
        { unclear: true },
        { database: { steps: until('database', 10, 'pending') }, name: names.long },
    ),
    testing: pair({ state: 'testing', open: true }),
    connected: pair({ state: 'connected', network: 'private' }),
    'connected-long': pair({ state: 'connected', network: 'private' }, { name: names.long }),
    encrypted: pair({ state: 'connected', network: 'encrypted', shares_network: false }),
    'one-failed': pair({ shares_network: null }, { app: onItsWay.app, database: refused }),
    'one-failed-long': pair({}, { app: setupFailed, name: names.long }),
    'token-failed': pair({ shares_network: null }, { database: token }),
    'mysql-failed': pair(
        {
            state: 'failed',
            problem: 'database',
            message: 'The database program could not be installed.',
            detail: 'The server has 512 MB of free storage, and MySQL needs 2 GB.',
        },
        { database: { steps: until('database', 10, 'failed') } },
    ),
    unreachable: pair({
        state: 'failed',
        problem: 'unreachable',
        message:
            'The app server could not reach the database server, neither over the private network nor over the internet. Look for a firewall at DigitalOcean that covers these droplets.',
        detail: 'Timed out after 5 seconds.',
    }),
    untested: pair({
        state: 'failed',
        problem: 'agent',
        message: 'The agent on the database server can’t test this yet. The first site you make tests the connection.',
    }),
    waits: pair(
        {},
        { app: { status: 'waiting', steps: until('app', 2), waits_for_you: true }, database: onItsWay.database },
    ),
};

const GIB = 1024 ** 3;
const none = { sites_up: 0, sites_down: 0, sites_deploying: 0, sites_waiting: 0 };
const listed = (made) =>
    ['app', 'database'].map((role) => ({
        id: made[role].id,
        name: made[role].name,
        role,
        status: made[role].status,
        provider: 'digitalocean',
        region: 'fra1',
        unreachable_since: null,
        reached_at: null,
        open_alerts: [],
        sites: 0,
        sites_down: 0,
        memory: role === 'app' ? [0.4 * GIB, 1.9 * GIB] : [0.8 * GIB, 3.8 * GIB],
        storage: role === 'app' ? [3 * GIB, 48 * GIB] : [4 * GIB, 77 * GIB],
        databases: [],
        stopped: [],
    }));

export const pairPages = (project) => [
    { name: 'server-plan', path: '/servers/create?servers=part' },
    { name: 'droplet', path: '/servers/create/digitalocean', props: order },
    { name: 'droplet-part', path: '/servers/create/digitalocean?servers=part', props: order },
    { name: 'droplet-loading', path: create, props: { missing_address: null, account } },
    { name: 'server-pair', path: create, props: order, press: ['Region', 'Frankfurt 1'] },
    { name: 'server-pair-postgresql', path: create, props: order, press: ['PostgreSQL'] },
    { name: 'server-pair-mariadb', path: create, props: order, press: ['MariaDB'] },
    { name: 'server-pair-errors', path: create, props: order, press: ['Create both servers'] },
    { name: 'server-pair-price', path: create, props: order, press: ['Region', 'Frankfurt 1', 'Create both servers'] },
    ...Object.entries(states).map(([name, made]) => ({
        name: `pair-${name}`,
        path: `/projects/${project}`,
        props: {
            making: [made],
            counts: none,
            servers: listed(made),
            links: [],
            sites: [],
            deployments: [],
            site_problems: [],
            site_problems_total: 0,
        },
    })),
];
