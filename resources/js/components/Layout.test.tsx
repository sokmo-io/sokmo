import { renderToStaticMarkup as render } from 'react-dom/server';
import { expect, it, vi } from 'vite-plus/test';

import { AccountMenu } from './AccountMenu';
import { ActionBar } from './ActionBar';
import { Button } from './Button';
import { ProviderChip, RuntimeChip } from './icons/Chips';
import { ListOrigin, PageHeader } from './PageHeader';
import { ServerCard, SiteHealthRows } from './ServerRack';
import About from '@/pages/Settings/About';
import { AuthFrame } from './AuthFrame';

vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    usePage: () => ({ url: '/settings/about', props: { panel_version: '3.2.1' } }),
}));

it('puts the destructive action last and gives only Cancel the dialog focus marker', () => {
    const html = render(
        <ActionBar cancel={vi.fn<() => void>()} focusCancel>
            <Button variant="destructive">Remove key</Button>
        </ActionBar>,
    );
    const buttons = html.match(/<button.*?<\/button>/gs) ?? [];
    expect(buttons).toHaveLength(2);
    expect(buttons[0]).toMatch(/type="button".*?data-autofocus="true".*?Cancel/);
    expect(buttons[1]).toContain('Remove key');
    expect(buttons[1]).toContain('bg-destructive');
    expect(buttons[1]).not.toContain('data-autofocus');
});

it('orders a sticky page cancellation link before submit without moving initial focus', () => {
    const html = render(
        <ActionBar cancel="/sites" sticky>
            <Button type="submit">Create</Button>
        </ActionBar>,
    );
    expect(html).toMatch(/sticky bottom-0.*?href="\/sites".*?>Cancel<.*?type="submit".*?>Create</);
    expect(html).not.toContain('data-autofocus');
});

it.each([true, false])('keeps identity, theme, version and sign out in the account popover (rail %s)', (rail) => {
    const user = { id: 42, name: 'Ada Lee', email: 'ada.lee+work@example.org' };
    const html = render(<AccountMenu rail={rail} tip={{}} user={user} />);
    const target = html.match(/popovertarget="([^"]+)"/i)?.[1];
    expect(target).toBeTruthy();
    expect(html).toContain('id="' + target + '"');
    expect(html).toContain('aria-label="Account, Ada Lee"');
    expect(html.split('popover="auto"')[0]).not.toContain(user.email);
    expect(html).toContain(user.email);
    expect(html).toMatch(
        /settings\/profile.*?settings\/security.*?Light.*?Dark.*?System.*?Sokmo v3.2.1.*?href="\/logout" method="post".*?Sign out/s,
    );
    expect(html.match(/type="radio"/g)).toHaveLength(3);
});

it.each(['Rust', 'PHP', 'Go', 'Ubuntu', 'PostgreSQL', 'Caddy'])('uses a hidden monochrome mark beside %s', (name) => {
    const html = render(<RuntimeChip runtime={name.toLowerCase()} />);
    expect(html).toContain('fill="currentColor"');
    expect(html).toContain('aria-hidden="true"');
    expect(html).toContain('</svg>' + name);
});

it.each(['DigitalOcean', 'Hetzner', 'Vultr', 'Akamai', 'Linode', 'Google Cloud', 'UpCloud', 'AWS', 'Own server'])(
    'labels %s and distinguishes neutral glyphs',
    (name) => {
        const own = name === 'Own server';
        const html = render(<ProviderChip provider={own ? 'custom' : name.toLowerCase()} />);
        expect(html).toContain('aria-hidden="true"');
        expect(html).toContain('</svg>' + name);
        expect(html.includes('viewBox="0 0 16 16"')).toBe(own || name === 'AWS');
    },
);

it('keeps list filters on the back link and the unfiltered breadcrumb available', () => {
    const html = render(
        <ListOrigin.Provider
            value={{ path: '/sites', href: '/sites?status=down', scroll: 240, destination: '/sites/1', workspace: 'a' }}
        >
            <PageHeader title="Shop" crumbs={[{ label: 'Sites', href: '/sites' }, { label: 'Shop' }]} />
        </ListOrigin.Provider>,
    );
    expect(html).toMatch(/href="\/sites\?status=down".*?Back to Sites.*?size-11.*?href="\/sites"/s);
});

it('links a small fleet by domain with its host, latency and state', () => {
    const html = render(
        <SiteHealthRows
            cells={[
                {
                    id: 1,
                    href: '/sites/1',
                    name: 'shop.test',
                    place: 'web-01',
                    state: 'ok',
                    stateLabel: 'Healthy',
                    detail: '41 ms',
                },
            ]}
        />,
    );
    expect(html).toMatch(/href="\/sites\/1".*?shop.test.*?web-01.*?41 ms.*?Healthy/s);
});

it('credits the marks and shows the same build version on About', () => {
    const html = render(<About />);
    expect(html).toContain('Sokmo v3.2.1');
    expect(html).toMatch(/Rust project.*?PHP Group.*?CC BY-SA 4.0/s);
});
it('labels the sign-in illustration as an example', () => {
    const html = render(<AuthFrame>Sign in</AuthFrame>);
    expect(html).toContain('Example fleet');
    expect(html).not.toContain('LIVE');
});
it.each([1, 5, 6])('keeps named rows through five sites on the shared server card (%i sites)', (count) => {
    const sites = Array.from({ length: count }, (_, i) => ({
        id: String(i),
        domain: 'site' + i + '.test',
        runtime: 'go' as const,
        status: 'up' as const,
        response_ms: 41,
    }));
    const html = render(
        <ServerCard
            server={{
                id: 'one',
                name: 'web',
                provider: 'hetzner',
                ip_address: '192.0.2.1',
                status: 'ready',
                provision_step: 8,
                size_label: null,
                sites,
            }}
        />,
    );
    expect(html.includes('href="/sites/0"')).toBe(count <= 5);
    expect(html.includes('Sites on web')).toBe(count > 5);
});
