// @vitest-environment happy-dom
import { router } from '@inertiajs/react';
import { act, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import Show from '@/pages/Servers/Show';
import type { ConnectionProblem, ServerDetail } from '@/types/models';
import type { ServerShowPageProps } from '@/types/pages';

const { member, polls } = vi.hoisted(() => ({
    member: { id: 'team', role: 'owner' },
    polls: [] as { interval: number; only: string[]; on: boolean }[],
}));

vi.mock('@inertiajs/react', async (original) => {
    const { useMemo } = await import('react');
    return {
        ...(await original<typeof import('@inertiajs/react')>()),
        Link: ({ href, children }: { href: string; children: ReactNode }) => <a href={href}>{children}</a>,
        usePage: () => ({ url: '/servers/one', props: { team: member, teams: [member] } }),
        usePoll: (interval: number, options: () => { only: string[] }) =>
            useMemo(() => {
                const poll = { interval, only: options().only, on: false };
                polls.push(poll);
                return { start: () => (poll.on = true), stop: () => (poll.on = false) };
                // One poll for each place that asks, as the real one.
                // eslint-disable-next-line react-hooks/exhaustive-deps
            }, []),
    };
});

const since = '2026-12-31T01:00:00Z';
const server: ServerDetail = {
    id: 'one',
    role: 'app_database',
    web_server: 'nginx',
    name: 'web',
    ip_address: '203.0.113.8',
    ssh_port: 2222,
    host_key_fingerprint: 'SHA256:pinned',
    status: 'ready',
    provider: 'hetzner',
    size_label: null,
    provision_step: 8,
    console_access: false,
    ssh_user: 'sokmo',
    switching_agent: false,
    agent_error: null,
    agent_update_error: null,
    tuning_error: null,
    reboot_window: false,
    postgres_restart_pending: false,
    unreachable_since: since,
    metrics_error: 'The words of ssh',
    check: 'planned',
};
const reading = { at: new Date().toISOString() };
const outage = {
    id: 1,
    kind: 'server',
    name: 'web',
    url: '/',
    since,
    reacted_at: null,
    reacted_by: null,
} as unknown as ServerShowPageProps['outage'];

let root: ReturnType<typeof createRoot>;
function show(changes: Partial<ServerDetail> = {}, more: Partial<ServerShowPageProps> = {}) {
    const page = {
        server: { ...server, ...changes },
        sites: [],
        tab: 'overview',
        can_manage: true,
        outage,
        ...more,
    } as ServerShowPageProps;
    act(() => root.render(<Show {...page} />));
}
const answer = () => document.querySelector('[aria-labelledby="answer-title"]')!;
const says = () => answer().querySelector('p')!.textContent;
const button = (name: string) => [...document.querySelectorAll('button')].find((one) => one.textContent === name);
const fast = () => polls.some(({ on, interval, only }) => on && interval < 10_000 && only.includes('server'));

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    member.role = 'owner';
    polls.length = 0;
    document.body.replaceChildren();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    vi.useRealTimers();
});

const answers: [ConnectionProblem, string, string, string, boolean][] = [
    [
        'host_key',
        'Sokmo cannot sign in to web',
        'another host key than the one Sokmo trusts',
        'Follow the steps on the Access tab before you trust the new key.',
        true,
    ],
    [
        'key_refused',
        'Sokmo cannot sign in to web',
        'The server answers, but it refuses the SSH key of Sokmo.',
        'Log in yourself with the command on the Access tab, and check that the user sokmo and its key are still there.',
        true,
    ],
    [
        'refused',
        'web does not answer',
        'The connection on port 2222 was refused.',
        'Check that SSH runs on the server, and that its firewall lets Sokmo in on port 2222.',
        false,
    ],
    [
        'silent',
        'web does not answer',
        'No answer came in time.',
        'Check first that it runs at Hetzner, and that its firewall lets Sokmo in on port 2222.',
        false,
    ],
    [
        'unknown',
        'web does not answer',
        'The connection failed.',
        'Check first that it runs at Hetzner, and that its firewall lets Sokmo in on port 2222.',
        false,
    ],
];

it.each(answers)('says what happened and the one step for %s', (connection_problem, title, what, step, access) => {
    show({ connection_problem });
    expect(answer().querySelector('h2')!.textContent).toBe(title);
    expect(says()).toContain(what);
    expect(says()).toContain(step);
    expect(answer().querySelector('p a[href="/servers/one/access"]') !== null).toBe(access);
    // Where the server did answer, the firewall is the wrong place to look.
    expect(says()!.includes('firewall')).toBe(!access);
    // The words of the program are there for who wants them, and closed.
    const technical = answer().querySelector('details')!;
    expect(technical.open).toBe(false);
    expect(technical.textContent).toContain('The words of ssh');
    expect(says()).not.toContain('The words of ssh');
    expect(answer().querySelectorAll('.bg-accent')).toHaveLength(1);
});

it('leads to the card above while no host key is trusted, and knows when nobody tried the new one', () => {
    show({ connection_problem: 'host_key', host_key_fingerprint: null });
    expect(says()).toContain('Sokmo trusts no host key of this server');
    expect(says()).not.toContain('Access tab');
    expect(button('Check now')).toBeUndefined();
    show({ connection_problem: null, metrics_error: undefined });
    expect(says()).toContain('Its host key was verified after the last check.');
    expect(answer().querySelector('details')).toBeNull();
});

it('warns about the changed key on the Access tab, where the owner can trust the new one', () => {
    show({ connection_problem: 'host_key' }, { tab: 'access' });
    const card = document.querySelector('#host-key')!;
    expect(card.querySelector('[role="alert"]')!.textContent).toContain('The server showed a different key');
    expect(card.querySelectorAll('ol > li')).toHaveLength(3);
    expect(card.textContent).toContain('press Check now');
    expect(card.textContent).not.toContain('checked on every connection');
    expect(button('Re-trust host key')).toBeDefined();
    // Every other reason leaves the key as it is.
    for (const connection_problem of ['key_refused', 'silent', 'unknown', null] as const) {
        show({ connection_problem }, { tab: 'access' });
        expect(document.querySelector('#host-key')!.textContent).toContain('checked on every connection');
        expect(document.querySelector('#host-key [role="alert"]')).toBeNull();
    }
});

it('has no button for who may not manage the server', () => {
    show({ connection_problem: 'silent' }, { can_manage: false });
    expect(button('Check now')).toBeUndefined();
    expect(says()).toContain('Check first that it runs');
    expect(button('I am on it')).toBeDefined();
    member.role = 'viewer';
    show({ connection_problem: 'silent' }, { can_manage: false });
    expect(answer().querySelector('.action-bar')).toBeNull();
});

it('checks now, shows that it runs and what came out, without a reload', () => {
    vi.useFakeTimers();
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    show({ connection_problem: 'refused' });
    expect(fast()).toBe(false);
    act(() => button('Check now')!.click());
    expect(post).toHaveBeenCalledExactlyOnceWith('/servers/one/checks', {}, expect.anything());
    const visit = post.mock.calls[0][2]!;
    act(() => visit.onStart!({} as never));
    act(() => button('Check now')!.click());
    expect(post).toHaveBeenCalledTimes(1);
    act(() => {
        visit.onSuccess!({} as never);
        visit.onFinish!({} as never);
    });
    show({ connection_problem: 'refused', check: 'running' });
    expect(fast()).toBe(true);
    expect(says()).not.toContain('Checked.');

    show({ connection_problem: 'key_refused', check: 'planned' });
    expect(fast()).toBe(false);
    expect(says()).toContain('Checked. Sokmo still cannot sign in.');
    // It may still run, and the queue takes no second one, so there is nothing to press.
    show({ connection_problem: 'silent', check: 'late' });
    expect(says()).toContain('The check has not finished yet. Sokmo tries again by itself.');
    expect(says()).not.toContain('Checked.');
    expect(button('Check now')).toBeUndefined();
    show({ connection_problem: 'silent', check: 'planned' });
    expect(button('Check now')).toBeDefined();

    // It answers. The readings of that check come some seconds later, and the page asks until they are there.
    const old = { at: '2026-12-31T00:00:00Z' };
    const well = { unreachable_since: undefined, metrics_error: undefined, check: undefined };
    show(well, { outage: null, reading: old });
    show(well, { outage: null, reading });
    expect(document.querySelector('#answer-title')!.textContent).toBe('Works well');
    expect(button('Check now')).toBeUndefined();
    expect(fast()).toBe(false);
});

it('asks for the new readings after an answer, for a minute at most', () => {
    vi.useFakeTimers();
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    const old = { at: '2026-12-31T00:00:00Z' };
    show({ connection_problem: 'silent' }, { reading: old });
    act(() => button('Check now')!.click());
    act(() => {
        post.mock.calls[0][2]!.onSuccess!({} as never);
    });
    show({ unreachable_since: undefined, check: undefined }, { outage: null, reading: old });
    expect(polls.some(({ on, interval, only }) => on && interval < 10_000 && only.includes('reading'))).toBe(true);
    act(() => void vi.advanceTimersByTime(61_000));
    expect(fast()).toBe(false);
});

it('follows a check that Sokmo started by itself, and says nothing of a button that nobody pressed', () => {
    show({ connection_problem: 'silent', check: 'running' });
    expect(fast()).toBe(true);
    expect(button('Check now')!.getAttribute('aria-busy') ?? button('Check now')!.className).toMatch(/true|progress/);
    show({ connection_problem: 'silent', check: 'planned' });
    expect(says()).not.toMatch(/Checked|not finished/);
});
