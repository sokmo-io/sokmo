// @vitest-environment happy-dom
import { router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { useSitesPoll } from '@/hooks/useSitesPoll';
import { useSiteSwitcher } from '@/hooks/useSiteSwitcher';
import { loadSearchIndex, startSearchIndex } from '@/lib/searchIndex';
import { markPoll } from '@/lib/shownTeam';
import type { PaletteIndex, PaletteSite } from '@/types/shared';

import { CommandPalette, openPalette } from './CommandPalette';
import { CrumbSwitcher } from './CrumbSwitcher';
import { Pulse } from './Pulse';
import { pick as pickOption, picker } from './pickerTesting';
import { SitePicker } from './SitePicker';

const search = vi.hoisted(() => vi.fn());
const poll = vi.hoisted(() => ({ ask: null as null | (() => { only: string[]; headers?: object }) }));
const page = vi.hoisted(() => ({
    url: '/projects',
    component: 'Projects/Index',
    props: {} as Record<string, unknown>,
}));
vi.mock('@/lib/panelHttp', async (original) => ({
    ...(await original<typeof import('@/lib/panelHttp')>()),
    panelJson: search,
}));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    usePage: () => page,
    usePoll: (_interval: number, ask: () => { only: string[] }) => {
        poll.ask = ask;
        return { start: () => {}, stop: () => {} };
    },
}));

const site = (id: string, more: Partial<PaletteSite> = {}): PaletteSite => ({
    id,
    name: id,
    domain: `${id}.example.com`,
    runtime: 'rust',
    status: 'up',
    server_id: 'web-1',
    ...more,
});
const answer: PaletteIndex = {
    team: 'acme',
    sites: [
        site('blog'),
        site('news', { status: 'deploying', server_id: 'web-2' }),
        site('shop', { status: 'down', server_id: 'web-2' }),
    ],
    servers: [
        { id: 'web-1', name: 'web-1', provider: 'custom', status: 'ready' },
        { id: 'web-2', name: 'web-2', provider: 'custom', status: 'ready', unreachable: true },
    ],
};

let root: Root;
let visit: ReturnType<typeof vi.spyOn>;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    search.mockReset().mockResolvedValue(answer);
    visit = vi.spyOn(router, 'visit').mockImplementation(() => {});
    page.props = {
        auth: { user: { name: 'Ada', email: 'ada@example.com' } },
        team: { id: 'acme', name: 'Acme' },
        teams: [{ id: 'acme', name: 'Acme', role: 'owner' }],
        fleet: {
            overall: 'failing',
            counts: {
                sites_up: 1,
                sites_down: 1,
                sites_deploying: 1,
                sites_waiting: 0,
                servers_total: 2,
                servers_waiting: 0,
                servers_failed: 0,
                servers_provisioning: 0,
                servers_unreachable: 1,
            },
        },
    };
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    startSearchIndex(null);
    document.body.replaceChildren();
    localStorage.clear();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

const text = () => document.body.textContent;
const input = () => document.querySelector('input')!;
const settle = () => act(async () => {});
function type(value: string) {
    act(() => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input(), value);
        input().dispatchEvent(new Event('input', { bubbles: true }));
    });
}
const key = (name: string) =>
    act(() => void input().dispatchEvent(new KeyboardEvent('keydown', { key: name, bubbles: true, cancelable: true })));
const rows = (group = document.body as Element) =>
    Array.from(group.querySelectorAll('[role=option]'), (row) => row.querySelector('[title]')?.textContent);
function openSearch() {
    act(() => root.render(<CommandPalette />));
    act(() => openPalette());
}

it('loads the sites when search opens, once, and lists what is down before unreachable servers and deploys', async () => {
    act(() => root.render(<CommandPalette />));
    expect(search).not.toHaveBeenCalled();
    act(() => openPalette());
    await settle();
    expect(search).toHaveBeenCalledTimes(1);
    const look = document.querySelector('[role=group][aria-labelledby$="Needs a look"]')!;
    const ids = Array.from(look.querySelectorAll('[role=option]'), (row) => row.getAttribute('data-command'));
    expect(ids).toEqual(['look-site-shop', 'look-server-web-2', 'look-site-news']);
    expect(look.textContent).toContain('down · web-2');

    await act(() => loadSearchIndex());
    expect(search).toHaveBeenCalledTimes(1);
});

it('keeps an Enter that came before the sites did, and opens the best match then', async () => {
    let arrive: (index: PaletteIndex) => void = () => {};
    search.mockReturnValue(new Promise((resolve) => (arrive = resolve)));
    openSearch();
    expect(text()).toContain('Loading sites and servers');
    expect(document.querySelector('[data-command="go-/sites"]')).not.toBeNull();
    type('shop');
    key('Enter');
    expect(visit).not.toHaveBeenCalled();
    await act(async () => arrive(answer));
    expect(visit).toHaveBeenCalledWith('/sites/shop');
});

it('says when the sites did not load, keeps the pages usable, and tries again', async () => {
    search.mockRejectedValueOnce(new Error('offline'));
    openSearch();
    await settle();
    expect(document.querySelector('[role=alert]')?.textContent).toContain('Couldn’t load your sites.');
    expect(document.querySelector('[data-command="go-/sites"]')).not.toBeNull();
    await act(async () => document.querySelector<HTMLButtonElement>('[role=alert] button')!.click());
    expect(document.querySelector('[role=alert]')).toBeNull();
    expect(document.querySelector('[data-command="site-blog"]')).not.toBeNull();
});

const commands = () =>
    Array.from(document.querySelectorAll('[role=option]'), (row) => row.getAttribute('data-command'));
const fleet = (count: number) =>
    search.mockResolvedValue({
        ...answer,
        sites: Array.from({ length: count }, (_, at) => site(`logistics-${at}`)),
    });

it.each([
    ['ssl', 'asks-site-domains', 'Sokmo gets and renews certificates by itself.'],
    ['certificates', 'asks-site-domains', 'Sokmo gets and renews certificates by itself.'],
    ['dns', 'asks-site-domains', 'A record'],
    ['cron', 'asks-site-processes'],
    ['worker', 'asks-site-queue'],
    ['logs', 'asks-site-logs'],
    ['error', 'asks-site-logs'],
    ['database', 'asks-site-database'],
    ['delete', 'asks-site-settings'],
    ['restart', 'asks-site-restart-web'],
    ['rollback', 'asks-site-rollback'],
    ['env', 'asks-site-env'],
    ['disk', 'health-web-1'],
    ['update', 'system-web-1'],
    ['firewall', 'go-/servers', 'firewall of each server'],
    ['password', 'change-password'],
    ['user', 'go-/settings/profile-settings'],
    ['invite', 'invite'],
    ['monitoring', 'go-/notifications'],
    ['2fa', 'go-/settings/security-settings'],
    ['token', 'go-/agents'],
    ['mcp', 'go-/agents'],
    ['bucket', 'go-/storage'],
    ['github', 'go-/github'],
    ['webhook', 'go-/github'],
    ['integrations', 'go-/connections'],
    ['integrations', 'go-/storage'],
    ['connections', 'go-/connections'],
])('leads from the everyday word “%s” to %s', async (word, first, help = '') => {
    fleet(400);
    openSearch();
    await settle();
    type(word);
    expect(commands()).toContain(first);
    // Not to 400 sites, and to no site whose name only looks like the word.
    expect(commands().length).toBeLessThan(12);
    expect(commands().filter((id) => id?.startsWith('site-'))).toEqual([]);
    expect(text()).toContain(help);
});

it.each([
    ['billing', 'Your server company sends the bill.'],
    ['mysql', 'when you create a site'],
    ['redis', 'Each site can have its own Redis'],
    ['node', 'Rust, Go and PHP'],
    ['ftp', 'With an SSH key'],
])('says in one line what there is instead of %s', async (word, line) => {
    openSearch();
    await settle();
    type(word);
    expect(text()).toContain(line);
    expect(text()).not.toContain('Nothing found');
});

it('finds no theme for “user”, no address for “php” and no theme for “ssh”', async () => {
    openSearch();
    await settle();
    for (const word of ['user', 'php', 'ssh']) {
        type(word);
        expect(commands().filter((id) => /^theme-|^copy-ip-/.test(id ?? ''))).toEqual([]);
    }
});

it('asks which site when there are many, and does it for the one that is chosen', async () => {
    fleet(400);
    openSearch();
    await settle();
    type('restart');
    key('Enter');
    expect(visit).not.toHaveBeenCalled();
    expect(input().placeholder).toBe('Which site?');
    expect(input().value).toBe('');
    type('tics-39');
    expect(rows()[0]).toBe('logistics-39');
    key('Enter');
    expect(visit).toHaveBeenCalledWith('/sites/logistics-39?confirm=restart-web');

    act(() => openPalette());
    type('restart');
    key('Enter');
    key('Backspace');
    expect(input().value).toBe('restart');
    type('restart logistics-7');
    key('Enter');
    expect(visit).toHaveBeenLastCalledWith('/sites/logistics-7?confirm=restart-web');
});

it('finds the PHP settings when only the sixth matching site runs PHP', async () => {
    const sites = Array.from({ length: 5 }, (_, at) => site(`shop-${at}`));
    sites.push(site('shop-5', { runtime: 'php' }));
    search.mockResolvedValue({ ...answer, sites });
    openSearch();
    await settle();
    type('php fpm shop');
    expect(rows()).toContain('PHP of shop-5');
    key('Enter');
    expect(visit).toHaveBeenCalledWith('/sites/shop-5/php');
});

it('names each site at once when there are only a few', async () => {
    openSearch();
    await settle();
    type('logs');
    expect(commands()).toEqual(expect.arrayContaining(['logs-blog', 'logs-news', 'logs-shop']));
    expect(commands().filter((id) => id?.startsWith('asks-'))).toEqual([]);
    type('logs shop');
    key('Enter');
    expect(visit).toHaveBeenCalledWith('/sites/shop/logs');
});

it('opens a page of a server by its words, and asks which server when there are many', async () => {
    const lists = { sites: true, databases: false, backups: true };
    const servers = Array.from({ length: 20 }, (_, at) => ({
        id: `web-${at}`,
        name: `web-${at}`,
        status: 'ready',
        lists,
    }));
    servers[7] = { ...servers[7], lists: { sites: false, databases: true, backups: false } };
    search.mockResolvedValue({ ...answer, servers });
    openSearch();
    await settle();
    type('server backups');
    expect(rows()[0]).toBe('Backups of…');
    expect(commands()[0]).toBe('asks-server-backups');
    key('Enter');
    expect(input().placeholder).toBe('Which server?');
    // One without backups has no such page.
    expect(rows()).not.toContain('web-7');
    type('web-3');
    key('Enter');
    expect(visit).toHaveBeenCalledWith('/servers/web-3/backups');

    act(() => openPalette());
    for (const [words, to] of [
        ['web-7 databases', '/servers/web-7/databases'],
        ['sites web-12', '/servers/web-12/sites'],
        ['web-12 settings', '/servers/web-12/settings'],
        ['shop deployments', '/sites/shop/deployments'],
        ['shop logs', '/sites/shop/logs'],
    ]) {
        type(words);
        key('Enter');
        expect(visit).toHaveBeenLastCalledWith(to);
        act(() => openPalette());
    }
    type('web-7 backups');
    expect(commands()).not.toContain('backups-web-7');
});

it('looks for a server called “server” before it takes the word for a kind', async () => {
    const lists = { sites: true, databases: false, backups: true };
    search.mockResolvedValue({
        ...answer,
        servers: [...answer.servers, { id: 'x', name: 'old-server', status: 'ready', lists }],
    });
    openSearch();
    await settle();
    type('server backups');
    expect(commands()).toContain('backups-x');
    expect(commands()).not.toContain('asks-server-backups');
});

it('offers a viewer only what a viewer may open', async () => {
    (page.props.teams as Array<{ role: string }>)[0].role = 'viewer';
    fleet(400);
    openSearch();
    await settle();
    for (const word of ['restart', 'rollback']) {
        type(word);
        expect(commands()).toEqual(['search-diary-for']);
    }
    type('invite');
    expect(commands()).toEqual(['go-/settings/team-settings']);
    type('delete');
    expect(commands()).toEqual(['asks-site-settings']);
});

it('forgives missing letters only in names', async () => {
    openSearch();
    await settle();
    type('shp');
    expect(commands()).toContain('site-shop');
});

it('shows nothing of another team when that answers', async () => {
    search.mockResolvedValue({ ...answer, team: 'other' });
    openSearch();
    await settle();
    expect(text()).toContain('You switched to another team in another tab.');
    expect(document.querySelector('[data-command^="site-"]')).toBeNull();
});

it('stays open while the page under it polls, and closes when a visit starts', async () => {
    openSearch();
    await settle();
    const start = (async: boolean) =>
        act(
            () =>
                void document.dispatchEvent(
                    new CustomEvent('inertia:start', { detail: { visit: { async, url: new URL('http://x/') } } }),
                ),
        );
    start(true);
    expect(document.querySelector('dialog[open]')).not.toBeNull();
    start(false);
    expect(document.querySelector('dialog[open]')).toBeNull();
});

function Crumb({ id, server }: { id: string; server: string }) {
    const switcher = useSiteSwitcher({ id, server_id: server }, 'logs');
    return switcher ? <CrumbSwitcher {...switcher} /> : null;
}

it('lists the sites of the same server first and always the current one', async () => {
    const many = Array.from({ length: 80 }, (_, at) =>
        site(`a${String(at).padStart(2, '0')}`, { server_id: at < 70 ? 'web-1' : 'web-2' }),
    );
    search.mockResolvedValue({ ...answer, sites: many });
    (page.props.fleet as { counts: { sites_up: number } }).counts.sites_up = 78;
    startSearchIndex('acme');
    act(() => root.render(<Crumb id="a75" server="web-2" />));
    act(() => document.querySelector('button')!.click());
    expect(document.querySelector('[role=status]')?.textContent).toContain('Loading sites');
    await settle();
    expect(rows().slice(0, 3)).toEqual(['a70', 'a71', 'a72']);
    expect(text()).toContain('On this server');
    expect(text()).toContain('30 more, type to find one');
    expect(document.querySelector('[aria-selected="true"]')?.textContent).toContain('a75');

    act(() => root.render(<Crumb id="a65" server="web-1" />));
    expect(rows()).toHaveLength(50);
    expect(document.querySelector('[aria-selected="true"]')?.textContent).toContain('a65');
});

it('shows what each site looks like, and cuts a long name in the middle', async () => {
    const name = 'acme-logistics-customer-portal-live';
    search.mockResolvedValue({ ...answer, sites: [site('a1'), site('a2', { name, status: 'down' })] });
    (page.props.fleet as { counts: { sites_up: number } }).counts.sites_up = 2;
    startSearchIndex('acme');
    act(() => root.render(<Crumb id="a1" server="web-1" />));
    act(() => document.querySelector('button')!.click());
    await settle();
    const long = [...document.querySelectorAll('[role=option]')].find((row) => row.textContent?.includes('…'))!;
    expect(long.textContent).toContain('acme-logisti…r-portal-live');
    expect(long.querySelector('[title]')?.getAttribute('title')).toBe(name);
    expect(long.querySelector('.bg-danger-muted')).not.toBeNull();
    type('customer');
    expect(document.querySelectorAll('[role=option]')).toHaveLength(1);
});

it('picks a site for a filter by typing, and all sites again', async () => {
    const pick = vi.fn();
    startSearchIndex('acme');
    const show = (chosen: PaletteSite | null) =>
        act(() => root.render(<SitePicker site={chosen} among={(one) => one.id !== 'news'} onPick={pick} />));
    show(null);
    act(() => picker('Site').click());
    await settle();
    expect(rows()).toEqual(['All sites', 'blog', 'shop']);
    type('sho');
    key('Enter');
    expect(pick).toHaveBeenLastCalledWith('shop');

    show(answer.sites[2]);
    expect(picker('Site').textContent).toBe('shop');
    pickOption('Site', 'All sites');
    expect(pick).toHaveBeenLastCalledWith(null);
});

it('draws a strip with one line per colour and says in words what it shows', () => {
    const at = Math.floor(Date.parse('2026-12-22T10:00:00Z') / 60_000);
    act(() => root.render(<Pulse strip={{ at, ms: [40, 60, null], codes: { 2: 502 } }} />));
    const strip = document.querySelector('svg')!;
    expect(strip.querySelectorAll('*')).toHaveLength(3);
    expect(strip.getAttribute('aria-label')).toBe(
        '2 of 3 recent health checks passed, 1 failed, typical response 50\u00a0ms, last answer 502.',
    );
});

function Poll() {
    useSitesPoll(true, 4000, ['fleet']);
    return null;
}

it('asks for what changed since the last answer, and for all sites when one is gone', () => {
    const reload = vi.spyOn(router, 'reload').mockImplementation(() => {});
    page.props = { sites: [{}, {}], sites_total: 2, read_at: '2026-12-22T10:00:00Z' };
    act(() => root.render(<Poll />));
    expect(poll.ask!()).toMatchObject({
        only: ['sites', 'sites_total', 'read_at', 'fleet'],
        headers: { 'X-Sokmo-Since': '2026-12-22T10:00:00Z' },
    });
    expect(reload).not.toHaveBeenCalled();
    page.props = { ...page.props, nights: { zone: 'Asia/Tokyo' } };
    act(() => root.render(<Poll />));
    expect(poll.ask!().headers).toEqual({
        'X-Sokmo-Since': '2026-12-22T10:00:00Z',
        'X-Sokmo-Zone': 'Asia/Tokyo',
    });
    page.props = { sites: [{}, {}], sites_total: 1, read_at: '2026-12-22T10:00:04Z' };
    act(() => root.render(<Poll />));
    expect(reload).toHaveBeenCalledWith({ only: ['sites', 'sites_total', 'read_at', 'fleet'], onBefore: markPoll });
});

it('opens a newer site from search but offers work only for its neighbour', async () => {
    search.mockResolvedValue({ ...answer, sites: [site('shop'), site('blog', { runtime: 'unknown' })] });
    openSearch();
    await settle();
    type('deploy blog');
    expect(commands()).not.toContain('deploy-blog');
    type('deploy shop');
    expect(commands()).toContain('deploy-shop');
    type('blog');
    expect(commands()).toContain('site-blog');
    expect(text()).not.toContain('↵ deploy');
    key('Enter');
    expect(visit).toHaveBeenCalledWith('/sites/blog');
});
