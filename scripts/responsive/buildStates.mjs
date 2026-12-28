/* Builds on the server of a site: the choice for a new site, and a deploy in each way a build can go. */

import { full } from './deployChanges.mjs';
import { createPages, frontendFailures, frontendSteps, origins, settingsPages } from './frontendStates.mjs';

const ago = (seconds) => new Date(Date.now() - seconds * 1000).toISOString();
const longServer = 'acme-logistics-eu-central-production-app-server-01';
const longSite = 'customer-support-and-warehouse-synchronisation-europe-service';
const longText =
    'fix(checkout): keep the customer’s delivery address and discount code when the payment provider sends them back to an expired session (#4107)';
const longPerson = 'Alexandra Featherstone-Richardson of the platform team';

const createServer = { composer: { version: null, installs_first: true }, build_problem: null };
const possible = { possible: true, reason: null };

/** `chosen`, `project` and `server` come from pages.mjs: the create page with a Laravel PHP repository. */
export function buildCreatePages(chosen, project, server) {
    const page = (name, { source, from = {}, ...more } = {}) =>
        chosen(
            `build-${name}`,
            project,
            { runtime: 'php', server_build: possible, ...source },
            {
                path: '/sites/create?server=a',
                repo: 'acme/shop',
                ...more,
                servers: [{ ...server, name: 'fra-app-1', ...createServer, ...from }],
            },
        );
    return [
        page('server'),
        page('github', { press: ['GitHub Actions'] }),
        page('not-possible', {
            source: {
                server_build: {
                    possible: false,
                    reason: 'For now, a server can only build an app at the top of its repository.',
                },
            },
        }),
        page('old-agent', {
            from: {
                name: longServer,
                build_problem: `${longServer} needs sokmo-agent 0.17.0 to build. Update it on the server page.`,
            },
        }),
        page('has-file', { source: { workflow: true, workflow_file: 'deploy.yml', workflow_php: '8.5' } }),
        page('one-site', { from: { sites: 1 } }),
        page('400-sites', {
            from: {
                name: longServer,
                sites: 400,
                taken_names: Array.from({ length: 400 }, (_, n) => `shop-${n}`),
                site_users: Array.from({ length: 400 }, (_, n) => ({
                    id: `s${n}`,
                    user: `site_${n}`,
                    sites: [{ name: `shop-${n}`, domain: `shop-${n}.example.com` }],
                })),
            },
        }),
        page('long', {
            repo: `acme-logistics-europe/${longSite}`,
            from: { name: longServer },
        }),
        ...createPages(page, longServer, server.databases),
    ];
}

const order = [
    ['build_code', 'Get the code', 1100],
    ['build_packages', 'Install PHP packages', 9400],
    ['build_prepare', 'Prepare the app', 1900],
    ['build_pack', 'Check and pack', 700],
    ['download', 'Download the release', 300],
    ['link_shared', 'Link .env and storage', 60],
    ['migrate', 'Run migrations', 900],
    ['before_live', 'Run your command before going live', 400],
    ['try_release', 'Try the new release', 800],
    ['switch', 'Switch to the new release', 50],
    ['restart', 'Restart the app and workers', 1200],
    ['schedule_interrupt', 'Interrupt the scheduler', 200],
    ['health_check', 'Check the site is up', 600],
    ['rollback', 'Roll back if anything failed', null],
];
const withFrontend = order.toSpliced(3, 0, ...frontendSteps);

const stepsOf = (key) => (frontendSteps.some(([one]) => one === key) ? withFrontend : order);

/** The steps up to `key`, which has `status`. */
const stepsTo =
    (key, status, took = 6000, typical = true, all = stepsOf(key)) =>
    () => {
        // Few sites have a command of their own.
        const steps = all.filter(([one]) => one !== 'before_live' || key === one);
        const at = steps.findIndex(([one]) => one === key);
        return steps.map(([one, label, ms], n) => ({
            position: n + 1,
            key: one,
            label,
            status: n < at ? 'ok' : n === at ? status : 'pending',
            duration_ms: n < at ? ms : n === at && ['failed', 'skipped'].includes(status) ? took : null,
            started_at: n === at && ['running', 'skipped'].includes(status) ? ago(took / 1000) : null,
            typical_duration_ms: typical ? ms : null,
        }));
    };

/** All of them, and the command after going live failed. */
const afterLive = () => {
    const steps = stepsTo('rollback', 'skipped')();
    const failed = {
        key: 'after_live',
        label: 'Run your command after going live',
        status: 'failed',
        duration_ms: 700,
        started_at: null,
        typical_duration_ms: 700,
    };
    return steps.toSpliced(-1, 0, failed).map((step, n) => ({ ...step, position: n + 1 }));
};

const lines = [
    ['build_code', 'info', '$ fetch acme/shop at b7e21d0'],
    ['build_code', 'ok', 'Get the code done in 1.1s'],
    ['build_packages', 'info', '$ composer install --no-dev --prefer-dist'],
    ['build_packages', 'info', 'Installing dependencies from lock file'],
    ['build_packages', 'info', 'Package operations: 0 installs, 2 updates, 0 removals'],
    ['build_packages', 'info', '  - Upgrading laravel/framework (v13.4.0 => v13.5.1): Extracting archive'],
];
const log = (...rest) =>
    [...lines, ...rest].map(([step_key, kind, msg], n) => ({
        n: n + 1,
        t: ago(30 - n),
        step_key,
        kind,
        msg,
    }));

const problem = (code, text, more = {}) => ({
    code,
    text,
    missing: [],
    needed_mib: null,
    free_mib: null,
    ...more,
});
const again = { kind: 'again' };
const memory = problem('memory', 'This build needed more memory than the 600 MB it may use.');

/** Each way a build ends without a release: the code, what the panel says, the offer and the step. */
const failures = {
    memory: [memory, { kind: 'memory', memory_mib: 1200, from_disk_mib: null }],
    'memory-disk': [memory, { kind: 'memory', memory_mib: 1200, from_disk_mib: 600 }],
    'server-memory': [
        problem(
            'server_memory',
            'fra-app-1 has 210 MB of free memory, and a build of this site needs 340 MB. Try again when it is quieter, or build with GitHub Actions.',
            { needed_mib: 340, free_mib: 210 },
        ),
        again,
        'build_code',
    ],
    disk: [
        problem(
            'disk',
            'fra-app-1 has too little free disk space for a build. Sites and databases keep theirs. Free some space and try again, or build with GitHub Actions.',
        ),
        again,
        'build_code',
    ],
    time: [
        problem('time', 'The build reached its limit of 15 minutes. Try again, or build with GitHub Actions.'),
        again,
    ],
    extension: [
        problem('extension', 'The new release needs ext-imagick, and this site does not have it.', {
            missing: ['imagick'],
        }),
        { kind: 'extension', id: 'imagick', name: 'imagick' },
    ],
    'extension-unknown': [
        problem('extension', 'The new release needs ext-acme_pdf, and this site does not have it.', {
            missing: ['acme_pdf'],
        }),
        null,
    ],
    token: [problem('token', 'A package needs a sign-in that this site does not have.'), { kind: 'token' }],
    lock: [
        problem(
            'lock',
            'composer.lock does not fit composer.json. Run composer update on your computer and push both files.',
        ),
        null,
    ],
    php: [
        problem(
            'php',
            'The app or one of its packages does not work with the PHP version of this site. The log says which.',
        ),
        null,
    ],
    node: [
        problem(
            'node',
            'This app builds its frontend with Node.js, and Sokmo could not read that from GitHub before the build. Deploy again.',
        ),
        again,
        'build_code',
    ],
    app: [problem('app', 'The code is not a Laravel app with its files at the top.'), null, 'build_code'],
    'code-parts': [
        problem(
            'code_parts',
            'The repository uses Git LFS, and GitHub leaves those files out of its copy. Build with GitHub Actions instead.',
        ),
        { kind: 'github' },
        'build_code',
    ],
    command: [problem('command', 'A command of the build failed. The log says why.'), again, 'build_prepare'],
    code: [problem('code', 'GitHub did not give the code. Deploy again.'), again, 'build_code'],
    network: [problem('network', 'The server could not reach a source of packages. Deploy again.'), again],
    user: [
        problem(
            'user',
            'fra-app-1 has a user sokmo-build that Sokmo did not make. Rename or remove it on the server, then build again.',
        ),
        again,
        'build_code',
    ],
    interrupted: [
        problem('interrupted', 'The build was cut off, for example by a restart of the server.'),
        again,
        'build_packages',
        'running',
    ],
    ...frontendFailures(problem, again),
};

export function buildDeployPages(id) {
    /** The times are read when the page is opened, so a step that runs has just begun. */
    const page = (name, build, stepsNow, more = {}, open = {}) => ({
        name: `deployment-build-${name}`,
        path: `/deployments/${id}`,
        ...open,
        get props() {
            return pageProps(build, stepsNow(), more);
        },
    });
    const pageProps = (build, steps, more) => ({
        can_deploy: true,
        newest: true,
        cause: null,
        changes: null,
        rollback_sha: null,
        log: log(),
        ...more,
        steps,
        site: {
            name: 'shop',
            domain: 'shop.example.com',
            runtime: 'php',
            php_version: '8.5',
            port: undefined,
            health_path: '/up',
            status: 'up',
            release_unknown: false,
            release_id: 1,
            release_sha: '4c1f9aa',
            running_sha: null,
            repeated_releases: [],
            server_name: 'fra-app-1',
            builds_on: 'server',
            builds_frontend: true,
            ...more.site,
        },
        deployment: {
            sha: 'b7e21d0',
            full_sha: 'b7e21d0'.padEnd(40, '0'),
            release_id: null,
            previous_release_id: 1,
            previous_sha: '4c1f9aa',
            message: 'Show the price with tax',
            branch: 'main',
            actor: 'Alex Morgan',
            trigger: 'push',
            built_with: null,
            restored_healthy: null,
            cause: null,
            findings: [],
            status: 'failed',
            duration_ms: 29_000,
            created_at: ago(40),
            started_at: ago(30),
            ...more.deployment,
        },
        build: {
            state: 'running',
            waits_for: null,
            can_stop: false,
            stopped_by: null,
            memory_mib: 600,
            peak_mib: null,
            problem: null,
            offer: null,
            ...build,
        },
    });
    const running = { status: 'running', duration_ms: null };
    const going = (name, build, steps, more = {}) =>
        page(name, { can_stop: true, ...build }, steps, { ...more, deployment: { ...running, ...more.deployment } });
    const failed = Object.entries(failures).map(([name, [why, offer, step = 'build_packages', status = 'failed']]) =>
        page(
            name,
            {
                state: 'failed',
                problem: why,
                offer,
                node_file: why.said === 'node_version' ? '.nvmrc' : null,
                ...(stepsOf(step) === withFrontend && { memory_mib: 1024 }),
            },
            stepsTo(step, status),
            {
                log: log([step, 'err', why.text]),
            },
        ),
    );
    const queued = { deployment: { status: 'queued', started_at: null, duration_ms: null }, log: [] };
    const tried = {
        log: log(['try_release', 'err', 'GET /up answered 500']),
        cause: { summary: 'The new release answered 500.', detail: 'SQLSTATE[42S22]: Unknown column products.tax' },
        deployment: { release_id: 2, cause: 'app' },
    };
    return [
        going('running', {}, stepsTo('build_packages', 'running')),
        going('frontend-packages', { memory_mib: 1024 }, stepsTo('build_node', 'running')),
        going('frontend', { memory_mib: 1024 }, stepsTo('build_frontend', 'running')),
        going(
            'frontend-switched',
            { state: 'built', can_stop: false, memory_mib: 1024 },
            stepsTo('health_check', 'running', 300, true, withFrontend),
        ),
        going('running-first-time', {}, stepsTo('build_packages', 'running', 6000, false)),
        going('nothing-live', {}, stepsTo('build_packages', 'running', 6000, false), {
            site: { release_sha: null, release_id: null, status: 'pending' },
            deployment: { previous_sha: null, previous_release_id: null },
        }),
        going('trying', { state: 'built', can_stop: false }, stepsTo('try_release', 'running', 500)),
        going('switched', { state: 'built', can_stop: false }, stepsTo('health_check', 'running', 300)),
        going('waits', { state: 'waiting', waits_for: { site_id: 's', name: 'blog' } }, stepsTo(null), queued),
        going(
            'waits-hidden',
            { state: 'waiting', waits_for: { site_id: null, name: 'another site' } },
            () => [],
            queued,
        ),
        going('waits-long', { state: 'waiting', waits_for: { site_id: 's', name: longSite } }, stepsTo(null), {
            ...queued,
            site: { name: longSite, server_name: longServer, repeated_releases: [1] },
        }),
        ...failed,
        page('stopped', { state: 'stopped', stopped_by: 'Ada' }, stepsTo('build_packages', 'skipped')),
        page('stopped-long', { state: 'stopped', stopped_by: longPerson }, stepsTo('build_packages', 'skipped')),
        page('stopped-waiting', { state: 'stopped', stopped_by: null }, stepsTo(null)),
        page('try', { state: 'built' }, stepsTo('try_release', 'failed', 800), tried),
        page('migrate', { state: 'built' }, stepsTo('migrate', 'failed', 400), {
            ...tried,
            cause: { summary: 'A migration failed.', detail: 'SQLSTATE[42P07]: Duplicate table: orders' },
        }),
        page('before-live', { state: 'built' }, stepsTo('before_live', 'failed', 400), {
            log: log(['before_live', 'err', '`your own command` failed with exit status 1']),
            cause: { summary: 'Run your command before going live failed', migrated: true },
        }),
        page('older', { state: 'failed', problem: memory }, stepsTo('build_packages', 'failed'), {
            newest: false,
            site: { release_sha: 'e01d77c', release_id: 3 },
        }),
        page(
            'down',
            { state: 'failed', problem: memory, offer: failures.memory[1] },
            stepsTo('build_packages', 'failed'),
            { site: { status: 'down' } },
        ),
        page(
            'long',
            {
                state: 'failed',
                problem: problem(
                    'extension',
                    `The new release needs ext-acme_document_rendering_engine, ext-imagick, and this site does not have them.`,
                    { missing: ['acme_document_rendering_engine', 'imagick'] },
                ),
                offer: {
                    kind: 'extension',
                    id: 'acme_document_rendering_engine',
                    name: 'acme_document_rendering_engine',
                },
            },
            stepsTo('build_packages', 'failed', 899_000),
            {
                site: { name: longSite, server_name: longServer, repeated_releases: [1] },
                deployment: {
                    message:
                        'fix(checkout): keep the customer’s delivery address and discount code when the payment provider sends them back to an expired session (#4107)',
                    actor: longPerson,
                },
            },
        ),
        ...packagesPages(page, tried),
        ...[null, full].map((changes) =>
            page(`after-live${changes ? '-changes' : ''}`, { state: 'built' }, afterLive, {
                changes,
                warnings: ['The command after going live failed. The release went live. The log says why.'],
                deployment: { status: 'succeeded', release_id: 1 },
            }),
        ),
    ];
}

/** What a build says about its packages, and the second way to build again. */
function packagesPages(page, tried) {
    const live = { changes: full, deployment: { status: 'succeeded', release_id: 1 } };
    const all = () => stepsTo('rollback', 'skipped', 0, true, withFrontend)();
    const menu = { press: ['More deployment actions'] };
    const built = { state: 'built', can_build_fresh: true, packages: origins.kept };
    const failed = { state: 'failed', problem: memory, offer: failures.memory[1], can_build_fresh: true };
    return [
        page('packages-kept', built, all, live),
        page('packages-kept-menu', built, all, live, menu),
        page('packages-changed', { ...built, packages: origins.changed }, all, live),
        page('packages-longest', { state: 'built', packages: origins.longest }, all, live),
        page('packages-no-changes', built, all, { ...live, changes: null }),
        page('packages-try', built, stepsTo('try_release', 'failed', 800, true, withFrontend), tried),
        page('packages-failed', { ...failed, packages: origins.changed }, stepsTo('build_frontend', 'failed')),
        page(
            'packages-failed-menu',
            { ...failed, packages: origins.changed },
            stepsTo('build_frontend', 'failed'),
            {},
            menu,
        ),
    ];
}

const installs = 'composer install --no-dev --no-interaction --prefer-dist --optimize-autoloader';
const command = (value = null, suggestion = null) => ({ value, suggestion, custom: value !== suggestion });
const lastBuild = (n, packages, state = 'built', more = {}) => ({
    deployment_id: `last-${n}`,
    sha: `${(0xb7e21d0 + n * 7919).toString(16)}${'0'.repeat(33)}`,
    state,
    at: ago(1500 + n * 90_000),
    total_ms: packages + 3700,
    peak_mib: 340,
    steps: { build_code: 1100, build_packages: packages, build_prepare: 1900, build_pack: 700 },
    ...more,
});
const lastBuilds = [2600, 2400, 9400, 2700, 2500, 14_800, 2600, 7800, 2500, 11_900].map((ms, n) => lastBuild(n, ms));
const withRunning = [lastBuild(0, 0, 'running', { total_ms: null, peak_mib: null }), ...lastBuilds.slice(1)];
const settings = {
    builds_on: 'server',
    refusal: null,
    commands: { install: command(installs, installs), before_live: command(), after_live: command() },
    has_composer_auth: false,
    memory: { limit_mib: 600, suggested_mib: 600, custom: false, peak_mib: 340, free_mib: 1300 },
    frontend: null,
    frontend_refusal: null,
    too_small: null,
    waiting_push: null,
    tries_first: true,
    composer: { version: '2.9.3', installs_first: false },
    last: lastBuilds,
};
const found = (more = {}) => ({
    'branch?branch': { workflow: true, file: 'sokmo.yml', builds_branch: true, build_file: null, ...more },
});
const noFile = found({
    workflow: false,
    file: null,
    builds_branch: null,
    build_file: 'name: Sokmo\non:\n  push:\n',
    server_build: { possible: true, reason: null },
});

/** The page Build in the settings of a site. `id` is one with a page in the example database. */
export function buildSettingsPages(id) {
    const page = (name, build = {}, { site = {}, props = {}, ...more } = {}) => ({
        name: `site-build${name && `-${name}`}`,
        path: `/sites/${id}/settings`,
        answers: noFile,
        ...more,
        props: {
            tab: 'build',
            build: { ...settings, ...build },
            site: {
                runtime: 'php',
                php_version: '8.5',
                name: 'shop',
                domain: 'shop.example.com',
                repository: 'acme/shop',
                branch: 'main',
                server_name: 'fra-app-1',
                builds_on: build.builds_on ?? 'server',
                ...site,
            },
            ...props,
        },
    });
    const custom = {
        commands: {
            install: command(
                'composer dump-autoload --classmap-authoritative && php artisan package:discover',
                installs,
            ),
            before_live: command('php artisan search:index --only=products'),
            after_live: command('php artisan queue:restart && php artisan responsecache:clear'),
        },
        has_composer_auth: true,
        memory: { limit_mib: 1200, suggested_mib: 600, custom: true, peak_mib: 1130, free_mib: 1300 },
    };
    const long = {
        site: {
            name: longSite,
            domain: `${longSite.slice(0, 40)}.customers.example.com`,
            server_name: longServer,
            repository: `acme-logistics-europe/${longSite}`,
            branch: 'release/2026-12-end-of-year-delivery-addresses',
        },
    };
    const github = { builds_on: 'github', last: [] };
    const push = { sha: 'b7e21d0', message: 'Show the delivery date on the order page' };
    return [
        page(''),
        page('loading', {}, { props: { build: null } }),
        page('custom', custom),
        page('first', {
            last: [],
            memory: { ...settings.memory, peak_mib: null },
            composer: { version: null, installs_first: true },
        }),
        page('failed', { last: [lastBuild(0, 6000, 'failed', { total_ms: 6400 }), ...lastBuilds.slice(1)] }),
        page('mixed', {
            last: lastBuilds.map((one, n) =>
                n === 0
                    ? { ...one, state: 'running', total_ms: null }
                    : n === 3
                      ? { ...one, state: 'stopped' }
                      : n === 5
                        ? { ...one, state: 'failed' }
                        : one,
            ),
        }),
        page('small', { tries_first: false, memory: { ...settings.memory, limit_mib: 600, free_mib: 420 } }),
        page('github', github),
        page('github-has-file', github, { answers: found() }),
        page(
            'github-refused',
            {
                ...github,
                refusal: 'fra-app-1 needs sokmo-agent 0.17.0 to build. Update it on the server page.',
            },
            { answers: found() },
        ),
        page('refused', { refusal: 'For now, a server can only build an app at the top of its repository.' }),
        ...settingsPages(page, { settings, custom, long, longServer }),
        page('viewer', custom, { props: { can_manage: false, can_deploy: false } }),
        page('to-github', {}, { press: ['GitHub Actions'] }),
        page(
            'to-server',
            { ...github, composer: { version: null, installs_first: true } },
            { press: ['On this server'], answers: found() },
        ),
        page('sign-in', {}, { press: ['the sign-in for private packages', 'Private packages'] }),
        page('sign-in-change', custom, { press: ['the sign-in for private packages', 'Private packages'] }),
        page('memory', {}, { press: ['Higher: Memory for a build', 'Up to'] }),
        page('long', { ...custom, waiting_push: { ...push, message: longText }, last: withRunning }, long),
        page('next', { waiting_push: push, last: withRunning }),
        page('long-to-github', custom, { ...long, press: ['GitHub Actions'] }),
        page('long-github', github, long),
    ];
}

/** Composer among the updates of a server. */
export function buildServerPages(id) {
    const composer = {
        version: '2.9.3',
        before: '2.9.2',
        newest: '2.9.4',
        sites: ['shop', 'blog', 'api'],
        changing: null,
        error: null,
    };
    const page = (name, more = {}) => ({
        name: `server-composer${name && `-${name}`}`,
        path: `/servers/${id}/updates`,
        props: {
            composer: { ...composer, ...more },
            server: { ssh_user: 'sokmo', public_key: null, unreachable_since: null },
        },
    });
    return [
        page(''),
        page('newest', { version: '2.9.4', before: '2.9.3', sites: ['shop'] }),
        page('only', { before: null, newest: null, sites: [] }),
        page('changing', { changing: 'newest' }),
        page('error', {
            error: `The download of Composer 2.9.4 did not match its checksum, so 2.9.3 stays. ${longText}`,
        }),
        page('many', { sites: Array.from({ length: 16 }, (_, n) => (n ? `site-${n}` : longSite)) }),
    ];
}
