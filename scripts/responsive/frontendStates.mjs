/* An app with a frontend that its own server builds: what buildStates.mjs shows of it on each page. */

const locks = { npm: 'package-lock.json', pnpm: 'pnpm-lock.yaml', yarn: 'yarn.lock', bun: 'bun.lock' };
const strict = { npm: 'npm ci', pnpm: 'pnpm install --frozen-lockfile', yarn: 'yarn install' };
const none = { value: null, custom: false };
const own = (value) => ({ value, custom: true });

const suggested = 'npm run build';
const managers = (locked) =>
    Object.entries(locks).map(([name, writes]) => ({
        name,
        lock: locked === name ? writes : null,
        writes,
        install: (locked === name && strict[name]) || `${name} install`,
        build: name === 'npm' ? suggested : `${name} run build`,
    }));

/** As the panel sends it. `locked` is the package manager whose lock file is there. */
const frontend = ({
    library = 'react',
    node = {},
    manager = {},
    locked = 'npm',
    install = none,
    build = none,
} = {}) => ({
    state: 'found',
    library,
    node: {
        choice: null,
        automatic: '24',
        asked: { text: '24', file: '.nvmrc' },
        lines: [
            { version: '26', until: '2029-04-30' },
            { version: '24', until: '2028-04-30' },
            { version: '22', until: '2027-04-30' },
        ],
        ...node,
    },
    manager: { choice: null, automatic: 'npm', file: 'package-lock.json', ...manager },
    managers: managers(locked),
    install,
    build,
});

/** Nothing is said about Node.js or a package manager. */
const silent = { node: { automatic: '26', asked: null }, manager: { file: null }, locked: null };
const chosen = {
    node: { choice: '22' },
    manager: { choice: 'pnpm' },
    install: own('pnpm install --frozen-lockfile --ignore-scripts'),
    build: own('pnpm run build:shop && pnpm run build:admin -- --mode production'),
};

const memory = { limit_mib: 1024, suggested_mib: 1024, custom: false, peak_mib: 812, free_mib: 2600 };
const tooSmall = (server) =>
    `This app needs 1 GB of memory to build. ${server} has 1 GB in all, and your sites use a part of it. Build with GitHub Actions, or use a server with 2 GB.`;
const oldAgent = (server) =>
    `${server} needs sokmo-agent 0.19.0 to build an app with a frontend. Update it on the server page.`;

const smallForVue = (server) =>
    `Vue and Svelte need a server with 2 GB of memory to build, and ${server} has 1 GB. Let GitHub Actions build it instead. You can still try it here.`;

/** What the agent says about the packages of a build, for each of the two kinds. */
export const origins = {
    kept: ['php', 'frontend'].map((kind) => ({
        kind,
        kept: true,
        text: 'Used the packages kept from an earlier build, because none changed. That saves time.',
    })),
    changed: [
        {
            kind: 'php',
            kept: true,
            text: 'Used the packages kept from an earlier build, because none changed. That saves time.',
        },
        {
            kind: 'frontend',
            kept: false,
            text: 'This build had to install all packages, because the files that list them changed.',
        },
    ],
    longest: ['php', 'frontend'].map((kind) => ({
        kind,
        kept: false,
        text: 'This build had to install all packages, because a setting or the lock file leaves open whether the kept ones still fit.',
    })),
};

/** The steps of a build with a frontend, in place of those without one. */
export const frontendSteps = [
    ['build_node', 'Install JavaScript packages', 21_000],
    ['build_frontend', 'Build the frontend', 9300],
];
const times = { build_node: 21_000, build_frontend: 9300 };

/** The new site: what Sokmo found, and what the server needs for it. `page` and the rest come from buildStates.mjs. */
export function createPages(page, longServer, databases) {
    /** The same server with 1 GB. */
    const small = {
        databases: {
            ...databases,
            memory: {
                ...databases.memory,
                total: 961,
                kept: 320,
                programs: [{ kind: 'postgresql', now: 90, most: 240 }],
            },
        },
        too_small: tooSmall('fra-app-1'),
        too_small_for_heavy: smallForVue('fra-app-1'),
    };
    const source = { server_build: { possible: true, reason: null, frontend: found('react', '26') } };
    return [
        page('frontend', { source }),
        page('frontend-exact', {
            source: { server_build: { ...source.server_build, frontend: found('svelte', '24.11.1', 'pnpm') } },
        }),
        page('frontend-small', { source, from: small }),
        page('frontend-small-vue', {
            source: { server_build: { ...source.server_build, frontend: found('vue', '26') } },
            from: small,
        }),
        page('frontend-old-agent', {
            source,
            from: { name: longServer, frontend_refusal: oldAgent(longServer) },
        }),
    ];
}
const found = (library, node, manager = 'npm') => ({ library, node, manager });

/** The page Build of a site. */
export function settingsPages(page, { settings, custom, long, longServer }) {
    const last = settings.last.map((one) => ({
        ...one,
        total_ms: one.total_ms + 30_300,
        peak_mib: 812,
        steps: { ...one.steps, ...times },
    }));
    const state = (name, more, build = {}, rest) =>
        page(`frontend${name && `-${name}`}`, { memory, last, frontend: frontend(more), ...build }, rest);
    const change = (name) => ({ press: [`Change ${name}`] });
    return [
        state('', {}),
        ...Object.entries(origins).map(([name, packages]) =>
            state(`packages-${name}`, {}, { last: last.map((one) => ({ ...one, packages })) }),
        ),
        state('small-vue', { library: 'vue' }, { too_small_for_heavy: smallForVue('fra-app-1') }),
        state('chosen', chosen),
        state('nothing-said', { ...silent, library: null }),
        state('range', { library: 'vue', node: { automatic: '26', asked: { text: '>=22', file: 'package.json' } } }),
        state('narrow', { node: { automatic: '24.11.0', asked: { text: '~24.11', file: '.nvmrc' } } }),
        state('no-version', { node: { automatic: '26', asked: { text: 'lts/argon', file: '.nvmrc' }, unmet: true } }),
        state('unread-version', { node: { automatic: '26', asked: { text: '', file: '.nvmrc' }, unmet: true } }),
        state(
            'no-version-node',
            { node: { automatic: '26', asked: { text: 'lts/argon', file: '.nvmrc' }, unmet: true } },
            {},
            change('Node.js'),
        ),
        state('no-lock', { ...silent, install: own('npm ci') }),
        state('npm-install', { install: own('npm install') }),
        state('small', {}, { too_small: tooSmall('fra-app-1'), memory: { ...memory, free_mib: 310 } }),
        state('old-agent', {}, { refusal: oldAgent('fra-app-1') }),
        state(
            'viewer',
            { ...chosen, install: own(null), build: own(null) },
            {},
            { props: { can_manage: false, can_deploy: false } },
        ),
        state('node', {}, {}, change('Node.js')),
        state('manager', {}, {}, change('Package manager')),
        state(
            'long',
            {
                ...chosen,
                node: {
                    automatic: '26',
                    asked: { text: '>=22.12.0 <23.0.0 || >=24.0.0 <25.0.0 || >=26.0.0', file: 'package.json' },
                },
            },
            { ...custom, memory, too_small: tooSmall(longServer) },
            long,
        ),
        page('frontend-unread', { memory, frontend: { state: 'unread' } }),
        page(
            'frontend-first-look',
            { builds_on: 'github', last: [], frontend_refusal: oldAgent('fra-app-1') },
            {
                press: ['On this server'],
                answers: {
                    'branch?branch': {
                        workflow: true,
                        file: 'sokmo.yml',
                        builds_branch: true,
                        build_file: null,
                        server_build: { possible: true, reason: null, frontend: found('react', '26') },
                    },
                },
            },
        ),
    ];
}

/** Each way the frontend makes no release. `problem` and `again` come from buildStates.mjs. */
export const frontendFailures = (problem, again) => ({
    'frontend-lock': [
        problem(
            'lock',
            'package-lock.json does not fit package.json. Run npm install on your computer and push package-lock.json.',
            { said: 'frontend_lock_mismatch' },
        ),
        null,
        'build_node',
    ],
    'frontend-node': [
        problem('node', 'This version of Node.js does not exist. Choose another one for this site.', {
            said: 'node_version',
        }),
        null,
        'build_node',
    ],
    'frontend-library': [
        problem(
            'node',
            'This version of Node.js needs a small package that the server does not have. Run "apt install libatomic1" on the server, then deploy again.',
            { said: 'node_library' },
        ),
        null,
        'build_node',
    ],
    'frontend-sign-in': [
        problem(
            'token',
            'A JavaScript package needs a sign-in, which a server cannot give yet. Build with GitHub Actions instead.',
            { said: 'frontend_sign_in' },
        ),
        { kind: 'github' },
        'build_node',
    ],
    'frontend-failed': [
        problem('command', 'The frontend could not be built. The log says why.'),
        again,
        'build_frontend',
    ],
    'frontend-memory': [
        problem('memory', 'This build needed more memory than the 1 GB it may use.'),
        { kind: 'memory', memory_mib: 1536, from_disk_mib: null },
        'build_frontend',
    ],
});
