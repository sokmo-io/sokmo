/*
 * What check.mjs opens. `path` is a real address of the demo panel. `component` and `props` change
 * the page data on its way to the browser, for pages that need a setup the demo data does not have
 * (another person's sign-in, GitHub, a bucket). `answers` are what the page gets when it asks an address
 * with that text in it, and `press` are buttons to press before the page is measured. `send` is typed into the open
 * dialog, whose form is then sent (only with an answer in `answers`). `seen` are fields that have to be on the
 * screen without scrolling where it is at least 800 px tall. `open` names buttons that open a dialog without
 * saying so in aria-haspopup; the ones that do are found and opened by themselves.
 */
import { readFileSync } from 'node:fs';

import { arrivalPages } from './arrivalStates.mjs';
import { backupStates } from './backupStates.mjs';
import { buildCreatePages, buildDeployPages, buildServerPages, buildSettingsPages } from './buildStates.mjs';
import { connectStates } from './connectStates.mjs';
import { deployPages } from './deployChanges.mjs';
import { phpExtensions } from './phpExtensions.mjs';
import { mariadbStates } from './mariadbStates.mjs';
import { projectStates } from './projectStates.mjs';
import { ownPairPages } from './ownPairStates.mjs';
import { allSecurityPages, securityPages } from './securityPages.mjs';
import { tuningPages } from './tuningPages.mjs';
import { protectionPages } from './protectionStates.mjs';
import { horizonPages } from './horizonStates.mjs';
import { queuePages } from './queueStates.mjs';
import { redisCreatePages, redisPages } from './redisStates.mjs';
import { pairPages } from './serverPairs.mjs';
import { visitorPages } from './visitors.mjs';

/** The build file that Sokmo offers, as the panel writes it. */
const buildFile = (runtime, name) => ({
    runtime,
    text: readFileSync(new URL(`../../tests/fixtures/build-files/${name}.yml`, import.meta.url), 'utf8'),
});
const buildFiles = {
    php: buildFile('php', 'php-pnpm-named-nvmrc'),
    rust: buildFile('rust', 'rust-npm'),
    go: buildFile('go', 'go-npm-no-lock-file'),
};
const soon = new Date(Date.now() + 9e6).toISOString();
const minutesAgo = (minutes) => new Date(Date.now() - minutes * 6e4).toISOString();
const before = new Date(Date.now() - 9e6).toISOString();

/** A release of the panel that closes what the running version has open. */
const holes = [
    'Anyone with a link could read the log of a deploy.',
    'A viewer of a team could restart its servers, also those that belong to a project which is hidden from this person.',
    'A backup file could be downloaded for an hour after its site was removed.',
    'Someone who knows an address could see that it has an account.',
];

const urgent = { problems: holes, closed_by: 'v19.10.11', gone: false, later: false, looks: true };

const longText =
    'The service answered 403 AccessDenied for https://s3.eu-central-003.storage.example.com/acme-logistics';

const githubApp = {
    name: 'Sokmo panel.acme-labs.example',
    html_url: 'https://github.com/apps/sokmo-panel-acme-labs-example',
    install_url: 'https://github.com/apps/sokmo-panel-acme-labs-example/installations/new',
    installed: true,
};

/** What GitHub says about an app that reads these repositories. */
const connected = (names) => ({
    state: 'installed',
    account: 'acme-labs',
    repositories: names.map((name) => ({
        full_name: `acme-labs/${name}`,
        sites: { shop: 1, 'service-4': 12 }[name] ?? 0,
    })),
    settings_url: 'https://github.com/organizations/acme-labs/settings/installations/1',
    permissions: { actions: 'read', contents: 'read', metadata: 'read' },
});

const githubPage = (name, github, app = {}) => ({
    name,
    path: '/github',
    props: {
        app: { ...githubApp, ...app },
        github,
    },
});

const backupSetup = {
    storage: [
        {
            id: 'a',
            name: 'Acme Logistics Europe customer uploads and backups',
            bucket: 'acme-logistics-europe',
            prefix: 'production',
        },
    ],
    backup_key: { public_key: `age1${'q'.repeat(58)}`, downloaded_at: before },
    can_download_key: true,
    can_manage: true,
    code: 'acme-logistics-europe/customer-support-and-warehouse-synchronisation',
};
const backupRows = [
    { status: 'queued', deploy_stops: 2 },
    { status: 'succeeded', bytes: 734_003_200 },
    { status: 'failed', attempt: 2, error: longText, stopped_at: 'bucket' },
    { status: 'expired', bytes: 734_003_200 },
].map((row, id) => ({
    id: String(id),
    site_id: null,
    site_name: 'Acme Logistics Europe customer support',
    domain: 'customer-support.europe.acme-logistics.example.com',
    database: 'customer_support_europe_acme_logistics',
    error: null,
    actor: 'The schedule',
    bytes: null,
    postgres_version: 18,
    program: 'postgresql',
    release: null,
    unsteady: [],
    restore_off: null,
    storage: 'Acme Logistics Europe customer uploads and backups',
    bucket: 'acme-logistics-europe',
    object_key: 'production/sokmo/backups/customer-support.europe.acme-logistics.example.com/2026.dump.age',
    file_name: 'customer-support.europe.acme-logistics.example.com-2026.dump.age',
    trigger: 'schedule',
    first: false,
    sent: false,
    attempt: 1,
    deploy_stops: 0,
    start_after: null,
    created_at: before,
    started_at: before,
    finished_at: before,
    tested_at: null,
    tested_tables: null,
    tested_rows: null,
    stopped_at: null,
    room_needed: 98_734_003_200,
    silent_server: null,
    ...row,
}));

const repository = 'acme-logistics-europe/customer-support-and-warehouse-synchronisation';
const found = (value, file) => ({ value, certainty: 'found', file });
const guessed = (value, file) => ({ value, certainty: 'guessed', file });
const missing = { value: null, certainty: 'not_found', file: null };
const app = {
    lacking: [],
    looks_like: null,
    php: null,
    frontend: found({ pages: 'inertia', library: 'react' }, 'package.json'),
    package_manager: guessed('pnpm', 'pnpm-lock.yaml'),
    node: found('^22.18.0 || ^24.11.0 || >=26.0.0', 'package.json'),
    database: guessed('mariadb', '.env.example'),
    running: ['queue', 'scheduler', 'reverb'].map((feature) => ({
        feature,
        certainty: 'found',
        file: 'src/console/mod.rs',
        supported: feature !== 'reverb',
    })),
    environment: {
        file: '.env.example',
        names: 70,
        asked: Array.from({ length: 12 }, (_, n) => `WAREHOUSE_SYNCHRONISATION_PARTNER_${n}_CLIENT_SECRET`),
        more: 9,
    },
    unread: ['composer.lock', 'package.json'],
};

/** A server with PostgreSQL that has, gets or could get MySQL or MariaDB. */
const postgres = {
    kind: 'postgresql',
    version: '18',
    release: '18.1',
    state: 'ready',
    running: true,
    connections: 27,
    max_connections: 100,
    until: '2030-11-14',
};
const mysql = {
    kind: 'mysql',
    version: '9.7',
    release: '9.7.4',
    state: 'ready',
    running: true,
    connections: 0,
    max_connections: 60,
    until: '2034-04-30',
};
const mariadb = {
    ...mysql,
    kind: 'mariadb',
    version: '12.3',
    release: '12.3.4',
    connections: 12,
    until: '2029-06-12',
};
const mysqlMemory = { kind: 'mysql', now: 224, most: 736 };
const mariadbMemory = { kind: 'mariadb', now: 110, most: 688 };
const eitherMemory = [mysqlMemory, mariadbMemory];
const databaseMemory = (more) => ({
    total: 3915,
    kept: 640,
    sites: true,
    programs: [{ kind: 'postgresql', now: 212, most: 896 }],
    offered: [],
    ...more,
});
const mysqlOffer = {
    kind: 'mysql',
    suggested: '9.7',
    versions: [
        { version: '9.7', until: '2034-04-30' },
        { version: '8.4', until: '2032-04-30' },
    ],
    refusal: null,
};
const mariadbOffer = {
    kind: 'mariadb',
    suggested: '12.3',
    versions: [
        { version: '12.3', until: '2029-06-12' },
        { version: '11.8', until: '2028-06-04' },
    ],
    refusal: null,
};
const offers = [mysqlOffer, mariadbOffer];
const both = databaseMemory({ programs: [{ kind: 'postgresql', now: 212, most: 640 }, mysqlMemory] });
const mysqlJob = (state, more) => ({
    kind: 'mysql',
    version: '9.7',
    state,
    error: null,
    started_at: before,
    finished_at: null,
    log: [
        { at: before, tone: 'step', text: 'Alexandra Featherstone-Richardson asked for MySQL 9.7' },
        { at: before, tone: 'step', text: 'Installing MySQL 9.7 from its own packages' },
        {
            at: before,
            tone: 'output',
            text: 'Get:1 https://packages.example.com/mysql/apt/ubuntu noble/mysql-9.7-lts amd64 mysql-server 9.7.4-1ubuntu24.04 [2,048 B]',
        },
        { at: before, tone: 'output', text: 'Setting up mysql-server (9.7.4-1ubuntu24.04) ...' },
    ],
    ...more,
});
/** The databases page of a server; `programs` as the server itself has them in its head. */
/** A database program that takes no connections, and what it says when it does not start. */
const stoppedProgram = (used_by, down, more = {}) => ({
    kind: 'mysql',
    since: minutesAgo(4),
    runs: false,
    sites: ['customer-support-and-warehouse-synchronisation-portal', 'shop', 'billing']
        .slice(0, used_by)
        .map((name) => ({ id: name, name })),
    used_by,
    down,
    ...more,
});
const databaseOutage = {
    id: 'outage',
    kind: 'database',
    name: 'MySQL on acme-logistics-eu-central-production-db-01',
    url: '/servers/one',
    since: minutesAgo(4),
    reacted_at: null,
    reacted_by: null,
};
/** Before its first deploy a site names what the example file asks for. */
function firstDeploys(site) {
    // As long as a name may be.
    const long = 'THE_SECRET_KEY_OF_THE_PAYMENT_PROVIDER_FOR_THE_STAGING_SHOP_01_'.repeat(2).slice(0, 128);
    const names = [
        'STRIPE_SECRET',
        'MAPS_KEY',
        long,
        'SEARCH_KEY',
        'SMTP_RELAY_TOKEN',
        'CRM_URL',
        'ERP_USER',
        'ERP_KEY',
    ];
    const filled = [
        'APP_ENV',
        'APP_DEBUG',
        'APP_URL',
        'LOG_CHANNEL',
        'CACHE_STORE',
        'QUEUE_CONNECTION',
        'SESSION_DRIVER',
    ];
    filled.push('DB_CONNECTION', 'DATABASE_URL', 'DB_URL');
    const states = {
        1: { names: ['STRIPE_SECRET'], more: 0 },
        3: { names: names.slice(0, 3), more: 0 },
        30: { names, more: 22 },
        none: { names: [], more: 0 },
        'none-later': { names: [], more: 0 },
        unread: { names: null, more: 0 },
    };
    return Object.entries(states).map(([name, asked]) => ({
        name: `first-deploy-${name}`,
        path: `/sites/${site}`,
        props: {
            can_manage: true,
            deployments: [],
            first_deploy: { filled, app_key: false, in_database: true, first_site: name !== 'none-later' },
            site: { release_id: null, release_sha: null, setup_status: 'ok' },
        },
        answers: { '/environment/asked': asked },
    }));
}

/** Keys whose values are in the JavaScript, after a change of them. */
function browserValues(site) {
    const long = 'VITE_THE_ADDRESS_OF_THE_PAYMENT_PROVIDER_FOR_THE_STAGING_SHOP_01';
    const names = ['VITE_API_URL', 'VITE_MAPS_KEY', 'VITE_STRIPE_SECRET', long];
    const many = [...names, ...Array.from({ length: 26 }, (_, at) => `VITE_VALUE_${at + 1}`)];
    const typed = (key) => (typeof key === 'string' ? { key, type: /SECRET/.test(key) ? 'secret' : 'config' } : key);
    const state = (name, changed, more = {}, kept = changed, leftOut = {}) => ({
        name: `browser-values-${name}`,
        path: `/sites/${site}/environment`,
        props: {
            can_manage: true,
            env_keys: ['APP_NAME', ...kept].map(typed),
            env_next_build: changed.map(typed),
            env_left_out: leftOut,
            site: { runtime: 'php', builds_on: 'github', environment_status: 'applied', ...more },
        },
    });
    return [
        state('php', names.slice(0, 1)),
        state('rust', names, { runtime: 'rust' }),
        state('server', [long], { builds_on: 'server' }),
        state('built-here', names, { builds_on: 'server', builds_frontend: true }),
        state('left-out', names.slice(0, 1), { builds_on: 'server', builds_frontend: true }, names, {
            VITE_MAPS_KEY: 'size',
            VITE_STRIPE_SECRET: 'secret',
            [long]: 'name',
        }),
        state('30', many),
        state(
            'became-secret',
            [{ key: 'VITE_PARTNER_CODE', type: 'config' }],
            { builds_on: 'server', builds_frontend: true },
            [{ key: 'VITE_PARTNER_CODE', type: 'secret' }],
            { VITE_PARTNER_CODE: 'secret' },
        ),
        // One is still there, one was taken out, and so was a secret.
        state('removed', ['VITE_API_URL', 'VITE_OLD_ADDRESS', 'VITE_STRIPE_SECRET'], {}, ['VITE_API_URL']),
    ];
}

/** It answers again, and Sokmo makes sure that it stays. */
const answersAgain = {
    answers_since: minutesAgo(1),
    times: 12,
    reacted_at: minutesAgo(3),
    reacted_by: 'Alexandra Featherstone',
};
const notStarted = {
    kind: 'mysql',
    starting: false,
    log: [
        '2026-12-24T06:14:02.117403Z 0 [ERROR] [MY-012592] [InnoDB] Operating system error number 28 in a file operation.',
        '2026-12-24T06:14:02.117411Z 0 [ERROR] [MY-012595] [InnoDB] The error means the disk is full: No space left on device',
        '2026-12-24T06:14:02.118022Z 0 [ERROR] [MY-010020] [Server] Data Dictionary initialization failed.',
        '2026-12-24T06:14:02.118090Z 0 [ERROR] [MY-010119] [Server] Aborting',
    ],
};
const silentDatabase = {
    kind: 'mysql',
    since: minutesAgo(4),
    runs: false,
    server_id: 'db',
    server_name: 'acme-logistics-eu-central-production-db-01',
};

const programsPage = (programs, more, server) => ({
    server: { ...server, programs: programs.map(({ kind, version, state }) => ({ kind, version, state })) },
    lists: { sites: true, databases: true, backups: true },
    can_manage: true,
    database_programs: {
        programs,
        can_start: true,
        memory: databaseMemory(),
        offers: [],
        installation: null,
        ...more,
    },
});

const longDatabases = Array.from({ length: 9 }, (_, id) => ({
    name: `customer_support_and_warehouse_synchronisation_europe_${id}`,
    site_id: String(id),
    site_name: id % 3 === 0 ? `customer-support-and-warehouse-synchronisation-portal-${id}` : `shop-${id}`,
    status: id === 1 ? 'down' : 'up',
    app_server: 'acme-logistics-eu-central-production-app-server-01',
    app_server_id: 'a',
}));
const longSizes = Object.fromEntries(longDatabases.map(({ name }, id) => [name, 734_003_200 * (9 - id)]));

const serverLogs = ['web-server', 'postgresql', 'system', 'agent'];
const logSteps = ['order', 'cart', 'invoice', 'refund', 'parcel', 'label', 'stock'];
const logLines = Array.from({ length: 60 }, (_, n) => ({
    t: new Date(Date.now() - (60 - n) * 1000).toISOString(),
    msg:
        n % 9 === 4
            ? `[error] ${longText}/customer_support_and_warehouse_synchronisation/${'0123456789'.repeat(12)}`
            : `${logSteps[n % 7]} ${['saved', 'sent', 'checked'][n % 3]} in ${n * 7} ms`,
}));

/** What a live log sends before nobody touched the page for long. */
const liveLogOf = (lines, reason = 'stopped') =>
    [
        `retry: 600000\nevent: state\ndata: ${JSON.stringify({ state: 'live', waiting: lines.length, partial: false })}`,
        `id: 1\nevent: lines\ndata: ${JSON.stringify({ lines, skipped: 0, start: null })}`,
        `event: end\ndata: ${JSON.stringify({ reason })}`,
        '',
    ].join('\n\n');
const liveLog = liveLogOf(logLines);

/** Two hours of a shop: a new error after a deploy, more kinds than fit in five rows, and a stack trace. */
const logStart = Date.now() - 118 * 60_000;
const logAt = (minutes) => new Date(logStart + minutes * 60_000).toISOString();
const busyLog = Array.from({ length: 1200 }, (_, n) => {
    const minutes = n / 10.2;
    const id = `${(n * 7919).toString(16).padStart(8, '0')}-8a52-4a0e-9d3b-5d0c0a4b7a11`;
    const say = (msg) => [{ t: logAt(minutes), msg }];
    if (n > 560 && n % 16 === 3)
        return [
            ...say(
                `production.ERROR: Undefined array key "${['total', 'vat', 'discount', 'weight', 'zone'][n % 5]}" {"exception":"[object] (ErrorException(code: 0)`,
            ),
            ...say('[stacktrace]'),
            ...say(`#0 /srv/app/Http/Controllers/CheckoutController.php(${n}): total()`),
        ];
    if (n % 97 === 5) return say(`production.WARNING: Slow query: ${800 + n} ms on orders`);
    if (n % 240 === 9)
        return say(
            `ERROR shop::customer_support_and_warehouse_synchronisation: ${longText}/${'0123456789'.repeat(8)} ${n}`,
        );
    if (n % 310 === 40) return say(`ERROR sqlx::pool: could not connect to 203.0.113.${n % 7}:5432`);
    if (n % 400 === 41) return say(`production.WARNING: Payment ${id} took ${n} ms`);
    if (n % 500 === 70) return say('production.ERROR: Mail to ana@example.com was refused');
    if (n % 600 === 80) return say('production.ERROR: Disk is full');
    return say(`GET /${logSteps[n % 7]}s/${n} 200 in ${(n * 13) % 90} ms`);
}).flat();
const logDeploy = {
    id: 'a1',
    sha: 'b7e21d0',
    message: 'Show the price with tax',
    trigger: 'push',
    actor: 'Ana',
    status: 'succeeded',
    cause: null,
    findings: null,
    restored_healthy: null,
    duration_ms: 40_000,
    created_at: logAt(54),
};

/** Sites on the backups pages, one in each state. */
const coverage = ['problem', 'unplanned', 'pending', 'good', 'good', 'good', 'unplanned'].map((state, id) => ({
    id: String(id),
    name: `Acme Logistics Europe customer support ${id}`,
    domain: `customer-support-${id}.europe.acme-logistics.example.com`,
    server_id: String(id % 2),
    server: `production-frankfurt-web-server-${id % 2}`,
    project_id: String(id % 2),
    project: `Acme Logistics Europe customer support ${id % 2}`,
    state,
    every: state === 'unplanned' ? 'off' : 'six_hours',
    keep_days: state === 'unplanned' ? null : 90,
    storage: 'a',
    next_run_at: state === 'unplanned' ? null : soon,
    last_good_at: state === 'good' || state === 'problem' ? before : null,
    bytes: 734_003_200,
    needs_agent: id === 6 ? { id: 'a', name: 'production-frankfurt-web-server-1', switching: false } : null,
    active: null,
    reason: state === 'problem' ? longText : null,
    test_failed: id === 3 ? longText : undefined,
    nights: ['sssssssfssmsff', 'uuuuuuuuuuuuuu', 'uuuuuuuuuuuuud', 'ssssssssssssts'][Math.min(id, 3)],
    night_reasons:
        state === 'problem'
            ? [
                  [12, 0],
                  [13, 0],
              ]
            : undefined,
}));

/** The day the backups of many sites were turned on, while their first copies are made. */
const firstDay = Array.from({ length: 60 }, (_, id) => {
    const first = ['opened', 'opened', 'failed', 'unopened', 'opening', 'copying', 'waiting', 'waiting'][(id / 7) | 0];
    const saved = ['opened', 'unopened', 'opening'].includes(first);
    return {
        ...coverage[3],
        id: String(id),
        name: `Acme Logistics Europe customer support ${id}`,
        domain: `customer-support-${id}.europe.acme-logistics.example.com`,
        test_failed: undefined,
        state: first === 'failed' ? 'problem' : saved ? 'good' : 'pending',
        reason: first === 'failed' ? longText : null,
        last_good_at: saved ? before : null,
        active: { copying: 'running', waiting: 'queued' }[first] ?? null,
        nights: `uuuuuuuuuuuuu${first === 'failed' ? 'f' : saved ? 's' : 'd'}`,
        first,
        first_since: minutesAgo(12),
        first_on: { id: String(id % 7), name: `production-frankfurt-database-server-${id % 7}`, provider: 'hetzner' },
    };
});

/** The panel sends it for every server that is ready. */
const withPrograms = (servers) =>
    servers.map((server) => ({
        databases: databaseHost(server.role === 'app' ? [] : [postgres], databaseMemory()),
        ...server,
    }));
/** The create page after a repository was chosen, with what Sokmo read in it. */
const chosen = (
    name,
    project,
    rest,
    { press = [], seen, path = '/sites/create', others = {}, repo = repository, ...props } = {},
) => ({
    name: `site-create-${name}`,
    path,
    press: [repo, ...press],
    seen,
    props: {
        github_connected: true,
        new_programs: newPrograms,
        ...props,
        ...(props.servers && { servers: withPrograms(props.servers) }),
        ...(props.database_servers && { database_servers: withPrograms(props.database_servers) }),
    },
    answers: {
        'create/repositories': {
            repositories: [{ full_name: repo, private: true, pushed_at: before, default_branch: 'main' }],
            settings_url: 'https://github.com/settings/installations/1',
        },
        'create/branches': { branches: ['main', 'feature/the-checkout-page-with-every-payment-method-in-it'] },
        // The first address that fits counts, so a folder and another branch stand before the rest.
        ...others,
        'create/source': {
            binary: null,
            go_command: null,
            workflow: false,
            program: missing,
            project,
            build_files:
                rest.workflow || rest.apps || (project && !project.kind.value && !project.unread.length)
                    ? []
                    : rest.runtime && project
                      ? [buildFiles[rest.runtime]]
                      : Object.values(buildFiles),
            ...rest,
        },
    },
});
const rust = {
    ...app,
    kind: found('laravel_rust', 'Cargo.toml'),
    laravel: found('0.4.0', 'Cargo.lock'),
    language: missing,
};
const program = 'customer-support-and-warehouse-synchronisation-service-europe';
const unsure = { runtime: 'rust', binary: program, program: guessed(program, 'Cargo.toml') };
const phpApp = {
    ...app,
    kind: found('laravel_php', 'composer.json'),
    laravel: found('10.48.22', 'composer.lock'),
    laravel_major: 10,
    language: missing,
    package_manager: missing,
    node: missing,
    frontend: found({ pages: 'livewire', library: null }, 'composer.lock'),
    database: found('postgresql', '.env.example'),
    running: app.running.slice(0, 2),
    unread: [],
    php: {
        asked: found('^8.1', 'composer.json'),
        choices: [
            { version: '8.6', state: 'new', all_until: '2028-12-31', until: '2030-12-31', allowed: true },
            { version: '8.5', state: 'suggested', all_until: '2027-12-31', until: '2029-12-31', allowed: true },
            { version: '8.4', state: 'supported', all_until: '2026-12-31', until: '2028-12-31', allowed: true },
            { version: '8.3', state: 'security_only', all_until: '2025-12-31', until: '2027-12-31', allowed: true },
        ],
        suggested: '8.5',
        reason: 'newest',
        package: null,
        addable_extensions: [],
        missing_extensions: [],
    },
};
const oldServer = {
    id: 'a',
    name: 'production-frankfurt-web-server-1',
    ip_address: '203.0.113.10',
    status: 'ready',
    role: 'app_database',
    sites: 3,
    php_versions: [],
    php_problem:
        'Laravel PHP sites need sokmo-agent 0.13.0 or later, and production-frankfurt-web-server-1 has 0.12.0. Servers install a new agent by themselves within a day of its release.',
};
const longNamed = {
    ...oldServer,
    name: 'acme-logistics-eu-central-production-app-server-01',
    project_id: 'p',
    php_problem: undefined,
};
/** A repository without an app at its top, and what is in its folders. */
const noApp = { ...app, kind: missing, unread: [] };
const shopApp = { folder: 'apps/shop', kind: 'laravel_php', other: null };
const apps = {
    list: [
        shopApp,
        { folder: 'services/customer-support-and-warehouse-synchronisation', kind: 'laravel_rust', other: null },
        { folder: 'services/stock', kind: 'laravel_go', other: null },
        { folder: 'apps/web', kind: null, other: 'nextjs' },
        { folder: 'packages/documentation', kind: null, other: 'astro' },
    ],
    more: 14,
    unread: false,
};
/** What a server has for the database of a new site. */
const databaseHost = (programs, memory, refusals = {}) => ({
    programs: programs.map(({ kind, version, state, until }, index) => ({
        kind,
        version,
        state,
        until,
        sites: index ? ['orders'] : ['api', 'blog', 'customer-support-and-warehouse-synchronisation'],
        used_by: index ? 1 : 14,
    })),
    memory,
    refusals,
});
const roomForMore = databaseMemory({ offered: eitherMemory });
const shopServer = {
    ...longNamed,
    name: 'app-1',
    sites: 2,
    databases: {
        ...databaseHost([postgres], databaseMemory({ kept: 600, offered: eitherMemory })),
        programs: [
            {
                kind: 'postgresql',
                version: '18',
                state: 'ready',
                until: '2030-11-14',
                sites: ['api', 'blog'],
                used_by: 2,
            },
        ],
    },
};
const mysqlApp = {
    ...phpApp,
    laravel: found('13.2.0', 'composer.lock'),
    laravel_major: 13,
    frontend: found({ pages: 'inertia', library: 'react' }, 'package.json'),
    database: found('mysql', '.env.example'),
};
const keepers = [
    ['production-frankfurt-shared-database-server-1', [postgres], roomForMore],
    ['production-frankfurt-shared-database-server-2', [postgres, mysql], both],
    ...Array.from({ length: 18 }, (_, n) => [`db-${n + 3}`, [postgres], roomForMore]),
].map(([name, programs, memory], n) => ({
    id: `db-${n}`,
    name,
    project_id: 'p',
    databases: databaseHost(programs, memory && { ...memory, sites: false }),
}));
const appOnly = { ...longNamed, role: 'app', databases: databaseHost([], databaseMemory({ programs: [] })) };
const newPrograms = offers.map(({ kind, suggested, versions }) => ({ kind, suggested, versions }));
const notBoth = (there) => `${there} is on this server already. A server has MySQL or MariaDB, not both.`;
const rustApp = { ...mysqlApp, kind: found('laravel_rust', 'Cargo.toml'), database: found('mariadb', 'compose.yaml') };
const withDatabase = (name, props, project = mysqlApp) =>
    chosen(
        `database-${name}`,
        project,
        { runtime: 'php', workflow: true, workflow_php: '8.5' },
        { path: '/sites/create?server=a', ...props },
    );
const longServer = (databases) => [{ ...longNamed, databases }];
/** The database of a new site, in each way it can stand on its server. */
const databaseChoices = [
    withDatabase('new', { repo: 'acme/shop', servers: [shopServer] }),
    withDatabase('other', { repo: 'acme/shop', servers: [shopServer], press: ['PostgreSQL'] }),
    withDatabase('long', { servers: longServer(databaseHost([postgres], roomForMore)) }),
    withDatabase('server-name', {
        servers: longServer(databaseHost([postgres], roomForMore)).map((server) => ({
            ...server,
            name: 'production-west-warehouse-application-database-replica-00001',
        })),
    }),
    withDatabase('mariadb', { servers: longServer(databaseHost([postgres], roomForMore)), press: ['MariaDB'] }),
    withDatabase(
        'mariadb-app',
        { servers: longServer(databaseHost([postgres], roomForMore)) },
        { ...mysqlApp, database: found('mariadb', '.env.example') },
    ),
    chosen(
        'database-three',
        { ...rustApp, laravel: found('0.4.0', 'Cargo.lock') },
        { ...unsure, workflow: true },
        { path: '/sites/create?server=a', servers: longServer(databaseHost([postgres], roomForMore)) },
    ),
    withDatabase(
        'old-laravel',
        { servers: longServer(databaseHost([postgres], roomForMore)) },
        { ...mysqlApp, laravel: found('10.48.22', 'composer.lock'), laravel_major: 10 },
    ),
    withDatabase('there', {
        servers: longServer(databaseHost([postgres, mysql], both, { mariadb: notBoth('MySQL') })),
    }),
    withDatabase('there-mariadb', {
        servers: longServer(
            databaseHost(
                [postgres, mariadb],
                databaseMemory({ programs: [{ kind: 'postgresql', now: 212, most: 640 }, mariadbMemory] }),
                { mysql: notBoth('MariaDB') },
            ),
        ),
    }),
    withDatabase('installing', {
        servers: longServer(
            databaseHost([postgres, { ...mysql, state: 'installing' }], both, { mariadb: notBoth('MySQL') }),
        ),
    }),
    withDatabase('refused', {
        servers: longServer(
            databaseHost(
                [postgres],
                databaseMemory({ total: 961, kept: 384, programs: [{ kind: 'postgresql', now: 90, most: 448 }] }),
                Object.fromEntries(
                    ['MySQL', 'MariaDB'].map((name) => [
                        name.toLowerCase(),
                        `${name} beside PostgreSQL needs a server with 2 GB of memory, and ${longNamed.name} has less.`,
                    ]),
                ),
            ),
        ),
    }),
    withDatabase('reserved', {
        servers: longServer({
            ...databaseHost([postgres], databaseMemory({ offered: [mariadbMemory] }), {
                mysql: `MariaDB 11.8 is only partly installed on ${longNamed.name}, so the server takes no other one. Choose that one, and Sokmo goes on from there.`,
            }),
            reserved: { kind: 'mariadb', version: '11.8' },
        }),
    }),
    withDatabase('unread', { servers: longServer(databaseHost([postgres], null)) }),
    withDatabase('sqlite', { servers: longServer(databaseHost([postgres], roomForMore)), press: ['SQLite'] }),
    withDatabase(
        'fresh',
        { repo: 'acme/shop', servers: [shopServer] },
        { ...mysqlApp, database: guessed('sqlite', '.env.example') },
    ),
    withDatabase('remote', { servers: [appOnly], database_servers: keepers.slice(0, 1) }),
    withDatabase('remote-many', { servers: [appOnly], database_servers: keepers }),
    withDatabase('remote-none', { servers: [appOnly], database_servers: [] }),
    withDatabase('elsewhere', {
        servers: longServer(databaseHost([postgres], roomForMore)),
        database_servers: keepers.slice(0, 2),
        press: ['A database somewhere else, or none', 'Somewhere else, or none'],
    }),
];
const manyApps = [
    'admin',
    'apps/api',
    'apps/billing',
    'apps/customer-support',
    'apps/shop',
    'apps/warehouse',
    'legacy/shop',
    'services/invoices',
    'services/notifications',
    'services/search',
    'services/stock',
].map((folder, index) => ({
    folder,
    kind: ['laravel_php', 'laravel_php', 'laravel_rust', 'laravel_go'][index % 4],
    other: null,
}));
const oneApp = { runtime: null, apps: { list: [shopApp], more: 0, unread: false } };
const plainPhp = {
    ...phpApp,
    laravel: found('13.4.0', 'composer.lock'),
    database: found('postgresql', 'composer.json'),
    running: app.running.slice(0, 2),
    environment: null,
    unread: [],
};
const phpAnswer = {
    runtime: 'php',
    binary: null,
    go_command: null,
    workflow: false,
    workflow_php: null,
    program: missing,
};
const phpInside = { ...phpAnswer, project: plainPhp };
const repositories = [
    chosen(
        'ordinary',
        {
            ...rust,
            package_manager: found('npm', 'package-lock.json'),
            database: found('postgresql', 'Cargo.toml'),
            running: app.running.slice(0, 2),
            environment: { file: '.env.example', names: 20, asked: ['MAPS_KEY', 'PAYMENT_SECRET'], more: 0 },
            unread: [],
        },
        { runtime: 'rust', binary: 'shop', program: found('shop', 'Cargo.toml') },
        { seen: ['Web address', 'Server'] },
    ),
    chosen('unsure', rust, unsure),
    chosen('details', rust, unsure, { press: ['See details'] }),
    chosen('servers', rust, unsure, { press: ['Pick a ready server'] }),
    chosen(
        'php',
        {
            ...app,
            kind: found('laravel_php', 'composer.json'),
            laravel: guessed('^13.0', 'composer.json'),
            language: missing,
            php: {
                asked: found('^8.2 || ^8.3 || ^8.4', 'composer.json'),
                choices: [
                    {
                        version: '8.6',
                        state: 'new',
                        all_until: '2028-12-31',
                        until: '2030-12-31',
                        allowed: false,
                        blocked_by: null,
                    },
                    {
                        version: '8.5',
                        state: 'suggested',
                        all_until: '2027-12-31',
                        until: '2029-12-31',
                        allowed: false,
                        blocked_by: 'acme/stock',
                    },
                    { version: '8.4', state: 'supported', all_until: '2026-12-31', until: '2028-12-31', allowed: true },
                    {
                        version: '8.3',
                        state: 'security_only',
                        all_until: '2025-12-31',
                        until: '2027-12-31',
                        allowed: true,
                    },
                ],
                suggested: '8.4',
                reason: 'package',
                package: 'acme-logistics-europe/warehouse-stock-synchronisation',
                addable_extensions: ['imagick', 'rdkafka'],
                missing_extensions: ['acme'],
            },
        },
        {
            runtime: 'php',
            workflow: true,
            workflow_file: '.github/workflows/deploy-production.yml',
            workflow_php: '8.3',
        },
        { press: ['See details'] },
    ),
    chosen('php-refused', phpApp, { runtime: 'php' }, { servers: [oldServer], press: ['sokmo.yml'] }),
    // Opened from a server: it is known, and so is the place of a new database.
    chosen('from-server', rust, unsure, {
        path: '/sites/create?server=a',
        servers: [longNamed, { ...longNamed, id: 'b' }],
    }),
    chosen('from-database-server', { ...rust, database: found('postgresql', 'Cargo.toml') }, unsure, {
        path: '/sites/create?database_server=db',
        servers: [{ ...longNamed, role: 'app' }],
        database_servers: [{ id: 'db', name: 'production-frankfurt-shared-database-server-1', project_id: 'p' }],
    }),
    chosen('shared-user', rust, unsure, {
        servers: [
            {
                ...oldServer,
                php_problem: null,
                site_users: Array.from({ length: 3 }, (_, id) => ({
                    id: String(id),
                    user: id ? `shop-${id}` : 'customer-support-and-warehouse-s',
                    sites: Array.from({ length: id === 1 ? 12 : 1 }, () => ({
                        name: id ? `shop-${id}` : 'customer-support-and-warehouse-synchro',
                        domain: `${id ? 'shop' : 'customer-support-and-warehouse'}.europe.acme-logistics.example.com`,
                    })),
                })),
            },
        ],
        press: ['Use an existing user'],
    }),
    chosen('no-user-to-share', rust, unsure, {
        servers: [
            {
                ...oldServer,
                php_problem: null,
                site_users: [],
                users_refusal:
                    'Sokmo still works over root on production-frankfurt-web-server-1. Switch it on its server page first.',
            },
        ],
        press: ['Use an existing user'],
    }),
    chosen('php-by-hand', null, { runtime: 'php' }, { press: ['Advanced'] }),
    chosen(
        'other',
        {
            ...app,
            kind: missing,
            looks_like: 'PHP',
            lacking: [
                { file: 'composer.json', needs: 'laravel/framework' },
                { file: 'Cargo.toml', needs: 'laravel-rust' },
            ],
            unread: [],
        },
        { runtime: null },
    ),
    chosen('nextjs', { ...app, kind: missing, lacking: [], other: 'nextjs', unread: [] }, { runtime: null }),
    chosen('unread', { ...app, kind: missing, lacking: [], unread: ['composer.json'] }, { runtime: null }),
    chosen('no-laravel', noApp, { runtime: null, apps: { ...apps, list: apps.list.filter((one) => !one.kind) } }),
    chosen('apps', noApp, { runtime: null, apps }),
    chosen('apps-two', noApp, { runtime: null, apps: { list: manyApps.slice(0, 2), more: 0, unread: false } }),
    chosen('apps-four', noApp, { runtime: null, apps: { list: manyApps.slice(0, 4), more: 1, unread: false } }),
    chosen('apps-eleven', noApp, { runtime: null, apps: { list: manyApps, more: 0, unread: false } }),
    chosen('folder-no-workflow', noApp, oneApp, { others: { 'folder=': phpInside } }),
    chosen(
        'folder',
        noApp,
        { runtime: null, apps },
        {
            press: ['shop'],
            others: { 'folder=': { ...phpInside, workflow: true, workflow_file: 'deploy-the-shop.yml' } },
        },
    ),
    chosen('other-branch', { ...plainPhp, laravel: found('10.48.2', 'composer.lock'), laravel_major: 10 }, phpAnswer, {
        press: ['main', 'feature/'],
        others: { 'branch=feature': { ...phpInside, workflow: true } },
    }),
];

/** The list of sites, by what somebody chose for their PHP. */
const phpLists = [
    { name: 'sites-php-extension', path: '/sites?extension=imagick' },
    { name: 'sites-php-changed', path: '/sites?php=changed' },
    { name: 'sites-php-both', path: '/sites?extension=imagick&php=changed&q=app' },
    { name: 'sites-php-filters', path: '/sites?extension=imagick&php=changed', press: ['Filter'] },
];

/** The site of the demo data as a Laravel PHP site. */
const line = (tone, text) => ({ at: before, tone, text });
const phpLog = [
    line('step', 'Trying PHP 8.5 beside the running site'),
    line('step', 'Installing PHP 8.5 on production-frankfurt-web-server-1. This takes about a minute'),
    line('output', 'Fetched 9197 kB in 1s (7455 kB/s)'),
    line('output', 'Unpacking php8.5-common (8.5.14-1+debsuryorg24.04.1+1) ...'),
    line('output', 'Setting up php8.5-common (8.5.14-1+debsuryorg24.04.1+1) ...'),
    line('output', `E: ${longText.replaceAll(' ', '-')}`),
];
const phpSite = (site, version = '8.4', more = {}) => ({
    site: {
        runtime: 'php',
        php_version: version,
        port: undefined,
        binary_name: undefined,
        built_with: `PHP ${version}.29`,
        ...site,
    },
    php: {
        version,
        state: version === '8.3' ? 'security_only' : 'supported',
        choices: [
            { version: '8.6', state: 'new', installed: false, all_until: '2028-12-31', until: '2030-12-31' },
            { version: '8.5', state: 'suggested', installed: false, all_until: '2027-12-31', until: '2029-12-31' },
            { version: '8.4', state: 'supported', installed: true, all_until: '2026-12-31', until: '2028-12-31' },
            { version: '8.3', state: 'security_only', installed: true, all_until: '2025-12-31', until: '2027-12-31' },
        ],
        ...more,
    },
});
/** As the engine has them, in `php/more.rs`. */
const phpMore = [
    {
        ini: 'default_socket_timeout',
        name: 'Wait for another server',
        about: 'How long PHP waits for an answer, such as from a mail server. Laravel’s HTTP client has its own limit.',
        unit: 's',
        switch: false,
        least: 1,
        most: 600,
        step: 10,
        usual: 60,
        from_off: null,
    },
    {
        ini: 'max_file_uploads',
        name: 'Files in one upload',
        about: 'PHP drops the files above this number, and the visitor sees no error.',
        unit: '',
        switch: false,
        least: 1,
        most: 500,
        step: 10,
        usual: 20,
        from_off: null,
    },
    {
        ini: 'request_terminate_timeout',
        name: 'End a request after',
        about: 'This also counts waiting, for example for the database. The visitor gets an error page.',
        unit: 's',
        switch: false,
        least: 30,
        most: 3600,
        step: 30,
        usual: 0,
        from_off: 300,
    },
    {
        ini: 'pm.max_requests',
        name: 'Requests for one process',
        about: 'Then it starts fresh, which gives back memory that an app or an extension leaks.',
        unit: '',
        switch: false,
        least: 50,
        most: 100000,
        step: 500,
        usual: 1000,
        from_off: null,
    },
    {
        ini: 'output_buffering',
        name: 'Collect output before sending',
        about: 'A page that sends its answer in small pieces can need it off.',
        unit: 'KB',
        switch: false,
        least: 4,
        most: 64,
        step: 4,
        usual: 4,
        from_off: 4,
    },
    {
        ini: 'pcre.backtrack_limit',
        name: 'Steps for one text search',
        about: 'Long texts can need more, such as a large PDF that is made from HTML.',
        unit: '',
        switch: false,
        least: 100000,
        most: 10000000,
        step: 1000000,
        usual: 1000000,
        from_off: null,
    },
    {
        ini: 'allow_url_fopen',
        name: 'Open web addresses like files',
        about: 'Some older packages need it. Laravel’s HTTP client does not.',
        unit: '',
        switch: true,
        least: 0,
        most: 1,
        step: 1,
        usual: 1,
        from_off: null,
    },
    {
        ini: 'zend.exception_ignore_args',
        name: 'Keep arguments out of errors',
        about: 'When it is off, an error report shows what each function got. That can be personal data.',
        unit: '',
        switch: true,
        least: 0,
        most: 1,
        step: 1,
        usual: 1,
        from_off: null,
    },
];
/** The site of the demo data is no PHP site, so its settings page gives the frame. */
const phpValues = (more = {}) => ({
    tab: 'php',
    php_values: {
        chosen: {},
        usual: { memory: 128, processes: 16, start: 'ready', upload: 64, seconds: 30, fields: 1000 },
        limits: {
            memory: [32, 2048],
            processes: [1, 64],
            upload: [1, 2048],
            seconds: [5, 3600],
            fields: [100, 100_000],
            max_memory: [32, 4096],
            job_memory: [128, 4096],
        },
        commands: ['exec', 'shell_exec', 'system', 'passthru', 'popen', 'proc_open', 'pcntl_exec'],
        more: phpMore,
        memory: { total: 3915, kept: 1152 },
        neighbours: 2,
        ...more,
    },
    php_extensions: phpHas(),
});
const phpAsks = (missing = [], more = {}) => ({ sha: 'a1b2c3d', live: true, packages: true, missing, ...more });
const phpNeeded = {
    gd: { needed_by: ['composer.json', 'acme/pictures'], needed_more: 2 },
    gmp: { needed_by: ['acme-logistics-europe/warehouse-stock-synchronisation'] },
    xml: { needed_by: ['laravel/framework'], needed_more: 14 },
};
const phpHas = (on = [], more = {}, rows = {}) => ({
    list: phpExtensions(on, { ...phpNeeded, ...rows }),
    built_in: ['ctype', 'fileinfo', 'openssl', 'pcntl', 'pcre', 'sockets', 'sodium', 'tokenizer'],
    app: phpAsks(),
    ...more,
});
const imagick = { id: 'imagick', name: 'imagick', by: 'acme-logistics-europe/warehouse-stock-synchronisation' };
const acme = { id: null, name: 'acme', by: 'acme/bridge' };
const manyExtensions = ['imagick', 'gmp', 'memcached', 'msgpack', 'soap', 'mongodb', 'xdebug'];
const phpMost = (most) => ({ most, at: before });
const phpQuiet = {
    read_at: before,
    since: before,
    requests: 48_210,
    running: 16,
    memory: phpMost(62 * 1024 ** 2),
    processes: phpMost(5),
    upload: phpMost(38 * 1024 ** 2),
    seconds: phpMost(1200),
    slowest: phpMost(54_200),
    hits: {},
};
const phpHit = { count: 128_430, last: before };
const phpUsed = {
    used: phpQuiet,
    hit: { ...phpQuiet, hits: { memory: phpHit, seconds: phpHit, fields: phpHit, processes: phpHit } },
    full: { ...phpQuiet, processes: phpMost(16), hits: { processes: phpHit } },
    raised: { ...phpQuiet, processes: phpMost(3), memory: phpMost(1412 * 1024 ** 2) },
    'raised-review': { ...phpQuiet, memory: phpMost(1412 * 1024 ** 2) },
    'raised-little': { ...phpQuiet, memory: phpMost(143 * 1024 ** 2) },
};
const phpPage = (...given) => ({ ...phpSite(...given), ...phpValues() });
const phpExt = (site, name, php_extensions, press = [], query = '') => ({
    name: `site-php-ext-${name}`,
    path: `/sites/${site}/settings${query}`,
    press,
    props: { ...phpPage({}, '8.5'), php_extensions },
});
const phpChange = (state, more) => ({
    from: '8.4',
    to: '8.5',
    settings: false,
    state,
    log: phpLog,
    error: null,
    started_at: before,
    finished_at: null,
    ...more,
});

const restore = (more) => ({
    id: 'a',
    actor: 'Alexandra Featherstone-Richardson',
    backup_id: '1',
    backup_at: before,
    backup_bytes: 734_003_200,
    database: 'customer_support_europe_acme_logistics',
    restored_name: 'customer_support_europe_acme_logis_restored_20261223_040506',
    kept_name: null,
    log: [
        { at: before, tone: 'step', text: 'Opening the backup and looking for free disk space', step: 'check' },
        { at: before, tone: 'step', text: 'Reading the data into a new database', step: 'read' },
        { at: before, tone: 'bad', text: longText },
    ],
    bytes: 334_003_200,
    tables: 1284,
    rows: 98_765_432_101,
    restored_bytes: 98_734_003_200,
    live_tables: 1284,
    live_bytes: 98_934_003_200,
    error: longText,
    waiting: false,
    deploys: Array.from({ length: 12 }, (_, hour) => new Date(Date.now() - 9e6 + hour * 7e5).toISOString()),
    created_at: before,
    switched_at: null,
    finished_at: null,
    ...more,
});

const nightStates = 'saved saved unknown tested saved saved missed saved saved failed saved saved failed missed';
const nights = nightStates.split(' ').map((state, night) => ({
    date: new Date(Date.now() - (13 - night) * 864e5).toISOString().slice(0, 10),
    state,
    at: before,
    bytes: state === 'saved' || state === 'tested' ? (night + 1) * 73_400_320_000 : null,
    seconds: 3725,
    copies: 1,
    failed: 2,
    reason: state === 'failed' ? longText : null,
    backup_id: '1',
}));
const disk = (free) => ({
    server: 'production-frankfurt-web-server-with-a-long-name',
    total: 1_998_734_003_200,
    free,
    read_at: before,
    old: free === null,
});

const manyBackups = Array.from({ length: 60 }, (_, id) => ({
    ...backupRows[1],
    id: String(id),
    site_id: 'a',
    bytes: 734_003_200 + id * 9_000_000,
    tested_at: id % 4 === 3 ? before : null,
    tested_tables: id % 4 === 3 ? 1284 : null,
    tested_rows: id % 4 === 3 ? 98_765_432_101 : null,
}));

const testReasons = {
    failed: 'This backup needs database extensions that the server does not have. Missing: postgis, timescaledb, vector.',
    skipped:
        'There is not enough free disk space for a second copy of the database. It needs about 1,482.4 GB free and has 97.3 GB.',
    not_run: 'Sokmo could not reach production-frankfurt-web-server-with-a-long-name for a day.',
};
const testWeeks = {
    passed: ['passed', 'passed', 'passed', 'passed', 'passed', 'passed', 'passed', 'passed'],
    skipped: ['passed', 'passed', 'none', 'passed', 'passed', 'passed', 'passed', 'skipped'],
    not_run: ['passed', 'passed', 'passed', 'passed', 'skipped', 'passed', 'passed', 'not_run'],
    failed: ['passed', 'passed', 'not_run', 'passed', 'skipped', 'none', 'passed', 'failed'],
    overdue: ['passed', 'passed', 'passed', 'skipped', 'none', 'not_run', 'skipped', 'skipped'],
};
const change = (kind, ago, what, note, by, more = {}) => ({
    kind,
    what,
    note,
    by,
    agent: false,
    at: minutesAgo(ago),
    good_minutes: null,
    deployment: null,
    server: null,
    ...more,
});
const oneInstall = {
    more: 0,
    list: [
        {
            id: 1,
            at: minutesAgo(190),
            restarted: false,
            automatic: true,
            programs: [{ name: 'Nginx', from: '1.30.1', to: '1.30.2', packages: 1 }],
            more_programs: 0,
            sites: 12,
            stopped: [],
            more_stopped: 0,
            services: [],
        },
    ],
};
const downChanges = [
    change(
        'packages',
        4,
        'Nginx was updated from 1.30.1 to 1.30.2, with 3 other programs',
        'acme-logistics-europe-web-1 installed it by itself.',
        null,
        { server: 'a' },
    ),
    change(
        'environment',
        7,
        'WAREHOUSE_STOCK_SYNCHRONISATION_DATABASE_PASSWORD, DB_HOST and 4 more keys were changed',
        'The app was restarted at once.',
        'Alexandria Featherstonehaugh-Montgomery',
    ),
    change(
        'deploy',
        47,
        '8c1f2ab went live: Ship the gift cards of the winter campaign to every shop',
        null,
        'claude',
        {
            agent: true,
            deployment: 'a',
            good_minutes: 41,
        },
    ),
    change('server', 900, 'PostgreSQL was restarted on acme-logistics-europe-web-1', null, 'Jo', { server: 'a' }),
    change('php', 2400, 'PHP changed from 8.4 to 8.5', null, 'Jo'),
];
const stopPart = (kind, state, fact, more = {}) => ({
    kind,
    state,
    fact,
    since: null,
    line: state,
    cut: null,
    ...more,
});
/** The way to the database of a site that is down, and what its app says. */
const stops = (parts, more = {}) => ({
    asked_at: minutesAgo(0),
    silence: null,
    web_server: 'Nginx',
    parts,
    reason: null,
    server: { id: 'a', name: 'acme-logistics-europe-production-web-server-01' },
    room: { cpu_percent: 100, mem_used_percent: 97, disk_used_percent: 88, at: minutesAgo(2) },
    database_server: null,
    database_elsewhere: false,
    log_read: true,
    said: null,
    ...more,
});
const stopStart = [
    stopPart('visitors', 'ok', 'The domain and HTTPS work'),
    stopPart('web_server', 'ok', 'Nginx runs and answers visitors'),
];
const refusedLogin = [
    ...stopStart,
    stopPart('app', 'bad', 'It answers with error 500', { line: 'ok' }),
    stopPart('database', 'ok', 'PostgreSQL 18 runs. 397 of 400 connections are used', {
        line: 'bad',
        cut: 'Password refused',
    }),
];
const silentParts = [
    ...stopStart,
    stopPart('app', 'bad', 'It answers with error 500', { line: 'ok' }),
    stopPart('database', 'bad', 'MySQL 9.7 does not run', { line: 'bad', cut: 'No answer' }),
];
const refusedLine =
    'SQLSTATE[08006] [7] connection to server at "acme-logistics-europe-production-database-01.internal" (10.0.0.4), port 5432 failed: FATAL: password authentication failed for user "customer_support_europe_acme_logistics" (Connection: pgsql, SQL: select * from "warehouse_shipment_tracking_event_histories" where "shipment_id" = 44210 limit 1)';
const siteDown = (minutes, changes, more = 0, where_it_stops = null) => ({
    where_it_stops,
    site: { status: 'down', server_unreachable: false },
    pulse: Array.from({ length: 60 }, (_, i) => ({
        status_code: 59 - i < minutes ? 500 : 200,
        response_ms: 30 + ((i * 7) % 20),
        checked_at: minutesAgo(59 - i),
    })),
    what_changed: { since: minutesAgo(minutes), hours: 48, more, changes, sees_updates: more === 0 },
});

/** A test passed this week, a week ago or, when none ran for long, five weeks ago. */
const passedAt = (state) =>
    new Date(Date.now() - 9e6 - (state === 'passed' ? 0 : state === 'overdue' ? 35 : 7) * 864e5).toISOString();
const monday = Date.now() - ((new Date().getUTCDay() + 6) % 7) * 864e5;
/** The Backups tab after each way that a weekly restore test can end. */
const restoreTests = (state) => ({
    passed:
        state === 'never'
            ? null
            : { at: passedAt(state), backup_at: passedAt(state), seconds: 3725, tables: 1284, rows: 98_765_432_101 },
    last: ['skipped', 'not_run', 'failed', 'overdue'].includes(state)
        ? {
              status: state === 'overdue' ? 'skipped' : state,
              at: before,
              backup_at: before,
              reason: testReasons[state] ?? testReasons.skipped,
          }
        : null,
    failed: ['not_run', 'failed'].includes(state)
        ? {
              status: 'failed',
              at: before,
              backup_at: before,
              of_last_good: state === 'failed',
              reason: testReasons.failed,
          }
        : null,
    running: ['running', 'waiting'].includes(state)
        ? {
              id: 'a',
              waiting: state === 'waiting',
              step: state === 'waiting' ? null : 'read',
              bytes: state === 'waiting' ? null : 334_003_200,
              backup_bytes: 734_003_200,
              note: null,
          }
        : null,
    next_at: new Date(Date.now() + (state === 'failed' ? 1 : 6) * 864e5).toISOString(),
    weeks: (state === 'never' ? [] : (testWeeks[state] ?? testWeeks.passed)).map((state, week) => ({
        from: new Date(monday - (7 - week) * 7 * 864e5).toISOString().slice(0, 10),
        state,
        at: state === 'none' ? null : before,
        reason: testReasons[state] ?? null,
    })),
    overdue: state === 'overdue',
    refused: null,
});

const gigabyte = 1024 ** 3;
const longDatabase = 'customer_support_europe_acme_logistics';
const database = (more = {}) => ({
    name: longDatabase,
    role: longDatabase,
    facts: {
        version: 18,
        bytes: 6.4 * gigabyte,
        connections: 7,
        tables: 134,
        largest: [
            { name: 'public.warehouse_shipment_tracking_event_histories', bytes: 2.9 * gigabyte },
            { name: 'reporting.monthly_customer_invoice_line_item_totals', bytes: 1.6 * gigabyte },
            { name: 'public.orders', bytes: 0.8 * gigabyte },
            { name: 'public.failed_jobs', bytes: 41 * 1024 ** 2 },
            { name: 'public.cache', bytes: 9 * 1024 },
        ],
        ...more,
    },
});
const tunnel = {
    can_connect: true,
    agent: true,
    user: 'customer-support-europe',
    host: '203.0.113.218',
    port: 22022,
    keys: [],
    available: [],
    shared_sites: [],
    database_tunnel: 'ssh -N -L 5433:10.114.0.27:5432 -p 22022 customer-support-europe@203.0.113.218',
};
const remoteHost = {
    id: 'db',
    name: 'production-frankfurt-shared-database-server-1',
    database: longDatabase,
    network: 'private',
    restart_required: false,
};
const longLogins = [
    ['Quarterly warehouse and customer invoice reports for finance', 'read', true],
    ['Alex, laptop', 'write', true],
    ['Internationalisierungsdatenbankauswertungsprogrammverwaltung', 'write', true],
    ['Jo, support', 'read', false],
    ['Monthly report', 'read', true],
].map(([label, access, ready], id) => ({
    id: `login-${id}`,
    label,
    access,
    ready,
    username: `${longDatabase}_${label
        .toLowerCase()
        .replace(/[^a-z]+/g, '_')
        .slice(0, 23)}`,
}));
const madeLogin = {
    host: '127.0.0.1',
    port: 5433,
    database: longDatabase,
    user: longLogins[0].username,
    password: 'only-an-example-of-thirty-two-ab',
    url: 'postgres://example',
    tunnel: true,
};
const databaseProps = {
    database: database(),
    database_disk: [97 * gigabyte, 160 * gigabyte],
    database_host: null,
    ssh_access: tunnel,
    can_manage: true,
    database_logins: { most: 5, logins: [] },
};
const passwordChange = (state, change = {}) => ({
    ...databaseProps,
    database_login_change: { id: 1, state, error: null, waiting: false, at: before, ...change },
});
const passwordError = 'With the new password, /up/with/a/long/health/path did not answer with 200.';
/** The page of a site's database. The example server cannot be asked, so its answers stand here. */
/** A site whose database is not PostgreSQL, from the installation of its program on. */
const mysqlCopy = {
    ...backupRows[1],
    site_id: 'a',
    postgres_version: null,
    program: 'mysql',
    release: '9.7.4',
    unsteady: ['warehouse_shipment_tracking_event_histories', 'full_text_search_index_of_articles', 'legacy_sessions'],
    restore_off: 'Sokmo cannot restore a backup of MySQL yet. Download it and restore it by hand.',
    object_key: backupRows[1].object_key.replace('.dump.age', '.sql.gz.age'),
    file_name: backupRows[1].file_name.replace('.dump.age', '.sql.gz.age'),
};
/** The Backups tab of a site in MySQL, whose copies cannot be restored here yet. */
const mysqlBackups = (state, tests = {}) => ({
    plan: {
        every: 'daily',
        keep_days: 30,
        storage: 'a',
        storage_name: 'Acme Logistics Europe customer uploads and backups',
        time_zone: 'Europe/Berlin',
        next_run_at: soon,
        turned_on_by: 'Alexandra Featherstone-Richardson',
        state: 'good',
        failing: false,
        keeps_old: false,
    },
    rows: [mysqlCopy],
    total: 1,
    nights: nights.map((night, day) => ({ ...night, state: 'saved', backup_id: day === 13 ? mysqlCopy.id : null })),
    other_database: null,
    tests: { ...restoreTests(state), ...tests },
    disk: disk(null),
    restore: null,
    last_good: mysqlCopy,
    needs_agent: null,
    can_start: true,
    ...backupSetup,
});
/** The Backups tab from the first press on: nothing yet, each step of the first copy, and how it can end. */
const firstCopies = (path) => {
    const [, copy, failed] = backupRows;
    const first = { ...copy, first: true, sent: true };
    const making = { ...mysqlBackups('never').plan, state: 'pending' };
    const page = (name, more) => ({
        name: `site-first-${name}`,
        path,
        props: {
            backups: {
                plan: making,
                rows: [],
                total: 1,
                nights: nights.map((night) => ({ ...night, state: 'unknown', bytes: null, backup_id: null })),
                tests: restoreTests('never'),
                disk: { ...disk(null), server: 'production-frankfurt-shared-database-server-1' },
                restore: null,
                last_good: null,
                needs_agent: null,
                can_start: true,
                other_database: null,
                ...backupSetup,
                ...more,
            },
        },
    });
    const root = { id: 'a', name: 'production-frankfurt-web-server-1', switching: false };
    const retry = {
        ...failed,
        id: 'retry',
        first: true,
        status: 'queued',
        error: null,
        stopped_at: null,
        start_after: soon,
    };
    return [
        page('no-bucket', { plan: null, storage: [], backup_key: null }),
        page('no-key', { plan: null, backup_key: null }),
        page('no-agent', { plan: null, needs_agent: root }),
        page('ready', { plan: null }),
        page('member', { plan: null, storage: [], can_start: false, can_manage: false, can_download_key: false }),
        page('waiting', { rows: [{ ...first, status: 'queued', bytes: null, deploy_stops: 2, sent: false }] }),
        page('copying', { rows: [{ ...first, status: 'running', sent: false }] }),
        page('opening', { rows: [first], last_good: first, tests: restoreTests('running') }),
        page('failed', { rows: [retry, { ...failed, first: true }], total: 2 }),
        page('refused', {
            rows: [
                {
                    ...failed,
                    first: true,
                    started_at: null,
                    stopped_at: 'server',
                    error: 'The key may not write to acme-logistics-europe. Give it the right PutObject.',
                },
            ],
        }),
        page('unopened', { rows: [first], last_good: first, tests: { ...restoreTests('skipped'), passed: null } }),
        page('no-key-left', { rows: [first], last_good: first, backup_key: null, tests: restoreTests('passed') }),
        page('safe', { rows: [first], last_good: first, tests: { ...restoreTests('passed'), weeks: [] } }),
    ];
};
const siteDatabases = (id) => {
    const waits = (state, more) => ({
        site: { setup_status: state === 'installing' ? 'pending' : 'failed', database_kind: 'mysql', ...more },
        database_choice: 'server',
    });
    const job = (state, more) => ({
        ...mysqlJob(state, more),
        server_id: 'db',
        server_name: 'production-frankfurt-shared-database-server-1',
    });
    const reason = 'The packages of MySQL could not be downloaded.';
    return [
        { name: 'site-setup-database', props: { ...waits('installing'), setup_database: job('installing') } },
        {
            name: 'site-setup-database-failed',
            props: {
                ...waits('failed', {
                    setup_error: `MySQL 9.7 could not be installed on production-frankfurt-shared-database-server-1. ${reason}`,
                }),
                setup_database: job('failed', { error: reason, finished_at: before }),
            },
        },
        {
            name: 'site-database-mysql',
            tab: 'database',
            props: {
                ...databaseProps,
                site: { database_kind: 'mysql' },
                database: database({ version: 9, release: '9.7' }),
            },
        },
        {
            name: 'site-database-file',
            tab: 'database',
            props: { site: { database_kind: 'sqlite' }, database_choice: 'file' },
        },
        {
            name: 'site-backups-mysql',
            tab: 'backups',
            props: { site: { database_kind: 'mysql' }, backups: mysqlBackups('passed') },
        },
        {
            name: 'site-backups-mysql-by-hand',
            tab: 'backups',
            props: { site: { database_kind: 'mysql' }, backups: mysqlBackups('passed') },
            press: ['today', 'By hand'],
        },
        {
            name: 'site-backups-mysql-newer',
            tab: 'backups',
            props: {
                site: { database_kind: 'mysql' },
                backups: mysqlBackups('passed', {
                    refused: 'The backup comes from a newer MySQL than this server has. Restore it on a newer server.',
                }),
            },
        },
        {
            name: 'site-backups-file',
            tab: 'backups',
            props: { site: { database_kind: 'sqlite' }, database_choice: 'file' },
        },
    ].map(({ tab, ...page }) => ({ path: `/sites/${id}${tab ? `/${tab}` : ''}`, ...page }));
};
const databasePages = [
    { name: 'site-database-full', props: databaseProps },
    { name: 'site-database-remote', props: { ...databaseProps, database_host: remoteHost, can_manage: false } },
    {
        name: 'site-database-new',
        props: {
            ...databaseProps,
            database: database({ bytes: 7.6 * 1024 ** 2, tables: 0, connections: 0, largest: [] }),
            ssh_access: { ...tunnel, database_tunnel: null },
        },
    },
    {
        name: 'site-database-busy',
        props: {
            ...databaseProps,
            database: database({ connections: 30, bytes: 96 * gigabyte }),
            database_disk: [152 * gigabyte, 160 * gigabyte],
        },
    },
    { name: 'site-database-password', props: databaseProps, press: ['New password'] },
    { name: 'site-database-password-running', props: passwordChange('running') },
    { name: 'site-database-password-undoing', props: passwordChange('undoing', { error: passwordError }) },
    {
        name: 'site-database-password-waiting',
        props: passwordChange('undoing', { error: passwordError, waiting: true }),
    },
    {
        name: 'site-database-password-kept',
        props: passwordChange('kept', {
            error: `${passwordError} The old password is back in PostgreSQL and in the environment, but the app does not answer. Look at its logs.`,
        }),
    },
    { name: 'site-database-password-done', props: passwordChange('done') },
    { name: 'site-database-gone', props: { ...databaseProps, database: null, database_disk: null } },
    {
        name: 'site-database-people',
        props: { ...databaseProps, database_logins: { most: 5, logins: longLogins } },
    },
    {
        name: 'site-database-person',
        props: { ...databaseProps, database_logins: { most: 5, logins: longLogins.slice(4) } },
    },
    {
        name: 'site-database-people-seen',
        props: { ...databaseProps, can_manage: false, database_logins: { most: 5, logins: longLogins.slice(0, 3) } },
    },
    {
        name: 'site-database-person-made',
        props: databaseProps,
        press: ['Add login'],
        send: longLogins[0].label,
        answers: { '/database/logins': madeLogin },
    },
    {
        name: 'site-database-login',
        props: databaseProps,
        press: ['Show password'],
        answers: {
            '/database/login': {
                host: '127.0.0.1',
                port: 5433,
                database: longDatabase,
                user: longDatabase,
                password: 'only-an-example-of-thirty-two-ab',
                url: 'postgres://example',
                tunnel: true,
            },
        },
    },
];

/** The "Updates" row with nothing to do, one program and eight, with every kind of state. */
function updateRows(path) {
    const now = new Date().toISOString();
    const wait = (kind, installer, more) => ({ kind, packages: 1, fix: true, installer, ...more });
    const source = (kind, name, more) => ({
        kind,
        name,
        read_at: now,
        problem: null,
        current: true,
        agent_renews_key: true,
        ...more,
    });
    const caddy = wait('caddy', 'person', { release: '2.11.9' });
    const states = {
        none: { state: 'up_to_date' },
        single: { state: 'behind', waiting: [caddy] },
        eight: {
            state: 'unknown',
            reason: 'source',
            waiting: [
                wait('php', 'server', { program: '8.4', release: '8.4.29', packages: 14 }),
                wait('nginx', 'person', { release: '1.30.9', packages: 2 }),
                caddy,
                wait('ubuntu_security', 'server', { packages: 12 }),
                wait('kernel', 'server', { packages: 3 }),
                { kind: 'other', packages: 23, fix: false, installer: 'person' },
            ],
            sources: [
                source('postgresql', 'apt.postgresql.org', { read_at: before, problem: 'renamed', current: false }),
                source('nginx', 'nginx.org', {
                    read_at: before,
                    problem: 'unreachable',
                    current: false,
                    key_ends_at: soon,
                }),
                source('other', 'packages.warehouse-synchronisation.europe.acme-logistics.example.com', {
                    read_at: before,
                    problem: 'signature',
                    current: false,
                    key_ends_at: before,
                    agent_renews_key: false,
                }),
            ],
        },
    };
    const reading = { at: now, reboot_required: false, uptime_seconds: 7_776_000 };
    return Object.entries(states).map(([name, updates]) => ({
        name: `server-updates-rows-${name}`,
        path,
        props: {
            reading,
            updates: { reason: null, looked_at: now, sources: [], waiting: [], old_files: [], skipped: 0, ...updates },
        },
    }));
}

/** The copy of Sokmo itself, as the owner of the panel sees it. */
function panelCopyPages({ sites, nights, setup, soon }) {
    const at = (days) => {
        const day = new Date();
        day.setDate(day.getDate() - days);
        day.setHours(3, 10, 0, 0);
        return day.toISOString();
    };
    const long = { id: 'b', name: 'Object storage of the operations department in Frankfurt' };
    const frame = {
        view: 'sites',
        sites,
        nights: { dates: nights.map(({ date }) => date), reasons: [longText] },
        summary: { sites: 7, fresh: 3, unplanned: 2, next_run_at: soon, stored_bytes: 734_003_200 },
        new_sites: { every: 'daily', keep_days: 14, storage: 'a' },
        without_database: 0,
        ...setup,
        storage: [{ id: 'a', name: 'Backblaze B2', bucket: 'acme-backups', prefix: null }],
        can_plan: true,
        can_manage: true,
        can_download_key: true,
    };
    const several = {
        storage: [...frame.storage, { ...long, bucket: `${'acme-backups-'.repeat(4)}eu`, prefix: null }],
    };
    const saved = Array(14).fill('saved');
    const well = {
        storage: { id: 'a', name: 'Backblaze B2', bucket: 'acme-backups' },
        last_good: { at: at(0), bytes: 84_000_000, release: 'v0.2.0' },
        active: false,
        problem: null,
        without: 0,
        downloaded_at: at(44),
        file_outdated: null,
        nights: saved,
    };
    const never = { ...well, storage: null, last_good: null, downloaded_at: null, nights: [] };
    const failed = {
        ...well,
        last_good: { ...well.last_good, at: at(3) },
        problem: 'Sokmo could not reach Backblaze B2. Check the endpoint.',
        without: 3,
        nights: [...saved.slice(3), 'failed', 'failed', 'failed'],
    };
    const place = { ...long, bucket: several.storage[1].bucket };
    const draw = (name, panel_copy, more = {}) => ({
        name: `panel-copy-${name}`,
        path: '/backups',
        ...(more.open && { open: more.open }),
        props: { ...frame, ...more.props, panel_copy },
    });
    return [
        draw('never', never),
        draw('never-choose', never, { open: ['Copy Sokmo every night'], props: several }),
        draw('no-storage', never, { props: { storage: [] } }),
        draw('first', { ...well, last_good: null, active: true, downloaded_at: null }),
        draw('unsaved', { ...well, downloaded_at: null, nights: [...Array(13).fill('unknown'), 'saved'] }),
        draw('well', well, { open: ['Sokmo can come back'] }),
        draw('old-keys', { ...well, file_outdated: 'keys' }),
        draw('old-place', { ...well, storage: place, last_good: null, active: true, file_outdated: 'place' }),
        draw('failed', failed),
        draw('failed-old', { ...failed, file_outdated: 'place' }, { props: several }),
        draw('failed-first', { ...failed, last_good: null, downloaded_at: null, without: 1 }),
        draw(
            'long',
            { ...failed, storage: place, active: true, problem: longText },
            { open: ['Change storage'], props: several },
        ),
        draw('well-long', { ...well, storage: place }, { props: several }),
    ];
}

export function pages({
    longSite,
    shop,
    longServer,
    longProject,
    server,
    provisioning,
    failed,
    longDeploy,
    deploy,
    liveDeploy,
}) {
    const tabs = ['overview', 'deployments', 'logs', 'environment', 'database', 'backups', 'queue', 'settings'];
    return [
        { name: 'login', path: '/login', guest: true },
        { name: 'owner-setup', path: '/login', guest: true, component: 'Auth/Owner' },
        { name: 'owner-setup-over', path: '/setup', guest: true },
        {
            name: 'two-factor',
            path: '/login',
            guest: true,
            component: 'Auth/TwoFactorChallenge',
            props: { has_totp: true, has_passkey: true, has_recovery: true },
        },
        ...[
            ['second-factor', { enabled: false, pending: false, required: true }],
            [
                'second-factor-app',
                {
                    enabled: false,
                    pending: true,
                    required: true,
                    setup_seconds_left: 900,
                    secret: 'JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP',
                    otpauth_url: 'otpauth://totp/Sokmo',
                    qr_svg: '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1 1"><path d="M0 0h1v1H0z"/></svg>',
                },
            ],
        ].map(([name, state]) => ({
            name,
            path: '/login',
            guest: true,
            component: 'Auth/SecondFactor',
            props: {
                passkeys: [],
                devices: [],
                this_device: 'Chrome on macOS',
                two_factor: { recovery_codes_left: 0, next: '/github', ...state },
            },
        })),
        { name: 'rescue-over', path: '/rescue', guest: true },
        ...[false, true].map((second_factor) => ({
            name: second_factor ? 'rescue-second-factor' : 'rescue',
            path: '/rescue',
            guest: true,
            props: {
                rescue: {
                    email: 'alexandra.featherstone-richardson@customer-support.acme-logistics.example.com',
                    second_factor,
                },
            },
        })),
        { name: 'invitation-over', path: '/invitation', guest: true },
        {
            name: 'invitation',
            path: '/invitation',
            guest: true,
            props: {
                invitation: {
                    id: 'invited',
                    team: 'Acme Logistics Europe customer support',
                    role: 'deployer',
                    invited_by: 'Alexandra Featherstone-Richardson',
                    email: 'alexandra.featherstone-richardson@customer-support.acme-logistics.example.com',
                    next: 'account',
                    can: ['See every site, server and deploy', 'Deploy and roll back', 'Restart processes'],
                    sends_code: true,
                    expires_at: soon,
                },
            },
        },
        {
            name: 'invitation-code',
            path: '/invitation',
            guest: true,
            props: {
                invitation: {
                    id: 'invited',
                    team: 'Acme Logistics Europe customer support',
                    role: 'admin',
                    invited_by: 'Alexandra Featherstone-Richardson',
                    email: 'alexandra.featherstone-richardson@customer-support.acme-logistics.example.com',
                    next: 'code',
                    waiting: 'one',
                    can: ['Manage sites and servers', 'Manage tokens and alerts', 'Invite deployers and viewers'],
                    sends_code: true,
                    expires_at: soon,
                },
            },
        },
        {
            name: 'invitation-account',
            path: '/invitation',
            guest: true,
            props: {
                invitation: {
                    id: 'invited',
                    team: 'Acme Logistics Europe customer support',
                    role: 'admin',
                    invited_by: 'Alexandra Featherstone-Richardson',
                    email: 'alexandra.featherstone-richardson@customer-support.acme-logistics.example.com',
                    next: 'has_account',
                    waiting: 'one',
                    can: ['Manage sites and servers', 'Manage tokens and alerts', 'Invite deployers and viewers'],
                    sends_code: true,
                    expires_at: soon,
                },
            },
        },
        {
            name: 'no-team',
            path: '/login',
            guest: true,
            component: 'Auth/NoTeam',
            props: { auth: { user: { id: 1, name: 'Alex Morgan', email: 'alex@example.com' } } },
        },
        { name: 'not-found', path: '/nothing-here' },
        {
            name: 'server-error',
            path: '/login',
            guest: true,
            component: 'Error',
            props: { error: { status: 500, message: '' }, request_id: '79db394df55393779ddd03b21577aa59' },
        },
        {
            name: 'oauth',
            path: '/login',
            guest: true,
            component: 'OAuth/Authorize',
            props: {
                nonce: 'x',
                client_name: 'Claude Code on the self-hosted build machine',
                redirect_host: 'assistant-callback.eu-central.example.com:8443',
                loopback: false,
                verified: false,
                max_scope: 'admin',
                auth: { user: { id: 1, name: 'Alex Morgan', email: 'alex@example.com' } },
                team: { id: 'a', name: 'Personal' },
                teams: [
                    { id: 'a', name: 'Personal', role: 'owner' },
                    { id: 'b', name: 'Acme Logistics Europe customer support', role: 'admin' },
                ],
            },
        },
        {
            name: 'oauth-allowed',
            path: '/login',
            guest: true,
            component: 'OAuth/Allowed',
            props: { app: null },
        },
        { name: 'overview', path: '/' },
        {
            name: 'overview-database',
            path: '/',
            props: {
                summary: { servers: { stopped: 2 } },
                troubles: [
                    {
                        kind: 'database',
                        server_id: 'one',
                        server_name: 'acme-logistics-eu-central-production-db-01',
                        programs: ['mysql'],
                        since: minutesAgo(4),
                        sites: 12,
                        down: 5,
                    },
                    {
                        kind: 'database',
                        server_id: 'two',
                        server_name: 'db-2',
                        programs: ['postgresql', 'mysql'],
                        since: minutesAgo(9),
                        sites: 1,
                        down: 0,
                    },
                ],
                troubles_total: 2,
            },
        },
        {
            name: 'overview-first-steps',
            path: '/',
            props: {
                summary: { servers: { total: 1 } },
                sites: [],
                servers: [],
                troubles: [
                    {
                        kind: 'alerts',
                        server_id: 'one',
                        server_name: 'acme-logistics-eu-central-production-web-01',
                        alerts: ['Disk'],
                        levels: { cpu: 4, memory: 31, disk: 92, disk_bytes: [46e9, 50e9] },
                    },
                ],
                troubles_total: 1,
                first_run: {
                    hidden: false,
                    next: 'github',
                    steps: [
                        ['security', 'done'],
                        ['server', 'done'],
                        ['github', 'todo'],
                        ['site', 'blocked'],
                        ['deploy', 'blocked'],
                        ['notifications', 'todo', true],
                        ['storage', 'todo', true],
                    ].map(([key, state, optional = false]) => ({
                        key,
                        state,
                        optional,
                        allowed: true,
                        started: false,
                        href: '/connections',
                        name: key === 'server' ? 'acme-logistics-eu-central-production-web-01' : undefined,
                    })),
                },
            },
        },
        { name: 'toast', path: '/', flash: { error: `Couldn’t deploy. ${longText}` } },
        { name: 'projects', path: '/projects', open: ['New project', 'Rename'] },
        { name: 'project', path: `/projects/${longProject}`, open: ['Rename'] },
        ...projectStates(`/projects/${longProject}`),
        { name: 'servers', path: '/servers' },
        { name: 'servers-project', path: `/servers?project=${longProject}` },
        { name: 'server-create', path: '/servers/create' },
        { name: 'server-create-postgres', path: '/servers/create', press: ['PostgreSQL 18'] },
        ...pairPages(longProject),
        ...visitorPages({ server: longServer, site: longSite }),
        ...ownPairPages(longProject),
        { name: 'server-long', path: `/servers/${longServer}` },
        { name: 'server-sites', path: `/servers/${longServer}/sites` },
        {
            name: 'server-databases',
            path: `/servers/${longServer}/databases`,
            props: { server: { role: 'database' }, databases: longDatabases, database_sizes: longSizes },
        },
        { name: 'server-databases-few', path: `/servers/${server}/databases` },
        {
            name: 'server-mysql-offer',
            path: `/servers/${longServer}/databases?q=customer`,
            props: programsPage([postgres], {
                offers,
                memory: databaseMemory({ offered: eitherMemory }),
            }),
            press: ['Add MySQL or MariaDB'],
        },
        {
            name: 'server-mariadb-offer',
            path: `/servers/${longServer}/databases?q=customer&add=mariadb`,
            props: programsPage([postgres], {
                offers,
                memory: databaseMemory({ offered: eitherMemory }),
            }),
        },
        {
            name: 'server-mariadb-only',
            path: `/servers/${longServer}/databases?q=customer&add=mysql`,
            props: programsPage([postgres], {
                offers: [
                    {
                        ...mysqlOffer,
                        refusal:
                            'The maker of this database has no packages for the ARM processor of this server. Use a server with an Intel or AMD processor.',
                    },
                    mariadbOffer,
                ],
                memory: databaseMemory({ offered: [mariadbMemory] }),
            }),
        },
        {
            name: 'server-mysql-tight',
            path: `/servers/${longServer}/databases?q=customer`,
            props: programsPage([postgres], {
                offers,
                memory: databaseMemory({
                    total: 1963,
                    kept: 1420,
                    programs: [{ kind: 'postgresql', now: 212, most: 384 }],
                    offered: [
                        { kind: 'mysql', now: 224, most: 352 },
                        { kind: 'mariadb', now: 110, most: 256 },
                    ],
                }),
            }),
            press: ['Add MySQL or MariaDB'],
        },
        {
            name: 'server-mysql-refused',
            path: `/servers/${server}/databases`,
            props: programsPage([postgres], {
                offers: offers.map((offer) => ({
                    ...offer,
                    refusal: `${offer.kind === 'mysql' ? 'MySQL' : 'MariaDB'} beside PostgreSQL needs a server with 2 GB of memory, and acme-logistics-eu-central-production-app-server-01 has less.`,
                })),
            }),
        },
        {
            name: 'server-mysql-installing',
            path: `/servers/${longServer}/databases?q=customer`,
            props: programsPage(
                [
                    { ...postgres, release: '18.1' },
                    {
                        ...mysql,
                        state: 'installing',
                        release: null,
                        running: null,
                        connections: null,
                        max_connections: null,
                    },
                ],
                {
                    memory: { ...both, programs: [both.programs[0], { ...mysqlMemory, now: null }] },
                    installation: mysqlJob('installing'),
                },
            ),
        },
        {
            name: 'server-mysql-failed',
            path: `/servers/${server}/databases`,
            props: programsPage([postgres, { ...mysql, state: 'failed' }], {
                offers,
                memory: databaseMemory({ offered: eitherMemory }),
                installation: mysqlJob('failed', {
                    finished_at: new Date().toISOString(),
                    error: `The server could not read the package source of MySQL. ${longText}`,
                }),
            }),
        },
        {
            name: 'server-mysql-ready',
            path: `/servers/${longServer}/databases`,
            props: programsPage([postgres, mysql], { memory: both }),
        },
        {
            name: 'server-mariadb-ready',
            path: `/servers/${server}/databases`,
            props: programsPage([postgres, mariadb], {
                memory: databaseMemory({ programs: [{ kind: 'postgresql', now: 212, most: 640 }, mariadbMemory] }),
            }),
        },
        {
            name: 'server-mysql-ready-few',
            path: `/servers/${server}/databases`,
            props: programsPage([postgres, { ...mysql, connections: 57 }], { memory: both }),
        },
        {
            name: 'server-mysql-alone',
            path: `/servers/${server}/databases`,
            props: {
                ...programsPage(
                    [{ ...mysql, running: false }],
                    { memory: { ...both, programs: [mysqlMemory] } },
                    { role: 'app' },
                ),
                databases: [],
            },
        },
        {
            name: 'server-mysql-unused',
            path: `/servers/${server}/databases`,
            props: programsPage([postgres, { ...mysql, running: false }], { memory: both }),
        },
        {
            name: 'server-mysql-stopped-tab',
            path: `/servers/${longServer}/databases`,
            props: {
                ...programsPage([postgres, { ...mysql, running: false }], { memory: both }),
                stopped: [stoppedProgram(12, 5)],
            },
        },
        {
            name: 'server-database-stopped',
            path: `/servers/${longServer}`,
            props: { can_manage: true, stopped: [stoppedProgram(12, 5)], outage: databaseOutage },
        },
        {
            name: 'server-database-answers-again',
            path: `/servers/${longServer}`,
            props: { can_manage: true, stopped: [], outage: { ...databaseOutage, ...answersAgain } },
        },
        {
            name: 'server-database-stopped-one',
            path: `/servers/${server}`,
            props: {
                can_manage: true,
                stopped: [{ ...stoppedProgram(2, 0), sites: [{ id: 'shop', name: 'shop' }], used_by: 1 }],
                sites: [],
            },
        },
        {
            name: 'server-database-stopped-both',
            path: `/servers/${longServer}`,
            props: {
                can_manage: true,
                stopped: [stoppedProgram(3, 3, { kind: 'postgresql', runs: true }), stoppedProgram(2, 2)],
                outage: { ...databaseOutage, reacted_at: minutesAgo(1), reacted_by: 'Alexandra Featherstone' },
            },
        },
        {
            name: 'server-database-not-started',
            path: `/servers/${longServer}`,
            props: {
                can_manage: true,
                stopped: [stoppedProgram(12, 12)],
                outage: databaseOutage,
                disk: { used_percent: 99.6, almost_full: true, grew_bytes: 61e9, over_days: 6, full_at: soon },
            },
            flash: { not_started: notStarted },
        },
        {
            name: 'server-mysql-overview',
            path: `/servers/${longServer}`,
            props: { server: { programs: [postgres, mysql] } },
        },
        {
            name: 'server-database-only',
            path: `/servers/${longServer}`,
            props: { server: { role: 'database' }, sites: [], databases: longDatabases, database_sizes: longSizes },
        },
        {
            name: 'server-backups',
            path: `/servers/${longServer}/backups`,
            open: ['Turn on', 'Change', 'Select'],
            props: {
                backups: {
                    sites: coverage,
                    nights: { dates: nights.map(({ date }) => date), reasons: [longText] },
                    summary: { sites: 7, fresh: 3, unplanned: 2, next_run_at: soon, stored_bytes: null },
                    without_database: 3,
                    ...backupSetup,
                    can_plan: true,
                },
            },
        },
        { name: 'server-access', path: `/servers/${longServer}/access` },
        { name: 'server-security', path: `/servers/${longServer}/security` },
        ...securityPages(longServer),
        ...allSecurityPages,
        { name: 'server-tuning', path: `/servers/${longServer}/tuning` },
        ...tuningPages(longServer),
        ...mariadbStates(longServer, liveLogOf),
        { name: 'server-updates', path: `/servers/${longServer}/updates` },
        ...buildServerPages(longServer),
        {
            name: 'server-logs',
            path: `/servers/${longServer}/logs?source=system`,
            props: { logs: { sources: serverLogs, agent_needed: null, sites_live: false } },
            answers: { '/logs/stream': liveLog },
        },
        {
            name: 'server-logs-older-agent',
            path: `/servers/${longServer}/logs?source=postgresql`,
            props: { logs: { sources: serverLogs, agent_needed: '0.15.0', sites_live: false } },
        },
        {
            name: 'server-logs-problem',
            path: `/servers/${longServer}/logs`,
            props: {
                sites: [
                    {
                        id: 'long',
                        name: 'customer-support-and-warehouse-synchronisation-portal',
                        domain: 'customer-support.europe.acme-logistics.example.com',
                        runtime: 'php',
                        status: 'down',
                    },
                ],
                logs: {
                    sources: serverLogs,
                    sites_live: false,
                    problem: { kind: 'site_down', since: before, site_id: 'long' },
                },
            },
            answers: { '/logs/lines': { lines: logLines, cursor: 's=1', missing: false } },
        },
        {
            name: 'server-settings',
            path: `/servers/${longServer}/settings`,
            open: ['Edit provider', 'Move', 'Remove server'],
        },
        { name: 'server', path: `/servers/${server}` },
        {
            name: 'server-silent',
            path: `/servers/${longServer}`,
            props: { server: { unreachable_since: before, metrics_error: longText } },
        },
        {
            name: 'server-stale',
            path: `/servers/${longServer}`,
            props: { sites: [], reading: { at: before, reboot_required: true } },
        },
        {
            name: 'server-updates-silent',
            path: `/servers/${longServer}/updates`,
            props: { server: { unreachable_since: before }, installs: { list: [], more: 0 } },
        },
        ...['', '/updates'].map((tab) => ({
            name: `server-old-programs${tab.replace('/', '-')}`,
            path: `/servers/${longServer}${tab}`,
            props: {
                reading: { at: new Date().toISOString(), reboot_required: false, uptime_seconds: 7_776_000 },
                sites: [],
                updates: {
                    state: 'behind',
                    looked_at: new Date().toISOString(),
                    sources: [],
                    waiting: [],
                    skipped: 0,
                    agent_needed: '0.13.0',
                    old_files: [
                        {
                            kind: 'service',
                            name: 'acme-logistics-warehouse-label-printer-connection.service',
                            php: false,
                        },
                        { kind: 'server', name: 'dbus.service', php: false },
                    ],
                },
            },
        })),
        ...updateRows(`/servers/${longServer}/updates`),
        { name: 'server-updates-one', path: `/servers/${longServer}/updates`, props: { installs: oneInstall } },
        {
            name: 'server-updates-older-agent',
            path: `/servers/${longServer}/updates`,
            props: { installs: { agent_needed: '0.15.0', list: [], more: 0 } },
        },
        {
            name: 'server-disk',
            path: `/servers/${longServer}`,
            props: {
                disk: { used_percent: 94, almost_full: true, grew_bytes: 61e9, over_days: 6, full_at: soon },
            },
        },
        {
            name: 'server-alerts',
            path: `/servers/${server}`,
            props: { server: { open_alerts: ['CPU load', 'Memory', 'Disk'] }, sites: [] },
        },
        {
            name: 'server-unknown',
            path: `/servers/${server}`,
            props: { tab: null, server: { host_key_fingerprint: null } },
        },
        { name: 'server-provisioning', path: `/servers/${provisioning}` },
        { name: 'server-failed', path: `/servers/${failed}` },
        {
            name: 'server-waiting',
            path: `/servers/${provisioning}`,
            props: {
                server: {
                    status: 'waiting',
                    connection: { expires_at: soon, reported: false, active: true, failures: [] },
                },
            },
        },
        ...connectStates(`/servers/${provisioning}`),
        { name: 'sites', path: '/sites' },
        { name: 'sites-project', path: `/sites?project=${longProject}` },
        { name: 'sites-kind', path: '/sites?kind=rust' },
        { name: 'sites-filters', path: '/sites?kind=rust', press: ['Filter'] },
        ...phpLists,
        { name: 'sites-php-none', path: '/sites?extension=gmp&php=changed' },
        { name: 'sites-none', path: '/sites?q=nothing-has-this-name' },
        { name: 'site-create', path: '/sites/create' },
        ...repositories,
        ...databaseChoices,
        ...buildCreatePages(chosen, plainPhp, shopServer),
        ...redisCreatePages(chosen, plainPhp, shopServer),
        ...siteDatabases(longSite),
        ...tabs.map((tab) => ({
            name: `site-${tab}`,
            path: `/sites/${longSite}${tab === 'overview' ? '' : `/${tab}`}`,
            open: ['Delete site'],
        })),
        ...arrivalPages(longSite),
        ...protectionPages(longSite),
        ...queuePages(longSite),
        ...horizonPages(longSite),
        ...redisPages(longSite),
        ...buildSettingsPages(longSite),
        ...databasePages.map(({ name, ...page }) => ({ name, path: `/sites/${longSite}/database`, ...page })),
        { name: 'shop-overview', path: `/sites/${shop}` },
        {
            name: 'site-php-setup',
            path: `/sites/${longSite}`,
            props: {
                ...phpSite({ setup_status: 'running' }, '8.5'),
                setup_stage: 'php',
                setup_php: phpLog.slice(1),
            },
        },
        {
            name: 'site-php-setup-failed',
            path: `/sites/${longSite}`,
            props: {
                ...phpSite({ setup_status: 'failed', setup_error: longText }, '8.5'),
                setup_stage: 'php',
                setup_php: phpLog.slice(1),
            },
        },
        {
            name: 'site-php',
            path: `/sites/${longSite}/settings`,
            props: phpPage({}, '8.5'),
        },
        {
            name: 'site-php-large',
            path: `/sites/${longSite}/settings`,
            press: ['Less: Memory for one request'],
            open: ['Review and save'],
            props: {
                ...phpSite({}, '8.5'),
                ...phpValues({
                    chosen: {
                        memory: 2048,
                        processes: 64,
                        start: 'needed',
                        upload: 2048,
                        seconds: 3600,
                        fields: 100_000,
                        max_memory: 4096,
                        job_memory: 4096,
                        block_commands: true,
                        more: { 'pcre.backtrack_limit': 10_000_000, allow_url_fopen: 0 },
                    },
                    before: { settings: {}, actor: 'Alexandra Featherstone-Richardson', at: before },
                    neighbours: 400,
                }),
            },
        },
        {
            name: 'site-php-jobs',
            path: `/sites/${longSite}/settings`,
            press: ['More: Memory for one job'],
            open: ['Review and save'],
            props: { ...phpSite({}, '8.5'), ...phpValues({ chosen: { job_memory: 512 } }) },
        },
        {
            name: 'site-php-more',
            path: `/sites/${longSite}/settings`,
            press: [
                'More PHP settings',
                'More: Steps for one text',
                'More: End a request after',
                'More: Most memory a request may ask for',
            ],
            props: {
                ...phpSite({}, '8.5'),
                ...phpValues({
                    chosen: { more: { max_file_uploads: 50, 'zend.exception_ignore_args': 0 }, block_commands: true },
                }),
            },
        },
        {
            name: 'site-php-more-old',
            path: `/sites/${longSite}/settings`,
            props: { ...phpSite({}, '8.3'), ...phpValues({ chosen: { max_memory: 512 }, max_memory_since: '8.5' }) },
        },
        ...Object.entries(phpUsed).map(([name, used]) => ({
            name: `site-php-${name}`,
            path: `/sites/${longSite}/settings`,
            press: { hit: ['Set to 192'], 'raised-review': ['More: Most memory', 'Review and save'] }[name],
            props: { ...phpSite({}, '8.5'), ...phpValues({ used }) },
        })),
        {
            name: 'site-php-values-moving',
            path: `/sites/${longSite}/settings`,
            props: phpPage({}, '8.4', { change: phpChange('running', { to: '8.4', settings: true }) }),
        },
        phpExt(longSite, 'extensions', phpHas(['gmp', 'memcached', 'msgpack']), ['Find an extension']),
        phpExt(longSite, 'needs', phpHas(['gmp'], { app: phpAsks([imagick]) })),
        phpExt(
            longSite,
            'needs-list',
            phpHas(['gmp'], { app: phpAsks([imagick, acme]) }, { imagick: { needed_by: [imagick.by] } }),
            ['Find an extension'],
        ),
        phpExt(
            longSite,
            'needs-many',
            phpHas([], { app: phpAsks([imagick, { id: 'soap', name: 'soap', by: 'composer.json' }]) }),
        ),
        phpExt(longSite, 'group', phpHas(['gmp', 'soap']), ['Find an extension', 'Databases and search']),
        phpExt(
            longSite,
            'others',
            phpHas(
                ['imagick', 'gmp', 'soap'],
                {},
                { imagick: { others: 128 }, gmp: { others: 1 }, soap: { others: 0 } },
            ),
        ),
        phpExt(longSite, 'none', phpHas()),
        phpExt(longSite, 'many', phpHas(manyExtensions, { until: soon })),
        phpExt(longSite, 'unknown', phpHas([], { app: null })),
        phpExt(longSite, 'broken', phpHas(['imagick', 'gmp'], {}, { imagick: { failing: true } })),
        phpExt(
            longSite,
            'broken-many',
            phpHas(
                ['imagick', 'gmp', 'soap'],
                {},
                { imagick: { failing: true, needed_by: [imagick.by] }, soap: { failing: true } },
            ),
        ),
        phpExt(longSite, 'broken-list', phpHas(['imagick', 'gmp'], {}, { imagick: { failing: true } }), [
            'Find an extension',
        ]),
        phpExt(longSite, 'temporary', phpHas(['gmp', 'xdebug'], { until: soon })),
        phpExt(longSite, 'longer', phpHas(['gmp', 'xdebug', 'pcov'], { until: soon }), ['Keep xdebug on for longer']),
        phpExt(longSite, 'add', phpHas(['gmp', 'imagick']), [], '?add=memcached'),
        phpExt(longSite, 'add-xdebug', phpHas(['gmp', 'imagick']), [], '?add=xdebug'),
        phpExt(longSite, 'add-many', phpHas(manyExtensions, { until: soon }), [], '?add=pcov,rdkafka,opentelemetry'),
        phpExt(longSite, 'remove', phpHas(['gmp', 'soap']), ['Remove soap']),
        phpExt(longSite, 'refused', phpHas(['gmp', 'soap']), ['Remove gmp']),
        phpExt(
            longSite,
            'absent',
            phpHas([], { app: phpAsks([{ ...imagick, by: null }]) }, { imagick: { available: false } }),
            [],
        ),
        {
            name: 'site-php-ext-moving',
            path: `/sites/${longSite}/settings`,
            props: {
                ...phpPage({}, '8.4', {
                    change: phpChange('running', { to: '8.4', extensions: { added: ['imagick'], removed: [] } }),
                }),
                php_extensions: phpHas(['gmp'], { app: phpAsks([imagick]) }),
            },
        },
        {
            name: 'site-php-ext-failed',
            path: `/sites/${longSite}/settings`,
            props: {
                ...phpPage({}, '8.4', {
                    change: phpChange('failed', {
                        to: '8.4',
                        extensions: { added: ['imagick'], removed: [] },
                        finished_at: new Date().toISOString(),
                        error: 'In a trial, PHP started without imagick. The live site was not touched.',
                    }),
                }),
                php_extensions: phpHas(['gmp'], { app: phpAsks([imagick]) }),
            },
        },
        ...[
            { name: 'retrying', state: 'running', extensions: { again: ['imagick'] } },
            { name: 'lengthening', state: 'running', extensions: { longer: ['xdebug', 'pcov'] } },
            {
                name: 'retry-failed',
                state: 'failed',
                extensions: { again: ['imagick'] },
                error: 'PHP 8.4 does not load the newest imagick either, so the package does not work on this server. Remove it, or try again after its next update. The site is as it was.',
            },
        ].map(({ name, state, extensions, error = null }) => ({
            name: `site-php-ext-${name}`,
            path: `/sites/${longSite}/settings`,
            props: {
                ...phpPage({}, '8.4', {
                    change: phpChange(state, {
                        to: '8.4',
                        extensions: { added: [], removed: [], ...extensions },
                        finished_at: error && new Date().toISOString(),
                        error,
                    }),
                }),
                php_extensions: phpHas(
                    ['imagick', 'gmp', 'xdebug', 'pcov'],
                    { until: soon },
                    { imagick: { failing: true } },
                ),
            },
        })),
        {
            name: 'site-php-ext-back',
            path: `/sites/${longSite}/settings`,
            props: {
                ...phpPage({}, '8.4', {
                    note: 'PHP loads imagick again, but /up still answers 500. The site has another problem too.',
                }),
                php_extensions: phpHas(['imagick', 'gmp']),
            },
        },
        {
            name: 'site-php-ext-lost',
            path: `/sites/${longSite}`,
            props: {
                app_news: { sha: 'a1b2c3d', live: true, php: null, extensions: [], failing: [imagick], queue: null },
            },
        },
        {
            name: 'site-php-ext-lost-many',
            path: `/sites/${longSite}`,
            props: {
                app_news: {
                    sha: 'a1b2c3d',
                    live: true,
                    php: null,
                    extensions: [{ id: 'soap', name: 'soap', by: 'composer.json' }],
                    failing: [imagick, { id: 'gmp', name: 'gmp', by: 'composer.json' }],
                    queue: null,
                },
            },
        },
        {
            name: 'site-php-ext-version',
            path: `/sites/${longSite}/settings`,
            press: ['Change version'],
            answers: { '/php-version': { refused: [] } },
            props: {
                ...phpPage({}, '8.4', {
                    choices: phpSite({}).php.choices.map((choice) =>
                        choice.version === '8.6' ? { ...choice, lacks: ['imagick', 'gmp'] } : choice,
                    ),
                }),
                php_extensions: phpHas(['gmp', 'imagick', 'soap']),
            },
        },
        {
            name: 'site-php-ext-news',
            path: `/sites/${longSite}`,
            props: {
                app_news: { sha: 'a1b2c3d', live: true, php: null, extensions: [imagick], failing: [], queue: null },
            },
        },
        {
            name: 'site-php-limit',
            path: `/sites/${longSite}`,
            props: { php_limit: { of: 'seconds', ...phpHit } },
        },
        {
            name: 'site-php-limit-news',
            path: `/sites/${longSite}`,
            props: {
                php_limit: { of: 'memory', count: 3, last: before },
                app_news: { sha: 'a1b2c3d', live: true, php: null, extensions: [imagick], failing: [], queue: null },
            },
        },
        {
            name: 'site-down',
            path: `/sites/${longSite}`,
            props: siteDown(
                6,
                downChanges,
                0,
                stops(refusedLogin, {
                    reason: { part: 'database', text: 'The database refuses the password of the app.' },
                    said: { line: refusedLine, count: 38, more: false, first: minutesAgo(6), last: minutesAgo(1) },
                }),
            ),
        },
        {
            name: 'site-answers-again',
            path: `/sites/${longSite}`,
            props: {
                site: { status: 'up' },
                outage: { ...databaseOutage, kind: 'site', name: 'shop', ...answersAgain },
            },
        },
        {
            name: 'site-database-silent',
            path: `/sites/${longSite}`,
            props: { site: { status: 'up' }, database_stopped: silentDatabase },
        },
        {
            name: 'site-database-silent-down',
            path: `/sites/${longSite}`,
            props: {
                ...siteDown(
                    4,
                    [],
                    0,
                    stops(silentParts, { reason: { part: 'database', text: 'The database does not answer.' } }),
                ),
                database_stopped: silentDatabase,
            },
        },
        {
            name: 'site-database-silent-tab',
            path: `/sites/${longSite}/logs`,
            props: { site: { status: 'up' }, database_stopped: silentDatabase },
        },
        {
            name: 'site-down-hours',
            path: `/sites/${longSite}`,
            props: siteDown(
                400,
                downChanges.slice(2),
                12,
                stops(refusedLogin, {
                    database_server: { id: 'b', name: 'acme-logistics-europe-production-database-server-01' },
                    reason: { part: 'database', text: 'The database refuses the password of the app.' },
                    said: { line: 'Out of memory', count: 2000, more: true, first: null, last: minutesAgo(1) },
                }),
            ),
        },
        {
            name: 'site-down-stopped',
            path: `/sites/${longSite}`,
            props: siteDown(
                6,
                downChanges,
                0,
                stops(
                    [
                        ...stopStart,
                        stopPart('app', 'bad', 'It stopped by itself', { since: minutesAgo(6), line: 'unknown' }),
                        stopPart('database', 'ok', 'PostgreSQL answers'),
                    ],
                    { database_elsewhere: true, reason: { part: 'app', text: 'The app stopped by itself.' } },
                ),
            ),
        },
        {
            name: 'site-down-outside',
            path: `/sites/${longSite}`,
            props: siteDown(
                6,
                [],
                0,
                stops(
                    [
                        stopPart('visitors', 'unknown', 'The last check got no answer'),
                        stopPart('web_server', 'ok', 'Nginx runs', { line: 'bad', cut: 'No answer' }),
                        stopPart('app', 'ok', 'It answers on the server'),
                    ],
                    {
                        reason: {
                            part: 'web_server',
                            text: 'Nginx and the app work on the server, but the last check from outside got no answer.',
                        },
                    },
                ),
            ),
        },
        {
            name: 'site-down-unknown',
            path: `/sites/${longSite}`,
            props: siteDown(
                6,
                [],
                0,
                stops(
                    [
                        stopStart[0],
                        stopPart('web_server', 'ok', 'Nginx answered the last check'),
                        stopPart('app', 'bad', 'Visitors get 500', { line: 'ok' }),
                        stopPart('database', 'unknown', 'Not known'),
                    ],
                    { asked_at: null, silence: 'old_agent', room: null, log_read: false },
                ),
            ),
        },
        ...Object.entries({
            busy: { lines: busyLog },
            kind: { lines: busyLog, press: ['Undefined array key'] },
            more: { lines: busyLog, press: ['2 more'] },
            // Lines as they are most of the time: long enough for the strip, with nothing wrong.
            calm: { lines: busyLog.filter(({ msg }) => msg.startsWith('GET')) },
            short: { lines: logLines.slice(0, 3) },
            timeless: { lines: busyLog.slice(0, 700).map((line) => ({ ...line, t: '' })) },
            silent: { lines: [], reason: 'silent' },
            stopped: { lines: [], reason: 'limit-person' },
        }).map(([name, { lines, reason, press }]) => ({
            name: `site-logs-${name}`,
            path: `/sites/${longSite}/logs`,
            press,
            props: { live_logs: true, deployments: [logDeploy] },
            answers: { '/logs/stream': liveLogOf(lines, reason) },
        })),
        {
            name: 'site-logs-in-a-file',
            path: `/sites/${longSite}/logs`,
            props: { live_logs: false, app_output: { log: 'file', size: 1.2e9, mail: 'log', waiting: false } },
            answers: { '/logs/lines': { lines: [], cursor: null, missing: false } },
        },
        {
            name: 'site-logs-no-mail',
            path: `/sites/${longSite}/logs`,
            props: { live_logs: true, app_output: { log: null, size: null, mail: 'unset', waiting: true } },
            answers: { '/logs/stream': liveLogOf(busyLog) },
        },
        {
            name: 'site-logs-empty',
            path: `/sites/${longSite}/logs`,
            props: { live_logs: false },
            answers: { '/logs/lines': { lines: [], cursor: null, missing: false } },
        },
        {
            name: 'site-logs-older-agent',
            path: `/sites/${longSite}/logs`,
            props: { live_logs: false, deployments: [logDeploy] },
            answers: { '/logs/lines': { lines: busyLog.slice(-600), cursor: 's=1', missing: false } },
        },
        {
            name: 'site-app-news',
            path: `/sites/${longSite}`,
            props: {
                app_news: {
                    sha: 'a1b2c3d',
                    live: true,
                    php: {
                        runs: '8.4',
                        asked: '^8.5',
                        blocked_by: 'acme-logistics-europe/warehouse-stock-synchronisation',
                        suggested: '8.5',
                    },
                    extensions: [],
                    failing: [],
                    queue: { workers: 1, driver: 'deferred' },
                },
            },
        },
        { name: 'site-php-settings', path: `/sites/${longSite}/settings`, props: phpSite({}) },
        {
            name: 'site-php-changing',
            path: `/sites/${longSite}/settings`,
            props: phpPage({}, '8.4', { change: phpChange('running') }),
        },
        {
            name: 'site-php-failed',
            path: `/sites/${longSite}/settings`,
            props: phpPage({}, '8.4', {
                built_for: '8.3',
                change: phpChange('failed', {
                    finished_at: new Date().toISOString(),
                    error: 'The new version did not answer /up with 200. The site stays on PHP 8.4.',
                    log: [...phpLog, line('bad', longText)],
                }),
            }),
        },
        ...['offered', 'removing', 'kept', 'removed'].map((state) => ({
            name: `site-php-${state}`,
            path: `/sites/${longSite}/settings`,
            props: phpPage({}, '8.4', {
                change: phpChange('failed', {
                    finished_at: new Date().toISOString(),
                    error: 'The new version did not answer /up with 200. The site stays on PHP 8.4.',
                    leftover: { state, error: state === 'kept' ? longText : null },
                }),
            }),
        })),
        {
            name: 'site-php-old-agent',
            path: `/sites/${longSite}/settings`,
            props: phpPage({}, '8.3', {
                problem:
                    'Changing the PHP version needs sokmo-agent 0.14.0 or later, and production-frankfurt-web-server-1 has 0.12.0. Servers install a new agent by themselves within a day of its release.',
            }),
        },
        ...firstDeploys(longSite),
        ...browserValues(longSite),
        { name: 'environment', path: `/sites/${longSite}/environment`, open: ['Add key', 'Add variable'] },
        {
            name: 'environment-kept-app-key',
            path: `/sites/${longSite}/environment`,
            props: { site: { app_key_kept: true } },
        },
        ...['saved', 'kept', 'changing', 'waiting', 'unclear'].map((app_key) => ({
            name: `site-backups-app-key-${app_key}`,
            path: `/sites/${longSite}/backups`,
            open: ['Recovery keys'],
            props: { backups: { app_key, can_download_key: true } },
        })),
        { name: 'deployments', path: '/deployments' },
        { name: 'deployment-long', path: `/deployments/${longDeploy}` },
        { name: 'deployment-rolled-back', path: `/deployments/${deploy}` },
        ...deployPages(liveDeploy, shop),
        ...buildDeployPages(liveDeploy),
        { name: 'backups-none', path: '/backups' },
        ...panelCopyPages({ sites: coverage, nights, setup: backupSetup, soon }),
        {
            name: 'backups',
            path: '/backups',
            open: ['Turn on', 'Change', 'Select', 'Show the sites'],
            props: {
                view: 'sites',
                sites: coverage,
                nights: { dates: nights.map(({ date }) => date), reasons: [longText] },
                summary: { sites: 7, fresh: 3, unplanned: 2, next_run_at: soon, stored_bytes: 734_003_200 },
                new_sites: { every: 'six_hours', keep_days: 90, storage: 'a' },
                without_database: 3,
                ...backupSetup,
                can_plan: true,
            },
        },
        {
            name: 'backups-first-day',
            path: '/backups',
            open: ['more servers'],
            props: {
                view: 'sites',
                sites: firstDay,
                nights: { dates: nights.map(({ date }) => date), reasons: [longText] },
                summary: { sites: 60, fresh: 28, unplanned: 0, next_run_at: soon, stored_bytes: 734_003_200 },
                new_sites: null,
                without_database: 0,
                ...backupSetup,
                can_plan: true,
            },
        },
        ...firstCopies(`/sites/${longSite}/backups`),
        ...backupStates(
            { longSite, shop },
            {
                copy: backupRows[1],
                setup: backupSetup,
                plan: mysqlBackups('passed').plan,
                tests: restoreTests,
                reason: longText,
                refused: 'The key may not write to acme-logistics-europe. Give it the right PutObject.',
            },
        ),
        {
            name: 'backups-history',
            path: '/backups?view=history',
            open: ['Backup of'],
            props: { view: 'history', backups: backupRows, ...backupSetup, can_stop: true },
        },
        {
            name: 'site-backups-planned',
            path: `/sites/${longSite}/backups`,
            open: ['Change', 'Back up now'],
            props: {
                backups: {
                    plan: {
                        every: 'six_hours',
                        keep_days: 90,
                        storage: 'a',
                        storage_name: 'Acme Logistics Europe customer uploads and backups',
                        time_zone: 'Europe/Berlin',
                        next_run_at: soon,
                        turned_on_by: 'Alexandra Featherstone-Richardson',
                        state: 'problem',
                        failing: true,
                        keeps_old: 'backup',
                    },
                    rows: backupRows,
                    total: 4,
                    nights,
                    tests: restoreTests('failed'),
                    disk: disk(null),
                    restore: null,
                    last_good: backupRows[1],
                    needs_agent: null,
                    can_start: true,
                    other_database: null,
                    ...backupSetup,
                },
            },
        },
        {
            name: 'site-backups-first',
            path: `/sites/${longSite}/backups`,
            props: {
                backups: {
                    plan: null,
                    rows: backupRows.slice(1, 2),
                    total: 1,
                    nights: nights.map((night) => ({ ...night, state: 'unknown', bytes: null, backup_id: null })),
                    tests: restoreTests('never'),
                    disk: null,
                    restore: null,
                    last_good: backupRows[1],
                    needs_agent: null,
                    can_start: true,
                    other_database: null,
                    ...backupSetup,
                },
            },
        },
        ...[
            restore({ status: 'restoring', tables: null, rows: null }),
            restore({ status: 'ready' }),
            restore({
                status: 'live',
                kept_name: 'customer_support_europe_acme_logis_before_20261223_050607',
                switched_at: before,
            }),
            restore({ status: 'failed', tables: null, finished_at: before }),
        ].map((restore) => ({
            name: `site-restore-${restore.status}`,
            path: `/sites/${longSite}/backups`,
            open: ['Switch the site', 'Go back to the old data', 'Remove', 'Restore'],
            props: {
                backups: {
                    plan: null,
                    rows: manyBackups,
                    total: 360,
                    nights,
                    tests: restoreTests('passed'),
                    disk: disk(restore.status === 'failed' ? 9_734_003_200 : 298_734_003_200),
                    restore,
                    last_good: manyBackups[0],
                    needs_agent: null,
                    can_start: true,
                    other_database: null,
                    ...backupSetup,
                },
            },
        })),
        ...['never', 'passed', 'skipped', 'not_run', 'failed', 'overdue', 'running', 'waiting'].map((state) => ({
            name: `site-test-${state}`,
            path: `/sites/${longSite}/backups`,
            props: {
                backups: {
                    plan: {
                        every: 'daily',
                        keep_days: 14,
                        storage: 'a',
                        storage_name: 'Offsite',
                        time_zone: 'Europe/Berlin',
                        next_run_at: soon,
                        turned_on_by: 'Alexandra Featherstone-Richardson',
                        state: 'good',
                        failing: false,
                        keeps_old: false,
                    },
                    rows: manyBackups,
                    total: 360,
                    nights: nights.map((night) => ({
                        ...night,
                        state: 'saved',
                        bytes: 734_003_200,
                        failed: 0,
                        reason: null,
                    })),
                    tests: restoreTests(state),
                    disk: disk(null),
                    restore: null,
                    last_good: manyBackups[0],
                    needs_agent: null,
                    can_start: true,
                    other_database: null,
                    ...backupSetup,
                },
            },
        })),
        { name: 'connections', path: '/connections' },
        {
            name: 'connections-none',
            path: '/connections',
            props: {
                storage: { buckets: 0, untested: 0, failed: [] },
                ai: { apps: 0, tokens: 0, waiting: null, expired: null },
            },
        },
        {
            name: 'connections-broken',
            path: '/connections',
            props: {
                github: { registered: true, installed: false },
                storage: {
                    buckets: 24,
                    untested: 3,
                    failed: Array.from({ length: 12 }, () => ({
                        name: 'Acme Logistics Europe customer uploads and backups',
                        error: longText,
                    })),
                },
                ai: { apps: 12, tokens: 34, waiting: null, expired: 'Claude Code on the self-hosted build machine' },
                digitalocean: {
                    connected: true,
                    problem:
                        'The token may not create droplets. Make a new token with every scope in the list, replace it, then try again.',
                },
            },
        },
        {
            name: 'connections-waiting',
            path: '/connections',
            props: {
                github: { registered: true, installed: true },
                storage: { buckets: 24, untested: 13, failed: [] },
                ai: { apps: 0, tokens: 0, waiting: 'Claude Code on the self-hosted build machine', expired: null },
                digitalocean: { connected: true, problem: null },
            },
        },
        { name: 'storage-none', path: '/storage', open: ['Connect storage', 'Add storage'] },
        {
            name: 'storage',
            path: '/storage',
            open: ['Edit', 'Add'],
            props: {
                connections: [
                    {
                        id: 'a',
                        name: 'Acme Logistics Europe customer uploads and backups',
                        endpoint: 'https://s3.eu-central-003.storage.example.com',
                        region: 'eu-central-003',
                        bucket: 'acme-logistics-europe-customer-support-portal-production-uploads',
                        prefix: 'customer-support-portal/production',
                        key_hint: 'X7QP',
                        tested_at: before,
                        test_error: longText,
                        copies: { sites: 400, bytes: 2_147_483_648_000, newest: before, panel: true },
                        sites: [],
                        sites_with_key: [
                            'customer-support.europe.acme-logistics.example.com',
                            'shop.europe.acme-logistics.example.com',
                            'docs.example.com',
                            'status.example.com',
                        ],
                    },
                ],
            },
        },
        { name: 'github-none', path: '/github' },
        { name: 'github-own-account', path: '/github', press: ['My own account'] },
        githubPage('github-install', { state: 'not_installed' }, { installed: false }),
        githubPage('github-deleted', { state: 'deleted' }),
        githubPage('github-loading', undefined),
        githubPage('github-no-answer', { state: 'unknown' }),
        githubPage('github-no-answer-yet', { state: 'unknown' }, { installed: false }),
        githubPage('github-no-repositories', connected([])),
        githubPage('github', connected(['shop', 'docs', 'internal-tools'])),
        githubPage(
            'github-many',
            connected([
                'a-repository-with-a-name-that-is-nearly-as-long-as-github-allows-it-to-be-europe-production',
                ...Array.from({ length: 59 }, (_, index) => `service-${index + 1}`),
            ]),
        ),
        {
            name: 'github-open',
            path: '/github',
            press: ['What GitHub shares with Sokmo', 'Use another account', 'My own account'],
            props: { app: githubApp, github: connected(['shop', 'docs']) },
        },
        { name: 'agents', path: '/agents', open: ['New token'] },
        {
            name: 'agents-connected',
            path: '/agents',
            flash: { token: 'sokmo_exampleexampleexampleexampleexampleexample' },
            props: {
                grants: ['connected', 'waiting', 'expired'].map((state) => ({
                    id: state,
                    name: 'Claude Code on the self-hosted build machine',
                    scope: 'deploy',
                    workspace: 'Acme Logistics Europe',
                    signed_in_by: 'Alexandra Featherstone-Richardson',
                    mine: true,
                    state,
                    last_used_at: state === 'connected' ? before : null,
                    examples:
                        state === 'connected'
                            ? [
                                  'Which of my sites are down?',
                                  'What happened in the last deploy of customer-support-portal.eu-central.staging.acme-logistics.example.com?',
                              ]
                            : [],
                })),
            },
        },
        { name: 'diary', path: '/audit' },
        {
            name: 'diary-php-extensions',
            path: '/audit',
            props: {
                entries: [
                    ['sokmo', 'Sokmo', 'done', { ended: 'xdebug and pcov' }],
                    ['user', 'Alexandra Featherstone-Richardson', 'done', { longer: 'xdebug and pcov' }],
                    ['user', 'Alexandra Featherstone-Richardson', 'started', { longer: 'xdebug for 4 hours' }],
                    ['user', 'Alexandra Featherstone-Richardson', 'done', { again: 'imagick' }],
                    ['user', 'Alexandra Featherstone-Richardson', 'failed', { again: 'imagick' }],
                    ['user', 'Alexandra Featherstone-Richardson', 'started', { again: 'imagick' }],
                ].map(([actor_type, actor_name, result, meta], index) => ({
                    id: `90${index}`,
                    actor_type,
                    actor_name,
                    action: 'site.php_extensions',
                    target: 'customer-support-portal-staging',
                    target_type: 'site',
                    target_id: longSite,
                    result,
                    created_at: before,
                    meta,
                })),
                next_page: null,
            },
        },
        { name: 'notifications-none', path: '/notifications', open: ['Add channel'] },
        ...Object.entries({
            off: {},
            waiting: { host: 'hc-ping.com' },
            works: { host: 'hc-ping.com', last_ok_at: before },
            failing: { host: 'hc-ping.com', last_ok_at: before, failing_since: before, error: longText },
        }).map(([state, of]) => ({
            name: `notifications-panel-down-${state}`,
            path: '/notifications',
            open: [state === 'off' ? 'Set up' : 'Change'],
            props: { heartbeat: { host: null, last_ok_at: null, failing_since: null, error: null, ...of } },
        })),
        {
            name: 'notifications-down-now',
            path: '/notifications',
            props: {
                outages: [
                    databaseOutage,
                    { ...databaseOutage, id: 'site', kind: 'site', name: 'shop', ...answersAgain },
                    { ...databaseOutage, id: 'old', kind: 'site', name: 'blog', ...answersAgain, unchecked: true },
                ],
            },
        },
        {
            name: 'notifications',
            path: '/notifications',
            open: ['Add channel'],
            props: {
                channels: ['email', 'slack', 'webhook'].map((type, id) => ({
                    id,
                    type,
                    name: 'Acme Logistics operations and on-call',
                    target: 'https://hooks.example.com/services/acme-logistics-europe/operations/on-call/0123456789',
                    events: ['deploy_failed', 'site_down', 'site_up', 'server_down'],
                    created_at: before,
                    last_delivery: {
                        id,
                        event: 'deploy_failed',
                        status: id ? 'failed' : 'sent',
                        attempts: 3,
                        response_code: id ? 503 : 200,
                        error: id ? longText : null,
                        created_at: before,
                    },
                })),
                deliveries: [0, 1, 2, 3].map((id) => ({
                    id,
                    channel_id: id % 3,
                    channel_name: 'Acme Logistics operations and on-call',
                    channel_type: 'slack',
                    event: 'deploy_failed',
                    title: 'Deploy failed: customer-support-portal.eu-central.staging.acme-logistics.example.com',
                    status: id ? 'failed' : 'sent',
                    attempts: 3,
                    response_code: id ? 503 : 200,
                    error: id ? longText : null,
                    sent_at: before,
                    created_at: before,
                })),
            },
        },
        { name: 'profile', path: '/settings/profile' },
        { name: 'appearance', path: '/settings/appearance', open: ['Import', 'Export'] },
        { name: 'appearance-surprise', path: '/settings/appearance', press: ['Surprise me'] },
        {
            name: 'appearance-full',
            path: '/settings/appearance',
            press: ['Surprise me'],
            open: ['More for', 'Import'],
            // Twenty with the longest name, in words and in one piece.
            props: {
                themes: Array.from({ length: 20 }, (_, index) => ({
                    key: `t${index}`,
                    name:
                        index % 2 ? `Late evenings at the harbour of Klang ${index}` : `${'W'.repeat(38)}${index + 10}`,
                    base: index % 3 ? 'dark' : 'light',
                    page: index % 3 ? '#17110c' : '#f6e9ec',
                    card: index % 3 ? '#241b14' : '#fffafb',
                    accent: '#c58af9',
                    cards: 'raised',
                })),
            },
        },
        { name: 'security', path: '/settings/security' },
        {
            name: 'security-on',
            path: '/settings/security',
            props: {
                passkeys: [
                    { id: 1, name: 'Alexandra’s work laptop with Touch ID', created_at: before, last_used_at: before },
                ],
                devices: [true, false].map((is_current, id) => ({
                    id: String(id),
                    name: 'Chrome on macOS, the work laptop at the office',
                    ip_address: '2001:db8:85a3:8d3:1319:8a2e:370:7348',
                    last_used_at: before,
                    expires_at: soon,
                    is_current,
                })),
                two_factor: { enabled: true, totp: true, recovery_codes_left: 6, confirmed_at: before },
            },
        },
        {
            name: 'team',
            path: '/settings/team',
            open: ['Invite', 'Invite people', 'Remove', 'Leave team', 'Cancel'],
            props: {
                members: ['owner', 'admin', 'deployer', 'viewer'].map((role, id) => ({
                    id: String(id),
                    name: 'Alexandra Featherstone-Richardson',
                    email: 'alexandra.featherstone-richardson@customer-support.acme-logistics.example.com',
                    role,
                    last_active_at: id ? before : null,
                    is_you: id === 0,
                    can_manage: id > 0,
                    root_servers: id ? [] : ['acme-logistics-eu-central-production-app-server-01'],
                })),
                invitations: [true, false].map((backed, id) => ({
                    id: String(id),
                    email: 'alexandra.featherstone-richardson@customer-support.acme-logistics.example.com',
                    role: 'deployer',
                    invited_by: 'Alexandra Featherstone-Richardson',
                    expires_at: soon,
                    backed,
                    can_manage: true,
                })),
                unsynced_sites: ['customer-support-portal.eu-central.staging.acme-logistics.example.com'],
                can_invite: true,
                grantable_roles: ['owner', 'admin', 'deployer', 'viewer'],
                mail_ready: true,
            },
        },
        { name: 'status-pages', path: '/status-pages' },
        { name: 'status-page', path: '/status-pages/01a29d00-0000-7000-8000-000000000194', open: ['Open an incident'] },
        { name: 'status-page-edit', path: '/status-pages/01a29d00-0000-7000-8000-000000000194/edit' },
        { name: 'ssh-keys', path: '/settings/ssh-keys' },
        { name: 'about', path: '/settings/about' },
        {
            name: 'about-security',
            path: '/settings/about',
            props: {
                updates: {
                    release: { signed: true },
                    security: { problems: holes, closed_by: 'v0.2.0', gone: false },
                    updater_installed: true,
                },
            },
        },
        {
            name: 'about-unsigned',
            path: '/settings/about',
            props: { updates: { release: { signed: false }, security: null, updater_installed: true } },
        },
        {
            name: 'overview-security',
            path: '/',
            props: { panel_release: { version: 'v19.10.12', security: urgent } },
        },
        {
            name: 'about-gone',
            path: '/settings/about',
            props: { updates: { release: null, security: { ...urgent, gone: true } } },
        },
        {
            name: 'overview-gone',
            path: '/',
            props: { panel_release: { version: null, security: { ...urgent, gone: true } } },
        },
    ];
}

/** What changes with the size of an account, for `--fleet`: 20 servers and 400 sites. */
export function fleetPages({ server, project, site }) {
    return [
        { name: 'overview', path: '/' },
        { name: 'sites', path: '/sites' },
        { name: 'sites-search', path: '/sites?q=shop' },
        { name: 'sites-kind', path: '/sites?kind=rust' },
        { name: 'sites-filters', path: '/sites?kind=rust', press: ['Filter'] },
        ...phpLists,
        { name: 'servers-filters', path: '/servers', press: ['Filter'] },
        { name: 'deployments-filters', path: '/deployments', press: ['Filter'] },
        { name: 'backups-filters', path: '/backups', press: ['Filter'] },
        { name: 'diary-filters', path: '/audit', press: ['Filter'] },
        { name: 'servers', path: '/servers' },
        { name: 'servers-security', path: '/servers/security' },
        { name: 'server', path: `/servers/${server}` },
        ...['sites', 'databases', 'backups', 'access', 'security', 'updates', 'tuning', 'settings'].map((tab) => ({
            name: `server-${tab}`,
            path: `/servers/${server}/${tab}`,
        })),
        ...mariadbStates(server, liveLogOf),
        { name: 'projects', path: '/projects' },
        { name: 'project', path: `/projects/${project}` },
        ...projectStates(`/projects/${project}`).filter(({ name }) => name.startsWith('project-fleet')),
        { name: 'site', path: `/sites/${site}` },
        { name: 'site-backups', path: `/sites/${site}/backups` },
        { name: 'site-create', path: '/sites/create' },
        ...repositories,
        { name: 'deployments', path: '/deployments' },
        { name: 'backups', path: '/backups' },
        { name: 'diary', path: '/audit' },
        { name: 'status-pages', path: '/status-pages' },
        { name: 'notifications', path: '/notifications' },
        { name: 'connections', path: '/connections' },
        { name: 'storage', path: '/storage' },
        { name: 'agents', path: '/agents' },
        { name: 'appearance', path: '/settings/appearance', open: ['Import', 'Export'] },
    ];
}

/** Width, height, whether fingers are used, and the pixel ratio (a zoomed page is a small page). */
export const views = [
    { name: '320', width: 320, height: 568, touch: true },
    { name: '360', width: 360, height: 740, touch: true },
    { name: '390', width: 390, height: 844, touch: true },
    { name: '430', width: 430, height: 932, touch: true },
    { name: '768', width: 768, height: 1024, touch: true },
    { name: '820', width: 820, height: 1180, touch: true },
    { name: '844x390', width: 844, height: 390, touch: true },
    { name: '1024 touch', width: 1024, height: 768, touch: true },
    { name: '1024', width: 1024, height: 768 },
    { name: '1200', width: 1200, height: 800 },
    { name: '1280', width: 1280, height: 800 },
    { name: '1440', width: 1440, height: 900 },
    { name: '200%', width: 640, height: 400, ratio: 2 },
    { name: '400%', width: 320, height: 200, ratio: 4 },
];
