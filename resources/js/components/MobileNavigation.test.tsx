// @vitest-environment happy-dom
import { router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { readFileSync } from 'node:fs';
import { ActionBar } from './ActionBar';
import { Dialog } from './Dialog';
import { MobileNavigation } from './MobileNavigation';
import { SettingsNav } from './SettingsNav';

const page = vi.hoisted(() => ({
    url: '/',
    component: 'Overview',
    props: {
        auth: { user: { name: 'Ada Lee', email: 'ada@example.test' } },
        team: { id: 'one', name: 'Bluebird' },
        teams: [{ id: 'one', name: 'Bluebird', role: 'owner' }],
        palette: {
            sites: [{ id: 'shop', name: 'Shop', domain: 'shop.test', status: 'down' }],
            servers: [{ status: 'waiting' }],
        },
    },
}));
vi.mock('@inertiajs/react', async (importOriginal) => ({
    ...(await importOriginal<typeof import('@inertiajs/react')>()),
    usePage: () => page,
}));

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    window.innerWidth = 390;
    page.props.teams[0].role = 'owner';
    const style = document.createElement('style');
    style.textContent = readFileSync('resources/css/app.css', 'utf8');
    document.head.append(style);
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    document.head.replaceChildren();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
});

it.each([
    ['/', 'Overview'],
    ['/sites/shop', 'Sites'],
    ['/servers/create', 'Servers'],
    ['/deployments/a', 'Deploys'],
    ['/audit?q=deploy', 'Deploys'],
    ['/audit', 'More'],
    ['/settings/profile', 'More'],
])('marks one active tab on %s', (url, label) => {
    page.url = url;
    act(() => root.render(<MobileNavigation />));
    const tabs = document.querySelector('nav')!;
    expect(tabs.children).toHaveLength(5);
    expect(tabs.querySelectorAll('[aria-current=page]')).toHaveLength(1);
    expect(tabs.querySelector('[aria-current=page]')?.textContent).toContain(label);
    expect(tabs.querySelector('[href="/sites"]')?.getAttribute('aria-label')).toBe('Sites, 1 site down');
    expect(tabs.querySelector('[href="/servers"]')?.getAttribute('aria-label')).toContain('1 server waiting');
    expect(tabs.querySelectorAll('span.ring-panel')).toHaveLength(2);
});

it('wraps keyboard focus inside More and restores it when Escape cancels the native dialog', () => {
    // The DOM emulator has no layout, so expose the rendered controls to trapTab.
    act(() => root.render(<MobileNavigation />));
    const more = document.querySelector('nav button') as HTMLButtonElement;
    act(() => more.click());
    const dialog = document.querySelector('dialog[open]')!;
    for (const el of dialog.querySelectorAll('button, a, input'))
        Object.defineProperty(el, 'offsetParent', { value: dialog });
    const first = dialog.querySelector('[aria-label="Close menu"]');
    const last = Array.from(dialog.querySelectorAll('button')).at(-1)!;
    expect(last.textContent).toContain('Sign out');
    expect(document.activeElement).toBe(first);
    function tab(shiftKey: boolean) {
        document.activeElement!.dispatchEvent(
            new KeyboardEvent('keydown', { key: 'Tab', shiftKey, bubbles: true, cancelable: true }),
        );
    }
    tab(true);
    expect(document.activeElement).toBe(last);
    tab(false);
    expect(document.activeElement).toBe(first);
    act(() => {
        dialog.dispatchEvent(new Event('cancel', { cancelable: true }));
    });
    expect(document.querySelector('dialog[open]')).toBeNull();
    expect(document.activeElement).toBe(more);
});

it.each([390, 430, 1024])('uses a full-width bottom sheet only below desktop at %i px', (width) => {
    window.innerWidth = width;
    act(() =>
        root.render(
            <Dialog open title="Deploy?" onClose={() => {}}>
                <ActionBar cancel={() => {}}>
                    <button>Deploy now</button>
                </ActionBar>
            </Dialog>,
        ),
    );
    const dialog = document.querySelector('dialog[open]')!;
    const style = getComputedStyle(dialog);
    expect(style.width === '100%').toBe(width < 1024);
    if (width < 1024) {
        expect(style.inset).toBe('auto 0 0');
        expect(getComputedStyle(dialog.querySelector('.action-bar')!).flexWrap).toBe('nowrap');
    }
    expect(Array.from(dialog.querySelectorAll('button'), (b) => b.textContent)).toEqual(['Cancel', 'Deploy now']);
});

it.each([
    ['More', <MobileNavigation />],
    ['Settings', <SettingsNav />],
] as const)('dismisses %s on swipe, backdrop or Escape and restores focus', (title, navigation) => {
    act(() => root.render(navigation));
    const trigger = document.querySelector<HTMLButtonElement>('nav button')!;
    act(() => trigger.click());
    const sheet = document.querySelector('dialog[open]')!;
    expect(sheet.querySelector('h2')?.textContent).toBe(title);
    function swipe() {
        const touch = { target: sheet, identifier: 1, clientX: 100, clientY: 40 };
        act(() => {
            sheet.dispatchEvent(new TouchEvent('touchstart', { bubbles: true, touches: [new Touch(touch)] }));
            sheet.dispatchEvent(
                new TouchEvent('touchmove', { bubbles: true, touches: [new Touch({ ...touch, clientY: 120 })] }),
            );
            sheet.dispatchEvent(
                new TouchEvent('touchend', { bubbles: true, changedTouches: [new Touch({ ...touch, clientY: 120 })] }),
            );
        });
    }
    sheet.scrollTop = 40;
    swipe();
    expect(sheet.hasAttribute('open')).toBe(true);
    sheet.scrollTop = 0;
    swipe();
    expect(sheet.hasAttribute('open')).toBe(false);
    expect(document.activeElement).toBe(trigger);
    act(() => trigger.click());
    act(() => {
        sheet.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    });
    expect(sheet.hasAttribute('open')).toBe(false);
    expect(document.activeElement).toBe(trigger);
    act(() => trigger.click());
    act(() => {
        sheet.dispatchEvent(new Event('cancel', { cancelable: true }));
    });
    expect(sheet.hasAttribute('open')).toBe(false);
    expect(document.activeElement).toBe(trigger);
});

it.each(['viewer', 'deployer', 'admin', 'owner'])(
    'shows permitted Settings sections for role %s and navigates on selection',
    (role) => {
        page.url = '/settings/ssh-keys?from=menu#keys';
        page.props.teams[0].role = role;
        const visit = vi.spyOn(router, 'visit').mockImplementation(() => {});
        act(() => root.render(<SettingsNav />));
        const trigger = document.querySelector<HTMLButtonElement>('nav button')!;
        expect(trigger.textContent).toBe('SSH keys');
        expect(trigger.querySelectorAll('svg')).toHaveLength(2);
        act(() => trigger.click());
        expect(trigger.getAttribute('aria-expanded')).toBe('true');
        const sheet = document.querySelector('dialog[open]')!;
        const github = role === 'admin' || role === 'owner' ? ['/settings/github'] : [];
        expect(
            Array.from(sheet.querySelectorAll('ul'), (list) => [
                document.getElementById(list.getAttribute('aria-labelledby')!)?.textContent,
                Array.from(list.querySelectorAll('a'), (link) => link.getAttribute('href')),
            ]),
        ).toEqual([
            ['Account', ['/settings/profile', '/settings/security', '/settings/ssh-keys']],
            ['Workspace', ['/settings/team', '/settings/notifications', '/settings/storage', ...github, '/agents']],
            ['Panel', ['/settings/about']],
        ]);
        const current = sheet.querySelectorAll('[aria-current="page"]');
        expect(current).toHaveLength(1);
        expect(current[0].textContent).toBe('SSH keys');
        expect(current[0].querySelectorAll('svg')).toHaveLength(2);
        act(() => sheet.querySelector<HTMLAnchorElement>('[href="/settings/team"]')!.click());
        expect(visit).toHaveBeenCalledWith('/settings/team', expect.anything());
        expect(sheet.hasAttribute('open')).toBe(false);
        expect(trigger.getAttribute('aria-expanded')).toBe('false');
        expect(document.activeElement).toBe(trigger);
    },
);

it('follows the finger while dragged and snaps back from a short slow pull', () => {
    act(() => root.render(<MobileNavigation />));
    act(() => document.querySelector<HTMLButtonElement>('nav button')!.click());
    const sheet = document.querySelector<HTMLDialogElement>('dialog[open]')!;
    Object.defineProperty(sheet, 'offsetHeight', { configurable: true, value: 600 });
    const touch = { target: sheet, identifier: 1, clientX: 100, clientY: 40 };
    act(() => {
        sheet.dispatchEvent(new TouchEvent('touchstart', { bubbles: true, touches: [new Touch(touch)] }));
        sheet.dispatchEvent(
            new TouchEvent('touchmove', { bubbles: true, touches: [new Touch({ ...touch, clientY: 70 })] }),
        );
    });
    expect(sheet.style.transform).toBe('translateY(30px)');
    expect(sheet.classList.contains('is-dragging')).toBe(true);
    act(() => {
        sheet.dispatchEvent(
            new TouchEvent('touchend', { bubbles: true, changedTouches: [new Touch({ ...touch, clientY: 70 })] }),
        );
    });
    // 30px is under a quarter of 600px; whether it closes depends on speed, so only the drag state is checked here.
    expect(sheet.style.transform).toBe('');
    expect(sheet.classList.contains('is-dragging')).toBe(false);
});
