// @vitest-environment happy-dom
import { router } from '@inertiajs/react';
import { act, type ReactElement, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, expect, it, vi } from 'vite-plus/test';

import Show from '@/pages/Servers/Show';
import { guideHref } from '@/lib/guides';
import { serverParts } from '@/lib/serverParts';
import { listedLook } from '@/lib/serverState';
import type { ServerDetail, ServerSummary, ServerUpdates, SiteUnit } from '@/types/models';
import type { ServerBackups, ServerShowPageProps, ServerTab } from '@/types/pages';
import type { SecurityReport } from '@/types/security';

import { Icon } from '../Icon';
import { Logo } from '../Logo';
import { pick } from '../pickerTesting';
import { ServerFoot } from '../ServerRack';
import { EditServer } from './EditServer';
import { FixDialog } from './FixDialog';
import { tuned } from './tuningTesting';
import { ServerPlace } from './ServerPlace';

const at = new Date().toISOString();
const { member, shared, polled } = vi.hoisted(() => ({
    member: { id: 'team', role: 'owner' },
    shared: {} as Record<string, unknown>,
    polled: [] as string[][],
}));

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: ({ href, className, children, ...rest }: { href: string; className?: string; children: ReactNode }) => (
        <a href={href} className={className} aria-current={(rest as { 'aria-current'?: 'page' })['aria-current']}>
            {children}
        </a>
    ),
    usePage: () => ({ url: '/servers/one', props: { team: member, teams: [member], ...shared } }),
    usePoll: (_interval: number, options: () => { only: string[] }) => {
        polled.push(options().only);
        return { start: vi.fn(), stop: vi.fn() };
    },
}));

const server: ServerDetail = {
    id: 'one',
    role: 'app_database',
    web_server: 'caddy',
    name: 'web',
    ip_address: '203.0.113.8',
    ssh_port: 22,
    host_key_fingerprint: 'SHA256:pinned',
    status: 'ready',
    provider: 'custom',
    size_label: null,
    provision_step: 8,
    console_access: false,
    ssh_user: 'sokmo',
    switching_agent: false,
    agent_error: null,
    agent_update_error: null,
    tuning_error: null,
    reboot_window: false,
    postgres_restart_pending: false,
};
const noMarks = { down: 0, slow: 0, failed: 0, disk_almost_full: false };
const site = (i: number): SiteUnit => ({
    id: `s${i}`,
    name: `site-${i}`,
    domain: `site-${i}.example.com`,
    runtime: 'rust',
    status: i === 0 ? 'down' : 'up',
});
const coverage = (i: number): ServerBackups['sites'][number] => ({
    id: `s${i}`,
    name: `site-${i}`,
    domain: `site-${i}.example.com`,
    server_id: 'one',
    server: 'web',
    project_id: 'p',
    project: 'Shop',
    state: 'unplanned',
    every: 'daily',
    keep_days: null,
    storage: null,
    next_run_at: null,
    last_good_at: null,
    bytes: null,
    needs_agent: null,
    active: null,
    reason: null,
});
const backups: ServerBackups = {
    sites: [coverage(1), coverage(2)],
    nights: { zone: 'UTC', dates: [], reasons: [] },
    summary: null,
    without_database: 1,
    storage: [{ id: 'b', name: 'Backups', endpoint: 'https://s3.example.com', bucket: 'acme', prefix: null }],
    backup_key: { public_key: 'age1example', downloaded_at: at },
    can_download_key: true,
    can_plan: true,
    can_manage: true,
};
const database = {
    name: 'shop_db',
    site_id: 's1',
    site_name: 'shop',
    status: 'up' as const,
    app_server: 'web',
    app_server_id: 'one',
};
const looked: SecurityReport = {
    agent_needed: null,
    looked_at: at,
    watched_since: at,
    looking: false,
    failed_at: null,
    old: false,
    count: 0,
    unread: 0,
    detail: {
        checks: [],
        things: [],
        accepted: [],
        picture: {
            web: true,
            ssh_port: 22,
            groups: { sign_in: 'fine', network: 'fine', updates: 'fine', sites: 'fine', data: 'fine' },
            ports: [],
            more_ports: 0,
            sites: [],
            sites_total: 0,
            people: [],
            people_total: 0,
            programs: [],
            updated_at: null,
            backup_at: null,
            tested_at: null,
            backups: false,
        },
    },
};
const props = (tab: ServerTab, sites: number, more: Partial<ServerShowPageProps> = {}): ServerShowPageProps => ({
    server,
    sites: Array.from({ length: sites }, (_, i) => site(i)),
    tab,
    lists: { sites: sites > 0, databases: false, backups: false },
    can_manage: true,
    metric_limits: { cpu: 90, memory: 90, disk: 85 },
    disk: { used_percent: 40, almost_full: false },
    ...more,
});
const page = (...args: Parameters<typeof props>) => {
    const box = document.createElement('div');
    box.innerHTML = renderToStaticMarkup(<Show {...props(...args)} />);
    return box;
};
const parts = (...args: Parameters<typeof props>) => serverParts(props(...args));
const button = (box: Element) => box.querySelector('[data-part]')?.textContent;

afterEach(() => {
    member.role = 'owner';
    for (const key of Object.keys(shared)) delete shared[key];
    document.body.replaceChildren();
    history.replaceState(null, '', '/');
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

it('has a page for each list that has something in it, and no empty ones', () => {
    const of = (lists?: ServerShowPageProps['lists'], tab: ServerTab = 'overview') =>
        parts(tab, 1, { lists }).map((part) => part.tab);
    const always = ['access', 'security', 'updates', 'tuning', 'logs', 'settings'];
    expect(of()).toEqual(['overview', ...always]);
    expect(of({ sites: true, databases: false, backups: false })).toEqual(['overview', 'sites', ...always]);
    expect(of({ sites: true, databases: true, backups: true })).toEqual([
        'overview',
        'sites',
        'databases',
        'backups',
        ...always,
    ]);
    // An open page stays in the menu when its last row has just gone.
    expect(of({ sites: false, databases: false, backups: false }, 'backups')).toContain('backups');
    expect(parts('overview', 6)[1]).toMatchObject({ href: '/servers/one/sites', count: { value: 1, words: 'down' } });
    const many = page('overview', 6);
    expect(button(many)).toBe('Page: Overview1 site is down1 in Sites');
    expect(many.textContent).toContain('See all 6 sites');
    expect(button(page('sites', 2))).toBe('Page: Sites1 down1 site is down');
});

it('lists the sites as the page of all sites does, without a word about servers', () => {
    const box = page('sites', 12);
    const list = box.querySelector('section[aria-label="Sites on web"]')!;
    expect(list.querySelectorAll('a[href^="/sites/s"]').length).toBeGreaterThanOrEqual(12);
    expect(list.querySelector('input')).not.toBeNull();
    expect(list.textContent).not.toContain('Server');
    expect(box.querySelector('header a[href="/sites/create?server=one"]')).not.toBeNull();
});

it('lists the databases with their sites, and adds one where it belongs', () => {
    const own = page('databases', 1, { databases: [database] });
    expect(own.querySelector('a[href="/sites/s1/database"]')?.textContent).toBe('shop');
    const add = own.querySelectorAll('header a[href="/sites/create?server=one"]');
    expect([...add].map((link) => link.textContent)).toContain('Add a database');
    // Only a server that keeps them for others can say how large they are.
    expect(own.textContent).not.toMatch(/Loading sizes|Unavailable/);
    const closed = page('databases', 1, { databases: [database], server: { ...server, new_sites: false } });
    expect(closed.querySelector('a[href="/sites/create?server=one"]')).toBeNull();
    expect(closed.textContent).not.toContain('Add a database');
    const keeps = page('databases', 0, { databases: [database], server: { ...server, role: 'database' } });
    expect(keeps.querySelector('header a[href="/sites/create?database_server=one"]')).not.toBeNull();
    expect(keeps.textContent).toContain('Loading sizes');
    expect(keeps.textContent).not.toContain('Kept without a site');
    const kept = {
        name: 'shop_2',
        kind: 'postgresql',
        domain: 'old.example.com',
        kept_at: '2026-12-20T10:00:00Z',
        confirmed: false,
    } as const;
    const left = page('databases', 1, { databases: [], kept_databases: [kept] });
    expect(left.querySelector('[aria-labelledby="kept-title"]')?.textContent).toContain(
        'shop_2From old.example.com, kept',
    );
});

it.each([1, 10, 400])('shows what the server confirmed for each kept name with %i sites', (count) => {
    const kept = { kind: 'postgresql', domain: 'old.example.com', kept_at: '2026-12-20T10:00:00Z' } as const;
    const box = page('databases', count, {
        databases: [],
        kept_databases: [
            { ...kept, name: 'shop', confirmed: false },
            { ...kept, name: 'blog', confirmed: true },
        ],
    });
    const section = box.querySelector('[aria-labelledby="kept-title"]')!;
    const [shop, blog] = section.querySelectorAll('li');
    expect(shop.textContent).toContain('Not confirmed by the server');
    expect(blog.textContent).toContain('Still here at the last check');
    expect(section.textContent?.match(/Still here at the last check/g)).toHaveLength(1);
});

it('says which access of removed sites is still open, one line each', () => {
    const lines = (count: number) => {
        const open_logins = Array.from({ length: count }, (_, i) => ({
            name: `shop_${i}`,
            domain: `s${i}.example.com`,
        }));
        const box = page('databases', 1, { databases: [], ...(count > 0 && { open_logins }) });
        return box.querySelector('[aria-labelledby="open-title"]');
    };
    expect(lines(0)).toBeNull();
    expect(lines(1)?.querySelector('li')?.textContent).toBe(
        'shop_0May still be open for s0.example.com, which was removed',
    );
    const many = lines(20)!;
    expect(many.querySelectorAll('li')).toHaveLength(10);
    expect(many.textContent).toContain('Show all 20 logins');
    expect(many.querySelector('input[type="search"]')).not.toBeNull();
});

it('shows the first databases of a database server on its overview, and leads to the rest', () => {
    const databases = Array.from({ length: 40 }, (_, i) => ({ ...database, name: `db_${i}`, site_id: `s${i}` }));
    const box = page('overview', 0, { databases, server: { ...server, role: 'database' } });
    expect(box.querySelectorAll('a[href^="/sites/s"][href$="/database"]')).toHaveLength(5);
    expect(box.querySelector('section a[href="/servers/one/databases"]')?.textContent).toContain('See all 40');
});

it('does not say on an open overview that a server is away and answers again', () => {
    const outage = {
        id: 1,
        kind: 'server',
        name: 'web',
        url: '/',
        since: at,
        reacted_at: null,
        reacted_by: null,
    } as const;
    const away = props('overview', 1, { server: { ...server, unreachable_since: at }, outage });
    const says = (now: ServerShowPageProps) => renderToStaticMarkup(<Show {...now} />).replace(/<[^>]+>/g, ' ');
    polled.length = 0;
    expect(says(away)).toContain('Check first that it runs');
    const all = (status: 'up' | 'unchecked') => away.sites.map((site) => ({ ...site, status }));
    expect(says({ ...away, sites: all('up') })).toContain('Its site is not down.');
    // Nobody knows that once the checks stopped.
    expect(says({ ...away, sites: all('unchecked') })).not.toContain('not down');
    polled.length = 0;
    says(away);

    // A poll brings only what it asks for. The rest of the page stays as it was.
    const asks = polled.find((only) => only.includes('outage'))!;
    // The bars beside the sentence about a full disk come from the reading.
    expect(asks).toContain('reading');
    // A site that went down, and checks that stopped, show without a reload.
    expect(asks).toEqual(expect.arrayContaining(['sites', 'lists', 'fleet']));
    const back = { ...away, server, outage: { ...outage, answers_since: at } };
    const fresh = Object.fromEntries(Object.entries(back).filter(([key]) => asks.includes(key)));
    const open = says({ ...away, ...fresh });
    expect(open).toContain('The server answers again.');
    expect(open).not.toContain('Check first that it runs');
});

it('has the backups of its own sites, and leaves the plan of new sites to the page of the team', () => {
    const box = page('backups', 3, { backups });
    expect(box.querySelectorAll('a[href="/sites/s1/backups"]').length).toBeGreaterThan(0);
    expect(box.textContent).not.toMatch(/new sites/i);
});

it('leads to the same list of all servers, once there is a second server', () => {
    const choice = (tab: ServerTab) => page(tab, 3, { backups }).querySelectorAll('[aria-label="Which servers"]');
    expect(choice('sites')).toHaveLength(0);
    shared.fleet = { overall: 'up', counts: { servers_total: 2 } };
    for (const tab of ['sites', 'backups'] as const) expect(choice(tab).length).toBeGreaterThan(0);
    expect(choice('overview')).toHaveLength(0);

    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    const visit = vi.spyOn(router, 'visit').mockImplementation(() => {});
    history.replaceState(null, '', '/servers/one/sites?q=shop&status=down&group=x');
    const root = createRoot(document.body.appendChild(document.createElement('div')));
    act(() => root.render(<Show {...props('sites', 3)} />));
    const all = [...document.querySelectorAll('[aria-label="Which servers"] *')].find(
        (one) => one.children.length === 0 && one.textContent === 'All',
    )!;
    act(() => (all.closest('button, label') as HTMLElement).click());
    expect(visit).toHaveBeenCalledExactlyOnceWith('/sites?q=shop&status=down');
    act(() => root.unmount());
});

it('keeps the way to all servers in the menu with the dots on a phone', () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    shared.fleet = { overall: 'up', counts: { servers_total: 2 } };
    vi.spyOn(window, 'matchMedia').mockImplementation(
        (media) => ({ matches: false, media, addEventListener: () => {}, removeEventListener: () => {} }) as never,
    );
    const visit = vi.spyOn(router, 'visit').mockImplementation(() => {});
    history.replaceState(null, '', '/servers/one/sites?status=down');
    const root = createRoot(document.body.appendChild(document.createElement('div')));
    act(() => root.render(<Show {...props('sites', 3)} />));
    act(() => document.querySelector<HTMLElement>('button[aria-label^="More actions"]')!.click());
    const all = [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')].find((item) =>
        item.textContent?.startsWith('Sites of all servers'),
    )!;
    act(() => all.click());
    expect(visit).toHaveBeenCalledExactlyOnceWith('/sites?status=down');
    act(() => root.unmount());
});

it('has a filter for the sites whose last deploy failed, and does not count them as fine', () => {
    const rows = props('sites', 12).sites as SiteUnit[];
    const sites = rows.map((row, i) => (i === 2 ? { ...row, deploy_failed: true } : row));
    const states = page('sites', 12, { sites }).textContent;
    expect(states).toMatch(/All\s*12/);
    expect(states).toMatch(/Down\s*1/);
    expect(states).toMatch(/Deploy failed\s*1/);
    expect(states).toMatch(/Up\s*10/);
});

it('says the same state on every tab and shows one part at a time', () => {
    const cards: Record<ServerTab, string> = {
        overview: 'answer-title',
        sites: 'a',
        databases: 'databases-title',
        backups: 'a',
        access: 'host-key',
        security: 'layers-title',
        updates: 'system-title',
        tuning: 'changes-title',
        logs: 'a',
        settings: 'remove-server',
    };
    const logs = { sources: ['system' as const], sites_live: true };
    const security = looked;
    const tuning = tuned({ plan: [{ id: 's1', name: 'site-1', runtime: 'php' }] });
    for (const tab of Object.keys(cards) as ServerTab[]) {
        const box = page(tab, 8, { databases: [database], backups, logs, security, tuning });
        expect(box.querySelector('header')?.textContent).toContain('1 site is down');
        for (const [other, id] of Object.entries(cards)) {
            const found = box.querySelector(
                other === 'sites'
                    ? 'section[aria-label="Sites on web"]'
                    : other === 'backups'
                      ? 'a[href$="/backups"][href^="/sites"]'
                      : other === 'logs'
                        ? 'section[aria-label="System log"]'
                        : `#${id}`,
            );
            expect(found !== null, `${other} on ${tab}`).toBe(other === tab);
        }
    }
});

it('has the same parts in the menu beside the page, with settings last', () => {
    const box = document.createElement('div');
    box.innerHTML = renderToStaticMarkup(
        <ServerPlace page={props('access', 8)} back={{ href: '/projects/p', label: 'Shop' }} />,
    );
    const links = [...box.querySelectorAll('nav[aria-label="Pages of web"] a')];
    expect(links.map((link) => link.getAttribute('href'))).toEqual(parts('access', 8).map((part) => part.href));
    expect(links.map((link) => link.textContent)).toEqual([
        'Overview',
        'Sites1 down',
        'Access',
        'Security',
        'Updates',
        'Tuning',
        'Logs',
        'Settings',
    ]);
    expect(links.filter((link) => link.hasAttribute('aria-current')).map((link) => link.textContent)).toEqual([
        'Access',
    ]);
    // It leads back to where someone came from, and says the state the page would say.
    expect(box.querySelector('a')?.getAttribute('href')).toBe('/projects/p');
    expect(box.querySelector('aside')?.textContent).toContain('1 site is down');
    // On that width the page is headed by its own name.
    expect(page('access', 8).querySelector('h1 .max-lg\\:hidden')?.textContent).toBe('Access');
});

it('asks for an update of Sokmo when the agent speaks a newer protocol', () => {
    const newer = 'The agent on web is newer than this Sokmo. Update Sokmo to go on.';
    const saved = { ...server };
    Object.assign(server, { public_key: null, agent_version: '0.30.0', agent_update_error: newer });
    expect(page('access', 1).textContent).toContain('Couldn’t update the agent');
    Object.assign(server, { agent_too_new: true });
    const text = page('access', 1).textContent;
    Object.assign(server, { agent_too_new: undefined }, saved);
    expect(text).toContain(newer);
    expect(text).toContain('Your sites go on, but Sokmo can change nothing on this server.');
    expect(text).not.toMatch(/Couldn’t update the agent|every five minutes|kept current/);
});

it('has a menu only where it has something to do with the page', () => {
    const others = (tab: ServerTab) =>
        page(tab, 2, {
            lists: { sites: true, databases: true, backups: true },
            backups,
            databases: [database],
        }).querySelector('header [aria-label="More actions for web"]');
    expect(others('overview')).not.toBeNull();
    for (const tab of ['sites', 'databases', 'backups', 'access', 'updates', 'logs', 'settings'] as const)
        expect(others(tab), tab).toBeNull();
});

it('keeps what only managers do away from the others', () => {
    member.role = 'viewer';
    expect(parts('overview', 1, { can_manage: false }).map((part) => part.tab)).not.toContain('logs');
    const settings = page('settings', 0, { can_manage: false });
    expect(settings.querySelector('#limits, #remove-server, form')).toBeNull();
    const access = page('access', 0, { can_manage: false });
    expect(access.textContent).toContain('Only owners can re-trust a host key.');
    expect(access.textContent).not.toContain('Re-trust host key');
    const full = { used_percent: 95, almost_full: true };
    const overview = page('overview', 0, { can_manage: false, disk: full });
    expect(overview.textContent).toContain('The disk is 95% full');
    expect(overview.textContent).not.toContain('Get the disk usage command');
});

it.each([
    ['#system-title', '/servers/one/updates#system-title'],
    ['#host-key', '/servers/one/access#host-key'],
    ['#remove-server', '/servers/one/settings#remove-server'],
    ['#health-title', null],
])('leads the old address %s to its place', (hash, to) => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    const visit = vi.spyOn(router, 'visit').mockImplementation(() => {});
    history.replaceState(null, '', `/servers/one${hash}`);
    const root = createRoot(document.body.appendChild(document.createElement('div')));
    act(() => root.render(<Show {...props('overview', 1)} />));
    if (to) expect(visit).toHaveBeenCalledExactlyOnceWith(to, { replace: true });
    else expect(visit).not.toHaveBeenCalled();
    act(() => root.unmount());
});

it('says that it cannot restart the server, gives the command, then what goes down', () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    const root = createRoot(document.body.appendChild(document.createElement('div')));
    const sites = Array.from({ length: 48 }, (_, i) => site(i));
    act(() =>
        root.render(
            <FixDialog kind="restart" onClose={() => {}} server="web" ssh="ssh root@203.0.113.8" sites={sites} />,
        ),
    );
    expect(document.querySelector('dialog')!.textContent).toMatch(
        /Restart web.*Sokmo can’t do this for you yet.*ssh root@203\.0\.113\.8 'sudo reboot'.*All 48 sites on it stop.*site-0, site-1, site-2, site-3, site-4 and 43 more\..*Copy the command/s,
    );
    act(() => root.unmount());
});

it('asks for a restart in every state but a silent one, and counts it', () => {
    const reading = { at, reboot_required: true };
    const down = page('overview', 1, { reading });
    expect(down.querySelector('section[aria-labelledby="answer-title"]')?.textContent).toContain(
        'It also needs a restart to use its last updates.',
    );
    // The restart, and the site that is down.
    expect(button(down)).toBe('Page: Overview1 site is down2 in other pages');
    const silent = page('overview', 1, {
        reading,
        server: { ...server, provider: 'digitalocean', unreachable_since: at },
    });
    expect(silent.textContent).toContain(
        'Check first that it runs at DigitalOcean, and that its firewall lets Sokmo in on port 22.',
    );
    expect(silent.textContent).not.toMatch(/needs a restart|Remove server|1 to do/);
    polled.length = 0;
    const updates = page('updates', 1, { reading, server: { ...server, unreachable_since: at } });
    // Whether it needs a restart comes with the reading too, and that it answers again with the server.
    expect(polled.find((only) => only.includes('snapshot'))).toContain('reading');
    expect(polled).toContainEqual(['server', 'reading', 'fleet']);
    expect(updates.textContent).toMatch(/Needs a restart\s*Not known/);
    expect(updates.textContent).not.toContain('Get the restart command');
});

it('shows the second address with a copy button, and says when nothing answers there', () => {
    const header = (more: Partial<ServerDetail>) =>
        page('overview', 1, { server: { ...server, ...more } }).querySelector('header')!;
    const copies = (box: Element) => box.querySelectorAll('button[aria-label^="Copy the IP address"]').length;
    expect(copies(header({}))).toBe(1);
    const quiet = { second_ip_address: '2001:db8::8', second_ip_answers: false };
    const both = header(quiet);
    expect(copies(both)).toBe(2);
    expect(both.textContent).toMatch(/2001:db8::8.*no answer from outside/);
    // Not known is not a no, and a database server has its web ports closed.
    for (const more of [
        { ...quiet, second_ip_answers: null },
        { ...quiet, role: 'database' as const },
    ]) {
        const box = header(more);
        expect(box.textContent).toContain('2001:db8::8');
        expect(box.textContent).not.toContain('no answer');
    }
});

it('has at most one solid button in its header, and only where it leads', () => {
    const add = (box: Element) => box.querySelector('header a[href="/sites/create?server=one"]');
    const healthy = { sites: [{ ...site(1) }], reading: { at } };
    expect(add(page('overview', 0, healthy))?.className).toContain('bg-accent');
    expect(add(page('overview', 1))?.className).not.toContain('bg-accent');
    for (const tab of ['access', 'updates', 'settings'] as const) expect(add(page(tab, 1))).toBeNull();
    // The facts belong to the overview.
    expect(page('overview', 1).querySelector('header')?.textContent).toContain('203.0.113.8');
    expect(page('access', 1).querySelector('header')?.textContent).not.toContain('203.0.113.8');
});

it('starts a setup that failed with why, and a retry that waits says for what', () => {
    const box = page('overview', 0, {
        tab: undefined,
        server: {
            ...server,
            status: 'failed',
            provision_step: 3,
            provision_error: 'apt failed',
            host_key_fingerprint: null,
        },
    });
    const text = box.textContent ?? '';
    expect(text.indexOf('Setup stopped')).toBeLessThan(text.indexOf('SSH host key'));
    const retry = [...box.querySelectorAll('button')].find((button) => button.textContent?.startsWith('Retry'));
    expect(retry?.disabled).toBe(true);
    expect(box.querySelector('a[href="#host-key"]')?.textContent).toBe('verify the host key');
});

it('shows how its sites did lately, and names the slowest only when they have no rows', () => {
    const lately = {
        deploys_per_day: [{ date: '2026-12-22', succeeded: 2, went_back: 0, failed: 0 }],
        answer_times: { typical: 80, points: [] },
    };
    const timed = (count: number) =>
        Array.from({ length: count }, (_, i) => ({ ...site(i + 1), response_ms: i === 2 ? 1800 : 100 + i }));
    const slowest = (box: Element) =>
        box.querySelector('[aria-labelledby="answers-title"]')!.textContent!.match(/Slowest now(.*)/)?.[1];

    expect(slowest(page('overview', 0, { ...lately, sites: timed(3) }))).toBeUndefined();
    expect(slowest(page('overview', 0, { ...lately, sites: timed(48) }))).toBe('site-31.80\u00a0s');
    expect(page('overview', 0, { ...lately, sites: [] }).querySelector('[aria-labelledby="deploys-title"]')).toBeNull();
});

it('says what a server carries and what it is made of', () => {
    const contents = {
        databases: 3,
        others: [],
        workers: 4,
        workers_failed: 1,
        backed_up: 2,
        latest_deploy: { id: 'd1', site: 'shop', status: 'rolled_back' as const, at: '2026-12-22T12:00:00Z' },
        price_monthly: '24.00',
    };
    const sites = [site(1), site(2), { ...site(3), runtime: 'php' as const }];
    const deploys_per_day = [{ date: '2026-12-22', succeeded: 2, went_back: 1, failed: 0 }];
    const box = page('overview', 0, {
        contents,
        sites,
        deploys_per_day,
        answer_times: { typical: 80, points: [] },
        server: { ...server, os_version: '26.04', provider: 'hetzner', region: 'fsn1-dc14' },
    });
    const card = box.querySelector('[aria-labelledby="contents-title"]')!;
    for (const words of ['3 sites', 'PHP1', 'Rust2', 'Databases3', 'Backed up2 of 3', 'stopped on 1 site'])
        expect(card.textContent).toContain(words);
    const stopped = (more: object) =>
        [...page('overview', 0, { contents: { ...contents, ...more }, sites }).querySelectorAll('a')]
            .find((a) => a.textContent.startsWith('stopped on'))
            ?.getAttribute('href');
    expect(stopped({ worker_failed_site: 's2' })).toBe('/sites/s2/queue');
    expect(stopped({ workers_failed: 2 })).toMatch(/^\/servers\/[^/]+\/sites\?status=worker-stopped$/);
    const machine = box.querySelector('[aria-label="The machine"]')!;
    for (const words of ['Ubuntu26.04', 'Web serverCaddy', 'Price$24 a month', 'Falkenstein, Germany'])
        expect(machine.textContent).toContain(words);
    expect(box.querySelector('a[href="/deployments/d1"]')?.textContent).toBe('shop');

    const empty = page('overview', 0, { contents: { ...contents, databases: 0, workers: 0 }, sites: [] });
    expect(empty.querySelector('#contents-title')?.textContent).toBe('This server');
    expect(empty.querySelector('[aria-label="The machine"]')?.textContent).toContain('Web serverCaddy');
    const nginx = page('overview', 0, { contents, server: { ...server, web_server: 'nginx' } });
    expect(nginx.querySelector('[aria-label="The machine"]')?.textContent).toContain('Web serverNginx');
    const none = page('overview', 0, { contents, server: { ...server, role: 'database', web_server: null } });
    expect(none.querySelector('[aria-label="The machine"]')?.textContent).not.toContain('Web server');
});

it('marks the agent of Sokmo with the logo, not with the icon of AI clients', () => {
    const drawn = (node: ReactElement) => {
        const box = document.createElement('div');
        box.innerHTML = renderToStaticMarkup(node);
        return [...box.querySelectorAll('path')].map((path) => path.getAttribute('d'));
    };
    const box = page('overview', 0, { server: { ...server, agent_version: '0.20.0' } });
    const row = [...box.querySelectorAll('[aria-label="The machine"] *')].find((element) =>
        /^Sokmo agent0\.20\.0$/.test(element.textContent),
    )!;
    expect([...row.querySelectorAll('path')].map((path) => path.getAttribute('d'))).toEqual(
        drawn(<Logo wordmark={false} />),
    );
    expect(drawn(<Icon name="sokmo" />)).toEqual(drawn(<Logo wordmark={false} />));
    expect(drawn(<Icon name="agent" />)).not.toEqual(drawn(<Icon name="sokmo" />));
});

it('opens what the machine is made of in a sheet on a phone', () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.spyOn(window, 'matchMedia').mockImplementation(
        (media) => ({ matches: false, media, addEventListener: () => {}, removeEventListener: () => {} }) as never,
    );
    const root = createRoot(document.body.appendChild(document.createElement('div')));
    act(() => root.render(<Show {...props('overview', 3)} />));
    expect(document.querySelector('[aria-label="The machine"]')).toBeNull();
    const row = [...document.querySelectorAll('button')].find((one) => one.textContent?.startsWith('Machine'))!;
    act(() => row.click());
    expect(document.querySelector('[aria-label="The machine"]')!.textContent).toContain('Caddy');
    act(() => root.unmount());
});

it('names a database program that stopped, who needs it, and starts it', () => {
    const stopped = [
        {
            kind: 'mysql' as const,
            since: at,
            runs: false,
            sites: [
                { id: 's9', name: 'shop' },
                { id: 's8', name: 'blog' },
            ],
            used_by: 5,
            down: 1,
        },
    ];
    const answer = (more: Partial<ServerShowPageProps> = {}) =>
        page('overview', 0, { stopped, ...more }).querySelector('[aria-labelledby="answer-title"]')!;
    expect(answer().querySelector('h2')!.textContent).toBe('MySQL does not run');
    expect(answer().textContent).toContain('shop, blog and 3 more need it. 1 is down. Pages that need data fail');
    expect(answer().querySelector('button')!.textContent).toMatch(/^Start MySQL/);
    expect(answer({ can_manage: false }).querySelector('button')).toBeNull();
    expect(answer({ stopped: [{ ...stopped[0], runs: true }] }).querySelector('button')!.textContent).toMatch(
        /^Restart MySQL/,
    );

    const post = vi.spyOn(router, 'post').mockImplementation((_, __, options) => {
        options?.onFlash?.({ not_started: { kind: 'mysql', starting: false, log: ['No space left on device'] } });
    });
    const box = document.body.appendChild(document.createElement('div'));
    const root = createRoot(box);
    act(() => root.render(<Show {...props('overview', 0, { stopped })} />));
    const start = [...box.querySelectorAll('button')].find((one) => one.textContent?.startsWith('Start MySQL'))!;
    act(() => start.click());
    expect(post.mock.calls[0][0]).toBe('/servers/one/databases/mysql/start');
    const said = box.querySelector('[aria-labelledby="answer-title"] [role="alert"]')!;
    expect(said.textContent).toContain('MySQL did not start. Its log says:');
    expect(said.querySelector('pre')!.textContent).toBe('No space left on device');
    act(() => root.unmount());
});

it('leads to the guide only when something is wrong that Sokmo cannot repair alone', () => {
    const guide = (more: Partial<ServerShowPageProps>) =>
        page('overview', 2, more)
            .querySelector('[aria-labelledby="answer-title"] a[target="_blank"]')
            ?.getAttribute('href');
    const since = new Date(Date.now() - 36e5).toISOString();
    expect(guide({})).toBeUndefined();
    expect(guide({ server: { ...server, unreachable_since: since } })).toBe(guideHref('server-silent'));
    const mysql = { kind: 'mysql' as const, since, runs: false, sites: [], used_by: 0, down: 0 };
    expect(guide({ stopped: [mysql] })).toBe(guideHref('database-stopped'));
});

it('has one guide on a server without sites: the one for its problem goes first', () => {
    const guides = (more: Partial<ServerShowPageProps> = {}) =>
        [...page('overview', 0, more).querySelectorAll('a[href^="https://sokmo.io/docs/"]')].map((link) =>
            link.getAttribute('href'),
        );
    expect(guides()).toEqual([guideHref('create-site')]);
    expect(guides({ disk: { used_percent: 95, almost_full: true } })).toEqual([guideHref('disk-full')]);
});

it('names the address where a database program does not listen, and leads to its restart', () => {
    const mysql = { kind: 'mysql', version: '9.7', state: 'ready', restart_pending: true } as const;
    const away = { ...server, programs: [{ ...mysql, unreachable_on: ['10.0.0.5'] }] };
    const answer = page('overview', 0, { server: away }).querySelector('[aria-labelledby="answer-title"]')!;
    expect(answer.querySelector('h2')!.textContent).toBe('MySQL does not listen on 10.0.0.5');
    expect(answer.querySelector('p')!.textContent).toBe(
        'Sites that use this address cannot connect. A restart of MySQL helps.',
    );
    expect(answer.querySelector('a[href="/servers/one/updates"]')!.textContent).toBe('See the restart');

    const updates = page('updates', 0, { server: away });
    expect(updates.textContent).toContain(
        'MySQL does not listen on 10.0.0.5. Sites that use this address cannot connect.',
    );
    expect(updates.textContent).not.toContain('to use its new settings');
    expect([...updates.querySelectorAll('button')].some((one) => one.textContent === 'Restart MySQL')).toBe(true);
    const listed = { id: 'one', status: 'ready' as const, marks: { ...noMarks, unreachable: ['mysql' as const] } };
    expect(listedLook(listed)).toMatchObject({ label: 'Database not reachable', tone: 'bad' });
});

const waiting = (...waiting: ServerUpdates['waiting']): ServerUpdates => ({
    state: 'behind',
    sources: [],
    waiting,
    old_files: [],
    skipped: 0,
    agent_needed: '0.13.0',
    reloads_started: true,
});

it('shows the planned restart once, even with automatic restarts off', () => {
    const reboot_at = '2026-12-30T05:00:00Z';
    const updates = { ...waiting(), reboot_at };
    for (const count of [1, 10, 400]) {
        const box = page('updates', count, { updates, reading: { at, reboot_required: true } });
        expect(box.textContent).toContain('Off: you restart the server');
        expect(box.textContent).toContain('A restart is planned for ');
        expect(box.querySelectorAll(`time[datetime="${reboot_at}"]`)).toHaveLength(1);
    }
});

it('says when a restart is needed but not planned yet', () => {
    const on = { ...server, reboot_window: true };
    const needed = { at, reboot_required: true };
    const none = { ...waiting(), reboot_at: null };
    const text = (extra: Parameters<typeof page>[2]) => page('updates', 1, extra).textContent;
    const late = text({ server: on, reading: needed, updates: none });
    expect(late).toContain('At 03:30 server time, only when an update needs it.');
    expect(late).toContain('None is planned yet. Ubuntu plans it after the next daily update.');
    // Nothing needs it, the setting is off, or an older agent does not say.
    for (const extra of [
        { server: on, reading: { at, reboot_required: false }, updates: none },
        { reading: needed, updates: none },
        { server: on, reading: needed, updates: waiting() },
    ]) {
        expect(text(extra)).toContain('03:30 server time');
        expect(text(extra)).not.toMatch(/planned/);
    }
});

function commandDialog(updates: ServerUpdates, label: string) {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    const root = createRoot(document.body.appendChild(document.createElement('div')));
    act(() => root.render(<Show {...props('updates', 1, { updates })} />));
    const button = [...document.querySelectorAll('button')].find((one) => one.textContent === label)!;
    act(() => button.click());
    const text = document.querySelector('dialog[open]')!.textContent;
    act(() => root.unmount());
    return text;
}

it('says the install command leaves packages on hold alone only when one is held', () => {
    const php = { kind: 'php', packages: 1, fix: true, installer: 'server' } as const;
    const held = { kind: 'nginx', packages: 1, fix: true, installer: 'person', held: 'nginx' } as const;
    const label = 'Get the install command';
    expect(commandDialog(waiting(php), label)).toContain('It installs every waiting package');
    const text = commandDialog(waiting(php, held), label);
    expect(text).toContain('leaves packages on hold alone');
    expect(text).not.toContain('every waiting package');
    expect(text).toContain('Services that use an updated library');
});

it('warns that an unnamed hold stops some updates in a mixed plan', () => {
    const php = { kind: 'php', packages: 1, fix: true, installer: 'person' } as const;
    const blocked = { ...php, kind: 'ubuntu_security', blocked_by_hold: true } as const;
    const text = commandDialog(waiting(php, blocked), 'Get the command for 1 PHP package');
    expect(text).toContain('on hold');
    expect(text).not.toContain('every waiting package');
});

it('explains how to lift the agent hold before updating it for a source key', () => {
    const held = { kind: 'sokmo', packages: 1, fix: false, installer: 'person', held: 'sokmo-agent' } as const;
    const updates = waiting(held);
    updates.sources = [
        {
            kind: 'php',
            name: 'example.com',
            problem: null,
            current: true,
            read_at: at,
            key_ends_at: at,
            agent_renews_key: true,
        },
    ];
    const label = 'Get the command for PHP';
    const text = commandDialog(updates, label);
    expect(text).toMatch(/sokmo-agent is on hold.*sudo apt-mark unhold sokmo-agent.*--only-upgrade/s);
    expect(text).not.toContain('by itself');
    const current = { ...updates, waiting: [], agent_held: true };
    const warning = commandDialog(current, label);
    expect(warning).toMatch(/sokmo-agent is on hold.*sudo apt-mark unhold sokmo-agent.*--only-upgrade/s);
    expect(warning).not.toContain('by itself');
    expect(commandDialog({ ...updates, waiting: [] }, label)).toContain('The server also installs it by itself');
    expect(commandDialog({ ...updates, waiting: [], reason: 'plan' }, label)).not.toContain('by itself');
});

it('promises only what the server installs, and hands over the command for the rest', () => {
    const php = { kind: 'php', release: '8.4.29', packages: 14, fix: true, installer: 'server' } as const;
    const caddy = { kind: 'caddy', release: '2.11.9', packages: 1, fix: true, installer: 'person' } as const;
    const agent = { kind: 'sokmo', packages: 1, fix: false, installer: 'server' } as const;
    const reading = { at, reboot_required: false };
    const said = (updates: ServerUpdates) =>
        page('overview', 0, { reading, updates }).querySelector('[aria-labelledby="answer-title"]')!.textContent;
    expect(said(waiting(caddy))).toContain('Caddy 2.11.9 waits for you to install it.');
    expect(said(waiting(caddy))).not.toContain('by itself');
    expect(said(waiting(php, caddy, agent))).toContain(
        'PHP 8.4.29 waits. The server installs it by itself, within about a day. Caddy 2.11.9 waits for you to install it.',
    );
    const kept = { ...caddy, kind: 'ubuntu_security' as const, kept_database: ['mariadb-server'] };
    expect(said(waiting(kept, php))).toContain('mariadb-server waits for you to install it.');
    const held = { ...caddy, held: 'caddy' };
    expect(said(waiting(held, php))).toContain('caddy waits because of a package on hold.');
    expect(said(waiting(held))).not.toContain('by itself');
    expect(said(waiting({ ...caddy, blocked_by_hold: true }))).toContain(
        'Caddy 2.11.9 waits because of a package on hold.',
    );
    const older = { kind: 'ubuntu_security', packages: 1, fix: true, installer: null } as const;
    expect(said(waiting(older))).toContain('1 Ubuntu security package waits.');
    expect(said(waiting(older))).not.toContain('by itself');
    expect(said(waiting(agent))).not.toContain('sokmo-agent');

    const renamed = {
        kind: 'postgresql',
        name: 'apt.postgresql.org',
        read_at: at,
        problem: 'renamed',
        current: false,
        agent_renews_key: true,
    } as const;
    const updates = page('updates', 0, { reading, updates: { ...waiting(), sources: [renamed] } });
    expect(updates.textContent).toContain('Get the command for PostgreSQL');
    const dialog = renderToStaticMarkup(
        <FixDialog kind="rename" onClose={() => {}} server="web" ssh="ssh root@203.0.113.8" sites={[]} />,
    );
    expect(dialog).toContain('--allow-releaseinfo-change');
    expect(dialog).toContain('only if the maker of the source announced the change');
});

it('says why a restart helps, and leads to what is still on old files', () => {
    const about = 'What was running during an update keeps the old version until it restarts.';
    const answer = (box: Element) => box.querySelector('section[aria-labelledby="answer-title"]')!;
    const updates: ServerUpdates = {
        state: 'behind',
        sources: [],
        waiting: [],
        old_files: [{ kind: 'service', name: 'redis-server.service', php: false }],
        skipped: 0,
        agent_needed: '0.13.0',
        reloads_started: true,
    };
    const needed = { at, reboot_required: true };
    const fine = { at, reboot_required: false };

    expect(answer(page('overview', 0, { reading: needed })).textContent).toContain(
        'It needs a restart to use its last updates. Until then its programs run the old versions.',
    );
    expect(page('updates', 0, { reading: needed }).textContent).toContain(about);

    const old = answer(page('overview', 0, { reading: fine, updates }));
    expect(old.textContent).toContain('Some programs still run the version from before an update.');
    expect(old.querySelector('a[href="/servers/one/updates"]')?.textContent).toBe('See what to restart');
    const list = page('updates', 0, { reading: fine, updates }).textContent;
    expect(list).toContain(about);
    expect(list).toContain('Services: redis-server, to use the last updates');
    const mariadb = { ...updates, old_files: [{ kind: 'mysql', name: 'mariadb.service', php: false } as const] };
    const foreign = page('updates', 0, { reading: fine, updates: mariadb });
    expect(foreign.textContent).toContain('mariadb, to use the last updates');
    expect(foreign.textContent).toContain('Restart it yourself when it suits you.');
    expect([...foreign.querySelectorAll('button')].some((one) => one.textContent?.startsWith('Restart'))).toBe(false);

    // New settings of a database are not an update.
    const settings = { reading: fine, server: { ...server, postgres_restart_pending: true } };
    expect(page('updates', 0, settings).textContent).toContain('to use its new settings');
    expect(page('updates', 0, settings).textContent).not.toContain(about);
    expect(page('updates', 0, { reading: fine }).textContent).not.toContain(about);
});

it('says once in a list that something waits for a restart', () => {
    const foot = (reboot_required: boolean) =>
        renderToStaticMarkup(
            <ServerFoot server={{ ...server, reboot_required, updates: 'old_files', sites: [] } as ServerSummary} />,
        );
    expect(foot(false)).toContain('>programs need a restart<');
    expect(foot(true)).toContain('>needs a restart<');
    expect(foot(true)).not.toContain('programs need a restart');
});

it('shows a failed database check without offering to restart that program', () => {
    const unchecked_databases = [
        {
            kind: 'mysql' as const,
            reason: 'The program that checks connections is missing.',
            advice: 'Repair the database installation on the server.',
        },
    ];
    const stopped = [{ kind: 'postgresql' as const, since: at, runs: false, sites: [], used_by: 1, down: 0 }];
    for (const count of [1, 10, 400]) {
        const box = page('overview', count, { unchecked_databases, stopped });
        const card = box.querySelector('[aria-labelledby="answer-title"]')!;
        expect(card.textContent).toContain('Sokmo cannot check MySQL on web');
        expect(card.textContent).toContain(unchecked_databases[0].reason);
        expect(card.textContent).toContain('Repair');
        expect(card.textContent).toContain('Start PostgreSQL');
        expect(card.textContent).not.toContain('Restart MySQL');
    }
    const alone = page('overview', 0, { unchecked_databases });
    expect(alone.querySelector('#answer-title')?.textContent).toBe('Sokmo cannot check MySQL on web');
});

it('shows the failed database check in the server menu too', () => {
    const advice = 'Look in the server journal for the signal that stopped the check.';
    const data = props('overview', 0, {
        reading: { at },
        unchecked_databases: [{ kind: 'mysql', reason: 'The check was interrupted.', advice }],
    });
    const menu = renderToStaticMarkup(<ServerPlace page={data} back={null} />);
    expect(menu).toContain('Database check failed');
    expect(menu).not.toContain('>Works<');
    const card = page('overview', 0, data).querySelector('[aria-labelledby="answer-title"]')!;
    expect(card.textContent).toContain(advice);
    expect(card.textContent).not.toContain('Repair the database installation');
});

it('keeps the outage and Start action when the same database check fails', () => {
    const data = {
        stopped: [{ kind: 'mysql' as const, since: at, runs: false, sites: [], used_by: 1, down: 0 }],
        unchecked_databases: [
            {
                kind: 'mysql' as const,
                reason: 'The connection check could not run.',
                advice: 'Check that mysqladmin can run on the server.',
            },
        ],
    };
    for (const count of [1, 10, 400]) {
        const box = page('overview', count, data);
        expect(box.querySelector('#answer-title')?.textContent).toContain('MySQL does not run');
        const card = box.querySelector('[aria-labelledby="answer-title"]')!;
        expect(card.textContent).toContain('Start MySQL');
        expect(card.textContent).toContain(data.unchecked_databases[0].advice);
        const menu = renderToStaticMarkup(<ServerPlace page={props('overview', count, data)} back={null} />);
        expect(menu).toContain('MySQL stopped');
    }
});

it('shows the agent warning with the command to copy on Access', () => {
    const reason = 'To reinstall the agent, run this command as root on the server.';
    const command = 'cd "$(mktemp -d)" && apt-get update && apt-get download sokmo-agent && dpkg -i sokmo-agent_*.deb';
    const title = "Sokmo's agent on web has not answered for over an hour";
    const problem = { ...server, agent_update_error: 'No version', agent_repair: { title, reason, command } };
    for (const count of [1, 10, 400]) {
        const box = page('access', count, { server: problem });
        const warning = box.querySelector('[role="status"].bg-attention-muted');
        expect(warning?.textContent).toContain(title);
        expect(warning?.textContent).toContain(reason);
        expect(box.textContent).not.toContain('Couldn’t update the agent');
        const code = [...box.querySelectorAll('code')].find((node) => node.textContent === command);
        expect(code?.parentElement?.querySelector('button')?.textContent).toContain('Copy');
    }
    expect(page('access', 1).textContent).not.toContain(command);
});

it('shows an unknown server neutrally and offers no setup or removal', () => {
    const unknown: ServerDetail = { ...server, status: 'unknown', role: 'unknown' };
    expect(listedLook(unknown)).toMatchObject({ label: 'Unknown', tone: 'neutral' });
    const shown = page('overview', 1, { server: unknown, tab: null });
    expect(shown.textContent).toContain('Unknown');
    expect(shown.textContent).not.toMatch(/Remove server|Verify host|Start setup/);
});

it.each(['ready', 'waiting'] as const)('requires a listed provider only after setup starts (%s)', (status) => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    const box = document.body.appendChild(document.createElement('div'));
    const root = createRoot(box);
    act(() => root.render(<EditServer server={{ ...server, status, provider: 'scaleway' }} />));
    act(() => box.querySelector('button')!.click());
    const save = document.querySelector<HTMLButtonElement>('button[type="submit"]')!;
    expect(save.disabled).toBe(status !== 'waiting');
    pick('Provider', 'Hetzner');
    expect(save.disabled).toBe(false);
    act(() => root.unmount());
});

it('leads a manager to the command that puts a refused key back', () => {
    const command = "sudo sh -c 'set -eu' sokmo 'restrict ssh-ed25519 AAAAexample sokmo@web-1'";
    const refused = {
        ...server,
        key_refused: true,
        unreachable_since: at,
        metrics_error: 'Permission denied',
        connection_problem: 'key_refused' as const,
    };
    const answer = () => page('overview', 1, { server: refused }).querySelector('[aria-labelledby="answer-title"]')!;
    expect(answer().querySelector('a[href="/servers/one/access"]')?.textContent).toBe('Access tab');
    expect(answer().textContent).not.toContain('firewall');
    member.role = 'viewer';
    const viewer = page('overview', 1, { server: refused, can_manage: false });
    member.role = 'owner';
    expect(viewer.textContent).toContain('An owner or admin can put the key back.');
    expect(viewer.textContent).not.toContain('firewall');

    const access = page('access', 1, { server: { ...refused, key_repair: command } });
    const repair = access.querySelector('[aria-labelledby="key-repair-title"]')!;
    expect(repair.querySelector('code')?.textContent).toBe(command);
    expect(repair.textContent).toContain('console of this server on the website of your provider');
    expect(repair.textContent).toContain('the key is back. Sokmo tries again within 5 minutes.');
    expect(repair.querySelectorAll('button')).toHaveLength(1);
    expect(repair.querySelector('button')?.textContent).toContain('Copy command');
    expect(page('access', 1, { server: refused }).querySelector('[aria-labelledby="key-repair-title"]')).toBeNull();
});

it('allows removal but no retry after setup failed at an unknown agent step', () => {
    const host: ServerDetail = { ...server, status: 'failed', agent_phase: 'unknown' };
    const shown = page('overview', 0, { server: host, tab: null });
    expect(shown.querySelector<HTMLButtonElement>('[aria-labelledby="remove-server"] button')?.disabled).toBe(false);
    expect(shown.textContent).not.toContain('Retry');
    expect(page('overview', 0, { server: host, can_manage: false }).textContent).not.toContain('Remove server');
});

it('leaves an unknown agent switch to the newer panel', () => {
    for (const count of [1, 10, 400]) {
        const host: ServerDetail = { ...server, ssh_user: 'root', agent_phase: 'unknown' };
        const text = page('access', count, { server: host }).textContent;
        expect(text).toContain('Unknown');
        expect(text).toContain('Update Sokmo');
        expect(text).not.toContain('Switch to the Sokmo agent');
    }
});
