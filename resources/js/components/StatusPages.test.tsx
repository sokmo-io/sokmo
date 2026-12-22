// @vitest-environment happy-dom
import { http, router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import CreateStatusPage from '@/pages/StatusPages/Create';
import StatusPagesIndex from '@/pages/StatusPages/Index';
import ShowStatusPage from '@/pages/StatusPages/Show';
import type { SiteIncident, StatusPageDetail } from '@/types/models';

const page = vi.hoisted(() => ({
    url: '/status-pages',
    flash: {},
    props: { auth: { user: { name: 'Ada' } }, team: { id: 'a' }, teams: [{ id: 'a', name: 'Team', role: 'owner' }] },
}));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    usePage: () => page,
    usePoll: () => ({ start: () => {}, stop: () => {} }),
}));

const sites = [
    { id: 'shop', name: 'shop', domain: 'shop.example.com' },
    { id: 'blog', name: 'blog', domain: 'blog.example.com' },
];

const acme: StatusPageDetail = {
    id: 'acme',
    name: 'Acme',
    url: 'https://panel.example.com/status/acme',
    published: true,
    indexable: false,
    state: 'down',
    headline: 'Shop is down',
    sites: [
        {
            id: 'shop',
            name: 'Shop',
            domain: 'shop.example.com',
            show_domain: false,
            state: 'down',
            uptime_percent: 99.2,
        },
    ],
};

const outage: SiteIncident = {
    id: 'outage',
    site: 'Shop',
    title: 'Shop is down',
    automatic: true,
    state: 'ongoing',
    started_at: '2026-12-22T01:00:00Z',
    ended_at: null,
    duration: '12 minutes',
    notes: [],
};

let root: Root;
let request: ReturnType<typeof vi.spyOn>;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.useFakeTimers();
    request = vi
        .spyOn(http.getClient(), 'request')
        .mockResolvedValue({ status: 200, headers: {}, data: '{"html":"<main id=\\"status\\"></main>"}' });
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.useRealTimers();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

const text = () => document.body.textContent;

function button(label: string) {
    return Array.from(document.querySelectorAll('button')).find((item) => item.textContent?.trim().startsWith(label));
}

function choose(select: HTMLSelectElement, value: string) {
    act(() => {
        select.value = value;
        select.dispatchEvent(new Event('change', { bubbles: true }));
    });
}

const names = () =>
    Array.from(
        document.querySelectorAll<HTMLInputElement>('[data-site] input[type=text], [data-site] input:not([type])'),
        (input) => input.value,
    );

it('tells what a status page is for before there is one', () => {
    act(() => root.render(<StatusPagesIndex pages={[]} can_manage has_sites />));
    expect(text()).toContain('No status pages yet');
    expect(document.querySelector('a[href="/status-pages/create"]')).not.toBeNull();

    act(() => root.render(<StatusPagesIndex pages={[]} can_manage has_sites={false} />));
    expect(document.querySelector('a[href="/sites/create"]')).not.toBeNull();

    act(() => root.render(<StatusPagesIndex pages={[]} can_manage={false} has_sites />));
    expect(document.querySelector('section a')).toBeNull();
    expect(text()).toContain('Ask an owner or admin');
});

it('adds, orders and removes sites, and previews what the form holds', async () => {
    act(() =>
        root.render(<CreateStatusPage slug="k3v9x2m1q8zp" address="https://panel.example.com/status/" sites={sites} />),
    );
    expect(text()).toContain('https://panel.example.com/status/k3v9x2m1q8zp');
    act(() => button('Create page')!.click());
    expect(text()).toContain('Give the page a name.');
    expect(text()).toContain('Choose at least one site.');

    const add = () => document.querySelector<HTMLSelectElement>('select[aria-label="Add a site"]')!;
    choose(add(), 'shop');
    choose(add(), 'blog');
    expect(text()).not.toContain('Choose at least one site.');
    expect(text()).toContain('Every site of this team is on the page.');
    expect(names()).toEqual(['shop', 'blog']);

    act(() => button('Move blog up')!.click());
    expect(names()).toEqual(['blog', 'shop']);
    expect(document.querySelector('[role=status]')!.textContent).toBe('blog is now number 1 of 2.');
    // The button that moved it is off now, so the other one has the focus.
    expect(document.activeElement).toBe(button('Move blog down'));

    await act(() => vi.advanceTimersByTimeAsync(400));
    const sent = request.mock.lastCall![0] as { url: string; data: { sites: { id: string; show_domain: boolean }[] } };
    expect(sent.url).toBe('/status-pages/preview');
    expect(sent.data.sites.map((site) => [site.id, site.show_domain])).toEqual([
        ['blog', false],
        ['shop', false],
    ]);
    expect(document.querySelector('iframe')!.getAttribute('sandbox')).toBe('allow-same-origin');

    act(() => button('Remove shop')!.click());
    expect(names()).toEqual(['blog']);
});

it('publishes at once and asks before it unpublishes', () => {
    const put = vi.spyOn(router, 'put').mockImplementation(() => {});
    const show = (published: boolean) =>
        act(() => root.render(<ShowStatusPage page={{ ...acme, published }} incidents={[]} can_manage can_deploy />));
    show(false);
    expect(text()).toContain('Visitors get “not found” here until you publish the page.');
    expect(button('Copy link')).toBeUndefined();
    act(() => button('Publish')!.click());
    expect(put).toHaveBeenCalledWith('/status-pages/acme/publication', { published: true }, expect.anything());

    show(true);
    expect(button('Copy link')).toBeDefined();
    act(() => button('Unpublish')!.click());
    expect(put).toHaveBeenCalledTimes(1);
    expect(text()).toContain('Unpublish Acme?');
});

it('offers the states that fit the incident, and changes only to incidents opened by hand', () => {
    const byHand: SiteIncident = {
        ...outage,
        id: 'slow',
        title: 'Slow payments',
        automatic: false,
        state: 'identified',
    };
    act(() => root.render(<ShowStatusPage page={acme} incidents={[outage, byHand]} can_manage={false} can_deploy />));
    const states = () => Array.from(document.querySelectorAll('dialog option'), (option) => option.textContent);
    act(() => button('Add a note to Shop is down')!.click());
    expect(states()).toEqual(['Investigating', 'Identified', 'Monitoring']);
    act(() => button('Cancel')!.click());
    act(() => button('Add a note to Slow payments')!.click());
    expect(states()).toEqual(['Investigating', 'Identified', 'Monitoring', 'Resolved']);
    expect(document.querySelector<HTMLSelectElement>('dialog select')!.value).toBe('identified');

    expect(document.querySelector('[aria-label="More actions for Shop is down"]')).toBeNull();
    expect(document.querySelector('[aria-label="More actions for Slow payments"]')).not.toBeNull();
    expect(button('Edit')).toBeUndefined();
    expect(button('Unpublish')).toBeUndefined();
});

it('only shows incidents to people who may not deploy', () => {
    act(() => root.render(<ShowStatusPage page={acme} incidents={[outage]} can_manage={false} can_deploy={false} />));
    expect(text()).toContain('Shop is down');
    expect(button('Add a note')).toBeUndefined();
    expect(button('Open an incident')).toBeUndefined();
});
