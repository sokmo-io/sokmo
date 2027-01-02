// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { renderToStaticMarkup as render } from 'react-dom/server';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { picker } from '@/components/pickerTesting';
import type { ServerOption, SiteRow } from '@/types/models';
import type { SiteCreatePageProps } from '@/types/pages';
import Create from './Create';
import Sites from './Index';

const page = vi.hoisted(() => ({
    url: '/sites',
    component: 'Sites/Index',
    props: {
        team: { id: 'team', name: 'Team' },
        teams: [{ id: 'team', name: 'Team', role: 'viewer' }],
        projects: [{ id: 'shop', name: 'Shop' }],
    },
}));

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    usePage: () => page,
    usePoll: () => ({ start: vi.fn(), stop: vi.fn() }),
    useForm: (data: object) => ({
        data: { ...data, repository: 'acme/shop', branch: 'main' },
        errors: {},
        clearErrors: vi.fn(),
    }),
}));
vi.mock('@/components/SiteSource', async (original) => ({
    ...(await original<typeof import('@/components/SiteSource')>()),
    useLookup: () => ({}),
}));

const server = {
    id: 'one',
    name: 'web-1',
    ip_address: '192.0.2.1',
    project_id: 'shop',
    status: 'ready' as const,
    runs_panel: true,
};

let root: Root;
beforeEach(() => {
    root = createRoot(document.body.appendChild(document.createElement('div')));
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    page.url = '/sites';
    page.props.projects = [{ id: 'shop', name: 'Shop' }];
});

afterEach(() => {
    act(() => root.unmount());
    vi.unstubAllGlobals();
    document.body.replaceChildren();
});

it.each([390, 1440].flatMap((width) => [1, 10, 400].map((count) => [width, count])))(
    'gives a viewer one server health link at %i px with %i sites',
    (width, count) => {
        vi.stubGlobal('matchMedia', (query: string) => ({
            matches: width >= Number(/min-width: (\d+)/.exec(query)?.[1]),
            addEventListener() {},
            removeEventListener() {},
        }));
        const sites = Array.from({ length: count }, (_, n): SiteRow => ({
            id: String(n),
            name: 'shop-' + n,
            domain: 'shop-' + n + '.example.com',
            runtime: 'rust',
            repository: 'acme/shop',
            status: 'up',
            server_id: server.id,
            server_name: server.name,
            project_id: server.project_id,
        }));
        const links = () => [...document.querySelectorAll('a[href="/servers/one"]')];
        act(() => root.render(<Sites sites={sites} panel_server={server} />));
        expect(links().map((link) => link.textContent)).toEqual(['web-1Works']);
        expect(document.body.textContent).not.toContain('Create a site');
        act(() => root.render(<Sites sites={sites} panel_server={null} />));
        expect(document.body.textContent).not.toContain('Works');
        expect(links()[0]?.textContent).toBe('web-1');
    },
);

it('reports a server that does not answer even when the list is empty', () => {
    const silent = { ...server, unreachable_since: '2026-12-30T00:00:00Z' };
    expect(render(<Sites sites={[]} panel_server={silent} />)).toContain('Does not answer');
});

function createSite(servers: ServerOption[], hosts?: SiteCreatePageProps['database_servers']) {
    act(() =>
        root.render(
            <Create
                servers={servers}
                database_servers={hosts}
                github_connected
                site_names={[]}
                reserved_slugs={[]}
                reserved_names={[]}
                php={{ suggested: '8.5', choices: [] }}
            />,
        ),
    );
}

function expectSilent(label: string, name: string) {
    act(() => picker(label).click());
    const row = document.querySelector('[role="option"][aria-disabled="true"]');
    expect(row?.textContent).toContain(name);
    expect(row?.textContent).toContain('Sokmo cannot reach it now');
}

it.each([390, 1440].flatMap((width) => [1, 10, 400].map((count) => [width, count])))(
    'asks to try again when the only server is silent at %i px with %i sites',
    (width, sites) => {
        vi.stubGlobal('innerWidth', width);
        page.url = sites === 1 ? '/sites/create?server=one' : '/sites/create';
        createSite([{ ...server, sites, unreachable: true }]);
        expect(document.body.textContent).toContain('web-1 does not answer now. Try again when it does.');
        expect(picker('Server').textContent).toContain('Pick a ready server');
        expectSilent('Server', server.name);
    },
);

it('chooses an unmeasured server beside a silent one and offers both once it answers', () => {
    const other = { ...server, id: 'two', name: 'web-2', sites: 0 };
    createSite([{ ...server, sites: 10, unreachable: true }, other]);
    expect(picker('Server').title).toBe(other.name);
    expectSilent('Server', server.name);
    createSite([{ ...server, sites: 10, unreachable: false }, other]);
    expect(document.querySelectorAll('[role="option"]')).toHaveLength(2);
    expect(document.querySelector('[role="option"][aria-disabled="true"]')).toBeNull();
});

it('does not choose a silent database server from a link or a pairing', () => {
    page.url = '/sites/create?database_server=db';
    const app = { ...server, role: 'app' as const, database_server_id: 'db' };
    const host = { id: 'db', name: 'data', project_id: 'shop', unreachable: true };
    createSite([app], [host]);
    expect(document.body.textContent).toContain('data does not answer now. Try again when it does.');
    expect(picker('Database server').title).toBe('');
    expect(document.body.textContent).not.toContain('Memory of data');
    // Only the one of a link is waited for.
    page.url = '/sites/create';
    createSite([app], [host, { id: 'other', name: 'other', project_id: 'shop' }]);
    expect(picker('Database server').title).toBe('other');
    expectSilent('Database server', host.name);
});

it('asks only with several projects and prefers the address over the server project', () => {
    page.url = '/sites/create';
    const form = () =>
        render(
            <Create
                servers={[server]}
                github_connected
                site_names={[]}
                reserved_slugs={[]}
                reserved_names={[]}
                php={{ suggested: '8.5', choices: [] }}
            />,
        );
    const one = form();
    expect(one).toContain('Site details');
    expect(one).not.toMatch(/role="combobox"[^>]*title="(Shop|web-1)"/);
    page.props.projects.push({ id: 'blog', name: 'Blog' });
    expect(form()).toMatch(/role="combobox"[^>]*title="Shop"/);
    page.url += '?project=blog';
    expect(form()).toMatch(/role="combobox"[^>]*title="Blog"/);
});
