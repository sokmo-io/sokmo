// @vitest-environment happy-dom
import { http, router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import CreateDroplet from '@/pages/Servers/CreateDroplet';
import Show from '@/pages/Servers/Show';
import type { DropletDetail, ServerDetail } from '@/types/models';
import type { CreateDropletPageProps } from '@/types/pages';
import { pick } from './pickerTesting';

const page = vi.hoisted(() => ({
    url: '/servers/create/digitalocean',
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
    usePoll: () => ({ start: vi.fn(), stop: vi.fn() }),
}));

const size = (slug: string, family: string, price_monthly: string, regions: string[]) => ({
    slug,
    family,
    memory_mb: 1024,
    vcpus: 1,
    disk_gb: 25,
    price_monthly,
    regions,
});
const props: CreateDropletPageProps = {
    missing_address: null,
    account: { token_hint: '…abcd', token_changed_at: '2026-12-22T01:00:00Z' },
    scopes: ['droplet:create', 'droplet:read'],
    attempt: 'attempt-1',
    again: null,
    postgres_versions: [
        { version: 18, until: '2030-11-14' },
        { version: 17, until: '2029-11-08' },
    ],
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
                { slug: 'ams3', name: 'Amsterdam 3' },
                { slug: 'nyc3', name: 'New York 3' },
            ],
            sizes: [
                size('s-1vcpu-1gb', 'Basic', '5.0', ['ams3', 'nyc3']),
                size('g-2vcpu-8gb', 'General Purpose', '63.0', ['nyc3']),
            ],
            images: [
                { slug: 'ubuntu-26-04-x64', name: 'Ubuntu 26.04 LTS' },
                { slug: 'ubuntu-24-04-x64', name: 'Ubuntu 24.04 LTS' },
            ],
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
function button(label: string) {
    return Array.from(document.querySelectorAll<HTMLElement>('button, a')).find((item) =>
        item.textContent?.trim().startsWith(label),
    );
}
function field(label: string) {
    const found = Array.from(document.querySelectorAll('label')).find((item) => item.textContent?.trim() === label);
    return document.getElementById(found!.htmlFor) as HTMLInputElement;
}
function fill(control: HTMLInputElement, value: string) {
    act(() => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(control, value);
        control.dispatchEvent(new Event('input', { bubbles: true }));
    });
}

it('asks for a token with exactly the listed scopes, and never sends an empty one', () => {
    const request = vi.spyOn(http.getClient(), 'request');
    act(() => root.render(<CreateDroplet {...props} account={null} offer={undefined} />));
    const scopes = document.querySelectorAll('[aria-label="Scopes"] li');
    expect(Array.from(scopes, (item) => item.textContent)).toEqual(props.scopes);
    expect(field('Personal access token').type).toBe('password');
    act(() => button('Connect account')!.click());
    expect(text()).toContain('Paste the token.');
    expect(request).not.toHaveBeenCalled();
});

it('shows the price before it creates one droplet with the same attempt', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    act(() => root.render(<CreateDroplet {...props} />));
    act(() => button('Create droplet')!.click());
    expect(text()).toContain('Pick a region.');
    expect(text()).toContain('Pick a size.');

    fill(field('Name'), 'sg-prod-1');
    pick('Region', 'New York 3');
    act(() => document.querySelector<HTMLInputElement>('input[value="s-1vcpu-1gb"]')!.click());
    act(() => button('Create droplet')!.click());
    expect(post).not.toHaveBeenCalled();
    expect(text()).toContain('Create sg-prod-1 for $5.00 a month?');
    expect(text()).toContain('DigitalOcean bills you, not Sokmo');

    act(() => button('Create for $5.00 a month')!.click());
    expect(post).toHaveBeenCalledOnce();
    expect(post.mock.calls[0][0]).toBe('/servers/droplets');
    expect(post.mock.calls[0][1]).toMatchObject({
        attempt: 'attempt-1',
        name: 'sg-prod-1',
        region: 'nyc3',
        size: 's-1vcpu-1gb',
        image: 'ubuntu-26-04-x64',
        web_server: 'nginx',
        price_monthly: '5.0',
    });
});

it('keeps the web server when a failed droplet is made again', () => {
    const again = {
        server_id: 'one',
        name: 'sg-prod-1',
        role: 'app' as const,
        web_server: 'caddy' as const,
        postgres_version: 18,
        region: 'nyc3',
        image: 'ubuntu-26-04-x64',
        paired: false,
    };
    const picked = () => document.querySelector<HTMLInputElement>('input[name="web_server"]:checked')?.value;
    act(() => root.render(<CreateDroplet {...props} again={again} />));
    expect(picked()).toBe('caddy');
    act(() => document.querySelector<HTMLInputElement>('input[name="role"][value="database"]')!.click());
    expect(picked()).toBeUndefined();

    // What a database server has on record was never a choice.
    act(() => root.render(<CreateDroplet key="two" {...props} again={{ ...again, role: 'database' }} />));
    act(() => document.querySelector<HTMLInputElement>('input[name="role"][value="app"]')!.click());
    expect(picked()).toBe('nginx');
});

it('only offers sizes the region has, and drops a choice it lacks', () => {
    act(() => root.render(<CreateDroplet {...props} />));
    pick('Region', 'New York 3');
    pick('Type', 'General Purpose');
    act(() => document.querySelector<HTMLInputElement>('input[value="g-2vcpu-8gb"]')!.click());
    pick('Region', 'Amsterdam 3');
    expect(document.querySelector('input[value="g-2vcpu-8gb"]')).toBeNull();
    expect(document.querySelector('input[name="size"]:checked')).toBeNull();
});

it('says why nothing loads and offers a new token', () => {
    const error = 'DigitalOcean did not accept the token.';
    act(() => root.render(<CreateDroplet {...props} offer={{ catalog: null, error, token_problem: true }} />));
    expect(document.querySelector('[role="alert"]')?.textContent).toContain(error);
    act(() => button('Replace token')!.click());
    expect(document.querySelector('dialog[open]')?.textContent).toContain('Replace the DigitalOcean token');
});

const droplet: DropletDetail = {
    state: 'asking',
    problem: null,
    message: null,
    detail: null,
    region: 'New York 3',
    size: 's-1vcpu-1gb',
    price_monthly: '5.0',
    ip_address: null,
    tag: 'sokmo-1',
    url: 'https://cloud.digitalocean.com/droplets',
    created: false,
    similar: null,
    may_still_run: true,
    stalled: false,
};
function show(changes: Partial<DropletDetail>, can_manage = true, server: Partial<ServerDetail> = {}) {
    const detail = {
        id: 'one',
        role: 'app_database',
        name: 'sg-prod-1',
        ip_address: '0.0.0.0',
        status: 'waiting',
        provider: 'digitalocean',
        size_label: null,
        provision_step: 0,
        droplet: { ...droplet, ...changes },
        ...server,
    } as ServerDetail;
    act(() => root.render(<Show server={detail} sites={[]} steps={[]} can_manage={can_manage} />));
}

it('follows the droplet until it connects', () => {
    show({});
    expect(document.querySelector('[role="img"]')?.getAttribute('aria-label')).toBe('Step 1 of 11, running');
    expect(button('Try again')).toBeUndefined();
    expect(button('Remove server')).toBeUndefined();
    show({ state: 'active', created: true });
    expect(document.querySelector('[role="img"]')?.getAttribute('aria-label')).toBe('Step 3 of 11, running');
    show({ state: 'active', created: true, stalled: true });
    expect(button('Get a new command')).toBeDefined();
    expect(button('Open DigitalOcean')?.getAttribute('href')).toBe(droplet.url);
});

it('lets a person say whether a droplet that looks alike is this server', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    const url = 'https://cloud.digitalocean.com/droplets/77';
    const similar = { state: 'failed', problem: 'similar', message: 'It looks alike.', url, similar: 77 } as const;
    show(similar);
    expect(text()).toContain('It looks alike.');
    expect(button('Open DigitalOcean')?.getAttribute('href')).toBe(url);
    expect(button('Try again')).toBeUndefined();
    expect(button('Change settings')).toBeUndefined();
    act(() => button('Use this droplet')!.click());
    expect(post.mock.lastCall?.slice(0, 2)).toEqual(['/servers/one/droplet', { another: false, droplet: 77 }]);
    act(() => button('Create another')!.click());
    expect(post.mock.lastCall?.slice(0, 2)).toEqual(['/servers/one/droplet', { another: true, droplet: 77 }]);

    show(similar, false);
    expect(button('Use this droplet')).toBeUndefined();
    expect(button('Create another')).toBeUndefined();
});

it('gives each failure its next step', () => {
    show({ state: 'failed', problem: 'size', message: 'Sold out.', may_still_run: false });
    expect(button('Change settings')?.getAttribute('href')).toBe('/servers/create/digitalocean?replaces=one');
    expect(text()).toContain('DigitalOcean bills nothing');
    act(() => button('Remove server')!.click());
    expect(text()).toContain('There is no droplet, so nothing is left to pay for');

    show({ state: 'failed', problem: 'token', message: 'Bad token.', may_still_run: false, scopes: props.scopes });
    expect(button('Replace token')).toBeDefined();
    expect(button('Try again')).toBeDefined();

    show({ state: 'failed', problem: 'unanswered', message: 'No answer.' });
    expect(button('Change settings')).toBeUndefined();
    expect(button('Open DigitalOcean')).toBeDefined();
    expect(text()).toContain('This does not delete the droplet.');

    show({ state: 'failed', problem: 'token_changed', message: 'Changed.', scopes: props.scopes });
    expect(button('Change settings')).toBeUndefined();
    expect(button('Replace token')).toBeDefined();
    expect(button('Try again')).toBeDefined();

    show({ state: 'failed', problem: 'size', message: 'Sold out.', may_still_run: false }, false);
    expect(text()).toContain('Sold out.');
    expect(button('Try again')).toBeUndefined();
    expect(button('Remove server')).toBeUndefined();
});
