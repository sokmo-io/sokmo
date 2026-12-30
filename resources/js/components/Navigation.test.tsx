import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vite-plus/test';

import Agents from '@/pages/Agents/Index';
import GitHub from '@/pages/GitHub/Show';
import Notifications from '@/pages/Notifications/Index';
import About from '@/pages/Settings/About';
import Profile from '@/pages/Settings/Profile';
import Security from '@/pages/Settings/Security';
import SshKeys from '@/pages/Settings/SshKeys';
import Team from '@/pages/Settings/Team';
import Storage from '@/pages/Storage/Index';
import { CameFrom, ReturnLink } from './PageHeader';
import { SettingsNav } from './SettingsNav';
import { ServerCard } from './ServerRack';

const { current, page } = vi.hoisted(() => ({
    current: { id: 'active', role: 'viewer' },
    page: { url: '/settings/profile' },
}));
vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    useForm: (data: unknown) => ({ data, errors: {} }),
    usePoll: () => ({ start: vi.fn(), stop: vi.fn() }),
    usePage: () => ({
        url: page.url,
        props: {
            auth: { user: { name: 'Ada' } },
            team: { id: 'active' },
            teams: [{ id: 'other', role: 'owner' }, current],
        },
    }),
}));

it('groups the settings by account and workspace', () => {
    const html = renderToStaticMarkup(<SettingsNav />);
    const menu = Array.from(html.matchAll(/<h2[^>]*>([^<]+)<\/h2><ul[^>]*>(.*?)<\/ul>/gs), ([, label, body]) => [
        label,
        Array.from(body.matchAll(/href="([^"]+)"/g), (match) => match[1]),
    ]);
    expect(menu).toEqual([
        ['Account', ['/settings/profile', '/settings/appearance', '/settings/security', '/settings/ssh-keys']],
        ['Workspace', ['/settings/team', '/settings/about']],
    ]);
});

it.each([
    [
        '/settings/profile?from=menu',
        'Profile',
        <Profile key="Profile" two_factor={false} ssh_key_count={0} activity={[]} />,
    ],
    [
        '/settings/security',
        'Security',
        <Security
            key="Security"
            passkeys={[]}
            devices={[]}
            two_factor={{ enabled: false, pending: false, recovery_codes_left: 0 }}
        />,
    ],
    ['/settings/ssh-keys', 'SSH keys', <SshKeys key="SshKeys" keys={[]} />],
    ['/settings/team', 'Team', <Team key="Team" members={[]} />],
    ['/settings/about', 'About', <About key="About" />],
] as const)('matches the current section, breadcrumb and page heading at %s', (url, label, component) => {
    current.role = 'owner';
    page.url = url;
    const html = renderToStaticMarkup(component);
    if (label === 'Security') {
        expect(html).not.toContain('sessions-title');
        expect(html).toContain('View profile and session activity');
    }
    const href = url.split(/[?#]/)[0];
    const menu = html.match(/<nav aria-label="Settings".*?<\/nav>/s)?.[0] ?? '';
    expect(menu.match(/aria-current="page"/g)).toHaveLength(1);
    expect(menu).toContain(`href="${href}" aria-current="page"`);
    expect(menu).toContain(`aria-label="Settings section, ${label}"`);
    expect(html).toMatch(
        new RegExp(`<nav aria-label="Breadcrumb".*?>Settings<.*?>${label}</span>.*?<h1[^>]*>${label}</h1>`, 's'),
    );
});

it.each([
    ['Storage', <Storage key="Storage" connections={[]} can_manage />],
    [
        'GitHub',
        <GitHub key="GitHub" manifest="{}" register_url="https://example.test/new" webhook_url="/hook" can_manage />,
    ],
    ['AI clients', <Agents key="Agents" grants={[]} tokens={[]} sites={[]} mcp_url="/mcp" tools={[]} can_manage />],
] as const)('shows %s below Connections, with a way back to it or to unfinished work', (title, component) => {
    current.role = 'owner';
    const html = renderToStaticMarkup(component);
    expect(html).toMatch(
        new RegExp(
            `href="/connections" aria-label="Back to Connections".*?href="/connections" title="Connections".*?aria-current="page"[^>]*>${title}<.*?<h1[^>]*>${title}</h1>`,
            's',
        ),
    );

    const from = { href: '/sites/shop/environment', label: 'shop', scroll: 0 };
    const back = renderToStaticMarkup(<CameFrom.Provider value={from}>{component}</CameFrom.Provider>);
    expect(back).toContain('href="/sites/shop/environment" aria-label="Back to shop"');
    expect(back).not.toContain('Back to Connections');
});

it('shows Notifications as a page of the main menu, with a way back only to unfinished work', () => {
    current.role = 'owner';
    const component = <Notifications channels={[]} event_types={[]} deliveries={[]} channel_types={[]} can_manage />;
    const html = renderToStaticMarkup(component);
    expect(html).toMatch(/<h1[^>]*>Notifications<\/h1>/);
    expect(html).not.toContain('aria-label="Breadcrumb"');

    const from = { href: '/sites/shop/environment', label: 'shop', scroll: 0 };
    expect(renderToStaticMarkup(<ReturnLink.Provider value={from}>{component}</ReturnLink.Provider>)).toMatch(
        /href="\/sites\/shop\/environment" aria-label="Back to shop".*?>shop<\/a>.*?aria-current="page"[^>]*>Notifications</s,
    );
});

it('keeps a saved server out of the running setup progress bar', () => {
    const server = {
        id: 'draft',
        name: 'draft',
        ip_address: '192.0.2.1',
        provider: 'custom' as const,
        role: 'app_database' as const,
        size_label: null,
        provision_step: 0,
        sites: [],
    };
    const waiting = renderToStaticMarkup(<ServerCard server={{ ...server, status: 'waiting' }} />);
    expect(waiting).toContain('Waiting for setup');
    expect(waiting).not.toContain('Step 1 of 8');
    expect(renderToStaticMarkup(<ServerCard server={{ ...server, status: 'provisioning' }} />)).toContain(
        'Step 1 of 8, running',
    );
});
