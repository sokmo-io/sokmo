// @vitest-environment happy-dom
import { act, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import ServersSecurity from '@/pages/Servers/Security';
import type { ServerDetail } from '@/types/models';
import type { SecurityCheck, SecurityFleetServer, SecurityReport, SecurityThing } from '@/types/security';

import { ServerSecurity } from './ServerSecurity';

const mock = vi.hoisted(() => ({ post: vi.fn(), data: {} as Record<string, unknown> }));
vi.mock('@inertiajs/react', async () => {
    const { useState } = await import('react');
    return {
        Link: ({ href, children }: { href: string; children: ReactNode }) => <a href={href}>{children}</a>,
        router: { post: mock.post, reload: vi.fn(), on: () => () => {} },
        usePage: () => ({ url: '/servers/one/security', props: { errors: {}, team: { role: 'owner' } } }),
        usePoll: () => ({ start: vi.fn(), stop: vi.fn() }),
        useForm: (first: Record<string, unknown>) => {
            const [data, set] = useState(first);
            mock.data = data;
            return {
                data,
                errors: {},
                processing: false,
                setData: (key: string, value: unknown) => set((old) => ({ ...old, [key]: value })),
                post: (url: string) => mock.post(url, mock.data),
            };
        },
    };
});

const at = new Date(Date.now() - 60_000).toISOString();
const sources = [{ name: 'Ubuntu, firewall', url: 'https://example.com/firewall' }];
const check = (key: string, state: SecurityCheck['state']): SecurityCheck => ({
    key,
    group: 'network',
    title: `Title of ${key}`,
    why: 'Why it matters.',
    sources,
    state,
    fact: null,
    since: null,
});
const port: SecurityThing = {
    check: 'ports',
    group: 'network',
    kind: 'open_port',
    title: 'Port 8080 is open to everyone',
    why: 'None of your sites needs it.',
    sources,
    since: { at, first: true },
    step: { say: 'Closes the port in the firewall.', command: 'sudo ufw delete allow 8080/tcp' },
    items: [
        {
            subject: '8080/tcp',
            label: '8080',
            seen: [{ text: '8080 node', code: true }],
            step: { say: 'Closes the port in the firewall.', command: 'sudo ufw delete allow 8080/tcp' },
        },
    ],
};
const detail: NonNullable<SecurityReport['detail']> = {
    checks: [check('ports', 'look'), check('databases', 'fine')],
    things: [port],
    accepted: [],
    picture: {
        web: true,
        ssh_port: 22,
        groups: { sign_in: 'fine', network: 'look', updates: 'fine', sites: 'fine', data: 'fine' },
        ports: [{ port: '8080', accepted: false }],
        more_ports: 0,
        sites: [{ name: 'shop', favicon_url: null }],
        sites_total: 1,
        people: [{ name: 'maria@laptop', used_at: at }],
        people_total: 1,
        programs: ['Ubuntu 24.04'],
        updated_at: at,
        backup_at: null,
        tested_at: null,
        backups: true,
    },
};
const report: SecurityReport = {
    agent_needed: null,
    looked_at: at,
    watched_since: at,
    looking: false,
    failed_at: null,
    old: false,
    count: 1,
    unread: 0,
    detail,
};
const server = { id: 'one', name: 'web', provider: 'custom', ssh_user: 'sokmo' } as ServerDetail;
const text = () => document.body.textContent ?? '';
const dialog = () => document.querySelector('dialog[open]')!;
const press = (label: string, inside: ParentNode = document) =>
    act(async () => [...inside.querySelectorAll('button')].find((one) => one.textContent === label)!.click());

let root: Root;
const show = (node: ReactNode) => act(() => root.render(node));

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    mock.post.mockReset();
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});

it('names the thing, why it matters, its source and the command to copy', async () => {
    show(<ServerSecurity server={server} report={report} />);
    expect(text()).toContain('1 thing to look at. The other check is fine.');
    expect(text()).toContain('None of your sites needs it.');
    expect(document.querySelector('article a')?.getAttribute('href')).toBe(sources[0].url);
    await press('Show the command');
    expect(dialog().textContent).toContain('sudo ufw delete allow 8080/tcp');
});

it('accepts exactly what was seen, with a reason and always an end', async () => {
    show(<ServerSecurity server={server} report={report} />);
    await press('Accept');
    const field = dialog().querySelector('textarea')!;
    act(() => {
        Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value')!.set!.call(
            field,
            'A printer needs it.',
        );
        field.dispatchEvent(new Event('input', { bubbles: true }));
    });
    await act(async () => dialog().querySelector('form')!.requestSubmit());
    const [url, data] = mock.post.mock.calls[0];
    expect(url).toBe('/servers/one/security/acceptances');
    expect(data).toMatchObject({ kind: 'open_port', subjects: ['8080/tcp'], reason: 'A printer needs it.' });
    expect(data.until).toMatch(/^\d{4}-\d\d-\d\d$/);
});

it('shows nothing green after an old look', () => {
    const groups = { ...detail.picture.groups, network: 'fine' as const };
    const old = { ...detail, checks: [check('ports', 'fine')], things: [], picture: { ...detail.picture, groups } };
    show(<ServerSecurity server={server} report={{ ...report, old: true, count: 0, detail: old }} />);
    expect(text()).toContain('The last look is too old.');
    expect(text()).toContain('Not known now');
    expect(text()).not.toContain('See the fine ones');
});

it('tells a member only that there is something', () => {
    show(<ServerSecurity server={server} report={{ ...report, detail: null }} />);
    expect(text()).toBe('There is something to look at. Ask an owner or admin.');
});

const fine = { sign_in: 'fine', network: 'fine', updates: 'fine', sites: 'fine', data: 'fine' } as const;
const row = (index: number, more: Partial<SecurityFleetServer> = {}): SecurityFleetServer => ({
    id: `s${index}`,
    name: `web-${index}`,
    provider: 'custom',
    role: 'app',
    sites: 2,
    supported: true,
    looked_at: at,
    old: false,
    count: 0,
    unread: 0,
    groups: fine,
    rows: null,
    ...more,
});

it('puts the same thing of several servers in one row, and every server in a tile', () => {
    const servers = Array.from({ length: 20 }, (_, index) => row(index));
    servers[7] = row(7, { count: 1, groups: { ...fine, network: 'look' } });
    servers[8] = row(8, { supported: false, looked_at: null, groups: null });
    const things = [{ ...port, servers: [['s7', 1]] as Array<[string, number]> }];
    show(<ServersSecurity fleet={{ servers, things, agent_needed: '0.15.0' }} can_manage />);
    expect(text()).toContain('1 of 20 servers have something to look at. 1 server has no answer yet.');
    const tiles = [...document.querySelectorAll('[aria-labelledby="tiles-title"] a')];
    expect(tiles).toHaveLength(20);
    expect(tiles[0].getAttribute('href')).toBe('/servers/s7/security');
    expect(tiles[1].textContent).toContain('Needs agent 0.15.0');
});
