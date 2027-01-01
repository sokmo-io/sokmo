// @vitest-environment happy-dom
import { router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { guideHref } from '@/lib/guides';
import type { FirstRun, FirstRunKey, FirstRunStep } from '@/types/shared';
import { FirstRunChecklist, NextStep, ShowFirstRun, SitesEmpty } from './FirstRun';

const props = vi.hoisted(() => ({
    team: { id: 'a', name: 'Acme' },
    teams: [{ id: 'a', name: 'Acme', role: 'owner' }],
    projects: [],
    first_run: null as unknown,
}));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    usePage: () => ({ props, component: 'Overview', url: '/' }),
}));

const keys: FirstRunKey[] = ['security', 'server', 'github', 'site', 'deploy', 'notifications', 'storage'];
const hrefs: Partial<Record<FirstRunKey, string>> = {
    security: '/settings/security',
    server: '/servers/create',
    github: '/github',
    site: '/sites/create',
    notifications: '/notifications',
    storage: '/storage',
};

/** The five steps up to `next` are done, the ones after it blocked. */
function runAt(
    next: FirstRunKey,
    changes: Partial<Record<FirstRunKey, Partial<FirstRunStep>>> = {},
    rest: Partial<FirstRun> = {},
): FirstRun {
    const at = keys.indexOf(next);
    return {
        hidden: false,
        next,
        steps: keys.map((key, index) => {
            const optional = index > 4;
            return {
                key,
                state: optional || index === at ? 'todo' : index < at ? 'done' : 'blocked',
                optional,
                allowed: true,
                started: false,
                href: hrefs[key],
                ...changes[key],
            };
        }),
        ...rest,
    };
}

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    props.first_run = null;
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

const text = () => document.body.textContent;
const current = () => document.querySelectorAll('[aria-current="step"]');

it('gives the main button to the next step only', () => {
    act(() => root.render(<FirstRunChecklist run={runAt('server', { github: { state: 'todo' } })} />));
    expect(current()).toHaveLength(1);
    expect(current()[0].querySelector('a')?.getAttribute('href')).toBe('/servers/create');
    expect(text()).toContain('1 of 5 done');
    expect(text()).toContain('Needs a server and GitHub first.');
    const main = current()[0].querySelector('a')!.className;
    const others = [...document.querySelectorAll('li a')].filter((link) => !current()[0].contains(link));
    expect(others.map((link) => link.getAttribute('href'))).toEqual(['/github', '/notifications', '/storage']);
    for (const link of others) expect(link.className).not.toBe(main);
});

it('links to what runs and to what failed', () => {
    const running = { state: 'running', name: 'web-1', href: '/servers/1' } as const;
    act(() => root.render(<FirstRunChecklist run={runAt('github', { server: running })} />));
    expect(text()).toContain('web-1 is being set up.');
    expect(document.querySelector('a[href="/servers/1"]')?.textContent).toContain('Watch the setup');

    const failed = { state: 'failed', name: 'shop', id: '9', href: '/deployments/4' } as const;
    act(() => root.render(<FirstRunChecklist run={runAt('deploy', { deploy: failed })} />));
    expect(text()).toContain('The last deploy of shop did not go live.');
    expect(document.querySelector('a[href="/deployments/4"]')?.textContent).toContain('See what went wrong');
});

it('links to the existing site to finish setup when it needs its database login again', () => {
    const site = { started: true, name: 'shop', id: '9', href: '/sites/9' };
    act(() => root.render(<FirstRunChecklist run={runAt('site', { site })} />));
    expect(current()[0].textContent).toContain('Run setup again so shop can use its database.');
    expect(current()[0].querySelector('a')?.getAttribute('href')).toBe('/sites/9');
    expect(text()).not.toContain('Deploy now');
});

it('names who can do a step the role does not cover, without a button', () => {
    const run = runAt(
        'server',
        { server: { allowed: false, href: undefined } },
        { managers: ['Dana Reyes', 'Alex Kim'] },
    );
    act(() => root.render(<FirstRunChecklist run={run} />));
    expect(current()[0].textContent).toContain('Ask Dana Reyes or Alex Kim.');
    expect(current()[0].querySelector('a, button')).toBeNull();
});

it('points an empty page to the step that comes first, also when the checklist is hidden', () => {
    props.first_run = runAt('security', { server: { state: 'todo' } }, { hidden: true });
    act(() => root.render(<SitesEmpty />));
    expect(text()).toContain('Add a server first: connect a machine you have');
    expect(document.querySelector('a:not([target])')?.getAttribute('href')).toBe('/servers/create');
    expect(document.querySelector('a[target]')?.getAttribute('href')).toBe(guideHref('first-site'));

    props.first_run = runAt('site');
    act(() => root.render(<SitesEmpty key="site" />));
    expect(text()).toContain('Pick a repository and a domain.');
    expect(text()).not.toContain('first:');
    expect(document.querySelector('a:not([target])')?.getAttribute('href')).toBe('/sites/create');
});

it('says what comes next only on the page of a finished step', () => {
    props.first_run = runAt('site');
    act(() => root.render(<NextStep after="github" />));
    expect(text()).toContain('GitHub is connected. Next: pick a repository and a domain.');

    props.first_run = runAt('github');
    act(() => root.render(<NextStep key="todo" after="github" />));
    expect(text()).toBe('');

    props.first_run = runAt('server', { storage: { state: 'failed' } });
    act(() => root.render(<NextStep key="failed" after="storage" />));
    expect(text()).toBe('');

    props.first_run = runAt('site', {}, { hidden: true });
    act(() => root.render(<NextStep key="hidden" after="github" />));
    expect(text()).toBe('');
});

it('hides for this person and comes back from Help', () => {
    const put = vi.spyOn(router, 'put').mockImplementation(() => {});
    const press = (label: string) =>
        act(() =>
            [...document.querySelectorAll('button')].find((button) => button.textContent?.startsWith(label))!.click(),
        );
    act(() => root.render(<FirstRunChecklist run={runAt('server')} />));
    press('Hide');
    expect(put).toHaveBeenLastCalledWith('/first-run', { hidden: true }, expect.anything());

    props.first_run = runAt('server');
    act(() => root.render(<ShowFirstRun key="shown" />));
    expect(text()).toBe('');
    props.first_run = runAt('server', {}, { hidden: true });
    act(() => root.render(<ShowFirstRun key="hidden" />));
    press('Show it');
    expect(put).toHaveBeenLastCalledWith('/first-run', { hidden: false }, expect.anything());
});

it('offers the choice of where sites run only when the server step leads to the first site', () => {
    act(() => root.render(<FirstRunChecklist run={runAt('server', { server: { href: '/sites/create' } })} />));
    const link = current()[0].querySelector('a')!;
    expect(link.getAttribute('href')).toBe('/sites/create');
    expect(link.textContent).toContain('Choose where sites run');
    expect(text()).not.toContain('Add a server');
    act(() => root.render(<FirstRunChecklist run={runAt('server')} />));
    expect(current()[0].querySelector('a')!.textContent).toContain('Add a server');
});

it('does not ask for a server again while the panel prepares its own machine', () => {
    const server = { runs_panel: true, state: 'running', name: 'web', href: '/servers/one' } as const;
    act(() => root.render(<FirstRunChecklist run={runAt('github', { server })} />));
    expect(text()).not.toMatch(/Add a server|a few minutes/);
    expect(text()).toContain('Watch the setup');
});
