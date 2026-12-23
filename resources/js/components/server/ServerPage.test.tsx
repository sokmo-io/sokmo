// @vitest-environment happy-dom
import { router } from '@inertiajs/react';
import { act, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, expect, it, vi } from 'vite-plus/test';

import Show from '@/pages/Servers/Show';
import { serverParts } from '@/lib/serverParts';
import type { ServerDetail, SiteUnit } from '@/types/models';
import type { ServerShowPageProps, ServerTab } from '@/types/pages';

import { FixDialog } from './FixDialog';
import { ServerPlace } from './ServerPlace';

const at = new Date().toISOString();
const { member } = vi.hoisted(() => ({ member: { id: 'team', role: 'owner' } }));

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: ({ href, className, children, ...rest }: { href: string; className?: string; children: ReactNode }) => (
        <a href={href} className={className} aria-current={(rest as { 'aria-current'?: 'page' })['aria-current']}>
            {children}
        </a>
    ),
    usePage: () => ({ props: { team: member, teams: [member] } }),
    usePoll: () => ({ start: vi.fn(), stop: vi.fn() }),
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
const site = (i: number): SiteUnit => ({
    id: `s${i}`,
    name: `site-${i}`,
    domain: `site-${i}.example.com`,
    runtime: 'rust',
    status: i === 0 ? 'down' : 'up',
});
const props = (tab: ServerTab, sites: number, more: Partial<ServerShowPageProps> = {}): ServerShowPageProps => ({
    server,
    sites: Array.from({ length: sites }, (_, i) => site(i)),
    tab,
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
    document.body.replaceChildren();
    history.replaceState(null, '', '/');
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

it('has a page for the sites only when they do not fit on the overview', () => {
    expect(parts('overview', 3).map((part) => part.href)).toEqual([
        '/servers/one',
        '/servers/one/access',
        '/servers/one/updates',
        '/servers/one/settings',
    ]);
    expect(parts('overview', 6)[1]).toMatchObject({ href: '/servers/one/sites', count: { value: 1, words: 'down' } });
    const many = page('overview', 6);
    expect(button(many)).toBe('Page: Overview1 in Sites');
    expect(many.textContent).toContain('See all 6 sites');
    // Opened by its address, the page is there.
    expect(button(page('sites', 2))).toBe('Page: Sites1 down');
});

it('says the same state on every tab and shows one part at a time', () => {
    const cards: Record<ServerTab, string> = {
        overview: 'answer-title',
        sites: 'sites-title',
        access: 'host-key',
        updates: 'system-title',
        settings: 'remove-server',
    };
    for (const tab of Object.keys(cards) as ServerTab[]) {
        const box = page(tab, 8);
        expect(box.querySelector('header')?.textContent).toContain('1 site is down');
        for (const [other, id] of Object.entries(cards)) {
            const shown = other === tab || (tab === 'overview' && other === 'sites');
            expect(box.querySelector(`#${id}`) !== null, `${id} on ${tab}`).toBe(shown);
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
    expect(links.map((link) => link.textContent)).toEqual(['Overview', 'Sites1 down', 'Access', 'Updates', 'Settings']);
    expect(links.filter((link) => link.hasAttribute('aria-current')).map((link) => link.textContent)).toEqual([
        'Access',
    ]);
    // It leads back to where someone came from, and says the state the page would say.
    expect(box.querySelector('a')?.getAttribute('href')).toBe('/projects/p');
    expect(box.querySelector('aside')?.textContent).toContain('1 site is down');
    // On that width the page is headed by its own name.
    expect(page('access', 8).querySelector('h1 .max-lg\\:hidden')?.textContent).toBe('Access');
});

it('keeps what only managers do away from the others', () => {
    member.role = 'viewer';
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
    expect(button(down)).toBe('Page: Overview1 in Updates');
    const silent = page('overview', 1, {
        reading,
        server: { ...server, provider: 'digitalocean', unreachable_since: at },
    });
    expect(silent.textContent).toContain(
        'Check first that it runs at DigitalOcean, and that its firewall lets Sokmo in on port 22.',
    );
    expect(silent.textContent).not.toMatch(/needs a restart|Remove server|1 to do/);
    const updates = page('updates', 1, { reading, server: { ...server, unreachable_since: at } });
    expect(updates.textContent).toMatch(/Needs a restart\s*Not known/);
    expect(updates.textContent).not.toContain('Get the restart command');
});

it('shows the second address with a copy button, and says when nothing answers there', () => {
    const header = (more: Partial<ServerDetail>) =>
        page('overview', 1, { server: { ...server, ...more } }).querySelector('header')!;
    const copies = (box: Element) => box.querySelectorAll('button[aria-label^="Copy IP address"]').length;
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
