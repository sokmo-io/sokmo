// @vitest-environment happy-dom
import { router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import Overview from '@/pages/Overview';
import Servers from '@/pages/Servers/Index';
import Create from '@/pages/Servers/Create';
import type { ServerSummary } from '@/types/models';
import { MobileNavigation } from './MobileNavigation';
import { ProjectSwitcher } from './ProjectSwitcher';

const props = vi.hoisted(() => ({
    team: { id: 'a', name: 'Team' },
    teams: [{ id: 'a', name: 'Team', role: 'admin' }],
    projects: [
        { id: '1', name: 'Shop' },
        { id: '2', name: 'Blog' },
    ],
    current_project: null as string | null,
    servers: [],
    counts: {
        sites_down: 0,
        sites_deploying: 0,
        sites_up: 0,
        sites_waiting: 0,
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
            servers_failed: 0,
            servers_provisioning: 0,
        },
    },
}));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    usePage: () => ({ props, component: 'Overview', url: '/' }),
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
    props.current_project = null;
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
const overview = (
    <Overview
        servers={servers}
        sites={[]}
        check_rounds={[]}
        diary={[]}
        deploys_per_day={[]}
        summary={{
            sites_up: 0,
            sites_total: 0,
            servers_total: 7,
            servers_provisioning: 0,
            deploys_today: 0,
            rollbacks_today: 0,
        }}
    />
);
const add = <Create postgres_default={18} postgres_versions={[18]} />;

it('switches to a project or all projects and preselects the current project when adding a server', () => {
    props.current_project = '2';
    const put = vi.spyOn(router, 'put').mockImplementation(() => {});
    act(() =>
        root.render(
            <>
                <ProjectSwitcher />
                {add}
            </>,
        ),
    );
    const toggle = document.querySelector<HTMLButtonElement>('button[aria-expanded]')!;
    act(() => toggle.click());
    const options = Array.from(document.querySelectorAll<HTMLButtonElement>('[aria-label="Projects"] button'));
    expect(options.map((option) => option.textContent)).toEqual(['All projects', 'Shop', 'Blog']);
    expect(options.map((option) => option.getAttribute('aria-current'))).toEqual([null, null, 'true']);
    expect(document.querySelector<HTMLSelectElement>('[name="project_id"]')?.value).toBe('2');
    for (const [option, id] of [
        [options[1], '1'],
        [options[0], null],
    ] as const) {
        act(() => option.click());
        expect(put).toHaveBeenLastCalledWith('/project-switch', { project_id: id }, expect.anything());
    }
});
it('hides the switch, project choice and headings with one project', () => {
    props.projects = props.projects.slice(0, 1);
    act(() =>
        root.render(
            <>
                <ProjectSwitcher />
                {add}
                <Servers servers={servers} sites={[]} />
                {overview}
            </>,
        ),
    );
    expect(document.querySelector('button[aria-expanded],[name="project_id"]')).toBeNull();
    expect(document.body.textContent).not.toContain('Shop');
});
it('takes the six most urgent before grouping on the overview and groups all servers on Servers', () => {
    for (const page of [overview, <Servers key="all" servers={servers} sites={[]} />]) {
        act(() => root.render(page));
        const section = document.querySelector('[aria-labelledby="servers-title"]')!;
        expect(
            Array.from(section.querySelectorAll('h3'), (h) => h.textContent).filter(
                (t) => t === 'Blog' || t === 'Shop',
            ),
        ).toEqual(['Blog', 'Shop']);
        expect(section.querySelector('[href="/servers/6"]')).not.toBeNull();
        expect(!!section.querySelector('[href="/servers/5"]')).toBe(page !== overview);
    }
    props.current_project = '1';
    act(() => root.render(<Servers servers={servers.filter((s) => s.project_id === '1')} sites={[]} />));
    expect(Array.from(document.querySelectorAll('h3'), (h) => h.textContent)).not.toContain('Shop');
    expect(document.querySelector('#servers-title')?.textContent).toContain('Shop');
});

it('keeps another project’s warning on the phone and puts the switch in More', () => {
    props.current_project = '2';
    act(() => root.render(<MobileNavigation />));
    expect(document.querySelector('[href="/sites"]')?.getAttribute('aria-label')).toContain('1 site down');
    act(() => document.querySelector<HTMLButtonElement>('nav button')!.click());
    const toggles = Array.from(document.querySelectorAll('dialog button[aria-expanded]'), (b) => b.textContent);
    expect(toggles).toContain('Blog, switch project');
    expect(document.querySelector('dialog [href="/projects"]')).not.toBeNull();
});
