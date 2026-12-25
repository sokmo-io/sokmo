// The pages Logs, Updates and Tuning of a server that has MariaDB beside PostgreSQL.

const ago = (minutes) => new Date(Date.now() - minutes * 60_000).toISOString();
const long = 'acme-logistics-customer-portal-for-europe-and-the-middle-eas';
const programs = [
    { kind: 'postgresql', version: '18', state: 'ready' },
    { kind: 'mariadb', version: '12.3', state: 'ready', restart_pending: false },
];

/** What MariaDB writes at a start, with a warning for one app that goes on and on. */
const start = [
    '[Note] Starting MariaDB 12.3.4-MariaDB-ubu2404 source revision 8f2c41d as process 1184',
    '[Note] InnoDB: Compressed tables use zlib 1.3',
    '[Note] InnoDB: Initializing buffer pool, total size = 512.000MiB, chunk size = 8.000MiB',
    '[Note] InnoDB: Completed initialization of buffer pool',
    '[Note] InnoDB: log sequence number 48211907; transaction id 90412',
    '[Note] Server socket created on IP: 127.0.0.1, port: 3306.',
    '[Note] /usr/sbin/mariadbd: ready for connections.',
];
const lines = Array.from({ length: 48 }, (_, n) => ({
    t: ago(48 - n),
    msg:
        n < start.length
            ? `${n} ${start[n]}`
            : n % 11 === 5
              ? `${n} [ERROR] InnoDB: Record lock wait timeout exceeded for ${long}.warehouse_label_printer_connections`
              : `${n} [Warning] Aborted connection ${900 + n} to db: '${n % 3 ? 'shop' : long}' user: 'shop' host: 'localhost' (Got timeout reading communication packets)`,
}));

const tuning = {
    plan: [
        { id: 'shop', name: 'shop', runtime: 'php' },
        { id: 'api', name: 'api', runtime: 'rust' },
    ],
    stay: [
        { name: long, why: 'mariadb' },
        { name: 'blog', why: 'mariadb' },
        { name: 'docs', why: 'other_server' },
    ],
    direct: 0,
    back: [],
    changed_since: [],
    run: null,
    problem: null,
    postgres: true,
    memory: { total: 3915, system: 384, databases: 512, two: true, sites: 2331 },
    values: { database_memory: 512, connections: 100, php_processes: 14, php_code_cache: 256 },
};

export const mariadbStates = (server, liveLogOf) => [
    {
        name: 'server-logs-mariadb',
        path: `/servers/${server}/logs?source=mariadb`,
        props: {
            logs: {
                sources: ['web-server', 'postgresql', 'mariadb', 'system', 'agent'],
                agent_needed: null,
                sites_live: false,
            },
        },
        answers: { '/logs/stream': liveLogOf(lines) },
    },
    {
        name: 'server-updates-mariadb',
        path: `/servers/${server}/updates`,
        props: {
            server: { programs, unreachable_since: null },
            reading: { at: ago(1), reboot_required: false, uptime_seconds: 7_776_000 },
            updates: {
                state: 'behind',
                looked_at: ago(200),
                sources: [
                    {
                        kind: 'mariadb',
                        name: 'deb.mariadb.org',
                        read_at: ago(3000),
                        problem: 'unreachable',
                        current: false,
                    },
                ],
                waiting: [
                    { kind: 'mariadb', program: '12.3', release: '12.3.5', packages: 6 },
                    { kind: 'ubuntu_security', packages: 4 },
                ],
                skipped: 0,
                agent_needed: '0.13.0',
                old_files: [{ kind: 'mysql', name: 'mariadb.service', php: false }],
            },
            installs: {
                more: 0,
                list: [
                    {
                        id: 1,
                        at: ago(190),
                        restarted: false,
                        automatic: true,
                        programs: [{ name: 'MariaDB', from: '12.3.3', to: '12.3.4', packages: 6 }],
                        more_programs: 0,
                        sites: 12,
                        stopped: [],
                        more_stopped: 0,
                        services: [],
                    },
                ],
            },
        },
    },
    { name: 'server-tuning-mariadb', path: `/servers/${server}/tuning`, props: { tuning } },
];
