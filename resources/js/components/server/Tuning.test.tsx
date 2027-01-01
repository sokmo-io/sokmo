// @vitest-environment happy-dom
import { router } from '@inertiajs/react';
import { act, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import type { ServerDetail } from '@/types/models';
import type { TuningReport, TuningRun, TuningSite } from '@/types/tuning';

import { Tuning } from './Tuning';
import { tuned } from './tuningTesting';

const shared = vi.hoisted(() => ({ errors: {} as Record<string, string> }));
const polls = vi.hoisted(() => vi.fn());

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: ({ href, children }: { href: string; children: ReactNode }) => <a href={href}>{children}</a>,
    usePage: () => ({ url: '/servers/one/tuning', props: { errors: shared.errors } }),
    usePoll: (interval: number) => ({ start: () => polls(interval), stop: vi.fn() }),
}));

const server = { id: 'one', name: 'web-1', ssh_user: 'sokmo' } as ServerDetail;
const site = (name: string, runtime: TuningSite['runtime'] = 'php'): TuningSite => ({ id: name, name, runtime });
const run = (more: Partial<TuningRun>): TuningRun => ({
    direction: 'use',
    state: 'running',
    unfinished: true,
    error: null,
    actor: 'Dana',
    at: new Date().toISOString(),
    sites: [],
    ...more,
});

let root: Root;
let box: HTMLElement;

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    box = document.createElement('div');
    document.body.append(box);
    root = createRoot(box);
});

afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    shared.errors = {};
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    polls.mockClear();
});

function show(report: Partial<TuningReport>, manage = true, on = server): string {
    act(() => root.render(<Tuning server={on} report={tuned(report)} manage={manage} />));
    return box.textContent;
}
const say = () => box.querySelector('[role="status"]')!.textContent.trim();
const button = (name: string) =>
    [...document.querySelectorAll('button')].find((found) => found.textContent.trim() === name);
const titles = () => [...box.querySelectorAll('h2')].map((title) => title.textContent);

it('says what a press does to each site, and changes nothing before it', () => {
    const text = show({ plan: [site('shop'), site('admin'), site('api', 'rust')] });
    expect(say()).toBe('One value can be better: the way to the database.');
    expect(titles()).toEqual(['Processor', 'What changes', 'Memory', 'Use this plan', 'Already right']);
    expect(text).toContain('One short page of a test shop, not of this server');
    expect(text).toContain('For shop, admin, and api.');
    expect(text).toContain('shop and admin reload, and visitors wait a moment at most');
    expect(text).toContain('api restarts, and its visitors wait for some seconds');
    expect(button('Go back')!.disabled).toBe(true);
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    act(() => button('Use the plan')!.click());
    expect(post).toHaveBeenCalledExactlyOnceWith(
        '/servers/one/tuning',
        { direction: 'use', sites: ['shop', 'admin', 'api'] },
        expect.objectContaining({ preserveScroll: true }),
    );
});

it('shows no measurement of a PHP site when none changes', () => {
    const text = show({ plan: [site('api', 'go')] });
    expect(titles()).not.toContain('Processor');
    expect(text).not.toContain('PHP connects again');
    expect(text).toContain('Sokmo checks the site. If it stops answering, it gets its old address back');
});

it('names every site of a long plan, and which of them restart', () => {
    const plan = Array.from({ length: 40 }, (_, i) => site(`shop-${i}`, i < 5 ? 'rust' : 'php'));
    const text = show({ plan });
    expect(text).toContain('For 40 sites.');
    expect(text).toContain('35 PHP sites reload');
    expect(text).toContain('5 sites restart, and their visitors wait');
    const rows = [...box.querySelectorAll('ul[aria-label="Sites that change"] li')].map((row) => row.textContent);
    expect(rows).toHaveLength(40);
    expect(rows[0]).toBe('shop-0Restarts');
    expect(rows[5]).toBe('shop-5Reloads');
});

it('says why a site keeps its address', () => {
    const text = show({ plan: [site('shop')], stay: [{ name: 'blog', why: 'own_address' }] });
    expect(text).toContain('1 site stays as it is');
    expect(text).toContain('blogKeeps its own address');
    show({ stay: [{ name: 'blog', why: 'own_address' }] });
    expect(say()).toBe('Nothing to change now.');
    expect(show({ stay: [{ name: 'blog', why: 'old_release' }] })).toContain('blogStill runs an older release');
    show({ stay: [{ name: 'blog', why: 'mysql' }] });
    expect(say()).toBe('Everything fits this server.');
});

it('is quiet when nothing has to change', () => {
    show({});
    expect(say()).toBe('Everything fits this server.');
    expect(titles()).toEqual(['Memory', 'Already right']);
    expect(document.querySelectorAll('button')).toHaveLength(0);
});

it('does not call everything right while PostgreSQL waits for its restart', () => {
    const values = { database_memory: null, connections: null, php_processes: 16, php_code_cache: 256 };
    const text = show({ memory: null, values });
    expect(say()).toBe('Nothing to change now.');
    expect(titles()).toEqual(['Already right']);
    expect(text).not.toContain('Memory for the database');
});

it('says that a site still waits for its old address', () => {
    const error = 'Sokmo could not put the address of shop back yet. It tries again by itself.';
    const sites: TuningRun['sites'] = [
        { name: 'shop', state: 'undoing', reason: 'The server did not answer while Sokmo changed the address.' },
        { name: 'api', state: 'waiting', reason: null },
    ];
    const text = show({ run: run({ sites, error }) });
    expect(say()).toBe(`${error} It is at site 1 of 2, shop.`);
    expect(text).toContain('shopGoing back');
    expect(text).not.toContain('is back');
});

it('follows a run and offers no press meanwhile', () => {
    const sites: TuningRun['sites'] = [
        { name: 'shop', state: 'done', reason: null },
        { name: 'admin', state: 'checking', reason: null },
        { name: 'api', state: 'waiting', reason: null },
    ];
    const text = show({ plan: [site('admin'), site('api')], back: [site('shop')], run: run({ sites }) });
    expect(say()).toBe('Sokmo is changing the way to the database: site 2 of 3, admin.');
    expect(text).toContain('adminChecking');
    expect(document.querySelectorAll('button')).toHaveLength(0);
    expect(polls).toHaveBeenLastCalledWith(3000);
    show({ run: run({ sites, direction: 'back' }) });
    expect(say()).toBe('Sokmo is bringing the old way back: site 2 of 3, admin.');
    expect(box.textContent).toContain('shopOver the network');
    show({ run: run({ sites, error: 'Sokmo could not connect to web-1. It tries again by itself.' }) });
    expect(say()).toBe('Sokmo could not connect to web-1. It tries again by itself. It is at site 2 of 3, admin.');
});

it('names the site it stopped at, and why', () => {
    const reason =
        'With the new address, /up did not answer with 200. The old address is back, and the app answers again.';
    const sites: TuningRun['sites'] = [
        { name: 'shop', state: 'done', reason: null },
        { name: 'admin', state: 'kept', reason },
        { name: 'api', state: 'untouched', reason: null },
    ];
    const text = show({
        plan: [site('admin'), site('api')],
        back: [site('shop')],
        run: run({ state: 'stopped', sites }),
    });
    expect(say()).toBe('Stopped at admin.');
    expect(text).toContain(reason);
    expect(titles()).not.toContain('Processor');
    expect(text).toContain('adminOld address is back');
    expect(text).toContain('apiNot touched');
    expect(button('Use the plan')).toBeDefined();
    expect(button('Go back')!.disabled).toBe(false);
});

it('asks before it goes back, and names what somebody changed since then', () => {
    const text = show({
        direct: 2,
        back: [site('shop'), site('admin')],
        changed_since: ['blog'],
        run: run({ state: 'done', sites: [{ name: 'shop', state: 'done', reason: null }] }),
    });
    expect(say()).toBe('2 sites reach their database directly.');
    expect(titles()).toEqual(['What is in use', 'Memory', 'The plan is in use', 'Already right']);
    expect(text).toContain('blog got another address since then and keeps it.');
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    act(() => button('Go back')!.click());
    expect(post).not.toHaveBeenCalled();
    const dialog = document.querySelector('dialog')!;
    expect(dialog.textContent).toContain('Go back to the network?');
    expect(dialog.textContent).toContain('2 sites get their old address back.');
    expect(groups()).toEqual([['Reload', 'shop', 'admin']]);
    act(() => [...dialog.querySelectorAll('button')].find((found) => found.textContent.includes('Go back'))!.click());
    expect(post.mock.calls[0][1]).toEqual({ direction: 'back', sites: ['shop', 'admin'] });
});

/** What the dialog says about its sites: how they start again, and their names. */
const groups = () =>
    [...document.querySelectorAll('dialog ul')].map((list) => [
        list.getAttribute('aria-label'),
        ...[...list.children].map((name) => name.textContent),
    ]);

it('names the sites that restart and the ones that reload before it goes back', () => {
    show({ back: [site('shop'), site('api', 'rust'), site('admin')] });
    act(() => button('Go back')!.click());
    expect(document.querySelector('dialog')!.textContent).toContain('Visitors wait for some seconds');
    expect(groups()).toEqual([
        ['Restart', 'api'],
        ['Reload', 'shop', 'admin'],
    ]);
});

it('names every one of forty sites in a list that scrolls', () => {
    show({ back: Array.from({ length: 40 }, (_, i) => site(`shop-${i}`, i % 8 === 0 ? 'go' : 'php')) });
    act(() => button('Go back')!.click());
    const dialog = document.querySelector('dialog')!;
    expect(dialog.textContent).toContain('40 sites get their old address back.');
    const [restart, reload] = groups();
    expect(restart).toEqual(['Restart', 'shop-0', 'shop-8', 'shop-16', 'shop-24', 'shop-32']);
    expect(reload).toHaveLength(36);
    // The keyboard can scroll it too.
    expect(dialog.querySelector('[role="group"]')!.getAttribute('tabindex')).toBe('0');
});

it('has a sentence instead of the buttons when nobody can press', () => {
    const problem = 'This needs sokmo-agent 0.10.0 or later, and web-1 has 0.9.0.';
    expect(show({ plan: [site('shop')], problem })).toContain(problem);
    expect(document.querySelectorAll('button')).toHaveLength(0);
    expect(show({ plan: [site('shop')] }, false)).toContain('Only an owner or admin can use the plan.');
    expect(document.querySelectorAll('button')).toHaveLength(0);
    const values = { database_memory: null, connections: null, php_processes: null, php_code_cache: null };
    show({ problem: 'There is no PostgreSQL on this server, so there is nothing to change here.', postgres: false });
    expect(say()).toBe('There is no PostgreSQL on this server, so there is nothing to change here.');
    show({ values, memory: null });
    expect(say()).toBe('Sokmo has not measured this server yet.');
    expect(titles()).toEqual([]);
});

it('says why a press was refused', () => {
    shared.errors = { tuning: 'Sokmo is already changing the sites of this server.' };
    expect(show({ plan: [site('shop')] })).toContain('Sokmo is already changing the sites of this server.');
    shared.errors = { sites: 'The sites field must not have more than 5000 items.' };
    expect(show({ plan: [site('shop')] })).toContain('The sites field must not have more than 5000 items.');
});

it.each([
    run({ direction: 'unknown' }),
    run({ state: 'unknown' }),
    run({ sites: [{ name: 'shop', state: 'unknown', reason: null }] }),
    run({ state: 'unknown', sites: [{ name: 'shop', state: 'undoing', reason: null }] }),
])('leaves a change with an unknown name alone', (last) => {
    const text = show({ plan: [site('shop')], run: { ...last, unfinished: true } });
    expect(say()).toContain('Unknown');
    expect(text).not.toContain('Going back');
    expect(box.querySelector('[role="progressbar"]')).toBeNull();
    expect(button('Use the plan')).toBeUndefined();
    show({ plan: [site('shop')], run: { ...last, unfinished: false } });
    expect(button('Use the plan')).toBeDefined();
});

it.each([1, 10, 400])('shows the unfamiliar site in a run of %i sites', (count) => {
    const sites: TuningRun['sites'] = Array.from({ length: count - 1 }, (_, index) => ({
        name: `site-${index}`,
        state: 'done',
        reason: null,
    }));
    sites.push({ name: 'shop', state: 'unknown', reason: null });
    expect(show({ run: run({ sites }) })).toContain('shopUnknown');
});

it('shows the panel separately from the database only on its own server', () => {
    const memory = { total: 1963, system: 384, panel: 256, databases: 256, two: false, sites: 1067 };
    expect(show({ memory })).toMatch(/Sokmo panel256\sMB/);
    expect(show({})).not.toContain('Sokmo panel');
});
