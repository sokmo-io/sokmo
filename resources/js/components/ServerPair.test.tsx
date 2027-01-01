// @vitest-environment happy-dom
import { router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import CreateDroplet from '@/pages/Servers/CreateDroplet';
import type { MakingPair, MakingServer } from '@/types/making';
import type { CreateDropletPageProps, ProjectLink } from '@/types/pages';

import { choices, pick } from './pickerTesting';
import { atWork, lookOf, pillOf, readyForSites } from './project/pairLook';
import { Making } from './project/Making';
import { networkWords } from './project/Wire';

const page = vi.hoisted(() => ({
    url: '/servers/create/digitalocean?servers=two',
    flash: {},
    props: {
        auth: { user: { name: 'Ada' } },
        team: { id: 'active' },
        teams: [{ id: 'active', name: 'Team', role: 'owner' }],
    },
}));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    usePage: () => page,
}));

const size = (slug: string, gb: number, price_monthly: string, family = 'Basic') => ({
    slug,
    family,
    memory_mb: gb * 1024,
    vcpus: gb,
    disk_gb: gb * 25,
    price_monthly,
    regions: ['fra1', 'ams3'],
});
const order: CreateDropletPageProps = {
    missing_address: null,
    account: { token_hint: '…abcd', token_changed_at: '2026-12-22T01:00:00Z' },
    scopes: [],
    attempt: 'attempt-1',
    again: null,
    postgres_versions: [{ version: 18, until: '2030-11-14' }],
    postgres_default: 18,
    pair_databases: [
        {
            kind: 'mysql',
            suggested: '9.7',
            versions: [
                { version: '9.7', until: '2034-04-30' },
                { version: '8.4', until: '2032-04-30' },
            ],
            least_memory_mb: 2048,
        },
        {
            kind: 'postgresql',
            suggested: '18',
            versions: [{ version: '18', until: '2030-11-14' }],
            least_memory_mb: 1024,
        },
    ],
    offer: {
        catalog: {
            regions: [
                { slug: 'fra1', name: 'Frankfurt 1' },
                { slug: 'ams3', name: 'Amsterdam 3' },
            ],
            sizes: [
                size('s-1gb', 1, '6.0'),
                size('s-2gb-fast', 2, '14.0'),
                size('s-2gb', 2, '12.0'),
                size('s-4gb', 4, '24.1'),
                size('s-8gb', 8, '48.0'),
                size('g-16gb', 16, '126.0', 'General Purpose'),
            ],
            images: [{ slug: 'ubuntu-26-04-x64', name: 'Ubuntu 26.04 LTS' }],
        },
        error: null,
        token_problem: false,
    },
};

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

const text = () => document.body.textContent ?? '';
const press = (label: string) =>
    act(() =>
        Array.from(document.querySelectorAll<HTMLElement>('button, a'))
            .find((item) => item.textContent?.trim().startsWith(label))!
            .click(),
    );
const choose = (name: string, value: string) =>
    act(() => document.querySelector<HTMLInputElement>(`input[name="${name}"][value="${value}"]`)!.click());
const chosen = (name: string) => document.querySelector<HTMLInputElement>(`input[name="${name}"]:checked`)?.value;

it('shows the price of each server and the sum before it orders both', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    act(() => root.render(<CreateDroplet {...order} />));
    expect([chosen('servers'), chosen('app_size'), chosen('database_size')]).toEqual(['two', 's-2gb', 's-4gb']);
    press('Create both servers');
    expect(text()).toContain('Pick a region.');

    pick('RegionThe same for both', 'Frankfurt 1');
    press('Create both servers');
    expect(text()).toContain('Create both servers for $36.10 a month?');
    expect(text()).toMatch(/app-1.*\$12\.00.*db-1.*\$24\.10.*Both, a month\$36\.10/);
    expect(post).not.toHaveBeenCalled();

    press('Create both for $36.10 a month');
    expect(post.mock.lastCall?.slice(0, 2)).toEqual([
        '/server-pairs',
        {
            attempt: 'attempt-1',
            project_id: undefined,
            region: 'fra1',
            image: 'ubuntu-26-04-x64',
            web_server: 'nginx',
            database_kind: 'mysql',
            database_version: '9.7',
            app: { name: 'app-1', size: 's-2gb', price_monthly: '12.0' },
            database: { name: 'db-1', size: 's-4gb', price_monthly: '24.1' },
        },
    ]);
});

it('offers each program its own versions, and only sizes it fits on', () => {
    act(() => root.render(<CreateDroplet {...order} />));
    expect(choices('MySQL version')).toEqual(['Version 9.7', 'Version 8.4']);
    expect(text()).toContain('installs PostgreSQL too');
    act(() => document.querySelectorAll<HTMLElement>('[aria-haspopup="dialog"]')[1].click());
    expect(document.querySelector('input[name="database_all_sizes"][value="s-1gb"]')).toBeNull();

    choose('database_kind', 'postgresql');
    expect(choices('PostgreSQL version')).toEqual(['Version 18']);
    expect(text()).not.toContain('installs PostgreSQL too');
    expect(document.querySelector('input[name="database_all_sizes"][value="s-1gb"]')).not.toBeNull();
});

it('puts a size from the whole list on the card, and says what the server refused', () => {
    vi.spyOn(router, 'post').mockImplementation((_address, _data, options) => {
        act(() => options?.onError?.({ 'database.size': 'The price changed. Look at it again.' }));
    });
    act(() => root.render(<CreateDroplet {...order} />));
    act(() => document.querySelectorAll<HTMLElement>('[aria-haspopup="dialog"]')[0].click());
    choose('app_all_sizes', 's-1gb');
    expect(chosen('app_size')).toBe('s-1gb');
    pick('RegionThe same for both', 'Amsterdam 3');
    press('Create both servers');
    press('Create both for');
    expect(text()).toContain('The price changed. Look at it again.');
});

it('makes one server alone as before', () => {
    act(() => root.render(<CreateDroplet {...order} />));
    choose('servers', 'part');
    expect(document.querySelectorAll('input[name="role"]')).toHaveLength(2);
    expect(chosen('role')).toBe('app');
    choose('servers', 'one');
    expect(document.querySelector('input[name="role"]')).toBeNull();
    expect(text()).toContain('Create droplet');
});

const step = (label: string, status: 'ok' | 'running' | 'failed' | 'pending' = 'ok') => ({
    key: label,
    label,
    status,
});
const server = (name: string, over: Partial<MakingServer> = {}): MakingServer => ({
    id: name,
    name,
    status: 'ready',
    web_server: 'caddy',
    region: 'fra1',
    provider: 'digitalocean',
    droplet: true,
    ip_address: '203.0.113.24',
    ssh_port: 22,
    size_label: '',
    os_version: '24.04',
    sites: 0,
    steps: [step('Create the droplet'), step('Install Caddy')],
    failure: null,
    waits_for_you: false,
    ...over,
});
const pair: MakingPair = {
    id: 'pair-1',
    state: 'connected',
    problem: null,
    message: null,
    detail: null,
    network: 'private',
    shares_network: true,
    open: false,
    can_test_again: false,
    kind: 'mysql',
    version: '9.7',
    app: server('app-1'),
    database: server('db-1'),
};
const show = (over: Partial<MakingPair>) => act(() => root.render(<Making pair={{ ...pair, ...over }} />));
const refused: MakingServer['failure'] = {
    part: 'droplet',
    message: 'DigitalOcean has no room for this size now.',
    detail: 'size unavailable',
    may_still_run: false,
    similar: null,
    url: 'https://cloud.digitalocean.com/droplets',
    scopes: null,
};

it.each([
    { state: 'unknown' },
    { network: 'unknown' },
    { state: 'failed', problem: 'unknown' },
    { state: 'failed', network: 'unknown', problem: 'database' },
] as const)('leaves an unfamiliar pair for the newer panel (%j)', (over) => {
    show(over);
    const saved = { ...pair, ...over };
    expect(text()).toContain('Unknown');
    expect(text()).toContain('app-1');
    expect(text()).toContain('db-1');
    expect(document.querySelector('a[href="/servers/app-1"]')).not.toBeNull();
    expect(document.querySelector('a[href="/servers/db-1"]')).not.toBeNull();
    expect(text()).not.toMatch(/Try again|Test again|Private network|Encrypted|Testing/);
    expect(pillOf([saved])?.label).toBe('Unknown');
    expect(networkWords({ state: 'unknown', network: null } as ProjectLink).text).toBe('Unknown');
    expect(readyForSites(saved)).toBe(false);
    expect(atWork(saved)).toBe(false);
    const waits = { ...pair.database, steps: [{ ...pair.database.steps[0], status: 'pending' as const }] };
    expect(atWork({ ...saved, database: waits })).toBe(false);
    expect(atWork({ ...saved, open: true })).toBe(true);
});

it('does not promise progress or poll for an unfamiliar installation step', () => {
    const database = server('db-1', { steps: [{ ...step('Install MySQL 9.7'), status: 'unknown' }] });
    const making: MakingPair = { ...pair, state: 'making', network: null, database };
    show(making);
    expect(text()).toContain('Unknown');
    expect(text()).not.toContain('few minutes');
    expect(atWork(making)).toBe(false);
});

it('says which server stopped, and tries only that one again', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    show({
        state: 'making',
        network: null,
        database: server('db-1', { steps: [step('Create the droplet', 'failed')], failure: refused }),
    });
    expect(text()).toContain('db-1 stopped. app-1 is ready and stays.');
    expect(text()).toContain('DigitalOcean has no room for this size now.');
    expect(document.querySelector('a[href="/servers/create/digitalocean?replaces=db-1"]')).not.toBeNull();
    press('Try again');
    expect(post.mock.lastCall?.slice(0, 2)).toEqual(['/servers/db-1/droplet', {}]);

    show({
        state: 'making',
        app: server('app-1', { failure: { ...refused, part: 'setup', may_still_run: true, detail: null } }),
    });
    press('Try again');
    expect(post.mock.lastCall?.slice(0, 2)).toEqual(['/servers/app-1/provision', { stay: true }]);

    show({ state: 'failed', problem: 'database', message: 'The database program could not be installed.' });
    press('Try again');
    expect(post.mock.lastCall?.[0]).toBe('/server-pairs/pair-1/connection');
});

it('lets a person say whether a droplet that looks alike is one of the pair', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    const url = 'https://cloud.digitalocean.com/droplets/77';
    const failure = { ...refused, message: 'It looks alike.', detail: null, may_still_run: true, similar: 77, url };
    show({ state: 'making', network: null, database: server('db-1', { failure }) });
    expect(document.querySelector(`a[href="${url}"]`)).not.toBeNull();
    expect(text()).not.toContain('Try again');
    expect(text()).not.toContain('There may be a droplet');
    press('Use this droplet');
    expect(post.mock.lastCall?.slice(0, 2)).toEqual(['/servers/db-1/droplet', { another: false, droplet: 77 }]);
    press('Create another');
    expect(post.mock.lastCall?.slice(0, 2)).toEqual(['/servers/db-1/droplet', { another: true, droplet: 77 }]);
});

it('says that nobody knows how a lost installation ended', () => {
    const database = server('db-1', { steps: [step('Install Caddy'), step('Install MySQL 9.7', 'pending')] });
    show({ state: 'making', network: null, unclear: true, database });
    expect(text()).toContain('Sokmo waits for db-1 and does not know yet how the installation ended.');
    expect(text()).not.toContain('few minutes');
    expect(text()).toContain('1 of 2');
    expect(document.querySelector('[aria-label="1 of 2 steps done"]')).not.toBeNull();
    expect(document.querySelector('[aria-label$="running"]')).toBeNull();
    // One that was in Sokmo before shows its program, and not its steps.
    show({ state: 'making', network: null, unclear: true, database: { ...database, droplet: false } });
    expect(text()).toContain('Not known yet');
    expect(text()).not.toContain('Ready for its database');
});

it('never says connected without a proof', () => {
    show({});
    expect(text()).toContain('Both servers are ready and connected.');
    expect(text()).toContain('The app server reached MySQL');

    show({ state: 'failed', problem: 'agent', network: null, message: 'The agent can’t test this yet.' });
    expect(text()).toContain('not tested yet');
    expect(text()).toContain('Test again');
    expect(text()).not.toContain('reached MySQL');

    show({ state: 'failed', problem: 'unreachable', network: null, message: 'Could not reach.' });
    expect(text()).toContain('The app server did not reach MySQL');

    show({ network: 'encrypted', shares_network: false });
    expect(text()).toContain('over the internet, encrypted');
    expect(text()).not.toContain('Private network');
});

it('knows what a pair waits for, and when to stop asking', () => {
    const running = server('app-1', { status: 'provisioning', steps: [step('Install Caddy', 'running')] });
    const making: MakingPair = { ...pair, state: 'making', network: null, app: running };
    const untested: MakingPair = { ...pair, state: 'failed', problem: 'agent' };
    const failed: MakingPair = { ...making, app: server('app-1'), database: server('db-1', { failure: refused }) };
    // Between the last step and the test is only a moment.
    expect(lookOf({ ...pair, state: 'making', network: null })).toBe('testing');
    expect([making, untested, failed, pair].map(lookOf)).toEqual(['working', 'untested', 'stopped', 'connected']);
    expect([making, untested, failed, pair].map(atWork)).toEqual([true, false, false, false]);
    expect(atWork({ ...failed, app: server('app-1', { steps: [step('Install Caddy', 'running')] }) })).toBe(true);
    expect([making, untested, failed, pair].map(readyForSites)).toEqual([false, true, false, true]);
    expect(pillOf([pair, failed])?.tone).toBe('bad');
    expect(pillOf([])).toBeUndefined();
});
