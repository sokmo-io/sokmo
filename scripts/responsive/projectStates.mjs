// The project page in the states that one database cannot show together: how its servers belong to each other.

const GB = 1e9;
const GIB = 1024 ** 3;
const ago = (minutes) => new Date(Date.now() - minutes * 60_000).toISOString();

const longSite = 'customer-support-and-warehouse-returns-eu';
const longDomain = 'customer-support.europe.acme-logistics.example.com';
const longServer = (end) => `acme-logistics-eu-central-production-${end}`;

/** Runtime, database program and size in GB of each site. */
const known = {
    shop: ['php', 'mysql', 1.2],
    admin: ['php', 'mysql', 0.3],
    bookings: ['php', 'mysql', 0.8],
    api: ['go', 'postgresql', 4.6],
    billing: ['rust', 'postgresql', 2.1],
    search: ['go', 'postgresql', 0.9],
    webhooks: ['go', null],
};
const versions = { mysql: '9.7', postgresql: '18' };

const server = (id, role, memory, storage, more = {}) => ({
    id,
    name: id,
    role,
    status: 'ready',
    provider: 'digitalocean',
    region: 'fra1',
    unreachable_since: null,
    reached_at: ago(1),
    open_alerts: [],
    sites: 0,
    sites_down: 0,
    memory: memory && [memory[0] * GIB, memory[1] * GIB],
    storage: storage && [storage[0] * GB, storage[1] * GB],
    databases: [],
    stopped: [],
    ...more,
});

function kept(names) {
    return ['postgresql', 'mysql']
        .map((kind) => {
            const mine = names.filter((name) => known[name][1] === kind);
            const bytes = mine.reduce((sum, name) => sum + known[name][2], 0) * GB;
            return { kind, version: versions[kind], count: mine.length, bytes };
        })
        .filter(({ count }) => count > 0);
}

const site = (name, on, keeper, more = {}) => {
    const [runtime, kind, size] = known[name];
    return {
        id: `site-${name}`,
        name,
        domain: `${name}.example.com`,
        runtime,
        status: 'up',
        server_id: on,
        database: kind && { server_id: keeper, name, kind, bytes: size * GB, measured_at: ago(25) },
        ...more,
    };
};

const link = (app, keeper, sites, more = {}) => ({
    server_id: app,
    database_server_id: keeper,
    state: 'works',
    network: 'private',
    sites,
    up: sites,
    down: 0,
    ...more,
});

const messages = [
    ['Cache the cart in Redis', 'e19c3f4', 11],
    ["Show times in the visitor's zone", '5d35977', 11],
    ['Return 404 for unknown order IDs', '4c9a1e2', 12],
    ['Round invoice totals per line', 'e54c5de', 14],
    ['Filter orders by status', '2f8e6c1', 14],
    ['Send the receipt in the language of the buyer', '91ab07c', 20],
    ['Keep the filter after a reload', 'c02d9e7', 25],
    ['Show the delivery day in the cart', '77f1b3a', 26],
    ['Index orders by day', '0be4412', 48],
    ['Shorter subject for mails', 'ad93c55', 49],
    ['Add a health check for the queue', '5e0c7f8', 72],
    ['Sort returns by age', 'b7712dc', 73],
    ['Compress product pictures', '3c9d001', 96],
    ['Say why a card was refused', 'f41e6aa', 97],
    ['Round the total of a return', '8d2e90b', 98],
    ['Keep old addresses of a product', '1c7f3e4', 120],
    ['Read prices from the new table', '6ab0d15', 121],
    ['Ask for the postcode first', '92e4c7a', 144],
    ['Close a basket after a day', '0f5b8d3', 145],
    ['Name the shop in every mail', 'd3a61c9', 168],
];

/** Everything the page asks for. `sites` are the rows; `total` counts them when they have none. */
function page({ servers, links = [], sites, total = sites?.length ?? 0, down = 0, deploys = 20, ...more }) {
    const names = sites?.map(({ name }) => name) ?? ['shop', 'api', 'billing', 'admin'];
    return {
        counts: { sites_up: total - down, sites_down: down, sites_deploying: 0, sites_waiting: 0 },
        servers,
        links,
        sites,
        deployments: messages.slice(0, deploys).map(([message, sha, hours], index) => ({
            id: `deploy-${index}`,
            site: names[index % names.length] ?? 'shop',
            sha,
            message,
            status: 'succeeded',
            created_at: ago(hours * 60),
        })),
        status_page:
            total > 0
                ? { id: 'page', name: 'Acme store status', published: true, address: 'status.example.com' }
                : null,
        backups: { sites: total, fresh: total, unplanned: 0, next_run_at: ago(-14 * 60), stored_bytes: null },
        site_problems: [],
        site_problems_total: 0,
        ...more,
    };
}

function pair(more = {}) {
    const names = ['shop', 'admin', 'bookings', 'api'];
    return page({
        servers: [
            server('app-1', 'app', [2.1, 3.8], [21, 77], { sites: 4 }),
            server('db-1', 'database', [4.9, 7.8], [38, 154], { databases: kept(names) }),
        ],
        links: [link('app-1', 'db-1', 4)],
        sites: names.map((name) => site(name, 'app-1', 'db-1')),
        ...more,
    });
}

function down() {
    const state = pair({ down: 4 });
    Object.assign(state.servers[0], { sites_down: 4 });
    Object.assign(state.servers[1], { unreachable_since: ago(2), reached_at: ago(4), memory: [7.6 * GIB, 7.8 * GIB] });
    Object.assign(state.links[0], { state: 'broken', up: 0, down: 4 });
    for (const site of state.sites) site.status = 'down';
    return state;
}

/** The server answers, its MySQL does not. */
function databaseDown() {
    const state = pair({ down: 1 });
    Object.assign(state.servers[0], { sites_down: 1 });
    Object.assign(state.servers[1], { stopped: ['mysql'], stopped_for: [3, 1] });
    Object.assign(state.links[0], { state: 'broken', up: 3, down: 1 });
    state.sites[1].status = 'down';
    return state;
}

function severalDatabaseDown() {
    const state = several();
    Object.assign(state.servers.at(-1), { stopped: ['mysql', 'postgresql'], stopped_for: [6, 0] });
    for (const one of state.links) one.state = 'broken';
    return state;
}

function singleDatabaseDown() {
    const state = single();
    Object.assign(state.servers[0], { stopped: ['mysql'], stopped_for: [2, 0] });
    return state;
}

function several() {
    const apps = [
        ['app-1', [1.4, 1.9], [18, 48], ['shop', 'admin', 'bookings'], 'private'],
        ['app-2', [2.6, 3.8], [24, 77], ['api', 'search'], 'private'],
        ['app-3', [0.9, 1.9], [11, 48], ['billing'], 'public'],
    ];
    const names = apps.flatMap(([, , , names]) => names);
    return page({
        servers: [
            ...apps.map(([name, memory, storage, own]) => server(name, 'app', memory, storage, { sites: own.length })),
            server('db-1', 'database', [5.8, 7.8], [62, 154], { databases: kept(names) }),
        ],
        links: apps.map(([name, , , own, network]) => link(name, 'db-1', own.length, { network })),
        sites: apps.flatMap(([name, , , own]) => own.map((one) => site(one, name, 'db-1'))),
    });
}

function single(more = {}) {
    const names = ['shop', 'admin', 'api'];
    return page({
        servers: [server('web-1', 'app_database', [2.4, 3.8], [29, 77], { sites: 3, databases: kept(names) })],
        sites: names.map((name) => site(name, 'web-1', 'web-1')),
        ...more,
    });
}

function fleet() {
    const groups = [
        [
            'db-1',
            [11.2, 15.6],
            [214, 310],
            [
                ['mysql', 38, 96],
                ['postgresql', 13, 41],
            ],
            [
                ['shop', 22],
                ['api', 17],
                ['search', 9],
            ],
        ],
        [
            'db-2',
            [9.4, 15.6],
            [162, 310],
            [
                ['mysql', 29, 71],
                ['postgresql', 12, 33],
            ],
            [
                ['bookings', 19],
                ['billing', 14],
                ['admin', 6],
            ],
        ],
    ];
    const apps = [
        [14, [2.9, 3.8], [52, 77]],
        [12, [2.7, 3.8], [44, 77]],
        [9, [2.2, 3.8], [39, 77]],
        [8, [1.9, 3.8], [31, 77]],
        [6, [1.2, 1.9], [20, 48]],
        [4, [1, 1.9], [14, 48]],
        [11, [5.2, 7.8], [88, 154]],
        [10, [2.8, 3.8], [40, 77]],
        [8, [2.4, 3.8], [37, 77]],
        [7, [1.8, 3.8], [29, 77]],
        [5, [1.1, 1.9], [17, 48]],
        [3, [0.8, 1.9], [12, 48]],
    ];
    const keeper = (index) => (index < 6 ? 'db-1' : 'db-2');
    return page({
        servers: [
            ...apps.map(([sites, memory, storage], i) => server(`app-${i + 1}`, 'app', memory, storage, { sites })),
            ...groups.map(([name, memory, storage, programs, largest]) =>
                server(name, 'database', memory, storage, {
                    databases: programs.map(([kind, count, size]) => ({
                        kind,
                        version: versions[kind],
                        count,
                        bytes: size * GB,
                    })),
                    largest: largest.map(([name, size]) => ({ name, bytes: size * GB })),
                }),
            ),
        ],
        links: apps.map(([sites], index) => link(`app-${index + 1}`, keeper(index), sites)),
        sites: null,
        total: 97,
    });
}

/** The same with the longest names. */
function long(state) {
    const names = Object.fromEntries(
        state.servers.map(({ id, role }) => [id, longServer(role === 'database' ? `db${id.slice(3)}` : id)]),
    );
    for (const server of state.servers) {
        server.name = names[server.id];
        for (const one of server.largest ?? []) if (one.name === 'shop') one.name = longSite;
    }
    for (const site of state.sites ?? []) {
        if (site.name !== 'shop') continue;
        Object.assign(site, { name: longSite, domain: longDomain, database: { ...site.database, name: longSite } });
    }
    for (const deploy of state.deployments) if (deploy.site === 'shop') deploy.site = longSite;
    return state;
}

/** What is still missing, and what does not fit the picture. */
function unfinished() {
    const state = pair({ total: 1, deploys: 1 });
    Object.assign(state.servers[0], { sites: 1, memory: null, storage: null });
    Object.assign(state.servers[1], { databases: [{ kind: 'postgresql', version: '18', count: 1, bytes: null }] });
    state.sites = [site('api', 'app-1', 'db-1', { status: 'waiting' })];
    state.sites[0].database.bytes = null;
    state.links = [link('app-1', 'db-1', 1, { state: 'waiting', network: null, up: 0 })];
    state.counts = { sites_up: 0, sites_down: 0, sites_deploying: 0, sites_waiting: 1 };
    return state;
}

function mixed() {
    const state = pair({ total: 7 });
    state.servers.push(
        server('db-2', 'database', [1.1, 3.8], [12, 77], { databases: kept(['search']), project: 'Data platform' }),
        server('web-1', 'app_database', [3.6, 3.8], [70, 77], {
            sites: 2,
            open_alerts: ['Memory', 'Disk'],
            databases: kept(['billing']),
        }),
    );
    state.servers[0].sites = 5;
    state.links.push(link('app-1', 'db-2', 1));
    state.sites.push(site('search', 'app-1', 'db-2'), site('billing', 'web-1', 'web-1'), site('webhooks', 'web-1'));
    return state;
}

function empty() {
    const none = { deploys: 0, total: 0, sites: [] };
    return page({
        ...none,
        servers: [
            server('app-1', 'app', [0.4, 3.8], [4, 77]),
            server('db-1', 'database', [0.6, 3.8], [5, 77], {
                databases: [{ kind: 'postgresql', version: '18', count: 0, bytes: null }],
            }),
        ],
        links: [link('app-1', 'db-1', 0, { state: 'waiting', network: null })],
    });
}

/** Two servers that nobody has connected. Sites on the app server have no database there. */
function apart() {
    const names = ['webhooks', 'shop'];
    const state = pair({ total: 2, deploys: 4 });
    state.servers[0].sites = 2;
    state.servers[1].databases = [{ kind: 'mysql', version: '8.4', count: 0, bytes: null }];
    state.sites = names.map((name) => site(name, 'app-1', null, { database: null }));
    state.links = [link('app-1', 'db-1', 0, { state: 'waiting', network: null, can_connect: true })];
    return state;
}

/** Connected, and no site uses it yet: `encrypted` can be tested again. */
function joined(more = {}) {
    const state = apart();
    state.links = [link('app-1', 'db-1', 0, { state: 'ready', ...more })];
    return state;
}

/** Several pairs: one can be tested again, and one database server has two app servers of which one waits. */
function pairs() {
    const program = { databases: [{ kind: 'postgresql', version: '18', count: 0, bytes: null }] };
    const state = pair({ total: 2, deploys: 4 });
    state.servers = [
        ...['app-1', 'app-2', 'app-3', 'app-4'].map((name) => server(name, 'app', [0.4, 1.9], [4, 48])),
        ...['db-1', 'db-2', 'db-3'].map((name) => server(name, 'database', [0.6, 1.9], [5, 48], program)),
    ];
    state.sites = null;
    const ready = { state: 'ready', network: 'public', test_again: 'pair' };
    state.links = [
        link('app-1', 'db-1', 0, ready),
        link('app-2', 'db-2', 0, ready),
        link('app-3', 'db-2', 0, { state: 'waiting', network: null, can_connect: true }),
        link('app-4', 'db-3', 0, { state: 'ready' }),
    ];
    return state;
}

const states = {
    pair,
    pairs,
    'pairs-long': () => long(pairs()),
    apart,
    'apart-long': () => long(apart()),
    joined,
    'joined-encrypted': () => joined({ network: 'public', test_again: 'pair' }),
    'pair-long': () => long(pair()),
    down,
    'down-long': () => long(down()),
    'database-down': databaseDown,
    'database-down-long': () => long(databaseDown()),
    'database-down-several': severalDatabaseDown,
    'database-down-single': singleDatabaseDown,
    several,
    'several-long': () => long(several()),
    single,
    'single-long': () => long(single()),
    fleet,
    'fleet-long': () => long(fleet()),
    unfinished,
    mixed,
    empty,
    'no-servers': () => page({ servers: [], sites: [], deploys: 0 }),
};

/** One entry of `pages.mjs` for each state. */
export const projectStates = (path) =>
    Object.entries(states).map(([name, state]) => ({
        name: `project-${name}`,
        path,
        props: { project: { name: 'Acme store' }, ...state() },
    }));
