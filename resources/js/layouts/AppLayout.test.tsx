// @vitest-environment happy-dom
import { act, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';
import { siteDetail } from '@/lib/siteTesting';

import { editTheme } from '@/hooks/useTheme';
import { teamClient } from '@/lib/shownTeam';
import AppLayout from './AppLayout';

const page = vi.hoisted(() => ({ url: '/servers', component: 'Servers/Index', props: {} as Record<string, unknown> }));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: ({ href, children, ...rest }: { href: string; children: ReactNode }) => (
        <a
            href={href}
            aria-label={(rest as { 'aria-label'?: string })['aria-label']}
            aria-current={(rest as { 'aria-current'?: 'page' })['aria-current']}
        >
            {children}
        </a>
    ),
    usePage: () => page,
}));

const team = { id: 'team', name: 'Bluebird', role: 'owner' };
const people = { auth: { user: { id: 'ada', name: 'Ada Lee', email: 'ada@example.test' } }, team, teams: [team] };
const server = { id: 'one', name: 'web', status: 'ready', role: 'app', provider: 'custom' };

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    window.innerWidth = 1366;
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    act(() => editTheme({ menu: undefined }));
    document.body.replaceChildren();
    localStorage.clear();
    vi.unstubAllGlobals();
});
function open(component: string, url: string, props: Record<string, unknown> = {}) {
    Object.assign(page, { component, url, props: { ...people, ...props } });
    act(() => root.render(<AppLayout>page</AppLayout>));
}
const main = () => document.querySelector('aside[aria-label="Sidebar"]')!;
const place = (kind = 'server') => document.querySelector(`aside[aria-label="This ${kind}"]`);
const site = siteDetail({ server_id: 'one' });
const wide = () => main().className.includes('w-[232px]');
const fold = () =>
    act(() => {
        window.dispatchEvent(new KeyboardEvent('keydown', { key: 'b', metaKey: true, bubbles: true }));
    });

it('sends the team of the page on the screen until the next page is there', async () => {
    const request = vi.fn().mockResolvedValue({ status: 200, data: '', headers: {} });
    const save = async () => {
        await teamClient({ request }).request({ method: 'post', url: '/projects' });
        return request.mock.lastCall![0].headers?.['X-Sokmo-Team'];
    };
    open('Projects/Index', '/projects');
    expect(await save()).toBe('team');

    // The answer for another page has arrived, with another team, and its code is still loading.
    const next = { url: '/servers', component: 'Servers/Index', props: { ...people, team: { ...team, id: 'client' } } };
    document.dispatchEvent(new CustomEvent('inertia:beforeUpdate', { detail: { page: next } }));
    expect(await save()).toBe('team');

    open('Servers/Index', '/servers', next.props);
    expect(await save()).toBe('client');
});

it('gives the menu its own colours, and what opens from it over the page those of the page', () => {
    const account = () => document.querySelector('[popover][aria-label="Account"]')!;
    const switcher = () => act(() => main().querySelector<HTMLButtonElement>('[aria-haspopup="dialog"]')!.click());
    const dialog = () => document.querySelector('dialog[open]')!;
    open('Servers/Index', '/servers');
    expect([main().hasAttribute('data-theme'), main().getAttribute('style')]).toEqual([false, null]);
    expect(main().className).not.toContain('own-colours');
    expect(account().closest('[data-theme]')).toBe(document.documentElement);

    act(() => editTheme({ menu: '#f3e9d2' }));
    expect(main().getAttribute('data-theme')).toBe('light');
    expect(main().className).toContain('own-colours');
    expect((main() as HTMLElement).style.getPropertyValue('--s-menu')).toBe('#f3e9d2');
    expect(document.documentElement.dataset.theme).toBe('dark');
    expect(account().closest('[data-theme]')).toBe(document.documentElement);

    // Beside the menu of a server the teams are in a dialog, and that is over the page too.
    open('Servers/Show', '/servers/one', { server, sites: [], tab: 'overview' });
    expect(place()!.closest('[data-theme]')).toBe(document.documentElement);
    switcher();
    expect(dialog().closest('[data-theme]')).toBe(document.documentElement);
});

it('keeps an open form and its words when the menu gets a colour in another tab, and when it loses it', () => {
    open('Servers/Index', '/servers');
    const press = (name: string) =>
        act(() =>
            [...document.querySelectorAll<HTMLButtonElement>('button')]
                .find((one) => one.textContent === name)!
                .click(),
        );
    act(() => main().querySelector<HTMLButtonElement>('[aria-expanded="false"][data-roving]')!.click());
    press('New workspace');
    const field = () => document.querySelector<HTMLInputElement>('dialog[open] input')!;
    const before = field();
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(before, 'Acme production');
    act(() => void before.dispatchEvent(new Event('input', { bubbles: true })));
    for (const menu of ['accent', undefined] as const) {
        act(() => editTheme({ menu }));
        expect(field()).toBe(before);
        expect(field().value).toBe('Acme production');
    }
});

it('folds the main menu beside the menu of a server and keeps the choice for other pages', () => {
    open('Servers/Index', '/servers');
    expect(wide()).toBe(true);
    expect(place()).toBeNull();

    open('Servers/Show', '/servers/one', { server, sites: [], tab: 'overview' });
    expect(wide()).toBe(false);
    expect(main().compareDocumentPosition(place()!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(main().querySelector('[aria-label="Expand sidebar"]')).toBeNull();
    const menu = place();
    fold();

    // The same menu stays while its pages change.
    open('Servers/Show', '/servers/one/access', { server, sites: [], tab: 'access' });
    expect(place()).toBe(menu);

    open('Servers/Index', '/servers');
    expect(wide()).toBe(true);
    fold();
    expect(wide()).toBe(false);
    open('Servers/Show', '/servers/one', { server, sites: [], tab: 'overview' });
    open('Servers/Index', '/servers');
    expect(wide()).toBe(false);
});

it('has no second menu while a server is being set up', () => {
    open('Servers/Show', '/servers/one', { server: { ...server, status: 'waiting' }, sites: [], tab: null });
    expect(place()).toBeNull();
    expect(wide()).toBe(true);
});

it('has the same menu on every page of a site and on its deploys', () => {
    open('Sites/Show', '/sites/shop', { site, tab: 'overview' });
    const menu = place('site');
    const current = () => {
        const link = menu!.querySelector('nav [aria-current]');
        return [link?.textContent, link?.getAttribute('aria-current')];
    };
    expect(wide()).toBe(false);
    expect(current()).toEqual(['Overview', 'page']);
    expect(menu!.querySelector('a')?.getAttribute('aria-label')).toBe('Back to Sites');

    open('Sites/Show', '/sites/shop/logs', { site, tab: 'logs' });
    expect(place('site')).toBe(menu);
    expect(current()).toEqual(['Logs', 'page']);

    open('Deployments/Show', '/deployments/one', { site });
    expect(place('site')).toBe(menu);
    expect(current()).toEqual(['Deployments', 'true']);
    // The page of the deploy has the way to the deployments, so the menu leads out of the site.
    expect(menu!.querySelector('a')?.getAttribute('aria-label')).toBe('Back to Sites');
});

it.each([
    ['/sites/shop/deployments?page=2', 'Deployments', 'Sites', '/sites'],
    ['/sites/shop/environment', 'Environment of shop', 'Environment', '/sites/shop/environment'],
    ['/servers/one', 'web', 'web', '/servers/one'],
])('leads from a deploy to where somebody came from, when that is not the page above (%s)', (href, label, says, to) => {
    const stops = [{ href, label, scroll: 0 }];
    sessionStorage.setItem('sokmo:trail', JSON.stringify({ to: '/deployments/one', workspace: 'ada:team', stops }));
    open('Deployments/Show', '/deployments/one', { site });
    const back = place('site')!.querySelector('a')!;
    expect([back.getAttribute('aria-label'), back.getAttribute('href')]).toEqual([`Back to ${says}`, to]);
});

it('has no second menu for a site that is being deleted', () => {
    open('Sites/Show', '/sites/shop', { site: { ...site, removing: true }, tab: 'overview' });
    expect(place('site')).toBeNull();
    open('Deployments/Show', '/deployments/one', { site: { ...site, removing: true } });
    expect(place('site')).toBeNull();
    expect(wide()).toBe(true);
});

it('still leads back to the server that a site was opened from after a reload', () => {
    const trail = {
        to: '/sites/shop',
        workspace: 'ada:team',
        stops: [{ href: '/servers/one/sites?q=shop', label: 'web', scroll: 0 }],
    };
    const backs = () =>
        [...document.querySelectorAll('a[aria-label="Back to web"]')].map((a) => a.getAttribute('href'));
    sessionStorage.setItem('sokmo:trail', JSON.stringify(trail));
    open('Sites/Show', '/sites/shop', { site, tab: 'overview' });
    expect(backs().length).toBeGreaterThan(0);
    expect(new Set(backs())).toEqual(new Set(['/servers/one/sites?q=shop']));
    act(() => root.unmount());
    // Signed out: nothing stays.
    expect(sessionStorage.getItem('sokmo:trail')).toBeNull();

    // Of another team, or of another page, it says nothing.
    for (const other of [
        { ...trail, workspace: 'ada:other' },
        { ...trail, to: '/sites/blog' },
    ]) {
        sessionStorage.setItem('sokmo:trail', JSON.stringify(other));
        root = createRoot(document.body.appendChild(document.createElement('div')));
        open('Sites/Show', '/sites/shop', { site, tab: 'overview' });
        expect(backs()).toEqual([]);
        if (other.to === '/sites/blog') break;
        act(() => root.unmount());
    }
});
