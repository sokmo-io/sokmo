// @vitest-environment happy-dom
import { act, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import AppLayout from './AppLayout';

const page = vi.hoisted(() => ({ url: '/servers', component: 'Servers/Index', props: {} as Record<string, unknown> }));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: ({ href, children, ...rest }: { href: string; children: ReactNode }) => (
        <a href={href} aria-label={(rest as { 'aria-label'?: string })['aria-label']}>
            {children}
        </a>
    ),
    usePage: () => page,
}));

const team = { id: 'team', name: 'Bluebird', role: 'owner' };
const people = { auth: { user: { id: 'ada', name: 'Ada Lee', email: 'ada@example.test' } }, team, teams: [team] };
const server = { id: 'one', name: 'web', status: 'ready', role: 'app' };

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    window.innerWidth = 1366;
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    localStorage.clear();
    vi.unstubAllGlobals();
});
function open(component: string, url: string, props: Record<string, unknown> = {}) {
    Object.assign(page, { component, url, props: { ...people, ...props } });
    act(() => root.render(<AppLayout>page</AppLayout>));
}
const main = () => document.querySelector('aside[aria-label="Sidebar"]')!;
const place = () => document.querySelector('aside[aria-label="This server"]');
const wide = () => main().className.includes('w-[232px]');
const fold = () =>
    act(() => {
        window.dispatchEvent(new KeyboardEvent('keydown', { key: 'b', metaKey: true, bubbles: true }));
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
