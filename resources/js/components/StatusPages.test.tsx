// @vitest-environment happy-dom
import { http, router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import CreateStatusPage from '@/pages/StatusPages/Create';
import EditStatusPage from '@/pages/StatusPages/Edit';
import StatusPagesIndex from '@/pages/StatusPages/Index';
import ShowStatusPage from '@/pages/StatusPages/Show';
import { defaultLook } from '@/lib/statusPages';
import type { SiteIncident, StatusPageDetail, StatusPageImage } from '@/types/models';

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
    {
        id: 'shop',
        name: 'shop',
        domain: 'shop.example.com',
        project_id: 'acme',
        project: 'Acme',
        server_id: 'one',
        server: 'web-1',
    },
    {
        id: 'blog',
        name: 'blog',
        domain: 'blog.example.com',
        project_id: 'acme',
        project: 'Acme',
        server_id: 'two',
        server: 'web-2',
    },
    {
        id: 'wiki',
        name: 'wiki',
        domain: 'wiki.example.org',
        project_id: 'tools',
        project: 'Tools',
        server_id: 'two',
        server: 'web-2',
    },
];

const acme: StatusPageDetail = {
    id: 'acme',
    name: 'Acme',
    url: 'https://panel.example.com/status/acme',
    published: true,
    indexable: false,
    state: 'down',
    headline: 'Down now: Shop',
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
    Array.from(document.querySelectorAll<HTMLInputElement>('[data-site] input[data-name]'), (input) => input.value);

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

const box = (id: string) => document.querySelector<HTMLInputElement>(`#choose-${id}`)!;

it('starts from a project, and names the page after what is chosen until somebody writes a name', () => {
    const render = (key: string, chosen: string[]) =>
        act(() => root.render(<CreateStatusPage key={key} slug="k3v9x2m1q8zp" sites={sites} chosen={chosen} />));
    const name = () => document.querySelector<HTMLInputElement>('input[placeholder="Acme status"]')!;
    render('project', ['shop', 'blog']);
    expect(name().value).toBe('Acme status');
    expect(box('all-acme').checked).toBe(true);
    expect(text()).toContain('2 of 3 chosen');

    act(() => box('blog').click());
    expect(name().value).toBe('shop status');
    expect(box('all-acme').indeterminate).toBe(true);
    act(() => box('all-acme').click());
    act(() => box('all-tools').click());
    expect(name().value).toBe('');
    type(name(), 'All of it');
    act(() => box('all-tools').click());
    expect(name().value).toBe('All of it');

    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    act(() => button('Create page')!.click());
    expect(post.mock.lastCall![1]).toMatchObject({
        name: 'All of it',
        slug: 'k3v9x2m1q8zp',
        sites: [{ id: 'shop' }, { id: 'blog' }],
    });

    render('empty', []);
    act(() => button('Create page')!.click());
    expect(text()).toContain('Give the page a name.');
    expect(text()).toContain('Choose at least one site.');
    expect(post).toHaveBeenCalledTimes(1);
});

it('keeps many sites closed under their servers, and stops at the most a page can show', () => {
    const many = Array.from({ length: 60 }, (_, index) => ({
        id: `site-${index}`,
        name: `site-${index}`,
        domain: `site-${index}.example.com`,
        project_id: 'default',
        project: 'Default',
        server_id: `server-${index % 3}`,
        server: `web-${index % 3}`,
    }));
    const first = many.filter((site) => site.server === 'web-0').map((site) => site.id);
    act(() => root.render(<CreateStatusPage slug="k3v9x2m1q8zp" sites={many} chosen={first} />));
    // Only the server somebody came from is open.
    expect(document.querySelectorAll('[id^=choose-site-]')).toHaveLength(20);
    expect(text()).toContain('20 of 60 chosen');
    act(() => document.querySelector<HTMLButtonElement>('[aria-label="Sites of web-1"]')!.click());
    expect(document.querySelectorAll('[id^=choose-site-]')).toHaveLength(40);
    // Neither the server nor a project called Default is a name for visitors.
    expect(document.querySelector<HTMLInputElement>('input[placeholder="Acme status"]')!.value).toBe('');

    const search = document.querySelector<HTMLInputElement>('input[type=search]')!;
    type(search, 'web-2');
    expect(document.querySelectorAll('[id^=choose-site-]')).toHaveLength(20);
    type(search, '');
    act(() => button('Choose all')!.click());
    expect(text()).toContain('60 of 60 chosen, at most 50');
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    act(() => button('Create page')!.click());
    expect(post).not.toHaveBeenCalled();
    expect(text()).toContain('A page can show at most 50 sites.');
});

it('adds, orders and removes sites, and previews what the form holds', async () => {
    edit();
    const add = () => document.querySelector<HTMLSelectElement>('select[aria-label="Add a site"]')!;
    choose(add(), 'site:wiki');
    choose(add(), 'site:blog');
    expect(text()).toContain('Every site of this team is on the page.');
    expect(names()).toEqual(['Shop', 'wiki', 'blog']);

    act(() => button('Move wiki up')!.click());
    expect(names()).toEqual(['wiki', 'Shop', 'blog']);
    expect(document.querySelector('[role=status]')!.textContent).toBe('wiki is now number 1 of 3.');
    // The button that moved it is off now, so the other one has the focus.
    expect(document.activeElement).toBe(button('Move wiki down'));

    await act(() => vi.advanceTimersByTimeAsync(400));
    expect(sent().url).toBe('/status-pages/preview');
    expect(sent().data.sites.map((site: { id: string }) => site.id)).toEqual(['wiki', 'shop', 'blog']);
    expect(document.querySelector('iframe')!.getAttribute('sandbox')).toBe('allow-same-origin');

    act(() => button('Remove from the page: Shop')!.click());
    expect(names()).toEqual(['wiki', 'blog']);
});

it('offers sites that are new in the project, and does not add them by itself', () => {
    edit({ new_sites: [sites[1]] });
    expect(text()).toContain('New since the last save: blog');
    expect(names()).toEqual(['Shop']);
    act(() => button('Add the new sites')!.click());
    expect(names()).toEqual(['Shop', 'blog']);
    expect(text()).not.toContain('New since the last save');
});

it('opens the part with the problem, and publishes a draft with the save', () => {
    edit({ published: false });
    const put = vi.spyOn(router, 'put').mockImplementation(() => {});
    const open = () => document.querySelector('[role=tab][aria-selected=true]')!.textContent;
    const name = document.querySelector<HTMLInputElement>('#editor-details input')!;
    type(name, '');
    act(() => button('Save and publish')!.click());
    expect(put).not.toHaveBeenCalled();
    expect(open()).toContain('Details');
    type(name, 'Acme');
    act(() => button('Save and publish')!.click());
    expect(put.mock.lastCall![1]).toMatchObject({ publish: true });
});

const logo: StatusPageImage = {
    kind: 'logo',
    src: '/status-pages/acme/images/0123.png',
    width: 90,
    height: 30,
    clear_on_light: true,
    clear_on_dark: false,
};

function edit({ published = true, new_sites = [] }: { published?: boolean; new_sites?: typeof sites } = {}) {
    act(() =>
        root.render(
            <EditStatusPage
                page={{
                    id: 'acme',
                    name: 'Acme',
                    slug: 'acme',
                    published,
                    indexable: false,
                    sites: [{ id: 'shop', name: 'Shop', show_domain: false, group: 'Website' }],
                    look: {
                        ...defaultLook,
                        layout: 'cards',
                        accent: '#0b5394',
                        links: [{ label: 'Help', url: 'https://example.com/help' }],
                    },
                    images: [logo],
                }}
                address="https://panel.example.com/status/"
                sites={sites}
                new_sites={new_sites}
            />,
        ),
    );
}

function type(input: HTMLInputElement, value: string) {
    act(() => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, value);
        input.dispatchEvent(new Event('input', { bubbles: true }));
    });
}

const checked = (name: string) => document.querySelector<HTMLInputElement>(`input[name=${name}]:checked`)!.value;
const sent = () => request.mock.lastCall![0] as { url: string; method: string; data: FormData & Record<string, any> };

it('goes back to the default look after a question, and keeps the sites', async () => {
    edit();
    expect(checked('layout')).toBe('cards');
    act(() => button('Back to the default look')!.click());
    expect(text()).toContain('Go back to the default look?');
    expect(checked('layout')).toBe('cards');
    act(() => button('Use the default look')!.click());
    expect(checked('layout')).toBe('classic');
    expect(button('Back to the default look')).toBeUndefined();
    expect(document.querySelectorAll('[data-link]')).toHaveLength(0);

    const put = vi.spyOn(router, 'put').mockImplementation(() => {});
    act(() => button('Save')!.click());
    const data = put.mock.lastCall![1] as Record<string, unknown>;
    expect(data.look).toEqual(defaultLook);
    expect(data.remove_images).toEqual(['logo']);
    expect(data.sites).toEqual([{ id: 'shop', name: 'Shop', show_domain: false, group: 'Website' }]);
});

it('says what is wrong with a colour and a link, and leaves them out of the preview', async () => {
    edit();
    const colour = document.querySelector<HTMLInputElement>('input[placeholder="#0b5394"]')!;
    type(colour, 'blue');
    type(document.querySelector<HTMLInputElement>('[aria-label="Address of link 1"]')!, 'javascript:alert(1)');
    await act(() => vi.advanceTimersByTimeAsync(400));
    expect(sent().data.look).toMatchObject({ layout: 'cards', accent: null, links: [] });
    // The panel sends the picture's shape, and not the picture.
    expect(sent().data.images).toEqual([
        { kind: 'logo', width: 90, height: 30, clear_on_light: true, clear_on_dark: false },
    ]);

    const put = vi.spyOn(router, 'put').mockImplementation(() => {});
    act(() => button('Save')!.click());
    expect(put).not.toHaveBeenCalled();
    expect(text()).toContain('Write the colour as # and six digits');
    expect(text()).toContain('Start the address with https:// or http://.');
    type(colour, '#0b5394');
    expect(text()).not.toContain('Write the colour as # and six digits');
    expect(text()).toContain('Start the address with https:// or http://.');
});

it('shows a chosen picture as the server cleaned it, and sends the file when the page is saved', async () => {
    edit();
    expect(text()).toContain('stands on a white plate there');
    const input = () => document.querySelector<HTMLInputElement>('input[type=file][aria-label="Logo"]')!;
    const choose = (file: File) =>
        act(async () => {
            Object.defineProperty(input(), 'files', { configurable: true, value: [file] });
            input().dispatchEvent(new Event('change', { bubbles: true }));
            await vi.advanceTimersByTimeAsync(10);
        });

    const calls = request.mock.calls.length;
    await choose(new File([new Uint8Array(1024 * 1024 + 1)], 'big.png'));
    expect(text()).toContain('Choose a picture of at most 1 MB.');
    expect(request.mock.calls).toHaveLength(calls);

    const cleaned = { ...logo, src: 'data:image/png;base64,AAAA', clear_on_dark: true };
    request.mockResolvedValueOnce({ status: 200, headers: {}, data: JSON.stringify(cleaned) });
    const file = new File(['x'], 'logo.webp');
    await choose(file);
    expect(sent().url).toBe('/status-pages/images/preview');
    expect(sent().data.get('kind')).toBe('logo');
    expect(document.querySelector('img[src^="data:image/png"]')).not.toBeNull();
    expect(text()).not.toContain('stands on a white plate there');

    const put = vi.spyOn(router, 'put').mockImplementation(() => {});
    act(() => button('Save')!.click());
    expect(put.mock.lastCall![1]).toMatchObject({ logo: file, logo_dark: null, remove_images: [] });
});

it('publishes at once and asks before it unpublishes', () => {
    const put = vi.spyOn(router, 'put').mockImplementation(() => {});
    const show = (published: boolean) =>
        act(() =>
            root.render(
                <ShowStatusPage page={{ ...acme, published }} incidents={[]} new_sites={[]} can_manage can_deploy />,
            ),
        );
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
    act(() =>
        root.render(
            <ShowStatusPage page={acme} incidents={[outage, byHand]} new_sites={[]} can_manage={false} can_deploy />,
        ),
    );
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
    act(() =>
        root.render(
            <ShowStatusPage page={acme} incidents={[outage]} new_sites={[]} can_manage={false} can_deploy={false} />,
        ),
    );
    expect(text()).toContain('Shop is down');
    expect(button('Add a note')).toBeUndefined();
    expect(button('Open an incident')).toBeUndefined();
});
