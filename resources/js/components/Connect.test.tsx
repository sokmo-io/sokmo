// @vitest-environment happy-dom
import { router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vite-plus/test';
import type { ServerDetail } from '@/types/models';
import Create from '@/pages/Servers/Create';
import Show from '@/pages/Servers/Show';
import { commandFor, handoff } from '@/lib/installCommand';
import { ServerCard } from './ServerRack';

const { member, post } = vi.hoisted(() => ({ member: { id: 'team', role: 'owner' }, post: vi.fn() }));

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    usePage: () => ({ props: { team: member, teams: [member] } }),
    usePoll: () => ({ start: vi.fn(), stop: vi.fn() }),
    useHttp: (data: unknown) => ({ data, errors: {}, post }),
}));
const expires_at = '2099-01-01T01:00:00Z';
const server: ServerDetail = {
    id: 'one',
    name: 'web',
    ip_address: '203.0.113.8',
    ssh_port: 22,
    status: 'waiting',
    provider: 'custom',
    size_label: null,
    provision_step: 0,
    console_access: false,
    ssh_user: 'root',
    switching_agent: false,
    agent_error: null,
    agent_update_error: null,
    tuning_error: null,
    reboot_window: false,
    postgres_restart_pending: false,
};
function view(changes: Partial<ServerDetail>) {
    return renderToStaticMarkup(<Show server={{ ...server, ...changes }} sites={[]} steps={[]} can_manage />);
}
it('opens with the detected provider and submits the selected correction', () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    const put = vi.spyOn(router, 'put').mockImplementation(() => {});
    const root = createRoot(document.body.appendChild(document.createElement('div')));
    try {
        const connection = { expires_at, reported: true, active: false, failures: [] };
        act(() =>
            root.render(
                <Show server={{ ...server, connection, provider: 'google' }} sites={[]} steps={[]} can_manage />,
            ),
        );
        const edit = [...document.querySelectorAll('button')].find((button) => button.textContent === 'Edit');
        act(() => edit!.click());
        const select = document.querySelector<HTMLSelectElement>('dialog[open] select[name="provider"]')!;
        expect(select.value).toBe('google');
        expect(select.selectedOptions[0].textContent).toBe('Google Cloud');
        act(() => {
            select.value = 'hetzner';
            select.dispatchEvent(new Event('change', { bubbles: true }));
        });
        act(() => select.form!.requestSubmit());
        expect(put).toHaveBeenCalledWith(
            '/servers/one',
            expect.objectContaining({ provider: 'hetzner' }),
            expect.anything(),
        );
    } finally {
        act(() => root.unmount());
        document.body.replaceChildren();
        put.mockRestore();
        vi.unstubAllGlobals();
    }
});
it('offers optional provider logos, an optional name, and PostgreSQL 18 in Advanced', () => {
    const html = renderToStaticMarkup(<Create postgres_default={18} postgres_versions={[19, 18, 17]} />);
    // 12 provider choices (none picked: Sokmo detects it) and the name field.
    expect(html.match(/<input/g)).toHaveLength(13);
    expect(html).not.toContain('checked=""');
    expect(html).toContain('Sokmo detects it if you skip');
    expect(html).toMatch(/DigitalOcean.*?Hetzner.*?Own server/s);
    expect(html).toMatch(/>Cancel<.*?>Get the install command<.*?<aside.*?Before you start/s);
    expect(html).toContain('Ubuntu 24.04 or 26.04 LTS, x86-64');
    expect(html).toContain('<details>');
    expect(html).toContain('selected="">18');
});
it('only renders a fresh command for the right draft, then shows the failed checks or access guard inline', () => {
    const connection = { expires_at, reported: false, active: true, failures: [] };
    const url = 'https://panel.test/connect/secret';
    const command = `curl -fsSL ${url} | sudo bash`;
    const wget_command = `wget -qO- ${url} | sudo bash`;
    handoff({ id: 'one', expires_at, command, wget_command });
    expect(view({ id: 'two', connection })).not.toContain('secret');
    const waiting = view({ connection });
    expect(waiting).toContain(command);
    const alternative = waiting.match(
        /<details><summary[^>]*>No curl\? Use wget instead<\/summary>.*?<\/details>/,
    )?.[0];
    expect(alternative).toContain(wget_command);
    expect(alternative).toContain('>Copy<');
    expect(waiting).toContain('Waiting for your server');
    const buttons = waiting.match(/<button\b.*?<\/button>/g) ?? [];
    expect(buttons.find((button) => button.includes('>Copy<'))).toContain('bg-accent');
    expect(buttons.find((button) => button.includes('Get a new command'))).not.toContain('bg-accent');
    expect(waiting).not.toContain('Start provisioning');
    const retry = { ...connection, reported: true, failures: ['Free disk space.'] };
    const failed = view({ connection: retry });
    expect(failed).toMatch(/<aside.*?Connection checks.*?Free disk space./s);
    expect(failed).toContain('run the same command again');
    expect(failed).toContain(command);
    expect(failed).toContain(wget_command);
    expect(failed).not.toContain('Continue setup');
    const revoked = view({ connection: { ...retry, active: false, host_changed: true } });
    expect(revoked).not.toContain('secret');
    expect(revoked).not.toContain('run the same command again');
    const access = view({ connection: { ...connection, reported: true, active: false } });
    expect(access).toContain('Before Sokmo turns off SSH passwords');
    expect(access).toContain('Continue setup');
    expect(access).not.toContain('secret');
    handoff();
});
it.each(['22.04', '25.10'])('shows the refused Ubuntu %s release without offering provisioning', (version) => {
    const reason = `Sokmo supports Ubuntu 24.04 and 26.04 LTS. This server runs Ubuntu ${version}.`;
    const html = view({ connection: { expires_at, reported: true, active: true, failures: [reason] } });
    expect(html).toContain(reason);
    expect(html).not.toContain('Continue setup');
});

it('offers SSH recovery and the first site on the same server page', () => {
    const failure = view({ status: 'failed', provision_error: 'Connection timed out', ssh_port: 2222 });
    expect(failure).toContain('firewall on port 2222');
    expect(failure).toContain('Retry');
    const ready = view({ status: 'ready', provision_step: 8 });
    expect(ready).toContain('Ready for your first site');
    expect(ready).toContain('Add a site on web');
    expect(ready).toContain('/sites/create?server=one');
});

it('places maintenance after metrics and offers a configuration dialog', () => {
    const html = view({ status: 'ready', ssh_user: 'sokmo', postgres_restart_pending: true });
    expect(html).toMatch(
        /Health.*?Server maintenance.*?Automatic reboots.*?>Off<.*?aria-haspopup="dialog".*?>Configure<.*?Restart PostgreSQL/s,
    );
});

it('continues the connection report with actual provisioning output in one checklist', () => {
    const html = renderToStaticMarkup(
        <Show
            server={{
                ...server,
                status: 'provisioning',
                provision_started: true,
                connection: {
                    expires_at,
                    active: false,
                    reported: true,
                    failures: [],
                    checks: [
                        ['Ubuntu 24.04 or 26.04', 'ok'],
                        ['Panel SSH key', 'ok'],
                    ],
                },
            }}
            steps={[
                { position: 1, label: 'SSH connection', status: 'ok', output: 'Connected to web', duration_ms: 800 },
                { position: 2, label: 'Install packages', status: 'running' },
            ]}
            sites={[]}
            can_manage
        />,
    );
    const list = html.match(/<ol[^>]*>.*?<\/ol>/gs)?.find((part) => part.includes('Ubuntu 24.04 or 26.04'));
    expect(list).toMatch(
        /Ubuntu 24.04 or 26.04.*?Panel SSH key.*?SSH connection.*?Connected to web.*?Install packages.*?running/s,
    );
    expect(list).not.toContain('animation-delay');
});

it('counts down unused commands and renews the expired draft at its original URL', async () => {
    const draft = { ...server, sites: [], ip_address: '' };
    const row = (command_expires_at: string) => <ServerCard server={{ ...draft, command_expires_at }} />;
    const active = renderToStaticMarkup(row(new Date(Date.now() + 89_000).toISOString()));
    expect(active).toContain('Waiting for the command · expires in 2 min');
    expect(active).not.toContain('Get a new command');

    const expired = row('2000-01-01T00:00:00Z');
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    const visit = vi.spyOn(router, 'visit').mockImplementation(() => {});
    const root = createRoot(document.body.appendChild(document.createElement('ul')));
    try {
        member.role = 'viewer';
        const readOnly = renderToStaticMarkup(expired);
        expect(readOnly).toContain('Command expired · removed after 24 h');
        expect(readOnly).not.toContain('Get a new command');

        member.role = 'admin';
        act(() => root.render(expired));
        const button = document.querySelector('button')!;
        expect(button.textContent).toBe('Get a new command');
        const command = { id: draft.id, command: 'curl ...', wget_command: 'wget ...', expires_at };
        post.mockResolvedValueOnce(command);
        await act(async () => button.click());
        expect(post).toHaveBeenCalledWith('/servers/one/connect');
        expect(commandFor(draft.id)).toEqual(command);
        expect(visit).toHaveBeenCalledWith('/servers/one');
    } finally {
        member.role = 'owner';
        handoff();
        act(() => root.unmount());
        document.body.replaceChildren();
        visit.mockRestore();
        vi.unstubAllGlobals();
    }
});
