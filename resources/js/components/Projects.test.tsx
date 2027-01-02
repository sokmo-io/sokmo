// @vitest-environment happy-dom
import { router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import Overview from '@/pages/Overview';
import Servers from '@/pages/Servers/Index';
import Create from '@/pages/Servers/Create';
import ProjectsIndex from '@/pages/Projects/Index';
import { cuts } from '@/lib/cutTesting';
import ProjectShow from '@/pages/Projects/Show';
import Sites from '@/pages/Sites/Index';
import type { ServerSummary, SiteRow } from '@/types/models';
import type { ProjectShowPageProps } from '@/types/pages';
import { MobileNavigation } from './MobileNavigation';
import { MoveToProject } from './MoveToProject';
import { ProjectFilter } from './ProjectFilter';
import { choices, pick, picker } from './pickerTesting';

const props = vi.hoisted(() => ({
    team: { id: 'a', name: 'Team' },
    teams: [{ id: 'a', name: 'Team', role: 'admin' }] as { id: string; name: string; role: string }[],
    projects: [
        { id: '1', name: 'Shop' },
        { id: '2', name: 'Blog' },
    ],
    project: null as { id: string; name: string } | null,
    servers: [],
    counts: {
        sites_down: 0,
        sites_deploying: 0,
        sites_up: 0,
        sites_waiting: 0,
        servers_total: 0,
        servers_waiting: 0,
        servers_unreachable: 0,
        servers_failed: 0,
        servers_provisioning: 0,
    },
    fleet: {
        overall: 'failing',
        counts: {
            sites_down: 1,
            sites_deploying: 0,
            sites_up: 0,
            sites_waiting: 0,
            servers_total: 0,
            servers_waiting: 0,
            servers_unreachable: 0,
            servers_failed: 0,
            servers_provisioning: 0,
        },
    },
}));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    usePage: () => ({ props, component: 'Overview', url: window.location.pathname + window.location.search }),
    usePoll: () => ({ start: vi.fn(), stop: vi.fn() }),
}));

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    props.project = null;
    props.teams[0].role = 'admin';
    window.history.replaceState(null, '', '/');
    props.projects = [
        { id: '1', name: 'Shop' },
        { id: '2', name: 'Blog' },
    ];
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

const servers: ServerSummary[] = Array.from({ length: 7 }, (_, i) => ({
    id: String(i),
    name: 'web-' + i,
    project_id: i % 2 ? '1' : '2',
    status: i === 6 ? 'failed' : 'ready',
    size_label: null,
    ip_address: '192.0.2.' + (i + 1),
    provider: 'custom',
    role: 'app_database',
    provision_step: 0,
}));
const states = { down: 0, slow: 0, deploying: 0, unchecked: 0, waiting: 0, up: 0 };
const overview = (
    <Overview
        servers={[]}
        usage={[]}
        sites={[]}
        diary={[]}
        deploys_per_day={[]}
        troubles={[]}
        troubles_total={0}
        map={{
            servers: servers.slice(0, 6).map(({ id, name, status }) => ({
                id,
                name,
                status,
                states: { ...states, up: 2 },
                failing: 0,
                sites: [],
            })),
            rest: { servers: 1, states: { ...states, up: 2 }, unsettled: false },
        }}
        summary={{
            sites: { ...states, up: 14 },
            servers: { total: 7, waiting: 0, unreachable: 0, failed: 0, stopped: 0 },
        }}
    />
);
const add = (
    <Create
        missing_address={null}
        postgres_default={18}
        postgres_versions={[{ version: 18, until: '2030-11-14' }]}
        attempt="attempt-1"
        pair_databases={[{ kind: 'mysql', suggested: '8.4', versions: [], least_memory_mb: 2048 }]}
        pair_servers={[]}
    />
);

const text = () => document.body.textContent ?? '';
const button = (label: string) =>
    Array.from(document.querySelectorAll<HTMLButtonElement>('button')).find((b) => b.textContent === label);
const click = (label: string) => act(() => button(label)!.click());
const site = (id: number, project_id = '1'): SiteRow => ({
    id: `s${id}`,
    name: `site-${id}`,
    domain: `site-${id}.example.com`,
    runtime: 'rust',
    project_id,
    server_name: 'web-1',
    server_id: 'w1',
    repository: 'acme/shop',
    status: project_id === '1' ? 'up' : 'down',
});
const sites = Array.from({ length: 12 }, (_, i) => site(i));

it('filters by a project through the address and keeps the other filters', () => {
    window.history.replaceState(null, '', '/sites?q=shop&server=web-1');
    const get = vi.spyOn(router, 'get').mockImplementation(() => {});
    act(() => root.render(<ProjectFilter />));
    expect(picker('Project').textContent).toBe('All projects');
    expect(choices('Project')).toEqual(['All projects', 'Shop', 'Blog']);
    pick('Project', 'Blog');
    expect(get.mock.lastCall?.[0]).toBe('/sites?q=shop&project=2');

    window.history.replaceState(null, '', '/sites?q=shop&project=2');
    act(() => root.render(<ProjectFilter project={{ id: '2', name: 'Blog' }} />));
    expect(picker('Project').textContent).toBe('Blog');
    pick('Project', 'All projects');
    expect(get.mock.lastCall?.[0]).toBe('/sites?q=shop');
});

it('starts a new server in the project of the address', () => {
    window.history.replaceState(null, '', '/servers/create?project=2');
    act(() => root.render(add));
    expect(document.querySelector<HTMLInputElement>('[name="project_id"]')?.value).toBe('2');
});

it('shows nothing about projects to a small team', () => {
    props.projects = props.projects.slice(0, 1);
    act(() =>
        root.render(
            <>
                {add}
                <Servers servers={servers} sites={[]} />
                <Sites sites={sites.slice(0, 3)} />
                {overview}
            </>,
        ),
    );
    expect(document.querySelector('[name="project_id"], [data-project-filter], [data-select-rows]')).toBeNull();
    expect(text()).not.toMatch(/Shop|project/i);
});

it('groups the servers by project', () => {
    act(() => root.render(<Servers servers={servers} sites={[]} />));
    const section = document.querySelector('[aria-labelledby="servers-title"]')!;
    expect(
        Array.from(section.querySelectorAll('h3'), (h) => h.textContent).filter((t) => t === 'Blog' || t === 'Shop'),
    ).toEqual(['Blog', 'Shop']);
    expect(section.querySelector('[href="/servers/6"]')).not.toBeNull();
    const shop = { id: '1', name: 'Shop' };
    act(() => root.render(<Servers project={shop} servers={servers.filter((s) => s.project_id === '1')} sites={[]} />));
    expect(Array.from(document.querySelectorAll('h3'), (h) => h.textContent)).not.toContain('Shop');
    expect(document.querySelector('[data-project-filter]')?.textContent).toContain('Shop');
});

it('keeps another project’s warning on the phone and has no switch in More', () => {
    props.project = { id: '2', name: 'Blog' };
    act(() => root.render(<MobileNavigation />));
    expect(document.querySelector('[href="/sites"]')?.getAttribute('aria-label')).toContain('1 site down');
    act(() => document.querySelector<HTMLButtonElement>('nav button')!.click());
    expect(document.querySelector('dialog')?.textContent).not.toContain('project');
    expect(document.querySelector('dialog [href="/projects"]')).not.toBeNull();
});

it('selects sites and moves them together', async () => {
    const put = vi.spyOn(router, 'put').mockImplementation(() => {});
    act(() => root.render(<Sites sites={sites} />));
    expect(document.querySelector('input[type="checkbox"]')).toBeNull();
    click('Select');
    const boxes = () => Array.from(document.querySelectorAll<HTMLInputElement>('input[type="checkbox"]'));
    expect(boxes()).toHaveLength(12);
    expect(button('Move')?.disabled).toBe(true);
    act(() => boxes()[0].click());
    act(() => boxes()[1].click());
    expect(document.querySelector('.action-bar.sticky')?.textContent).toContain('2 selected');
    click('Move');
    expect(document.querySelector('dialog')?.textContent).toContain('Move 2 sites');
    expect(button('Move 2 sites')?.disabled).toBe(true);
    pick('Project', 'Shop');
    click('Move 2 sites');
    expect(put.mock.lastCall?.[0]).toBe('/site-projects');
    expect(put.mock.lastCall?.[1]).toEqual({ sites: ['s0', 's1'], project_id: '1' });
    await act(async () => put.mock.lastCall?.[2]?.onSuccess?.({} as never));
    expect(boxes()).toHaveLength(0);
});

it('offers the hint once, and only when the page asks for it', () => {
    const remove = vi.spyOn(router, 'delete').mockImplementation(() => {});
    act(() => root.render(<Sites sites={sites} projects_hint />));
    click('Don’t show again');
    expect(remove.mock.lastCall?.[0]).toBe('/project-hint');
    expect(document.querySelector('aside[aria-label="Projects"]')).toBeNull();
});

it('adds the linked servers a refused move names, for a second press', async () => {
    const put = vi.spyOn(router, 'put').mockImplementation(() => {});
    act(() =>
        root.render(
            <MoveToProject open onClose={() => {}} kind="server" items={[{ id: 'w1', name: 'web-1' }]} from="1" />,
        ),
    );
    expect(choices('Project')).toEqual(['Blog', 'New project']);
    click('Move server');
    expect(put.mock.lastCall?.[1]).toEqual({ servers: ['w1'], project_id: '2' });
    const answer = put.mock.lastCall?.[2];
    await act(async () => {
        answer?.onFlash?.({ linked_servers: [{ id: 'd1', name: 'db-1' }] });
        answer?.onError?.({ servers: 'Sites and their databases stay in one project. Move db-1 too.' });
        answer?.onFinish?.({} as never);
    });
    expect(document.querySelector('[role="alert"]')?.textContent).toContain('Move db-1 too.');
    click('Move with db-1');
    expect(put.mock.lastCall?.[1]).toEqual({ servers: ['w1', 'd1'], project_id: '2' });
});

it('moves to a new project by its name', () => {
    const put = vi.spyOn(router, 'put').mockImplementation(() => {});
    props.projects = props.projects.slice(0, 1);
    act(() => root.render(<MoveToProject open onClose={() => {}} kind="site" items={sites.slice(0, 1)} from="1" />));
    const input = document.querySelector<HTMLInputElement>('input')!;
    act(() => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, 'Client');
        input.dispatchEvent(new Event('input', { bubbles: true }));
    });
    click('Move site');
    expect(put.mock.lastCall?.[1]).toEqual({ sites: ['s0'], project_name: 'Client' });
});

const project: ProjectShowPageProps = {
    making: [],
    project: { id: '1', name: 'Shop' },
    counts: { ...props.counts, sites_up: 1 },
    servers: [
        {
            id: 'w1',
            name: 'web-1',
            role: 'app_database',
            status: 'ready',
            provider: 'custom',
            region: null,
            unreachable_since: null,
            reached_at: null,
            open_alerts: [],
            sites: 1,
            sites_down: 0,
            memory: null,
            storage: null,
            databases: [],
            stopped: [],
        },
    ],
    links: [],
    sites: [
        {
            id: 's1',
            name: 'blog',
            domain: 'blog.example.com',
            runtime: 'php',
            status: 'up',
            server_id: 'w1',
            database: { server_id: 'w1', name: 'blog', kind: 'postgresql', bytes: null, measured_at: null },
        },
    ],
    deployments: [],
    status_page: null,
    backups: { sites: 2, fresh: 1, unplanned: 1, next_run_at: null, stored_bytes: null },
    site_problems: [],
    site_problems_total: 0,
};

it('tells the deployment that serves from the one it replaced', () => {
    const deployment = (id: string, serving: boolean) => ({
        id,
        site: 'shop',
        sha: 'abcdef1',
        message: id,
        status: 'succeeded' as const,
        serving,
        created_at: '2027-01-02T10:00:00Z',
    });
    act(() =>
        root.render(<ProjectShow {...project} deployments={[deployment('new', true), deployment('old', false)]} />),
    );
    const rows = [...document.querySelectorAll('[aria-labelledby="deploys-title"] li')].map((row) => row.textContent);
    expect(rows[0]).toContain('Serving');
    expect(rows[1]).toContain('Shipped');
});

it('starts a project’s page with what is wrong, servers before sites', () => {
    act(() => root.render(<ProjectShow {...project} />));
    expect(text()).toContain('1 of 1 up');
    expect(text()).toContain('1 of 2 sites have a good backup from the last 24 hours.');
    expect(text()).toContain('1 site without a schedule.');
    expect(document.querySelector('#problems-title')).toBeNull();
    act(() =>
        root.render(
            <ProjectShow
                {...project}
                servers={[{ ...project.servers[0], unreachable_since: '2026-01-01T00:00:00Z', project: 'Blog' }]}
                site_problems={[{ id: 's9', name: 'wiki', server: 'web-2', down: true, since: null }]}
                site_problems_total={3}
            />,
        ),
    );
    expect(text()).toContain('web-1 does not answer 1 site runs on it.');
    const problems = document.querySelector('[aria-labelledby="problems-title"]')!;
    expect(Array.from(problems.querySelectorAll('a'), (a) => a.textContent)).toEqual([
        'wiki is down',
        '2 more sites with a problem',
    ]);
    expect(text()).toContain('from Blog');
    expect(text()).toContain('4 problems');
});

it('only offers a site on an empty project server that accepts it', () => {
    for (const new_sites of [true, false]) {
        const server = { ...project.servers[0], sites: 0, new_sites };
        act(() => root.render(<ProjectShow {...project} servers={[server]} sites={[]} />));
        expect(Boolean(document.querySelector('a[href="/sites/create?project=1&server=w1"]'))).toBe(new_sites);
    }
});

it('hides what a viewer may not do on a project’s page', () => {
    props.teams[0].role = 'viewer';
    act(() => root.render(<ProjectShow {...project} />));
    expect(button('Rename')).toBeUndefined();
    expect(button('Add sites')).toBeUndefined();
    expect(text()).not.toMatch(/Create|Add a server/);
});

it('counts the sites of a large project and shows all its servers when asked', () => {
    const servers = Array.from({ length: 14 }, (_, i) => ({ ...project.servers[0], id: 'w' + i, name: 'web-' + i }));
    act(() => root.render(<ProjectShow {...project} servers={servers} sites={null} />));
    const list = document.querySelector('[aria-label="Servers"]')!;
    const shown = list.querySelectorAll('a[href^="/servers/w"]').length;
    expect(shown).toBeLessThan(14);
    expect(text()).toContain('See all sites');
    click('Show all 14 servers');
    expect(list.querySelectorAll('a[href^="/servers/w"]')).toHaveLength(14);
});

it('puts a site beside its database and names the server that keeps it', () => {
    const [server] = project.servers;
    const [one] = project.sites!;
    const keeper: ProjectShowPageProps['servers'][0] = {
        ...server,
        id: 'd1',
        name: 'db-1',
        role: 'database',
        sites: 0,
        databases: [{ kind: 'postgresql', version: '18', count: 1, bytes: 4.6e9 }],
    };
    const link: ProjectShowPageProps['links'][0] = {
        server_id: 'w1',
        database_server_id: 'd1',
        state: 'works',
        network: 'public',
        sites: 1,
        up: 1,
        down: 0,
    };
    const page = (bytes: number | null) => (
        <ProjectShow
            {...project}
            servers={[{ ...server, role: 'app' }, keeper]}
            links={[link]}
            sites={[{ ...one, database: { ...one.database!, server_id: 'd1', bytes } }]}
        />
    );
    act(() => root.render(page(4.6e9)));
    expect(text()).toContain('Everything works.');
    expect(text()).toContain('Encrypted');
    const card = document.querySelector('[aria-label="db-1"]')!;
    expect(card.querySelector('li a')!.getAttribute('href')).toBe('/sites/s1/database');
    expect(card.querySelector('li')!.textContent).toBe('blogPostgreSQL 184.6\u00a0GB');
    act(() => root.render(page(null)));
    expect(card.querySelector('li')!.textContent).toBe('blogPostgreSQL 18');
});

it('keeps the project in the links of a filtered overview', () => {
    const all = () =>
        document.querySelector('[aria-labelledby="servers-title"] a[href^="/servers"]:not([href*="/servers/"])');
    act(() => root.render(overview));
    expect(all()?.getAttribute('href')).toBe('/servers');
    props.project = { id: '1', name: 'Shop' };
    act(() => root.render(<Overview {...overview.props} project={props.project} />));
    expect(all()?.getAttribute('href')).toBe('/servers?project=1');
});

it('lists the projects in two lines each on a phone', () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.stubGlobal('matchMedia', () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
    const root = createRoot(document.body.appendChild(document.createElement('div')));
    const row = { id: '1', name: 'Shop', sites: 4, sites_down: 1, databases: 2, status_page: null };
    act(() => root.render(<ProjectsIndex can_manage rows={[{ ...row, servers: [] }]} />));
    const line = document.querySelector('li')!;
    expect(line.querySelector('a')!.getAttribute('href')).toBe('/projects/1');
    expect(line.textContent).toBe('Shop1 down4 sites · 0 servers · 2 databases');
    act(() => root.unmount());
    vi.unstubAllGlobals();
});

it('shows the whole name of two servers that begin alike', () => {
    const names = ['clients-legacy-frankfurt-production-1', 'clients-legacy-frankfurt-production-2'];
    const row = { id: '1', name: 'Shop', sites: 4, sites_down: 0, databases: 2, status_page: null };
    const servers = names.map((name) => ({ id: name, name, role: 'app_database' as const }));
    act(() => root.render(<ProjectsIndex can_manage rows={[{ ...row, servers }]} />));
    for (const name of names) expect(cuts(name)).toEqual([]);
});
