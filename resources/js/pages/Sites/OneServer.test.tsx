// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { renderToStaticMarkup as render } from 'react-dom/server';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import type { SiteRow } from '@/types/models';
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
    useForm: (data: object) => ({ data: { ...data, repository: 'acme/shop', branch: 'main' }, errors: {} }),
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
