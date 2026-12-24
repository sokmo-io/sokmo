// @vitest-environment happy-dom
import { router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { handoff } from '@/lib/installCommand';
import type { MapApp, MapGroup } from '@/lib/projectMap';
import type { MakingPair, MakingServer, PairServer } from '@/types/making';
import type { ProjectServer } from '@/types/pages';

import { OwnPairOrder } from './OwnPairOrder';
import { choices, pick } from './pickerTesting';
import { ConnectThem } from './project/Connect';
import { FleetGroup } from './project/Fleet';
import { Making } from './project/Making';
import { atWork, lookOf, placeInLife } from './project/pairLook';

const page = vi.hoisted(() => ({
    url: '/servers/create?servers=two',
    flash: {},
    props: {
        auth: { user: { name: 'Ada' } },
        team: { id: 'active' },
        teams: [{ id: 'active', name: 'Team', role: 'owner' }],
        projects: [
            { id: 'shop', name: 'Shop' },
            { id: 'blog', name: 'Blog' },
        ],
    },
}));
/** Requests that get JSON back. */
const http = vi.hoisted(() => ({
    sent: [] as Array<[string, unknown]>,
    errors: {} as Record<string, string>,
    answer: (_url: string): unknown => ({}),
}));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    usePage: () => page,
    useHttp: (data: unknown) => {
        let change = (): unknown => data;
        return {
            errors: http.errors,
            processing: false,
            hasErrors: false,
            clearErrors: () => {},
            transform: (next: () => unknown) => {
                change = next;
            },
            post: async (url: string) => {
                http.sent.push([url, change()]);
                return http.answer(url);
            },
        };
    },
}));

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
    http.sent = [];
    http.errors = {};
    page.props.teams[0].role = 'owner';
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    handoff();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

const text = () => document.body.textContent ?? '';
const button = (label: string) =>
    Array.from(document.querySelectorAll<HTMLButtonElement>('button')).find((item) =>
        item.textContent?.trim().startsWith(label),
    );
const press = (label: string) => act(async () => button(label)!.click());
const which = (role: string, here: boolean) =>
    act(() => document.querySelectorAll<HTMLInputElement>(`input[name="${role}_here"]`)[here ? 1 : 0].click());

const inSokmo = (id: string, over: Partial<PairServer> = {}): PairServer => ({
    id,
    name: id,
    project_id: 'shop',
    keeps: false,
    provider: 'custom',
    region: null,
    ip_address: '203.0.113.24',
    memory: null,
    storage: null,
    web_server: 'nginx',
    sites: 3,
    program: 'mysql',
    version: '8.4',
    ...over,
});
const form = (pair_servers: PairServer[] = []) =>
    act(() =>
        root.render(
            <OwnPairOrder
                attempt="attempt-1"
                blocked={false}
                pair_servers={pair_servers}
                pair_databases={[
                    {
                        kind: 'mysql',
                        suggested: '8.4',
                        versions: [{ version: '8.4', until: '2032-04-30' }],
                        least_memory_mb: 2048,
                    },
                    {
                        kind: 'postgresql',
                        suggested: '18',
                        versions: [{ version: '18', until: '2030-11-14' }],
                        least_memory_mb: 1024,
                    },
                ]}
            />,
        ),
    );

it('asks for a command for each of two new servers', async () => {
    const visit = vi.spyOn(router, 'visit').mockImplementation(() => {});
    http.answer = () => ({ project_id: 'shop', commands: [] });
    form();
    // Nothing is in Sokmo, so there is nothing to choose between.
    expect(document.querySelector('input[name="app_here"]')).toBeNull();
    expect(text()).toContain('1 GB memory, 2\u00a0GB for MySQL');
    await press('Get both commands');
    expect(http.sent).toEqual([
        [
            '/server-pairs/own',
            {
                attempt: 'attempt-1',
                project_id: 'shop',
                web_server: 'caddy',
                database_kind: 'mysql',
                database_version: '8.4',
                app: { name: 'app-1' },
                database: { name: 'db-1' },
            },
        ],
    ]);
    expect(visit).toHaveBeenCalledWith('/projects/shop');
});

it('takes a server that is in Sokmo already, and only one that fits', async () => {
    vi.spyOn(router, 'visit').mockImplementation(() => {});
    http.answer = () => ({ project_id: 'shop', commands: [] });
    form([inSokmo('web-1'), inSokmo('web-2'), inSokmo('data-1', { keeps: true, sites: 0 })]);
    which('app', true);
    expect(text()).toContain('Nginx');
    expect(text()).toContain('3 sites');
    expect(text()).toContain('You get one command, for the database server.');
    expect(choices('Server')).toHaveLength(2);
    pick('Server', 'web-2');
    await press('Get the command');
    expect(http.sent[0][1]).toMatchObject({ app: { server_id: 'web-2' }, database: { name: 'db-1' } });

    which('database', true);
    expect(text()).toContain('Both servers keep what is on them.');
    await press('Connect both servers');
    expect(http.sent[1][1]).toMatchObject({ app: { server_id: 'web-2' }, database: { server_id: 'data-1' } });

    // Another project has none of these.
    pick('Project', 'Blog');
    expect(document.querySelector('input[name="app_here"]')).toBeNull();
    expect(button('Get both commands')).toBeDefined();
});

const until = '2999-01-01T00:00:00Z';
const step = (key: string, status: 'ok' | 'running' | 'pending' = 'pending') => ({ key, label: key, status });
const out = { expires_at: until, reported: false, active: true, failures: [] };
const waiting = (name: string, over: Partial<MakingServer> = {}): MakingServer => ({
    id: name,
    name,
    status: 'waiting',
    waits_for_you: false,
    droplet: false,
    provider: 'custom',
    region: null,
    ip_address: '0.0.0.0',
    ssh_port: 22,
    size_label: '',
    os_version: null,
    sites: 0,
    web_server: 'caddy',
    steps: [step('caddy'), step('mysql'), step('postgresql'), step('firewall'), step('agent')],
    failure: null,
    connection: out,
    ...over,
});
const ready = (name: string, over: Partial<MakingServer> = {}) =>
    waiting(name, {
        status: 'ready',
        ip_address: '203.0.113.24',
        steps: [step('caddy', 'ok')],
        connection: { ...out, active: false, reported: true, checks: [['Memory', 'ok']] },
        ...over,
    });
const pair = (app: MakingServer, database: MakingServer, over: Partial<MakingPair> = {}): MakingPair => ({
    id: 'pair-1',
    state: 'making',
    problem: null,
    message: null,
    detail: null,
    network: null,
    shares_network: null,
    open: false,
    can_test_again: false,
    kind: 'mysql',
    version: '8.4',
    app,
    database,
    ...over,
});
const show = (made: MakingPair) => act(() => root.render(<Making pair={made} />));
const commandOf = (id: string, expires_at = until) => ({
    id,
    expires_at,
    command: `curl -fsSL https://panel.test/connect/${id} | sudo bash`,
    wget_command: `wget -qO- https://panel.test/connect/${id} | sudo bash`,
});

it('shows both commands, each on the card of its own server', async () => {
    vi.spyOn(router, 'reload').mockImplementation(() => {});
    handoff(commandOf('app-1'), commandOf('db-1'));
    show(pair(waiting('app-1'), waiting('db-1')));
    const cards = Array.from(document.querySelectorAll('section')).map((card) => card.textContent);
    expect(cards[0]).toMatch(/Run this on your app server.*connect\/app-1/s);
    expect(cards[1]).toMatch(/Run this on your database server.*connect\/db-1/s);
    expect(text()).toContain('The order does not matter.');
    await press('wget');
    expect(text().match(/wget -qO-/g)).toHaveLength(2);

    http.answer = (url) => commandOf(url.split('/')[2]);
    await press('Get new commands');
    expect(http.sent.map(([url]) => url)).toEqual(['/servers/app-1/connect', '/servers/db-1/connect']);
});

it('renews one command and leaves the other alone', async () => {
    vi.spyOn(router, 'reload').mockImplementation(() => {});
    show(pair(waiting('app-1'), waiting('db-1')));
    expect(text()).toContain('Did you run the app command?');
    expect(text()).not.toContain('connect/');
    http.answer = (url) => commandOf(url.split('/')[2]);
    await press('Get a new database command');
    expect(http.sent.map(([url]) => url)).toEqual(['/servers/db-1/connect']);
    expect(text()).toContain('connect/db-1');
    expect(text()).toContain('Did you run the app command?');
    // A command that somebody replaced elsewhere no longer works, so it does not show.
    show(pair(waiting('app-1'), waiting('db-1', { connection: { ...out, expires_at: '2999-02-01T00:00:00Z' } })));
    expect(text()).not.toContain('connect/db-1');
});

const question = (known: boolean): Partial<MakingServer> => ({
    waits_for_you: true,
    connection: { ...out, active: false, reported: true, checks: [['Memory', 'ok']] },
    question: {
        programs: [{ name: 'mysql', kind: 'database', running: true, ports: [3306], effect: 'closed' }],
        postgresql: 18,
        keep: { ports: [3306], app: 'app-1', known },
    },
});

it('keeps an old MySQL open for the app server unless somebody unticks it', async () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    show(pair(ready('app-1'), waiting('db-1', question(true))));
    expect(text()).toContain('db-1 needs an answer from you. Nothing is installed on it yet.');
    expect(text()).toContain('MySQL runs here already');
    expect(text()).toContain('The new firewall closes port 3306 for everybody else.');
    // Sokmo adds PostgreSQL, so the old MySQL is not in its plan.
    expect(text()).toContain('Opens PostgreSQL for the app server only');
    await press('Set up with PostgreSQL');
    expect(post.mock.lastCall?.slice(0, 2)).toEqual([
        '/servers/db-1/found',
        { seen: ['mysql'], again: false, keep_open: true },
    ]);
});

it('says that both servers need an answer', () => {
    show(pair(waiting('app-1', question(true)), waiting('db-1', question(true))));
    expect(text()).toContain('Both servers need an answer from you. Nothing is installed on them yet.');
    expect(text()).not.toContain('db-1 needs an answer');
});

it('waits for the address of the app server before it keeps a port open', () => {
    show(pair(waiting('app-1'), waiting('db-1', question(false))));
    expect(button('Set up with PostgreSQL')?.disabled).toBe(true);
    expect(text()).toContain('Run its command first.');
    act(() => document.querySelector<HTMLInputElement>('input[type="checkbox"]')!.click());
    expect(button('Set up with PostgreSQL')?.disabled).toBe(false);
    expect(text()).toContain('closes port 3306 for everybody.');
});

it('says what failed, and that nothing was installed', () => {
    handoff(commandOf('db-1'));
    const failed = { ...out, reported: true, failures: ['Free up at least 2 GB of disk space.'] };
    show(pair(ready('app-1'), waiting('db-1', { waits_for_you: true, connection: failed })));
    expect(text()).toContain('A check of db-1 failed. Nothing was installed on it.');
    expect(document.querySelector('[role="alert"]')?.textContent).toBe('Free up at least 2 GB of disk space.');
    expect(text()).toContain('Then run the same command again');
});

it('tests an encrypted connection again until a site uses it', async () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    const done = { state: 'connected', network: 'encrypted' } as const;
    show(pair(ready('app-1'), ready('db-1'), { ...done, can_test_again: true }));
    expect(text()).toContain('They share no private network');
    await press('Test again');
    expect(post.mock.lastCall?.[0]).toBe('/server-pairs/pair-1/connection');
    show(pair(ready('app-1'), ready('db-1'), done));
    expect(button('Test again')).toBeUndefined();
});

it('shows no command and no question to who may not manage servers', () => {
    page.props.teams[0].role = 'member';
    handoff(commandOf('app-1'));
    show(pair(waiting('app-1'), waiting('db-1', question(true))));
    expect(text()).toContain('An owner or admin runs a command on this server.');
    expect(text()).not.toContain('connect/app-1');
    expect(document.querySelector('form')).toBeNull();
});

it('knows where each server is', () => {
    const failed = waiting('a', { connection: { ...out, reported: true, failures: ['No.'] } });
    const places = [waiting('a'), failed, waiting('a', question(true)), ready('a')].map(placeInLife);
    expect(places).toEqual(['command', 'check', 'question', 'ready']);
    // An answered server without a failure or a question asks for something that only its own page can.
    expect(placeInLife(waiting('a', { connection: { ...out, reported: true } }))).toBe('page');
    const both = pair(waiting('app-1'), waiting('db-1'));
    expect([lookOf(both), atWork(both)]).toEqual(['commands', true]);
});

it('has the buttons of a connection also where many servers stand in one table', () => {
    const one = (name: string) =>
        ({
            id: name,
            name,
            status: 'ready',
            sites: 0,
            databases: [],
            largest: [],
            stopped: [],
            open_alerts: [],
        }) as unknown as ProjectServer;
    const app = (name: string, link: object) =>
        ({ server: one(name), link: { sites: 0, up: 0, down: 0, ...link }, elsewhere: [] }) as unknown as MapApp;
    const encrypted = { state: 'ready', network: 'public', test_again: 'pair-1' };
    const table = (apps: MapApp[]) =>
        act(() => root.render(<FleetGroup group={{ keeper: one('db-1'), apps } as unknown as MapGroup} />));

    table([app('app-1', encrypted)]);
    expect(text()).toContain('For a private network, put both into one at your provider. Then test again.');

    table([app('app-1', encrypted), app('app-2', { state: 'waiting', network: null, can_connect: true })]);
    expect(text()).toContain('For a private network with app-1, put both into one');
    expect(text()).toContain('app-2 is not connected to db-1');
    // The line speaks of those that are connected.
    expect(text()).toContain('Encrypted');
    expect(text()).not.toContain('Private network');

    page.props.teams[0].role = 'member';
    table([app('app-1', encrypted)]);
    expect(text()).not.toContain('est again');
});

it('connects two servers of a project, and says why it cannot', async () => {
    const reload = vi.spyOn(router, 'reload').mockImplementation(() => {});
    const [app, keeper] = ['app-1', 'db-1'].map((id) => ({ id, name: id }) as ProjectServer);
    http.answer = () => ({});
    act(() => root.render(<ConnectThem app={app} keeper={keeper} />));
    await press('Connect them');
    expect(http.sent).toEqual([
        ['/server-pairs/own', { app: { server_id: 'app-1' }, database: { server_id: 'db-1' } }],
    ]);
    expect(reload).toHaveBeenCalled();

    http.errors = { 'database.server_id': 'db-1 is connected to app-2 already.' };
    http.answer = () => {
        throw new Error('422');
    };
    await press('Connect them');
    expect(document.querySelector('[role="alert"]')?.textContent).toBe('db-1 is connected to app-2 already.');
});
