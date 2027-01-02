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

const poll = vi.hoisted(() => ({ start: vi.fn(), stop: vi.fn() }));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: ({ href, children }: { href: string; children: ReactNode }) => <a href={href}>{children}</a>,
    usePage: () => ({
        url: '/sites/create',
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
    expect(words()).toContain('Where do your sites run?');
    const here = button('On this server')!;
    const other = document.querySelector('a[href="/servers/create"]')!;
    expect(here.textContent).toContain('Suggested');
    expect(here.textContent).toContain('2 GB of memory. Nothing else to buy.');
    expect(other.textContent).toContain('On other servers');
    expect(other.textContent).toContain('Connect one you own, or create a new one.');
    expect(here.nextElementSibling).toBe(other);
    expect(here.parentElement!.className).toMatch(/grid-cols-1.*sm:grid-cols-2/);
    act(() => here.click());
    expect(post).toHaveBeenCalledWith('/servers/local', { back: true }, expect.anything());
});

it('offers a server with 1 GB too, without suggesting it', () => {
    act(() => root.render(<Create {...page} local_server={{ ...choice, memory_mib: 961 }} />));
    const here = button('On this server')!;
    expect(here.disabled).toBe(false);
    expect(here.textContent).toContain('1 GB of memory, enough for a small app. We suggest 2 GB.');
    expect(words()).not.toContain('Suggested');
});

it('shows a refusal in place of the offer and leaves the other way open', () => {
    act(() => root.render(<Create {...page} local_server={{ ...choice, refusal: reason }} />));
    expect(words()).toContain(reason);
    expect(button('On this server')!.disabled).toBe(true);
    expect(words()).not.toMatch(/Suggested|Nothing else to buy/);
    expect(document.querySelector('a[href="/servers/create"]')).toBeTruthy();
    act(() => root.render(<Create {...page} />));
    expect(words()).toContain('Add a server first');
});

it('offers the same machine before the existing ways to add a server', () => {
    act(() =>
        root.render(
            <AddServer
                local_server={choice}
                attempt="one"
                pair_databases={[]}
                pair_servers={[]}
                postgres_default={18}
                postgres_versions={[{ version: 18, until: '2030-11-14' }]}
                missing_address={null}
            />,
        ),
    );
    expect(words()).toMatch(/On this server.*Connect a machine.*Create a droplet/);
    act(() => button('On this server')!.click());
    expect(post).toHaveBeenCalledWith('/servers/local', { back: false }, expect.anything());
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
