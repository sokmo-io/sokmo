import { expect, it } from 'vite-plus/test';

import type { SiteRow } from '@/types/models';
import { groupingsOf, groupSites, startsOpen, troubles } from './siteGroups';

const projects = [
    { id: 'p1', name: 'Shop' },
    { id: 'p2', name: 'Blog' },
];
const site = (n: number, more: Partial<SiteRow> = {}): SiteRow => ({
    id: `s${n}`,
    name: `site-${n}`,
    domain: `site-${n}.example.com`,
    runtime: 'rust',
    project_id: n % 2 ? 'p1' : 'p2',
    server_id: `w${n % 3}`,
    server_name: `web-${n % 3}`,
    repository: 'acme/shop',
    status: 'up',
    ...more,
});
const many = (count: number, more?: Partial<SiteRow>) => Array.from({ length: count }, (_, n) => site(n, more));
const server = (n: number) => ({ id: `w${n}`, name: `web-${n}`, since: '2026-12-22T00:00:00Z' });

it('has groups from 11 sites, when there are two or more of them', () => {
    expect(groupingsOf(many(10))).toEqual([]);
    expect(groupingsOf(many(11))).toEqual(['project', 'server', 'none']);
    expect(groupingsOf(many(11, { project_id: 'p1' }))).toEqual(['server', 'none']);
    expect(groupingsOf(many(11, { project_id: 'p1', server_id: 'w1' }))).toEqual([]);
});

it('starts with open groups up to 50 sites', () => {
    expect([50, 51].map(startsOpen)).toEqual([true, false]);
});

it('orders groups by name, whatever goes down', () => {
    const names = (sites: SiteRow[]) => groupSites(sites, 'project', projects).map((group) => group.name);
    expect(names(many(12))).toEqual(['Blog', 'Shop']);
    expect(names([site(1, { status: 'down' }), ...many(12)])).toEqual(['Blog', 'Shop']);
});

it('makes one line of an unreachable server and leaves its sites out', () => {
    const sites = many(12).map((row) => (row.server_id === 'w1' ? { ...row, status: 'down' as const } : row));
    expect(troubles(sites, [server(1)])).toEqual([{ kind: 'server', server: server(1), sites: 4 }]);
});

it('makes one line of more than three unreachable servers', () => {
    const sites = Array.from({ length: 12 }, (_, n) =>
        site(n, { server_id: `w${n % 4}`, server_name: `web-${n % 4}`, status: 'down' }),
    );
    const three = troubles(sites.slice(0, 3), [0, 1, 2].map(server));
    expect(three.map((line) => line.kind)).toEqual(['server', 'server', 'server']);
    expect(troubles(sites, [0, 1, 2, 3].map(server))).toEqual([{ kind: 'servers', servers: 4, sites: 12 }]);
});

it('does not name an unreachable server without sites', () => {
    expect(troubles(many(3), [server(9)])).toEqual([]);
});

it('folds three failing sites of one server and lists fewer one by one, failed setups first', () => {
    const lines = troubles(
        [
            ...[1, 2, 3].map((n) => site(n, { server_id: 'w1', server_name: 'web-1', status: 'down' })),
            site(4, { server_id: 'w2', server_name: 'web-2', status: 'down' }),
            site(5, { server_id: 'w2', server_name: 'web-2', status: 'waiting', setup_failed: true }),
        ],
        [],
    );
    expect(lines).toMatchObject([
        { kind: 'sites', server_name: 'web-1', sites: 3, down: 3 },
        { kind: 'site', site: { name: 'site-5' } },
        { kind: 'site', site: { name: 'site-4' } },
    ]);
});
