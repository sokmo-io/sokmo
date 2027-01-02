import { renderToStaticMarkup as render } from 'react-dom/server';
import { beforeEach, expect, it, vi } from 'vite-plus/test';
import { SshAccessCard } from './SshAccessCard';
import Create from '@/pages/Sites/Create';
import Show from '@/pages/Sites/Show';
import { DatabasePanel } from '@/pages/Sites/Database';
import { DnsAnswer, RepositoryRows, temporaryAddress, RecordsToAdd, type Answer } from './SiteSource';
import { siteDetail } from '@/lib/siteTesting';
import type { Detection } from '@/lib/findings';
import type { ServerOption } from '@/types/models';

/** The text without the colours of a command. */
const words = (html: string) => html.replace(/<[^>]+>/g, '');

const state = vi.hoisted(() => ({
    url: '/sites/create',
    selected: false,
    repository: 'acme/shop',
    name: null as string | null,
    server: null as string | null,
    detection: {} as Detection | undefined,
    branches: {} as { data?: { branches: string[] }; error?: number },
}));

const said = (value: string, file: string) => ({ value, certainty: 'found' as const, file });
const missing = { value: null, certainty: 'not_found' as const, file: null };
const goApp: Detection = {
    runtime: 'go',
    binary: 'api',
    go_command: 'api',
    workflow: false,
    build_files: [{ runtime: 'go', text: "env:\n    BINARY_NAME: 'api'\n    NPM_BUILD_SCRIPT: build\n" }],
    program: { value: 'api', certainty: 'guessed', file: 'cmd' },
    project: {
        kind: { value: 'laravel_go', certainty: 'found', file: 'go.mod' },
        lacking: [],
        looks_like: null,
        laravel: said('0.5.0', 'go.mod'),
        language: said('1.27.1', 'go.mod'),
        php: null,
        frontend: missing,
        package_manager: { value: 'pnpm', certainty: 'found', file: 'pnpm-lock.yaml' },
        node: missing,
        database: { value: 'mysql', certainty: 'guessed', file: '.env.example' },
        running: [],
        environment: null,
        unread: [],
    },
};
const phpApp: Detection = {
    runtime: 'php',
    binary: null,
    go_command: null,
    workflow: false,
    build_files: [{ runtime: 'php', text: "env:\n    PHP_VERSION: '8.5'\n" }],
    project: {
        ...goApp.project!,
        kind: { value: 'laravel_php', certainty: 'found', file: 'composer.json' },
        laravel: said('13.4.1', 'composer.lock'),
        language: missing,
        php: {
            asked: said('^8.3', 'composer.json'),
            choices: [
                { version: '8.6', state: 'new', all_until: '2028-12-31', until: '2030-12-31', allowed: false },
                { version: '8.5', state: 'suggested', all_until: '2027-12-31', until: '2029-12-31', allowed: true },
                { version: '8.4', state: 'supported', all_until: '2026-12-31', until: '2028-12-31', allowed: true },
                { version: '8.3', state: 'ended', all_until: '2025-12-31', until: '2027-12-31', allowed: true },
            ],
            suggested: '8.5',
            reason: 'newest',
            package: null,
            addable_extensions: [],
            missing_extensions: [],
        },
    },
};

vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    usePoll: () => ({ start: vi.fn(), stop: vi.fn() }),
    usePage: () => ({ url: state.url, props: {} }),
    useForm: (data: object) => ({
        data: state.selected
            ? {
                  ...data,
                  repository: state.repository,
                  branch: 'trunk',
                  name: state.name,
                  ...(state.server && { server_id: state.server }),
              }
            : data,
        errors: {},
    }),
}));
vi.mock('./SiteSource', async (importOriginal) => ({
    ...(await importOriginal<typeof import('./SiteSource')>()),
    useLookup: (path: string | null) =>
        path?.startsWith('branches') ? state.branches : { data: path ? state.detection : undefined },
}));
const naming = {
    site_names: [],
    reserved_slugs: ['panel', 'sokmo', 'sokmo-panel', 'panel-new'],
    reserved_names: ['root'],
    php: {
        suggested: '8.5',
        choices: [
            { version: '8.6', state: 'new' as const, all_until: '2028-12-31', until: '2030-12-31' },
            { version: '8.5', state: 'suggested' as const, all_until: '2027-12-31', until: '2029-12-31' },
            { version: '8.4', state: 'supported' as const, all_until: '2026-12-31', until: '2028-12-31' },
            { version: '8.3', state: 'security_only' as const, all_until: '2025-12-31', until: '2027-12-31' },
        ],
    },
};
const server = { id: 'one', name: 'web', ip_address: '203.0.113.8', status: 'ready' as const };
const second = { ...server, id: 'two', name: 'web-2' };
beforeEach(() => {
    state.url = '/sites/create';
    state.selected = false;
    state.name = null;
    state.server = null;
    state.repository = 'acme/shop';
    state.detection = goApp;
    state.branches = { data: { branches: ['main', 'trunk'] } };
});
it('explains why database servers are missing from the picker', () => {
    state.url += '?server=db';
    const html = render(<Create {...naming} servers={[]} github_connected has_database_servers />);
    expect(html).toContain('Database only servers can’t host sites');
    expect(html).toContain('Add an app server');
    expect(html).not.toContain('Search repositories');
    state.selected = true;
    const mixed = render(<Create {...naming} servers={[server]} github_connected has_database_servers />);
    expect(mixed).not.toMatch(/role="combobox"[^>]*title="web"/);
    expect(mixed).toContain('Servers that only run databases can’t host sites');
    expect(mixed).not.toContain('value="db"');
});

it('keeps the server and domain through Connect GitHub', () => {
    state.url += '?server=two&domain=shop.test';
    const html = render(<Create {...naming} servers={[server, second]} github_connected={false} />);
    expect(html).toContain('Connect GitHub');
    expect(html).toContain('/github?new_site=true&amp;server=two&amp;domain=shop.test');
    expect(html).not.toContain('Create site');
});
it('starts with a searchable picker and labels private repositories and push times', () => {
    const html = render(<Create {...naming} servers={[server]} github_connected />);
    expect(html).toContain('Search repositories');
    expect(html).not.toContain('Binary name');
    const rows = render(
        <RepositoryRows
            choose={vi.fn()}
            repositories={[
                { full_name: 'acme/shop', private: true, pushed_at: '2026-10-10T10:00:00Z', default_branch: 'trunk' },
            ]}
        />,
    );
    expect(rows).toContain('acme/shop');
    expect(rows).toContain('Private');
    expect(rows).toContain('Pushed');
});
it('selects the repo default and only ready server, hiding detected fields and advanced defaults', () => {
    state.selected = true;
    const html = render(<Create {...naming} github_connected servers={[server, { ...second, status: 'failed' }]} />);
    expect(html).toMatch(
        /Site details.*?>Server<\/label>.*?>Web address<\/label>.*?Use a temporary address.*?name="name"[^>]*value="shop"/s,
    );
    expect(html).toMatch(/role="combobox"[^>]*title="trunk"/);
    expect(html).toMatch(/role="combobox"[^>]*title="web"/);
    expect(html).toContain('>Change<');
    expect(html).not.toContain('Binary name');
    expect(html).toContain('Use a temporary address');
    expect(html).toMatch(/<details[^>]*>.*?Advanced.*?>Port<.*?placeholder="auto".*?Health path.*?value="\/up"/s);
    expect(html).toContain('Add the build file');
    expect(html).toContain(
        'https://github.com/acme/shop/new/trunk?filename=.github%2Fworkflows%2Fsokmo.yml&amp;value=',
    );
    expect(html).toMatch(
        /What we found.*?acme\/shop.*?Laravel for Go 0\.5<.*?pnpm.*?MySQL.*?guess.*?>See details<.*?Site details/s,
    );
    expect(html).toMatch(/DB_CONNECTION=<strong[^>]*>mysql/);
    expect(html).toMatch(/checked="" value="mysql"/);
    // Files and healthy answers wait in the details, and Sokmo's workflow names this program itself.
    for (const quiet of ['go.mod', 'Go 1.27.1', 'No build workflow yet', 'probably called']) {
        expect(html.split('<aside')[0]).not.toContain(quiet);
    }
    expect(html).toMatch(/Written for.*?Go<.*?pnpm</s);
    expect(html).toMatch(/sticky.*?>Cancel<.*?>Create site</s);
});
it('previews the slug and skips workspace names and retained server folders', () => {
    state.selected = true;
    state.repository = 'acme/Sokmo_Hello';
    const view = () =>
        render(
            <Create
                {...naming}
                site_names={['sokmo-hello']}
                github_connected
                servers={[{ ...server, taken_slugs: ['sokmo-hello-2'] }]}
            />,
        );
    expect(view()).toContain('value="sokmo-hello-3"');
    state.name = 'My__Web App!';
    expect(view()).toMatch(/Site name .*?>my-web-app<.*?folder .*?>my-web-app\/<.*?units .*?>my-web-app-\*</s);
    state.name = 'Sokmo Hello';
    expect(view()).toContain('already taken in this workspace. Try sokmo-hello-3.');
    state.name = 'sokmo-hello-2';
    expect(view()).toContain('on this server still uses this folder');
    state.name = 'Panel';
    expect(view()).toContain('reserved. Try panel-2.');
    state.name = '123app';
    expect(view()).toContain('Start the site name with a letter.');
    state.name = 'a'.repeat(41);
    expect(view()).toContain('Use 2–40 characters');
});

it('offers editable fallbacks, respects a server link and avoids guessing between servers', () => {
    state.selected = true;
    state.detection = { runtime: null, binary: null, go_command: null, workflow: true };
    const view = () => render(<Create {...naming} github_connected servers={[server, second]} />);
    expect(view()).toContain('Pick a ready server');
    state.url += '?server=two';
    const html = view();
    // It is known already: named, and not asked again.
    expect(html).toContain('aria-label="web-2. Choose another server"');
    expect(html).not.toMatch(/role="combobox"[^>]*title="web/);
    expect(html).toMatch(/href="\/servers\/two"[^>]*>(<[^>]*>)*Cancel</);
    expect(html).toContain('Binary name');
    expect(html).toContain('value="shop"');
    expect(html).not.toContain('Add the build file');
});
it('knows the database server that a new database is for, and offers only servers that reach it', () => {
    state.selected = true;
    state.detection = { runtime: 'rust', binary: 'shop', go_command: null, workflow: true };
    const app = { ...server, role: 'app' as const, project_id: 'p' };
    const hosts = [
        { id: 'first', name: 'db-first', project_id: 'p' },
        { id: 'db', name: 'db-main', project_id: 'p' },
    ];
    const view = (servers: ServerOption[]) =>
        render(<Create {...naming} github_connected servers={servers} database_servers={hosts} />);
    state.url += '?database_server=db';
    const html = view([app, { ...second, role: 'app', project_id: 'other' }]);
    expect(html).toMatch(/Database server.*db-main/s);
    expect(html).not.toContain('db-first');
    expect(html).not.toContain('web-2');
    expect(html).toMatch(/href="\/servers\/db"[^>]*>(<[^>]*>)*Cancel</);
    // One that is not in the list is not believed.
    state.url = '/sites/create?database_server=gone&server=gone';
    const plain = view([app]);
    expect(plain).toMatch(/Database server.*db-first/s);
    expect(plain).toMatch(/href="\/sites"[^>]*>(<[^>]*>)*Cancel</);
});
it('creates a Laravel PHP site with the suggested version, and asks no port or binary name', () => {
    state.selected = true;
    state.detection = { ...phpApp, workflow: false };
    const ready = { ...server, php_versions: ['8.5'] };
    const view = (one: ServerOption = ready) => render(<Create {...naming} github_connected servers={[one]} />);
    const html = view();
    for (const shown of ['Laravel 13.4<', 'Create site', 'PHP version', 'Add the build file'])
        expect(html).toContain(shown);
    for (const absent of ['Binary name', '>Port<', 'Port, health path', 'can’t run', 'The setup installs PHP'])
        expect(html).not.toContain(absent);
    // One it does not accept, the suggested one, a plain one, and one that PHP stopped.
    const inputs = [...html.matchAll(/<input[^>]*name="php_version"[^>]*>/g)].map(([input]) => input);
    expect(inputs.map((input) => input.includes('disabled'))).toEqual([true, false, false, true]);
    expect(inputs[1]).toContain('checked');
    expect(html).toMatch(/8\.6.*Your app does not accept it.*8\.5.*Suggested.*8\.3.*Gets no fixes any more/s);
    expect(view({ ...server, php_versions: [] })).toContain('The setup installs PHP 8.5 on web first');
    const old = 'The agent on web is too old for Laravel PHP sites.';
    expect(view({ ...server, php_problem: old })).toContain(old);
    expect(view({ ...server, php_full: 'its memory holds about 6' })).toContain('its memory holds about 6');
});
it('offers every version when the repository could not be read', () => {
    state.selected = true;
    state.detection = { runtime: 'php', binary: null, go_command: null, workflow: null, project: null };
    const html = render(<Create {...naming} github_connected servers={[server]} />);
    expect(html).toContain('Couldn’t read the repository');
    expect(html).toContain('name="php_version"');
    expect(html).not.toContain('Binary name');
});
it('says when the build and the site use another version of PHP', () => {
    state.selected = true;
    state.detection = { ...phpApp, workflow: true, workflow_file: 'deploy.yml', workflow_php: '8.4' };
    expect(render(<Create {...naming} github_connected servers={[server]} />)).toContain('Your build uses PHP 8.4');
    state.detection = { ...state.detection, workflow_php: '8.5' };
    expect(render(<Create {...naming} github_connected servers={[server]} />)).not.toContain('Your build uses PHP');
});
it('stops at an app it cannot run, before a server is asked for', () => {
    state.selected = true;
    state.detection = {
        runtime: null,
        binary: null,
        go_command: null,
        workflow: false,
        project: {
            ...goApp.project!,
            kind: missing,
            lacking: [{ file: 'composer.json', needs: 'laravel/framework' }],
        },
    };
    const view = () => render(<Create {...naming} github_connected servers={[server]} />);
    expect(view()).toContain('This does not look like a Laravel app');
    expect(view()).toContain('The composer.json here has no laravel/framework in it.');
    for (const absent of ['Binary name', 'Create site', 'Web address', 'Add the build file'])
        expect(view()).not.toContain(absent);
    // A Cargo.toml without Laravel is no reason to choose Rust.
    state.detection = { ...state.detection, runtime: 'rust' };
    expect(view()).toContain('This does not look like a Laravel app');
    // A file that did not arrive says nothing about the app, so a person can go on.
    state.detection = { ...state.detection, project: { ...state.detection.project!, unread: ['go.mod'] } };
    expect(view()).toContain('Sokmo could not tell what this app is');
    expect(view()).toContain('No laravel/framework in it');
    expect(view()).not.toMatch(/checked="" value="rust"/);
    state.detection = { ...state.detection, runtime: null, project: null };
    expect(view()).toContain('Couldn’t read the repository');
    expect(view()).toMatch(/Binary name.*?Create site/s);
});
const records = [
    { record_type: 'A' as const, value: server.ip_address, optional: false, found: true },
    { record_type: 'AAAA' as const, value: '2001:db8::8', optional: true, found: false },
];

it('shows the observed records, the exact record to copy and the temporary hostname', () => {
    expect(temporaryAddress('shop', server.ip_address)).toBe('shop.203-0-113-8.sslip.io');
    expect(temporaryAddress('shop', '2001:db8::1')).toBe('shop.2001-db8--1.sslip.io');
    const a = { record_type: 'A' as const, value: server.ip_address, optional: false, found: false };
    const answer = { name: 'app.test', addresses: [], records: [a], wrong: [], advice: null };
    const view = (changes: Partial<Answer>) =>
        render(<DnsAnswer answer={{ ...answer, status: 'missing', ...changes }} />);
    expect(view({})).toMatch(/No record yet.*?>A<.*?app.test.*?203.0.113.8.*?Copy/s);
    expect(view({})).not.toContain('Optional');
    expect(view({ status: 'elsewhere', advice: 'The A record points to 192.0.2.1.' })).toContain('points to 192.0.2.1');
    const advice = 'It goes through Cloudflare, which hides the server behind it.';
    const proxied = words(view({ status: 'proxied', advice, records }));
    expect(proxied.split(advice)).toHaveLength(2);
    expect(proxied).toContain(server.ip_address);
    expect(proxied).not.toMatch(/connect directly|AAAA/);
    expect(view({ status: 'matches', addresses: [server.ip_address] })).toMatch(
        /Points to 203.0.113.8.*?>A<.*?app.test.*?Copy/s,
    );
});

it('shows the IPv6 record second, as optional, and says which record is there', () => {
    const html = render(<RecordsToAdd name="shop.example.com" records={records} />);
    expect(html).toMatch(/>A<.*?203.0.113.8.*?there already.*?>AAAA<.*?2001:db8::8.*?Optional.*?IPv6/s);
    for (const type of ['A', 'AAAA']) {
        for (const field of ['name', 'value']) {
            expect(html).toContain(`aria-label="Copy the ${field} of the ${type} record for shop.example.com"`);
        }
    }
});

it.each([
    ['shop.example.com', '.example.com', 'shop'],
    ['shop.eu.example.co.uk', '.example.co.uk', 'shop.eu'],
    ['example.com', 'example.com', '@'],
])('gives the short name once for %s when the provider adds the domain', (name, added, short) => {
    const text = words(render(<RecordsToAdd name={name} records={records} />));
    expect(text.split(`If your DNS provider adds ${added} by itself, enter ${short} for Name.`)).toHaveLength(2);
});

it('fills in a free Linux user on the selected server', () => {
    state.selected = true;
    state.url += '?server=two&domain=sales.example.com';
    const html = render(
        <Create {...naming} github_connected servers={[server, { ...second, taken_names: ['shop'] }]} />,
    );
    // From the name of the site, not from its domain.
    expect(html).toMatch(/Linux user<\/label>.*?<input[^>]*name="user_name"[^>]*value="shop2"/);
    expect(html).toMatch(/Database user<\/label><input[^>]*name="database_user"[^>]*value="shop_2"/);
    expect(html).toContain('Use an existing user');
});

it('shows the shared SSH login and the site that owns an inherited grant', () => {
    const html = render(
        <SshAccessCard
            siteId="second"
            canManage
            access={{
                shared_sites: ['shop.test'],
                user: 'store',
                host: server.ip_address,
                port: 22,
                agent: true,
                keys: [
                    {
                        id: 'one',
                        name: 'Laptop',
                        owner: 'Ana',
                        fingerprint: 'SHA256:test',
                        direct: false,
                        via: ['shop.test'],
                    },
                ],
                available: [],
            }}
        />,
    );
    expect(words(html)).toContain('ssh store@203.0.113.8');
    expect(html).toContain('This key also gives access to shop.test.');
    expect(html).toContain('Granted on shop.test');
    expect(html).not.toContain('>Remove<');
});

it('has the name and state of a site once, and its address beside the menu', () => {
    state.url = '/sites/shop/settings';
    const html = render(
        <Show
            tab="settings"
            answers_day={{
                from: '2026-12-21T12:00:00Z',
                at: '2026-12-22T11:30:00Z',
                every: 3600,
                since: null,
                steps: [],
                deploys: [],
            }}
            site={siteDetail({
                id: 'shop',
                name: 'storefront',
                slug: 'legacy',
                base_dir: '/home/app/legacy',
                domain: 'shop.example.com',
                runtime: 'rust',
                server_name: 'web-1',
                status: 'up',
            })}
            deployments={[]}
            daemons={[]}
            pulse={[]}
            releases_kept={0}
            rollback_target={null}
            can_manage
            can_deploy={false}
            uptime_days={[]}
            latest_steps={[]}
        />,
    );
    expect(html).toMatch(/A new name keeps the folder.*?\/home\/app\/legacy</s);
    // Everything in it stood on the page already.
    expect(html).not.toContain('Current configuration');
    // Tablets have no menu that names the server.
    expect(html).toMatch(/<div class="grid[^"]*lg:hidden"><dt[^>]*>Server<\/dt>.*?web-1/s);
    expect(html).toMatch(/Site settings.*?>Name<\/label><input[^>]*value="storefront"/s);
    // The menu beside the page has the name and the state; smaller screens have them here.
    expect(html).toMatch(
        /<h1[^>]*><span class="lg:hidden">storefront<\/span><span class="max-lg:hidden">Settings<\/span><\/h1>/,
    );
    expect(html).toContain('title="Open shop.example.com in a new tab"');
});

it('keeps the other places for a database in one row on a server that has room for both', () => {
    state.selected = true;
    const html = render(<Create {...naming} servers={[server]} github_connected />);
    expect(html).toContain('A database somewhere else, or none');
    expect(html).not.toContain('Database server');
    expect(html).not.toContain('name="database_place"');
});

it('defaults to a database host on app servers and previews the network', () => {
    state.selected = true;
    const app = { ...server, role: 'app' as const, private_ip_address: '10.2.1.3' };
    const view = (address?: string) =>
        render(
            <Create
                {...naming}
                servers={[app]}
                database_servers={address ? [{ id: 'db', name: 'db-1', private_ip_address: address }] : []}
                github_connected
            />,
        );
    const html = view('10.2.4.5');
    expect(html).toMatch(/Database server.*db-1/s);
    expect(html).toContain('Memory of db-1');
    expect(html).toContain('Laravel for Go needs a private network to MySQL. Setup tests it.');
    // The addresses that Sokmo knows say nothing: setup tests every one that the servers have.
    state.detection = phpApp;
    for (const address of ['10.2.4.5', '10.3.1.1']) {
        expect(view(address)).toContain('Private network if reachable. Otherwise over the internet, encrypted.');
    }
    expect(view()).toContain('This project has no database server that is ready.');
    expect(view()).toContain('A database somewhere else, or none');
});

it('shows the remote tunnel only for a developer with a site grant', () => {
    const host = { restart_required: false, id: 'db', name: 'db-1', network: 'private' as const, database: 'shop_2' };
    const access = {
        agent: true,
        can_connect: true,
        host: '203.0.113.8',
        port: 2200,
        user: 'shop',
        keys: [],
        available: [],
        shared_sites: ['other.test'],
    };
    const site = siteDetail({ name: 'store' });
    const hint = render(<DatabasePanel site={site} host={host} access={access} />);
    expect(hint).toContain('href="/servers/db"');
    expect(hint).toContain('db-1');
    expect(hint).toContain('SSH access in Settings');
    expect(words(hint)).not.toContain('ssh -N');
    expect(words(hint)).not.toContain('postgres://');
    for (const network of ['private', 'public'] as const) {
        const address = network === 'private' ? '10.2.4.5' : '203.0.113.9';
        const tunnel = `ssh -N -L 5433:${address}:5432 -p 2200 shop@203.0.113.8`;
        const html = render(
            <DatabasePanel site={site} host={{ ...host, network }} access={{ ...access, database_tunnel: tunnel }} />,
        );
        expect(words(html)).toContain(tunnel);
        expect(words(html)).toContain('postgres://shop_2@127.0.0.1:5433/shop_2');
        expect(html).toContain('through the app server to the database server');
        expect(html).toContain(
            network === 'private' ? 'over the private network' : 'over an encrypted internet connection',
        );
        expect(html).toContain('The password is in the site’s environment.');
    }
});

it('stands on the database server that belongs to the app server', () => {
    state.selected = true;
    state.url = '/sites/create?server=one';
    const html = render(
        <Create
            {...naming}
            github_connected
            servers={[{ ...server, role: 'app', project_id: 'p', database_server_id: 'db-2' }]}
            database_servers={['db-1', 'db-2'].map((id) => ({ id, name: id, project_id: 'p' }))}
        />,
    );
    expect(html).toContain('db-2');
    expect(html).toContain(`goes with ${server.name}`);
    expect(html).not.toContain('db-1');
});

it('only offers database hosts in the selected app server’s project', () => {
    state.selected = true;
    for (const id of ['one', 'two']) {
        state.url = '/sites/create?server=' + id;
        const html = render(
            <Create
                {...naming}
                github_connected
                servers={[server, second].map((app) => ({ ...app, role: 'app', project_id: app.id }))}
                database_servers={['one', 'two'].map((project_id) => ({
                    id: project_id + '-db',
                    name: project_id + '-database',
                    project_id,
                }))}
            />,
        );
        expect(html).toContain(id + '-database');
        expect(html).not.toContain(id === 'one' ? 'two-database' : 'one-database');
    }
});

it('leaves the server unselected when a link names the closed panel and one other server is ready', () => {
    state.url += '?server=one';
    const page = { ...naming, servers: [second], closed_panel_server: 'one' };
    expect(render(<Create {...page} github_connected={false} />)).toContain('/github?new_site=true"');
    state.selected = true;
    const html = render(<Create {...page} github_connected />);
    expect(html).toContain('New sites are turned off on the server you chose');
    expect(html).toContain('Pick a ready server');
});

it('asks again when the chosen server is gone and one other is left', () => {
    state.selected = true;
    state.server = 'gone';
    const html = render(<Create {...naming} servers={[server]} github_connected />);
    expect(html).toContain('Pick a ready server');
});

it('never asks for a single ready server, even when opened from its page', () => {
    state.selected = true;
    for (const url of ['/sites/create', '/sites/create?server=one']) {
        state.url = url;
        const html = render(<Create {...naming} github_connected servers={[server]} />);
        expect(html).not.toMatch(/>Server<\/label>|Choose another server|Pick a ready server/);
        expect(html).toContain('Use a temporary address');
    }
    expect(render(<Create {...naming} github_connected servers={[{ ...server, status: 'failed' }]} />)).toContain(
        'None of your servers is ready yet',
    );
});

/** The text beside the button that makes the site, and whether it can be pressed. */
function createButton(html: string) {
    const [, attributes] = /<button([^>]*type="submit"[^>]*)>/.exec(html)!;
    const id = /aria-describedby="([^"]*)"/.exec(attributes)?.[1];
    return {
        off: attributes.includes('disabled=""'),
        reason: id ? words(new RegExp(`id="${id}"[^>]*>(.*?)</p>`).exec(html)![1]) : null,
    };
}

it('says that the branches could not be loaded, and why no site can be made yet', () => {
    state.selected = true;
    const view = () => render(<Create {...naming} github_connected servers={[server]} />);
    expect(createButton(view())).toEqual({ off: false, reason: null });
    state.branches = { error: 503 };
    const html = view();
    expect(html).toContain('Could not load branches');
    expect(html).not.toContain('No branches');
    expect(html).toContain('Try again');
    expect(createButton(html)).toEqual({
        off: true,
        reason: 'Sokmo could not load the branches from GitHub. Use “Try again” under Branch.',
    });
    state.branches = { data: { branches: [] } };
    expect(view()).toContain('No branches');
    expect(createButton(view()).reason).toBe('This repository has no branch yet. Push your first commit.');
    state.branches = { data: { branches: ['main'] } };
    expect(createButton(view()).reason).toBe('Choose a branch first.');
    // It is only on its way.
    state.branches = {};
    expect(createButton(view())).toEqual({ off: true, reason: null });
});

it('says where the app is built only once there is a server to judge', () => {
    state.selected = true;
    state.detection = { ...phpApp, server_build: { possible: true, reason: null } };
    const old = 'web-2 needs sokmo-agent 0.17.0 to build.';
    const view = () =>
        render(<Create {...naming} github_connected servers={[server, { ...second, build_problem: old }]} />);
    expect(view()).not.toContain('Where it is built');
    // Without a server nothing else stops either.
    expect(view()).toContain('Create site');
    state.server = 'one';
    expect(view()).toMatch(/Where it is built.*Nothing to set up/s);
    state.server = 'two';
    expect(view()).toContain(old);
});

it('tells an account without repositories from a search that finds none', () => {
    const rows = (searched: boolean) =>
        words(render(<RepositoryRows choose={vi.fn()} repositories={[]} searched={searched} />));
    expect(rows(true)).toBe('No matching repositories.');
    expect(rows(false)).toBe('GitHub shows Sokmo no repositories yet.');
});
