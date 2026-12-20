import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vite-plus/test';

import Agents from '@/pages/Agents/Index';
import About from '@/pages/Settings/About';
import GitHub from '@/pages/Settings/GitHub';
import Notifications from '@/pages/Settings/Notifications';
import Profile from '@/pages/Settings/Profile';
import Security from '@/pages/Settings/Security';
import SshKeys from '@/pages/Settings/SshKeys';
import Team from '@/pages/Settings/Team';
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

it.each(['viewer', 'deployer', 'admin', 'owner'])(
    'groups the same permitted sections in the menu and picker for a %s on the active team',
    (role) => {
        current.role = role;
        const html = renderToStaticMarkup(<SettingsNav />);
        const github = role === 'admin' || role === 'owner' ? ['/settings/github'] : [];
        const groups = [
            ['Account', ['/settings/profile', '/settings/security', '/settings/ssh-keys']],
            ['Workspace', ['/settings/team', '/settings/notifications', ...github, '/agents']],
            ['Panel', ['/settings/about']],
        ];
        expect(html).toContain('<nav aria-label="Settings"');
        expect(html).toContain('<select aria-label="Settings section"');
        const picker = Array.from(html.matchAll(/<optgroup label="([^"]+)">(.*?)<\/optgroup>/gs), ([, label, body]) => [
            label,
            Array.from(body.matchAll(/value="([^"]+)"/g), (match) => match[1]),
        ]);
        const menu = Array.from(html.matchAll(/<h2[^>]*>([^<]+)<\/h2><ul[^>]*>(.*?)<\/ul>/gs), ([, label, body]) => [
            label,
            Array.from(body.matchAll(/href="([^"]+)"/g), (match) => match[1]),
        ]);
        expect(picker).toEqual(groups);
        expect(menu).toEqual(groups);
    },
);

it.each([
    ['/settings/profile?from=menu', 'Profile', <Profile two_factor={false} ssh_key_count={0} activity={[]} />],
    [
        '/settings/security',
        'Security',
        <Security two_factor={{ enabled: false, pending: false, recovery_codes_left: 0 }} />,
    ],
    ['/settings/ssh-keys', 'SSH keys', <SshKeys keys={[]} />],
    ['/settings/team', 'Team', <Team members={[]} />],
    [
        '/settings/notifications#add-channel-title',
        'Notifications',
        <Notifications channels={[]} event_types={[]} deliveries={[]} channel_types={[]} can_manage />,
    ],
    [
        '/settings/github',
        'GitHub',
        <GitHub manifest="{}" register_url="https://example.test/new" webhook_url="/hook" can_manage />,
    ],
    ['/agents#make-title', 'Agents', <Agents tokens={[]} mcp_url="/mcp" tools={[]} can_manage />],
    ['/settings/about', 'About', <About />],
] as const)('matches the current section, breadcrumb and page heading at %s', (url, label, component) => {
    current.role = 'owner';
    page.url = url;
    const html = renderToStaticMarkup(component);
    const href = url.split(/[?#]/)[0];
    const menu = html.match(/<nav aria-label="Settings".*?<\/nav>/s)?.[0] ?? '';
    expect(menu.match(/aria-current="page"/g)).toHaveLength(1);
    expect(menu).toContain(`href="${href}" aria-current="page"`);
    expect(menu).toContain(`value="${href}" selected="">${label}</option>`);
    expect(html).toMatch(
        new RegExp(`<nav aria-label="Breadcrumb".*?>Settings<.*?>${label}</span>.*?<h1[^>]*>${label}</h1>`, 's'),
    );
});

it('keeps a saved server out of the running setup progress bar', () => {
    const server = {
        id: 'draft',
        name: 'draft',
        ip_address: '192.0.2.1',
        provider: 'custom' as const,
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
