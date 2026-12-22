// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import Servers from '@/pages/Servers/Index';
import type { ServerSummary } from '@/types/models';
import type { ServersIndexPageProps } from '@/types/pages';

const props = vi.hoisted(() => ({
    team: { id: 'a', name: 'Team' },
    teams: [{ id: 'a', name: 'Team', role: 'admin' }],
    projects: [
        { id: 'p1', name: 'Shop' },
        { id: 'p2', name: 'Blog' },
    ],
}));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    usePage: () => ({ props, component: 'Servers/Index', url: '/servers' }),
    usePoll: () => ({ start: vi.fn(), stop: vi.fn() }),
}));

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    props.teams[0]!.role = 'admin';
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    window.localStorage.clear();
    window.history.replaceState(null, '', '/');
    vi.unstubAllGlobals();
});

const GB = 1000 ** 3;
const GiB = 1024 ** 3;
const server = (n: number, more: Partial<ServerSummary> = {}): ServerSummary => ({
    id: `w${n}`,
    name: `web-${String(n).padStart(2, '0')}`,
    project_id: n % 2 ? 'p1' : 'p2',
    role: 'app',
    ip_address: `203.0.113.${n}`,
    size_label: null,
    status: 'ready',
    provision_step: 8,
    provider: 'hetzner',
    cpu_percent: 10,
    mem_used_percent: 50,
    mem_bytes: [2 * GiB, 4 * GiB],
    disk_used_percent: 25,
    disk_bytes: [10 * GB, 40 * GB],
    ...more,
});
const many = (count: number) => Array.from({ length: count }, (_, n) => server(n));

function show(servers: ServerSummary[], more: Partial<ServersIndexPageProps> = {}) {
    const counts = Object.fromEntries(servers.map(({ id }) => [id, { total: 3, down: id === 'w1' ? 2 : 0 }]));
    act(() => root.render(<Servers servers={servers} project={null} site_counts={counts} {...more} />));
}
const all = <T extends Element = HTMLElement>(selector: string) => [...document.querySelectorAll<T>(selector)];
const names = () => all('tbody tr').map((row) => /web-\d\d/.exec(row.textContent ?? '')?.[0]);

it('is a table from 13 servers and cards before that', () => {
    show(many(12), { site_counts: undefined, sites: [] });
    expect(all('table')).toHaveLength(0);
    show(many(13));
    expect(names()).toHaveLength(13);
});

it('says the real sizes and links to the sites that are down', () => {
    show(many(13));
    const row = all('tbody tr').find((line) => line.textContent?.includes('web-01'))!;
    const text = row.textContent!.replace(/\s/g, ' ');
    expect(text).toContain('2 / 4 GiB');
    expect(text).toContain('10 / 40 GB');
    expect([...row.querySelectorAll('a')].some((link) => link.textContent?.includes('2 down'))).toBe(true);
});

it('finds a server by name or address', () => {
    show(many(20));
    const input = document.querySelector<HTMLInputElement>('input[type=search]')!;
    act(() => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, '113.17');
        input.dispatchEvent(new Event('input', { bubbles: true }));
    });
    expect(names()).toEqual(['web-17']);
});

it('shows the servers that a link asks for', () => {
    window.history.replaceState(null, '', '/servers?status=restart');
    show(many(20).map((each, n) => ({ ...each, reboot_required: n === 4 || n === 9 })));
    expect(names()).toEqual(['web-04', 'web-09']);
});

it('offers a viewer nothing to add or move', () => {
    props.teams[0]!.role = 'viewer';
    show(many(20));
    expect(all('button, a').some((each) => /Add a server|^Select$/.test(each.textContent ?? ''))).toBe(false);
});
