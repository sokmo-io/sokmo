// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, expect, it, vi } from 'vite-plus/test';

import { checkGroups } from '@/lib/connectChecks';
import { handoff } from '@/lib/installCommand';
import type { ServerDetail } from '@/types/models';

import { ConnectSteps, Waiting, WaitingFor } from './Connect';

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    usePage: () => ({ props: { team: { id: 'team' }, teams: [{ id: 'team', role: 'owner' }] } }),
    useHttp: () => ({ data: {}, errors: {}, post: vi.fn() }),
}));

const expires_at = '2099-01-01T01:00:00Z';
const url = 'https://panel.example.com/connect/Qm7xT2vLr9KpWc4NzHf8Yb3JsDg6RaVe1UtXo5MiEk0SwBqP';
const command = `curl -fsSL ${url} | sudo bash`;
const wget_command = `wget -qO- ${url} | sudo bash`;
const waiting = { expires_at, reported: false, active: true, failures: [] };
const server: ServerDetail = {
    id: 'one',
    role: 'app_database',
    name: 'app-1',
    ip_address: '',
    ssh_port: 22,
    host_key_fingerprint: null,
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
    web_server: 'caddy',
    connection: waiting,
};
const passed = [
    ['Ubuntu 24.04 or 26.04', 'ok'],
    ['Memory', 'ok'],
    ['Disk space', 'ok'],
    ['Public IP', 'ok'],
    ['OpenSSH port', 'ok'],
] as [string, 'ok' | 'failed'][];
const answered = { ip_address: '203.0.113.24', os_version: '26.04', size_label: '3915 MB · 2 vCPU · 79 GB' };

const plain = (text: string) => text.replaceAll('\u00a0', ' ');
const text = (html: string) => plain(Object.assign(document.createElement('div'), { innerHTML: html }).textContent);
const page = (changes: Partial<ServerDetail>) => <Waiting server={{ ...server, ...changes }} reveal={false} />;
/** The words of the picture, the primary buttons, and the step that is on. */
function read(changes: Partial<ServerDetail>) {
    const box = Object.assign(document.createElement('div'), { innerHTML: renderToStaticMarkup(page(changes)) });
    return {
        text: plain(box.textContent),
        status: [...box.querySelectorAll('p[role="status"]')].map((one) => one.textContent),
        primary: [...box.querySelectorAll('button.bg-accent')].map((one) => one.textContent),
        now: box.querySelector('[aria-current="step"] h3')?.textContent,
    };
}

afterEach(() => handoff());

it('shows the command, its time and one solid button', () => {
    handoff({ id: 'one', expires_at, command, wget_command });
    const shown = read({});
    expect(shown.status).toEqual(['Waiting for your server']);
    expect(shown.text).toContain(command);
    expect(shown.text).toMatch(/Works for [\d,]+ more minutes/);
    expect(shown.primary).toEqual(['CopyCopied']);
    expect(shown.now).toBe('Run the commandNow');
});

it('changes to wget and copies exactly that command', async () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    const write = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal('navigator', Object.create(navigator, { clipboard: { value: { writeText: write } } }));
    handoff({ id: 'one', expires_at, command, wget_command });
    const box = document.body.appendChild(document.createElement('div'));
    const root = createRoot(box);
    const press = (label: string) =>
        act(async () => [...box.querySelectorAll('button')].find((one) => one.textContent.startsWith(label))!.click());
    try {
        await act(async () => root.render(page({})));
        await press('wget');
        expect(box.querySelector('code')!.textContent).toBe(wget_command);
        await press('Copy');
        expect(write).toHaveBeenCalledWith(wget_command);
    } finally {
        act(() => root.unmount());
        box.remove();
        vi.unstubAllGlobals();
    }
});

it.each([
    ['reopened', {}, 'Waiting for your server', 'Sokmo shows a command only once'],
    ['expired', { expires_at: '2020-01-01T00:00:00Z' }, 'Not connected yet', 'The command has expired'],
    ['stopped', { active: false }, 'Not connected yet', 'The last command no longer works'],
])('says why there is no command: %s', (_, connection, status, title) => {
    const shown = read({ connection: { ...waiting, ...connection } });
    expect(shown.status).toEqual([status]);
    expect(shown.text).toContain(title);
    expect(shown.primary).toEqual(['Get a new command']);
});

it('puts failed checks on the server, with what it has and what to do', () => {
    const checks = passed.map(([label]) => [label, label === 'Memory' ? 'failed' : 'ok']) as typeof passed;
    const shown = read({
        ...answered,
        size_label: '481 MB · 1 vCPU · 10 GB',
        connection: { ...waiting, reported: true, checks, failures: ['Needs at least 1 GB of RAM (found 481 MiB)'] },
    });
    expect(shown.status).toEqual(['It answered, 1 check failed']);
    expect(shown.text).toMatch(/Fix this first.*Get a new one and run it when this is fixed/);
    expect(shown.text).toMatch(/Memory, failed481 MB/);
    expect(shown.now).toBeUndefined();
});

it('leaves a changed host key to its own card, without a second solid button', () => {
    const shown = read({
        ...answered,
        host_key_fingerprint: 'SHA256:pinned',
        connection: {
            ...waiting,
            active: false,
            reported: true,
            host_changed: true,
            checks: [...passed, ['Host key matches', 'failed']],
            failures: ['The SSH host key changed. Re-trust it below.'],
        },
    });
    expect(shown.text).not.toContain('Fix this first');
    expect(shown.text).toContain('SSH, failedAnother host key');
    expect(shown.primary).toHaveLength(1);
    expect(shown.primary).not.toContain('Get a new command');
});

it('lists what each kind of server gets', () => {
    const steps = (changes: Partial<ServerDetail>) =>
        text(renderToStaticMarkup(<ConnectSteps server={{ ...server, ...changes }} />));
    const programs = [{ kind: 'postgresql', version: '18', state: 'ready' }] as unknown as ServerDetail['programs'];
    expect(steps({ programs })).toMatch(/PostgreSQL 18.*Caddy.*Firewall.*Sokmo agent.*Add your first site/);
    const database = steps({ role: 'database', web_server: undefined, programs });
    expect(database).toMatch(/PostgreSQL 18.*Firewall.*Sokmo agent/);
    expect(database).not.toMatch(/Caddy|first site/);
});

it('asks before the answer and shows values after it', () => {
    const values = (changes: Partial<ServerDetail>) =>
        checkGroups({ ...server, ...changes }).map(({ name, state, value }) => [name, state, plain(value)]);
    expect(values({})).toEqual([
        ['System', 'pending', 'Ubuntu 24.04 or 26.04'],
        ['Memory', 'pending', '1 GB or more'],
        ['Storage', 'pending', '2 GB free'],
        ['Network', 'pending', 'A public address'],
        ['SSH', 'pending', 'Root login with a key'],
    ]);
    const connection = { ...waiting, reported: true, checks: passed };
    expect(values({ ...answered, connection })).toEqual([
        ['System', 'ok', 'Ubuntu 26.04'],
        ['Memory', 'ok', '3.8 GB'],
        ['Storage', 'ok', '85 GB'],
        ['Network', 'ok', '203.0.113.24'],
        ['SSH', 'ok', 'Port 22'],
    ]);
    const agent = ['Sokmo agent for this web server', 'failed'] as [string, 'failed'];
    expect(values({ ...answered, connection: { ...connection, checks: [...passed, agent] } }).at(-1)).toEqual([
        'Agent',
        'failed',
        'Not for this web server yet',
    ]);
    const programs = ['Programs on this server', 'failed'] as [string, 'failed'];
    expect(values({ ...answered, connection: { ...connection, checks: [...passed, programs] } }).at(-1)).toEqual([
        'Programs',
        'failed',
        'Could not be checked',
    ]);
});

it.each([
    'Sokmo supports Ubuntu 24.04 and 26.04 LTS, and this server runs Ubuntu 22.04. Use a server with one of these versions.',
    // A report from before an update of the panel keeps its words.
    'Sokmo supports Ubuntu 24.04 and 26.04 LTS. This server runs Ubuntu 22.04.',
])('reads the system of a refused server from its hint: %s', (hint) => {
    const checks: typeof passed = [['Ubuntu 24.04 or 26.04', 'failed']];
    const connection = { ...waiting, reported: true, checks, failures: [hint] };
    expect(checkGroups({ ...server, connection })[0]).toMatchObject({ state: 'failed', value: 'Ubuntu 22.04' });
});

it('shows a viewer the picture and the steps, and nothing to press', () => {
    const html = renderToStaticMarkup(<WaitingFor server={server} />);
    expect(html).toContain('Waiting for your server');
    expect(html).toContain('Run the command');
    expect(html).not.toContain('<button');
});
