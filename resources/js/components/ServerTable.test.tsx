// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import Servers from '@/pages/Servers/Index';
import type { ServerSummary, SiteUnit } from '@/types/models';
import type { ServersIndexPageProps } from '@/types/pages';

const reload = vi.hoisted(() => vi.fn());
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
    usePoll: (interval: number, ask: () => object, options: { background: string }) => {
        let timer: ReturnType<typeof setInterval>;
        return {
            start: () => (timer = setInterval(() => reload(ask(), options.background), interval)),
            stop: () => clearInterval(timer),
        };
    },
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
    vi.useRealTimers();
    reload.mockReset();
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
    expect(text).toContain('2 / 4 GB');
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

const site = (n: number, more: Partial<SiteUnit> = {}): SiteUnit => ({
    id: `s${n}`,
    server_id: 'w1',
    name: `site-${n}`,
    domain: `site-${n}.example.com`,
    runtime: 'go',
    status: 'up',
    response_ms: 20,
    ...more,
});
/** In one project, so without the names of projects between them. */
const cards = (servers: ServerSummary[], sites: SiteUnit[] = []) =>
    show(servers, { site_counts: undefined, sites, project: { id: 'p1', name: 'Shop' } });
const text = () => document.body.textContent!.replace(/\s/g, ' ');

it('keeps asking about checks every 15 seconds after setup and pauses in the background', () => {
    vi.useFakeTimers();
    const wait = (seconds: number) => act(() => void vi.advanceTimersByTime(seconds * 1000));
    cards([server(1, { status: 'provisioning' })]);
    wait(4);
    expect(reload).toHaveBeenCalledTimes(1);

    reload.mockClear();
    cards([server(1)], [site(1)]);
    wait(14);
    expect(reload).not.toHaveBeenCalled();
    wait(1);
    expect(reload).toHaveBeenCalledTimes(1);
    expect(reload).toHaveBeenCalledWith(
        expect.objectContaining({
            only: ['sites', 'sites_total', 'read_at', 'servers', 'project', 'site_counts', 'fleet'],
        }),
        'pause',
    );
    expect(text()).not.toContain('Not checked');
    reload.mockImplementationOnce(() => cards([server(1)], [site(1, { status: 'unchecked' })]));
    wait(15);
    expect(reload).toHaveBeenCalledTimes(2);
    expect(text()).toContain('Not checked');
});

it('gives one server the whole width, with its sites by name and the ones with a problem first', () => {
    cards(
        [server(1)],
        [1, 2, 3, 4, 5, 6].map((n) => site(n, n === 6 ? { status: 'down' } : {})),
    );
    expect(document.querySelector('h2')?.textContent).toBe('web-01');
    expect(text()).not.toContain('Problems first');
    expect(text()).toContain('2 of 4 GB');
    expect(all('li a').map((link) => /site-\d/.exec(link.textContent!)?.[0])).toEqual([
        'site-6',
        'site-1',
        'site-2',
        'site-3',
    ]);
    expect(text()).toContain('See all 6 sites');
});

it('says on one server that it does not answer, instead of old levels', () => {
    cards([server(1, { unreachable_since: '2026-12-23T00:00:00Z', metrics_error: 'The connection timed out' })]);
    expect(text()).toContain('The connection timed out');
    expect(all('[role=meter]')).toHaveLength(0);
});

it('puts a heading over the cards only when there are enough to need one', () => {
    cards(many(4));
    expect(text()).not.toContain('Problems first');
    cards(many(5));
    expect(text()).toContain('Problems first');
});

it('keeps the setup of the only server on its card', () => {
    cards([server(1, { status: 'provisioning', provision_step: 3 })]);
    expect(text()).toContain('Setting up');
});

it('has rows of two lines on a phone, and says no measurement at most once in each', () => {
    vi.stubGlobal('matchMedia', () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
    const silent = { cpu_percent: null, mem_used_percent: null, disk_used_percent: null };
    const text = (name: string) => all('li').find((row) => row.textContent?.includes(name))!.textContent;
    show([...many(13), server(20, silent)]);
    expect(all('table')).toHaveLength(0);
    expect(all('[data-row]')).toHaveLength(14);
    expect(text('web-01')).toMatch(/2 down · 3 sites.*CPU 10.?%.*Mem 50.?%.*Disk 25.?%/);
    expect(text('web-20')).toContain('Not measured yet');
    show([server(1), server(2, silent)], { site_counts: undefined, sites: [] });
    expect(all('[data-row]')).toHaveLength(2);
});
