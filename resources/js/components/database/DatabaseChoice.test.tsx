// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import type { AppDatabase, Detection } from '@/lib/findings';
import Create from '@/pages/Sites/Create';
import type { DatabaseHost, DatabaseKind, ServerOption } from '@/types/models';

const mock = vi.hoisted(() => ({
    sent: undefined as Record<string, unknown> | undefined,
    detection: {} as unknown,
}));
vi.mock('@inertiajs/react', async () => {
    const { useState } = await import('react');
    return {
        Link: 'a',
        usePoll: () => ({ start: vi.fn(), stop: vi.fn() }),
        usePage: () => ({ url: '/sites/create?server=web', props: {} }),
        useForm: (first: object) => {
            const [data, setData] = useState<object>({
                ...first,
                repository: 'acme/shop',
                branch: 'main',
                domain: 'shop.example.com',
            });
            const [errors, setErrors] = useState<Record<string, string>>({});
            let change = (now: object) => now;
            return {
                data,
                errors,
                setData: (key: string | ((now: object) => object), value?: unknown) =>
                    setData((now) => (typeof key === 'function' ? key(now) : { ...now, [key]: value })),
                setError: (all: Record<string, string>) => setErrors(all),
                clearErrors: () => setErrors({}),
                transform: (next: typeof change) => (change = next),
                post: () => (mock.sent = change(data) as Record<string, unknown>),
            };
        },
    };
});
vi.mock('../SiteSource', async (importOriginal) => ({
    ...(await importOriginal<typeof import('../SiteSource')>()),
    DnsHelp: () => null,
    useLookup: (path: string | null) => ({
        data: !path ? undefined : path.startsWith('branches') ? { branches: ['main'] } : mock.detection,
        loading: false,
        retry: vi.fn(),
    }),
}));

const missing = { value: null, certainty: 'not_found' as const, file: null };
const versions = [{ version: '8.5', state: 'suggested' as const, all_until: '2027-12-31', until: '2029-12-31' }];
const laravel = (database: AppDatabase | null): Detection => ({
    runtime: 'php',
    binary: null,
    go_command: null,
    workflow: true,
    build_files: [],
    project: {
        kind: { value: 'laravel_php', certainty: 'found', file: 'composer.json' },
        lacking: [],
        looks_like: null,
        laravel: missing,
        language: missing,
        php: {
            asked: missing,
            choices: versions.map((one) => ({ ...one, allowed: true })),
            suggested: '8.5',
            reason: 'newest',
            package: null,
            addable_extensions: [],
            missing_extensions: [],
        },
        frontend: missing,
        package_manager: missing,
        node: missing,
        database: database ? { value: database, certainty: 'found', file: '.env.example' } : missing,
        running: [],
        environment: null,
        unread: [],
    },
});
const program = (kind: DatabaseKind, version: string, state: 'ready' | 'installing' = 'ready') => ({
    kind,
    version,
    state,
    until: '2030-11-14',
    sites: ['api', 'blog'],
    used_by: 2,
});
const host = (more: Partial<DatabaseHost> = {}): DatabaseHost => ({
    programs: [program('postgresql', '18')],
    memory: {
        total: 3900,
        kept: 600,
        sites: true,
        programs: [{ kind: 'postgresql', now: 212, most: 896 }],
        offered: [
            { kind: 'mysql', now: 224, most: 736 },
            { kind: 'mariadb', now: 110, most: 688 },
        ],
    },
    refusals: {},
    ...more,
});
const web: ServerOption = {
    id: 'web',
    name: 'app-1',
    ip_address: '203.0.113.8',
    status: 'ready',
    role: 'app_database',
    project_id: 'p',
    databases: host(),
};
const keeper = { id: 'db', name: 'db-1', project_id: 'p', databases: host() };

let root: Root;
let box: HTMLElement;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.stubGlobal('scrollTo', vi.fn());
    mock.sent = undefined;
    mock.detection = laravel('mysql');
    box = document.body.appendChild(document.createElement('div'));
    root = createRoot(box);
});
afterEach(() => {
    act(() => root.unmount());
    box.remove();
    vi.unstubAllGlobals();
});

function open(server: Partial<ServerOption> = {}, hosts = [keeper]) {
    act(() =>
        root.render(
            <Create
                servers={[{ ...web, ...server }]}
                database_servers={hosts}
                github_connected
                site_names={[]}
                reserved_slugs={[]}
                reserved_names={[]}
                php={{ suggested: '8.5', choices: versions }}
                new_programs={[
                    {
                        kind: 'mysql',
                        suggested: '9.7',
                        versions: [
                            { version: '9.7', until: '2034-04-30' },
                            { version: '8.4', until: '2032-04-30' },
                        ],
                    },
                    {
                        kind: 'mariadb',
                        suggested: '12.3',
                        versions: [
                            { version: '12.3', until: '2029-06-12' },
                            { version: '11.8', until: '2028-06-04' },
                        ],
                    },
                ]}
            />,
        ),
    );
}
const input = (name: string, value: string) =>
    box.querySelector<HTMLInputElement>(`input[name=${name}][value="${value}"]`);
const press = (element: HTMLElement | null | undefined) => act(() => element!.click());
const button = (text: string) => [...box.querySelectorAll('button')].find((one) => one.textContent?.includes(text));
function create() {
    act(() => box.querySelector('form')!.requestSubmit());
    const { database, database_server_id, database_kind, database_version } = mock.sent ?? {};
    return { database, database_server_id, database_kind, database_version };
}

it('suggests the PostgreSQL of the panel after a memory reading and still accepts another choice', () => {
    mock.detection = laravel(null);
    open({ runs_panel: true });
    const postgres = input('database_kind', 'postgresql')!;
    expect(postgres.checked).toBe(true);
    expect(postgres.closest('label')!.textContent).toContain('Suggested');
    expect(box.textContent).toContain('PostgreSQL is on the server already');
    expect(create()).toMatchObject({ database: 'local', database_kind: 'postgresql', database_version: undefined });
    press(input('database_kind', 'mysql'));
    expect(create()).toMatchObject({ database_kind: 'mysql', database_version: '9.7' });
});

it('keeps the panel default before a reading even with MySQL and the example SQLite setting', () => {
    const app = laravel('sqlite');
    app.project!.database.certainty = 'guessed';
    mock.detection = app;
    const programs = [program('postgresql', '18'), program('mysql', '8.4')];
    open({ runs_panel: true, databases: host({ programs, memory: null }) });
    expect(create()).toMatchObject({ database_kind: 'postgresql' });
});

it.each(['mysql', 'mariadb', 'postgresql', 'sqlite'] as const)('keeps the app’s %s on the panel server', (kind) => {
    mock.detection = laravel(kind);
    open({ runs_panel: true });
    expect(box.textContent).toContain('Your app uses it');
    expect(create()).toMatchObject({ database_kind: kind });
});

it('keeps the PHP default on other database servers, even for a site on the panel server', () => {
    mock.detection = laravel(null);
    open();
    expect(create()).toMatchObject({ database: 'local', database_kind: 'mysql' });
    open({ runs_panel: true });
    expect(create()).toMatchObject({ database: 'local', database_kind: 'postgresql' });
    press(button('A database somewhere else, or none'));
    press(input('database_place', 'server'));
    expect(create()).toMatchObject({ database_server_id: 'db', database_kind: 'mysql' });
});

it('suggests the running program before the first memory reading and lets you choose another', () => {
    mock.detection = laravel(null);
    open({ databases: host({ memory: null }) });
    const postgres = input('database_kind', 'postgresql')!;
    expect(postgres.checked).toBe(true);
    expect(postgres.closest('label')!.textContent).toContain('Suggested');
    expect(box.textContent).toContain('PostgreSQL is on the server already');
    expect(create()).toMatchObject({ database_kind: 'postgresql', database_version: undefined });
    press(input('database_kind', 'mysql'));
    expect(create()).toMatchObject({ database_kind: 'mysql', database_version: '9.7' });
});

it('suggests MySQL for PHP once the database server reports enough memory', () => {
    mock.detection = laravel(null);
    open({ role: 'app' }, [{ ...keeper, databases: host({ memory: null }) }]);
    expect(input('database_kind', 'postgresql')!.checked).toBe(true);
    open({ role: 'app' });
    expect(input('database_kind', 'mysql')!.checked).toBe(true);
    expect(create()).toMatchObject({ database_server_id: 'db', database_kind: 'mysql' });
});

it('keeps PostgreSQL when the first reading rules out a second program', () => {
    mock.detection = laravel(null);
    const memory = { ...host().memory!, total: 1024, offered: [] };
    const reason = 'needs a server with 2 GB of memory, and app-1 has less.';
    open({ databases: host({ memory, refusals: { mysql: `MySQL ${reason}`, mariadb: `MariaDB ${reason}` } }) });
    expect(input('database_kind', 'mysql')!.disabled).toBe(true);
    expect(create()).toMatchObject({ database_kind: 'postgresql' });
});

it('suggests MySQL before the first memory reading when the app names it', () => {
    mock.detection = laravel('mysql');
    open({ databases: host({ memory: null }) });
    expect(input('database_kind', 'mysql')!.checked).toBe(true);
    expect(box.textContent).toContain('Your app uses it');
    expect(create()).toMatchObject({ database_kind: 'mysql', database_version: '9.7' });
});

it('suggests nothing from a server that nobody chose yet', () => {
    mock.detection = laravel(null);
    open({ role: 'app' }, [{ ...keeper, databases: host({ memory: null }) }]);
    expect(input('database_kind', 'postgresql')!.closest('label')!.textContent).toContain('Suggested');
    press(button('A database somewhere else, or none'));
    press(input('database_place', 'none'));
    expect(input('database_kind', 'postgresql')!.closest('label')!.textContent).not.toContain('Suggested');
});

it('suggests only a running program the app can use before the first reading', () => {
    mock.detection = laravel(null);
    const databases = host({
        memory: null,
        programs: [program('mariadb', '12.3'), program('postgresql', '18')],
        refusals: { mysql: 'MariaDB is on this server already.' },
    });
    open({ role: 'app', guest_refusals: { mariadb: 'Update the app server first.' } }, [{ ...keeper, databases }]);
    expect(input('database_kind', 'postgresql')!.closest('label')!.textContent).toContain('Suggested');
});

it('chooses MySQL for an app that uses it, with a version when the server lacks it', () => {
    open();
    expect(input('database_kind', 'mysql')!.checked).toBe(true);
    expect(box.textContent).toContain('DB_CONNECTION=mysql');
    expect(box.textContent).toContain('0.2 to 0.7');
    expect(box.textContent).toContain('One for all sites on this server');
    expect(box.textContent).not.toContain('does not back up');
    press(input('database_version', '8.4'));
    expect(create()).toEqual({
        database: 'local',
        database_server_id: null,
        database_kind: 'mysql',
        database_version: '8.4',
    });
});

it('asks for no version of a program that is there, and warns an app that is not made for it', () => {
    open();
    press(input('database_kind', 'postgresql'));
    expect(input('database_version', '9.7')).toBeNull();
    expect(box.textContent).toContain('Runs here for api and blog.');
    expect(box.textContent).toContain('Your app is made for MySQL. Run its tests on PostgreSQL first.');
    expect(create()).toMatchObject({ database_kind: 'postgresql', database_version: undefined });
});

it('says at the card why MySQL cannot come, and takes PostgreSQL', () => {
    const refusal = 'needs a server with 2 GB of memory, and app-1 has less.';
    open({ databases: host({ refusals: { mysql: `MySQL ${refusal}`, mariadb: `MariaDB ${refusal}` } }) });
    expect(input('database_kind', 'mysql')!.disabled).toBe(true);
    expect(box.textContent).toContain('app-1 has less.');
    expect(create()).toMatchObject({ database: 'local', database_kind: 'postgresql' });
});

it('chooses MariaDB for an app that uses it, and forgets a version of the other program', () => {
    mock.detection = laravel('mariadb');
    open();
    expect(input('database_kind', 'mariadb')!.checked).toBe(true);
    expect(box.textContent).toContain('DB_CONNECTION=mariadb');
    expect(box.textContent).not.toContain('is made for');
    expect(create()).toMatchObject({ database_kind: 'mariadb', database_version: '12.3' });
    press(input('database_version', '11.8'));
    press(input('database_kind', 'mysql'));
    expect(box.textContent).toContain('Your app is made for MariaDB. Run its tests on MySQL first.');
    expect(create()).toMatchObject({ database_kind: 'mysql', database_version: '9.7' });
});

it('forgets a version when another server brings another program', () => {
    mock.detection = laravel('mariadb');
    const old = { ...keeper, id: 'old', name: 'db-2' };
    old.databases = host({ refusals: { mariadb: 'MariaDB needs sokmo-agent 0.17.0 or later, and db-2 has 0.16.0.' } });
    open({ role: 'app' }, [keeper, old]);
    press(input('database_version', '11.8'));
    expect(create()).toMatchObject({ database_kind: 'mariadb', database_version: '11.8' });
    press([...box.querySelectorAll<HTMLElement>('[role=combobox]')].find((one) => one.title === 'db-1'));
    press(
        [...document.querySelectorAll<HTMLElement>('[role=option]')].find((one) => one.textContent?.includes('db-2')),
    );
    expect(create()).toEqual({
        database: 'server',
        database_server_id: 'old',
        database_kind: 'mysql',
        database_version: '9.7',
    });
});

it('offers only the version that its server is kept for', () => {
    mock.detection = laravel('mariadb');
    const kept = { ...keeper, id: 'kept', name: 'db-2' };
    kept.databases = host({ reserved: { kind: 'mariadb', version: '11.8' }, refusals: { mysql: 'Not now.' } });
    open({ role: 'app' }, [kept]);
    expect(input('database_version', '12.3')).toBeNull();
    expect(input('database_version', '11.8')!.checked).toBe(true);
    expect(create()).toMatchObject({ database_kind: 'mariadb', database_version: '11.8' });
});

it('says when the server of the site is too old for a program on the other one', () => {
    mock.detection = laravel('mariadb');
    const refusal = 'MariaDB needs sokmo-agent 0.17.0 or later, and app-1 has 0.16.0.';
    const there = { ...keeper, databases: host({ programs: [program('mariadb', '12.3')] }) };
    open({ role: 'app', guest_refusals: { mariadb: refusal } }, [there]);
    expect(input('database_kind', 'mariadb')!.disabled).toBe(true);
    expect(box.textContent).toContain(refusal);
});

it('never offers MySQL and MariaDB on one server', () => {
    const reason = 'MariaDB is on this server already. A server has MySQL or MariaDB, not both.';
    open({
        databases: host({
            programs: [program('postgresql', '18'), program('mariadb', '12.3')],
            refusals: { mysql: reason },
        }),
    });
    expect(input('database_kind', 'mysql')!.disabled).toBe(true);
    expect(box.textContent).toContain(reason);
    expect(create()).toMatchObject({ database_kind: 'mariadb', database_version: undefined });
});

it('puts a SQLite database with the site, wherever the others would be', () => {
    open({ role: 'app' });
    press(input('database_kind', 'sqlite'));
    expect(box.textContent).toContain('Sokmo does not back up SQLite yet.');
    expect(create()).toEqual({
        database: 'file',
        database_server_id: null,
        database_kind: 'sqlite',
        database_version: undefined,
    });
});

it('installs MySQL on the database server of an app server', () => {
    open({ role: 'app', databases: host({ programs: [] }) });
    expect(box.textContent).toContain('One for all sites on db-1');
    expect(create()).toEqual({
        database: 'server',
        database_server_id: 'db',
        database_kind: 'mysql',
        database_version: '9.7',
    });
});

it('can do without a database of Sokmo, and comes back with a press on a card', () => {
    open();
    press(button('A database somewhere else, or none'));
    press(input('database_place', 'none'));
    expect(box.textContent).toContain('No database from Sokmo');
    expect(create()).toEqual({
        database: 'none',
        database_server_id: null,
        database_kind: undefined,
        database_version: undefined,
    });
    press(input('database_kind', 'postgresql'));
    expect(create()).toMatchObject({ database: 'local', database_kind: 'postgresql' });
});

it('needs a database server or another choice when an app server has none', () => {
    mock.detection = laravel('postgresql');
    open({ role: 'app' }, []);
    create();
    expect(mock.sent).toBeUndefined();
    expect(box.querySelector('[role=radiogroup][aria-invalid=true]')?.textContent).toContain('Choose a database, or');
});

it('keeps the database server when its row closes, and names it there', () => {
    open({}, [{ ...keeper, name: 'db-east' }]);
    const row = () => button('A database somewhere else, or none')!;
    const about = () => document.getElementById(row().getAttribute('aria-describedby') ?? '')?.textContent;
    expect(about()).toBeUndefined();
    press(row());
    press(input('database_place', 'server'));
    expect(about()).toBeUndefined();
    press(row());
    expect(row().getAttribute('aria-expanded')).toBe('false');
    expect(input('database_place', 'server')).toBeNull();
    expect(about()).toBe('On db-east');
    // Its own name stays short.
    expect(document.getElementById(row().getAttribute('aria-labelledby')!)?.textContent).toBe(
        'A database somewhere else, or none',
    );
    expect(create()).toMatchObject({ database: 'server', database_server_id: 'db' });
    // A file is with the site, whatever server was chosen before.
    press(input('database_kind', 'sqlite'));
    expect(about()).toBeUndefined();
    press(input('database_kind', 'mysql'));
    expect(about()).toBe('On db-east');

    press(row());
    expect(input('database_place', 'server')!.checked).toBe(true);
    press(input('database_place', 'local'));
    press(row());
    expect(about()).toBeUndefined();
    expect(create()).toMatchObject({ database: 'local', database_server_id: null });
});

it('keeps no database from Sokmo when its row closes', () => {
    open();
    press(button('A database somewhere else, or none'));
    press(input('database_place', 'none'));
    press(button('A database somewhere else, or none'));
    expect(input('database_place', 'none')).toBeNull();
    expect(button('A database somewhere else, or none')!.textContent).toContain('No database from Sokmo');
    expect(create()).toMatchObject({ database: 'none', database_kind: undefined });
});

it('names no other database server when the chosen one is gone', () => {
    const [east, west] = ['db-east', 'db-west'].map((name) => ({ ...keeper, id: name, name }));
    open({}, [east, west]);
    press(button('A database somewhere else, or none'));
    press(input('database_place', 'server'));
    press(button('A database somewhere else, or none'));
    expect(button('A database somewhere else, or none')!.textContent).toContain('On db-east');
    // The form keeps its state when the answer brings new lists.
    open({}, [west]);
    expect(button('A database somewhere else, or none')!.textContent).toContain('No database server chosen');
    expect(create()).toMatchObject({ database_server_id: 'db-east' });
});
