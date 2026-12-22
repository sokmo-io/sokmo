// @vitest-environment happy-dom
import { router } from '@inertiajs/react';
import { act, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, expect, it, vi } from 'vite-plus/test';

import Show from '@/pages/Servers/Show';
import type { ServerDetail, SiteUnit } from '@/types/models';
import type { ServerShowPageProps, ServerTab } from '@/types/pages';

import { ServerPlace } from './ServerPlace';

const { member } = vi.hoisted(() => ({ member: { id: 'team', role: 'owner' } }));

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: ({ href, children, ...rest }: { href: string; children: ReactNode }) => (
        <a href={href} aria-current={(rest as { 'aria-current'?: 'page' })['aria-current']}>
            {children}
        </a>
    ),
    usePage: () => ({ props: { team: member, teams: [member] } }),
    usePoll: () => ({ start: vi.fn(), stop: vi.fn() }),
}));

const server: ServerDetail = {
    id: 'one',
    role: 'app_database',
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
const tabs = (box: Element) => [...box.querySelectorAll('nav[aria-label="Parts of this server"] a')];

afterEach(() => {
    member.role = 'owner';
    document.body.replaceChildren();
    history.replaceState(null, '', '/');
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

it('has a tab for the sites only when they do not fit on the overview', () => {
    expect(tabs(page('overview', 3)).map((tab) => tab.getAttribute('href'))).toEqual([
        '/servers/one',
        '/servers/one/access',
        '/servers/one/updates',
        '/servers/one/settings',
    ]);
    const many = page('overview', 6);
    expect(tabs(many)[1].getAttribute('href')).toBe('/servers/one/sites');
    expect(tabs(many)[1].textContent).toBe('Sites1 down');
    expect(many.textContent).toContain('See all 6 sites');
    // Opened by its address, the tab is there.
    expect(tabs(page('sites', 2))[1].getAttribute('aria-current')).toBe('page');
});

it('says the same state on every tab and shows one part at a time', () => {
    const parts: Record<ServerTab, string> = {
        overview: 'answer-title',
        sites: 'sites-title',
        access: 'host-key',
        updates: 'system-title',
        settings: 'remove-server',
    };
    for (const tab of Object.keys(parts) as ServerTab[]) {
        const box = page(tab, 8);
        expect(box.querySelector('header')?.textContent).toContain('1 site is down');
        for (const [other, id] of Object.entries(parts)) {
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
    expect(links.map((link) => link.getAttribute('href'))).toEqual(
        tabs(page('access', 8)).map((tab) => tab.getAttribute('href')),
    );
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
    expect(overview.textContent).not.toContain('See what fills it');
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
