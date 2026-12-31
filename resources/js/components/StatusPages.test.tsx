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
import type { DnsTarget, SiteIncident, StatusPageDetail, StatusPageDomain, StatusPageImage } from '@/types/models';
import { choices, pick, picker } from './pickerTesting';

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
    json_url: 'https://panel.example.com/status/acme.json',
    badge_url: 'https://panel.example.com/status/acme/badge.svg',
    domain: null,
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
    site_id: 'shop',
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
    expect(text()).toContain('20 chosen, up to 50');
    act(() => document.querySelector<HTMLButtonElement>('[aria-label="Sites of web-1"]')!.click());
    expect(document.querySelectorAll('[id^=choose-site-]')).toHaveLength(40);
    // Neither the server nor a project called Default is a name for visitors.
    expect(document.querySelector<HTMLInputElement>('input[placeholder="Acme status"]')!.value).toBe('');

    const search = document.querySelector<HTMLInputElement>('input[type=search]')!;
    type(search, 'web-2');
    expect(document.querySelectorAll('[id^=choose-site-]')).toHaveLength(20);
    type(search, '');
    // More than fit are not ticked with one press.
    expect(button('Choose all')).toBeUndefined();
    act(() => document.querySelector<HTMLInputElement>('#choose-all-server-1')!.click());
    act(() => document.querySelector<HTMLInputElement>('#choose-all-server-2')!.click());
    expect(text()).toContain('60 chosen, up to 50. Take 10 off.');
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    act(() => button('Create page')!.click());
    expect(post).not.toHaveBeenCalled();
    expect(text()).toContain('A page can show at most 50 sites.');
});

it('ticks nothing for a project that is too large for a page, and says why', () => {
    const many = Array.from({ length: 180 }, (_, index) => ({
        ...sites[0],
        id: `site-${index}`,
        name: `site-${index}`,
    }));
    act(() => root.render(<CreateStatusPage slug="k3v9x2m1q8zp" sites={many} chosen={many.map((site) => site.id)} />));
    expect(document.querySelectorAll('[id^=choose-site-]:checked')).toHaveLength(0);
    expect(text()).toContain('180 sites');
    expect(text()).toContain('50');
    act(() => box('site-3').click());
    expect(text()).toContain('1 chosen, up to 50');
});

it('opens the words for visitors when somebody comes from a site that is down', () => {
    const at = (search: string) => window.history.replaceState(null, '', `/status-pages/a${search}`);
    const two = { ...acme, sites: [{ ...acme.sites[0], id: 'blog', name: 'Blog' }, ...acme.sites] };
    const show = (key: string, incidents: SiteIncident[], canDeploy = true) =>
        act(() =>
            root.render(
                <ShowStatusPage
                    key={key}
                    page={two}
                    incidents={incidents}
                    new_sites={[]}
                    can_manage={false}
                    can_deploy={canDeploy}
                />,
            ),
        );
    const dialog = () => document.querySelector('dialog[open]')?.textContent ?? '';

    at('?tell=shop');
    show('ongoing', [outage]);
    expect(dialog()).toContain('Add a note');
    expect(window.location.search).toBe('');

    at('?tell=shop');
    show('none', []);
    expect(dialog()).toContain('Open an incident');
    expect(picker('Site').textContent).toBe('Shop');

    at('?tell=shop');
    show('viewer', [outage], false);
    expect(dialog()).toBe('');
});

it('adds, orders and removes sites, and previews what the form holds', async () => {
    edit();
    pick('Add a site', 'wiki.example.org');
    pick('Add a site', 'blog.example.com');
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

const target: DnsTarget = {
    host: 'panel.example.com',
    addresses: ['203.0.113.7', '2001:db8::7'],
    wrong: ['203.0.113.99'],
};

const status: StatusPageDomain = {
    name: 'status.example.com',
    state: 'missing',
    addresses: [],
    checked_at: '2026-12-22T01:00:00Z',
    https_since: null,
    unanswered: false,
    live: false,
};

function edit({
    published = true,
    new_sites = [],
    domain = null,
}: { published?: boolean; new_sites?: typeof sites; domain?: StatusPageDomain | null } = {}) {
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
                    domain: { name: domain?.name ?? null },
                }}
                domain_status={domain}
                record={target}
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
    const states = () => choices('State');
    act(() => button('Add a note to Shop is down')!.click());
    expect(states()).toEqual(['Investigating', 'Identified', 'Monitoring']);
    act(() => button('Cancel')!.click());
    act(() => button('Add a note to Slow payments')!.click());
    expect(states()).toEqual(['Investigating', 'Identified', 'Monitoring', 'Resolved']);
    expect(picker('State').textContent).toBe('Identified');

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

const field = (label: string) =>
    Array.from(document.querySelectorAll('label')).find((one) => one.textContent === label)!
        .control as HTMLInputElement;
const recordShown = () => Array.from(document.querySelectorAll('dl dd'), (one) => one.textContent);

it('opens the own domain into its record only when there is a whole domain', () => {
    edit();
    const put = vi.spyOn(router, 'put').mockImplementation(() => {});
    expect(document.querySelector('#editor-details ol')).toBeNull();
    type(field('Own domain'), 'status.exam');
    type(field('Own domain'), 'status');
    expect(document.querySelector('#editor-details ol')).toBeNull();
    act(() => button('Save')!.click());
    expect(put).not.toHaveBeenCalled();
    expect(text()).toContain('Enter a domain, like status.example.com.');

    // People paste an address.
    type(field('Own domain'), 'https://Status.Example.com/');
    expect(recordShown()).toEqual(['CNAME', 'status', 'panel.example.com']);
    type(field('Own domain'), 'example.com');
    expect(recordShown()).toEqual(['A', '@', '203.0.113.7', 'AAAA', '@', '2001:db8::7']);
    type(field('Own domain'), 'status.example.co.uk');
    expect(recordShown()[1]).toBe('status');

    act(() => button('Save')!.click());
    const transform = put.mock.lastCall![1];
    expect(transform).toMatchObject({ domain: { name: 'status.example.co.uk' } });
});

it('copies each field of the status page DNS record separately', async () => {
    edit();
    type(field('Own domain'), 'status.example.com');
    const write = vi.spyOn(navigator.clipboard, 'writeText').mockResolvedValue();
    for (const button of document.querySelectorAll<HTMLButtonElement>('dl button')) {
        await act(async () => button.click());
    }
    expect(write.mock.calls).toEqual([['status'], ['panel.example.com']]);
});

it('keeps a domain that works to one line, and warns before it goes', () => {
    edit({ domain: { ...status, state: 'ready', live: true } });
    expect(text()).toContain('Visitors see the page at https://status.example.com.');
    expect(document.querySelector('#editor-details ol')).toBeNull();
    type(field('Own domain'), '');
    expect(text()).toContain('Links to status.example.com stop working when you save.');
});

function overview(domain: StatusPageDomain | null, more: Partial<StatusPageDetail> = {}, can_manage = true) {
    act(() =>
        root.render(
            <ShowStatusPage
                page={{ ...acme, domain, ...more }}
                incidents={[]}
                new_sites={[]}
                can_manage={can_manage}
                can_deploy={can_manage}
                record={domain && target}
            />,
        ),
    );
}

it('says what the panel sees of a domain and what to do', () => {
    vi.setSystemTime(new Date('2026-12-22T01:05:00Z'));
    overview(null);
    expect(text()).not.toContain('Own domain');

    const cases: [Partial<StatusPageDomain>, Partial<StatusPageDetail>, string][] = [
        [{ state: 'waiting', checked_at: null }, {}, 'Looking it up'],
        [{ state: 'waiting' }, {}, 'No answer from the DNS'],
        [{ state: 'missing' }, {}, 'Not found yet'],
        [{ state: 'elsewhere', addresses: ['203.0.113.99'] }, {}, 'turn the proxy off'],
        [
            { state: 'elsewhere', addresses: ['203.0.113.7', '203.0.113.99'] },
            {},
            'leads to 203.0.113.99. Change or remove it.',
        ],
        [{ state: 'proxied' }, {}, 'Behind a proxy'],
        [{ state: 'ready' }, { published: false }, 'when you publish the page'],
        [{ state: 'ready', https_since: '2026-12-22T01:00:00Z' }, {}, 'sets up HTTPS now'],
        [{ state: 'ready', https_since: '2026-12-22T00:50:00Z' }, {}, 'HTTPS does not work yet'],
        [
            {
                state: 'ready',
                https_since: '2026-12-22T00:50:00Z',
                certificate: {
                    waits: false,
                    expired: false,
                    text: 'Let’s Encrypt says:',
                    said: 'forbidden by policy',
                    until: null,
                    tried: '2026-12-22T01:00:00Z',
                    next: '2026-12-22T01:15:00Z',
                },
            },
            {},
            'No certificate yetLet’s Encrypt says: “forbidden by policy”Last try 5',
        ],
        [
            { state: 'ready', https_since: '2026-12-22T00:50:00Z', unanswered: true },
            {},
            'visitors see the page at the panel’s address',
        ],
    ];
    for (const [domain, page, expected] of cases) {
        overview({ ...status, ...domain }, page);
        expect(text()).toContain(expected);
        // Once the record is right, nobody needs to read how to add it.
        expect(document.querySelector('dl') === null).toBe(domain.state === 'ready');
    }

    overview({ ...status, state: 'ready', live: true }, { url: 'https://status.example.com' });
    expect(button('Check now')).toBeUndefined();
    expect(text()).toContain('The address on the panel sends visitors here.');
});

it('checks a domain on request until there is an answer, and only for people who can change the page', () => {
    overview(status, {}, false);
    expect(button('Check now')).toBeUndefined();
    expect(document.querySelector('dl')).toBeNull();

    overview(status);
    const post = vi.spyOn(router, 'post').mockImplementation((_url, _data, options) => {
        options?.onSuccess?.({} as never);
    });
    // Too often: it stays on the page and says so.
    post.mockImplementationOnce((_url, _data, options) => {
        expect(options?.onHttpException?.({ status: 429 } as never)).toBe(false);
    });
    act(() => button('Check now')!.click());
    expect(text()).toContain('Wait a minute, then try again.');

    act(() => button('Check now')!.click());
    expect(text()).not.toContain('Wait a minute');
    expect(post.mock.lastCall![0]).toBe('/status-pages/acme/domain/checks');
    expect(button('Check')!.getAttribute('aria-busy') ?? button('Check')!.textContent).toMatch(/true|Checking/);
    overview({ ...status, checked_at: '2026-12-22T01:01:00Z', state: 'ready' });
    expect(button('Check now')!.textContent).toContain('Check now');
    expect(button('Check now')!.getAttribute('aria-busy')).not.toBe('true');
});
