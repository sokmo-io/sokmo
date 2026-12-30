// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { choices, pick, picker } from '@/components/pickerTesting';
import type { SiteUnit } from '@/types/models';
import type { ServerLogs as Logs, ServerShowPageProps } from '@/types/pages';

import { ServerLogs } from './ServerLogs';

const mock = vi.hoisted(() => ({ request: vi.fn() }));
vi.mock('@inertiajs/react', () => ({
    http: { getClient: () => mock },
    Link: ({ href, children }: { href: string; children: React.ReactNode }) => <a href={href}>{children}</a>,
    usePage: () => ({ url: '/servers/one/logs', props: {} }),
    usePoll: () => ({ start: vi.fn(), stop: vi.fn() }),
}));

class FakeSource extends EventTarget {
    static opened: FakeSource[] = [];
    onerror: (() => void) | null = null;
    closed = false;
    constructor(readonly url: string) {
        super();
        FakeSource.opened.push(this);
    }
    close() {
        this.closed = true;
    }
    send(name: string, data: object, lastEventId = '') {
        this.dispatchEvent(new MessageEvent(name, { data: JSON.stringify(data), lastEventId }));
    }
    is(state: string) {
        act(() => this.send('state', { state, waiting: 0, partial: false }));
    }
}

const site = (i: number): SiteUnit => ({
    id: `s${i}`,
    name: `site-${i}`,
    domain: `site-${i}.example.com`,
    runtime: 'rust',
    status: 'up',
});
const all: Logs = { sources: ['web-server', 'postgresql', 'system', 'agent'], sites_live: true };
const latest = () => FakeSource.opened.at(-1)!;
const text = () => document.body.textContent ?? '';
const button = (name: string) =>
    [...document.querySelectorAll('button')].find((one) => one.textContent === name) as HTMLButtonElement;

let root: Root;
function show(logs: Logs = all, server: object = {}, sites = 3) {
    const page = {
        server: { id: 'one', name: 'web', web_server: 'caddy', ssh_user: 'sokmo', agent_version: '0.15.0', ...server },
        sites: Array.from({ length: sites }, (_, i) => site(i)),
    } as unknown as ServerShowPageProps;
    act(() => root.render(<ServerLogs page={page} logs={logs} />));
}

beforeEach(() => {
    vi.useFakeTimers();
    vi.stubGlobal('EventSource', FakeSource);
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    FakeSource.opened = [];
    mock.request.mockReset().mockResolvedValue({ status: 200, data: '{"lines":[],"missing":false}', headers: {} });
    history.replaceState(null, '', '/servers/one/logs');
    root = createRoot(document.body.appendChild(document.createElement('div')));
});

afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.useRealTimers();
    vi.unstubAllGlobals();
});

it('opens the web server, and offers the logs of the server and of each site', () => {
    show();
    expect(latest().url).toBe('/servers/one/logs/stream?source=web-server');
    expect(text()).toContain('Errors and certificates of Caddy');
    expect(choices('Log')).toEqual(['Caddy', 'PostgreSQL', 'System', 'Sokmo agent', 'site-0', 'site-1', 'site-2']);
    pick('Log', 'PostgreSQL');
    expect(FakeSource.opened[0].closed).toBe(true);
    expect(latest().url).toBe('/servers/one/logs/stream?source=postgresql');
    expect(location.search).toContain('source=postgresql');
});

it('names the web server that the server has, and leaves out what it does not have', () => {
    show({ ...all, sources: ['web-server', 'system', 'agent'] }, { web_server: 'nginx' }, 0);
    expect(choices('Log')).toEqual(['Nginx', 'System', 'Sokmo agent']);
});

it('shows the log of a site as the page of the site does, and keeps the choice in the address', () => {
    show();
    pick('Log', 'site-1');
    expect(latest().url).toBe('/sites/s1/logs/stream?source=web');
    act(() => button('Worker').click());
    expect(latest().url).toBe('/sites/s1/logs/stream?source=worker');
    expect(location.search).toBe('?source=s1&process=worker');
    // Another log does not begin at the worker.
    pick('Log', 'site-2');
    expect(latest().url).toBe('/sites/s2/logs/stream?source=web');
});

it('finds one of forty sites by its name', () => {
    show(all, {}, 40);
    act(() => picker('Log').click());
    const search = document.querySelector<HTMLInputElement>('input[placeholder="Find a site or a log"]');
    expect(search).not.toBeNull();
    act(() => picker('Log').click());
    pick('Log', 'site-37');
    expect(latest().url).toBe('/sites/s37/logs/stream?source=web');
});

it('opens the log of the newest problem and says why', () => {
    const problem = { kind: 'worker_failed', since: new Date().toISOString(), site_id: 's2' } as const;
    show({ ...all, problem });
    expect(latest().url).toBe('/sites/s2/logs/stream?source=worker');
    expect(text()).toContain('A queue worker of site-2 failed. This is its log.');
    pick('Log', 'System');
    expect(text()).toContain('Open its log');
    act(() => button('Open its log').click());
    expect(latest().url).toBe('/sites/s2/logs/stream?source=worker');
});

it('does not take away the log that somebody reads when a problem comes', () => {
    show();
    show({ ...all, problem: { kind: 'site_down', since: new Date().toISOString(), site_id: 's0' } });
    expect(FakeSource.opened).toHaveLength(1);
    expect(text()).toContain('site-0 went down');
    expect(button('Open its log')).toBeTruthy();
});

it('starts at the first log when the address names one that is not here', () => {
    history.replaceState(null, '', '/servers/one/logs?source=gone&process=worker');
    show();
    expect(latest().url).toBe('/servers/one/logs/stream?source=web-server');
});

it('says one sentence when there is nothing to show', () => {
    show();
    latest().is('live');
    expect(text()).toContain('No log lines yet');
    latest().is('silent');
    expect(text()).toContain('The server does not answer');
    expect(button('Try again')).toBeTruthy();
    pick('Log', 'PostgreSQL');
    latest().is('missing');
    expect(text()).toContain('PostgreSQL is not installed on this server.');
    act(() => latest().send('end', { reason: 'removed' }));
    expect(text()).toContain('This server was removed');
});

it('marks a line that the journal calls an error, whatever it says', async () => {
    show();
    act(() => {
        latest().send('state', { state: 'live', waiting: 2, partial: false });
        const lines = [
            { t: '2026-12-23T10:00:00Z', msg: 'kernel: killed a process', level: 'err' },
            { t: '2026-12-23T10:00:01Z', msg: 'systemd: all is well' },
        ];
        latest().send('lines', { lines, skipped: 0, start: null }, 's=a;i=2');
    });
    await act(async () => {
        await vi.advanceTimersByTimeAsync(300);
    });
    const rows = [...document.querySelectorAll('[data-line]')].map((row) => /error/i.test(row.textContent ?? ''));
    expect(rows).toEqual([true, false]);
});

it('asks an older agent for nothing, and still shows the logs of the sites', () => {
    show({ ...all, agent_needed: '0.15.0', sites_live: false }, { agent_version: '0.12.0' });
    expect(FakeSource.opened).toHaveLength(0);
    expect(text()).toContain('It needs sokmo-agent 0.15.0, and this server has 0.12.0.');
    expect(text()).toContain('Sokmo updates the agent by itself.');
    pick('Log', 'site-0');
    expect(FakeSource.opened).toHaveLength(0);
    expect(mock.request).toHaveBeenCalledWith(
        expect.objectContaining({ url: '/sites/s0/logs/lines?source=web&lines=200' }),
    );
});
