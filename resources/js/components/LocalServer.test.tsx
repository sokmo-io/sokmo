// @vitest-environment happy-dom
import { router } from '@inertiajs/react';
import { act, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import AddServer from '@/pages/Servers/Create';
import Show from '@/pages/Servers/Show';
import Create from '@/pages/Sites/Create';
import type { ServerDetail } from '@/types/models';
import { ServerCard, ServerNote } from './ServerRack';

const at = vi.hoisted(() => ({ url: '/sites/create' }));
const poll = vi.hoisted(() => ({ start: vi.fn(), stop: vi.fn() }));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: ({ href, children }: { href: string; children: ReactNode }) => <a href={href}>{children}</a>,
    usePage: () => ({
        url: at.url,
        props: { errors: {}, team: { id: 'a' }, teams: [{ id: 'a', role: 'owner' }] },
    }),
    usePoll: (interval: number, options: () => { only: string[] }) =>
        interval === 2000 && options().only.includes('servers') ? poll : { start: vi.fn(), stop: vi.fn() },
}));

const choice = { state: 'ready', memory_mib: 1967, web_server: 'nginx', refusal: null } as const;
const page = {
    servers: [],
    github_connected: false,
    site_names: [],
    reserved_slugs: [],
    reserved_names: [],
    php: { suggested: '8.5', choices: [] },
};
const server: ServerDetail = {
    id: 'one',
    name: 'web',
    status: 'provisioning',
    runs_panel: true,
    role: 'app_database',
    web_server: 'nginx',
    ip_address: '203.0.113.8',
    provider: 'custom',
    size_label: null,
    provision_step: 1,
    console_access: false,
    ssh_user: 'sokmo',
    switching_agent: false,
    agent_error: null,
    agent_update_error: null,
    tuning_error: null,
    reboot_window: false,
    postgres_restart_pending: false,
};
const steps = [
    { position: 1, label: 'Check this server', status: 'ok' as const, duration_ms: 3000 },
    { position: 2, label: 'Install the agent', status: 'running' as const },
    { position: 3, label: 'Sign in', status: 'pending' as const },
];
const siteHost = { id: server.id, name: server.name, ip_address: server.ip_address };
const reason = 'The setup service did not answer. Try again.';
const failed = [steps[0], { ...steps[1], status: 'failed' as const }, steps[2]];

const post = vi.fn();
let root: Root;
beforeEach(() => {
    at.url = '/sites/create';
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.spyOn(router, 'post').mockImplementation(post);
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.restoreAllMocks();
    vi.clearAllMocks();
    vi.unstubAllGlobals();
});
const words = () => document.body.textContent.replaceAll('\u00a0', ' ');
const button = (name: string) => [...document.querySelectorAll('button')].find((b) => b.textContent.includes(name));

it('offers the panel first on a phone and the same choices side by side on a larger screen', () => {
    act(() => root.render(<Create {...page} local_server={choice} />));
    expect(words()).toContain('Where should your website run?');
    const here = button('Same server as Sokmo')!;
    const other = document.querySelector('a[href="/servers/create?different=1"]')!;
    expect(here.textContent).toContain('Suggested');
    expect(here.textContent).toContain('Nothing to buy. Ready in about a minute.');
    expect(other.textContent).toContain('A different server');
    expect(other.textContent).toContain('Use one you have, or create one.');
    expect(here.nextElementSibling).toBe(other);
    expect(here.parentElement!.className).toMatch(/grid-cols-1.*sm:grid-cols-2/);
    act(() => here.click());
    expect(post).toHaveBeenCalledWith('/servers/local', { next: 'here' }, expect.anything());
});

it('offers a server with 1 GB too, without suggesting it', () => {
    act(() => root.render(<Create {...page} local_server={{ ...choice, memory_mib: 961 }} />));
    const here = button('Same server as Sokmo')!;
    expect(here.disabled).toBe(false);
    expect(here.textContent).toContain('1 GB of memory, enough for a small website. We suggest 2 GB.');
    expect(words()).not.toContain('Suggested');
});

it('shows a refusal in place of the offer and leaves the other way open', () => {
    act(() => root.render(<Create {...page} local_server={{ ...choice, refusal: reason }} />));
    expect(words()).toContain(reason);
    expect(button('Same server as Sokmo')!.disabled).toBe(true);
    expect(words()).not.toMatch(/Suggested|Nothing to buy/);
    expect(document.querySelector('a[href="/servers/create?different=1"]')).toBeTruthy();
    act(() => root.render(<Create {...page} />));
    expect(words()).toContain('Add a server first');
});

const adding = {
    local_server: choice,
    attempt: 'one',
    pair_databases: [],
    pair_servers: [],
    postgres_default: 18,
    postgres_versions: [{ version: 18, until: '2030-11-14' }],
    missing_address: null,
};

it('asks one thing when the first server is added, and goes on to the code of the site', () => {
    at.url = '/servers/create?project=shop';
    act(() => root.render(<AddServer {...adding} first_server />));
    expect(words()).toContain('Where should your website run?');
    expect(words()).not.toMatch(/Connect a machine|Create a droplet|Server details/);
    expect(document.querySelector('a[href="/servers/create?different=1&project=shop"]')).toBeTruthy();
    act(() => button('Same server as Sokmo')!.click());
    expect(post).toHaveBeenCalledWith(
        '/servers/local',
        { next: 'site', project: 'shop' },
        expect.objectContaining({ replace: true }),
    );
});

it('opens the form for a different server, and keeps that answer on the way to a droplet', () => {
    at.url = '/servers/create?different=1';
    act(() => root.render(<AddServer {...adding} first_server />));
    expect(words()).toMatch(/Connect a machine.*Create a droplet/);
    expect(words()).not.toMatch(/Same server as Sokmo|Where should your website run/);
    expect(document.querySelector('a[href="/servers/create/digitalocean?different=1"]')).toBeTruthy();
});

it('does not ask when the plan is known or the panel cannot use its server', () => {
    at.url = '/servers/create?servers=part';
    act(() => root.render(<AddServer {...adding} first_server />));
    expect(words()).not.toContain('Where should your website run?');
    at.url = '/servers/create';
    act(() => root.render(<AddServer {...adding} first_server local_server={{ ...choice, refusal: reason }} />));
    expect(words()).toMatch(/The setup service did not answer.*Connect a machine/);
});

it('shows where a person is only on the way to the first site', () => {
    const now = () => document.querySelector('[aria-current="step"]')?.textContent;
    act(() => root.render(<Create {...page} local_server={choice} />));
    expect(now()).toBe('1Server');
    act(() =>
        root.render(<Create {...page} servers={[{ ...siteHost, status: 'provisioning', local_setup: { steps } }]} />),
    );
    expect(now()).toBe('1Server');
    act(() => root.render(<Create {...page} servers={[{ ...siteHost, status: 'failed' }]} />));
    expect(now()).toBe('1Server');
    act(() => root.render(<Create {...page} servers={[{ ...siteHost, status: 'ready' }]} />));
    expect(now()).toBe('2Code');
    expect(words()).toMatch(/Done: ?Server/);
    act(() => root.render(<Create {...page} site_names={['shop']} servers={[{ ...siteHost, status: 'ready' }]} />));
    expect(now()).toBeUndefined();
});

it('offers the same machine before the existing ways to add a server', () => {
    act(() => root.render(<AddServer {...adding} />));
    expect(words()).toMatch(/Same server as Sokmo.*Connect a machine.*Create a droplet/);
    act(() => button('Same server as Sokmo')!.click());
    expect(post).toHaveBeenCalledWith('/servers/local', { next: undefined }, expect.anything());
});

it('polls the three steps without times and continues with the newly ready server', () => {
    act(() =>
        root.render(<Create {...page} servers={[{ ...siteHost, status: 'provisioning', local_setup: { steps } }]} />),
    );
    expect(words()).toMatch(/Preparing this server.*Check this server.*Install the agent.*Sign in/);
    expect(words()).not.toMatch(/3 s|3s|seconds|command|key|203\.0|Nginx|Connect GitHub|App \+ database/i);
    expect(poll.start).toHaveBeenCalled();
    act(() => root.render(<Create {...page} servers={[{ ...siteHost, status: 'ready' }]} />));
    expect(poll.stop).toHaveBeenCalled();
    expect(words()).toContain('Connect GitHub');
    expect(document.querySelector('a[href^="/github"]')?.getAttribute('href')).toContain('server=one');
    act(() => root.render(<Create {...page} servers={[{ ...siteHost, status: 'ready' }]} github_connected />));
    expect(document.querySelector('input[placeholder*="Search repositories"]')).toBeTruthy();
});

it('names the failed step, stops polling and retries without asking for anything', () => {
    act(() =>
        root.render(
            <Create
                {...page}
                servers={[{ ...siteHost, status: 'failed', local_setup: { steps: failed, error: reason } }]}
            />,
        ),
    );
    expect(words()).toContain('Preparing this server');
    expect(words()).toMatch(/Install the agent.*failed/i);
    expect(words()).toContain(reason);
    expect(poll.start).not.toHaveBeenCalled();
    act(() => button('Retry')!.click());
    expect(post).toHaveBeenCalledWith('/servers/one/provision', {}, expect.anything());
});

it('leaves another server on the usual path while it is being set up', () => {
    act(() => root.render(<Create {...page} servers={[{ ...siteHost, status: 'provisioning' }]} />));
    expect(words()).toContain('Connect GitHub');
});

it('never asks for a command or root key during local setup, even after a failure', () => {
    for (const status of ['waiting', 'provisioning', 'failed'] as const) {
        act(() =>
            root.render(
                <Show
                    server={{ ...server, status, public_key: 'example', provision_error: reason }}
                    steps={status === 'failed' ? failed : steps}
                    sites={[]}
                    can_manage
                />,
            ),
        );
        expect(words()).toContain('Preparing this server');
        expect(words()).not.toMatch(/root|command|key|fingerprint/i);
    }
    act(() => button('Retry')!.click());
    expect(post).toHaveBeenCalledWith('/servers/one/provision', {}, expect.anything());
});

it('explains why the panel server must stay and leaves the ways to sign in to its owner', () => {
    const ready = { ...server, status: 'ready' as const, host_key_fingerprint: 'example' };
    act(() => root.render(<Show server={ready} sites={[]} tab="settings" can_manage />));
    expect(words()).toContain('The panel runs here');
    expect(button('Remove server')?.disabled).not.toBe(false);
    act(() => root.render(<Show server={ready} sites={[]} tab="access" can_manage />));
    expect(words()).toContain('Your ways to sign in stay as you set them');
    expect(words()).toContain('Log in yourself');
    expect(words()).not.toMatch(/keys only|root access/);
    act(() => root.render(<Show server={{ ...ready, runs_panel: false }} sites={[]} tab="access" can_manage />));
    expect(words()).toContain('SSH uses keys only');
});

it('counts and names the local steps on cards and in lists, leaving other servers at eight', () => {
    const draw = (runs_panel: boolean) => {
        const item = { ...server, runs_panel, sites: [] };
        act(() =>
            root.render(
                <>
                    <ServerCard server={item} />
                    <ServerNote server={item} />
                </>,
            ),
        );
    };
    draw(true);
    expect(words()).toMatch(/step 2\/3 · Install the agent.*step 2 of 3/);
    draw(false);
    expect(words()).toMatch(/step 2\/8 · Install packages.*step 2 of 8/);
});

it('does not point to a missing command when the panel server refuses a sign-in', () => {
    const refused = {
        ...server,
        status: 'ready' as const,
        host_key_fingerprint: 'example',
        key_refused: true,
        connection_problem: 'key_refused' as const,
        unreachable_since: '2026-12-31T01:00:00Z',
    };
    act(() => root.render(<Show server={refused} sites={[]} tab="overview" can_manage />));
    expect(words()).toContain('refuses');
    expect(words()).not.toMatch(/command|Access tab/);
});

it('lets a manager turn new sites off and back on only on the panel server', () => {
    const put = vi.spyOn(router, 'put').mockImplementation(() => {});
    const draw = (new_sites: boolean, can_manage = true, runs_panel = true) => {
        const ready = { ...server, status: 'ready' as const, runs_panel, new_sites };
        act(() => root.render(<Show server={ready} sites={[]} tab="settings" can_manage={can_manage} />));
        return document.querySelector<HTMLInputElement>('[role="switch"][aria-label="New sites on this server"]');
    };
    for (const allowed of [true, false]) {
        const toggle = draw(allowed);
        expect(toggle?.checked).toBe(allowed);
        expect(words()).toContain('Sites already here keep running.');
        act(() => toggle!.click());
        expect(put).toHaveBeenLastCalledWith('/servers/one/new-sites', { allowed: !allowed }, expect.anything());
    }
    expect(draw(true, false)).toBeNull();
    expect(draw(true, true, false)).toBeNull();
});

it('explains how to allow sites again when there is no other server', () => {
    act(() => root.render(<Create {...page} closed_panel_server="one" />));
    expect(words()).toContain('New sites are turned off');
    expect(document.querySelector('a[href="/servers/one/settings"]')?.textContent).toContain('settings');
    expect(document.querySelector('a[href="/servers/create"]')).toBeTruthy();
    expect(words()).not.toContain('Add a server first');
});

it('shows what the empty server runs and offers the first site again when allowed', () => {
    for (const new_sites of [false, true]) {
        const ready = { ...server, status: 'ready' as const, new_sites };
        act(() => root.render(<Show server={ready} sites={[]} tab="overview" can_manage />));
        expect(words().includes('This server only runs Sokmo')).toBe(!new_sites);
        expect(words().includes('Ready for your first site')).toBe(new_sites);
        expect(Boolean(document.querySelector('a[href="/servers/one/settings"]'))).toBe(!new_sites);
        expect(Boolean(document.querySelector('a[href="/sites/create?server=one"]'))).toBe(new_sites);
    }
});

it.each([1, 10, 400])('keeps %i existing sites without inviting another', (count) => {
    const ready = { ...server, status: 'ready' as const, new_sites: false };
    const sites = Array.from({ length: count }, (_, i) => ({
        id: String(i),
        name: 'shop-' + i,
        domain: 'shop-' + i + '.example.com',
        runtime: 'rust' as const,
        status: 'up' as const,
    }));
    act(() => root.render(<Show server={ready} sites={sites} tab="overview" can_manage />));
    expect(words()).toContain(count === 1 ? 'shop-0' : 'See all ' + count + ' sites');
    expect(words()).not.toContain('This server only runs Sokmo');
    expect(document.querySelector('a[href="/sites/create?server=one"]')).toBeNull();
    act(() => root.render(<Show server={ready} sites={sites} tab="settings" can_manage />));
    expect(document.querySelector<HTMLInputElement>('[role="switch"]')?.checked).toBe(false);
    act(() => root.render(<Create {...page} site_names={sites.map((site) => site.name)} closed_panel_server="one" />));
    expect(words()).toContain('New sites are turned off');
});

it('tells a member who can turn new sites on', () => {
    const ready = { ...server, status: 'ready' as const, new_sites: false };
    act(() => root.render(<Show server={ready} sites={[]} tab="overview" can_manage={false} />));
    expect(words()).toContain('Ask an owner or admin to turn them on.');
    expect(document.querySelector('a[href="/servers/one/settings"]')).toBeNull();
});
