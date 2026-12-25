// An app server and a database server that somebody has already: the form, their two commands, and how they get connected.

const MINUTE = 60_000;
const GIB = 1024 ** 3;
const works = new Date(Date.now() + 58.7 * MINUTE).toISOString();
const over = new Date(Date.now() - 5 * MINUTE).toISOString();
const ago = (seconds) => new Date(Date.now() - seconds * 1000).toISOString();

const names = {
    short: ['app-1', 'db-1'],
    long: ['acme-logistics-eu-central-production-app-server-and-queue-01', 'acme-logistics-eu-central-production-db1'],
};
const roles = ['app', 'database'];
const addresses = { app: '203.0.113.24', database: '203.0.113.31' };

/** What a new command answers, for each of the two. */
const answers = Object.fromEntries(
    roles.map((role) => {
        const url = `https://panel.example.com/connect/${role === 'app' ? 'Qm7xT2vLr9KpWc4N' : 'Vb8nK3wZs6HtYd1P'}zHf8Yb3JsDg6RaVe1UtXo5MiEk0SwBqP`;
        return [
            `/${role}-server/connect`,
            {
                id: `${role}-server`,
                command: `curl -fsSL ${url} | sudo bash`,
                wget_command: `wget -qO- ${url} | sudo bash`,
                expires_at: works,
            },
        ];
    }),
);
const press = { app: 'Get a new app command', database: 'Get a new database command' };

const checkNames = [
    'Ubuntu 24.04 or 26.04',
    'x86-64 processor',
    'systemd',
    'Virtual or physical server',
    'Disk space',
    'Panel reachable',
    'Public IP',
    'OpenSSH port',
    'SSH host key',
    'Root key login',
    'Memory',
    'Ubuntu mirrors',
    'Panel SSH key',
];
const checks = (failed = []) => checkNames.map((name) => [name, failed.includes(name) ? 'failed' : 'ok']);

const steps = {
    app: [
        ['connect', 'Connect to the server'],
        ['packages', 'Install base packages'],
        ['sokmo_user', 'Create the sokmo user'],
        ['ssh_keys_only', 'Allow SSH keys only'],
        ['firewall', 'Open ports 22, 80 and 443'],
        ['caddy', 'Install Caddy'],
        ['agent', 'Switch to the Sokmo agent'],
    ],
    database: [
        ['connect', 'Connect to the server'],
        ['packages', 'Install base packages'],
        ['sokmo_user', 'Create the sokmo user'],
        ['ssh_keys_only', 'Allow SSH keys only'],
        ['postgresql', 'Install PostgreSQL'],
        ['firewall', 'Open port 22'],
        ['agent', 'Switch to the Sokmo agent'],
        ['mysql', 'Install MySQL 9.7'],
    ],
};
const until = (role, at) =>
    steps[role].map(([key, label], index) => ({
        key,
        label,
        ...(index < at
            ? { status: 'ok', duration_ms: 9000 }
            : index === at
              ? { status: 'running', started_at: ago(14) }
              : { status: 'pending' }),
    }));

const waits = { expires_at: works, reported: false, active: true, checks: [], failures: [] };
const answered = { ...waits, reported: true, active: false, checks: checks() };
const measured = {
    app: { ip_address: addresses.app, size_label: '3915 MB · 2 vCPU · 79 GB', os_version: '24.04' },
    database: { ip_address: addresses.database, size_label: '7940 MB · 4 vCPU · 158 GB', os_version: '24.04' },
};

const at = {
    waiting: (role) => ({ steps: until(role, -1) }),
    expired: (role) => ({ steps: until(role, -1), connection: { ...waits, active: false, expires_at: over } }),
    setup: (role) => ({
        ...measured[role],
        status: 'provisioning',
        steps: until(role, 5),
        connection: answered,
    }),
    ready: (role) => ({ ...measured[role], status: 'ready', steps: until(role, 99), connection: answered }),
    here: (role) => ({
        ...measured[role],
        status: 'ready',
        steps: until(role, 99),
        connection: undefined,
        sites: role === 'app' ? 3 : 0,
    }),
    failed: (role) => ({
        ...measured[role],
        steps: until(role, -1),
        connection: {
            ...waits,
            reported: true,
            checks: checks(['Disk space']),
            failures: ['Free up at least 2 GB of disk space.'],
        },
    }),
};
const found = (name, kind, effect, ports) => ({ name, kind, effect, ports, running: true });
const oldMysql = (app, known = true) => ({
    ...measured.database,
    steps: until('database', -1),
    connection: answered,
    waits_for_you: true,
    question: {
        programs: [found('mysql', 'database', 'closed', [3306])],
        postgresql: 18,
        keep: { ports: [3306], app, known },
    },
});
const inUse = {
    ...measured.app,
    steps: until('app', -1),
    connection: answered,
    waits_for_you: true,
    question: {
        programs: [found('nginx', 'web', 'replaced', [80, 443]), found('mariadb', 'database', 'stays', [])],
        postgresql: null,
    },
};

const server = (role, name, over) => ({
    id: `${role}-server`,
    name,
    status: 'waiting',
    web_server: 'caddy',
    region: null,
    provider: 'custom',
    droplet: false,
    ip_address: '0.0.0.0',
    ssh_port: 22,
    size_label: '',
    os_version: null,
    sites: 0,
    connection: waits,
    failure: null,
    waits_for_you: false,
    ...over,
});
const pair = (app, database, { name = names.short, ...over } = {}) => ({
    id: 'pair',
    state: 'making',
    problem: null,
    message: null,
    detail: null,
    network: null,
    shares_network: null,
    open: false,
    can_test_again: false,
    kind: 'mysql',
    version: '9.7',
    app: server('app', name[0], app),
    database: server('database', name[1], database),
    ...over,
});
const ready = [at.ready('app'), at.ready('database')];
const waiting = [at.waiting('app'), at.waiting('database')];
const both = { answers, press: [press.app, press.database] };

const states = {
    'wait-both': [pair(...waiting), both],
    'wait-both-long': [pair(...waiting, { name: names.long }), both],
    'wait-wget': [pair(...waiting), { answers, press: [...both.press, 'wget'] }],
    'wait-reloaded': [pair(...waiting)],
    'wait-expired': [pair(at.setup('app'), at.expired('database'))],
    'wait-database': [pair(at.ready('app'), at.waiting('database')), { answers, press: [press.database] }],
    'wait-here': [pair(at.here('app'), at.waiting('database')), { answers, press: [press.database] }],
    'wait-setup': [pair(at.setup('app'), at.setup('database'), { name: names.long })],
    'wait-failed': [pair(at.setup('app'), at.failed('database')), { answers, press: [press.database] }],
    'wait-failed-reloaded': [pair(at.setup('app'), at.failed('database'))],
    'wait-unclear': [
        pair(
            at.ready('app'),
            {
                ...at.ready('database'),
                steps: at
                    .ready('database')
                    .steps.map((step) => (step.key === 'mysql' ? { ...step, status: 'pending' } : step)),
            },
            { unclear: true },
        ),
    ],
    'wait-old-mysql': [pair(at.setup('app'), oldMysql('app-1'))],
    'wait-old-mysql-long': [pair(at.setup('app'), oldMysql(names.long[0]), { name: names.long })],
    'wait-old-mysql-first': [pair(at.waiting('app'), oldMysql('app-1', false))],
    'wait-in-use': [pair(inUse, at.waiting('database'))],
    'wait-viewer': [pair(at.waiting('app'), oldMysql('app-1')), { viewer: true }],
    'done-testing': [pair(...ready, { state: 'testing', open: true })],
    'done-private': [pair(...ready, { state: 'connected', network: 'private' })],
    'done-encrypted': [pair(...ready, { state: 'connected', network: 'encrypted', can_test_again: true })],
    'done-encrypted-long': [
        pair(...ready, { state: 'connected', network: 'encrypted', can_test_again: true, name: names.long }),
    ],
};

const none = { sites_up: 0, sites_down: 0, sites_deploying: 0, sites_waiting: 0 };
const listed = (made) =>
    roles.map((role) => ({
        id: made[role].id,
        name: made[role].name,
        role,
        status: made[role].status,
        provider: 'custom',
        region: null,
        unreachable_since: null,
        reached_at: null,
        open_alerts: [],
        sites: made[role].sites,
        sites_down: 0,
        memory: role === 'app' ? [0.9 * GIB, 3.8 * GIB] : [1.6 * GIB, 7.8 * GIB],
        storage: role === 'app' ? [6 * GIB, 77 * GIB] : [9 * GIB, 154 * GIB],
        databases: [],
        stopped: [],
    }));

const databases = [
    {
        kind: 'mysql',
        suggested: '9.7',
        versions: [
            { version: '9.7', until: '2034-04-30' },
            { version: '8.4', until: '2032-04-30' },
        ],
        least_memory_mb: 2048,
    },
    {
        kind: 'mariadb',
        suggested: '12.3',
        versions: [
            { version: '12.3', until: '2029-06-12' },
            { version: '11.8', until: '2028-06-04' },
        ],
        least_memory_mb: 1024,
    },
    {
        kind: 'postgresql',
        suggested: '18',
        versions: [
            { version: '18', until: '2030-11-14' },
            { version: '17', until: '2029-11-08' },
        ],
        least_memory_mb: 1024,
    },
];

/** Servers of the project that have no partner: `many` for a team with twenty of them. */
const inSokmo = (project, { many = false, name = names.short } = {}) =>
    Array.from({ length: many ? 20 : 2 }, (_, index) => {
        const keeps = index % 2 === 1;
        const number = Math.floor(index / 2) + 1;
        return {
            id: `server-${index}`,
            name: index < 2 ? name[index] : `${keeps ? 'db' : 'app'}-${number}`,
            project_id: project,
            keeps,
            provider: index % 4 < 2 ? 'digitalocean' : 'custom',
            region: index % 4 < 2 ? 'fra1' : null,
            ip_address: `203.0.113.${24 + index}`,
            memory: [(keeps ? 1.6 : 0.9) * GIB, (keeps ? 7.8 : 3.8) * GIB],
            storage: [6 * GIB, 77 * GIB],
            web_server: 'caddy',
            sites: keeps ? 0 : 3,
            program: keeps ? 'mysql' : 'postgresql',
            version: keeps ? '8.4' : '18',
        };
    });

export function ownPairPages(project) {
    const form = (name, servers, more = {}) => ({
        name: `own-form-${name}`,
        path: `/servers/create?servers=two&project=${project}`,
        props: { missing_address: null, attempt: 'attempt', pair_databases: databases, pair_servers: servers },
        ...more,
    });
    return [
        form('both-new', inSokmo(project)),
        form('first-servers', []),
        form('postgresql', [], { press: ['PostgreSQL'] }),
        form('mariadb', [], { press: ['MariaDB'] }),
        form('app-here', inSokmo(project), { press: ['Already in Sokmo'] }),
        form('app-here-long', inSokmo(project, { name: names.long }), { press: ['Already in Sokmo'] }),
        form('app-here-open', inSokmo(project, { many: true }), { press: ['Already in Sokmo', 'app-1'] }),
        ...Object.entries(states).map(([name, [made, { viewer, ...more } = {}]]) => ({
            name: `own-${name}`,
            path: `/projects/${project}`,
            ...more,
            props: {
                ...(viewer && { teams: [{ id: 'active', name: 'Acme', role: 'member' }] }),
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
}
