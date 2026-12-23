import { renderToStaticMarkup as render } from 'react-dom/server';
import { beforeEach, expect, it, vi } from 'vite-plus/test';
import { SshAccessCard } from './SshAccessCard';
import Create from '@/pages/Sites/Create';
import Show from '@/pages/Sites/Show';
import { DatabasePanel } from '@/pages/Sites/Database';
import { DnsAnswer, RepositoryRows, temporaryAddress, workflowFile, RecordsToAdd, type Answer } from './SiteSource';
import type { Detection } from '@/lib/findings';
import type { ServerOption } from '@/types/models';

const state = vi.hoisted(() => ({
    url: '/sites/create',
    selected: false,
    repository: 'acme/shop',
    name: null as string | null,
    detection: {} as Detection | undefined,
}));

const said = (value: string, file: string) => ({ value, certainty: 'found' as const, file });
const missing = { value: null, certainty: 'not_found' as const, file: null };
const goApp: Detection = {
    runtime: 'go',
    binary: 'api',
    go_command: 'api',
    workflow: false,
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
        data: state.selected ? { ...data, repository: state.repository, branch: 'trunk', name: state.name } : data,
        errors: {},
    }),
}));
vi.mock('./SiteSource', async (importOriginal) => ({
    ...(await importOriginal<typeof import('./SiteSource')>()),
    useLookup: (path: string | null) => ({
        data: !path ? undefined : path.startsWith('branches') ? { branches: ['main', 'trunk'] } : state.detection,
    }),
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
    state.repository = 'acme/shop';
    state.detection = goApp;
});
it('explains why database servers are missing from the picker', () => {
    state.url += '?server=db';
    const html = render(<Create {...naming} servers={[]} github_connected has_database_servers />);
    expect(html).toContain('Database only servers run PostgreSQL');
    expect(html).toContain('Add an app server');
    expect(html).not.toContain('Search repositories');
    state.selected = true;
    const mixed = render(<Create {...naming} servers={[server]} github_connected has_database_servers />);
    expect(mixed).toMatch(/role="combobox"[^>]*title="web"/);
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
    expect(html).toContain('This repo needs a build workflow');
    expect(html).toContain('https://github.com/acme/shop/new/trunk?filename=.github/workflows/sokmo.yml');
    expect(html).toMatch(
        /What we found.*?acme\/shop.*?Laravel for Go 0\.5<.*?pnpm.*?MySQL.*?guess.*?>See details<.*?Site details/s,
    );
    expect(html).toContain('Your app probably uses MySQL. Sokmo sets up PostgreSQL.');
    expect(html).toContain('To keep MySQL, choose None');
    // Files and healthy answers wait in the details, and Sokmo's workflow names this program itself.
    for (const quiet of ['go.mod', 'Go 1.27.1', 'No build workflow yet', 'probably called']) {
        expect(html.split('<aside')[0]).not.toContain(quiet);
    }
    expect(html).toContain('It builds with npm and your app uses pnpm');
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
    expect(html).not.toContain('needs a build workflow');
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
    expect(html).toContain('aria-label="db-main. Choose another place for the database"');
    expect(html).not.toContain('web-2');
    expect(html).toMatch(/href="\/servers\/db"[^>]*>(<[^>]*>)*Cancel</);
    // One that is not in the list is not believed.
    state.url = '/sites/create?database_server=gone&server=gone';
    const plain = view([app]);
    expect(plain).not.toContain('Choose another');
    expect(plain).toMatch(/href="\/sites"[^>]*>(<[^>]*>)*Cancel</);
});
it('creates a Laravel PHP site with the suggested version, and asks no port or binary name', () => {
    state.selected = true;
    state.detection = { ...phpApp, workflow: false };
    const ready = { ...server, php_versions: ['8.5'] };
    const view = (one: ServerOption = ready) => render(<Create {...naming} github_connected servers={[one]} />);
    const html = view();
    for (const shown of ['Laravel 13.4<', 'Create site', 'PHP version', 'This repo needs a build workflow'])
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
    for (const absent of ['Binary name', 'Create site', 'Web address', 'needs a build workflow'])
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
it('fills both release templates and respects Go command paths and binary overrides', () => {
    const input = { repository: 'acme/shop', branch: 'release/web', binary_name: 'shop' };
    for (const runtime of ['go', 'rust'] as const) {
        const yaml = workflowFile({ ...input, runtime, command: 'api' });
        expect(yaml).toContain("branches: ['release/web']");
        expect(yaml).toContain("BINARY_NAME: 'shop'");
        expect(yaml).toContain('name: sokmo-${{ github.sha }}');
        expect(yaml).toContain('path: dist/release.tar.gz');
        expect(yaml).toContain(runtime === 'go' ? './cmd/api' : 'resources/views');
    }
    expect(workflowFile({ ...input, runtime: 'go', binary_name: 'unsafe\nname' })).toBe('');
    const php = { ...input, binary_name: '', runtime: 'php' as const, php_version: '8.4' };
    const full = workflowFile({ ...php, packages: 'npm' });
    for (const line of ["branches: ['release/web']", "PHP_VERSION: '8.4'", 'npm ci', 'actions/setup-node@'])
        expect(full).toContain(line);
    const plain = workflowFile({ ...php, packages: null });
    for (const line of ['npm ci', 'setup-node', 'NPM_BUILD_SCRIPT']) expect(plain).not.toContain(line);
    for (const line of ['composer install', 'Check the build', "PHP_VERSION: '8.4'"]) expect(plain).toContain(line);
    expect(workflowFile({ ...php, php_version: null })).toBe('');
});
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
    expect(view({ status: 'matches', addresses: [server.ip_address] })).toMatch(
        /Points to 203.0.113.8.*?>A<.*?app.test.*?Copy/s,
    );
});

it('shows the IPv6 record second, as optional, and says which record is there', () => {
    const records = [
        { record_type: 'A' as const, value: server.ip_address, optional: false, found: true },
        { record_type: 'AAAA' as const, value: '2001:db8::8', optional: true, found: false },
    ];
    const html = render(<RecordsToAdd name="app.test" records={records} />);
    expect(html).toMatch(
        />A<.*?203.0.113.8.*?there already.*?Copy the A record.*?>AAAA<.*?2001:db8::8.*?Optional.*?IPv6.*?Copy the AAAA record/s,
    );
});

it('summarises the available user on the selected server', () => {
    state.selected = true;
    state.url += '?server=two&domain=shop.example.com';
    const html = render(
        <Create {...naming} github_connected servers={[server, { ...second, taken_names: ['shop'] }]} />,
    );
    expect(html).toMatch(/Runs as .*?>shop2<.*?Change site user.*?>Change</s);
    expect(html).not.toContain('Use the same user');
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
    expect(html).toContain('ssh store@203.0.113.8');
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
            site={{
                id: 'shop',
                name: 'storefront',
                slug: 'legacy',
                base_dir: '/home/app/legacy',
                domain: 'shop.example.com',
                runtime: 'rust',
                status: 'up',
            }}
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
    expect(html).toContain('Folder /home/app/legacy · units legacy-*');
    expect(html).toMatch(/Site settings.*?>Name<\/label><input[^>]*value="storefront"/s);
    // The menu beside the page has the name and the state; smaller screens have them here.
    expect(html).toMatch(
        /<h1[^>]*><span class="lg:hidden">storefront<\/span><span class="max-lg:hidden">Settings<\/span><\/h1>/,
    );
    expect(html).toContain('title="Open shop.example.com in a new tab"');
});

it('defaults to local on combined hosts and offers all three database placements', () => {
    state.selected = true;
    const html = render(<Create {...naming} servers={[server]} github_connected />);
    expect(html).toMatch(/checked="" value="local"/);
    expect(html).toContain('This server');
    expect(html).toContain('A database server');
    expect(html).toContain('value="none"');
    expect(html).not.toContain('name="database_server_id"');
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
    expect(html).not.toContain('This server');
    expect(html).toMatch(/checked="" value="server"/);
    expect(html).toContain('db-1');
    expect(html).toContain('Private network if reachable');
    expect(view('10.3.1.1')).toContain('Connects over the internet, encrypted');
    expect(view()).toContain('No database servers are ready');
    expect(view()).toContain('value="none"');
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
    const hint = render(<DatabasePanel siteId="shop" host={host} access={access} />);
    expect(hint).toContain('href="/servers/db"');
    expect(hint).toContain('db-1');
    expect(hint).toContain('SSH access in Settings');
    expect(hint).not.toContain('ssh -N');
    expect(hint).not.toContain('postgres://');
    for (const network of ['private', 'public'] as const) {
        const address = network === 'private' ? '10.2.4.5' : '203.0.113.9';
        const tunnel = `ssh -N -L 5433:${address}:5432 -p 2200 shop@203.0.113.8`;
        const html = render(
            <DatabasePanel siteId="shop" host={{ ...host, network }} access={{ ...access, database_tunnel: tunnel }} />,
        );
        expect(html).toContain(tunnel);
        expect(html).toContain('postgres://shop_2@127.0.0.1:5433/shop_2');
        expect(html).toContain('through the app server to the database server');
        expect(html).toContain(
            network === 'private' ? 'over the private network' : 'over an encrypted internet connection',
        );
        expect(html).toContain('DATABASE_URL');
    }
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
