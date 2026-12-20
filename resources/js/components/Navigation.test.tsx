import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vite-plus/test';
import { SettingsNav } from './SettingsNav';
import { ServerCard } from './ServerRack';

const { current } = vi.hoisted(() => ({ current: { id: 'active', role: 'viewer' } }));
vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    usePage: () => ({
        url: '/settings/profile',
        props: { team: { id: 'active' }, teams: [{ id: 'other', role: 'owner' }, current] },
    }),
}));

it.each(['viewer', 'deployer', 'admin', 'owner'])(
    'shows the settings sections accessible to a %s on the active team',
    (role) => {
        current.role = role;
        const html = renderToStaticMarkup(<SettingsNav />);
        for (const path of ['profile', 'security', 'ssh-keys', 'team', 'notifications', 'about']) {
            expect(html).toContain(`href="/settings/${path}"`);
        }
        expect(html).toContain('href="/agents"');
        expect(html).toMatch(
            /<select aria-label="Settings section".*?selected="">Profile.*?Notifications.*?About<\/option>/s,
        );
        expect(html.includes('href="/settings/github"')).toBe(role === 'admin' || role === 'owner');
    },
);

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
