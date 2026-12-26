// "Connect your server" in every state: with and without its command, failed checks, another host key, and the setup.

const MINUTE = 60_000;
// A command works for one hour, and this one is a little older than a minute.
const works = new Date(Date.now() + 58.7 * MINUTE).toISOString();
const over = new Date(Date.now() - 5 * MINUTE).toISOString();
const longName = 'acme-logistics-eu-central-production-app-server-and-queue-01';

const commandFrom = (panel) => {
    const url = `https://${panel}/connect/Qm7xT2vLr9KpWc4NzHf8Yb3JsDg6RaVe1UtXo5MiEk0SwBqP`;
    return {
        '/connect': {
            id: 'server',
            command: `curl -fsSL ${url} | sudo bash`,
            wget_command: `wget -qO- ${url} | sudo bash`,
            expires_at: works,
        },
    };
};
const answers = commandFrom('panel.example.com');
const press = ['Get a new command'];

const postgresql = { kind: 'postgresql', version: '18', state: 'ready' };
const mysql = { kind: 'mysql', version: '9.7', state: 'ready' };

const names = [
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
const checks = (failed = [], more = []) => [
    ...names.map((name) => [
        name,
        failed.includes(name) ? 'failed' : name === 'Panel SSH key' && failed.length ? 'skipped' : 'ok',
    ]),
    ...more,
];

const waits = { expires_at: works, reported: false, active: true, checks: [], failures: [] };
const answered = { ...waits, reported: true, active: false, checks: checks() };
const foundKeys = [
    { comment: 'alex@macbook', kind: 'ED25519', fingerprint: 'SHA256:9mQ0fJ7s2bWcXkTzRv4LhYd8NpAeUg1oKiSx5tBvCqE' },
    {
        comment: 'deployment-automation@acme-logistics-tracking-events.example.com',
        kind: 'RSA',
        fingerprint: 'SHA256:Wm4cHn8Qk2vJtY6rZs0LpXa3EoGd9UfBi7KxTq5RhNg',
    },
    { comment: '', kind: 'ED25519', fingerprint: 'SHA256:b7TqXr1LmZk5WcVn9HsPd3YgJf6EaUo8RiKt2QxBvMw' },
];
const myKey = { id: 'mac', name: 'alex@macbook', fingerprint: foundKeys[0].fingerprint };
const small = {
    ...waits,
    reported: true,
    checks: checks(['Ubuntu 24.04 or 26.04', 'Memory', 'Ubuntu mirrors']),
    failures: [
        'Sokmo supports Ubuntu 24.04 and 26.04 LTS, and this server runs Ubuntu 22.04.5 LTS. Use a server with one of these versions.',
        'Needs at least 1 GB of RAM (found 481 MiB)',
        'Cannot reach apt mirror http://mirrors.eu-central.provider.example.com/ubuntu-ports/dists/noble-security.',
    ],
};
const found = (name, kind, effect, ports) => ({ name, kind, effect, ports, running: true });
const oldMysql = { asks: true, programs: [found('mysql', 'database', 'closed', [3306])] };
const inUse = {
    asks: true,
    programs: [
        found('nginx', 'web', 'replaced', [80, 443]),
        found('mariadb', 'database', 'stays', []),
        found('acme-logistics-tracking-events-1', 'other', 'closed', [3000, 3001, 8080, 8443, 9000]),
    ],
};
const blocked = {
    asks: true,
    programs: [
        { ...found('nginx', 'web', 'in_the_way', [80, 443]), blocks: [80, 443] },
        // Only its own server reaches it.
        { ...found('acme-logistics-postgres-tunnel-1', 'other', 'in_the_way', []), blocks: [5432] },
    ],
};
const measured = { ip_address: '203.0.113.24', size_label: '3915 MB · 2 vCPU · 79 GB', os_version: '26.04' };

const droplet = {
    state: 'active',
    problem: null,
    message: null,
    detail: null,
    region: 'Frankfurt 1',
    size: 's-2vcpu-4gb',
    price_monthly: '24.00',
    ip_address: '203.0.113.24',
    tag: 'sokmo-7f3a',
    url: 'https://cloud.digitalocean.com/droplets',
    created: true,
    may_still_run: true,
    stalled: true,
};

const step = (position, label, status, more = {}) => ({ position, label, status, ...more });
const setup = [
    step(1, 'Connect over SSH', 'ok', { duration_ms: 1900, output: 'Connected to app-1 as root' }),
    step(2, 'Install packages', 'ok', { duration_ms: 48_000 }),
    step(3, 'Create the sokmo user', 'ok', { duration_ms: 1200 }),
    step(4, 'Allow SSH keys only', 'ok', { duration_ms: 900 }),
    step(5, 'Install PostgreSQL', 'running', {
        started_at: new Date(Date.now() - 21_000).toISOString(),
        output: 'Setting up postgresql-18 (18.1-1.pgdg26.04+1) ...',
    }),
    step(6, 'Set up the firewall', 'pending'),
    step(7, 'Install the web server', 'pending'),
    step(8, 'Switch to the Sokmo agent', 'pending'),
];

/** `path` is a server that is not ready yet. */
export function connectStates(path) {
    const state = (name, server, more = {}) => ({
        name: `connect-${name}`,
        path,
        ...more,
        props: {
            ...more.props,
            server: {
                status: 'waiting',
                name: 'app-1',
                role: 'app_database',
                web_server: 'caddy',
                provider: 'custom',
                ip_address: '0.0.0.0',
                size_label: null,
                os_version: null,
                provision_step: 0,
                programs: [postgresql],
                host_key_fingerprint: null,
                connection: waits,
                ...server,
            },
        },
    });
    const pinned = { ...measured, host_key_fingerprint: 'SHA256:9mQ0fJ7s2bWcXkTzRv4LhYd8NpAeUg1oKiSx5tBvCqE' };
    return [
        state('command', {}, { answers, press }),
        state('wget', {}, { answers, press: [...press, 'wget'] }),
        state(
            'long',
            { name: longName, web_server: 'nginx', programs: [postgresql, mysql], provider: 'hetzner' },
            { answers: commandFrom('sokmo-panel.internal-tools.eu-central.acme-logistics.example.com'), press },
        ),
        state(
            'app-only',
            { name: 'app-2', role: 'app', web_server: 'nginx', programs: [], provider: 'digitalocean' },
            { answers, press },
        ),
        state('database', { name: 'db-small', role: 'database', web_server: null }, { answers, press }),
        state('by-hand', {}, { answers, press: [...press, 'run commands on it'] }),
        state('reopened', {}),
        state('expired', { connection: { ...waits, active: false, expires_at: over } }),
        state('stopped', { connection: { ...waits, active: false } }),
        state(
            'failed',
            { ...pinned, os_version: null, size_label: '481 MB · 1 vCPU · 9 GB', connection: small },
            {
                answers,
                press,
            },
        ),
        state('failed-reopened', {
            ...pinned,
            connection: {
                ...waits,
                reported: true,
                checks: checks(['Panel SSH key'], [['Sokmo agent for this web server', 'failed']]),
                failures: [
                    'The web server you picked needs Sokmo agent 0.14.0, which is not released yet. Pick Caddy under Server options, or run the command again later.',
                ],
            },
        }),
        state('host-key', {
            ...pinned,
            connection: {
                ...answered,
                host_changed: true,
                checks: checks([], [['Host key matches', 'failed']]),
                failures: ['The SSH host key changed. Verify the server before getting a new command.'],
            },
        }),
        state('droplet', {
            ...measured,
            provider: 'digitalocean',
            name: 'shop-app',
            droplet: { ...droplet, stalled: false },
        }),
        state('droplet-command', { provider: 'digitalocean', name: 'shop-app', droplet }, { answers, press }),
        state('address', {
            ...measured,
            connection: {
                ...answered,
                confirmation: { source: '198.51.100.7', address: '203.0.113.24', nonce: 'x' },
            },
        }),
        state('found', {
            ...pinned,
            name: 'db-1',
            role: 'database',
            web_server: null,
            connection: answered,
            found: oldMysql,
        }),
        state('found-in-use', {
            ...pinned,
            name: longName,
            web_server: 'nginx',
            connection: answered,
            found: inUse,
        }),
        state('found-by-hand', { ...pinned, connection: null, found: blocked }),
        state('found-viewer', { ...pinned, connection: answered, found: inUse }, { props: { can_manage: false } }),
        state('found-in-the-way', {
            ...pinned,
            found: blocked,
            connection: {
                ...waits,
                reported: true,
                checks: checks([], [['Room for Sokmo', 'failed']]),
                failures: [
                    'Nginx has the ports 80 and 443, which Caddy needs. Use another server, or stop Nginx there first.',
                    'acme-logistics-postgres-tunnel-1 has port 5432, which PostgreSQL needs. Use another server, or stop acme-logistics-postgres-tunnel-1 there first.',
                ],
            },
        }),
        state('not-looked', {
            ...pinned,
            connection: {
                ...waits,
                reported: true,
                checks: checks([], [['Programs on this server', 'failed']]),
                failures: [
                    'Sokmo could not see which programs run on this server. The command says how to find out why.',
                ],
            },
        }),
        state('twice', {
            connection: {
                ...waits,
                reported: true,
                checks: checks([], [['Not in Sokmo yet', 'failed']]),
                failures: ['This machine is in Sokmo already, as web-1. Run the command on another server.'],
            },
        }),
        state('access', { ...pinned, connection: answered, root_key_choices: [] }),
        state('access-keys', { ...pinned, connection: { ...answered, found_keys: foundKeys }, root_key_choices: [] }),
        state('access-sign-in', {
            ...pinned,
            connection: answered,
            waits_for_sign_in: true,
            root_key_choices: [{ ...myKey, on_root: true, signed_in: false }],
        }),
        state('access-proven', {
            ...pinned,
            connection: answered,
            root_key_choices: [{ ...myKey, on_root: true, signed_in: true }],
        }),
        state('viewer', {}, { props: { can_manage: false } }),
        state(
            'setup',
            { ...pinned, status: 'provisioning', provision_step: 4, connection: answered },
            { props: { steps: setup } },
        ),
        state(
            'setup-waits',
            { ...pinned, status: 'provisioning', provision_step: 0, setup_waits: true, connection: answered },
            {
                props: {
                    steps: setup.map(({ position, label }) => ({ position, label, status: 'pending', output: '' })),
                },
            },
        ),
        ...[
            ['setup-restarts', 'provisioning', 'running'],
            ['setup-restart-failed', 'failed', 'failed'],
        ].map(([name, status, packages]) =>
            state(
                name,
                {
                    ...pinned,
                    status,
                    provision_step: 1,
                    connection: answered,
                    provision_error:
                        status === 'failed'
                            ? 'The server restarted to use its updates and has not answered for 10 minutes. Open its console at your provider, and start the server there if it is off. Then press Retry: setup goes on with the next step and does not restart the server again.'
                            : undefined,
                },
                {
                    props: {
                        steps: setup.map((one) =>
                            one.position === 1
                                ? one
                                : one.position === 2
                                  ? step(2, one.label, packages, {
                                        restarts: true,
                                        output: '[ok] Packages ready\n[info] This server is new, so it restarts once to use the updates.',
                                        ...(packages === 'running'
                                            ? { started_at: new Date(Date.now() - 96_000).toISOString() }
                                            : { duration_ms: 655_000 }),
                                    })
                                  : step(one.position, one.label, 'pending'),
                        ),
                    },
                },
            ),
        ),
        state(
            'setup-failed',
            {
                ...pinned,
                status: 'failed',
                provision_step: 4,
                provision_error:
                    'E: Failed to fetch https://packages.example.com/postgresql-18_18.1-1_amd64.deb 503 Service Unavailable',
                connection: answered,
            },
            {
                props: {
                    steps: setup.map((one) =>
                        one.position === 5 ? { ...one, status: 'failed', started_at: undefined } : one,
                    ),
                },
            },
        ),
    ];
}
