// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import Overview from '@/pages/Overview';
import { cuts } from '@/lib/cutTesting';
import type { ServerSummary, SiteRow } from '@/types/models';
import type { MapServer, OverviewPageProps, OverviewTrouble, SiteStates } from '@/types/pages';
import { barStarts } from './overview/StateCard';

const page = vi.hoisted(() => ({
    url: '/',
    component: 'Overview',
    props: { teams: [] as object[], team: { id: 't' }, first_run: undefined as object | undefined },
}));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    usePage: () => page,
    usePoll: () => ({ start: vi.fn(), stop: vi.fn() }),
}));

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    page.props.teams = [{ id: 't', name: 'Acme', role: 'admin' }];
    page.props.first_run = undefined;
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});

const none: SiteStates = { down: 0, slow: 0, deploying: 0, unchecked: 0, waiting: 0, up: 0 };
const mapServer = (name: string, states: Partial<SiteStates>): MapServer => {
    const all = { ...none, ...states };
    return {
        id: name,
        name,
        status: 'ready',
        states: all,
        failing: all.down,
        sites: (['down', 'slow', 'deploying', 'waiting', 'up'] as const).flatMap((state) =>
            Array.from({ length: all[state] }, (_, n) => ({
                id: `${name}-${state}-${n}`,
                name: `${state}-${n}`,
                state,
            })),
        ),
    };
};
const down = (n: number): OverviewTrouble => ({
    kind: 'site',
    id: `s${n}`,
    name: `site-${n}`,
    server_name: 'web-1',
    problem: 'down',
    since: '2026-12-22T12:00:00Z',
    after_deploy: false,
    status_code: 500,
});
const large: OverviewPageProps = {
    summary: {
        sites: { down: 7, slow: 10, deploying: 5, unchecked: 0, waiting: 7, up: 371 },
        servers: { total: 20, waiting: 0, unreachable: 0, failed: 0, stopped: 0 },
        last_check_seconds: 20,
    },
    troubles: Array.from({ length: 7 }, (_, n) => down(n)),
    troubles_total: 7,
    usage: [],
    map: {
        servers: [mapServer('web-1', { down: 3, up: 45 }), mapServer('web-2', { slow: 6, up: 20 })],
        rest: { servers: 18, states: { ...none, up: 326 }, unsettled: false },
    },
    sites: [],
    servers: [],
    diary: [],
    deploys_per_day: Array.from({ length: 14 }, (_, n) => ({
        date: `2026-12-${10 + n}`,
        succeeded: 20,
        went_back: n === 13 ? 2 : 0,
        failed: 0,
    })),
    answer_times: {
        typical: 100,
        points: Array.from({ length: 30 }, (_, n) => ({
            at: `2026-12-22T12:${String(n * 2).padStart(2, '0')}:00Z`,
            typical: n === 4 ? null : 100,
            slowest: n === 4 ? null : 180,
            checks: n === 4 ? 0 : 400,
            failed: 0,
        })),
    },
};
const show = (props: OverviewPageProps) => act(() => root.render(<Overview {...props} />));
const text = () => document.body.textContent ?? '';
const section = (id: string) => document.querySelector(`[aria-labelledby="${id}"]`);
const hrefs = (scope: ParentNode | null) => Array.from(scope!.querySelectorAll('a'), (a) => a.getAttribute('href'));

it('says once how many sites are down and links each state to its list', () => {
    show(large);
    expect(document.querySelector('[role=status]')?.textContent).toBe('7 of 400 sites are down');
    expect(text().match(/are down/g)).toHaveLength(1);
    expect(hrefs(document.querySelector('[aria-label="Sites by state"]'))).toEqual(
        ['down', 'slow', 'deploying', 'waiting', 'up'].map((state) => `/sites?status=${state}`),
    );
    expect(text()).not.toMatch(/p50|p95|\/up|Fleet/);
});

it('keeps one site of 400 to see in the bar', () => {
    const starts = barStarts({ ...none, down: 1, up: 399 });
    expect(starts.up).toBeGreaterThan(1.9);
    expect(barStarts({ ...none, up: 3 }).up).toBe(0);
});

it('shows five lines, then the rest in place, and moves the focus to the first new one', () => {
    show(large);
    const look = section('look-title')!;
    expect(look.querySelectorAll('li')).toHaveLength(5);
    expect(look.textContent).toContain('site-5 is down · site-6 is down');
    const more = Array.from(look.querySelectorAll('button')).find((button) => button.textContent === 'Show 2 more')!;
    act(() => more.click());
    expect(look.querySelectorAll('li')).toHaveLength(7);
    expect(document.activeElement?.getAttribute('href')).toBe('/sites/s5');
    show({ ...large, troubles_total: 30 });
    expect(hrefs(look).at(-1)).toBe('/sites?status=problem');
});

it('gives each server one tab stop, and the arrow keys move over its sites', () => {
    show(large);
    const servers = section('servers-title')!;
    const [first, second] = servers.querySelectorAll('[role=group]');
    expect(first.querySelectorAll('a')).toHaveLength(48);
    expect(servers.querySelectorAll('[role=group] a[tabindex="0"]')).toHaveLength(2);
    expect(first.getAttribute('aria-label')).toContain('3 down, 45 up');
    expect(second.querySelector('a')?.getAttribute('data-state')).toBe('slow');
    const [one, two] = first.querySelectorAll<HTMLElement>('a');
    act(() => one.focus());
    act(() => void one.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true })));
    expect(document.activeElement).toBe(two);
    expect(two.getAttribute('aria-label')).toBe('down-1, down');
    expect(servers.textContent).toContain('18 more servers326 sites, all up');
});

it('rings a mark once when its state changes, and none on the first visit', () => {
    show(large);
    expect(document.querySelector('.ui-changed')).toBeNull();
    const [first, ...others] = large.map.servers;
    const sites = first.sites.map((site, n) => (n === 3 ? { ...site, state: 'down' as const } : site));
    show({ ...large, map: { ...large.map, servers: [{ ...first, sites }, ...others] } });
    expect(document.querySelectorAll('.ui-changed')).toHaveLength(1);
});

it('is calm when everything is up', () => {
    show({
        ...large,
        summary: { ...large.summary, sites: { ...none, up: 400 } },
        troubles: [],
        troubles_total: 0,
        went_back: { deployment_id: 'd1', site: 'shop', at: '2026-12-22T12:00:00Z' },
    });
    expect(text()).toContain('Everything is up');
    expect(section('look-title')).toBeNull();
    expect(document.querySelector('[aria-label="Sites by state"]')).toBeNull();
    expect(hrefs(document.body)).toContain('/deployments/d1');
});

const site: SiteRow = {
    id: 's1',
    name: 'shop',
    domain: 'shop.example.com',
    runtime: 'rust',
    project_id: 'p1',
    server_id: 'web',
    server_name: 'web',
    repository: 'acme/shop',
    status: 'up',
};
const server: ServerSummary = {
    id: 'web',
    name: 'web',
    role: 'app_database',
    status: 'ready',
    provider: 'custom',
    ip_address: '192.0.2.1',
    size_label: null,
    provision_step: 8,
    disk_used_percent: 91,
    disk_bytes: [146e9, 160e9],
};

it('shows a small team its sites and how full the server is, without a map or a bar', () => {
    show({
        ...large,
        summary: { ...large.summary, sites: { ...none, up: 1 }, servers: { ...large.summary.servers, total: 1 } },
        troubles: [{ kind: 'alerts', server_id: 'web', server_name: 'web', alerts: ['Disk', 'Memory'] }],
        troubles_total: 1,
        map: { servers: [{ ...mapServer('web', { up: 1 }), open_alerts: ['Disk', 'Memory'] }], rest: null },
        sites: [site],
        servers: [server],
    });
    expect(text()).toContain('1 site on 1 server');
    expect(section('sites-title')?.textContent).toContain('shop.example.com');
    expect(document.querySelector('[aria-label="Servers"]')?.textContent).toContain('2 alerts');
    expect(section('look-title')?.textContent).toContain('web has open alertsDisk, Memory');
    expect(document.querySelector('[role=group]')).toBeNull();
    expect(text()).not.toMatch(/Show all|by state/);
});

it('has no button a viewer cannot use, and says so when there was no deploy', () => {
    page.props.teams = [{ id: 't', name: 'Acme', role: 'viewer' }];
    show({ ...large, deploys_per_day: large.deploys_per_day.map((day) => ({ ...day, succeeded: 0, went_back: 0 })) });
    expect(text()).not.toContain('New site');
    expect(text()).toContain('No deploy in the last 14 days.');
});

it('marks every server on the way to full and names the fullest', () => {
    const usage = Array.from({ length: 20 }, (_, n) => ({
        id: `w${n}`,
        name: `web-${n}`,
        cpu: 20 + n,
        memory: n === 0 ? null : 40,
        disk: n === 7 ? 94 : 30,
    }));
    show({ ...large, usage });
    const card = section('usage-title')!;
    expect(card.textContent).toContain('1 above 80%of 20 servers');
    expect(card.textContent).toContain('CPUweb-1939%');
    expect(card.textContent).toContain('Diskweb-794%');
    expect(card.querySelectorAll('span[style]')).toHaveLength(59);
    show({ ...large, usage: usage.map((server) => ({ ...server, disk: 30 })) });
    expect(section('usage-title')?.textContent).toContain('All have room');
    show(large);
    expect(section('usage-title')).toBeNull();
});

it('names a server in trouble above the first steps, and a failed setup only once', () => {
    const run = (state: string) => ({
        hidden: false,
        next: 'server',
        managers: [],
        steps: [
            { key: 'server', id: 'w', state, optional: false, allowed: true, started: false },
            { key: 'site', id: 's9', state, optional: false, allowed: true, started: false },
        ],
    });
    const failed: OverviewTrouble = { kind: 'setup_failed', server_id: 'w', server_name: 'web-1', step: 2 };
    const site = { ...down(9), problem: 'setup_failed' } as OverviewTrouble;
    const first = { ...large, sites: [], troubles: [down(1), failed], troubles_total: 2 };

    page.props.first_run = run('done');
    show(first);
    const look = section('look-title')!;
    expect(look.querySelectorAll('li')).toHaveLength(2);
    const steps = section('first-run-title')!;
    expect(look.compareDocumentPosition(steps) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

    page.props.first_run = run('failed');
    show({ ...first });
    expect(section('look-title')!.querySelectorAll('li')).toHaveLength(1);
    // Of two servers that failed, the steps name one.
    show({ ...first, troubles: [failed, { ...failed, server_id: 'x', server_name: 'web-2' }] });
    expect(section('look-title')!.textContent).toContain('web-2');
    expect(section('look-title')!.textContent).not.toContain('web-1');
    show({ ...first, troubles: [failed, site], troubles_total: 2 });
    expect(section('look-title')).toBeNull();
    expect(section('first-run-title')).not.toBeNull();
});

it('names an unknown server on the map even when it has healthy sites', () => {
    const host: MapServer = { ...mapServer('future', { up: 1 }), status: 'unknown' };
    show({ ...large, map: { servers: [host, ...large.map.servers], rest: null } });
    expect(text()).toContain('Unknown');
});

it('shows the whole name of two servers that begin alike', () => {
    const names = ['clients-legacy-frankfurt-production-1', 'clients-legacy-frankfurt-production-2'];
    show({ ...large, map: { servers: names.map((name) => mapServer(name, { up: 1 })), rest: null } });
    for (const name of names) expect(cuts(name)).toEqual([]);
});
