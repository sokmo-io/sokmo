import { renderToStaticMarkup as render } from 'react-dom/server';
import { expect, it, vi } from 'vite-plus/test';

import { AccountMenu } from './AccountMenu';
import { ActionBar } from './ActionBar';
import { Button } from './Button';
import { ProviderChip, RuntimeChip } from './icons/Chips';
import { CameFrom, PageHeader } from './PageHeader';
import { ServerCard } from './ServerRack';
import About from '@/pages/Settings/About';
import { SettingsBackLink } from '@/layouts/SettingsLayout';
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
        /settings\/profile.*?settings\/security.*?aria-label="Light".*?aria-label="Dark".*?aria-label="System".*?href="\/logout" method="post".*?Sign out.*?About Sokmo v3.2.1.*?v3.2.1/s,
    );
    expect(html.match(/type="radio"/g)).toHaveLength(3);
    expect(html).toContain('href="/settings/appearance"');
});

it.each(['Rust', 'PHP', 'Go', 'Ubuntu', 'PostgreSQL', 'Caddy', 'Nginx'])('uses a hidden mark beside %s', (name) => {
    const html = render(<RuntimeChip runtime={name.toLowerCase()} />);
    // Two products have a logo of more than one colour.
    expect(html.includes('fill="currentColor"')).toBe(!['PostgreSQL', 'Caddy'].includes(name));
    expect(html).toContain('aria-hidden="true"');
    expect(html).toContain('</svg>' + name);
});

it('names the PHP version a site runs on, not the one its release was built with', () => {
    const chip = (runtime: string, runs: string | null, builtWith: string) =>
        render(<RuntimeChip runtime={runtime} runs={runs} builtWith={builtWith} />);
    expect(chip('php', '8.5', 'PHP 8.4.29')).toContain('</svg>PHP 8.5<');
    expect(chip('php', null, 'PHP 8.4.29')).toContain('</svg>PHP<');
    expect(chip('go', null, 'Go 1.27.1')).toContain('</svg>Go 1.27.1<');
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
        <CameFrom.Provider value={{ href: '/sites?status=down', label: 'Sites', scroll: 240 }}>
            <PageHeader title="Shop" crumbs={[{ label: 'Sites', href: '/sites' }, { label: 'Shop' }]} />
        </CameFrom.Provider>,
    );
    expect(html).toMatch(/href="\/sites\?status=down" aria-label="Back to Sites".*?href="\/sites" title="Sites"/s);
});

it('shows Back on a page below another one, also after a direct visit, and never on a page of the menu', () => {
    const below = render(<PageHeader title="Shop" crumbs={[{ label: 'Sites', href: '/sites' }, { label: 'Shop' }]} />);
    expect(below).toMatch(/href="\/sites" aria-label="Back to Sites".*?<h1/s);
    // The breadcrumb beside the arrow says "Sites" already.
    expect(below.match(/>Sites</g)).toHaveLength(1);
    expect(render(<PageHeader title="Sites" />)).not.toContain('Back to');
});

it('has Back to the part of a place on a page below it, wherever somebody came from', () => {
    const crumbs = [{ label: 'Deployments', href: '/sites/shop/deployments' }, { label: 'a133255' }];
    const backs = (href?: string, label = 'Overview') =>
        [
            ...render(
                <CameFrom.Provider value={href ? { href, label, scroll: 0 } : null}>
                    <PageHeader within title={<>A new headline</>} crumbs={crumbs} />
                </CameFrom.Provider>,
            ).matchAll(/href="([^"]+)" aria-label="Back to ([^"]+)"/g),
        ].map((found) => found.slice(1));
    expect(backs()).toEqual([['/sites/shop/deployments', 'Deployments']]);
    expect(backs('/')).toEqual([['/sites/shop/deployments', 'Deployments']]);
    // The list keeps the page and the filters that somebody chose.
    expect(backs('/sites/shop/deployments?page=2', 'Deployments')).toEqual([
        ['/sites/shop/deployments?page=2', 'Deployments'],
    ]);
    // The menu beside a part of the place has it already.
    const part = render(<PageHeader title="Shop" part="Logs" crumbs={[{ label: 'Sites', href: '/sites' }]} />);
    expect(part).not.toContain('Back to');
});

it('names where Back goes when the breadcrumb beside it says something else', () => {
    const html = render(
        <CameFrom.Provider value={{ href: '/', label: 'Overview', scroll: 0 }}>
            <PageHeader title="Shop" crumbs={[{ label: 'Sites', href: '/sites' }, { label: 'Shop' }]} />
        </CameFrom.Provider>,
    );
    expect(html).toMatch(/aria-label="Back to Overview".*?>Overview<.*?aria-label="Breadcrumb"/s);
});

it('keeps the settings breadcrumb separate from the filtered app page behind the back arrow', () => {
    const html = render(
        <SettingsBackLink.Provider value={{ href: '/sites?status=down', label: 'Sites', workspace: 'a', scroll: 140 }}>
            <About />
        </SettingsBackLink.Provider>,
    );
    const breadcrumb = html.match(/<nav aria-label="Breadcrumb".*?<\/nav>/s)?.[0] ?? '';
    expect(html).toMatch(/href="\/sites\?status=down" aria-label="Back to Sites"/);
    expect(breadcrumb).toMatch(/>Settings<.*?\/<.*?>About</s);
    expect(breadcrumb.match(/aria-current="page"/g)).toHaveLength(1);
    expect(html).toMatch(/<h1[^>]*>About<\/h1>/);
});

it('returns direct visits to Overview and keeps About credits after the running version', () => {
    const html = render(<About />);
    expect(html).toContain('href="/" aria-label="Back to Overview"');
    expect(html).toMatch(/Sokmo v3\.2\.1.*?<aside.*?Licences.*?Rust project.*?PHP Group.*?CC BY-SA 4.0/s);
});
it('pairs the sign-in column with what Sokmo does, not a decorative fleet', () => {
    const html = render(<AuthFrame>Sign in</AuthFrame>);
    expect(html).toMatch(/aria-label="What Sokmo does".*?Push to deploy.*?Safe releases.*?Built for agents/s);
    expect(html).not.toContain('Example fleet');
    expect(html).toContain('max-w-[380px]');
    // The place for a message that waits, such as a change that Sokmo could not confirm.
    expect(html).toContain('aria-label="Messages"');
});
it.each([1, 3, 4, 200])('names up to three sites on a server card and counts the rest (%i sites)', (count) => {
    const sites = Array.from({ length: count }, (_, i) => ({
        id: String(i),
        name: 'Site ' + i,
        domain: 'site' + i + '.test',
        runtime: 'go' as const,
        status: i === count - 1 && count > 3 ? ('down' as const) : ('up' as const),
        response_ms: 41,
    }));
    const html = render(
        <ServerCard
            server={{
                id: 'one',
                name: 'web',
                provider: 'hetzner',
                role: 'app_database',
                ip_address: '192.0.2.1',
                status: 'ready',
                provision_step: 8,
                size_label: null,
                sites,
            }}
        />,
    );
    expect(html.includes('href="/sites/0"')).toBe(count <= 3);
    expect(html.includes(`Sites on web: 1 down, ${count - 1} healthy`)).toBe(count > 3);
    expect(html.includes(`See all ${count} sites`)).toBe(count > 3);
    expect(html).toContain(`href="/sites/${count - 1}"`);
    expect(html.match(/href="\/sites\/\d/g)).toHaveLength(count > 3 ? 1 : count);
});

it.each([
    ['on the page', { few: true }, 'tint-chosen'],
    ['on the page and out of reach', { few: true, unreachable_since: '2026-12-26T00:00:00Z' }, 'bg-accent-muted'],
    ['in a group', {}, 'bg-accent-muted'],
])('shows that a server %s is chosen, also on a raised card', (_, { few, ...state }: Record<string, unknown>, tint) => {
    const html = render(
        <ServerCard
            few={Boolean(few)}
            selection={{ on: true, chosen: new Set(['one']), toggle: () => {} } as never}
            server={{
                id: 'one',
                name: 'web',
                provider: 'hetzner',
                role: 'app',
                ip_address: '192.0.2.1',
                status: 'ready',
                provision_step: 8,
                size_label: null,
                sites: [],
                ...state,
            }}
        />,
    );
    const names = /class="([^"]*ui-lift[^"]*)"/.exec(html)![1].split(' ');
    expect(names).toContain(`has-checked:${tint}`);
    // The light of a raised card covers a background colour.
    expect(names.includes('card-face')).toBe(tint === 'tint-chosen');
});
