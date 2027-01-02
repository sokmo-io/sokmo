// @vitest-environment happy-dom
import { router } from '@inertiajs/react';
import { act, useState } from 'react';
import { createRoot } from 'react-dom/client';
import { clearToasts, getToasts, notifyFlash } from '@/lib/toasts';
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vite-plus/test';
import type { ServerDetail } from '@/types/models';
import Create from '@/pages/Servers/Create';
import Show from '@/pages/Servers/Show';
import { commandFor, handoff } from '@/lib/installCommand';
import { ServerCard } from './ServerRack';
import { pick, picker } from './pickerTesting';

const { member, post } = vi.hoisted(() => ({ member: { id: 'team', role: 'owner' }, post: vi.fn() }));

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    usePage: () => ({ props: { team: member, teams: [member] } }),
    usePoll: () => ({ start: vi.fn(), stop: vi.fn() }),
    useHttp: (initial: Record<string, unknown>) => {
        const [data, set] = useState(initial);
        return { data, errors: {}, post, setData: (key: string, value: unknown) => set({ ...data, [key]: value }) };
    },
}));
const expires_at = '2099-01-01T01:00:00Z';
const server: ServerDetail = {
    id: 'one',
    role: 'app_database',
    name: 'web',
    ip_address: '203.0.113.8',
    ssh_port: 22,
    host_key_fingerprint: 'SHA256:pinned',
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
/** What a person reads and copies, without the colours. */
const words = (html: string) =>
    Object.assign(document.createElement('div'), { innerHTML: html }).textContent.replaceAll('\u00a0', ' ');
it('names a program of unknown state on the server overview', () => {
    const programs: ServerDetail['programs'] = [{ kind: 'mysql', version: '9.7', state: 'unknown' }];
    expect(words(view({ status: 'ready', programs }))).toContain('MySQL 9.7 · Unknown');
});

it('requires an owner to verify an unpinned host before provisioning', () => {
    const html = view({ host_key_fingerprint: null });
    expect(words(html)).toContain('ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub');
    expect(html).toContain('Verify host key');
    expect(html).toMatch(/<button[^>]+disabled[^>]*>[^<]*(?:<[^>]+>)*Start provisioning/);
    expect(view({})).toContain('SHA256:pinned');
    member.role = 'admin';
    try {
        const admin = view({ host_key_fingerprint: null });
        expect(admin).not.toContain('Verify host key');
        expect(admin).toContain('An owner must verify');
    } finally {
        member.role = 'owner';
    }
});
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
        expect(picker('Provider').title).toBe('Google Cloud');
        pick('Provider', 'Hetzner');
        act(() => picker('Provider').form!.requestSubmit());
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
it('lets the web server change only while the server waits', () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    const put = vi.spyOn(router, 'put').mockImplementation(() => {});
    const root = createRoot(document.body.appendChild(document.createElement('div')));
    const open = (changes: Partial<ServerDetail>) => {
        act(() =>
            root.render(
                <Show server={{ ...server, web_server: 'nginx', ...changes }} sites={[]} steps={[]} can_manage />,
            ),
        );
        const edit = [...document.querySelectorAll('button')].find((one) => one.textContent?.startsWith('Edit'));
        if (edit) act(() => edit.click());
        return document.querySelector<HTMLInputElement>('input[name="web_server"]:checked')?.value;
    };
    try {
        const connection = { expires_at, reported: true, active: false, failures: ['The agent is too old.'] };
        expect(open({ connection })).toBe('nginx');
        const caddy = document.querySelector<HTMLInputElement>('input[name="web_server"][value="caddy"]')!;
        act(() => caddy.click());
        act(() => caddy.form!.requestSubmit());
        expect(put).toHaveBeenCalledWith(
            '/servers/one',
            expect.objectContaining({ web_server: 'caddy' }),
            expect.anything(),
        );
        act(() => root.render(null));
        expect(open({ status: 'failed' })).toBeUndefined();
    } finally {
        act(() => root.unmount());
        document.body.replaceChildren();
        put.mockRestore();
        vi.unstubAllGlobals();
    }
});
const own: Pick<Parameters<typeof Create>[0], 'attempt' | 'pair_databases' | 'pair_servers'> = {
    attempt: 'attempt-1',
    pair_databases: [
        {
            kind: 'mysql',
            suggested: '8.4',
            versions: [{ version: '8.4', until: '2032-04-30' }],
            least_memory_mb: 2048,
        },
    ],
    pair_servers: [],
};
const postgres = [
    { version: 19, until: '2031-11-19' },
    { version: 18, until: '2030-11-14' },
    { version: 17, until: '2029-11-08' },
];
it('offers optional provider logos, an optional name, and PostgreSQL 18 in one line', () => {
    const html = renderToStaticMarkup(
        <Create {...own} missing_address={null} postgres_default={18} postgres_versions={postgres} />,
    );
    expect(html.match(/name="provider"/g)).toHaveLength(12);
    expect(html).not.toMatch(/name="role"/);
    expect(html.match(/checked=""/g)).toHaveLength(3);
    expect(html).toMatch(/name="servers" checked="" value="one"/);
    // Two servers that somebody has are never a way to order droplets.
    expect(html).not.toContain('servers=two');
    expect(html).toMatch(/name="servers" value="two".*?App and database on two servers/s);
    expect(html).toMatch(/name="web_server"[^>]*checked="" value="nginx"/);
    expect(html).toMatch(
        /One server for everything.*?Web server.*?Nginx.*?Suggested.*?Caddy.*?after setup starts.*?Where/s,
    );
    expect(html).toContain('Sokmo detects it if you skip');
    expect(html).toMatch(/DigitalOcean.*?Hetzner.*?Own server/s);
    expect(html).toMatch(/>Cancel<.*?>Get the install command<.*?<aside.*?Before you start/s);
    expect(html).toContain('Ubuntu 24.04 or 26.04 LTS, x86-64');
    expect(html).toMatch(/<details (?!open)[^>]*><summary.*?PostgreSQL 18.*?until Nov 2030.*?Suggested.*?<\/summary>/s);
    expect(html).toMatch(/>PostgreSQL version<.*?>19<.*?Nov 2031.*?New.*?checked="" value="18".*?Suggested.*?>17</s);
});
it('changes the installation summary and PostgreSQL control with the selected role', () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    const container = document.body.appendChild(document.createElement('div'));
    const root = createRoot(container);
    try {
        act(() =>
            root.render(<Create {...own} missing_address={null} postgres_default={18} postgres_versions={postgres} />),
        );
        const press = (name: string, value: string) => {
            const input = container.querySelector<HTMLInputElement>(`input[name="${name}"][value="${value}"]`)!;
            act(() => input.click());
            expect(container.querySelectorAll(`input[name="${name}"]:checked`)).toHaveLength(1);
            expect(input.checked).toBe(true);
            return container.querySelector('aside')!.textContent;
        };
        const choose = (role: string) => press('role', role);
        press('servers', 'part');
        expect(container.querySelectorAll('input[name="role"]')).toHaveLength(2);
        expect(choose('app')).toContain('Nginx with automatic HTTPS');
        act(() => container.querySelector<HTMLInputElement>('input[value="caddy"]')!.click());
        expect(container.querySelector('aside')!.textContent).toContain('Caddy with automatic HTTPS');
        expect(container.querySelector('aside')!.textContent).not.toContain('Nginx');
        expect(container.textContent).not.toContain('PostgreSQL version');
        expect(choose('database')).toContain('SSH port open');
        expect(container.querySelector('input[name="web_server"]')).toBeNull();
        expect(container.querySelector('aside')!.textContent).not.toContain('Nginx');
        expect(container.querySelector('aside')!.textContent).not.toContain('Caddy');
        expect(container.textContent).toContain('PostgreSQL version');
        // The pick is still there when the server gets sites again.
        expect(press('servers', 'one')).toMatch(/PostgreSQL 18.*Caddy/);
    } finally {
        act(() => root.unmount());
        container.remove();
        vi.unstubAllGlobals();
    }
});
it('only renders a fresh command for the right draft, then shows the failed checks or access guard inline', () => {
    const connection = { expires_at, reported: false, active: true, failures: [] };
    const url = 'https://panel.test/connect/secret';
    const command = `curl -fsSL ${url} | sudo bash`;
    const wget_command = `wget -qO- ${url} | sudo bash`;
    handoff({ id: 'one', expires_at, command, wget_command });
    expect(view({ id: 'two', connection })).not.toContain('secret');
    const waiting = view({ connection });
    expect(words(waiting)).toContain(command);
    // One command at a time: the other one is a press away.
    expect(words(waiting)).not.toContain(wget_command);
    expect(waiting.match(/>Copy</g)).toHaveLength(1);
    expect(waiting).toContain('Waiting for your server');
    const buttons = waiting.match(/<button\b.*?<\/button>/g) ?? [];
    expect(buttons.find((button) => button.includes('>Copy<'))).toContain('bg-accent');
    expect(buttons.find((button) => button.includes('Get a new command'))).not.toContain('bg-accent');
    expect(waiting).not.toContain('Start provisioning');
    const retry = { ...connection, reported: true, failures: ['Free disk space.'] };
    const failed = view({ connection: retry });
    expect(failed.match(/Free disk space\./g)).toHaveLength(1);
    expect(failed).toContain('run the same command again');
    expect(words(failed)).toContain(command);
    expect(failed).not.toContain('Continue setup');
    const revoked = view({ connection: { ...retry, active: false, host_changed: true } });
    expect(revoked).not.toContain('secret');
    expect(revoked).not.toContain('run the same command again');
    const access = view({ connection: { ...connection, reported: true, active: false } });
    expect(access).toContain('How do you get in after setup?');
    expect(access).toContain('An owner has it in Settings');
    expect(access).toContain('Continue setup');
    expect(access).not.toContain('secret');
    handoff();
});
it.each(['22.04', '25.10'])('shows the refused Ubuntu %s release without offering provisioning', (version) => {
    const reason = `Sokmo supports Ubuntu 24.04 and 26.04 LTS, and this server runs Ubuntu ${version}. Use a server with one of these versions.`;
    const html = view({ connection: { expires_at, reported: true, active: true, failures: [reason] } });
    expect(html).toContain(reason);
    expect(html).not.toContain('Continue setup');
});

it.each([
    ['database', 'Database only'],
    ['app', 'App only'],
    ['app_database', 'App + database'],
] as const)('shows the %s role on cards and server headers', (role, label) => {
    const ready = { ...server, status: 'ready' as const, provision_step: 8, role, postgres_version: 18 };
    const card = renderToStaticMarkup(
        <ServerCard server={{ ...ready, sites: [], database_count: 3, hosted: [{ site_id: 'a', network: null }] }} />,
    );
    const html = view(ready);
    expect(card).toContain(label);
    expect(html).toContain(label);
    if (role === 'database') {
        expect(card).toContain('Databases · 3');
        expect(card).not.toContain('No sites yet');
        expect(card).toContain('used by 1 site');
    }
    if (role === 'database') expect(html).not.toContain('/sites/create');
    if (role === 'app') expect(html).not.toContain('PostgreSQL 18');
});

it.each([
    ['running', 'provisioning', 'Restarts once to use the updates', 'Setting up the server'],
    ['ok', 'provisioning', 'Restarted once to use the updates', 'Setting up the server'],
    ['failed', 'failed', 'The restart did not finish', 'Setup stopped at the restart'],
] as const)('says inside step 2 that a new server restarts: %s', (step, status, words, title) => {
    const show = (restarts?: boolean) =>
        renderToStaticMarkup(
            <Show
                server={{ ...server, status, provision_step: 1, provision_error: 'It has not answered.' }}
                sites={[]}
                steps={[{ position: 2, label: 'Install base packages', status: step, restarts }]}
                can_manage
            />,
        );
    expect(show(true)).toContain(words);
    expect(show(true)).toContain(title);
    expect(show()).not.toMatch(/restart/i);
});

it('explains skipped provisioning steps', () => {
    const html = renderToStaticMarkup(
        <Show
            server={{ ...server, status: 'provisioning', role: 'app' }}
            sites={[]}
            steps={[{ position: 5, label: 'Install PostgreSQL', status: 'skipped' }]}
            can_manage
        />,
    );
    expect(html).toContain('Skipped · not needed for this role');
});

it('offers SSH recovery and the first site on the same server page', () => {
    const failure = view({ status: 'failed', provision_error: 'Connection timed out', ssh_port: 2222 });
    expect(failure).toContain('firewall on port 2222');
    expect(failure).toContain('Retry');
    const ready = view({ status: 'ready', provision_step: 8 });
    expect(ready).toContain('Ready for your first site');
    expect(ready).toContain('href="/sites/create?server=one"');
    expect(ready).toContain('/sites/create?server=one');
});

it('remembers the metrics range across servers', () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    const root = createRoot(document.body.appendChild(document.createElement('div')));
    const ready = { ...server, status: 'ready' as const };
    const series = ['09:00', '11:30', '12:00'].map((time) => ({
        captured_at: `2026-12-21T${time}:00Z`,
        cpu_percent: 20,
        cpus: 2,
        load_1m: 0.4,
        mem_used_percent: 40,
    }));
    const health = (id: string) => (
        <Show
            server={{ ...ready, id }}
            sites={[]}
            steps={[]}
            metric_limits={{ cpu: 80, disk: 0, memory: 94 }}
            metrics={{ latest: series[2], series, at: series[2].captured_at, since: series[0].captured_at }}
            can_manage
        />
    );
    try {
        act(() => root.render(health('one')));
        expect(document.body.textContent).toContain('Load0.40');
        expect(document.body.textContent).toContain('Alert at 80%');
        expect(document.body.textContent).toContain('Alert at 94%');
        expect(document.body.textContent).not.toContain('Alert at 0%');
        act(() => document.querySelector<HTMLButtonElement>('[aria-label="Server history"] button')!.click());
        expect(localStorage.getItem('sokmo:server-range')).toBe('1h');
        act(() => root.render(null));
        act(() => root.render(health('two')));
        expect(document.querySelector('[aria-label="Server history"] [aria-pressed=true]')?.textContent).toBe('1h');
    } finally {
        act(() => root.unmount());
        document.body.replaceChildren();
        localStorage.clear();
        vi.unstubAllGlobals();
    }
});

it('asks for the seven days of a server when they are chosen and says since when it has readings', () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    const reload = vi.spyOn(router, 'reload').mockImplementation(() => {});
    const root = createRoot(document.body.appendChild(document.createElement('div')));
    const latest = { captured_at: '2026-12-21T12:00:00Z', mem_used_percent: 20 };
    const from = '2026-12-14T13:00:00Z';
    const week = {
        from,
        at: latest.captured_at,
        since: '2026-12-20T09:05:00Z',
        hours: Array.from({ length: 168 }, (_, i) =>
            i < 140 || i === 150
                ? null
                : {
                      cpu_percent: null,
                      load_1m: null,
                      disk_used_percent: null,
                      mem_used_percent: [20, i === 145 ? 97 : 30] as [number, number],
                  },
        ),
    };
    const show = (metrics_week?: typeof week) =>
        act(() =>
            root.render(
                <Show
                    server={{ ...server, status: 'ready' }}
                    sites={[]}
                    steps={[]}
                    metrics={{ latest, series: [latest], at: latest.captured_at, since: latest.captured_at }}
                    metrics_week={metrics_week}
                    can_manage
                />,
            ),
        );
    try {
        show();
        const range = () => [...document.querySelectorAll<HTMLButtonElement>('[aria-label="Server history"] button')];
        act(() => range()[2].click());
        expect(reload).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ only: ['metrics_week'] }));
        expect(document.body.textContent).toContain('Loading…');
        show(week);
        expect(document.body.textContent).not.toContain('Loading…');
        expect(document.body.textContent).toContain('first reading ');
        // The highest reading of an hour, not only its average.
        expect(document.body.textContent).toContain('Peak 97%');
        expect(document.body.textContent).toContain('Not enough history for a trend yet.');
    } finally {
        act(() => root.unmount());
        document.body.replaceChildren();
        localStorage.clear();
        vi.restoreAllMocks();
        vi.unstubAllGlobals();
    }
});

it('keeps the restarts after the readings and offers a configuration dialog', () => {
    const html = view({ status: 'ready', ssh_user: 'sokmo', postgres_restart_pending: true });
    expect(html).toMatch(
        /CPU, memory and disk.*?Updates and restarts.*?PostgreSQL.*?to use its new settings.*?Restart PostgreSQL.*?Automatic restarts.*?>Off<.*?aria-haspopup="dialog".*?>Turn on</s,
    );
});

it('turns automatic restarts off at once and offers Undo in the toast', async () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    const root = createRoot(document.body.appendChild(document.createElement('div')));
    try {
        const on: ServerDetail = { ...server, status: 'ready', ssh_user: 'sokmo', reboot_window: true };
        act(() => root.render(<Show server={on} sites={[]} steps={[]} can_manage />));
        const turnOff = [...document.querySelectorAll('button')].find((item) =>
            item.textContent?.startsWith('Turn off'),
        );
        expect(turnOff?.hasAttribute('aria-haspopup')).toBe(false);
        act(() => turnOff!.click());
        expect(document.querySelector('dialog[open]')).toBeNull();
        expect(post).toHaveBeenCalledExactlyOnceWith(
            '/servers/one/maintenance',
            { operation: 'disable_reboots' },
            expect.anything(),
        );
        const visit = post.mock.calls[0][2] as { onStart: () => void; onFinish: () => void };
        act(() => visit.onStart());
        expect(getToasts()).toMatchObject([{ kind: 'loading', message: 'Turning automatic restarts off…' }]);
        notifyFlash({ success: 'Automatic restarts are off.' });
        act(() => visit.onFinish());
        await vi.waitFor(() => expect(getToasts()[0].kind).toBe('success'));
        const { id, action } = getToasts()[0];
        expect(action?.label).toBe('Undo');
        action!.onSelect(id);
        expect(post).toHaveBeenLastCalledWith(
            '/servers/one/maintenance',
            { operation: 'enable_reboots' },
            expect.anything(),
        );
    } finally {
        clearToasts();
        act(() => root.unmount());
        document.body.replaceChildren();
        post.mockRestore();
        vi.unstubAllGlobals();
    }
});

it('continues the connection report with actual provisioning output beside the steps', () => {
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
    const list = html.match(/<ol[^>]*>.*?<\/ol>/gs)?.find((part) => part.includes('Install packages'));
    expect(list).toMatch(/SSH connection.*?Connected to web.*?Install packages.*?running/s);
    // The checks stand beside it, once.
    expect(list).not.toContain('Panel SSH key');
    expect(html).toMatch(/<aside.*?Run the command.*?Checks.*?System.*?SSH.*?Setup.*?Now/s);
    expect(list).not.toContain('animation-delay');
});

it('counts down unused commands and renews the expired draft at its original URL', async ({ onTestFinished }) => {
    vi.useFakeTimers({ toFake: ['Date'] });
    onTestFinished(() => {
        vi.useRealTimers();
    });
    vi.setSystemTime(new Date('2026-12-19T12:00:00Z'));
    const draft = { ...server, sites: [], ip_address: '' };
    const row = (command_expires_at: string) => <ServerCard server={{ ...draft, command_expires_at }} />;
    const active = renderToStaticMarkup(row('2026-12-19T12:01:29Z'));
    expect(active).toContain('Waiting for the command · expires in 2\u00a0min');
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
        const button = [...document.querySelectorAll('button')].at(-1)!;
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

it('asks which key is yours, chooses none, and claims only the chosen one', async () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    const submit = vi.spyOn(router, 'post').mockImplementation(() => {});
    const root = createRoot(document.body.appendChild(document.createElement('div')));
    const fingerprint = 'SHA256:abcdefghijklmnopqrst';
    const connection = { expires_at, reported: true, active: false, failures: [] };
    const found_keys = [
        { comment: '', kind: 'RSA', fingerprint: 'SHA256:12345678901234567890' },
        { comment: 'asyraf@macbook-pro-14', kind: 'ED25519', fingerprint },
    ];
    const detail = { ...server, connection: { ...connection, found_keys }, root_key_choices: [] };
    const button = (label: string) => [...document.querySelectorAll('button')].find((b) => b.textContent === label);
    const choices = () => [...document.querySelectorAll<HTMLInputElement>('input[type="radio"]')];
    const choice = (words: string) => choices().find((one) => one.closest('label')!.textContent!.includes(words))!;
    try {
        // Somebody who may not claim a key does not see what the server says.
        expect(view({ connection: detail.connection })).not.toContain('Which key is yours?');
        expect(view({ ...detail, provision_step: 4 })).not.toContain('Which key is yours?');
        act(() => root.render(<Show server={detail} sites={[]} steps={[]} can_manage />));
        expect(document.body.textContent).toContain('Which key is yours?');
        expect(document.body.textContent).toContain('for key in ~/.ssh/*.pub; do ssh-keygen -lf');
        expect(choices().map((one) => one.closest('label')!.textContent)).toEqual([
            'RSA keySHA256:12345678901234567890',
            `asyraf@macbook-pro-14${fingerprint}`,
            'Another keyAdd it here, and Sokmo puts it on this server.',
            'None. I use my provider’s consoleI can open this server there without SSH.',
        ]);
        expect(choices().some((one) => one.checked)).toBe(false);

        act(() => button('Continue setup')!.click());
        expect(submit).not.toHaveBeenCalled();
        expect(document.querySelector('[role="alert"]')?.textContent).toContain('Choose how you get in.');

        act(() => choice('asyraf@macbook-pro-14').click());
        expect(document.querySelector('[role="alert"]')).toBeNull();
        expect(button('Continue setup')).toBeUndefined();
        act(() => button('Use this key')!.click());
        expect(submit).toHaveBeenCalledWith('/servers/one/root-keys/claim', { fingerprint }, expect.anything());
        const visit = submit.mock.calls[0][2]!;
        act(() => visit.onStart?.(expect.anything()));
        expect(button('Use this key')!.getAttribute('aria-busy')).toBe('true');
        // Its answer belongs to this key.
        expect(document.querySelector('fieldset')!.disabled).toBe(true);
        const root_key_choices = [{ name: found_keys[1].comment, fingerprint, on_root: true, signed_in: true }];
        await act(async () => {
            root.render(<Show server={{ ...server, connection, root_key_choices }} sites={[]} steps={[]} can_manage />);
            visit.onSuccess?.(expect.anything());
            visit.onFinish?.(expect.anything());
        });
        expect(choices()).toHaveLength(0);
        expect(document.body.textContent).toContain('You can still sign in after setup');
        expect(document.body.textContent).toContain('With the key asyraf@macbook-pro-14');
        act(() => button('Continue setup')!.click());
        expect(submit).toHaveBeenLastCalledWith(
            '/servers/one/provision',
            { console_access: false, address: '203.0.113.8:22' },
            expect.anything(),
        );
    } finally {
        act(() => root.unmount());
        document.body.replaceChildren();
        submit.mockRestore();
        vi.unstubAllGlobals();
    }
});

it('shows why a found key could not be used, and goes on with the console', () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    const submit = vi.spyOn(router, 'post').mockImplementation(() => {});
    const root = createRoot(document.body.appendChild(document.createElement('div')));
    const connection = {
        expires_at,
        reported: true,
        active: false,
        failures: [],
        found_keys: [{ comment: 'laptop', kind: 'ED25519', fingerprint: 'SHA256:12345678901234567890' }],
    };
    const button = (label: string) => [...document.querySelectorAll('button')].find((b) => b.textContent === label)!;
    const radios = () => document.querySelectorAll<HTMLInputElement>('input[type="radio"]');
    try {
        act(() =>
            root.render(
                <Show server={{ ...server, connection, root_key_choices: [] }} sites={[]} steps={[]} can_manage />,
            ),
        );
        act(() => radios()[0].click());
        act(() => button('Use this key').click());
        act(() => submit.mock.calls[0][2]!.onError?.({ fingerprint: 'This key isn’t in the latest report.' }));
        expect(document.querySelector('[role="alert"]')?.textContent).toContain('This key isn’t in the latest report.');
        act(() => radios()[2].click());
        expect(document.querySelector('[role="alert"]')).toBeNull();
        act(() => button('Continue setup').click());
        expect(submit).toHaveBeenLastCalledWith(
            '/servers/one/provision',
            { console_access: true, address: '203.0.113.8:22' },
            expect.anything(),
        );
    } finally {
        act(() => root.unmount());
        document.body.replaceChildren();
        submit.mockRestore();
        vi.unstubAllGlobals();
    }
});

it('says who can see why a setup stopped as a plain note', () => {
    const stopped = { ...server, status: 'failed' as const, provision_error: 'An owner or admin can see why.' };
    const tag = (can_manage: boolean) => {
        const html = renderToStaticMarkup(<Show server={stopped} sites={[]} steps={[]} can_manage={can_manage} />);
        return /<(\w+)[^>]*>An owner or admin can see why\./.exec(html)?.[1];
    };
    expect(tag(true)).toBe('pre');
    expect(tag(false)).toBe('p');
});

it('shows the owner’s saved keys and confirms a root key with a copyable SSH command', async () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    const submit = vi.spyOn(router, 'post').mockImplementation(() => {});
    const root = createRoot(document.body.appendChild(document.createElement('div')));
    const connection = { expires_at, reported: true, active: false, failures: [] };
    const root_key_choices = [
        { id: 'office', name: 'Office', fingerprint: 'SHA256:12345678901234567890', on_root: true, signed_in: true },
        { id: 'mac', name: 'MacBook', fingerprint: 'SHA256:abcdefghijklmnopqrst', on_root: false, signed_in: false },
    ];
    const button = (label: string) => [...document.querySelectorAll('button')].find((b) => b.textContent === label)!;
    try {
        expect(view({ connection })).toContain('href="/settings/ssh-keys"');
        act(() =>
            root.render(<Show server={{ ...server, connection, root_key_choices }} sites={[]} steps={[]} can_manage />),
        );
        // Office is already on root: the card says so and offers another key.
        expect(document.body.textContent).toContain('You can still sign in after setup');
        expect(document.body.textContent).toContain('With the key Office');
        act(() => button('Add another key').click());
        const dialog = document.querySelector('dialog[open]')!;
        expect(dialog.textContent).toContain('Paste a new key');
        expect(dialog.textContent).toContain('cat ~/.ssh/id_ed25519.pub');
        expect(dialog.querySelector('textarea')).toBeTruthy();
        const rows = dialog.querySelectorAll('li');
        expect(rows[0].textContent).toContain('Office');
        expect(rows[0].textContent).toContain('On root');
        expect(rows[0].querySelector('button')).toBeNull();
        expect(rows[1].textContent).toContain('MacBook');
        expect(rows[1].textContent).toContain('SHA256:abcdefghijklmnopqrst');
        act(() => button('Add to root').click());
        expect(submit).toHaveBeenCalledWith('/servers/one/root-keys', { ssh_key_id: 'mac' }, expect.anything());
        act(() => submit.mock.calls[0][2]!.onError?.({ ssh_key_id: 'Check the SSH connection.' }));
        expect(dialog.querySelector('[role="alert"]')?.textContent).toContain('Check the SSH connection.');
        act(() => button('Add to root').click());
        const visit = submit.mock.calls[1][2]!;
        act(() => visit.onStart?.(expect.anything()));
        expect(button('Add to root').getAttribute('aria-busy')).toBe('true');
        await act(async () => {
            visit.onSuccess?.(expect.anything());
            visit.onFinish?.(expect.anything());
        });
        expect(document.querySelector('dialog[open]')).toBeNull();
        expect(document.body.textContent).toContain('MacBook is on this server now.');
        expect(document.body.textContent).toContain('ssh root@203.0.113.8');
        expect(document.body.textContent).toContain('Copy SSH command');
        act(() => button('Continue setup').click());
        expect(submit).toHaveBeenLastCalledWith(
            '/servers/one/provision',
            { console_access: false, address: '203.0.113.8:22' },
            expect.anything(),
        );
    } finally {
        act(() => root.unmount());
        document.body.replaceChildren();
        submit.mockRestore();
        vi.unstubAllGlobals();
    }
});

it('takes a key that was just added as the way in, not the console from before', async () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    const submit = vi.spyOn(router, 'post').mockImplementation(() => {});
    const root = createRoot(document.body.appendChild(document.createElement('div')));
    const connection = { expires_at, reported: true, active: false, failures: [] };
    const root_key_choices = [
        { id: 'old', name: 'Old laptop', fingerprint: 'SHA256:1', on_root: true, signed_in: false },
        { id: 'mac', name: 'MacBook', fingerprint: 'SHA256:2', on_root: false, signed_in: false },
    ];
    const button = (label: string) => [...document.querySelectorAll('button')].find((b) => b.textContent === label)!;
    const radios = () => [...document.querySelectorAll<HTMLInputElement>('input[type="radio"]')];
    try {
        act(() =>
            root.render(
                <Show
                    server={{ ...server, connection, root_key_choices, waits_for_sign_in: true }}
                    sites={[]}
                    steps={[]}
                    can_manage
                />,
            ),
        );
        act(() => radios()[1].click());
        act(() => button('Add another key').click());
        act(() => button('Add to root').click());
        const visit = submit.mock.calls[0][2]!;
        await act(async () => {
            visit.onSuccess?.(expect.anything());
            visit.onFinish?.(expect.anything());
        });
        const both = root_key_choices.map((key) => ({ ...key, on_root: true }));
        act(() =>
            root.render(
                <Show
                    server={{ ...server, connection, root_key_choices: both, waits_for_sign_in: true }}
                    sites={[]}
                    steps={[]}
                    can_manage
                />,
            ),
        );
        expect(radios().map((one) => one.checked)).toEqual([true, false]);
        expect(document.querySelector('fieldset')!.textContent).toContain('MacBook is on this server.');
        // The setup starts by itself after the sign-in.
        expect(button('Continue setup')).toBeUndefined();
        expect(document.body.textContent).toContain('Waiting for the sign-in. Setup starts by itself.');

        // Another owner proves their way in while this person types.
        act(() => button('Add another key').click());
        const field = () => document.querySelector<HTMLInputElement>('dialog[open] form input')!;
        const typed = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!;
        act(() => {
            typed.set!.call(field(), 'New laptop');
            field().dispatchEvent(new Event('input', { bubbles: true }));
        });
        act(() =>
            root.render(
                <Show
                    server={{ ...server, connection, root_key_choices: both, access_proven: true }}
                    sites={[]}
                    steps={[]}
                    can_manage
                />,
            ),
        );
        expect(document.body.textContent).toContain('An owner can still sign in after setup');
        expect(field().value).toBe('New laptop');
    } finally {
        act(() => root.unmount());
        document.body.replaceChildren();
        submit.mockRestore();
        vi.unstubAllGlobals();
    }
});

it('still offers your key while it waits for another owner', () => {
    const found_keys = [{ comment: 'kim@laptop', kind: 'ED25519', fingerprint: 'SHA256:12345678901234567890' }];
    const connection = { expires_at, reported: true, active: false, failures: [], found_keys };
    const html = words(view({ connection, root_key_choices: [], waits_for_sign_in: true }));
    expect(html).toContain('Which key is yours?');
    expect(html).toContain('kim@laptop');
    expect(html).toContain('Setup also starts by itself after an owner signs in with a key that Sokmo knows.');
});

it('goes on with the key of another owner that works', () => {
    const connection = { expires_at, reported: true, active: false, failures: [] };
    const html = words(view({ connection, root_key_choices: [], access_proven: true }));
    expect(html).toContain('An owner can still sign in after setup');
    expect(html).toContain('Continue setup');
    expect(html).toContain('Add another key');
    expect(html).not.toContain('ssh root@');
    // A key of this person that nobody tried is not named as the one that works.
    const mine = [{ id: 'old', name: 'Old laptop', fingerprint: 'SHA256:1', on_root: true, signed_in: false }];
    expect(words(view({ connection, root_key_choices: mine, access_proven: true }))).not.toContain('Old laptop');
    const found_keys = [{ comment: 'kim@laptop', kind: 'ED25519', fingerprint: 'SHA256:12345678901234567890' }];
    expect(
        words(view({ connection: { ...connection, found_keys }, root_key_choices: [], access_proven: true })),
    ).toContain('Choose my own key too');
});

it('tells an admin that only an owner can add the key', () => {
    const connection = { expires_at, reported: true, active: false, failures: [] };
    member.role = 'admin';
    try {
        const html = words(view({ connection }));
        expect(html).toContain('No owner has a key on this server yet. An owner can add one on this page.');
        expect(html).not.toContain('With an owner’s SSH key');
        expect(html).toContain('With my provider’s console');
        // The setup stopped at this question. After an owner put the key back by hand, an admin tries again.
        const provision_error = 'Setup stopped before changing SSH passwords. Add an owner’s SSH key.';
        const again = words(view({ connection, status: 'failed', provision_step: 1, provision_error }));
        expect(again).toContain('With an owner’s SSH key');
        expect(again).not.toContain('No owner has a key on this server yet');
    } finally {
        member.role = 'owner';
    }
});

it('can start with a key that is on a server added by hand', () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    const submit = vi.spyOn(router, 'post').mockImplementation(() => {});
    const root = createRoot(document.body.appendChild(document.createElement('div')));
    const manual = { ...server, connection: null, root_key_choices: [] };
    try {
        act(() => root.render(<Show server={manual} sites={[]} steps={[]} can_manage />));
        const choice = document.querySelector<HTMLInputElement>('input[type="radio"]:checked')!;
        expect(choice.closest('label')!.textContent).toContain('With a key that is there already');
        act(() =>
            [...document.querySelectorAll('button')].find((b) => b.textContent === 'Start provisioning')!.click(),
        );
        expect(submit).toHaveBeenCalledExactlyOnceWith(
            '/servers/one/provision',
            { console_access: false, address: '203.0.113.8:22' },
            expect.anything(),
        );
    } finally {
        act(() => root.unmount());
        document.body.replaceChildren();
        submit.mockRestore();
        vi.unstubAllGlobals();
    }
});

it('leaves no error behind when you go on without your own key', () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    const root = createRoot(document.body.appendChild(document.createElement('div')));
    const found_keys = [{ comment: 'kim@laptop', kind: 'ED25519', fingerprint: 'SHA256:12345678901234567890' }];
    const connection = { expires_at, reported: true, active: false, failures: [], found_keys };
    const detail = { ...server, connection, root_key_choices: [], access_proven: true };
    const press = (text: string) =>
        act(() => [...document.querySelectorAll('button')].find((b) => b.textContent === text)!.click());
    try {
        act(() => root.render(<Show server={detail} sites={[]} steps={[]} can_manage />));
        press('Choose my own key too');
        press('Continue setup');
        expect(document.body.textContent).toContain('Choose how you get in.');
        press('Go on without my own key');
        expect(document.body.textContent).toContain('An owner can still sign in after setup');
        expect(document.body.textContent).not.toContain('Choose how you get in.');
    } finally {
        act(() => root.unmount());
        document.body.replaceChildren();
        vi.unstubAllGlobals();
    }
});

it('waits for a sign-in with the key that is on root, and asks the server by itself', () => {
    vi.useFakeTimers();
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    const submit = vi.spyOn(router, 'post').mockImplementation(() => {});
    const root = createRoot(document.body.appendChild(document.createElement('div')));
    const connection = { expires_at, reported: true, active: false, failures: [] };
    const root_key_choices = [
        { id: 'old', name: 'Old laptop', fingerprint: 'SHA256:12345678901234567890', on_root: true, signed_in: false },
    ];
    const waiting = { ...server, connection, root_key_choices, waits_for_sign_in: true };
    const next = () => [...document.querySelectorAll('button')].find((b) => b.textContent === 'Continue setup');
    const show = (detail: ServerDetail, manage = true) =>
        act(() => root.render(<Show server={detail} sites={[]} steps={[]} can_manage={manage} />));
    try {
        show(waiting);
        const text = document.body.textContent;
        expect(text).toContain('Sign in once with your key');
        expect(text).toContain('Old laptop is on this server.');
        expect(text).toContain('ssh root@203.0.113.8');
        expect(text).toContain('Setup starts by itself');
        expect(text).not.toContain('You can still sign in after setup');
        // Nothing to press: the sign-in itself goes on.
        expect(next()).toBeUndefined();
        act(() => void vi.advanceTimersByTime(5000));
        expect(submit).toHaveBeenCalledTimes(1);
        expect(submit).toHaveBeenCalledWith(
            '/servers/one/sign-in',
            {},
            expect.objectContaining({ async: true, showProgress: false, preserveState: true, preserveErrors: true }),
        );
        // A slow server gets one question at a time.
        act(() => void vi.advanceTimersByTime(10_000));
        expect(submit).toHaveBeenCalledTimes(1);
        submit.mock.calls[0][2]!.onFinish?.(expect.anything());
        act(() => void vi.advanceTimersByTime(5000));
        expect(submit).toHaveBeenCalledTimes(2);

        act(() => document.querySelectorAll<HTMLInputElement>('input[type="radio"]')[1].click());
        expect(document.body.textContent).not.toContain('ssh root@203.0.113.8');
        act(() => next()!.click());
        expect(submit).toHaveBeenLastCalledWith(
            '/servers/one/provision',
            { console_access: true, address: '203.0.113.8:22' },
            expect.anything(),
        );

        // Nobody else can sign in with the key of an owner.
        submit.mockClear();
        member.role = 'admin';
        show({ ...waiting, root_key_choices: undefined });
        expect(document.body.textContent).toContain('An owner signs in once with their key');
        show({ ...waiting, waits_for_sign_in: false, status: 'provisioning' });
        act(() => void vi.advanceTimersByTime(20_000));
        expect(submit).not.toHaveBeenCalled();
    } finally {
        member.role = 'owner';
        act(() => root.unmount());
        document.body.replaceChildren();
        submit.mockRestore();
        vi.unstubAllGlobals();
        vi.useRealTimers();
    }
});

it('says to sign in when the setup found a key that nobody used', () => {
    const html = view({
        status: 'failed',
        provision_error:
            'Setup stopped before changing SSH passwords. Sign in once with your key, so you are not locked out, or confirm provider console access. Then retry.',
    });
    expect(words(html)).toContain('Sign in once with your key');
    expect(words(html)).toContain('ssh root@203.0.113.8');
    expect(html).not.toContain('No matching owner key found');
});

it('pastes a new key when none are saved and includes the server port in the test command', async () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    const submit = vi.spyOn(router, 'post').mockImplementation(() => {});
    const root = createRoot(document.body.appendChild(document.createElement('div')));
    const connection = { expires_at, reported: true, active: false, failures: [] };
    const detail = { ...server, connection, ssh_port: 2222, root_key_choices: [] };
    try {
        act(() => root.render(<Show server={detail} sites={[]} steps={[]} can_manage />));
        act(() =>
            [...document.querySelectorAll('button')].find((button) => button.textContent === 'Add my SSH key')!.click(),
        );
        const form = document.querySelector<HTMLFormElement>('dialog[open] form')!;
        expect(form.querySelector('li')).toBeNull();
        const change = (field: HTMLInputElement | HTMLTextAreaElement, text: string) => {
            Object.getOwnPropertyDescriptor(Object.getPrototypeOf(field), 'value')!.set!.call(field, text);
            field.dispatchEvent(new Event('input', { bubbles: true }));
        };
        act(() => change(form.querySelector('input')!, 'Office'));
        act(() => change(form.querySelector('textarea')!, 'ssh-ed25519 AAAA...'));
        act(() => form.requestSubmit());
        expect(submit).toHaveBeenCalledWith(
            '/servers/one/root-keys',
            { name: 'Office', public_key: 'ssh-ed25519 AAAA...' },
            expect.anything(),
        );
        await act(async () => {
            submit.mock.calls[0][2]!.onSuccess?.(expect.anything());
        });
        expect(document.querySelector('dialog[open]')).toBeNull();
        const root_key_choices = [
            { id: 'office', name: 'Office', fingerprint: 'SHA256:1', on_root: true, signed_in: false },
        ];
        act(() => root.render(<Show server={{ ...detail, root_key_choices }} sites={[]} steps={[]} can_manage />));
        expect(document.body.textContent).toContain('Office is on this server.');
        expect(document.body.textContent).toContain('ssh root@203.0.113.8 -p 2222');
    } finally {
        act(() => root.unmount());
        document.body.replaceChildren();
        submit.mockRestore();
        vi.unstubAllGlobals();
    }
});

it.each([390, 1440])('shows hosted sites before loading their sizes at %i px', (width) => {
    const previous = window.innerWidth;
    window.innerWidth = width;
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    const reload = vi.spyOn(router, 'reload').mockImplementation(() => {});
    const container = document.body.appendChild(document.createElement('div'));
    const root = createRoot(container);
    const props = {
        server: { ...server, status: 'ready', role: 'database' } as ServerDetail,
        databases: [
            {
                name: 'shop_2',
                site_id: 'web',
                site_name: 'Shop',
                status: 'up' as const,
                app_server: 'app-1',
                app_server_id: 'app',
                network: 'private',
            },
        ],
        sites: [],
        steps: [],
        can_manage: true,
        contents: { databases: 1, others: [{ id: 'app', name: 'app-1' }], workers: 0, workers_failed: 0, backed_up: 0 },
    };
    try {
        act(() => root.render(<Show {...props} />));
        expect(container.querySelector('a[href="/sites/web/database"]')?.textContent).toBe('Shop');
        expect(container.textContent).toContain('shop_2');
        expect(container.querySelector('a[href="/servers/app"]')?.textContent).toBe('app-1');
        expect(container.textContent).toContain('Private network');
        expect(container.textContent).toContain('Loading sizes…');
        expect(container.textContent).not.toContain('Create a site');
        expect(reload).toHaveBeenCalledWith({ only: ['database_sizes'] });

        act(() => root.render(<Show {...props} database_sizes={{ shop_2: 1048576 }} />));
        expect(container.textContent).toContain('1\u00a0MB in all');
        // MySQL of the same server is down.
        const store = { ...props.databases[0], name: 'store', site_id: 'store', site_name: 'Store' };
        const both = { ...props, databases: [...props.databases, store] };
        act(() => root.render(<Show {...both} database_sizes={{ shop_2: 1048576 }} />));
        expect(container.textContent).toContain('1\u00a0MB in 1 of 2');
        act(() => root.render(<Show {...props} database_sizes={{}} />));
        expect(container.textContent).toContain('Sizes unavailable');
        expect(reload).toHaveBeenCalledTimes(1);
    } finally {
        act(() => root.unmount());
        container.remove();
        window.innerWidth = previous;
        reload.mockRestore();
        vi.unstubAllGlobals();
    }
});

it('shows the owner both addresses before continuing setup', () => {
    const connection = { expires_at, reported: true, active: false, failures: [] };
    const confirmation = { source: '198.51.100.7', address: '203.0.113.8', nonce: 'one-time' };
    const html = view({ connection: { ...connection, confirmation } });
    expect(html).toContain('The report came from 198.51.100.7 but the server says it is 203.0.113.8. Continue?');
    expect(html).not.toContain('Continue setup');
    expect(view({ connection: { ...connection, confirmation: {} } })).toContain('An owner needs to confirm');
});

it('asks an owner about an address that only Sokmo saw, and says why it is not the right one', () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    const confirmation = {
        source: '198.51.100.7',
        address: '198.51.100.7',
        port: 2222,
        own: ['10.128.0.2'],
        nonce: 'one-time',
    };
    const connection = {
        expires_at,
        reported: true,
        active: false,
        failures: [],
        checks: ['Public IP', 'OpenSSH port'].map((label): [string, 'ok'] => [label, 'ok']),
        confirmation,
    };
    const post = vi.spyOn(router, 'post').mockImplementation((_, __, options) => {
        options?.onError?.({ address: 'Another machine answers at 198.51.100.7, port 22.' });
    });
    const container = document.body.appendChild(document.createElement('div'));
    const root = createRoot(container);
    // The draft still has the port that every new server starts with.
    const seen = { ...server, ip_address: '0.0.0.0', ssh_port: 22, host_key_fingerprint: null, connection };
    try {
        act(() => root.render(<Show server={seen} sites={[]} steps={[]} can_manage />));
        expect(container.textContent).toContain('Is this the address of your server?198.51.100.7');
        expect(container.textContent).toContain('The server itself knows only 10.128.0.2');
        expect(container.textContent).toContain('Network, doneAddress to confirm');
        expect(container.textContent).toContain('SSH, donePort 2222');
        expect(container.textContent).toContain('signs in there once, at port 2222');
        expect(container.textContent).not.toContain('don’t match');
        const button = (name: string) =>
            [...container.querySelectorAll('button')].find(({ textContent }) => textContent === name)!;
        expect(button('Enter server details')).toBeDefined();
        act(() => button('Use this address').click());
        expect(post.mock.calls[0].slice(0, 2)).toEqual(['/servers/one/connect/confirm', { nonce: 'one-time' }]);
        expect(container.querySelector('[role=alert]')?.textContent).toContain('Another machine answers');
    } finally {
        act(() => root.unmount());
        container.remove();
        post.mockRestore();
        vi.unstubAllGlobals();
    }
});

it('opens the way to enter the details of a server that has no public address', () => {
    // Also for a report from before the last update: the check says it, not the sentence.
    const failed = {
        expires_at,
        reported: true,
        active: true,
        failures: ['Assign a public IP to the server.'],
        checks: [['Public IP', 'failed'] as [string, 'failed']],
    };
    const html = view({ ip_address: '0.0.0.0', connection: failed });
    expect(html).toMatch(/<details[^>]* open=""[^>]*>(?:(?!<details).)*Can’t run commands on it\?/s);
    expect(html).toContain('Enter server details');
    const other = {
        ...failed,
        failures: ['Free up at least 2 GB of disk space, or add a disk by hand.'],
        checks: [['Disk space', 'failed'] as [string, 'failed']],
    };
    expect(view({ ip_address: '0.0.0.0', connection: other })).not.toContain('Enter server details');
});

it('stays on the screen while the server goes from waiting to ready', () => {
    const connection = { expires_at, reported: false, active: true, failures: [] };
    const container = document.body.appendChild(document.createElement('div'));
    const root = createRoot(container);
    const show = (changes: Partial<ServerDetail>) =>
        act(() =>
            root.render(<Show server={{ ...server, ...changes }} sites={[]} steps={[]} can_manage tab="overview" />),
        );
    const words = [
        [{ connection }, 'Connect your server'],
        [{ status: 'provisioning', provision_step: 2 }, 'Setting up'],
        [{ status: 'failed', provision_step: 2 }, 'Setup failed'],
        [{ status: 'provisioning', provision_step: 2 }, 'Setting up'],
        [{ status: 'ready', provision_step: 8 }, 'Overview'],
    ] as const;
    for (const [changes, heading] of words) {
        show(changes);
        expect(container.textContent).toContain(heading);
    }
    act(() => root.unmount());
});
it('shows when SSH failed and links to removal on an unreachable server', () => {
    const offline = {
        ...server,
        status: 'ready' as const,
        provision_step: 8,
        unreachable_since: '2026-12-22T09:00:00Z',
        metrics_error: 'Connection timed out',
    };
    const card = renderToStaticMarkup(<ServerCard server={{ ...offline, sites: [] }} />);
    const page = view(offline);
    expect(card).toContain('Unreachable since');
    expect(page).toContain('web does not answer');
    for (const html of [card, page]) {
        expect(html).toContain(offline.unreachable_since);
        expect(html).toContain(offline.metrics_error);
    }
    expect(card).not.toContain('Ready');
    expect(page).not.toContain('Ready for your first site');
    // Removing it is no answer to a server that is quiet for a while: that stays in the settings.
    const [before, settings] = page.split('id="remove-server"');
    expect(before).not.toContain('Remove server');
    expect(settings).toContain('Remove server');
});

it.each([390, 1440])('shows open alerts without fresh readings and lets only managers set limits at %i px', (width) => {
    const previous = window.innerWidth;
    window.innerWidth = width;
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    const put = vi.spyOn(router, 'put').mockImplementation(() => {});
    const root = createRoot(document.body.appendChild(document.createElement('div')));
    const props = {
        server: { ...server, status: 'ready' as const, open_alerts: ['CPU load', 'Disk'] },
        metric_limits: { cpu: 90, memory: 90, disk: 85 },
        sites: [],
        steps: [],
    };
    try {
        act(() => root.render(<Show {...props} can_manage={false} />));
        expect(document.body.textContent).toContain('CPU load and disk need a look');
        expect(document.body.textContent).not.toContain('When Sokmo alerts you');
        act(() => root.render(<Show {...props} can_manage />));
        const disk = document.querySelector<HTMLInputElement>('input[name="disk"]')!;
        expect(disk.value).toBe('85');
        act(() => {
            Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(disk, '0');
            disk.dispatchEvent(new Event('input', { bubbles: true }));
        });
        act(() => disk.form!.requestSubmit());
        expect(put).toHaveBeenCalledWith(
            '/servers/one/metric-limits',
            { cpu: '90', memory: '90', disk: '0' },
            expect.anything(),
        );
    } finally {
        act(() => root.unmount());
        document.body.replaceChildren();
        window.innerWidth = previous;
        put.mockRestore();
        vi.unstubAllGlobals();
    }
});
