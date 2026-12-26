import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vite-plus/test';

import type { SiteProtection } from '@/types/models';
import type { SitesProtectionPageProps } from '@/types/pages';

import SitesProtection from './Protection';

let url = '/sites/protection';
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    usePage: () => ({ url, props: {} }),
}));

const site = (at: number) => ({ id: `s${at}`, name: `site ${at}`, domain: `site-${at}.example.com` });
const some = (total: number, from = 1) => ({
    total,
    sites: Array.from({ length: Math.min(3, total) }, (_, at) => site(from + at)),
});

function page(of: Partial<SitesProtectionPageProps['counts']>, more: Partial<SitesProtectionPageProps> = {}) {
    const counts = { on: 0, watch: 0, off: 0, off_waits: 0, ...of };
    const total = counts.on + counts.watch + counts.off + counts.off_waits;
    const html = renderToStaticMarkup(
        <SitesProtection
            counts={counts}
            needs={{ alerts: { total: 0, sites: [] }, to_look_at: some(0), ready: some(0) }}
            sites={{
                rows: Array.from({ length: Math.min(50, total) }, (_, at) => ({
                    ...site(at + 1),
                    mode: 'on' as const,
                    server: { name: 'web-1', provider: 'custom' },
                })),
                page: 1,
                pages: Math.ceil(total / 50),
            }}
            only={null}
            {...more}
        />,
    );
    const links = [...html.matchAll(/href="([^"]*)"/g)].map(([, href]) => href.replaceAll('&amp;', '&'));
    return { text: html.replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' '), links };
}

it('keeps a few sites to a list, without filters and pages', () => {
    const { text, links } = page({ on: 2, watch: 0, off: 0 });
    expect(text).toContain('It is on for every site. Nothing needs you.');
    expect(links).toContain('/sites/s1/protection');
    expect(links.filter((href) => href.startsWith('/sites/protection'))).toEqual([]);
});

it('puts what needs somebody first, and leads to it', () => {
    const { text, links } = page(
        { on: 380, watch: 14, off: 6 },
        {
            needs: {
                alerts: {
                    total: 1,
                    sites: [{ site: site(9), check: 'sign_in', refused: 1265, before: 46, before_days: 7 }],
                },
                to_look_at: some(5),
                ready: some(1, 20),
            },
        },
    );
    expect(text).toContain('7 sites need a look. The other 393 need nothing now.');
    expect(text).toContain('The sign-in limit of site-9.example.com refuses far more than usual');
    expect(text).toContain('1,265 tries, 46 in the 7 days before.');
    expect(text).toContain('site 1, site 2, site 3 and 2 more.');
    expect(links).toEqual(
        expect.arrayContaining([
            '/sites/s9/protection',
            '/sites/protection?needs=to_look_at',
            '/sites/s20/protection',
            '/sites/protection?mode=off',
            '/sites/protection?page=2',
        ]),
    );
});

it('keeps the filter from page to page', () => {
    url = '/sites/protection?mode=off&page=2';
    const { links } = page({ on: 0, watch: 0, off: 400 }, { sites: { rows: [], page: 2, pages: 8 } });
    expect(links).toEqual(
        expect.arrayContaining(['/sites/protection?mode=off&page=1', '/sites/protection?mode=off&page=3']),
    );
    url = '/sites/protection';
});

it('shows one site as its picture, and says when its agent is too old', () => {
    const shop = { id: 's1', name: 'shop', runtime: 'php' as const, favicon_url: null };
    const { text, links } = page({ on: 0, watch: 0, off: 1 }, { only: { site: shop, protection: null } });
    expect(text).toContain('This needs sokmo-agent 0.16.0 or newer.');
    expect(text).not.toContain('All sites');
    expect(links).toContain('/sites/s1');
});

const shop = { id: 's1', name: 'shop', runtime: 'php' as const, favicon_url: null };
const lacks = 'This needs sokmo-agent 0.16.0 or newer.';
const at = '2026-12-25T10:00:00Z';
const limit = { on: true, per_minute: 5, steps: [5] };
const off: SiteProtection = {
    mode: 'off',
    since: at,
    web_server: 'nginx',
    watch: null,
    scanners: { on: true, has: [] },
    limits: {
        on: true,
        needs: null,
        behind: null,
        sign_in: { ...limit, path: '/login', only_watches: false, unseen: null },
        site: limit,
    },
    uploads: { on: true, arrive: { on: true, needs: null }, open: { on: true } },
    hours: [],
    counted_at: null,
    allowed: [],
    alert: null,
};
const only = (protection: SiteProtection) =>
    page({ on: 0, watch: 0, off: 0, [protection.mode]: 1 }, { only: { site: shop, protection } });

it('draws no working check for a site whose server is too old for its mode', () => {
    const watch = { started_at: at, ends_at: at, over: false };
    const { text, links } = only({ ...off, mode: 'watch', watch, needs_agent: lacks });
    expect(text).toContain(lacks);
    expect(text).not.toContain('Visitors');
    expect(links).toContain('/sites/s1/protection');
});

it.each([{}, { needs_agent: lacks }])('says that it is off only once the server took it: %j', (more) => {
    const { text } = only({ ...off, ...more });
    expect(text).toContain('Protection is off.');
    expect(text).toContain('Visitors');
    const waits = only({ ...off, ...more, off_waits: true });
    expect(waits.text).toContain('Off has not reached the server yet, so Protection can still work there.');
    expect(waits.text).not.toContain('Protection is off');
    expect(waits.text).not.toContain('Visitors');
    expect(waits.links).toContain('/sites/s1/protection');
});

it('leads to the overview of a site whose server cannot protect it yet', () => {
    const rows = [
        { ...site(1), mode: 'off' as const, server: { name: 'web-1', provider: 'custom' } },
        { ...site(2), mode: null, server: { name: 'web-2', provider: 'custom' } },
    ];
    const { text, links } = page({ on: 0, watch: 0, off: 2 }, { sites: { rows, page: 1, pages: 1 } });
    expect(links).toEqual(expect.arrayContaining(['/sites/s1/protection', '/sites/s2']));
    expect(links).not.toContain('/sites/s2/protection');
    expect(text).toContain('Not yet');
    expect(text).toContain('need sokmo-agent 0.16.0 or newer');
});

it('does not call a site off before its server took it', () => {
    const rows = [
        { ...site(1), mode: 'off_waits' as const, server: { name: 'web-1', provider: 'custom' } },
        { ...site(2), mode: 'on' as const, server: { name: 'web-2', provider: 'custom' } },
    ];
    const { text, links } = page({ on: 1, off_waits: 1 }, { sites: { rows, page: 1, pages: 1 } });
    expect(text).toContain('Waits for its server');
    expect(text).not.toContain('Off');
    expect(links).toContain('/sites/s1/protection');

    const many = page({ on: 380, off: 6, off_waits: 2 });
    expect(many.text).toContain('All 388');
    expect(many.text).toContain('Waits for its server 2');
    expect(many.links).toContain('/sites/protection?mode=off_waits');
    expect(page({ on: 380, off: 6 }).links).not.toContain('/sites/protection?mode=off_waits');
});

it('says after a restore that settings wait, and never that nothing needs you', () => {
    const { text } = page({ on: 380 }, { held: 380 });
    expect(text).toContain('The settings of 380 sites wait until you send them on their Protection tab.');
    expect(text).not.toContain('Nothing needs you');
    expect(page({ on: 2 }, { held: 1 }).text).toContain('The settings of 1 site wait');
    const ready = { alerts: { total: 0, sites: [] }, to_look_at: some(0), ready: some(3) };
    expect(page({ on: 380 }, { needs: ready }).text).toContain('The other 377 need nothing now.');
    expect(page({ on: 380 }, { needs: ready, held: 380 }).text).not.toContain('need nothing now');
});
