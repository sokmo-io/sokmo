import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vite-plus/test';
import type { ServerDetail } from '@/types/models';
import Create from '@/pages/Servers/Create';
import Show from '@/pages/Servers/Show';
import { handoff } from '@/lib/installCommand';

vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    router: {},
    usePage: () => ({ props: {} }),
    usePoll: () => ({ start: vi.fn(), stop: vi.fn() }),
    useForm: (data: unknown) => ({ data, errors: {} }),
    useHttp: (data: unknown) => ({ data, errors: {} }),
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
it('asks for an optional name and keeps PostgreSQL 18 in Advanced', () => {
    const html = renderToStaticMarkup(<Create postgres_default={18} postgres_versions={[19, 18, 17]} />);
    expect(html.match(/<input/g)).toHaveLength(1);
    expect(html).toMatch(/>Cancel<.*?>Get the install command<.*?<aside.*?Before you start/s);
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
    expect(buttons.find((button) => button.includes('Get a new command'))).toContain('bg-transparent');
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
                        ['Ubuntu 24.04', 'ok'],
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
    const list = html.match(/<ol[^>]*>.*?<\/ol>/gs)?.find((part) => part.includes('Ubuntu 24.04'));
    expect(list).toMatch(
        /Ubuntu 24.04.*?Panel SSH key.*?SSH connection.*?Connected to web.*?Install packages.*?running/s,
    );
    expect(list).not.toContain('animation-delay');
});
